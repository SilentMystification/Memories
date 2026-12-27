//! Jobs that run on scheduler workers.

use crate::album::{self, Album, AlbumPhoto};
use crate::bring::{self, Bring, Brought, ImportFolders, Shot};
use crate::cameras::{self, Camera, Copied};
use crate::coordinator::Command;
use crate::disk::{content_hash, hash_file, read_cached, read_once, real_path};
use crate::drives;
use crate::duplicates::{self, DuplicateSet};
use crate::export::{self, Export, ExportFormat};
use crate::gather;
use crate::gpu_import::{self, Hands, Prepared};
use crate::habits::Habits;
use crate::heic;
use crate::lenses::NoLens;
use crate::lightroom::{self, Outcome};
use crate::looking::{self, Gallery, OpenLooker};
use crate::people::{self, guess_people, Eyes, FaceModelNews, OpenFaces, PeopleGuess};
use crate::phones;
use crate::possible::{self, Compared};
use crate::prune::{self, Bin, Moved, OpenBin, Refusal};
use crate::reading::{self, Desk, OpenReader};
use crate::review::{self, Records, Removal, Step};
use crate::scene::{self, Built, Request};
use crate::search;
use crate::stats::Sampler;
use crate::stereo;
use crate::things::{place_keys, spots, Facts, Searches};
use crate::trips::Trips;
use crate::unfinished;
use crate::video;
use crate::volumes::{locate, volume_of, ListVolumes, Place};
use crate::FaceModel;
use crate::{Event, Original, Pins, Scene, Update, ViewId, Waker, BACKUPS, PROFILES};
use memories_catalog::Unseen;
use memories_catalog::{backup, Source as Origin, NO_DATE};
use memories_catalog::{
    Batch, Catalog, Columns, Condition, ContentHash, Error, FileRecord, Folder, Found, Known,
    Located, NewPhoto, RawFile, Relink, Snapshot,
};
use memories_cluster::{layout_name, Criterion, Places, Slot};
use memories_codec::color::Profile;
use memories_codec::develop::{self, Sensor};
use memories_codec::edit;
use memories_codec::encode::quality_of_jpeg;
use memories_codec::image::{self, Health, Rgba};
use memories_codec::jpeg::{cpu, entropy, Header};
use memories_codec::{mpo, raw};
use memories_core::{Edit, FolderId, PhotoId, ThumbSize};
use memories_ingest::{
    compare, is_video, read_metadata, scan_counting, scan_files, FoundFile, Metadata, Scan,
};
use memories_log::{debug, error, info, log_enabled, trace, warn, Level};
use memories_online::update::Release;
use memories_online::Online;
use memories_profile::scope;
use memories_scheduler::{Job, Lane, Task};
use memories_thumbdb::{stored_sizes, Reader, ThumbDb};
use memories_video::Failure;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

/// Longest side of a decoded original, unless the UI can show more. All GPUs
/// support this texture size.
pub(crate) const MAX_ORIGINAL: u32 = 8192;

#[derive(Clone)]
pub(crate) struct Events {
    pub sender: Sender<Event>,
    pub waker: Waker,
}

impl Events {
    pub fn send(&self, event: Event) {
        note(&event);
        let _ = self.sender.send(event);
        (self.waker)();
    }
}

/// Everything that the user is told is in the log, too.
fn note(event: &Event) {
    match event {
        Event::Fatal(text) => error!("{text}"),
        Event::Problem(text) | Event::Warning(text) | Event::Critical(text) => warn!("{text}"),
        Event::Importer(text) => info!("{text}"),
        Event::Unreadable(photo) => warn!("photo {} cannot be opened", photo.0),
        Event::Lightroom(news) => info!("Lightroom: {news:?}"),
        Event::Brought(how, result) => info!("import, {how:?}: {result:?}"),
        Event::Exported(format, result) => info!("export, {format:?}: {result:?}"),
        Event::DuplicatesFound(count, open) => {
            info!("{count} pictures have copies, {open} pairs may be the same");
        }
        Event::Removed(result) => info!("removal of duplicates: {result:?}"),
        Event::Scene(view, scene) => debug!("view {view} has {} photos", scene.base.len()),
        Event::Progress(progress) => trace!("{progress:?}"),
        _ => {}
    }
}

/// Reports changes in the folders. `None` if the system cannot do that.
pub(crate) type Watched = Arc<Mutex<Option<RecommendedWatcher>>>;

/// Sorted.
pub(crate) type Slots = Arc<Vec<Slot>>;

/// Where places of groups are saved. Every spacing has its own, so that going back
/// to one brings everything back. Slots are the same for all.
pub(crate) fn places_name(criteria: &[Criterion], spacing: u8) -> String {
    let name = layout_name(criteria);
    match spacing {
        100 => name,
        _ => format!("{name}@{spacing}"),
    }
}

/// The places of one spacing for use at another.
fn scaled(places: &Places, from: u8, to: u8) -> Places {
    let by = to as f32 / from as f32;
    let groups = places.iter();
    groups
        .map(|(name, at)| (*name, at.map(|v| v * by)))
        .collect()
}

/// What a layout has to keep: where photos are in their groups, and where those
/// groups are.
pub(crate) type Kept = (Slots, Arc<Places>);

/// Milliseconds the last original took, and its size.
pub(crate) type LastOriginal = Arc<Mutex<Option<(f32, u32, u32)>>>;

pub(crate) enum Work {
    /// Measures for the debug overlay.
    Sample(Arc<Mutex<Option<Sampler>>>),
    /// Writes down what was recorded.
    SaveProfile,
    /// Also into this folder. `true` if the user has asked for it.
    BackUp(Option<PathBuf>, bool),
    /// `true` if the user has just added it.
    Scan(FolderId, bool, Batch),
    Metadata(FolderId, Vec<FoundFile>, Batch),
    /// Lists what has to be done to add these files and folders.
    /// With the process that has begun it, if that was an earlier one.
    /// The last one is a process that has not finished it.
    Plan(Vec<PathBuf>, (Bring, ImportFolders), PathBuf, Option<u32>),
    /// Removes what a process has left incomplete in this folder.
    ClearUp(PathBuf, u32),
    /// Copies these photos, or moves them.
    Bring(Vec<Shot>, Bring, PathBuf),
    /// Writes a copy of a photo.
    Export(PhotoId, Arc<Export>),
    Layout {
        request: Request,
        slots: Option<Slots>,
        places: Option<Arc<Places>>,
        /// Where groups are at another spacing, in percent. They start from
        /// there if they have not been shown at this one yet.
        other: Option<(Arc<Places>, u8)>,
    },
    /// Merges photos with different exposures, from the darkest to the brightest, for the one
    /// that is shown for them.
    Merge(PhotoId, Vec<PhotoId>),
    /// Whether the drives of missing folders are back.
    Drives,
    /// Searches the folder of a photo, and all others that are missing.
    /// Downloads this model for faces, unless it is stopped.
    FetchFaceModel(String, Arc<AtomicBool>),
    /// Loads this model, or puts away the one that is loaded.
    OpenFaces(Option<String>),
    /// See which graphics cards there are.
    FindCards,
    /// See [`crate::heic`].
    TryHeic(PhotoId),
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
    /// Looks for faces in the next photos after this one, except in files that are not shown.
    FindUnseen(PhotoId, Arc<Scene>),
    /// One photo for each job, so that several processors can look at once.
    Faces(Unseen),
    GuessPeople,
    /// Asks for a version newer than this one. `true` if the user waits for the answer.
    LookForUpdate(String, bool),
    /// Puts a version in the place of this file, unless it is stopped.
    InstallUpdate(Release, PathBuf, Arc<AtomicBool>),
    /// Backs up the library before these changes.
    BackUpForMerges(Vec<memories_catalog::Step>),
    /// Looks for searches that find something, today being this day.
    Examples(Box<Snapshot>, i64, Habits),
    FindOriginal(PhotoId),
    /// Looks what is known about the lenses of photos. `true` only to tell the editor.
    Lenses(Vec<PhotoId>, bool),
    /// `true` to look also for what may be the same picture.
    Duplicates(Snapshot, bool),
    /// Shows how two photos differ.
    Compare([PhotoId; 2]),
    /// Lists the files of pictures with duplicates, or of that of one photo.
    Review(Option<PhotoId>),
    /// Looks for cameras. With the ones that are known to be connected.
    Cameras(Vec<String>),
    World,
    Pins(ViewId, Arc<Scene>),
    /// The files that can go because a better one of the same picture stays.
    ChooseRemovals,
    /// What is outside of this folder. To tell the user, or to move it there.
    Spread(PathBuf, bool),
    /// Whether the disks of these folders have enough space left.
    Space(Vec<PathBuf>),
    /// Decides once more whether these files can go. `true` if only identical ones can.
    PlanRemoval(Vec<Removal>, bool),
    /// Moves files to the recycle bin.
    Remove(Arc<Vec<Step>>),
    /// Looks for damage in these files.
    Check(Vec<PhotoId>),
    /// Looks for news in catalogs of Lightroom, in all or only in those that changed.
    Lightroom(Vec<Origin>, bool),
    /// Hashes some RAW files of photos after this one.
    HashRaw(PhotoId),
    /// Looks where some photos after this one were taken.
    Locate(PhotoId),
    Thumbnail {
        photo: PhotoId,
        source_key: u64,
        edit: Edit,
        max: ThumbSize,
        /// A GPU could not do it.
        cpu_only: bool,
    },
    Original {
        photo: PhotoId,
        /// Other files of the same picture, the best first.
        others: Vec<PhotoId>,
        px: u32,
        cancelled: Arc<AtomicBool>,
    },
    /// All of a photo without what the user changed, for changing it.
    Plain(PhotoId, u32),
    /// Files and the date to write into each, which the user has confirmed.
    WriteTimes(Vec<(PathBuf, i64)>),
    RestoreTimes,
    /// Reads the first of these files that has pictures for both eyes.
    Stereo(Vec<PhotoId>),
    OpenVideo(PhotoId),
    /// Where the files of these photos are.
    Files(ViewId, Vec<PhotoId>),
    /// The same, but as JPEG.
    AsJpeg(ViewId, Vec<PhotoId>, Export),
}

