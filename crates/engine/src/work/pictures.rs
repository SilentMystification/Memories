//! Thumbnails and originals.

use super::*;
use std::borrow::Cow;

/// What a worker did with a photo file.
pub(super) enum Made {
    Prepared(Box<GpuJob>),
    Finished(Store),
}

pub(super) fn sizes(size: (u32, u32), max: ThumbSize) -> Vec<(u32, u32)> {
    stored_sizes(size.0, size.1, max)
        .map(|s| s.fit(size.0, size.1))
        .collect()
}

/// `None` if the GPU decoder does not support the file.
pub(super) fn prepare(target: Target, file: &[u8], place: gpu_import::Place) -> Option<GpuJob> {
    let _scope = scope("prepare for the GPU");
    if !target.edit.is_none() {
        return None;
    }
    let (size, hash, prepared) = decoding(|| prepared_from(target, file))?;
    Some(GpuJob {
        _place: place,
        target,
        size,
        hash,
        prepared,
    })
}

type PreparedFile = ((u32, u32), ContentHash, Prepared);

fn prepared_from(target: Target, file: &[u8]) -> Option<PreparedFile> {
    let picture = &*picture(file)?;
    if sensor(file, picture, target.max.px()).is_some() {
        return None;
    }
    let picture = enough(picture, target.max.px());
    let header = Header::parse(picture).ok()?;
    let scan = entropy::Scan::new(&header, picture).ok()?;
    let metadata = Metadata::parse(file)?;
    let size = (metadata.width, metadata.height);
    let prepared = Prepared {
        photo: target.photo,
        header,
        scan,
        orientation: metadata.orientation,
        profile: profile(file, &metadata),
        sizes: sizes(size, target.max),
    };
    Some((size, content_hash(file), prepared))
}

/// How many pixels the longest side of the whole photo needs, so that what is shown of it has
/// this many.
pub(super) fn longest_for(edit: &Edit, whole: (u32, u32), longest: u32) -> u32 {
    let shown = edit.size(whole);
    let (all, shown) = (whole.0.max(whole.1), shown.0.max(shown.1));
    if all == 0 || edit.keeps_shape() {
        return longest;
    }
    let needed = (longest as u64 * all as u64).div_ceil(shown as u64);
    // Straightening blurs a little.
    let needed = if edit.angle == 0 {
        needed
    } else {
        needed * 5 / 4
    };
    needed.min(u32::MAX as u64) as u32
}

/// Makes thumbnails on the CPU.
pub(super) fn thumbnail(target: Target, file: &[u8]) -> Option<Store> {
    decoding(|| made_from(target, file))
}

fn made_from(target: Target, file: &[u8]) -> Option<Store> {
    let mut longest = target.max.px();
    if !target.edit.is_none() {
        let metadata = Metadata::parse(file)?;
        longest = longest_for(&target.edit, (metadata.width, metadata.height), longest);
    }
    let decoded = decode(file, longest)?;
    Some(store_of(target, decoded, content_hash(file)))
}

/// The same from the merged picture that is shown instead of the photo, if there is one.
pub(super) fn thumbnail_of(target: Target, file: &[u8], merged: Option<&[u8]>) -> Option<Store> {
    decoding(|| made_of_all(target, file, merged))
}

fn made_of_all(target: Target, file: &[u8], merged: Option<&[u8]>) -> Option<Store> {
    let instead = merged.and_then(|merged| {
        let whole = Metadata::parse(file)?;
        let size = (whole.width, whole.height);
        let longest = longest_for(&target.edit, size, target.max.px());
        let decoded = decode(merged, longest)?;
        // It can have fewer pixels than the photo.
        let mut store = store_of(target, Decoded { size, ..decoded }, content_hash(file));
        // Copies are found by the photo itself.
        let few = ThumbSize::new(32)?;
        let own = decode(file, few.px())?;
        let few = sizes(size, few);
        let levels = image::thumbnails(&own.image, &few, own.profile.as_ref());
        store.plain = Some(duplicates::fingerprint(&few, &levels));
        Some(store)
    });
    instead.or_else(|| thumbnail(target, file))
}

