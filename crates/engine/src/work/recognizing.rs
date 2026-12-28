//! Faces, text in photos, and what photos show.

use super::*;

impl Context {
    pub(super) fn eyes(&self) -> Option<Arc<Eyes>> {
        let eyes = self.eyes.lock().unwrap_or_else(PoisonError::into_inner);
        eyes.clone()
    }

    pub(super) fn fetch_face_model(&self, model: &FaceModel, stop: &AtomicBool) -> FaceModelNews {
        let from = (model.address, model.hash, model.bytes);
        let to = people::file_of(&self.library, model);
        self.fetch(from, &to, stop, &Event::FaceModel)
    }

    /// Downloads a model: from where, its hash and its size.
    pub(super) fn fetch(
        &self,
        (address, hash, bytes): (&str, &'static str, u64),
        to: &Path,
        stop: &AtomicBool,
        event: &dyn Fn(FaceModelNews) -> Event,
    ) -> FaceModelNews {
        let mut told = -1.0;
        let mut progress = |now: u64| {
            memories_scheduler::alive();
            let share = now as f32 / bytes as f32;
            if share - told >= 0.01 {
                told = share;
                self.event(event(FaceModelNews::Loading(share)));
            }
            !stop.load(Relaxed)
        };
        let wanted = memories_online::Wanted { hash, bytes };
        match Online::new().file(address, wanted, to, &mut progress) {
            Ok(()) => FaceModelNews::Ready,
            Err(memories_online::Error::Stopped) => FaceModelNews::Missing,
            Err(error) => FaceModelNews::Failed(error.to_string()),
        }
    }

    /// Loads what was read, and with `more` the model as well.
    pub(super) fn open_texts(&self, more: bool) -> Result<(), FaceModelNews> {
        // Older versions had downloaded the model.
        let _ = std::fs::remove_file(reading::downloaded(&self.library));
        let reader = more.then(|| (self.open_reader)(&self.hands.now().cards()));
        let (reader, failed) = match reader {
            Some(Ok(reader)) => (Some(reader), None),
            Some(Err(error)) => (None, Some(FaceModelNews::Failed(error))),
            None => (None, None),
        };
        let photos = self.catalog.snapshot().photos;
        let is_there = |photo| photos.position(photo).is_some();
        let opened = self.desk.open(&self.library, reader, &is_there);
        opened.map_err(FaceModelNews::Failed)?;
        failed.map_or(Ok(()), Err)
    }

    /// Photos after this one that `has` does not know yet, and where to go on.
    pub(super) fn find_new(
        &self,
        mut after: PhotoId,
        scene: &Scene,
        cancelled: &dyn Fn() -> bool,
        has: &dyn Fn(PhotoId, u64) -> bool,
    ) -> (Vec<Unseen>, Option<PhotoId>) {
        // Most of them were read when a folder is looked at again.
        const BATCH: u32 = 512;
        const ENOUGH: usize = 256;
        let copies: HashSet<PhotoId> = scene
            .versions
            .values()
            .flat_map(|all| all.iter().skip(1).copied())
            .collect();
        let mut out = Vec::new();
        while out.len() < ENOUGH && !cancelled() {
            let photos = self.catalog.readable(after, BATCH).unwrap_or_default();
            let Some(last) = photos.last() else {
                return (out, None);
            };
            after = last.photo;
            // The file that is shown stands for the others.
            let unread = photos.into_iter().filter(|photo| {
                !copies.contains(&photo.photo) && !has(photo.photo, photo.source_key)
            });
            out.extend(unread);
        }
        (out, Some(after))
    }

    pub(super) fn read_text(&self, photo: &Unseen) -> Option<()> {
        let reader = self.desk.reader()?;
        // One that cannot be read now is tried again after the next scan.
        let image = decode(&read_once(&photo.path)?, reading::LONGEST)?.image;
        let image = smaller(image, reading::LONGEST);
        let lines = reading::read(&*reader, &image).unwrap_or_else(|error| {
            warn!("no text in photo {}: {error}", photo.photo.0);
            Vec::new()
        });
        let kept = self.desk.put(&reader, photo.photo, photo.source_key, lines);
        if let Err(error) = kept {
            self.event(Event::Problem(error.to_string()));
        }
        Some(())
    }

    pub(super) fn fetch_look_model(&self, id: &str, stop: &AtomicBool) -> FaceModelNews {
        let model = memories_looking::model(id);
        let folder = looking::folder(&self.library);
        let all = model.bytes() as f32;
        let mut before = 0;
        for part in model.parts {
            let from = (part.address, part.hash, part.bytes);
            let start = before as f32;
            let share = |news| match news {
                FaceModelNews::Loading(share) => Event::LookModel(FaceModelNews::Loading(
                    (start + share * part.bytes as f32) / all,
                )),
                other => Event::LookModel(other),
            };
            match self.fetch(from, &folder.join(part.file), stop, &share) {
                FaceModelNews::Ready => before += part.bytes,
                other => return other,
            }
        }
        FaceModelNews::Ready
    }

    /// Loads the model, and what it has seen before.
    pub(super) fn open_looks(&self, model: Option<&str>) -> Result<(), FaceModelNews> {
        let folder = looking::folder(&self.library);
        let looker = match model.map(memories_looking::model) {
            Some(model) if !looking::there(&folder, model) => {
                self.gallery.close();
                return Err(FaceModelNews::Missing);
            }
            Some(model) => Some((self.open_looker)(model, &folder).map_err(FaceModelNews::Failed)?),
            None => None,
        };
        let photos = self.catalog.snapshot().photos;
        let is_there = |photo| photos.position(photo).is_some();
        let opened = self.gallery.open(&self.library, looker, &is_there);
        opened.map_err(FaceModelNews::Failed)
    }

    pub(super) fn look_at(&self, photo: &Unseen) -> Option<()> {
        let looker = self.gallery.looker()?;
        // One that cannot be read now is tried again after the next scan.
        let image = decode(&read_once(&photo.path)?, looking::LONGEST)?.image;
        let image = smaller(image, looking::LONGEST);
        let kept = self
            .gallery
            .put(&looker, photo.photo, photo.source_key, Some(&image))
            .or_else(|error| {
                warn!("photo {} cannot be seen: {error}", photo.photo.0);
                self.gallery
                    .put(&looker, photo.photo, photo.source_key, None)
            });
        if let Err(error) = kept {
            self.event(Event::Problem(error));
        }
        Some(())
    }

    /// Returns whether all photos have to be looked at again.
    pub(super) fn open_eyes(&self, model: &FaceModel) -> Result<bool, FaceModelNews> {
        let there = people::file_of(&self.library, model).exists();
        let failed = |error| match there {
            true => FaceModelNews::Failed(error),
            false => FaceModelNews::Missing,
        };
        let opened = Eyes::open(
            &self.library,
            model,
            &self.open_faces,
            &self.hands.now().cards(),
        );
        let eyes = opened.map_err(failed)?;
        let store = |error: Error| FaceModelNews::Failed(error.to_string());
        let faces = self.catalog.snapshot().photos.faces.clone();
        eyes.numbers.clear_up(&faces).map_err(store)?;
        // Numbers of another model were thrown away, or the file was lost.
        let known = eyes.numbers.all().map_err(store)?;
        let again = faces.keys().any(|face| !known.contains_key(face));
        if again {
            self.catalog.forget_faces(false).wait().map_err(store)?;
        }
        *self.eyes.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(eyes));
        Ok(again)
    }

