//! Jobs that run on scheduler workers.

use crate::album::{self, Album, AlbumPhoto};
use crate::best_shot;
use crate::bring::{self, Bring, Brought, ImportFolders, Shot};
use crate::cameras::{self, Camera, Copied};
use crate::cleanup::{self, Cleanup};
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
use crate::possible::Sources;
use crate::possible::{self, Compared};
use crate::prune::{self, Bin, Moved, OpenBin, Refusal};
use crate::reach::{Need, Reach};
use crate::reading::{self, Desk, OpenReader};
use crate::review::{self, Records, Removal, Step};
use crate::scene::{self, Built, Request};
use crate::search;
use crate::second_disk::{self, Checked, SecondDisk};
use crate::stats::Sampler;
use crate::stereo;
use crate::things::{place_keys, spots, Facts, Searches};
use crate::unfinished::{self, Asked};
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
use memories_faults::{Fault, Journal, Kind};
use memories_ingest::{
    compare, is_video, read_metadata, scan_counting, scan_files, FoundFile, Metadata, Scan,
};
use memories_log::{debug, error, info, log_enabled, trace, warn, Level};
use memories_online::update::{Installed, Looked, Release, Track};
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
use std::sync::{Arc, LazyLock, Mutex, PoisonError};
use std::time::Instant;

mod exporting;
mod keeping;
mod writing;
pub(crate) use writing::Did;
mod pictures;
mod recognizing;
mod scanning;

pub(crate) use pictures::*;
pub(crate) use recognizing::{Recognition, Recognizer};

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
        Event::Stopped => error!("the library stopped because of an error"),
        Event::LibraryDamaged(way) => warn!("the way back: {way:?}"),
        Event::DecoderCrashed(file) => warn!("left out, because a decoder crashed: {file:?}"),
        Event::LeftOut(files) => warn!("left out, because the program ended twice: {files:?}"),
        Event::Careful(true) => warn!("the work in the background waits after too many ends"),
        Event::Problem(text) | Event::Warning(text) | Event::Critical(text) => warn!("{text}"),
        Event::Importer(text) => info!("{text}"),
        Event::About(news, _) => note(news),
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

/// Why a file is not opened that has made a decoder crash, or ended the program twice.
pub(crate) const LEFT_OUT: &str = "A decoder crashed when Memories read this file. Use Refresh \
                                   library in the settings to try it again";