impl Work {
    /// For recordings of the speed.
    pub fn name(&self) -> &'static str {
        match self {
            Work::Sample(_) => "measure the computer",
            Work::SaveProfile => "save the recording",
            Work::BackUp(..) | Work::BackUpForMerges(_) => "backup",
            Work::Scan(..) => "scan a folder",
            Work::Metadata(..) => "read metadata",
            Work::Plan(..) => "plan an import",
            Work::ClearUp(..) => "clear up",
            Work::Bring(..) => "copy photos",
            Work::Export(..) => "export",
            Work::Layout { .. } => "layout",
            Work::Drives => "look for drives",
            Work::FetchFaceModel(..) => "fetch a model",
            Work::OpenFaces(_) => "load models",
            Work::FindCards => "look for graphics cards",
            Work::TryHeic(_) => "compare decoders",
            Work::ForgetFaces => "forget faces",
            Work::OpenTexts(_) => "load texts",
            Work::FindUnread(..) => "look for photos to read",
            Work::ReadText(_) => "read text",
            Work::ForgetTexts => "forget texts",
            Work::FetchLookModel(..) => "fetch a model",
            Work::OpenLooks(_) => "load the search model",
            Work::FindUnsighted(..) => "look for photos to see",
            Work::LookAt(_) => "see what a photo shows",
            Work::ForgetLooks => "forget what photos show",
            Work::FindUnseen(..) => "look for photos with faces to find",
            Work::Faces(..) => "look for faces",
            Work::GuessPeople => "guess people",
            Work::LookForUpdate(..) => "look for a new version",
            Work::InstallUpdate(..) => "install a new version",
            Work::Examples(..) => "suggest searches",
            Work::FindOriginal(_) => "look for a missing original",
            Work::Lenses(..) => "look for lenses",
            Work::Merge(..) => "merge exposures",
            Work::Compare(_) => "compare two photos",
            Work::Duplicates(..) => "find duplicates",
            Work::Review(_) => "review duplicates",
            Work::Cameras(_) => "look for cameras",
            Work::World => "read the map",
            Work::Pins(..) => "places of photos",
            Work::ChooseRemovals => "choose duplicates",
            Work::Spread(..) => "look for photos in other folders",
            Work::Space(_) => "look at the free space",
            Work::PlanRemoval(..) => "plan the removal of duplicates",
            Work::Remove(_) => "remove duplicates",
            Work::Check(_) => "check for damage",
            Work::Lightroom(..) => "Lightroom",
            Work::HashRaw(_) => "hash RAW files",
            Work::Locate(_) => "read locations",
            Work::Thumbnail { .. } => "thumbnail",
            Work::Original { .. } => "original",
            Work::Plain(..) => "photo to change",
            Work::WriteTimes(_) => "write dates into files",
            Work::RestoreTimes => "put old dates back",
            Work::Stereo(_) => "3D",
            Work::OpenVideo(_) => "open a video",
            Work::Files(..) => "look for the files of photos",
            Work::AsJpeg(..) => "make JPEG files",
        }
    }
}

/// All files of a picture, those first that can be read now. Asking a drive that is not
/// connected can take very long, for example in a network.
fn by_reach(snapshot: &Snapshot, photo: PhotoId, others: &[PhotoId]) -> Vec<PhotoId> {
    let photos = &snapshot.photos;
    let away = |file: &PhotoId| {
        let row = photos.position(*file);
        let folder = row.and_then(|row| snapshot.folder(photos.folder[row]));
        folder.is_none_or(|folder| folder.offline)
    };
    let mut files: Vec<PhotoId> = [photo].iter().chain(others).copied().collect();
    files.sort_by_key(away);
    files
}

/// See [`Work::FindOriginal`].
pub(crate) struct Searched {
    pub folder: FolderId,
    pub path: PathBuf,
    pub back: bool,
    pub moved: Vec<(FolderId, PathBuf)>,
}

/// Finished thumbnails on their way to the disk.
pub(crate) struct Store {
    target: Target,
    /// Of what is shown.
    size: (u32, u32),
    levels: Vec<Vec<u8>>,
    hash: ContentHash,
    /// The fingerprint of the photo without changes, if it has any.
    plain: Option<u128>,
}

impl Store {
    pub fn photo(&self) -> PhotoId {
        self.target.photo
    }
}

/// What jobs need. Shared by all workers.
pub(crate) struct Context {
    /// The folder of the library.
    pub library: PathBuf,
    pub catalog: Arc<Catalog>,
    pub reader: Reader,
    pub store: Lane<Store>,
    pub hands: Arc<Hands>,
    pub gpus: Lane<GpuJob>,
    pub commands: Mutex<Sender<Command>>,
    pub events: Mutex<Events>,
    pub watcher: Watched,
    /// Longest side of a decoded original.
    pub max_original: Arc<AtomicU32>,
    pub last_original: LastOriginal,
    pub album: Option<Arc<dyn Album>>,
    pub volumes: ListVolumes,
    /// Only those that can be taken away.
    pub removable: ListVolumes,
    pub phones: Arc<dyn memories_phone::Phones>,
    pub bin: OpenBin,
    pub desk: Arc<Desk>,
    pub open_reader: OpenReader,
    pub gallery: Arc<Gallery>,
    pub open_looker: OpenLooker,
    pub open_faces: OpenFaces,
    /// The models for faces, while the user wants them to be used.
    pub eyes: Mutex<Option<Arc<Eyes>>>,
    /// See [`crate::Progress::found`].
    pub found: Arc<AtomicUsize>,
    /// See [`crate::Progress::file`].
    pub file: Arc<Mutex<String>>,
}

/// What the review of duplicates needs.
struct Lookup<'a> {
    catalog: &'a Catalog,
    bin: RefCell<Result<Box<dyn Bin>, String>>,
}

impl Records for Lookup<'_> {
    fn files(&self, folder: FolderId) -> Vec<FileRecord> {
        self.catalog.files(folder).unwrap_or_default()
    }

    fn raw_files(&self, size: u64) -> Vec<Known> {
        self.catalog.same_raw_size(size).unwrap_or_default()
    }

    fn refuses(&self, folder: &Folder) -> Option<String> {
        match &mut *self.bin.borrow_mut() {
            Ok(bin) => bin.takes(&folder.path, 0).err(),
            Err(why) => Some(why.clone()),
        }
    }
}

/// Photos of which only the size is known, because their thumbnails are not made
/// yet.
fn unhashed_sizes(snapshot: &Snapshot) -> HashMap<u64, Vec<PhotoId>> {
    let photos = &snapshot.photos;
    let mut out: HashMap<u64, Vec<PhotoId>> = HashMap::new();
    for row in (0..photos.len()).filter(|&row| photos.content[row] == 0 && !photos.missing[row]) {
        out.entry(photos.file_size[row])
            .or_default()
            .push(photos.id[row]);
    }
    out
}

/// Whether anything that was found is known, by name and size. A folder of which
/// nothing is known yet cannot be wrong.
fn shares_a_file(found: &Scan, known: &[FileRecord]) -> bool {
    // The folder itself could not be read.
    if found.unreadable.iter().any(String::is_empty) {
        return false;
    }
    let known: HashSet<_> = known.iter().map(|f| (&f.path, f.file_size)).collect();
    let mut found = found.files.iter();
    known.is_empty() || found.any(|file| known.contains(&(&file.path, file.file_size)))
}

impl Context {
    /// Tells the user what is being worked on.
    fn begins(&self, file: &Path) {
        memories_scheduler::alive();
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        *self.file.lock().unwrap_or_else(PoisonError::into_inner) = name.into_owned();
    }

    /// Not if somebody else has answered in the meantime, see [`crate::failing`].
    fn done(&self, command: Command) {
        memories_scheduler::alive();
        if memories_scheduler::is_given_up() {
            return;
        }
        let commands = self.commands.lock();
        let _ = commands
            .unwrap_or_else(PoisonError::into_inner)
            .send(command);
    }

    fn event(&self, event: Event) {
        memories_scheduler::alive();
        if memories_scheduler::is_given_up() {
            return;
        }
        let events = self.events.lock();
        events.unwrap_or_else(PoisonError::into_inner).send(event);
    }

    pub fn run(&self, job: Job<Work>) {
        let _scope = scope(job.item.name());
        let started = log_enabled!(Level::Trace).then(Instant::now);
        self.work(&job);
        if let Some(started) = started {
            trace!("{} took {:?}", job.item.name(), started.elapsed());
        }
    }