    pub(super) fn forget_faces(&self) -> Result<(), Error> {
        use memories_catalog::FaceNumbers;
        let mut eyes = self.eyes.lock().unwrap_or_else(PoisonError::into_inner);
        *eyes = None;
        self.catalog.forget_faces(true).wait()?;
        FaceNumbers::forget(&self.library.join(FaceNumbers::FILE))
    }

    /// The next photos to find faces in, and after which one to go on.
    pub(super) fn find_unseen(
        &self,
        after: PhotoId,
        scene: &Scene,
    ) -> (Vec<Unseen>, Option<PhotoId>) {
        const BATCH: u32 = 64;
        let photos = self.catalog.unseen_faces(after, BATCH).unwrap_or_default();
        let last = photos.last().map(|photo| photo.photo);
        // The file that is shown stands for the others.
        let copies: HashSet<PhotoId> = scene
            .versions
            .values()
            .flat_map(|all| all.iter().skip(1).copied())
            .collect();
        let shown = photos.into_iter();
        let shown = shown.filter(|photo| !copies.contains(&photo.photo));
        (shown.collect(), last)
    }

    /// Whether faces were found in the photo.
    pub(super) fn look_for_faces(&self, photo: &Unseen) -> Option<bool> {
        let eyes = self.eyes()?;
        // One that cannot be read now is tried again after the next scan.
        let image = read_once(&photo.path).and_then(|file| decode(&file, people::LONGEST))?;
        let image = smaller(image.image, people::LONGEST);
        let found = match self.guarded(|| Some(eyes.look(&image))) {
            Some(Ok(found)) => found,
            Some(Err(error)) => {
                warn!("no faces in photo {}: {error}", photo.photo.0);
                Vec::new()
            }
            None => Vec::new(),
        };
        let new = !found.is_empty();
        let (faces, numbers): (Vec<_>, Vec<_>) = found.into_iter().unzip();
        let looked = vec![(photo.photo, photo.source_key, faces)];
        // Nothing is stored any more after the user has turned it off or forgets all of it.
        let now = self.eyes.lock().unwrap_or_else(PoisonError::into_inner);
        if !now.as_ref().is_some_and(|now| Arc::ptr_eq(now, &eyes)) {
            return None;
        }
        let ids = self.catalog.set_faces(looked).wait().ok()?;
        let numbers = ids.into_iter().flatten().zip(numbers);
        eyes.numbers.put(&numbers.collect::<Vec<_>>()).ok()?;
        Some(new)
    }
}