/// Thumbnails of what is shown of a photo.
pub(super) fn store_of(target: Target, decoded: Decoded, hash: ContentHash) -> Store {
    let _scope = scope("make all sizes");
    let Decoded {
        mut image,
        mut profile,
        mut size,
    } = decoded;
    let mut plain = None;
    if !target.edit.is_none() {
        // Copies are found by the photo without changes.
        let few = ThumbSize::new(32).expect("a valid size");
        let few = sizes(size, few);
        let levels = image::thumbnails(&image, &few, profile.as_ref());
        plain = Some(duplicates::fingerprint(&few, &levels));
        if let Some(profile) = profile.take() {
            profile.apply(&mut image);
        }
        size = target.edit.size(size);
        image = edited(&image, &target.edit);
    }
    let levels = image::thumbnails(&image, &sizes(size, target.max), profile.as_ref());
    Store {
        target,
        size,
        levels,
        hash,
        plain,
    }
}

/// What is shown of a photo, made by all processors if they are free.
pub(super) fn edited(image: &image::Image, edit: &Edit) -> image::Image {
    let _scope = scope("apply changes");
    let crew = memories_scheduler::Crew::take(2);
    edit::apply(image, edit, &|count, run| match &crew {
        Some(crew) => crew.split(count, run),
        None => (0..count).for_each(run),
    })
}

/// A photo waiting for a GPU.
pub(crate) struct GpuJob {
    /// Free for another photo once this one is made.
    _place: gpu_import::Place,
    target: Target,
    size: (u32, u32),
    hash: ContentHash,
    pub(super) prepared: Prepared,
}

impl GpuJob {
    pub fn photo(&self) -> PhotoId {
        self.target.photo
    }
}

/// Handler of the GPU lane.
pub(crate) struct GpuLane {
    pub hands: Arc<Hands>,
    pub catalog: Arc<Catalog>,
    pub store: Lane<Store>,
    pub commands: Mutex<Sender<Command>>,
    pub events: Mutex<Events>,
}

impl GpuLane {
    pub fn run(&self, jobs: Vec<Job<GpuJob>>) {
        let _scope = scope("GPU batch").of(jobs.len());
        let photos: Vec<&Prepared> = jobs.iter().map(|job| &job.item.prepared).collect();
        let cpu = |photo: &Prepared| {
            let file = read_once(&self.catalog.photo_path(photo.photo).ok()?)?;
            let longest = photo.sizes.last().map_or(1, |(w, h)| *w.max(h));
            let decoded = decode(&file, longest)?;
            let profile = decoded.profile.as_ref();
            Some(image::thumbnails(&decoded.image, &photo.sizes, profile))
        };
        let report = |text| {
            let events = self.events.lock().unwrap_or_else(PoisonError::into_inner);
            events.send(Event::Importer(text));
        };
        let made = self.hands.now().run(&photos, &cpu, &report);
        for (job, levels) in jobs.into_iter().zip(made) {
            let priority = job.priority;
            let GpuJob {
                target, size, hash, ..
            } = job.item;
            match levels {
                Some(levels) => {
                    let store = Store {
                        target,
                        size,
                        levels,
                        hash,
                        plain: None,
                    };
                    let _ = self.store.submit_blocking(Task::new(priority, store));
                }
                // Somebody else has said so already.
                None if memories_scheduler::is_given_up() => {}
                None => {
                    let commands = self.commands.lock();
                    let _ = commands
                        .unwrap_or_else(PoisonError::into_inner)
                        .send(Command::GpuDeclined(target.photo, priority));
                }
            }
        }
    }
}

