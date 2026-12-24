//! Jobs that run on scheduler workers.

use crate::coordinator::Command;
use crate::scene::{self, Built};
use crate::{Event, Original, Waker};
use memories_catalog::{Catalog, Error, NewPhoto, Snapshot};
use memories_cluster::{layout_name, Criterion};
use memories_codec::image;
use memories_core::{FolderId, PhotoId, ThumbSize};
use memories_ingest::{compare, read_metadata, scan, FoundFile, Metadata};
use memories_scheduler::{Job, Lane, Task};
use memories_thumbdb::{stored_sizes, Reader, ThumbDb};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};

/// Photo files larger than this are not opened.
const MAX_FILE: u64 = 1 << 30;
/// Longest side of a decoded original. All GPUs support this texture size.
const MAX_ORIGINAL: u32 = 8192;

#[derive(Clone)]
pub(crate) struct Events {
    pub sender: Sender<Event>,
    pub waker: Waker,
}

impl Events {
    pub fn send(&self, event: Event) {
        let _ = self.sender.send(event);
        (self.waker)();
    }
}

pub(crate) type Slots = Arc<Vec<(PhotoId, u32)>>;

pub(crate) enum Work {
    Scan(FolderId),
    Metadata(FolderId, Vec<FoundFile>),
    Layout {
        snapshot: Snapshot,
        criteria: Vec<Criterion>,
        /// `None` reads them from the catalog.
        slots: Option<Slots>,
        epoch: u32,
        max: ThumbSize,
    },
    Thumbnail(PhotoId, u64, ThumbSize),
    Original {
        photo: PhotoId,
        px: u32,
        cancelled: Arc<AtomicBool>,
    },
}

/// Finished thumbnails on their way to the disk.
pub(crate) struct Store {
    photo: PhotoId,
    source_key: u64,
    size: (u32, u32),
    max: ThumbSize,
    levels: Vec<Vec<u8>>,
}

/// What jobs need. Shared by all workers.
pub(crate) struct Context {
    pub catalog: Arc<Catalog>,
    pub reader: Reader,
    pub store: Lane<Store>,
    pub commands: Mutex<Sender<Command>>,
    pub events: Mutex<Events>,
    pub watcher: Mutex<Option<RecommendedWatcher>>,
}

impl Context {
    fn done(&self, command: Command) {
        let commands = self.commands.lock();
        let _ = commands
            .unwrap_or_else(PoisonError::into_inner)
            .send(command);
    }

    fn event(&self, event: Event) {
        let events = self.events.lock();
        events.unwrap_or_else(PoisonError::into_inner).send(event);
    }

    pub fn run(&self, job: Job<Work>) {
        let cancelled = || job.is_cancelled();
        match &job.item {
            Work::Scan(folder) => self.scan(*folder, &cancelled),
            Work::Metadata(folder, files) => {
                let result = self.metadata(*folder, files, &cancelled);
                self.done(Command::MetadataRead(files.len(), result));
            }
            Work::Layout {
                snapshot,
                criteria,
                slots,
                epoch,
                max,
            } => {
                let slots = slots.clone().unwrap_or_else(|| {
                    let saved = self.catalog.slots(&layout_name(criteria));
                    Arc::new(saved.unwrap_or_default())
                });
                let Built { scene, missing } = scene::build(
                    snapshot.clone(),
                    criteria.clone(),
                    &slots,
                    *epoch,
                    *max,
                    &self.reader,
                );
                self.done(Command::LayoutReady {
                    scene: Arc::new(scene),
                    slots,
                    missing,
                });
            }
            Work::Thumbnail(photo, source_key, max) => {
                let made = self.guarded(|| self.thumbnail(*photo, *source_key, *max));
                match made {
                    Some(store) => {
                        let task = Task::new(job.priority, store);
                        // Fails only while shutting down.
                        let _ = self.store.submit_blocking(task);
                    }
                    None => self.done(Command::ThumbFailed(*photo)),
                }
            }
            Work::Original {
                photo,
                px,
                cancelled,
            } => {
                let stop = || cancelled.load(Relaxed) || job.is_cancelled();
                let original = self.guarded(|| self.original(*photo, *px, &stop));
                match original {
                    Some(original) => self.event(Event::Original(original)),
                    None if stop() => {}
                    None => self.event(Event::Unreadable(*photo)),
                }
                self.done(Command::OriginalDone(*photo, *px));
            }
        }
    }