pub(crate) enum Work {
    /// Measures for the debug overlay.
    Sample(Arc<Mutex<Option<Sampler>>>),
    /// Writes down what was recorded.
    SaveProfile,
    /// Also into this folder. `true` if the user has asked for it.
    BackUp(Option<PathBuf>, bool),
    /// Whether the disk of this folder has space again.
    Room(PathBuf),
    /// Reads all of the catalog.
    CheckLibrary,
    /// The best backup of a library that is damaged.
    FindWayBack,
    /// `true` if the user has just added it.
    Scan(FolderId, [bool; 2], Batch),
    Metadata(FolderId, Vec<FoundFile>, Batch),
    /// Lists what has to be done to add these files and folders.
    /// With the process that has begun it, if that was an earlier one.
    Plan(
        Vec<PathBuf>,
        (Bring, ImportFolders),
        PathBuf,
        Option<u32>,
        Vec<Need>,
    ),
    /// Finds out on which disks these are, for the unfinished work with this number.
    FindDisks(u32, Vec<Need>),
    /// Removes what a process has left incomplete in this folder.
    ClearUp(PathBuf, u32),
    /// Copies these photos, or moves them.
    Bring(Vec<Shot>, Bring, PathBuf, Vec<Need>),
    /// Writes a copy of a photo.
    Export(PhotoId, Arc<Export>, Vec<Need>),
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
    /// Whether missing drives are back, and whether these photos can be read again.
    /// And whether what paused work needs is there again.
    Drives(Vec<PhotoId>, Vec<(u32, Vec<Need>)>),
    /// Searches the folder of a photo, and all others that are missing.
    /// Faces, text in photos, and what photos show.
    Recognition(Recognition),
    /// See which graphics cards there are.
    FindCards,
    /// See [`crate::heic`].
    TryHeic(PhotoId),
    /// Asks for a version newer than this one. `true` if the user waits for the answer.
    LookForUpdate(String, PathBuf, Track, bool),
    /// Puts a version in the place of this file, unless it is stopped.
    /// The text is this version.
    InstallUpdate(Release, String, PathBuf, Arc<AtomicBool>),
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
    /// Reads files of photos after this one again, to find those whose contents have changed on
    /// the disk by themselves.
    Verify(PhotoId),
    /// Lists the files of pictures with duplicates, or of that of one photo.
    Review(Option<PhotoId>),
    /// Looks for cameras. With the ones that are known to be connected.
    Cameras(Vec<String>),
    /// All that are connected, each with the number of its new photos.
    Devices,
    /// The names of the folders in this one.
    ListFolder(PathBuf),
    /// A photo whose file has this name.
    FindFile(ViewId, String),
    PhotosOf(ViewId, Vec<PathBuf>),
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
    /// The same for when files were made.
    Created(PhotoId),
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
    /// Goes on with this task of the list of unfinished work, with what was said about its
    /// photos. See `work/writing.rs`. The last one ends it.
    Write(
        u32,
        Arc<Asked>,
        Arc<Vec<(PhotoId, memories_ingest::Said)>>,
        Vec<Need>,
        Arc<AtomicBool>,
    ),
    BestShot(Vec<PhotoId>),
    /// See [`crate::cleanup`]. The last one ends it.
    CleanUp(Arc<Scene>, Arc<AtomicBool>),
    /// Looks for a copy of each photo there. The last one ends it.
    SecondDisk(PathBuf, Arc<AtomicBool>),
    /// Reads the first of these files that has pictures for both eyes.
    Stereo(Vec<PhotoId>),
    /// For a photo, this file.
    OpenVideo(PhotoId, PhotoId),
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
            Work::Room(_) => "look for space",
            Work::CheckLibrary => "check the library",
            Work::FindWayBack => "find a good backup",
            Work::Scan(..) => "scan a folder",
            Work::Metadata(..) => "read metadata",
            Work::Plan(..) => "plan an import",
            Work::ClearUp(..) => "clear up",
            Work::FindDisks(..) => "look for disks",
            Work::Bring(..) => "copy photos",
            Work::Export(..) => "export",
            Work::Layout { .. } => "layout",
            Work::Drives(..) => "look for drives",
            Work::Recognition(job) => job.name(),
            Work::FindCards => "look for graphics cards",
            Work::TryHeic(_) => "compare decoders",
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
            Work::Devices => "look for devices",
            Work::ListFolder(_) => "list a folder",
            Work::FindFile(..) => "find a file",
            Work::PhotosOf(..) => "find the photos of files",
            Work::World => "read the map",
            Work::Pins(..) => "places of photos",
            Work::ChooseRemovals => "choose duplicates",
            Work::Spread(..) => "look for photos in other folders",
            Work::Space(_) => "look at the free space",
            Work::PlanRemoval(..) => "plan the removal of duplicates",
            Work::Remove(_) => "remove duplicates",
            Work::Check(_) => "check for damage",
            Work::Verify(_) => "read photos again",
            Work::Lightroom(..) => "Lightroom",
            Work::HashRaw(_) => "hash RAW files",
            Work::Locate(_) => "read locations",
            Work::Created(_) => "read when files were made",
            Work::Thumbnail { .. } => "thumbnail",
            Work::Original { .. } => "original",
            Work::Plain(..) => "photo to change",
            Work::Write(_, task, ..) => match **task {
                Asked::Copy(..) => "copy to a second disk",
                Asked::Times(_) => "write dates into files",
                Asked::OldTimes => "put old dates back",
                Asked::SideFiles(..) => "write .xmp files",
                _ => "undo .xmp files",
            },
            Work::SecondDisk(..) => "look at a second disk",
            Work::CleanUp(..) => "look for photos to do without",
            Work::BestShot(_) => "compare the shots of a burst",
            Work::Stereo(_) => "3D",
            Work::OpenVideo(..) => "open a video",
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
/// Where jobs send what they have found. Nothing is sent for one that was given up.
pub(crate) struct Outbox {
    pub commands: Mutex<Sender<Command>>,
    pub events: Mutex<Events>,
}

impl Outbox {
    /// The same about a file beside the library, which can be made again.
    pub fn beside(&self, fault: impl Into<Fault>) {
        let fault = fault.into();
        match fault.kind {
            Kind::Full => self.fault(fault),
            _ => self.event(Event::Problem(fault.to_string())),
        }
    }

    /// A failure of the library itself. What is done about it is decided in one place.
    pub fn fault(&self, fault: impl Into<Fault>) {
        self.done(Command::Fault(fault.into()));
    }
    pub fn done(&self, command: Command) {
        memories_scheduler::alive();
        if memories_scheduler::is_given_up() {
            return;
        }
        let commands = self.commands.lock();
        let _ = commands
            .unwrap_or_else(PoisonError::into_inner)
            .send(command);
    }

    pub fn event(&self, event: Event) {
        memories_scheduler::alive();
        if memories_scheduler::is_given_up() {
            return;
        }
        let events = self.events.lock();
        events.unwrap_or_else(PoisonError::into_inner).send(event);
    }
}

/// A panic in what is run counts as nothing found.
fn guarded<T>(run: impl FnOnce() -> Option<T>) -> Option<T> {
    memories_faults::attempt("a part of a job", run)
}

/// For everything that reads the contents of a file of the user. Also a crash in it counts as
/// nothing found, and then the file that is open in the [`Journal`] is left out from then on.
pub(crate) fn decoding<T: Send>(run: impl FnOnce() -> Option<T> + Send) -> Option<T> {
    memories_scheduler::isolate("a file of the user", run).ok()?
}

/// As [`read_metadata`].
pub(crate) fn metadata_of(path: &Path) -> std::io::Result<Metadata> {
    let crashed = || std::io::Error::new(std::io::ErrorKind::InvalidData, "a decoder crashed");
    decoding(|| Some(read_metadata(path))).unwrap_or_else(|| Err(crashed()))
}

/// What a look at the whole contents says. `None` if that is not possible at all.
fn health_of(file: &[u8]) -> Option<Health> {
    decoding(|| Some(image::check(&picture(file)?)))
}

/// What [`Work::Plan`] has found.
#[derive(Debug)]
pub(crate) struct Planned {
    pub how: Bring,
    pub into: PathBuf,
    pub shots: Vec<Shot>,
    pub result: Brought,
    /// Files that come from a phone after these.
    pub rest: usize,
    /// What could not be looked at, because its disk is away.
    pub away: Vec<Need>,
    /// The phone did not answer any more.
    pub stuck: bool,
}

impl Planned {
    pub fn nothing(how: Bring, into: &Path, result: Brought) -> Self {
        Self {
            how,
            into: into.to_owned(),
            shots: Vec::new(),
            result,
            rest: 0,
            away: Vec::new(),
            stuck: false,
        }
    }
}

pub(crate) struct Context {
    /// The folder of the library.
    pub library: PathBuf,
    /// Which files are open, should the program not survive one.
    pub journal: Arc<Journal>,
    pub catalog: Arc<Catalog>,
    pub reader: Reader,
    /// Which photos are blurred, as far as it was looked at since the start.
    pub blurred: Mutex<cleanup::Known>,
    pub store: Lane<Store>,
    pub hands: Arc<Hands>,
    pub gpus: Lane<GpuJob>,
    pub watcher: Watched,
    /// Longest side of a decoded original.
    pub max_original: Arc<AtomicU32>,
    pub last_original: LastOriginal,
    pub album: Option<Arc<dyn Album>>,
    pub volumes: ListVolumes,
    /// Only those that can be taken away.
    pub removable: ListVolumes,
    pub phones: Arc<dyn memories_phone::Phones>,
    /// What is still to come from one.
    pub listed: phones::Listed,
    pub bin: OpenBin,
    pub recognizer: Recognizer,
    pub out: Arc<Outbox>,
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
        self.out.done(command);
    }