/// Decodes a usual JPEG on all processors. `None` for everything that the new decoder does
/// not know, or if there are damaged parts, of which the other one shows as much as it can.
pub(super) fn quickly(picture: &[u8], longest: u32) -> Option<Rgba> {
    /// With fewer processors, the other decoder is as fast.
    const LEAST: usize = 4;
    /// Small ones take no time anyway.
    const PIXELS: u64 = 3_000_000;
    let (width, height) = image::dimensions(picture)?;
    if !picture.starts_with(&[0xFF, 0xD8]) || width as u64 * height as u64 <= PIXELS {
        return None;
    }
    let crew = memories_scheduler::Crew::take(LEAST)?;
    // As the other one does it.
    let enough = |divisor: &u32| width.max(height) / divisor >= longest;
    let divisor = [8, 4, 2].into_iter().find(enough).unwrap_or(1);
    let split = |count: usize, run: &(dyn Fn(usize) + Sync)| crew.split(count, run);
    let (width, height, pixels) = cpu::decode(picture, divisor, &split).ok()?;
    Some(Rgba {
        width,
        height,
        pixels,
    })
}

/// A HEIC file of usual size, decoded by as many processors as there are to be had. `None` for
/// others.
pub(super) fn tiled(picture: &[u8], divisor: heic::Divisor) -> Option<Rgba> {
    if !image::is_heic(picture) {
        return None;
    }
    let crew = memories_scheduler::Crew::take(2);
    // If another photo has them all, half as many still help.
    let half = || std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2));
    let threads = crew.as_ref().map_or_else(half, |crew| crew.threads());
    // It has threads of its own.
    let _others = memories_faults::fall::others();
    let decoded = image::decode_heic_with(picture, threads).ok()?;
    let divisor = divisor([decoded.width, decoded.height]);
    Some(decoded.reduced(divisor, &|count, run| {
        memories_scheduler::split(threads, count, run)
    }))
}

/// Converts the colors of a large picture on all processors, if they are free.
pub(super) fn recolor(profile: &Profile, image: &mut Rgba) {
    /// Pixels in one part.
    const PART: usize = 1 << 18;
    let Some(crew) = memories_scheduler::Crew::take(2) else {
        return profile.apply_rgba(image);
    };
    let parts: Vec<Mutex<&mut [u8]>> = image.pixels.chunks_mut(PART * 4).map(Mutex::new).collect();
    crew.split(parts.len(), &|i| {
        profile.apply_part(&mut parts[i].lock().unwrap_or_else(PoisonError::into_inner));
    });
}

/// For tests, see [`crate::Engine::pretend_crashes`].
pub(crate) static CRASHES: std::sync::OnceLock<&[u8]> = std::sync::OnceLock::new();

/// What can be shown of a file: itself, or the preview in a RAW file.
pub(super) fn picture(file: &[u8]) -> Option<Cow<'_, [u8]>> {
    if CRASHES.get().is_some_and(|end| file.ends_with(end)) {
        memories_scheduler::crash(memories_scheduler::Crash::Memory);
    }
    if raw::is_raw(file) {
        raw::any_preview(file)
    } else {
        Some(Cow::Borrowed(file))
    }
}

/// The smallest picture in the file that is enough for thumbnails of this size. Many
/// cameras add one of about 1600 pixels, which is decoded in a tenth of the time.
pub(super) fn enough(picture: &[u8], longest: u32) -> &[u8] {
    // Twice as many pixels, so that thumbnails are as sharp as from the whole photo.
    mpo::smaller(picture, longest.saturating_mul(2)).unwrap_or(picture)
}

/// The sensor data of a RAW file, if it has to be developed to get this many pixels.
/// `preview` is the largest picture in the file.
pub(super) fn sensor(file: &[u8], preview: &[u8], longest: u32) -> Option<Sensor> {
    if !raw::is_raw(file) {
        return None;
    }
    let (width, height) = image::dimensions(preview)?;
    let sensor = develop::worthy(&mut std::io::Cursor::new(file), (width, height))?;
    (longest > width.max(height)).then_some(sensor)
}

/// The color space of a photo, unless it is sRGB.
pub(super) fn profile(file: &[u8], metadata: &Metadata) -> Option<Profile> {
    let marked = || metadata.adobe_rgb.then(Profile::adobe_rgb).flatten();
    // Others than JPEG never have one.
    let picture = match raw::is_raw(file) {
        true => raw::preview(file),
        false => Some(file),
    };
    picture.and_then(Profile::embedded).or_else(marked)
}