    fn work(&self, job: &Job<Work>) {
        let cancelled = || job.is_cancelled();
        match &job.item {
            Work::FetchFaceModel(id, stop) => {
                let news = self.fetch_face_model(memories_faces::model(id), stop);
                self.done(Command::FaceModelFetched(id.clone(), news));
            }
            Work::OpenFaces(model) => {
                // The old ones go first, so that not both need memory.
                *self.eyes.lock().unwrap_or_else(PoisonError::into_inner) = None;
                if let Some(model) = model {
                    let model = memories_faces::model(model);
                    self.done(Command::FacesOpened(self.open_eyes(model)));
                }
            }
            Work::FindCards => {
                let cards = self.guarded(|| Some(memories_gpu::Gpu::cards()));
                self.event(Event::Cards(cards.unwrap_or_default()));
            }
            Work::TryHeic(photo) => {
                let file = self.catalog.photo_path(*photo).ok();
                let file = file.and_then(|path| read_cached(&path).ok());
                if let Some(file) = file.filter(|file| image::is_heic(file)) {
                    let crew = memories_scheduler::Crew::take(2);
                    let threads = crew.as_ref().map_or(1, |crew| crew.threads());
                    heic::compare(&file, threads, &cancelled);
                }
            }
            Work::OpenTexts(more) => self.done(Command::TextsOpened(self.open_texts(*more))),
            Work::FindUnread(after, scene) => {
                let desk = self.desk.clone();
                let has = move |photo: PhotoId, key| desk.has_read(photo, key);
                let (found, after) = self.find_new(*after, scene, &cancelled, &has);
                self.done(Command::UnreadFound(found, after));
            }
            Work::ReadText(photo) => {
                self.guarded(|| self.read_text(photo));
                self.done(Command::TextRead);
            }
            Work::ForgetTexts => {
                let result = self.desk.forget(&self.library);
                self.done(Command::TextsForgotten(result));
            }
            Work::FetchLookModel(id, stop) => {
                let news = self.fetch_look_model(id, stop);
                self.done(Command::LookModelFetched(news));
            }
            Work::OpenLooks(model) => {
                let result = self.open_looks(model.as_deref());
                self.done(Command::LooksOpened(result));
            }
            Work::FindUnsighted(after, scene) => {
                let gallery = self.gallery.clone();
                let has = move |photo: PhotoId, key| gallery.has_seen(photo, key);
                let (found, after) = self.find_new(*after, scene, &cancelled, &has);
                self.done(Command::UnsightedFound(found, after));
            }
            Work::LookAt(photo) => {
                self.guarded(|| self.look_at(photo));
                self.done(Command::PhotoSeen);
            }
            Work::ForgetLooks => {
                let result = self.gallery.forget(&self.library);
                self.done(Command::LooksForgotten(result));
            }
            Work::ForgetFaces => {
                let result = self.forget_faces();
                self.done(Command::FacesForgotten(result));
            }
            Work::FindUnseen(after, scene) => {
                let found = self.guarded(|| Some(self.find_unseen(*after, scene)));
                let (photos, after) = found.unwrap_or_default();
                self.done(Command::UnseenFound(photos, after));
            }
            Work::Faces(photo) => {
                let new = self.guarded(|| self.look_for_faces(photo));
                self.done(Command::FacesLooked(new.unwrap_or(false)));
            }
            Work::GuessPeople => {
                let found = self.guarded(|| {
                    let eyes = self.eyes()?;
                    let snapshot = self.catalog.snapshot();
                    let faces = &snapshot.photos.faces;
                    let guesses = guess_people(&eyes, faces, &snapshot.fields, &cancelled)?;
                    let looked = self.catalog.seen_faces().unwrap_or_default();
                    Some(Arc::new(PeopleGuess { guesses, looked }))
                });
                self.done(Command::PeopleGuessed(found));
            }
            Work::LookForUpdate(this, asked) => {
                let found = Online::new().newer(this);
                self.done(Command::LookedForUpdate(found.is_ok()));
                match found {
                    Ok(Some(release)) => self.event(Event::Update(Update::Found(release))),
                    Ok(None) if *asked => self.event(Event::Update(Update::Latest)),
                    Err(error) if *asked => {
                        self.event(Event::Update(Update::Failed(error.to_string())));
                    }
                    // Without a connection, nobody has to know.
                    _ => {}
                }
            }
            Work::InstallUpdate(release, program, stop) => {
                let news = self.install_update(release, program, stop);
                self.done(Command::UpdateDone);
                self.event(Event::Update(news));
            }
            Work::BackUpForMerges(steps) => {
                let folder = self.library.join(BACKUPS);
                let catalog = self.library.join(backup::CATALOG);
                match backup::back_up(&catalog, &folder, backup::Reason::Merge) {
                    Ok(_) => {
                        backup::tidy(&folder);
                        self.event(Event::Backups(backup::backups(&folder), false));
                        self.done(Command::ChangeMerges(steps.clone()));
                    }
                    Err(error) => {
                        let text = format!("The backup before it has failed: {error}");
                        self.event(Event::MergesRefused(text));
                    }
                }
            }
            Work::BackUp(second, asked) => {
                let made = self.back_up(second.as_deref());
                if let Err(error) = &made {
                    let text = format!("The backup has failed: {error}");
                    self.event(Event::Critical(text));
                } else {
                    let all = backup::backups(&self.library.join(BACKUPS));
                    self.event(Event::Backups(all, *asked));
                }
                self.done(Command::BackedUp(made.is_ok()));
            }
            Work::SaveProfile => {
                let saved = memories_profile::collect().save_into(&self.library.join(PROFILES));
                let saved = saved.map_err(|error| error.to_string());
                self.event(Event::Profiled(saved));
            }
            Work::Sample(sampler) => {
                let mut sampler = sampler.lock().unwrap_or_else(PoisonError::into_inner);
                let stats = sampler.get_or_insert_with(Sampler::new).sample();
                self.done(Command::Sampled(Box::new(stats)));
            }
            Work::Scan(folder, chosen, batch) => self.scan(*folder, (*chosen, *batch), &cancelled),
            Work::Metadata(folder, files, batch) => {
                let _scope = scope("read metadata of files").of(files.len());
                let result = self.metadata(*folder, files, *batch, &cancelled);
                self.done(Command::MetadataRead(files.len(), result));
            }
            Work::ClearUp(folder, process) => unfinished::clear(folder, *process),
            Work::Plan(paths, by, into, before) => {
                let how = &by.0;
                let mut paths = paths.clone();
                if before.is_some() {
                    if how.removes() {
                        paths.retain(|path| !unfinished::was_moved(path));
                    }
                    if *how != Bring::Reference && !into.is_dir() {
                        // Making it anew could hide a disk that is not connected.
                        self.event(Event::Problem(format!(
                            "Adding photos was interrupted, and cannot go on because {} is \
                             not there. Please add them again",
                            into.display()
                        )));
                        paths.clear();
                    }
                }
                let paths = paths.as_slice();
                if *how == Bring::Reference {
                    let (folders, files) = bring::sort(paths);
                    let nothing = folders.is_empty() && files.is_empty();
                    for folder in folders {
                        self.done(Command::AddFolder(folder));
                    }
                    for (folder, names) in files {
                        self.done(Command::AddFiles(folder, names));
                    }
                    if nothing && before.is_none() {
                        self.event(Event::Problem(
                            "There are no photos in what you added".into(),
                        ));
                    }
                    let nothing = Brought::default();
                    self.done(Command::Planned(*how, into.clone(), Vec::new(), nothing));
                } else {
                    let snapshot = self.catalog.snapshot();
                    let known = snapshot.folders.iter();
                    let paths = match is_away(into, known.map(|folder| &*folder.path)) {
                        true => {
                            self.event(Event::Problem(format!(
                                "Nothing was added: {} is not there. Is its drive connected?",
                                into.display()
                            )));
                            &[]
                        }
                        false => paths,
                    };
                    if *how == Bring::Camera {
                        let go_on = || {
                            memories_scheduler::alive();
                            !cancelled()
                        };
                        for folder in paths {
                            if !phones::is_staged(&self.library, folder) {
                                continue;
                            }
                            let phones = &*self.phones;
                            let done = phones::fetch(&self.library, phones, folder, &go_on);
                            if let Err(error) = done {
                                self.event(Event::Problem(format!(
                                    "Not all photos of the phone were copied: {error}"
                                )));
                            }
                        }
                    }
                    let (mut shots, result) = bring::plan(paths, into, *by, &cancelled, &|count| {
                        self.found.fetch_add(count, Relaxed);
                    });
                    if *how == Bring::Camera {
                        self.leave_out_copied(&mut shots);
                    }
                    if let Some(process) = before {
                        let folders: HashSet<&Path> = shots.iter().map(Shot::directory).collect();
                        for folder in folders {
                            unfinished::clear(folder, *process);
                        }
                        for folder in bring::dated_folders(into) {
                            unfinished::clear(&folder, *process);
                        }
                    }
                    self.done(Command::Planned(*how, into.clone(), shots, result));
                }
            }
            Work::Export(photo, how) => {
                if let Ok(path) = self.catalog.photo_path(*photo) {
                    self.begins(&path);
                }
                let result = if cancelled() {
                    Err("it was stopped".into())
                } else {
                    // Whatever is wrong with one photo, the others follow.
                    let result = self.guarded(|| Some(self.export(*photo, how)));
                    result.unwrap_or_else(|| Err("it cannot be read".into()))
                };
                self.done(Command::Exported(*photo, result));
            }
            Work::Bring(shots, how, into) => {
                let mut result = Brought::default();
                let snapshot = self.catalog.snapshot();
                let recent = unhashed_sizes(&snapshot);
                for shot in shots {
                    // What is left stays where it is.
                    if !cancelled() {
                        if let Some(file) = shot.photo_files().next() {
                            self.begins(file);
                        }
                        let known = match how {
                            // Whatever is there already, this moves as well.
                            Bring::Gather => Vec::new(),
                            _ => self.in_library(shot, into, &snapshot, &recent),
                        };
                        if matches!(how, Bring::Move | Bring::Gather) {
                            self.note_contents(shot, &snapshot);
                        }
                        let mut from = Vec::new();
                        let brought = bring::bring(&shot.placed(), *how, &known, &mut from);
                        // Where a file of a phone waited says nothing about it, but the
                        // place on the phone does.
                        if from
                            .iter()
                            .any(|(_, f)| phones::is_staged(&self.library, f))
                        {
                            let list = self.phones.list();
                            for (_, folder) in &mut from {
                                if let Some(there) = phones::origin(&self.library, &list, folder) {
                                    *folder = there;
                                }
                            }
                        }
                        // Before the folder is looked at again.
                        if let Err(error) = self.catalog.came_from(from).wait() {
                            self.event(Event::Problem(error.to_string()));
                        }
                        if *how == Bring::Camera && brought.failed == 0 {
                            self.note_copied(shot);
                            // They are in the library now, and our own copies can go.
                            for file in shot.photo_files() {
                                if phones::is_staged(&self.library, file) {
                                    let _ = std::fs::remove_file(file);
                                }
                            }
                        }
                        result.add(brought);
                    }
                }
                self.done(Command::Brought(result));
            }
            Work::Layout {
                request,
                slots,
                places,
                other,
            } => {
                let slots = slots.clone().unwrap_or_else(|| {
                    let saved = self.catalog.slots(&layout_name(&request.criteria));
                    let saved = saved.unwrap_or_default().into_iter();
                    let mut slots: Vec<Slot> = saved
                        .map(|(photo, place, slot)| Slot { photo, place, slot })
                        .collect();
                    slots.sort_unstable();
                    Arc::new(slots)
                });
                let places = places.clone().unwrap_or_else(|| {
                    let saved = |spacing| {
                        let name = places_name(&request.criteria, spacing);
                        unpack_places(&self.catalog.places(&name).unwrap_or_default())
                    };
                    let here = saved(request.spacing);
                    if !here.is_empty() || request.spacing == 100 && other.is_none() {
                        return Arc::new(here);
                    }
                    let (places, from) = match other {
                        Some((places, from)) => (places.clone(), *from),
                        None => (Arc::new(saved(100)), 100),
                    };
                    Arc::new(scaled(&places, from, request.spacing))
                });
                let kept: Kept = (slots, places);
                let Built {
                    scene,
                    views,
                    missing,
                    unchecked,
                } = scene::build(request.clone(), (&kept.0, &kept.1), &self.reader, &|| {
                    self.catalog.shared_paths().unwrap_or_default()
                });
                self.done(Command::LayoutReady {
                    scene: Arc::new(scene),
                    views,
                    kept,
                    missing,
                    unchecked,
                });
            }
            Work::Duplicates(snapshot, wide) => {
                let progress = |left| self.done(Command::Comparing(left));
                let plain = |photo| self.guarded(|| self.plain_thumb(photo));
                let name = |photo| {
                    let path = self.catalog.photo_path(photo).ok()?;
                    Some(path.file_stem()?.to_string_lossy().into_owned())
                };
                let search = || {
                    let reader = &self.reader;
                    duplicates::find(
                        snapshot, *wide, reader, &plain, &name, &progress, &cancelled,
                    )
                };
                let found = self.guarded(search).map(|found| {
                    let photos = |set: &DuplicateSet| set.photos.clone();
                    let pictures = found.sets.iter().map(photos).collect();
                    let stored = self.catalog.set_fingerprints(found.prints).wait();
                    let stored = stored.and_then(|()| self.catalog.set_pictures(pictures).wait());
                    let stored = stored.and_then(|_| match found.possible {
                        Some(possible) => self.catalog.set_possible(possible).wait(),
                        None => Ok(()),
                    });
                    if let Err(error) = stored {
                        self.event(Event::Problem(error.to_string()));
                    }
                    if !found.suspects.is_empty() {
                        self.done(Command::Suspects(found.suspects));
                    }
                    let present = found.sets.into_iter();
                    present
                        .filter_map(|set| set.present(&snapshot.photos))
                        .collect()
                });
                self.done(Command::DuplicatesFound(found));
            }
            Work::Examples(snapshot, today, habits) => {
                let files = || self.catalog.shared_paths().unwrap_or_default();
                let spots = spots(snapshot);
                let words = self.desk.words(self.gallery.looks());
                let facts = Facts {
                    snapshot,
                    words: &words,
                    places: &place_keys(snapshot, &spots, std::iter::empty()),
                    searches: &Searches::new(),
                    trips: &Trips::find(&snapshot.photos),
                    spots: &spots,
                    today: *today,
                };
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
                let seed = now.map_or(0, |now| now.as_nanos() as u64);
                let found = self.guarded(|| Some(search::examples(facts, &files, habits, seed)));
                self.event(Event::Examples(Arc::new(found.unwrap_or_default())));
            }
            Work::Drives => {
                let folders = self.catalog.snapshot().folders;
                let seen = drives::look(&(self.volumes)(), &folders);
                self.done(Command::DrivesSeen(seen));
            }
            Work::FindOriginal(photo) => {
                let found = self.guarded(|| self.find_folders(*photo, &cancelled));
                self.done(Command::FoldersSearched(found));
            }
            Work::Lenses(photos, true) => {
                for photo in photos {
                    let found = self.guarded(|| Some(self.lens(*photo)));
                    let found = found.unwrap_or((None, Err(NoLens::Unknown)));
                    self.event(Event::Lens(*photo, found.0, found.1));
                }
            }
            Work::Lenses(photos, false) => {
                let found = photos.iter().map(|photo| {
                    let found = self.guarded(|| Some(self.lens(*photo).1));
                    (*photo, found.unwrap_or(Err(NoLens::Unknown)))
                });
                self.done(Command::LensesFound(found.collect()));
            }
            Work::Merge(photo, series) => {
                let made = std::panic::AssertUnwindSafe(|| self.merge(*photo, series, &cancelled));
                let made = std::panic::catch_unwind(made);
                let made = made.unwrap_or_else(|_| Err("a photo cannot be read".into()));
                self.done(Command::Merged(*photo, made));
            }
            Work::Compare(photos) => {
                let names = photos.map(|photo| {
                    let path = self.catalog.photo_path(photo).ok()?;
                    Some(path.file_name()?.to_string_lossy().into_owned())
                });
                let compared = self.guarded(|| {
                    let columns = &self.catalog.snapshot().photos;
                    let row = |photo| columns.position(photo).map(|row| row as u32);
                    let pair = (row(photos[0])?, row(photos[1])?);
                    let plain = |photo| self.guarded(|| self.plain_thumb(photo));
                    let read = possible::pictures(columns, &self.reader, &plain, &[pair]);
                    let pictures = read.into_iter().next().and_then(|[a, b]| Some([a?, b?]));
                    Some(Compared::new(*photos, names.clone(), pictures))
                });
                let compared = compared.unwrap_or_else(|| Compared::new(*photos, names, None));
                self.event(Event::Compared(Arc::new(compared)));
            }
            Work::Review(only) => {
                let found = self.guarded(|| Some(self.review(*only)));
                self.event(Event::Review(Arc::new(found.unwrap_or_default())));
            }
            Work::Cameras(known) => {
                let news = |camera: Camera| {
                    let new = !known.contains(&camera.id);
                    let count = new.then(|| cameras::count_new(&self.library, &camera, &cancelled));
                    (camera, count)
                };
                let volumes = (self.removable)();
                let found = volumes.iter().filter_map(cameras::of).map(news);
                let mut found: Vec<_> = found.collect();
                let go_on = || {
                    memories_scheduler::alive();
                    !cancelled()
                };
                for phone in self.phones.list() {
                    let camera = phones::camera(&self.library, &phone);
                    if known.contains(&camera.id) {
                        found.push((camera, None));
                        continue;
                    }
                    let phones = &*self.phones;
                    // One that shows nothing yet, such as a locked one, is asked again.
                    let count = phones::count_new(&self.library, phones, &camera, &go_on);
                    if count.is_some() {
                        found.push((camera, count));
                    }
                }
                self.done(Command::CamerasFound(found));
            }
            Work::World => {
                let map = self.guarded(|| Some(memories_places::map::Map::load()));
                self.event(Event::World(Arc::new(map.unwrap_or_default())));
            }
            Work::Pins(view, scene) => {
                let pins = self.guarded(|| Some(Pins::new(scene)));
                self.event(Event::Pins(*view, Arc::new(pins.unwrap_or_default())));
            }
            Work::ChooseRemovals => {
                let found = self.guarded(|| Some(self.review(None).all_removals()));
                self.done(Command::RemovalsChosen(found.unwrap_or_default()));
            }
            Work::Space(folders) => {
                self.done(Command::SpaceFound(gather::low_space(folders)));
            }
            Work::Spread(into, moving) => {
                let snapshot = self.catalog.snapshot();
                let look = || {
                    let paths = self.catalog.paths().unwrap_or_default();
                    // They are gone already, if the user wanted that.
                    let copies: Vec<Removal> = match moving {
                        true => Vec::new(),
                        false => self.review(None).all_removals(),
                    };
                    let copies = copies.iter().map(|copy| copy.photo).collect();
                    Some(gather::look(&snapshot, &paths, &copies, into))
                };
                let spread = self.guarded(look).unwrap_or_default();
                if *moving {
                    let fits = spread.fits(false);
                    let sources = match fits {
                        true => gather::sources(&snapshot, into),
                        false => Vec::new(),
                    };
                    self.done(Command::GatherPlanned(sources, into.clone(), fits));
                } else {
                    self.event(Event::Spread(spread));
                }
            }
            Work::PlanRemoval(files, identical) => {
                let plan = || Some(review::plan(&self.review(None), files, *identical));
                let (steps, refused) = self.guarded(plan).unwrap_or_default();
                self.done(Command::RemovalPlanned(steps, refused));
            }
            Work::Remove(steps) => {
                let error = self.remove_all(steps, &cancelled).err();
                self.done(Command::RemovalDone(error));
            }
            Work::Check(photos) => {
                let changed = self.check(photos, &cancelled);
                self.done(Command::Checked(changed));
            }
            Work::Lightroom(sources, anyway) => {
                let look = |source: &Origin| {
                    let look = || Some(lightroom::look(&self.catalog, source, *anyway));
                    let failed = || Outcome::Failed("Reading the Lightroom catalog failed".into());
                    (source.id, self.guarded(look).unwrap_or_else(failed))
                };
                let all = sources.iter().map(look).collect();
                self.done(Command::LightroomRead(all));
            }
            Work::HashRaw(after) => {
                let last = self.guarded(|| self.hash_raw_files(*after, &cancelled));
                self.done(Command::RawHashed(last));
            }
            Work::Locate(after) => {
                let mut found = false;
                let last = self.guarded(|| self.find_locations(*after, &mut found, &cancelled));
                self.done(Command::LocationsRead(last, found));
            }
            Work::Thumbnail {
                photo,
                source_key,
                edit,
                max,
                cpu_only,
            } => {
                let target = Target {
                    photo: *photo,
                    source_key: *source_key,
                    edit: *edit,
                    max: *max,
                };
                let made = self.guarded(|| {
                    let path = self.catalog.photo_path(*photo).ok()?;
                    self.begins(&path);
                    if let Some((album, id)) = album::find(&self.album, &path) {
                        let store = self.album_thumbnail(target, album, &id)?;
                        return Some(Made::Finished(store));
                    }
                    if is_video_file(&path) {
                        let store = self.video_thumbnail(target, &path, &cancelled)?;
                        return Some(Made::Finished(store));
                    }
                    let file = read_once(&path)?;
                    if self.became_damaged(*photo, &file) {
                        return None;
                    }
                    let urgent = job.priority > memories_core::Priority::Import;
                    let place = || self.hands.now().place(urgent);
                    if let Some(place) = (!cpu_only).then(place).flatten() {
                        if let Some(job) = prepare(target, &file, place) {
                            return Some(Made::Prepared(Box::new(job)));
                        }
                    }
                    let merged = edit.merged.then(|| self.merged(*photo)).flatten();
                    let made = self.guarded(|| thumbnail_of(target, &file, merged.as_deref()));
                    if made.is_none() {
                        self.found_unreadable(*photo);
                    }
                    let made = made.or_else(|| {
                        // The RAW file of the same shot has a preview.
                        let raw = read_once(&self.catalog.raw_path(*photo).ok()??)?;
                        let hash = content_hash(&file);
                        thumbnail(target, &raw).map(|store| Store { hash, ..store })
                    });
                    Some(Made::Finished(made?))
                });
                // Submitting fails only while shutting down.
                match made {
                    Some(Made::Prepared(gpu_job)) => {
                        let weight = gpu_job.prepared.scan.byte_len() as u64;
                        let task = Task::new(job.priority, *gpu_job).weight(weight);
                        let _ = self.gpus.submit_blocking(task);
                    }
                    Some(Made::Finished(store)) => {
                        let task = Task::new(job.priority, store);
                        let _ = self.store.submit_blocking(task);
                    }
                    None => {
                        let path = self.catalog.photo_path(*photo).unwrap_or_default();
                        warn!("no thumbnail for {}", path.display());
                        self.done(Command::ThumbFailed(*photo));
                    }
                }
            }
            Work::Original {
                photo,
                others,
                px,
                cancelled,
            } => {
                let stop = || cancelled.load(Relaxed) || job.is_cancelled();
                let started = Instant::now();
                let places = || {
                    let folders = self.catalog.snapshot().folders;
                    let place = |folder: &Folder| (folder.offline, folder.path.clone());
                    folders.iter().map(place).collect::<Vec<_>>()
                };
                let before = places();
                let mut original = self.any_original(*photo, others, *px, &stop);
                // A drive may have come back while one waited for another.
                if original.is_none() && !stop() && places() != before {
                    original = self.any_original(*photo, others, *px, &stop);
                }
                match original {
                    Some(original) => {
                        let took = started.elapsed().as_secs_f32() * 1000.0;
                        let last = self.last_original.lock();
                        *last.unwrap_or_else(PoisonError::into_inner) =
                            Some((took, original.width, original.height));
                        self.event(Event::Original(original));
                    }
                    None if stop() => {}
                    None => self.event(Event::Unreadable(*photo)),
                }
                // A cancelled load is off the list already. What is on it by now
                // belongs to a newer one.
                if !cancelled.load(Relaxed) {
                    self.done(Command::OriginalDone(*photo, *px, cancelled.clone()));
                }
            }
            Work::WriteTimes(files) => {
                let done = crate::write_times::write_all(&self.library, files);
                self.done(Command::TimesWritten(done));
                let [jpeg, beside] = crate::write_times::kept(&self.library);
                self.event(Event::OldDates { jpeg, beside });
            }
            Work::RestoreTimes => {
                let done = crate::write_times::restore(&self.library);
                self.done(Command::TimesRestored(done));
                let [jpeg, beside] = crate::write_times::kept(&self.library);
                self.event(Event::OldDates { jpeg, beside });
            }
            Work::Files(view, photos) => {
                let of_photo = |photo: &PhotoId| {
                    let raw = self.catalog.raw_path(*photo).ok().flatten();
                    let own = self.catalog.photo_path(*photo).ok();
                    own.into_iter().chain(raw)
                };
                let mut files: Vec<(PathBuf, u64)> = Vec::new();
                for path in photos.iter().flat_map(of_photo) {
                    let size = std::fs::metadata(&path).ok().filter(|info| info.is_file());
                    let known = files.iter().any(|(other, _)| *other == path);
                    files.extend(size.filter(|_| !known).map(|info| (path, info.len())));
                    if cancelled() {
                        break;
                    }
                }
                self.event(Event::Files(*view, files));
            }
            Work::AsJpeg(view, photos, how) => {
                let made = self.as_jpeg(photos, how, &cancelled);
                self.event(Event::Files(*view, made));
            }
            Work::OpenVideo(video) => {
                let events = self.events.lock();
                let waker = events.unwrap_or_else(PoisonError::into_inner).waker.clone();
                let opened = match self.catalog.photo_path(*video) {
                    Ok(path) => video::open(&path, move || waker()),
                    Err(error) => video::Opened::Failed(error.to_string()),
                };
                self.event(Event::Video(*video, opened));
            }
            Work::Plain(photo, px) => {
                let edit = Edit {
                    merged: self.catalog.snapshot().photos.edit(*photo).merged,
                    ..Edit::default()
                };
                let original = self.first_original((*photo, &edit), &[], *px, &cancelled);
                self.event(Event::Plain(*photo, original.map(Box::new)));
            }
            Work::Stereo(files) => {
                let most = self.max_original.load(Relaxed);
                let found = files.iter().find_map(|file| {
                    let path = self.catalog.photo_path(*file).ok()?;
                    self.guarded(|| stereo::read(&path, most))
                });
                if let Some(first) = files.first() {
                    self.event(Event::Stereo(*first, found.map(Box::new)));
                }
            }
        }
    }

