//! Faces, text in photos, and what photos show: the jobs, what runs them, and what is
//! answered for one that fails.

use super::*;
use crate::failing::Answer::{self, Tell};

pub(crate) enum Recognition {
    /// Downloads this model for faces, unless it is stopped.
    FetchFaceModel(String, Arc<AtomicBool>),
    /// Loads this model, or puts away the one that is loaded.
    OpenFaces(Option<String>),
    /// Of all photos, also what the user said about them.
    ForgetFaces,
    /// Loads what was read, and the model if more is to be read.
    OpenTexts(bool),
    /// Looks for photos after this one that nobody has read.
    FindUnread(PhotoId, Arc<Scene>),
    ReadText(Unseen),
    ForgetTexts,
    FetchLookModel(String, Arc<AtomicBool>),
    /// With the ID of the model, if photos are to be looked at.
    OpenLooks(Option<String>),
    FindUnsighted(PhotoId, Arc<Scene>),
    LookAt(Unseen),
    ForgetLooks,
    /// Makes all photos new for the kinds that are on: faces, text and what photos show. What
    /// the user said stays.
    StartOver([bool; 3]),
    /// Looks for faces in the next photos after this one, except in files that are not shown.
    FindUnseen(PhotoId, Arc<Scene>),
    /// One photo for each job, so that several processors can look at once.
    Faces(Unseen),
    GuessPeople,
}

impl Recognition {
    /// For recordings of the speed, and for people when one fails.
    pub fn name(&self) -> &'static str {
        match self {
            Self::FetchFaceModel(..) => "fetch a model",
            Self::OpenFaces(_) => "load models",
            Self::OpenTexts(_) => "load texts",
            Self::FindUnread(..) => "look for photos to read",
            Self::ReadText(_) => "read text",
            Self::ForgetTexts => "forget texts",
            Self::FetchLookModel(..) => "fetch a model",
            Self::OpenLooks(_) => "load the search model",
            Self::FindUnsighted(..) => "look for photos to see",
            Self::LookAt(_) => "see what a photo shows",
            Self::ForgetLooks => "forget what photos show",
            Self::ForgetFaces => "forget faces",
            Self::StartOver(_) => "look at all photos again",
            Self::FindUnseen(..) => "look for photos with faces to find",
            Self::Faces(..) => "look for faces",
            Self::GuessPeople => "guess people",
        }
    }

    /// The photo that one is about.
    pub fn photo(&self) -> Option<PhotoId> {
        match self {
            Self::ReadText(unseen) | Self::Faces(unseen) | Self::LookAt(unseen) => {
                Some(unseen.photo)
            }
            _ => None,
        }
    }

    /// Work on all of a library, which may take long.
    pub fn is_long(&self) -> bool {
        matches!(
            self,
            Self::ForgetFaces
                | Self::ForgetTexts
                | Self::StartOver(_)
                | Self::OpenFaces(_)
                | Self::OpenTexts(_)
        )
    }

    /// See [`crate::failing`].
    pub fn answers(&self, why: &str) -> Vec<Answer> {
        let failed = || FaceModelNews::Failed(why.into());
        let error = || Err(Error::Database(why.into()));
        match self {
            Self::FetchFaceModel(id, _) => {
                vec![Tell(Command::FaceModelFetched(id.clone(), failed()))]
            }
            Self::OpenFaces(None) => Vec::new(),
            Self::OpenFaces(Some(_)) => vec![Tell(Command::FacesOpened(Err(failed())))],
            Self::OpenTexts(_) => vec![Tell(Command::TextsOpened(Err(failed())))],
            Self::FindUnread(..) => vec![Tell(Command::UnreadFound(Vec::new(), None))],
            Self::ReadText(_) => vec![Tell(Command::TextRead)],
            Self::ForgetTexts => vec![Tell(Command::TextsForgotten(error()))],
            Self::FetchLookModel(..) => vec![Tell(Command::LookModelFetched(failed()))],
            Self::OpenLooks(None) => Vec::new(),
            Self::OpenLooks(Some(_)) => vec![Tell(Command::LooksOpened(Err(failed())))],
            Self::FindUnsighted(..) => vec![Tell(Command::UnsightedFound(Vec::new(), None))],
            Self::LookAt(_) => vec![Tell(Command::PhotoSeen)],
            Self::ForgetLooks => vec![Tell(Command::LooksForgotten(error()))],
            Self::ForgetFaces => vec![Tell(Command::FacesForgotten(error()))],
            Self::StartOver(_) => vec![Tell(Command::StartedOver(error()))],
            Self::FindUnseen(..) => vec![Tell(Command::UnseenFound(Vec::new(), None))],
            Self::Faces(..) => vec![Tell(Command::FacesLooked(false))],
            Self::GuessPeople => vec![Tell(Command::PeopleGuessed(None))],
        }
    }
}

/// What these jobs work with.
pub(crate) struct Recognizer {
    /// The folder of the library.
    pub library: PathBuf,
    pub catalog: Arc<Catalog>,
    pub hands: Arc<Hands>,
    pub desk: Arc<Desk>,
    pub open_reader: OpenReader,
    pub gallery: Arc<Gallery>,
    pub open_looker: OpenLooker,
    pub open_faces: OpenFaces,
    /// The models for faces, while the user wants them to be used.
    pub eyes: Mutex<Option<Arc<Eyes>>>,
    pub out: Arc<Outbox>,
}