/// A photo file decoded for a certain size.
pub(crate) struct Decoded {
    /// Upright, in the color space of the file. Can be smaller than the photo.
    pub image: image::Image,
    pub profile: Option<Profile>,
    /// Size of the whole photo.
    pub size: (u32, u32),
}

/// Not larger than this along the longest side.
pub(super) fn smaller(image: image::Image, most: u32) -> image::Image {
    let longest = image.width.max(image.height);
    if longest <= most {
        return image;
    }
    let small = |side: u32| ((side as u64 * most as u64 / longest as u64) as u32).max(1);
    image.shrunk(small(image.width), small(image.height))
}

/// `longest` is how many pixels the longest side has to have.
pub(crate) fn decode(file: &[u8], longest: u32) -> Option<Decoded> {
    decoding(|| decode_here(file, longest))
}

fn decode_here(file: &[u8], longest: u32) -> Option<Decoded> {
    let _scope = scope("decode");
    let metadata = Metadata::parse(file)?;
    let picture = &*picture(file)?;
    if let Some(sensor) = sensor(file, picture, longest) {
        let _scope = scope("develop");
        let profile = profile(file, &metadata);
        let preview = Some((picture, profile.as_ref()));
        if let Ok(image) = develop::develop(&sensor, file, preview, longest, &|| false) {
            return Some(Decoded {
                image: image.oriented(metadata.orientation),
                // It is sRGB.
                profile: None,
                size: (metadata.width, metadata.height),
            });
        }
    }
    let small = image::decode_reduced(enough(picture, longest), longest);
    let image = small
        .or_else(|_| image::decode_reduced(picture, longest))
        .ok()
        .or_else(|| Some(heic::rescued(picture, &|_| 1, &|| false)?.to_rgb()))?;
    Some(Decoded {
        image: image.oriented(metadata.orientation),
        profile: profile(file, &metadata),
        size: (metadata.width, metadata.height),
    })
}

impl Context {
    /// The thumbnail of 256 pixels as it would be if the user had not changed the photo.
    pub(super) fn plain_thumb(&self, photo: PhotoId) -> Option<image::Image> {
        const LONGEST: u32 = 256;
        let file = read_once(&self.catalog.photo_path(photo).ok()?)?;
        let decoded = decode(&file, LONGEST)?;
        let size = ThumbSize::new(LONGEST)?.fit(decoded.size.0, decoded.size.1);
        let image = &decoded.image;
        let mut small = image.shrunk(size.0.min(image.width), size.1.min(image.height));
        if let Some(profile) = decoded.profile {
            profile.apply(&mut small);
        }
        Some(small)
    }

    pub(super) fn album_thumbnail(
        &self,
        target: Target,
        album: &dyn Album,
        id: &str,
    ) -> Option<Store> {
        let photos = self.catalog.snapshot().photos;
        let row = photos.position(target.photo)?;
        let whole = photos.whole(row);
        let longest = longest_for(&target.edit, whole, target.max.px());
        let image = album.image(id, longest, false)?;
        let mut size = whole;
        let largest = sizes(size, target.max).last().copied()?;
        if image.width < largest.0 || image.height < largest.1 {
            // Only a small version is on the device.
            size = (image.width, image.height);
        }
        // There is no file. This stands for the photo in its present state.
        let name = format!("{id} {}", target.source_key);
        let hash = content_hash(name.as_bytes());
        let profile = None;
        let decoded = Decoded {
            image,
            profile,
            size,
        };
        Some(store_of(target, decoded, hash))
    }