    /// Photo files are untrusted. A decoder that panics counts as a failure of
    /// that photo, and is still reported, so nothing waits for it forever.
    fn guarded<T>(&self, run: impl FnOnce() -> Option<T>) -> Option<T> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).unwrap_or(None)
    }

    fn scan(&self, folder: FolderId, cancelled: &dyn Fn() -> bool) {
        let result = self.try_scan(folder, cancelled);
        let (files, lone_raw) = match result {
            Ok(found) => found,
            // The folder was removed while its scan was waiting.
            Err(Error::NotFound) => Default::default(),
            Err(error) => {
                self.event(Event::Problem(error.to_string()));
                Default::default()
            }
        };
        self.done(Command::Scanned {
            folder,
            files,
            lone_raw,
        });
    }

    fn try_scan(
        &self,
        folder: FolderId,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(Vec<FoundFile>, usize), Error> {
        let snapshot = self.catalog.snapshot();
        let entry = snapshot.folder(folder).ok_or(Error::NotFound)?;
        let known = self.catalog.files(folder)?;
        let found = scan(&entry.path, cancelled);
        if cancelled() {
            return Ok(Default::default());
        }
        let lone_raw = found.lone_raw;
        let changes = compare(found, &known);
        if changes.offline != entry.offline {
            self.catalog
                .set_folder_offline(folder, changes.offline)
                .wait()?;
        }
        if !changes.gone.is_empty() {
            self.catalog.set_missing(changes.gone, true).wait()?;
        }
        if !changes.returned.is_empty() {
            self.catalog.set_missing(changes.returned, false).wait()?;
        }
        if !changes.offline {
            let mut watcher = self.watcher.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(watcher) = watcher.as_mut() {
                // Watching is a convenience; some network drives do not support it.
                let _ = watcher.watch(&entry.path, RecursiveMode::Recursive);
            }
        }
        Ok((changes.updated, lone_raw))
    }

    /// Returns how many files could not be read.
    fn metadata(
        &self,
        folder: FolderId,
        files: &[FoundFile],
        cancelled: &dyn Fn() -> bool,
    ) -> usize {
        let snapshot = self.catalog.snapshot();
        let Some(root) = snapshot.folder(folder).map(|f| f.path.clone()) else {
            return 0;
        };
        let mut photos = Vec::with_capacity(files.len());
        for file in files {
            if cancelled() {
                return 0;
            }
            let read = || read_metadata(&root.join(&file.path)).ok();
            if let Some(metadata) = self.guarded(read) {
                photos.push(new_photo(file, metadata));
            }
        }
        let failed = files.len() - photos.len();
        if let Err(error) = self.catalog.put_photos(folder, photos).wait() {
            self.event(Event::Problem(error.to_string()));
        }
        failed
    }

    fn thumbnail(&self, photo: PhotoId, source_key: u64, max: ThumbSize) -> Option<Store> {
        let decoded = self.decode(photo)?;
        let size = (decoded.width, decoded.height);
        let sizes: Vec<_> = stored_sizes(size.0, size.1, max)
            .map(|s| s.fit(size.0, size.1))
            .collect();
        Some(Store {
            photo,
            source_key,
            size,
            max,
            levels: image::thumbnails(&decoded, &sizes),
        })
    }

    fn original(&self, photo: PhotoId, px: u32, stop: &dyn Fn() -> bool) -> Option<Original> {
        if stop() {
            return None;
        }
        let decoded = self.decode(photo)?;
        if stop() {
            return None;
        }
        let longest = decoded.width.max(decoded.height);
        // Halve as long as enough pixels remain.
        let mut divisor = 1;
        while longest / (divisor * 2) >= px || longest / divisor > MAX_ORIGINAL {
            divisor *= 2;
        }
        let reduced = decoded.shrunk(
            (decoded.width / divisor).max(1),
            (decoded.height / divisor).max(1),
        );
        let pixels = reduced.rgb.chunks_exact(3);
        Some(Original {
            photo,
            width: reduced.width,
            height: reduced.height,
            rgba: pixels.flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
            full: divisor == 1 || longest / divisor * 2 > MAX_ORIGINAL,
        })
    }

    /// Reads and decodes a photo file, upright.
    fn decode(&self, photo: PhotoId) -> Option<image::Image> {
        let file = read_file(&self.catalog.photo_path(photo).ok()?)?;
        let orientation = Metadata::parse(&file).map_or(1, |m| m.orientation);
        Some(image::decode(&file).ok()?.oriented(orientation))
    }
}

fn read_file(path: &Path) -> Option<Vec<u8>> {
    let file = std::fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    if length > MAX_FILE {
        return None;
    }
    let mut bytes = Vec::with_capacity(length as usize);
    file.take(MAX_FILE).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

fn new_photo(file: &FoundFile, metadata: Metadata) -> NewPhoto {
    NewPhoto {
        path: file.path.clone(),
        raw_path: file.raw_path.clone(),
        file_size: file.file_size,
        modified: file.modified,
        taken: metadata.taken,
        device: metadata.device,
        width: metadata.width,
        height: metadata.height,
    }
}

/// Handler of the storage lane, which has one worker.
pub(crate) fn store(
    db: &Mutex<ThumbDb>,
    jobs: Vec<Job<Store>>,
    commands: &Mutex<Sender<Command>>,
    events: &Mutex<Events>,
) {
    let mut db = db.lock().unwrap_or_else(PoisonError::into_inner);
    let photos: Vec<PhotoId> = jobs.iter().map(|job| job.item.photo).collect();
    let mut result = Ok(());
    for job in &jobs {
        let item = &job.item;
        let levels: Vec<&[u8]> = item.levels.iter().map(Vec::as_slice).collect();
        let put = db.put(item.photo, item.source_key, item.size, item.max, &levels);
        result = result.and(put);
    }
    let result = result.and(db.commit());
    let stored = match result {
        Ok(()) => photos.into_iter().map(Command::ThumbStored).collect(),
        Err(error) => {
            let events = events.lock().unwrap_or_else(PoisonError::into_inner);
            events.send(Event::Problem(error.to_string()));
            photos
                .into_iter()
                .map(Command::ThumbFailed)
                .collect::<Vec<_>>()
        }
    };
    let commands = commands.lock().unwrap_or_else(PoisonError::into_inner);
    for command in stored {
        let _ = commands.send(command);
    }
}