impl Recognizer {
    pub fn run(&self, job: &Recognition, cancelled: &dyn Fn() -> bool) {
        match job {
            Recognition::FetchFaceModel(id, stop) => {
                let news = self.fetch_face_model(memories_faces::model(id), stop);
                self.out.done(Command::FaceModelFetched(id.clone(), news));
            }
            Recognition::OpenFaces(model) => {
                // The old ones go first, so that not both need memory.
                *self.eyes.lock().unwrap_or_else(PoisonError::into_inner) = None;
                if let Some(model) = model {
                    let model = memories_faces::model(model);
                    self.out.done(Command::FacesOpened(self.open_eyes(model)));
                }
            }
            Recognition::OpenTexts(more) => {
                self.out.done(Command::TextsOpened(self.open_texts(*more)))
            }
            Recognition::FindUnread(after, scene) => {
                let desk = self.desk.clone();
                let has = move |photo: PhotoId, key| desk.has_read(photo, key);
                let (found, after) = self.find_new(*after, scene, cancelled, &has);
                self.out.done(Command::UnreadFound(found, after));
            }
            Recognition::ReadText(photo) => {
                guarded(|| self.read_text(photo));
                self.out.done(Command::TextRead);
            }
            Recognition::ForgetTexts => {
                let result = self.desk.forget(&self.library);
                self.out.done(Command::TextsForgotten(result));
            }
            Recognition::FetchLookModel(id, stop) => {
                let news = self.fetch_look_model(id, stop);
                self.out.done(Command::LookModelFetched(news));
            }
            Recognition::OpenLooks(model) => {
                let result = self.open_looks(model.as_deref());
                self.out.done(Command::LooksOpened(result));
            }
            Recognition::FindUnsighted(after, scene) => {
                let gallery = self.gallery.clone();
                let has = move |photo: PhotoId, key| gallery.has_seen(photo, key);
                let (found, after) = self.find_new(*after, scene, cancelled, &has);
                self.out.done(Command::UnsightedFound(found, after));
            }
            Recognition::LookAt(photo) => {
                guarded(|| self.look_at(photo));
                self.out.done(Command::PhotoSeen);
            }
            Recognition::ForgetLooks => {
                let result = self.gallery.forget(&self.library);
                self.out.done(Command::LooksForgotten(result));
            }
            Recognition::ForgetFaces => {
                let result = self.forget_faces();
                self.out.done(Command::FacesForgotten(result));
            }
            Recognition::StartOver([faces, texts, looks]) => {
                let forget = || -> Result<(), Error> {
                    if *faces {
                        self.catalog.forget_faces(false).wait()?;
                    }
                    if *texts {
                        self.desk.forget(&self.library)?;
                    }
                    if *looks {
                        self.gallery.forget(&self.library)?;
                    }
                    Ok(())
                };
                self.out.done(Command::StartedOver(forget()));
            }
            Recognition::FindUnseen(after, scene) => {
                let found = guarded(|| Some(self.find_unseen(*after, scene)));
                let (photos, after) = found.unwrap_or_default();
                self.out.done(Command::UnseenFound(photos, after));
            }
            Recognition::Faces(photo) => {
                let new = guarded(|| self.look_for_faces(photo));
                self.out.done(Command::FacesLooked(new.unwrap_or(false)));
            }
            Recognition::GuessPeople => {
                let found = guarded(|| {
                    let eyes = self.eyes()?;
                    let snapshot = self.catalog.snapshot();
                    let faces = &snapshot.photos.faces;
                    let guesses = guess_people(&eyes, faces, &snapshot.fields, cancelled)?;
                    let looked = self.catalog.seen_faces().unwrap_or_default();
                    Some(Arc::new(PeopleGuess { guesses, looked }))
                });
                self.out.done(Command::PeopleGuessed(found));
            }
        }
    }

    fn eyes(&self) -> Option<Arc<Eyes>> {
        let eyes = self.eyes.lock().unwrap_or_else(PoisonError::into_inner);
        eyes.clone()
    }

    fn fetch_face_model(&self, model: &FaceModel, stop: &AtomicBool) -> FaceModelNews {
        let from = (model.address, model.hash, model.bytes);
        let to = people::file_of(&self.library, model);
        self.fetch(from, &to, stop, &Event::FaceModel)
    }

    /// Downloads a model: from where, its hash and its size.
    fn fetch(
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
                self.out.event(event(FaceModelNews::Loading(share)));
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
    fn open_texts(&self, more: bool) -> Result<(), FaceModelNews> {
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
    fn find_new(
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

    fn read_text(&self, photo: &Unseen) -> Option<()> {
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
            self.out.event(Event::Problem(error.to_string()));
        }
        Some(())
    }

    fn fetch_look_model(&self, id: &str, stop: &AtomicBool) -> FaceModelNews {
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
    fn open_looks(&self, model: Option<&str>) -> Result<(), FaceModelNews> {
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

    fn look_at(&self, photo: &Unseen) -> Option<()> {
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
            self.out.event(Event::Problem(error));
        }
        Some(())
    }

    /// Returns whether all photos have to be looked at again.
    fn open_eyes(&self, model: &FaceModel) -> Result<bool, FaceModelNews> {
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

    fn forget_faces(&self) -> Result<(), Error> {
        use memories_catalog::FaceNumbers;
        let mut eyes = self.eyes.lock().unwrap_or_else(PoisonError::into_inner);
        *eyes = None;
        self.catalog.forget_faces(true).wait()?;
        FaceNumbers::forget(&self.library.join(FaceNumbers::FILE))
    }

    /// The next photos to find faces in, and after which one to go on.
    fn find_unseen(&self, after: PhotoId, scene: &Scene) -> (Vec<Unseen>, Option<PhotoId>) {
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
    fn look_for_faces(&self, photo: &Unseen) -> Option<bool> {
        let eyes = self.eyes()?;
        // One that cannot be read now is tried again after the next scan.
        let image = read_once(&photo.path).and_then(|file| decode(&file, people::LONGEST))?;
        let image = smaller(image.image, people::LONGEST);
        let found = match guarded(|| Some(eyes.look(&image))) {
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