    /// If there is no picture of it, a sign stands for it.
    pub(super) fn video_thumbnail(
        &self,
        target: Target,
        path: &Path,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Option<Store> {
        let photos = self.catalog.snapshot().photos;
        let row = photos.position(target.photo)?;
        let whole = (photos.width[row], photos.height[row]);
        let longest = target.max.px();
        let started = Instant::now();
        let poster = decoding(|| Some(video::poster(path, longest, stop)));
        let poster = poster.unwrap_or_else(|| Err(Failure::Cannot("it is damaged".into())));
        let image = match poster {
            Ok(image) => image,
            Err(Failure::Cannot(reason)) => {
                info!("no picture of {}: {reason}", path.display());
                video::placeholder(whole, longest)
            }
            // Asked for again after the next start.
            Err(Failure::NotNow(reason)) => {
                if !stop() {
                    let name = path.file_name().unwrap_or_default().to_string_lossy();
                    let text = format!(
                        "There is no picture of the video {name} yet: {reason}. Memories tries \
                         again after the next start"
                    );
                    self.event(Event::PhotoProblem(text, target.photo, false));
                }
                return None;
            }
        };
        let decoded = started.elapsed();
        let hash = hash_file(path)?;
        let all = started.elapsed();
        debug!("picture of a video in {decoded:?}, and {all:?} with its hash");
        let mut size = whole;
        let largest = sizes(size, target.max).last().copied()?;
        if image.width < largest.0 || image.height < largest.1 {
            size = (image.width, image.height);
        }
        Some(Store {
            target,
            size,
            levels: image::thumbnails(&image, &sizes(size, target.max), None),
            hash,
            plain: None,
        })
    }

    /// The same picture as in its thumbnail, as sharp as it is.
    pub(super) fn video_original(
        &self,
        photo: PhotoId,
        path: &Path,
        px: u32,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Option<Original> {
        let most = self.max_original.load(Relaxed);
        let image = decoding(|| video::poster(path, px.min(most), stop).ok())?;
        Some(Original {
            photo,
            key: 0,
            width: image.width,
            height: image.height,
            orientation: 1,
            rgba: Rgba::from(&image).pixels,
            substitute: false,
            full: true,
        })
    }

    pub(super) fn album_original(
        &self,
        (photo, edit): (PhotoId, &Edit),
        (album, id): (&dyn Album, String),
        px: u32,
    ) -> Option<Original> {
        let photos = self.catalog.snapshot().photos;
        let row = photos.position(photo)?;
        let whole = photos.whole(row);
        let px = longest_for(edit, whole, px);
        let whole = whole.0.max(whole.1);
        let most = self.max_original.load(Relaxed);
        let wanted = px.min(whole).min(most);
        let image = decoding(|| album.image(&id, wanted, true))?;
        let longest = image.width.max(image.height);
        let image = match edit.is_none() {
            true => image,
            false => edited(&image, edit),
        };
        Some(Original {
            photo,
            key: 0,
            width: image.width,
            height: image.height,
            orientation: 1,
            rgba: Rgba::from(&image).pixels,
            substitute: false,
            // One smaller than asked for is all there is.
            full: longest >= whole.min(most) || longest < wanted,
        })
    }

    /// Tries one file of a picture after the other until one can be shown.
    pub(super) fn any_original(
        &self,
        photo: PhotoId,
        others: &[PhotoId],
        px: u32,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Option<Original> {
        let photos = self.catalog.snapshot().photos;
        let key = photos
            .position(photo)
            .map_or(0, |row| photos.picture_key(row));
        let edit = photos.edit(photo);
        drop(photos);
        let original = self.first_original((photo, &edit), others, px, stop)?;
        Some(Original { key, ..original })
    }

    pub(super) fn first_original(
        &self,
        (photo, edit): (PhotoId, &Edit),
        others: &[PhotoId],
        px: u32,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Option<Original> {
        let read = |path: &Path| read_cached(path).ok();
        if let Some(merged) = edit.merged.then(|| self.merged(photo)).flatten() {
            let edit = Edit {
                merged: false,
                ..*edit
            };
            let original = decoding(|| self.original((photo, &edit), &merged, px, stop));
            if original.is_some() || stop() {
                return original;
            }
        }
        for candidate in by_reach(&self.catalog.snapshot(), photo, others) {
            if stop() {
                return None;
            }
            let path = self.catalog.photo_path(candidate).ok();
            let inside = path.as_deref().map(|path| self.journal.enter("view", path));
            if matches!(inside, Some(None)) {
                continue;
            }
            let in_album = path.as_deref().and_then(|p| album::find(&self.album, p));
            if let Some(found) = in_album {
                // It may be a download that failed, which says nothing about it.
                match self.album_original((candidate, edit), found, px) {
                    None => continue,
                    Some(original) => {
                        return Some(Original {
                            photo,
                            substitute: candidate != photo,
                            ..original
                        });
                    }
                }
            }
            if let Some(path) = path.as_deref().filter(|path| is_video_file(path)) {
                match self.video_original(photo, path, px, stop) {
                    Some(original) => {
                        return Some(Original {
                            substitute: candidate != photo,
                            ..original
                        });
                    }
                    // That says nothing about the file: the system may not know its kind.
                    None if path.is_file() => {}
                    None => self.done(Command::FileGone(candidate)),
                }
                continue;
            }
            match path.and_then(|path| read(&path)) {
                None => self.done(Command::FileGone(candidate)),
                Some(file) => {
                    let original = decoding(|| self.original((photo, edit), &file, px, stop));
                    if let Some(original) = original {
                        let substitute = candidate != photo;
                        return Some(Original {
                            substitute,
                            ..original
                        });
                    }
                    if stop() {
                        return None;
                    }
                    self.found_unreadable(candidate);
                }
            }
            let raw = self.catalog.raw_path(candidate).ok().flatten();
            let file = raw.and_then(|path| read(&path));
            let original =
                file.and_then(|f| decoding(|| self.original((photo, edit), &f, px, stop)));
            if let Some(original) = original {
                return Some(Original {
                    substitute: true,
                    ..original
                });
            }
        }
        None
    }

    /// A photo that has copies was changed, and not for the better. It keeps the
    /// thumbnails of when it was good, and stays known as the same picture.
    pub(super) fn became_damaged(&self, photo: PhotoId, file: &[u8]) -> bool {
        let photos = self.catalog.snapshot().photos;
        let changed = |row: &usize| photos.content[*row] == 0 && photos.picture[*row] != 0;
        let known = photos.position(photo).filter(changed);
        if known.is_none() || self.reader.info(photo).is_none() {
            return false;
        }
        let health = health_of(file);
        if health != Some(Health::Damaged) {
            // Unreadable ones are noticed by whoever tries to decode them.
            return false;
        }
        if self.set_conditions(&photos, vec![(photo, Condition::Damaged)]) {
            self.done(Command::DamageFound);
        }
        true
    }

    /// Remembers it, so that another file takes the place of this one.
    pub(super) fn found_unreadable(&self, photo: PhotoId) {
        // A check that began when the file was still good may be faster.
        for _ in 0..3 {
            let known = self.catalog.snapshot().photos;
            let bad = |row: usize| known.condition[row] == Condition::Unreadable;
            if known.position(photo).is_none_or(bad) {
                return;
            }
            if self.set_conditions(&known, vec![(photo, Condition::Unreadable)]) {
                self.done(Command::DamageFound);
            }
        }
    }

    /// `known` is from before the files were read. Returns whether that makes a
    /// difference.
    pub(super) fn set_conditions(
        &self,
        known: &Columns,
        conditions: Vec<(PhotoId, Condition)>,
    ) -> bool {
        let found = conditions.into_iter().filter_map(|(photo, condition)| {
            let row = known.position(photo)?;
            let before = known.condition[row];
            (before != condition).then_some(Found {
                photo,
                source_key: known.source_key[row],
                before,
                condition,
            })
        });
        let found: Vec<Found> = found.collect();
        if found.is_empty() {
            return false;
        }
        let new = found
            .iter()
            .any(|found| found.condition.is_bad() && !found.before.is_bad());
        // Good and unknown ones are treated alike.
        let matters = found
            .iter()
            .any(|found| found.condition.is_bad() || found.before.is_bad());
        if let Err(error) = self.catalog.set_conditions(found).wait() {
            self.out.fault(error);
            return false;
        }
        if new {
            let photos = self.catalog.snapshot().photos;
            let bad = photos.condition.iter().filter(|c| c.is_bad()).count();
            self.event(Event::Damaged(bad));
        }
        matters
    }

    pub(super) fn original(
        &self,
        (photo, changes): (PhotoId, &Edit),
        file: &[u8],
        px: u32,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Option<Original> {
        let metadata = Metadata::parse(file)?;
        let px = longest_for(changes, (metadata.width, metadata.height), px);
        let picture = &*picture(file)?;
        let whole = metadata.width.max(metadata.height);
        let most = self.max_original.load(Relaxed);
        // A JPEG too large for the GPU is decoded at a size that is not, which
        // is much faster than shrinking all of it.
        let mut fitting = whole;
        while fitting > most {
            fitting = fitting.div_ceil(2);
        }
        let sensor = sensor(file, picture, px.min(fitting));
        let developed = sensor.map(|sensor| {
            let _scope = scope("develop");
            let profile = profile(file, &metadata);
            let preview = Some((picture, profile.as_ref()));
            let crew = memories_scheduler::Crew::take(2);
            let half = || std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2));
            let threads = crew.as_ref().map_or_else(half, |crew| crew.threads());
            let split = |count: usize, run: &(dyn Fn(usize) + Sync)| {
                memories_scheduler::split(threads, count, run);
            };
            develop::develop_rgba(&sensor, file, preview, px.min(fitting), stop, &split)
        });
        // If that is not possible, there is nothing better than the preview.
        let failed = matches!(developed, Some(Err(_)));
        let developed = developed.and_then(Result::ok);
        if stop() {
            return None;
        }
        // It has the right colors already.
        let ready = developed.is_some();
        // Everything is decoded in any case. To give less of it would only mean to do the same
        // again as soon as the user zooms in further.
        let least = |[width, height]: [u32; 2]| {
            let small = width as u64 * height as u64 <= WHOLE_AT_ONCE;
            match !ready && !image::reduces(picture) && small {
                true => px.max(whole),
                false => px,
            }
        };
        // Halve as long as enough pixels remain.
        let divisor = |size: [u32; 2]| {
            let (longest, px) = (size[0].max(size[1]), least(size));
            let mut divisor = 1;
            while longest / (divisor * 2) >= px || longest / divisor > most {
                divisor *= 2;
            }
            divisor
        };
        let mut image = match developed {
            Some(image) => image,
            None => quickly(picture, px.min(fitting))
                .or_else(|| heic::by_card(picture, &divisor, stop))
                .or_else(|| tiled(picture, &divisor))
                .or_else(|| image::decode_rgba(picture, px.min(fitting)).ok())
                .or_else(|| heic::rescued(picture, &divisor, stop))?,
        };
        if image::is_heic(picture) && heic::wants_trial() {
            self.done(Command::TryHeic(photo));
        }
        if stop() {
            return None;
        }
        let divisor = divisor([image.width, image.height]);
        if divisor > 1 {
            let crew = memories_scheduler::Crew::take(2);
            image = image.reduced(divisor, &|count, run| match &crew {
                Some(crew) => crew.split(count, run),
                None => (0..count).for_each(run),
            });
        }
        if let Some(profile) = profile(file, &metadata).filter(|_| !ready) {
            recolor(&profile, &mut image);
        }
        let longest = image.width.max(image.height);
        // Drawing turns it, which costs nothing.
        let mut orientation = metadata.orientation.clamp(1, 8);
        if !changes.is_none() {
            // Everything that is shown is in the pixels then.
            let whole = image.to_rgb().oriented(orientation);
            image = Rgba::from(&edited(&whole, changes));
            orientation = 1;
        }
        Some(Original {
            photo,
            key: 0,
            width: image.width,
            height: image.height,
            orientation,
            rgba: image.pixels,
            substitute: false,
            full: failed || longest >= whole || longest * 2 > most,
        })
    }
}