    fn event(&self, event: Event) {
        self.out.event(event);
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
            Work::Recognition(job) => self.recognizer.run(job, &cancelled),
            Work::FindCards => {
                let cards = guarded(|| Some(memories_gpu::Gpu::cards()));
                self.event(Event::Cards(cards.unwrap_or_default()));
            }
            Work::TryHeic(photo) => {
                let file = self.catalog.photo_path(*photo).ok();
                let file = file.and_then(|path| read_cached(&path).ok());
                if let Some(file) = file.filter(|file| image::is_heic(file)) {
                    let crew = memories_scheduler::Crew::take(2);
                    let threads = crew.as_ref().map_or(1, |crew| crew.threads());
                    decoding(|| {
                        heic::compare(&file, threads, &cancelled);
                        Some(())
                    });
                }
            }
            Work::LookForUpdate(this, program, track, asked) => {
                // It did not start here, so the next one is waited for.
                let refused = memories_online::update::refused(program);
                let refused = refused.map(|(version, _)| version);
                let found = Online::new().newer(this, *track).map(|found| match found {
                    Looked::New(own) if Some(&own.version) == refused.as_ref() => Looked::Nothing,
                    found => found,
                });
                self.done(Command::LookedForUpdate(found.is_ok()));
                match found {
                    Ok(Looked::New(release)) => self.event(Event::Update(Update::Found(release))),
                    Ok(Looked::Nothing) if *asked => self.event(Event::Update(Update::Latest)),
                    Ok(Looked::NoAlphas) if *asked => {
                        self.event(Event::Update(Update::NoAlphas));
                    }
                    Err(error) if *asked => {
                        self.event(Event::Update(Update::Failed(error.to_string())));
                    }
                    // Without a connection, nobody has to know.
                    _ => {}
                }
            }
            Work::InstallUpdate(release, this, program, stop) => {
                let news = self.install_update(release, this, program, stop);
                self.done(Command::UpdateDone);
                self.event(Event::Update(news));
            }
            Work::BackUpForMerges(steps) => {
                let folder = self.library.join(BACKUPS);
                let catalog = self.library.join(backup::CATALOG);
                match backup::back_up(&catalog, &folder, backup::Reason::Merge) {
                    Ok(_) => {
                        backup::tidy(&folder, backup::begun(&catalog));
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
                let made = self.back_up(second.as_deref(), *asked);
                if let Err(error) = &made {
                    match error.kind {
                        // That is told on its own.
                        Kind::Full | Kind::Damaged => self.out.fault(error.clone()),
                        _ => {
                            let text = format!("The backup has failed: {error}");
                            self.event(Event::Critical(text));
                        }
                    }
                } else {
                    let all = backup::backups(&self.library.join(BACKUPS));
                    self.event(Event::Backups(all, *asked));
                }
                self.done(Command::BackedUp(made.is_ok()));
            }
            Work::Room(folder) => self.done(Command::Room(gather::has_room(folder))),
            Work::CheckLibrary => match backup::check(&self.library.join(backup::CATALOG)) {
                Ok(()) => self.done(Command::LibraryGood),
                Err(error) => self.out.fault(error),
            },
            Work::FindWayBack => {
                let way = backup::way_back(&self.library, &self.library.join(BACKUPS));
                self.event(Event::LibraryDamaged(way));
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
            Work::Scan(folder, how, batch) => self.scan(*folder, (*how, *batch), &cancelled),
            Work::Metadata(folder, files, batch) => {
                let _scope = scope("read metadata of files").of(files.len());
                let result = self.metadata(*folder, files, *batch, &cancelled);
                self.done(Command::MetadataRead(files.len(), result));
            }
            Work::ClearUp(folder, process) => unfinished::clear(folder, *process),
            Work::FindDisks(id, needs) => {
                let volumes = (self.volumes)();
                let folders = self.catalog.snapshot().folders;
                let needs = needs.iter().cloned();
                let needs = needs
                    .map(|need| need.on_its_disk(&volumes, &folders))
                    .collect();
                self.done(Command::DisksFound(*id, needs));
            }
            Work::Plan(paths, by, into, before, needs) => {
                let how = &by.0;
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
                    let planned = Planned::nothing(*how, into, Brought::default());
                    self.done(Command::Planned(planned));
                } else {
                    let snapshot = self.catalog.snapshot();
                    let known = snapshot.folders.iter();
                    // Later, making it anew could hide a disk that is not connected.
                    if before.is_none() && !is_away(into, known.map(|folder| &*folder.path)) {
                        if let Err(error) = std::fs::create_dir_all(into) {
                            warn!("the folder for new photos was not made: {error}");
                        }
                    }
                    let reach = self.reach_of_import(needs);
                    reach.look_at_all();
                    let mut paths = match reach.no_target() {
                        true => Vec::new(),
                        false => paths.clone(),
                    };
                    paths.retain(|path| !reach.skips(path));
                    // What was moved before, or deleted.
                    let staged = |path: &PathBuf| phones::is_staged(&self.library, path);
                    if before.is_some() {
                        paths.retain(|path| path.exists() || staged(path));
                    }
                    // Phones that were taken away.
                    let mut gone = Vec::new();
                    let (mut rest, mut failed) = (0, Brought::default());
                    if *how == Bring::Camera {
                        let go_on = || {
                            memories_scheduler::alive();
                            !cancelled()
                        };
                        paths.retain(|folder| {
                            if !phones::is_staged(&self.library, folder) {
                                return true;
                            }
                            let (phones, listed) = (&*self.phones, &self.listed);
                            let done = phones::fetch(&self.library, phones, folder, listed, &go_on);
                            rest += done.rest;
                            if done.gone {
                                gone.push(Need::new(folder, false));
                            } else if let (true, Some(error)) = (done.stopped, &done.error) {
                                self.event(Event::Problem(format!(
                                    "Not all photos of the phone were copied: {error}"
                                )));
                            }
                            failed.add(Brought {
                                failed: done.failed,
                                error: done.error.filter(|_| done.failed > 0),
                                ..Default::default()
                            });
                            done.connected
                        });
                    }
                    let (mut shots, mut result) = bring::plan(
                        &paths,
                        into,
                        *by,
                        &cancelled,
                        &|count| {
                            self.found.fetch_add(count, Relaxed);
                        },
                        &|folder| reach.lost(folder),
                    );
                    result.add(failed);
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
                    gone.extend(reach.away());
                    self.done(Command::Planned(Planned {
                        how: *how,
                        into: into.clone(),
                        shots,
                        result,
                        rest,
                        away: gone,
                        stuck: false,
                    }));
                }
            }
            Work::Export(photo, how, needs) => {
                let path = self.catalog.photo_path(*photo).ok();
                let inside = path.as_deref().map(|path| {
                    self.begins(path);
                    self.journal.enter("export", path)
                });
                let mut needs = needs.clone();
                needs.extend(self.library_needs());
                let reach = Reach::new(&self.volumes, needs);
                let folder = &how.folder;
                // One that the user has just chosen and that was deleted is not waited for.
                let deleted = !how.again && folder.parent().is_some_and(Path::is_dir);
                let result = if !folder.is_dir() && !deleted && reach.no_target() {
                    Err("its folder is away".into())
                } else if cancelled() {
                    Err("it was stopped".into())
                } else if matches!(inside, Some(None)) {
                    Err(LEFT_OUT.into())
                } else {
                    // Whatever is wrong with one photo, the others follow.
                    let result = guarded(|| Some(self.export(*photo, how)));
                    let result = result.unwrap_or_else(|| Err("it cannot be read".into()));
                    result.inspect_err(|_| {
                        // Otherwise it is the fault of a disk that has left.
                        let lost = path.as_deref().is_some_and(|path| reach.lost(path));
                        if !lost && !deleted {
                            reach.no_target();
                        }
                    })
                };
                let away = reach.away();
                self.done(Command::Exported(*photo, result, away));
            }
            Work::Bring(shots, how, into, needs) => {
                let mut result = Brought::default();
                let (mut places, mut half) = (Default::default(), Vec::new());
                let snapshot = self.catalog.snapshot();
                let recent = unhashed_sizes(&snapshot);
                // At the place of a disk that has left can be another one, or an empty folder.
                let reach = self.reach_of_import(needs);
                reach.look_at_all();
                for shot in shots {
                    let all = shot.all_files();
                    let lost = || reach.no_target() || all.iter().any(|file| reach.skips(file));
                    // What is left stays where it is.
                    if !cancelled() && !lost() {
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
                        let placed = shot.placed();
                        let mut try_it = || {
                            bring::bring(&placed, *how, &known, &mut from, &mut places, &mut half)
                        };
                        let mut brought = try_it();
                        if brought.failed > 0 && !all.iter().any(|file| reach.lost(file)) && !lost()
                        {
                            // A disk can also leave for a moment. If nothing was moved yet, all
                            // of it can be done again.
                            if all.iter().all(|file| file.exists()) {
                                warn!("a photo is copied once more");
                                brought = try_it();
                            }
                        }
                        let whole = brought.failed == 0;
                        if !whole && lost() {
                            // It is planned again once the disk is back.
                            (brought.failed, brought.error) = (0, None);
                        }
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
                            self.out.fault(error);
                        }
                        if *how == Bring::Camera && whole {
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
                let [new, known] = places;
                self.done(Command::Brought(result, [new, known, half], reach.away()));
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
                let plain = |photo| guarded(|| self.plain_thumb(photo));
                let name = |photo| {
                    let path = self.catalog.photo_path(photo).ok()?;
                    Some(path.file_stem()?.to_string_lossy().into_owned())
                };
                let cards = |photos| self.hands.now().cards_for(photos);
                let search = || {
                    let sources = Sources {
                        reader: &self.reader,
                        plain: &plain,
                        name: &name,
                        cards: &cards,
                    };
                    duplicates::find(snapshot, *wide, sources, &progress, &cancelled)
                };
                let found = guarded(search).map(|found| {
                    let photos = |set: &DuplicateSet| set.photos.clone();
                    let pictures = found.sets.iter().map(photos).collect();
                    let stored = self.catalog.set_fingerprints(found.prints).wait();
                    let stored = stored.and_then(|()| self.catalog.set_pictures(pictures).wait());
                    let stored = stored.and_then(|_| match found.possible {
                        Some(possible) => self.catalog.set_possible(possible).wait(),
                        None => Ok(()),
                    });
                    if let Err(error) = stored {
                        self.out.fault(error);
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
                let words = self.recognizer.desk.words(self.recognizer.gallery.looks());
                let facts = Facts {
                    snapshot,
                    words: &words,
                    places: &place_keys(snapshot, &spots, std::iter::empty()),
                    searches: &Searches::new(),
                    spots: &spots,
                    today: *today,
                };
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
                let seed = now.map_or(0, |now| now.as_nanos() as u64);
                let found = guarded(|| Some(search::examples(facts, &files, habits, seed)));
                self.event(Event::Examples(Arc::new(found.unwrap_or_default())));
            }
            Work::Drives(photos, paused) => {
                let folders = self.catalog.snapshot().folders;
                let files = |folder| self.catalog.files(folder).unwrap_or_default();
                let volumes = (self.volumes)();
                let seen = drives::look(&volumes, &folders, files);
                let can_be_read = |photo: &PhotoId| {
                    let path = self.catalog.photo_path(*photo).ok();
                    let file = path.and_then(|path| memories_ingest::open(&path).ok());
                    file.is_some_and(|mut file| {
                        std::io::Read::read(&mut file, &mut [0; 1]).is_ok_and(|read| read == 1)
                    })
                };
                let photos = photos.iter().copied().filter(can_be_read).collect();
                // One of them is enough to go on with a part.
                let back = paused.iter().filter_map(|(id, needs)| {
                    memories_scheduler::alive();
                    let now = |need: &Need| {
                        if phones::is_staged(&self.library, &need.path) {
                            // Our own folder, which is made when it is needed.
                            let ready = phones::is_ready(&self.library, &*self.phones, &need.path);
                            return ready.then(|| (need.path.clone(), need.path.clone()));
                        }
                        Some((need.path.clone(), need.now(&volumes)?))
                    };
                    let moves: Vec<_> = needs.iter().filter_map(now).collect();
                    (!moves.is_empty()).then_some((*id, moves))
                });
                let back = back.collect();
                self.done(Command::DrivesSeen(seen, photos, back));
            }
            Work::FindOriginal(photo) => {
                let found = guarded(|| self.find_folders(*photo, &cancelled));
                self.done(Command::FoldersSearched(found));
            }
            Work::Lenses(photos, true) => {
                for photo in photos {
                    let found = guarded(|| Some(self.lens(*photo)));
                    let found = found.unwrap_or((None, Err(NoLens::Unknown)));
                    self.event(Event::Lens(*photo, found.0, found.1));
                }
            }
            Work::Lenses(photos, false) => {
                let found = photos.iter().map(|photo| {
                    let found = guarded(|| Some(self.lens(*photo).1));
                    (*photo, found.unwrap_or(Err(NoLens::Unknown)))
                });
                self.done(Command::LensesFound(found.collect()));
            }
            Work::Merge(photo, series) => {
                let made = || self.merge(*photo, series, &cancelled);
                let made = memories_faults::catch("a merge", made);
                let made = made.unwrap_or_else(|_| Err("a photo cannot be read".into()));
                self.done(Command::Merged(*photo, made));
            }
            Work::Compare(photos) => {
                let names = photos.map(|photo| {
                    let path = self.catalog.photo_path(photo).ok()?;
                    Some(path.file_name()?.to_string_lossy().into_owned())
                });
                let compared = guarded(|| {
                    let columns = &self.catalog.snapshot().photos;
                    let row = |photo| columns.position(photo).map(|row| row as u32);
                    let pair = (row(photos[0])?, row(photos[1])?);
                    let plain = |photo| guarded(|| self.plain_thumb(photo));
                    let read = possible::pictures(columns, &self.reader, &plain, &[pair]);
                    let pictures = read.into_iter().next().and_then(|[a, b]| Some([a?, b?]));
                    Some(Compared::new(*photos, names.clone(), pictures))
                });
                let compared = compared.unwrap_or_else(|| Compared::new(*photos, names, None));
                self.event(Event::Compared(Arc::new(compared)));
            }
            Work::Review(only) => {
                let found = guarded(|| Some(self.review(*only)));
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
            Work::Devices => {
                let go_on = || {
                    memories_scheduler::alive();
                    !cancelled()
                };
                let with_count = |camera: Camera| {
                    let count = match phones::is_phone(&camera) {
                        // Nothing while it is locked.
                        true => phones::count_new(&self.library, &*self.phones, &camera, &go_on),
                        false => Some(cameras::count_new(&self.library, &camera, &cancelled)),
                    };
                    (camera, count.unwrap_or(0))
                };
                let found = self.connected_cameras().into_iter().map(with_count);
                let found = found.collect();
                self.event(Event::Devices(found));
            }
            Work::ListFolder(folder) => {
                let names = folders_in(folder, &cancelled);
                self.event(Event::Folders(folder.clone(), names));
            }
            Work::FindFile(view, name) => {
                let wanted = name.to_lowercase();
                let paths = self.catalog.paths().unwrap_or_default();
                let found = paths.iter().find(|(_, path)| {
                    let file = path.rsplit(['/', '\\']).next();
                    file.is_some_and(|file| file.to_lowercase() == wanted)
                });
                let found = found.map(|(photo, _)| *photo);
                self.event(Event::FileFound(*view, name.clone(), found));
            }
            Work::PhotosOf(view, files) => {
                let snapshot = self.catalog.snapshot();
                // The case of letters does not matter on some systems, and nowhere are two
                // photos meant that differ only in that.
                let same = |path: &Path| path.to_string_lossy().replace('\\', "/").to_lowercase();
                let (beside, own): (Vec<&PathBuf>, Vec<&PathBuf>) = files
                    .iter()
                    .partition(|file| file.extension().is_some_and(|end| end == "xmp"));
                let own: HashSet<String> = own.into_iter().map(|file| same(file)).collect();
                let beside: HashSet<String> = beside
                    .into_iter()
                    .map(|file| same(&file.with_extension("")))
                    .collect();
                let roots: HashMap<FolderId, &Path> = snapshot
                    .folders
                    .iter()
                    .map(|folder| (folder.id, &*folder.path))
                    .collect();
                let photos = &snapshot.photos;
                let paths = self.catalog.paths().unwrap_or_default();
                let wanted = paths.iter().filter(|(photo, path)| {
                    let row = photos.position(*photo).filter(|row| !photos.missing[*row]);
                    let root = row.and_then(|row| roots.get(&photos.folder[row]));
                    root.is_some_and(|root| {
                        let path = root.join(path);
                        own.contains(&same(&path))
                            || !beside.is_empty()
                                && beside.contains(&same(&path.with_extension("")))
                    })
                });
                let found = wanted.map(|(photo, _)| *photo).collect();
                self.event(Event::PhotosOf(*view, found));
            }
            Work::World => {
                let map = guarded(|| Some(memories_places::map::Map::load()));
                self.event(Event::World(Arc::new(map.unwrap_or_default())));
            }
            Work::Pins(view, scene) => {
                let pins = guarded(|| Some(Pins::new(scene)));
                self.event(Event::Pins(*view, Arc::new(pins.unwrap_or_default())));
            }
            Work::ChooseRemovals => {
                let found = guarded(|| Some(self.review(None).all_removals()));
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
                let spread = guarded(look).unwrap_or_default();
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
                let (steps, refused) = guarded(plan).unwrap_or_default();
                self.done(Command::RemovalPlanned(steps, refused));
            }
            Work::Remove(steps) => {
                let reach = Reach::new(&self.volumes, self.library_needs());
                let error = self.remove_all(steps, &reach, &cancelled).err();
                self.done(Command::RemovalDone(error, reach.away()));
            }
            Work::Verify(after) => {
                let (last, changed) = self.verify(*after, &cancelled);
                self.done(Command::Verified(last, changed));
            }
            Work::Check(photos) => {
                let changed = self.check(photos, &cancelled);
                self.done(Command::Checked(changed));
            }
            Work::Lightroom(sources, anyway) => {
                let look = |source: &Origin| {
                    let look = || Some(lightroom::look(&self.catalog, source, *anyway));
                    let failed = || Outcome::Failed("Reading the Lightroom catalog failed".into());
                    (source.id, guarded(look).unwrap_or_else(failed))
                };
                let all = sources.iter().map(look).collect();
                self.done(Command::LightroomRead(all));
            }
            Work::HashRaw(after) => {
                let last = guarded(|| self.hash_raw_files(*after, &cancelled));
                self.done(Command::RawHashed(last));
            }
            Work::Created(after) => {
                let last = guarded(|| self.find_created(*after, &cancelled));
                self.done(Command::CreatedRead(last));
            }
            Work::Locate(after) => {
                let mut found = false;
                let last = guarded(|| self.find_locations(*after, &mut found, &cancelled));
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
                let made = guarded(|| {
                    let path = self.catalog.photo_path(*photo).ok()?;
                    self.begins(&path);
                    let _inside = self.journal.enter("thumbnail", &path)?;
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
                    let made = thumbnail_of(target, &file, merged.as_deref());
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
                        // Tried again once it is there.
                        if memories_ingest::open(&path).is_err() {
                            self.done(Command::FileGone(*photo));
                        }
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
                        // Its folder may still count as away.
                        if !original.substitute {
                            self.done(Command::FileRead(*photo));
                        }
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
            Work::Write(id, task, said, needs, stop) => {
                let mut needs = needs.clone();
                needs.extend(self.library_needs());
                let reach = Reach::new(&self.volumes, needs);
                reach.look_at_all();
                let stop = || stop.load(Relaxed) || cancelled();
                if let Some((did, rest)) = self.write(task, said, &reach, &stop) {
                    self.done(Command::Written(*id, did, rest, reach.away()));
                }
                self.tell_what_was_written(task);
            }
            Work::BestShot(shots) => {
                // Made once, and not for every question.
                static FINDER: LazyLock<Option<memories_faces::YuNet>> =
                    LazyLock::new(|| memories_faces::YuNet::new(&Default::default()).ok());
                let finder = FINDER
                    .as_ref()
                    .map(|own| own as &dyn memories_faces::Finder);
                let look = |photo: &PhotoId| {
                    memories_scheduler::alive();
                    let path = self.catalog.photo_path(*photo).ok();
                    let path = path.filter(|_| !cancelled())?;
                    let _inside = self.journal.enter("best shot", &path)?;
                    let file = read_once(&path)?;
                    let image = decode(&file, best_shot::LONGEST)?.image;
                    best_shot::look(&image, finder)
                };
                let looked = shots.iter().map(|photo| guarded(|| look(photo)));
                let looked: Vec<_> = looked.collect();
                self.event(Event::BestShot(best_shot::choose(shots, &looked)));
            }
            Work::CleanUp(scene, stop) => {
                let stop = || stop.load(Relaxed) || cancelled();
                let tell = |how| self.event(Event::Cleanup(how));
                let paths = self.catalog.paths().unwrap_or_default();
                let paths = paths.into_iter().collect();
                let on = |done| tell(Cleanup::Looking(done));
                let photos = &scene.snapshot.photos;
                // What the user has rejected needs no suggestion.
                let rejected = |row: &u32| {
                    let mark = scene.marks.get(&photos.id[*row as usize]);
                    mark.is_some_and(|mark| mark.picked == Some(false))
                };
                let mut rows = scene.once();
                rows.retain(|row| !rejected(row));
                let found = cleanup::look(
                    photos,
                    &rows,
                    &paths,
                    &self.reader,
                    &self.blurred,
                    &stop,
                    &on,
                );
                tell(match stop() {
                    true => Cleanup::Stopped,
                    false => Cleanup::Found(found),
                });
            }
            Work::SecondDisk(folder, stop) => {
                let stop = || stop.load(Relaxed) || cancelled();
                let tell = |how| self.event(Event::SecondDisk(how));
                let folders = self.catalog.snapshot().folders.clone();
                let all = folders
                    .iter()
                    .filter(|own| own.enabled)
                    .filter_map(|own| Some((own.clone(), self.catalog.files(own.id).ok()?)));
                let all: Vec<_> = all.collect();
                let on = |done| tell(SecondDisk::Checking(done));
                let found = second_disk::check(folder, &all, &stop, &on);
                let own = volume_of(&(self.volumes)(), folder).map(|own| own.id);
                let same = |(other, _): &(memories_catalog::Folder, _)| {
                    other.volume.as_ref().map(|other| &other.id) == own.as_ref()
                };
                let found = Checked {
                    same_disk: own.is_some() && all.iter().any(same),
                    ..found
                };
                tell(match stop() {
                    true => SecondDisk::Stopped,
                    false => SecondDisk::Checked(found),
                });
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
            Work::OpenVideo(video, file) => {
                let events = self.out.events.lock();
                let waker = events.unwrap_or_else(PoisonError::into_inner).waker.clone();
                let path = self.catalog.photo_path(*file);
                let inside = path.as_ref().ok();
                let inside = inside.map(|path| self.journal.enter("play", path));
                let opened = match path {
                    Ok(_) if matches!(inside, Some(None)) => video::Opened::Failed(LEFT_OUT.into()),
                    Ok(path) if !is_video_file(&path) => {
                        video::open_picture(&path, move || waker())
                    }
                    Ok(path) => video::open(&path, move || waker()),
                    Err(error) => video::Opened::Failed(error.to_string()),
                };
                if let (video::Opened::Here(player, _), Some(inside)) = (&opened, inside) {
                    // It is open for as long as somebody watches it.
                    player.keep(Box::new(inside));
                }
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
                    let _inside = self.journal.enter("3D", &path)?;
                    decoding(|| stereo::read(&path, most))
                });
                if let Some(first) = files.first() {
                    self.event(Event::Stereo(*first, found.map(Box::new)));
                }
            }
        }
    }

    /// Photo files are untrusted. A decoder that panics counts as a failure of
    /// that photo, and is still reported, so nothing waits for it forever.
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
    fn remove_all(
        &self,
        steps: &[Step],
        reach: &Reach,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        reach.look_at_all();
        let files = |step: &Step| {
            let pairs = step.pairs.iter();
            let files = pairs.flat_map(|pair| [&pair.gone.path, &pair.kept.path]);
            files.cloned().collect::<Vec<_>>()
        };
        let skips = |step: &Step| files(step).iter().any(|file| reach.skips(file));
        let mut bin = (self.bin)()?;
        let there: Vec<Step> = steps.iter().filter(|step| !skips(step)).cloned().collect();
        prune::has_room(&there, &mut *bin).or_else(|why| {
            reach.look_at_all();
            // Otherwise the disk has left while it was asked.
            match there.iter().any(skips) {
                true => Ok(()),
                false => Err(why),
            }
        })?;
        let is_good = |file: &[u8]| health_of(file) == Some(Health::Good);
        for (i, step) in steps.iter().enumerate() {
            if cancelled() {
                break;
            }
            if skips(step) {
                self.done(Command::Removed(i, Moved::default(), true));
                continue;
            }
            self.begins(Path::new(&step.record.path));
            let moved = guarded(|| Some(prune::remove(step, &mut *bin, &is_good)));
            let moved = moved.unwrap_or_else(|| Moved {
                refusal: Some(Refusal::Stop("Something unexpected has happened".into())),
                ..Default::default()
            });
            let failed = moved.files == 0 && moved.refusal.is_some();
            // All of the files are where they were, and are looked at again later.
            if failed && files(step).iter().any(|file| reach.lost(file)) {
                self.done(Command::Removed(i, Moved::default(), true));
                continue;
            }
            let stop = match &moved.refusal {
                Some(Refusal::Stop(why)) => Err(why.clone()),
                _ => Ok(()),
            };
            self.done(Command::Removed(i, moved, false));
            stop?;
        }
        Ok(())
    }

    /// Without the folders in which photos of phones wait: these are ours, and always there.
    fn reach_of_import(&self, needs: &[Need]) -> Reach<'_> {
        let mut needs = needs.to_vec();
        needs.retain(|need| !phones::is_staged(&self.library, &need.path));
        Reach::new(&self.volumes, needs)
    }

    /// The folders of the library, for work that needs their files.
    fn library_needs(&self) -> Vec<Need> {
        let snapshot = self.catalog.snapshot();
        snapshot.folders.iter().map(Need::of).collect()
    }

    fn install_update(
        &self,
        release: &Release,
        this: &str,
        program: &Path,
        stop: &AtomicBool,
    ) -> Update {
        let Some(file) = &release.file else {
            return Update::Failed("there is no file for this computer yet".into());
        };
        // The new version can change the library so that this one cannot open it any more.
        let folder = self.library.join(BACKUPS);
        let catalog = self.library.join(backup::CATALOG);
        if let Err(error) = backup::back_up(&catalog, &folder, backup::Reason::Upgrade) {
            return Update::Failed(format!("the backup before it has failed: {error}"));
        }
        backup::tidy(&folder, backup::begun(&catalog));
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
        let noted = Installed::new(this, &release.version, Catalog::FORMAT);
        match Online::new().install(file, program, &noted, &mut progress) {
            Ok(()) => Update::Ready(release.version.clone()),
            Err(memories_online::Error::Stopped) => Update::Stopped,
            Err(error) => Update::Failed(error.to_string()),
        }
    }

    fn check(&self, photos: &[PhotoId], cancelled: &dyn Fn() -> bool) -> bool {
        let known = self.catalog.snapshot().photos;
        let mut found = Vec::new();
        for &photo in photos {
            if cancelled() {
                break;
            }
            let path = self.catalog.photo_path(photo).ok();
            let inside = path
                .as_deref()
                .map(|path| self.journal.enter("check", path));
            if matches!(inside, Some(None)) {
                continue;
            }
            if let Some(path) = path.as_deref().filter(|path| is_video_file(path)) {
                // Decoding all of it would take far too long.
                let read = || metadata_of(path).ok();
                if path.is_file() {
                    let changed = || {
                        let row = known.position(photo)?;
                        // Only what was found before: this is asked for videos that are fine, too.
                        known.condition[row].is_bad().then_some(())?;
                        Some(u128::from_le_bytes(hash_file(path)?) != known.content[row])
                    };
                    let condition = match read() {
                        Some(_) if changed() == Some(true) => Condition::Damaged,
                        Some(_) => Condition::Good,
                        // Its drive has just left.
                        None if !path.is_file() => continue,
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
            let health = health_of(&file);
            let condition = match health {
                // It can still be another picture than it was.
                Some(Health::Good) if self.is_changed(&known, photo, &file) => Condition::Damaged,
                Some(Health::Good) => Condition::Good,
                Some(Health::Damaged) => Condition::Damaged,
                Some(Health::Unreadable) | None => Condition::Unreadable,
            };
            found.push((photo, condition));
        }
        self.set_conditions(&known, found)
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
        vanished: false,
        documents: Vec::new(),
        ignored: Default::default(),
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

/// Pixels of an original that are given to the window at once, although fewer were asked for.
const WHOLE_AT_ONCE: u64 = 26_000_000;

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
    let send = |all: Vec<Command>| {
        if memories_scheduler::is_given_up() {
            return;
        }
        let commands = commands.lock().unwrap_or_else(PoisonError::into_inner);
        for command in all {
            let _ = commands.send(command);
        }
    };
    // A full disk says nothing about these photos.
    let failed = |fault: Fault| {
        let answer = match fault.kind {
            Kind::Full | Kind::Damaged => Command::ThumbWaits,
            _ => Command::ThumbFailed,
        };
        let photos = photos.iter().copied().map(answer);
        std::iter::once(Command::Fault(fault))
            .chain(photos)
            .collect()
    };
    if let Err(error) = hashed.wait().and(described.wait()) {
        match Fault::from(error) {
            fault if matches!(fault.kind, Kind::Full | Kind::Damaged) => {
                return send(failed(fault));
            }
            fault => send(vec![Command::Fault(fault)]),
        }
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
    send(match result {
        Ok(()) => photos.iter().copied().map(Command::ThumbStored).collect(),
        Err(error) => failed(error.into()),
    });
}

/// Whether photos of `into`, or of a folder around it, are known and that folder is gone.
/// Making it anew would put the files onto another disk than the user means.
fn is_away<'a>(into: &Path, mut known: impl Iterator<Item = &'a Path>) -> bool {
    !into.is_dir() && known.any(|folder| into.starts_with(folder) && !folder.is_dir())
}

/// The most folders that are offered of one folder.
const MOST_LISTED: usize = 2000;

/// The names of the folders in one, sorted, without the hidden ones. Empty if it
/// cannot be read.
fn folders_in(folder: &std::path::Path, cancelled: &dyn Fn() -> bool) -> Vec<String> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut names = Vec::new();
    for entry in entries {
        if cancelled() || names.len() >= MOST_LISTED {
            break;
        }
        memories_scheduler::alive();
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            let name = entry.file_name().into_string().ok();
            names.extend(name.filter(|name| !name.starts_with('.')));
        }
    }
    names.sort_by_key(|name| name.to_lowercase());
    names
}