    /// Photo files are untrusted. A decoder that panics counts as a failure of
    /// that photo, and is still reported, so nothing waits for it forever.
    fn guarded<T>(&self, run: impl FnOnce() -> Option<T>) -> Option<T> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(run)).unwrap_or(None)
    }

    fn connected_cameras(&self) -> Vec<Camera> {
        let phones = self.phones.list().into_iter();
        let phones = phones.map(|phone| phones::camera(&self.library, &phone));
        let volumes = (self.removable)();
        let cards = volumes.iter().filter_map(cameras::of);
        cards.chain(phones).collect()
    }

    /// Shots that came from the same camera before.
    fn leave_out_copied(&self, shots: &mut Vec<Shot>) {
        let connected = self.connected_cameras();
        let mut lists: HashMap<&str, Copied> = HashMap::new();
        shots.retain(|shot| {
            let mut files = shot.photo_files();
            // Several files, such as a RAW file that was not there before, are looked at again.
            !files.all(|file| {
                cameras::around(&connected, file).is_some_and(|camera| {
                    let list = lists.entry(&camera.id);
                    let list = list.or_insert_with(|| Copied::read(&self.library, &camera.id));
                    list.has(camera, file)
                })
            })
        });
    }

    fn note_copied(&self, shot: &Shot) {
        let connected = self.connected_cameras();
        let first = shot.photo_files().next();
        if let Some(camera) = first.and_then(|file| cameras::around(&connected, file)) {
            if let Err(error) = cameras::note(&self.library, camera, shot.photo_files()) {
                warn!("the photos of a camera will be compared again: {error}");
            }
        }
    }

    fn review(&self, only: Option<PhotoId>) -> review::Review {
        let lookup = Lookup {
            catalog: &self.catalog,
            bin: RefCell::new((self.bin)()),
        };
        review::review(&self.catalog.snapshot(), &lookup, only)
    }

    /// Moves one file after the other, and tells about each at once.
    fn remove_all(&self, steps: &[Step], cancelled: &dyn Fn() -> bool) -> Result<(), String> {
        let mut bin = (self.bin)()?;
        prune::has_room(steps, &mut *bin)?;
        let is_good = |file: &[u8]| {
            let health = self.guarded(|| Some(image::check(picture(file)?)));
            health == Some(Health::Good)
        };
        for (i, step) in steps.iter().enumerate() {
            if cancelled() {
                break;
            }
            self.begins(Path::new(&step.record.path));
            let moved = self.guarded(|| Some(prune::remove(step, &mut *bin, &is_good)));
            let moved = moved.unwrap_or_else(|| Moved {
                refusal: Some(Refusal::Stop("Something unexpected has happened".into())),
                ..Default::default()
            });
            let stop = match &moved.refusal {
                Some(Refusal::Stop(why)) => Err(why.clone()),
                _ => Ok(()),
            };
            self.done(Command::Removed(i, moved));
            stop?;
        }
        Ok(())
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
            self.event(Event::Problem(error.to_string()));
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
            self.event(Event::Problem(error));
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

    fn install_update(&self, release: &Release, program: &Path, stop: &AtomicBool) -> Update {
        let Some(file) = &release.file else {
            return Update::Failed("there is no file for this computer yet".into());
        };
        // The new version can change the library so that this one cannot open it any more.
        let folder = self.library.join(BACKUPS);
        let catalog = self.library.join(backup::CATALOG);
        if let Err(error) = backup::back_up(&catalog, &folder, backup::Reason::Upgrade) {
            return Update::Failed(format!("the backup before it has failed: {error}"));
        }
        backup::tidy(&folder);
        self.event(Event::Backups(backup::backups(&folder), false));
        let mut told = -1.0;
        let mut progress = |bytes: u64| {
            let share = bytes as f32 / file.bytes as f32;
            if share - told >= 0.01 {
                told = share;
                self.event(Event::Update(Update::Loading(share)));
            }
            !stop.load(Relaxed)
        };
        match Online::new().install(file, program, &mut progress) {
            Ok(()) => Update::Ready(release.version.clone()),
            Err(memories_online::Error::Stopped) => Update::Stopped,
            Err(error) => Update::Failed(error.to_string()),
        }
    }

    fn back_up(&self, second: Option<&Path>) -> Result<(), String> {
        let folder = self.library.join(BACKUPS);
        let catalog = self.library.join(backup::CATALOG);
        let made = backup::back_up(&catalog, &folder, backup::Reason::Usual);
        let made = made.map_err(|error| error.to_string())?;
        info!("backup {}", made.display());
        backup::tidy(&folder);
        let Some(second) = second else {
            return Ok(());
        };
        // Under another name until it is whole.
        let to = second.join(made.file_name().unwrap_or_default());
        let part = to.with_extension("part");
        let copied = std::fs::create_dir_all(second)
            .and_then(|()| std::fs::copy(&made, &part))
            .and_then(|_| std::fs::rename(&part, &to));
        if let Err(error) = copied {
            let _ = std::fs::remove_file(&part);
            let place = second.display();
            return Err(format!("nothing could be written to {place}: {error}"));
        }
        backup::tidy(second);
        Ok(())
    }

    fn scan(&self, folder: FolderId, chosen: (bool, Batch), cancelled: &dyn Fn() -> bool) {
        let result = self.try_scan(folder, chosen, cancelled);
        let files = match result {
            Ok(found) => found,
            // The folder was removed while its scan was waiting.
            Err(Error::NotFound) => Default::default(),
            Err(error) => {
                self.event(Event::Problem(error.to_string()));
                Default::default()
            }
        };
        self.done(Command::Scanned { folder, files });
    }

    /// `chosen` if the user has just said that this is the folder.
    fn try_scan(
        &self,
        folder: FolderId,
        (chosen, batch): (bool, Batch),
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Vec<FoundFile>, Error> {
        let snapshot = self.catalog.snapshot();
        let mut entry = snapshot.folder(folder).ok_or(Error::NotFound)?.clone();
        let known = self.catalog.files(folder)?;
        let album = self.album.as_ref().filter(|a| a.root() == entry.path);
        let listed = album.map(|album| album.list().unwrap_or_default());
        let look = |entry: &Folder| match &entry.only {
            Some(names) => scan_files(&entry.path, names, cancelled),
            None => scan_counting(&entry.path, cancelled, &|count| {
                self.found.fetch_add(count, Relaxed);
            }),
        };
        let mut found = match &listed {
            Some(photos) => album_scan(photos),
            None => look(&entry),
        };
        if cancelled() {
            return Ok(Default::default());
        }
        let volumes = match album {
            Some(_) => Vec::new(),
            None => (self.volumes)(),
        };
        // The path counts for as long as it leads to photos of this folder. Only
        // then the disk is looked for.
        let lost = album.is_none() && !shares_a_file(&found, &known);
        if lost && !(chosen && entry.path.is_dir()) {
            let place = locate(&volumes, &entry);
            let moved = match &place {
                Place::Moved(path) => self.follow(&mut entry, path)?,
                _ => false,
            };
            if moved {
                found = look(&entry);
                if cancelled() {
                    return Ok(Default::default());
                }
            } else if place != Place::Same {
                // Another stick can have the same letter and the same folders.
                found = Scan {
                    unreadable: vec![String::new()],
                    ..Default::default()
                };
            }
        }
        let attached = self.catalog.raw_files(folder)?;
        let changes = compare(found, &known, &attached);
        if changes.offline != entry.offline {
            self.catalog
                .set_folder_offline(folder, changes.offline)
                .wait()?;
        }
        if !changes.gone.is_empty() {
            self.catalog
                .set_missing(folder, changes.gone, true)
                .wait()?;
        }
        if !changes.returned.is_empty() {
            let returned = changes.returned;
            self.catalog.set_missing(folder, returned, false).wait()?;
        }
        if let Some(photos) = listed {
            self.put_album(folder, &photos, &changes.updated, batch)?;
            return Ok(Default::default());
        }
        if !changes.offline {
            let volume = volume_of(&volumes, &entry.path);
            if volume.is_some() && volume != entry.volume {
                self.catalog.set_folder_volume(folder, volume).wait()?;
            }
            let mut watcher = self.watcher.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(watcher) = watcher.as_mut() {
                // Watching is a convenience; some network drives do not support it.
                let mode = match entry.only {
                    Some(_) => RecursiveMode::NonRecursive,
                    None => RecursiveMode::Recursive,
                };
                let _ = watcher.watch(&entry.path, mode);
            }
        }
        Ok(changes.updated)
    }

    /// Photos below a folder that may have the same contents as this shot.
    fn in_library(
        &self,
        shot: &Shot,
        into: &Path,
        snapshot: &Snapshot,
        recent: &HashMap<u64, Vec<PhotoId>>,
    ) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let into = real_path(into);
        let inside = |path: &Path| real_path(path).starts_with(&into);
        for file in shot.photo_files() {
            let Ok(info) = file.metadata() else { continue };
            let known = self.catalog.same_size(info.len()).unwrap_or_default();
            let places = known.into_iter().filter_map(|known| {
                let folder = snapshot.folder(known.folder).filter(|f| !f.offline)?;
                let path = folder.path.join(&known.path);
                Some((path, known.hash))
            });
            let places: Vec<(PathBuf, ContentHash)> = places.collect();
            if !places.is_empty() {
                // Some cameras write files that all have one size, so comparing with
                // each of them would take too long.
                let hash = hash_file(file);
                let same = places
                    .into_iter()
                    .filter(|(_, other)| Some(other) == hash.as_ref());
                out.extend(same.map(|(path, _)| path).filter(|path| inside(path)));
            }
            // Their hashes are not known yet. A few of one size are likely.
            let recent = recent.get(&info.len()).into_iter().flatten().take(64);
            let recent = recent.filter_map(|photo| self.catalog.photo_path(*photo).ok());
            out.extend(recent.filter(|path| inside(path)));
        }
        out
    }

    /// Continues with a folder where its disk is now, unless that place belongs to
    /// another folder.
    fn follow(&self, entry: &mut Folder, path: &Path) -> Result<bool, Error> {
        let follow = self.catalog.follow_volume(entry.id, path.to_owned());
        if !follow.wait()? {
            return Ok(false);
        }
        let old = std::mem::replace(&mut entry.path, path.to_owned());
        let mut watcher = self.watcher.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(watcher) = watcher.as_mut() {
            // Fails if it was never watched.
            let _ = watcher.unwatch(&old);
        }
        drop(watcher);
        self.done(Command::FolderMoved(old, path.to_owned()));
        Ok(true)
    }

    /// The folder of a photo, where it was, whether it is still there, and the new places of all
    /// missing folders that were found.
    fn find_folders(&self, photo: PhotoId, cancelled: &dyn Fn() -> bool) -> Option<Searched> {
        let snapshot = self.catalog.snapshot();
        let row = snapshot.photos.position(photo)?;
        let own = snapshot.folder(snapshot.photos.folder[row])?;
        let volumes = (self.volumes)();
        let files = |folder: &Folder| self.catalog.files(folder.id).unwrap_or_default();
        let is_there = |folder: &Folder| {
            let moved = matches!(locate(&volumes, folder), Place::Moved(_));
            moved || folder.path.is_dir() && drives::has_files(&folder.path, &files(folder))
        };
        let mut out = Searched {
            folder: own.id,
            path: own.path.clone(),
            back: is_there(own),
            moved: Vec::new(),
        };
        let mut taken: HashSet<PathBuf> = snapshot.folders.iter().map(|f| f.path.clone()).collect();
        // The one that was asked for comes first, because the search can be stopped.
        let mut away: Vec<&Folder> = snapshot.folders.iter().filter(|f| f.offline).collect();
        away.sort_by_key(|folder| folder.id != own.id);
        for folder in away {
            if cancelled()
                || folder.id != own.id && is_there(folder)
                || folder.id == own.id && out.back
            {
                continue;
            }
            let found = drives::find(folder, &files(folder), &volumes, &taken, cancelled);
            if let Some(place) = found {
                taken.insert(place.clone());
                out.moved.push((folder.id, place));
            }
        }
        Some(out)
    }

    /// The list says all there is to know, so no file has to be read.
    fn put_album(
        &self,
        folder: FolderId,
        photos: &[AlbumPhoto],
        updated: &[FoundFile],
        batch: Batch,
    ) -> Result<(), Error> {
        let known: HashMap<&str, &AlbumPhoto> = photos
            .iter()
            .map(|photo| (photo.id.as_str(), photo))
            .collect();
        for chunk in updated.chunks(1000) {
            let new = chunk.iter().filter_map(|file| {
                let photo = known.get(file.path.as_str())?;
                Some(NewPhoto {
                    serial: None,
                    path: file.path.clone(),
                    raw: None,
                    file_size: file.file_size,
                    modified: file.modified,
                    taken: photo.taken,
                    device: None,
                    location: photo.location,
                    shot: Default::default(),
                    lens: None,
                    caption: None,
                    width: photo.width,
                    height: photo.height,
                    duration: 0,
                })
            });
            self.catalog
                .import_photos(folder, new.collect(), batch)
                .wait()?;
        }
        Ok(())
    }

    /// The thumbnail of 256 pixels as it would be if the user had not changed the photo.
    fn plain_thumb(&self, photo: PhotoId) -> Option<image::Image> {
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

    fn album_thumbnail(&self, target: Target, album: &dyn Album, id: &str) -> Option<Store> {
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
    fn video_thumbnail(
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
        let poster = self.guarded(|| Some(video::poster(path, longest, stop)));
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
                    self.event(Event::Problem(text));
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
    fn video_original(
        &self,
        photo: PhotoId,
        path: &Path,
        px: u32,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Option<Original> {
        let most = self.max_original.load(Relaxed);
        let image = self.guarded(|| video::poster(path, px.min(most), stop).ok())?;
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

    fn album_original(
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
        let image = self.guarded(|| album.image(&id, wanted, true))?;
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

    /// Returns how many files could not be read.
    fn metadata(
        &self,
        folder: FolderId,
        files: &[FoundFile],
        batch: Batch,
        cancelled: &dyn Fn() -> bool,
    ) -> usize {
        let snapshot = self.catalog.snapshot();
        let Some(root) = snapshot.folder(folder).map(|f| f.path.clone()) else {
            return 0;
        };
        let mut photos = Vec::with_capacity(files.len());
        let mut unreadable = Vec::new();
        let mut moved = 0;
        // Identical files must not all claim the same photo.
        let mut claimed = HashSet::new();
        let mut pending: Vec<&FoundFile> = files.iter().collect();
        while !pending.is_empty() {
            let mut links = Vec::new();
            for file in std::mem::take(&mut pending) {
                if cancelled() {
                    return 0;
                }
                self.begins(Path::new(&file.path));
                if file.is_raw && self.attach_raw(&snapshot, folder, &root, file) {
                    // A photo has got its RAW file back.
                    moved += 1;
                    continue;
                }
                let looking = scope("metadata: known already?");
                let known = self.recognize(&snapshot, folder, &root, file, &claimed);
                drop(looking);
                if let Some(known) = known {
                    claimed.insert(known.id);
                    links.push((file, known));
                    continue;
                }
                let _scope = scope("metadata: read a file");
                let read = || read_metadata(&root.join(&file.path)).ok();
                match self.guarded(read) {
                    Some(metadata) => photos.push(new_photo(file, metadata)),
                    None => {
                        warn!("not a readable photo: {}", root.join(&file.path).display());
                        unreadable.push(file.path.as_str());
                    }
                }
            }
            let found = links.len();
            // Another job may have been faster. Those files get another look, in
            // which the photos claimed so far no longer count.
            pending = self.relink(folder, links);
            moved += found - pending.len();
        }
        let failed = files.len() - photos.len() - moved;
        self.broken_since(folder, &unreadable);
        match self.catalog.import_photos(folder, photos, batch).wait() {
            Ok(ids) => self.done(Command::Renewed(ids)),
            Err(error) => self.event(Event::Problem(error.to_string())),
        }
        failed
    }

    /// Files whose headers cannot be read never become photos, but some may have
    /// been good before.
    fn broken_since(&self, folder: FolderId, paths: &[&str]) {
        if paths.is_empty() {
            return;
        }
        let known = self.catalog.files(folder).unwrap_or_default();
        let broken = known.iter().filter(|f| paths.contains(&f.path.as_str()));
        // It may only have been locked for a moment. Then it is good.
        let broken: Vec<PhotoId> = broken.map(|file| file.id).collect();
        if self.check(&broken, &|| false) {
            self.done(Command::DamageFound);
        }
    }

    /// Recognizes the RAW file of a photo that was moved away from it. Returns
    /// false if this is not one.
    fn attach_raw(
        &self,
        snapshot: &Snapshot,
        folder: FolderId,
        root: &Path,
        file: &FoundFile,
    ) -> bool {
        let mut candidates = self
            .catalog
            .same_raw_size(file.file_size)
            .unwrap_or_default();
        candidates.retain(|known| {
            let old = snapshot
                .folder(known.folder)
                .map(|f| f.path.join(&known.path));
            !old.is_some_and(|old| matches!(old.try_exists(), Ok(true)))
        });
        if candidates.is_empty() {
            return false;
        }
        let Some(bytes) = read_once(&root.join(&file.path)) else {
            return false;
        };
        let hash = content_hash(&bytes);
        let raw = RawFile {
            path: file.path.clone(),
            file_size: file.file_size,
            modified: file.modified,
        };
        let same = candidates.iter().filter(|known| known.hash == hash);
        let found: Vec<_> = same
            .map(|known| (known.id, hash, folder, raw.clone()))
            .collect();
        let attached = self.catalog.attach_raw(found).wait().unwrap_or_default();
        attached.contains(&true)
    }

    /// Returns the last photo it worked on, or `None` if there are no more.
    fn hash_raw_files(&self, after: PhotoId, cancelled: &dyn Fn() -> bool) -> Option<PhotoId> {
        const BATCH: u32 = 8;
        let files = self.catalog.unhashed_raw_files(after, BATCH).ok()?;
        let last = files.last()?.0;
        for (photo, path, raw) in files {
            if cancelled() {
                return None;
            }
            // One that cannot be read is skipped until the next scan.
            if let Some(bytes) = read_once(&path) {
                let hash = content_hash(&bytes);
                self.catalog.set_raw_hash(photo, raw, hash).wait().ok()?;
            }
        }
        Some(last)
    }

    /// For photos that were imported before locations were read. Returns the last one
    /// it looked at, or `None` if there are no more.
    fn find_locations(
        &self,
        after: PhotoId,
        found: &mut bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<PhotoId> {
        const BATCH: u32 = 64;
        let photos = self.catalog.unlocated(after, BATCH).ok()?;
        let last = photos.last()?.photo;
        let mut known = Vec::new();
        for photo in photos {
            if cancelled() {
                break;
            }
            let (location, size, shot, lens, caption) =
                if album::find(&self.album, &photo.path).is_some() {
                    (None, None, Default::default(), None, None)
                } else {
                    // One that cannot be read now is tried again after the next scan.
                    let read = || memories_ingest::read_metadata(&photo.path).ok();
                    let Some(metadata) = self.guarded(read) else {
                        continue;
                    };
                    let size = Some((metadata.width, metadata.height));
                    let Metadata {
                        location,
                        shot,
                        lens,
                        caption,
                        ..
                    } = metadata;
                    (location, size, shot, lens, caption)
                };
            *found = true;
            known.push(Located {
                photo: photo.photo,
                source_key: photo.source_key,
                location,
                size,
                shot,
                lens,
                caption,
            });
        }
        self.catalog.set_located(known).wait().ok()?;
        (!cancelled()).then_some(last)
    }

    /// The photo whose file this is, if it was moved, renamed or only touched.
    /// Reads the file only if a photo of the same size is a candidate.
    fn recognize(
        &self,
        snapshot: &Snapshot,
        folder: FolderId,
        root: &Path,
        file: &FoundFile,
        claimed: &HashSet<PhotoId>,
    ) -> Option<Known> {
        let mut candidates = self.catalog.same_size(file.file_size).ok()?;
        candidates.retain(|known| {
            if claimed.contains(&known.id) {
                return false;
            }
            if (known.folder, &known.path) == (folder, &file.path) {
                return true;
            }
            // A photo that can still be reached was copied, not moved.
            let old = snapshot
                .folder(known.folder)
                .map(|f| f.path.join(&known.path));
            old.is_some_and(|old| !matches!(old.try_exists(), Ok(true)))
        });
        if candidates.is_empty() {
            return None;
        }
        let hash = hash_file(&root.join(&file.path))?;
        candidates.into_iter().find(|known| known.hash == hash)
    }

    /// A file that moves is recognized by its contents, so they have to be known before. A
    /// folder can be moved right after it was added.
    fn note_contents(&self, shot: &Shot, snapshot: &Snapshot) {
        for file in shot.all_photo_files() {
            for folder in snapshot.folders.iter() {
                let Ok(path) = file.strip_prefix(&folder.path) else {
                    continue;
                };
                let names: Vec<&str> = path.iter().filter_map(|name| name.to_str()).collect();
                let known = self.catalog.unhashed_at(folder.id, &names.join("/"));
                let Ok(Some((photo, size, modified))) = known else {
                    continue;
                };
                let same = std::fs::metadata(file).is_ok_and(|info| {
                    info.len() == size && memories_ingest::modified(&info) == modified
                });
                if let Some(hash) = same.then(|| hash_file(file)).flatten() {
                    let key = memories_catalog::source_key(size, modified);
                    let _ = self.catalog.set_hashes(vec![(photo, key, hash)]).wait();
                }
            }
        }
    }

    /// Returns the files that did not get the photo they were recognized as.
    fn relink<'a>(
        &self,
        folder: FolderId,
        moved: Vec<(&'a FoundFile, Known)>,
    ) -> Vec<&'a FoundFile> {
        if moved.is_empty() {
            return Vec::new();
        }
        let links = moved.iter().map(|(file, known)| Relink {
            known: known.clone(),
            folder,
            path: file.path.clone(),
            raw: file.raw.clone(),
            modified: file.modified,
        });
        let done = match self.catalog.relink(links.collect()).wait() {
            Ok(done) => done,
            Err(error) => {
                self.event(Event::Problem(error.to_string()));
                vec![false; moved.len()]
            }
        };
        let linked = moved.iter().zip(&done).filter(|(_, done)| **done);
        let linked = linked.map(|((_, known), _)| known.id).collect();
        self.done(Command::Renewed(linked));
        let pairs = moved.into_iter().zip(done);
        pairs
            .filter(|(_, done)| !done)
            .map(|((file, _), _)| file)
            .collect()
    }

    /// Tries one file of a picture after the other until one can be shown.
    fn any_original(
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

    fn first_original(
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
            let original = self.guarded(|| self.original((photo, &edit), &merged, px, stop));
            if original.is_some() || stop() {
                return original;
            }
        }
        for candidate in by_reach(&self.catalog.snapshot(), photo, others) {
            if stop() {
                return None;
            }
            let path = self.catalog.photo_path(candidate).ok();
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
                    let original = self.guarded(|| self.original((photo, edit), &file, px, stop));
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
                file.and_then(|f| self.guarded(|| self.original((photo, edit), &f, px, stop)));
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
    fn became_damaged(&self, photo: PhotoId, file: &[u8]) -> bool {
        let photos = self.catalog.snapshot().photos;
        let changed = |row: &usize| photos.content[*row] == 0 && photos.picture[*row] != 0;
        let known = photos.position(photo).filter(changed);
        if known.is_none() || self.reader.info(photo).is_none() {
            return false;
        }
        let health = self.guarded(|| Some(image::check(picture(file)?)));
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
    fn found_unreadable(&self, photo: PhotoId) {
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
    fn set_conditions(&self, known: &Columns, conditions: Vec<(PhotoId, Condition)>) -> bool {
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
            self.event(Event::Problem(error.to_string()));
            return false;
        }
        if new {
            let photos = self.catalog.snapshot().photos;
            let bad = photos.condition.iter().filter(|c| c.is_bad()).count();
            self.event(Event::Damaged(bad));
        }
        matters
    }

    fn export(&self, photo: PhotoId, how: &Export) -> Result<(), String> {
        let path = self.catalog.photo_path(photo);
        let path = path.map_err(|error| error.to_string())?;
        let snapshot = self.catalog.snapshot();
        let row = snapshot.photos.position(photo);
        let taken = row.map(|row| snapshot.photos.taken[row]);
        let folders = snapshot.folders.iter().map(|folder| folder.path.as_path());
        let named = |error: String| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            format!("{name}: {error}")
        };
        if is_video_file(&path) {
            return Err(named("it is a video".into()));
        }
        if let Some(reason) = export::refusal(&how.folder, &path, folders) {
            return Err(reason);
        }
        let file = read_once(&path).ok_or_else(|| named("it cannot be opened".into()))?;
        let longest = match how.longest {
            0 => u32::MAX,
            pixels => pixels,
        };
        let edit = match how.plain {
            true => Edit::default(),
            false => snapshot.photos.edit(photo),
        };
        let whole = row.map_or((0, 0), |row| snapshot.photos.whole(row));
        let taken = taken.filter(|at| *at != NO_DATE);
        // A JPEG that stays as it is must not lose quality by being compressed again. Only
        // less quality than it has, to make it smaller, is a reason to.
        let fits = longest == u32::MAX || whole != (0, 0) && whole.0.max(whole.1) <= longest;
        let jpeg = file.starts_with(&[0xFF, 0xD8]);
        let smaller = quality_of_jpeg(&file).is_some_and(|has| how.quality < has);
        if how.format == ExportFormat::Jpeg && jpeg && edit.is_none() && fits && !smaller {
            return export::write_unchanged(&file, &path, how).map_err(named);
        }
        let longest = longest_for(&edit, whole, longest);
        let merged = edit.merged.then(|| self.merged(photo)).flatten();
        let decoded = merged.and_then(|merged| decode(&merged, longest));
        let decoded = decoded.or_else(|| decode(&file, longest));
        drop(file);
        let mut decoded = decoded.ok_or_else(|| named("it cannot be read".into()))?;
        if let Some(profile) = &decoded.profile {
            profile.apply(&mut decoded.image);
        }
        if !edit.is_none() {
            decoded.image = edited(&decoded.image, &edit);
        }
        export::write(decoded.image, &path, taken, how).map_err(named)
    }

    /// Files to paste elsewhere, with their sizes.
    fn as_jpeg(
        &self,
        photos: &[PhotoId],
        how: &Export,
        cancelled: &dyn Fn() -> bool,
    ) -> Vec<(PathBuf, u64)> {
        let mut problem = export::prepare(&how.folder).err().map(|e| e.to_string());
        let known = self.catalog.snapshot().photos;
        let mut own = Vec::new();
        for (done, &photo) in photos.iter().enumerate() {
            if cancelled() || problem.is_some() {
                break;
            }
            self.done(Command::Converting([photos.len() - done, photos.len()]));
            let Ok(path) = self.catalog.photo_path(photo) else {
                continue;
            };
            self.begins(&path);
            let ending = path.extension().unwrap_or_default().to_ascii_lowercase();
            if (ending == "jpg" || ending == "jpeg") && known.edit(photo).is_none() {
                own.push(path);
                continue;
            }
            let made = self.guarded(|| Some(self.export(photo, how)));
            problem = made
                .unwrap_or_else(|| Err("it cannot be read".into()))
                .err();
        }
        self.done(Command::Converting([0; 2]));
        if let Some(why) = problem {
            self.event(Event::Problem(format!("Not everything was copied: {why}")));
        }
        let made = std::fs::read_dir(&how.folder)
            .into_iter()
            .flatten()
            .flatten();
        let mut made: Vec<PathBuf> = made.map(|file| file.path()).collect();
        made.sort();
        let all = own.into_iter().chain(made);
        all.filter_map(|path| Some((path.clone(), std::fs::metadata(path).ok()?.len())))
            .collect()
    }

    fn check(&self, photos: &[PhotoId], cancelled: &dyn Fn() -> bool) -> bool {
        let known = self.catalog.snapshot().photos;
        let mut found = Vec::new();
        for &photo in photos {
            if cancelled() {
                break;
            }
            let path = self.catalog.photo_path(photo).ok();
            if let Some(path) = path.as_deref().filter(|path| is_video_file(path)) {
                // Decoding all of it would take far too long.
                let read = || read_metadata(path).ok();
                if path.is_file() {
                    let condition = match self.guarded(read) {
                        Some(_) => Condition::Good,
                        None => Condition::Unreadable,
                    };
                    found.push((photo, condition));
                }
                continue;
            }
            // One that is gone is noticed by the next scan.
            let Some(file) = path.and_then(|path| read_once(&path)) else {
                continue;
            };
            let health = self.guarded(|| Some(image::check(picture(&file)?)));
            let condition = match health {
                Some(Health::Good) => Condition::Good,
                Some(Health::Damaged) => Condition::Damaged,
                Some(Health::Unreadable) | None => Condition::Unreadable,
            };
            found.push((photo, condition));
        }
        self.set_conditions(&known, found)
    }

    fn original(
        &self,
        (photo, changes): (PhotoId, &Edit),
        file: &[u8],
        px: u32,
        stop: &(dyn Fn() -> bool + Sync),
    ) -> Option<Original> {
        let metadata = Metadata::parse(file)?;
        let px = longest_for(changes, (metadata.width, metadata.height), px);
        let picture = picture(file)?;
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
        let mut image = match developed {
            Some(image) => image,
            None => quickly(picture, px.min(fitting))
                .or_else(|| heic::by_card(picture, stop))
                .or_else(|| tiled(picture))
                .or_else(|| image::decode_rgba(picture, px.min(fitting)).ok())?,
        };
        if image::is_heic(picture) && heic::wants_trial() {
            self.done(Command::TryHeic(photo));
        }
        // Everything was decoded in any case. To give less of it would only mean to do the same
        // again as soon as the user zooms in further.
        let small = image.width as u64 * image.height as u64 <= WHOLE_AT_ONCE;
        let px = match !ready && !image::reduces(picture) && small {
            true => px.max(whole),
            false => px,
        };
        if stop() {
            return None;
        }
        // Halve as long as enough pixels remain.
        let longest = image.width.max(image.height);
        let mut divisor = 1;
        while longest / (divisor * 2) >= px || longest / divisor > most {
            divisor *= 2;
        }
        if divisor > 1 {
            let reduced = image.to_rgb().shrunk(
                (image.width / divisor).max(1),
                (image.height / divisor).max(1),
            );
            image = Rgba::from(&reduced);
        }
        if let Some(profile) = profile(file, &metadata).filter(|_| !ready) {
            recolor(&profile, &mut image);
        }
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
            full: failed || longest / divisor >= whole || longest / divisor * 2 > most,
        })
    }
}

/// Twenty bytes for each group: its name, then position and radius.
pub(crate) fn pack_places(places: &Places) -> Vec<u8> {
    let group = |(name, place): (&u64, &[f32; 3])| {
        let place = place.iter().flat_map(|v| v.to_le_bytes());
        name.to_le_bytes()
            .into_iter()
            .chain(place)
            .collect::<Vec<u8>>()
    };
    places.iter().flat_map(group).collect()
}

fn unpack_places(data: &[u8]) -> Places {
    let number = |b: &[u8]| f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    let groups = data.as_chunks::<20>().0.iter().map(|b| {
        let (name, place) = b.split_at(8);
        let name = name.iter().rev().fold(0, |n, &b| n << 8 | b as u64);
        (
            name,
            [number(place), number(&place[4..]), number(&place[8..])],
        )
    });
    // Whatever happened to the file, nothing must end up at no place at all.
    groups
        .filter(|(_, place)| place.iter().all(|v| v.is_finite()) && place[2] > 0.0)
        .collect()
}

/// An album in the form that a folder is compared in.
fn album_scan(photos: &[AlbumPhoto]) -> Scan {
    let files = photos.iter().map(|photo| FoundFile {
        path: photo.id.clone(),
        raw: None,
        // Unknown. This much is enough to notice changes.
        file_size: photo.width as u64 * photo.height as u64,
        modified: photo.modified,
        is_raw: false,
    });
    let mut files: Vec<FoundFile> = files.collect();
    files.sort_unstable_by(|a, b| a.path.cmp(&b.path));
    Scan {
        files,
        unreadable: Vec::new(),
    }
}

/// Which thumbnails to make.
#[derive(Clone, Copy)]
pub(crate) struct Target {
    photo: PhotoId,
    source_key: u64,
    /// What the user changed.
    edit: Edit,
    max: ThumbSize,
}

/// A photo waiting for a GPU.
pub(crate) struct GpuJob {
    /// Free for another photo once this one is made.
    _place: gpu_import::Place,
    target: Target,
    size: (u32, u32),
    hash: ContentHash,
    prepared: Prepared,
}

/// What a worker did with a photo file.
enum Made {
    Prepared(Box<GpuJob>),
    Finished(Store),
}

fn sizes(size: (u32, u32), max: ThumbSize) -> Vec<(u32, u32)> {
    stored_sizes(size.0, size.1, max)
        .map(|s| s.fit(size.0, size.1))
        .collect()
}

/// `None` if the GPU decoder does not support the file.
fn prepare(target: Target, file: &[u8], place: gpu_import::Place) -> Option<GpuJob> {
    let _scope = scope("prepare for the GPU");
    if !target.edit.is_none() {
        return None;
    }
    let picture = picture(file)?;
    if sensor(file, picture, target.max.px()).is_some() {
        return None;
    }
    let picture = enough(picture, target.max.px());
    let header = Header::parse(picture).ok()?;
    let scan = entropy::Scan::new(&header, picture).ok()?;
    let metadata = Metadata::parse(file)?;
    let size = (metadata.width, metadata.height);
    Some(GpuJob {
        _place: place,
        target,
        size,
        hash: content_hash(file),
        prepared: Prepared {
            photo: target.photo,
            header,
            scan,
            orientation: metadata.orientation,
            profile: profile(file, &metadata),
            sizes: sizes(size, target.max),
        },
    })
}

/// How many pixels the longest side of the whole photo needs, so that what is shown of it has
/// this many.
fn longest_for(edit: &Edit, whole: (u32, u32), longest: u32) -> u32 {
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
fn thumbnail(target: Target, file: &[u8]) -> Option<Store> {
    let mut longest = target.max.px();
    if !target.edit.is_none() {
        let metadata = Metadata::parse(file)?;
        longest = longest_for(&target.edit, (metadata.width, metadata.height), longest);
    }
    let decoded = decode(file, longest)?;
    Some(store_of(target, decoded, content_hash(file)))
}

/// The same from the merged picture that is shown instead of the photo, if there is one.
fn thumbnail_of(target: Target, file: &[u8], merged: Option<&[u8]>) -> Option<Store> {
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
fn store_of(target: Target, decoded: Decoded, hash: ContentHash) -> Store {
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
fn edited(image: &image::Image, edit: &Edit) -> image::Image {
    let _scope = scope("apply changes");
    let crew = memories_scheduler::Crew::take(2);
    edit::apply(image, edit, &|count, run| match &crew {
        Some(crew) => crew.split(count, run),
        None => (0..count).for_each(run),
    })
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
fn quickly(picture: &[u8], longest: u32) -> Option<Rgba> {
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

/// Pixels of an original that are given to the window at once, although fewer were asked for.
const WHOLE_AT_ONCE: u64 = 26_000_000;

/// A HEIC file of usual size, decoded by as many processors as there are to be had. `None` for
/// others.
fn tiled(picture: &[u8]) -> Option<Rgba> {
    if !image::is_heic(picture) {
        return None;
    }
    let crew = memories_scheduler::Crew::take(2);
    // If another photo has them all, half as many still help.
    let half = || std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2));
    let threads = crew.as_ref().map_or_else(half, |crew| crew.threads());
    let decoded = image::decode_heic_with(picture, threads).ok()?;
    Some(Rgba::from(&decoded))
}

/// Converts the colors of a large picture on all processors, if they are free.
fn recolor(profile: &Profile, image: &mut Rgba) {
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

/// What can be shown of a file: itself, or the preview in a RAW file.
fn picture(file: &[u8]) -> Option<&[u8]> {
    if raw::is_raw(file) {
        raw::preview(file)
    } else {
        Some(file)
    }
}

/// The smallest picture in the file that is enough for thumbnails of this size. Many
/// cameras add one of about 1600 pixels, which is decoded in a tenth of the time.
fn enough(picture: &[u8], longest: u32) -> &[u8] {
    // Twice as many pixels, so that thumbnails are as sharp as from the whole photo.
    mpo::smaller(picture, longest.saturating_mul(2)).unwrap_or(picture)
}

/// The sensor data of a RAW file, if it has to be developed to get this many pixels.
/// `preview` is the largest picture in the file.
fn sensor(file: &[u8], preview: &[u8], longest: u32) -> Option<Sensor> {
    if !raw::is_raw(file) {
        return None;
    }
    let (width, height) = image::dimensions(preview)?;
    let sensor = develop::worthy(&mut std::io::Cursor::new(file), (width, height))?;
    (longest > width.max(height)).then_some(sensor)
}

/// The color space of a photo, unless it is sRGB.
fn profile(file: &[u8], metadata: &Metadata) -> Option<Profile> {
    let marked = || metadata.adobe_rgb.then(Profile::adobe_rgb).flatten();
    Profile::embedded(picture(file)?).or_else(marked)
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
fn smaller(image: image::Image, most: u32) -> image::Image {
    let longest = image.width.max(image.height);
    if longest <= most {
        return image;
    }
    let small = |side: u32| ((side as u64 * most as u64 / longest as u64) as u32).max(1);
    image.shrunk(small(image.width), small(image.height))
}

/// `longest` is how many pixels the longest side has to have.
pub(crate) fn decode(file: &[u8], longest: u32) -> Option<Decoded> {
    let _scope = scope("decode");
    let metadata = Metadata::parse(file)?;
    let picture = picture(file)?;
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
        .ok()?;
    Some(Decoded {
        image: image.oriented(metadata.orientation),
        profile: profile(file, &metadata),
        size: (metadata.width, metadata.height),
    })
}

fn is_video_file(path: &Path) -> bool {
    let name = path.file_name().and_then(|name| name.to_str());
    name.is_some_and(is_video)
}

fn new_photo(file: &FoundFile, metadata: Metadata) -> NewPhoto {
    NewPhoto {
        path: file.path.clone(),
        raw: file.raw.clone(),
        file_size: file.file_size,
        modified: file.modified,
        taken: metadata.taken,
        device: metadata.device,
        serial: metadata.serial,
        location: metadata.location,
        shot: metadata.shot,
        lens: metadata.lens,
        caption: metadata.caption,
        width: metadata.width,
        height: metadata.height,
        duration: metadata.duration,
    }
}

/// Handler of the storage lane, which has one worker.
pub(crate) fn store(
    db: &Mutex<ThumbDb>,
    catalog: &Catalog,
    jobs: Vec<Job<Store>>,
    commands: &Mutex<Sender<Command>>,
    events: &Mutex<Events>,
) {
    let _scope = scope("store thumbnails").of(jobs.len());
    let mut db = db.lock().unwrap_or_else(PoisonError::into_inner);
    let photos: Vec<PhotoId> = jobs.iter().map(|job| job.item.target.photo).collect();
    // Hashes first: a photo with thumbnails is not read again, so stopping in
    // between must not leave it without a hash.
    let hashes = jobs.iter().map(|job| {
        let item = &job.item;
        (item.target.photo, item.target.source_key, item.hash)
    });
    let prints = jobs.iter().map(|job| {
        let item = &job.item;
        let made = || {
            let sizes = sizes(item.size, item.target.max);
            duplicates::fingerprint(&sizes, &item.levels)
        };
        (item.target.photo, item.plain.unwrap_or_else(made))
    });
    let hashed = catalog.set_hashes(hashes.collect());
    let described = catalog.set_fingerprints(prints.collect());
    if let Err(error) = hashed.wait().and(described.wait()) {
        let events = events.lock().unwrap_or_else(PoisonError::into_inner);
        events.send(Event::Problem(error.to_string()));
    }
    let mut result = Ok(());
    for job in &jobs {
        let item = &job.item;
        let levels: Vec<&[u8]> = item.levels.iter().map(Vec::as_slice).collect();
        let target = &item.target;
        let key = target.source_key ^ target.edit.key();
        let put = db.put(target.photo, key, item.size, target.max, &levels);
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
    if memories_scheduler::is_given_up() {
        return;
    }
    let commands = commands.lock().unwrap_or_else(PoisonError::into_inner);
    for command in stored {
        let _ = commands.send(command);
    }
}

/// Whether photos of `into`, or of a folder around it, are known and that folder is gone.
/// Making it anew would put the files onto another disk than the user means.
fn is_away<'a>(into: &Path, mut known: impl Iterator<Item = &'a Path>) -> bool {
    !into.is_dir() && known.any(|folder| into.starts_with(folder) && !folder.is_dir())
}
