//! The thread that owns the engine's state and decides what to do next.

use crate::bring::{Bring, Brought, ImportFolders, Shot};
use crate::cameras::{self, Camera};
use crate::disk::real_path;
use crate::drives::{Search as OriginalSearch, Seen};
use crate::duplicates::DuplicateSet;
use crate::edits::{self, EditChange};
use crate::export::{self, Export, ExportChoices, ExportFormat, Exported};
use crate::failing::{self, Failed};
use crate::first_look::FirstLook;
use crate::gather::LowSpace;
use crate::gpu_import::{GpuImport, Hands, BATCH_BYTES, BATCH_PHOTOS, PARALLEL_BATCHES};
use crate::habits::Habits;
use crate::history::{Change, History, Noted};
use crate::lenses::NoLens;
use crate::lightroom::{Found, Lightroom, Outcome};
use crate::looking::{Gallery, OpenLooker};
use crate::memory::Shortage;
use crate::nest;
use crate::overview::{self, Telling};
use crate::people::{self, AboutFaces, FaceModelNews, OpenFaces, PeopleGuess};
use crate::prune::{Moved, OpenBin, Refusal, CAN_REMOVE};
use crate::reading::{Desk, OpenReader};
use crate::review::{Removal, Step};
use crate::scene::{self, Request, Scene, View};
use crate::stats::{self, Memory, Sampler, Stats};
use crate::things::{self, Facts, Searches};
use crate::tiny::TinyAtlas;
use crate::trips::Trips;
use crate::unfinished::{was_moved, Asked, Entry, Going, Unfinished};
use crate::volumes::ListVolumes;
use crate::work::{
    self, Context, Events, GpuLane, Kept, LastOriginal, Searched, Slots, Watched, Work,
};
use crate::Forget;
use crate::{
    Album, Background, Event, Preferences, Progress, Quiet, Removed, SlidesPlace, Source, ViewId,
    Want, BACKUPS, MAIN_VIEW,
};
use memories_catalog::Unseen;
use memories_catalog::{
    backup, fields, with_clock, Batch, Came, Catalog, Clock, Condition, Error, Fields, FileRecord,
    Source as Origin, Thing, LONGEST_NOTE, NO_DEVICE,
};
use memories_catalog::{Snapshot, PERSON};
use memories_cluster::{layout_name, Criterion, Places, MOST_CRITERIA};
use memories_core::{FolderId, KnownLens, PhotoId, Priority, Settings, ThumbSize};
use memories_ingest::FoundFile;
use memories_log::{debug, info, warn, LevelFilter, Levels};
use memories_profile::scope;
use memories_scheduler::{Job, Lane, LaneConfig, Scheduler, Task, Ticket};
use memories_thumbdb::{Options, Reader, ThumbDb};
use notify::Watcher as _;
use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// Files whose metadata is read by one job and stored in one command.
const METADATA_BATCH: usize = 64;
/// Drives answer many small requests at once much faster than one by one. These
/// threads mostly wait, so their number does not depend on the processor. See
/// "Disk access" in docs/architecture.md for the measurements.
const PARALLEL_READS: usize = 16;
/// Jobs that copy or move photos at the same time, and photos in each. More would
/// only slow down drives with moving parts.
const PARALLEL_COPIES: usize = 4;
const SHOTS_IN_JOB: usize = 8;
/// Photos that are exported at the same time. Each needs up to a gigabyte while it is
/// decoded completely.
const PARALLEL_EXPORTS: usize = 2;
/// Between two looks for cameras and memory cards.
const CAMERA_INTERVAL: Duration = Duration::from_secs(3);
/// Between two looks whether missing drives are back.
const DRIVE_INTERVAL: Duration = Duration::from_secs(3);
/// Slideshows that begin together.
const MOST_SHOWS: usize = 16;

fn slides_text(places: &[SlidesPlace]) -> String {
    let line = |place: &SlidesPlace| {
        let group = place.group.map_or("-".into(), |id| id.to_string());
        format!("{group} {}", place.screen.replace(['\n', '\r'], " "))
    };
    places.iter().map(line).collect::<Vec<_>>().join("\n")
}

/// Shortest time between two layouts while photos keep arriving.
const LAYOUT_INTERVAL: Duration = Duration::from_millis(500);
/// Shortest time between two searches for copies that nobody asked for.
const SEARCH_INTERVAL: Duration = Duration::from_secs(20);
/// Time between layouts during an import that only makes thumbnails.
const HASH_INTERVAL: Duration = Duration::from_secs(10);
/// Files checked for damage at a time.
const CHECK_BATCH: usize = 8;
/// Shortest time between progress reports and between tiny image updates.
const REPORT_INTERVAL: Duration = Duration::from_millis(100);
/// Time between two measurements for the debug overlay.
const STATS_INTERVAL: Duration = Duration::from_secs(1);
/// Quiet time after a change on disk before the folder is scanned again.
const WATCH_DELAY: Duration = Duration::from_secs(3);
/// Time between two looks at how many photos were found, while there are scans.
const COUNT_INTERVAL: Duration = Duration::from_millis(250);
/// Time between two notes about which photos of an export are left.
const LEFT_INTERVAL: Duration = Duration::from_secs(5);
/// Time between two looks at the free space, and while files are being written.
const SPACE_INTERVAL: Duration = Duration::from_secs(10 * 60);
const SPACE_BUSY: Duration = Duration::from_secs(20);
/// Time between two looks whether a new day has begun.
const DAY_INTERVAL: Duration = Duration::from_secs(10 * 60);
/// The setting with the last day whose photos of earlier years the user was told about.
const GREETED: &str = "on_this_day";
/// Until the first look for a new version after the start, between two looks, and after one
/// without an answer.
const UPDATE_FIRST: Duration = Duration::from_secs(20);
const UPDATE_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const UPDATE_AGAIN: Duration = Duration::from_secs(60 * 60);
/// People are guessed after so many batches of photos with new faces.
const FACES_NEW: usize = 24;
/// The search knows new texts after so many photos.
const TEXTS_NEW: usize = 200;
/// The setting with what the user has searched for.
const HABITS: &str = "searches";
/// The notices that are not dismissed, as the window wrote them.
const NOTICES: &str = "notices";

fn seconds_now() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |since| since.as_secs())
}
/// Time between two backups.
const BACKUP_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// After one that has failed.
const BACKUP_AGAIN: Duration = Duration::from_secs(60 * 60);
/// Time between two looks whether a linked catalog of Lightroom has changed.
const LINK_INTERVAL: Duration = Duration::from_secs(30);
/// Time between two looks at how much memory is left, while there is something to do.
const MEMORY_INTERVAL: Duration = Duration::from_secs(3);
/// The same while nothing happens here. Other programs may need it.
const MEMORY_REST: Duration = Duration::from_secs(30);

pub(crate) enum Command {
    AddFolder(PathBuf),
    AddFiles(PathBuf, Vec<String>),
    Bring(Vec<PathBuf>, Bring, PathBuf),
    Export(Vec<PhotoId>, ExportFormat, PathBuf),
    MoveFolder(FolderId, PathBuf),
    RemoveFolder(FolderId),
    EnableFolder(FolderId, bool),
    /// A catalog, and `true` to follow it.
    Lightroom(PathBuf, bool),
    Unlink(u32),
    Rescan,
    FindDuplicates,
    Compare([PhotoId; 2]),
    TellSame([PhotoId; 2], Option<bool>),
    Review(Option<PhotoId>),
    /// All that are connected, and for those that are new how many photos are.
    CamerasFound(Vec<(Camera, Option<usize>)>),
    World,
    Pins(ViewId, Arc<Scene>),
    /// `true` if only identical files may go.
    RemoveDuplicates(Vec<Removal>, bool),
    StopRemoving,
    ShowAllPhotos,
    OpenView(ViewId, View),
    CloseView(ViewId),
    Locate(PhotoId),
    Stereo(Vec<PhotoId>),
    OpenVideo(PhotoId),
    Files(ViewId, Vec<PhotoId>),
    AsJpeg(ViewId, Vec<PhotoId>),
    Assign(Vec<PhotoId>, String, String),
    Edit(Vec<PhotoId>, EditChange),
    Merge(Vec<PhotoId>),
    Note(Vec<PhotoId>, String),
    FindOriginal(PhotoId),
    FoldersSearched(Option<Searched>),
    Program(String, PathBuf),
    LookForUpdate,
    /// Whether there was an answer.
    LookedForUpdate(bool),
    InstallUpdate(memories_online::update::Release),
    StopUpdate,
    UpdateDone,
    FetchFaceModel(String),
    StopFaceModel,
    FaceModelFetched(String, FaceModelNews),
    /// Whether the models are ready for use, and are others than before.
    FacesOpened(Result<bool, FaceModelNews>),
    /// The last photo that was looked at, or `None` if there are no more, and whether there
    /// was something new.
    /// Whether there were faces in the photo.
    FacesLooked(bool),
    UnseenFound(Vec<Unseen>, Option<PhotoId>),
    TellFaces(Vec<u32>, AboutFaces),
    GuessPeople,
    PeopleGuessed(Option<Arc<PeopleGuess>>),
    /// What was read before is loaded, and the model, if the user wants more to be read.
    TextsOpened(Result<(), FaceModelNews>),
    /// Photos to read, and where to go on. `None` if there are no more.
    UnreadFound(Vec<Unseen>, Option<PhotoId>),
    TextRead,
    ForgetTexts,
    LooksForgotten(Result<(), memories_catalog::Error>),
    FetchLookModel,
    StopLookModel,
    LookModelFetched(FaceModelNews),
    LooksOpened(Result<(), FaceModelNews>),
    UnsightedFound(Vec<Unseen>, Option<PhotoId>),
    PhotoSeen,
    ForgetLooks,
    TextsForgotten(Result<(), memories_catalog::Error>),
    ForgetFaces,
    FacesForgotten(Result<(), memories_catalog::Error>),
    SuggestSearches,
    Searched(String),
    ForgetSearches(Forget),
    DrivesSeen(Seen),
    /// Looks what is known about the lens of a photo, for the editor.
    Lens(PhotoId),
    /// Corrects what the lenses of these photos did.
    CorrectLenses(Vec<PhotoId>),
    LensesFound(Vec<(PhotoId, Result<KnownLens, NoLens>)>),
    /// Why there is no merged picture, if there is none.
    Merged(PhotoId, Result<(), String>),
    Plain(PhotoId, u32),
    Tell(Vec<PhotoId>, Telling),
    /// The user has confirmed it.
    WriteTimes(Vec<PhotoId>),
    TimesWritten(crate::TimesWritten),
    /// The user has confirmed it.
    RestoreTimes,
    TimesRestored(crate::TimesRestored),
    /// A thing and a keyword.
    Tag(Thing, String),
    Untag(Thing, u32),
    Search(String),
    /// The words, and the name of the group.
    SaveSearch(String, String),
    Unassign(Vec<PhotoId>, u32),
    Clear(Vec<PhotoId>, u32),
    /// `true` if it may become one with another that has the name.
    RenameValue(u32, String, bool),
    /// See [`crate::Engine::change_merges`].
    SaveMerges(Vec<memories_catalog::Step>),
    /// The same after a backup.
    ChangeMerges(Vec<memories_catalog::Step>),
    /// The number of a group, and its color.
    ColorValue(u32, u8),
    RemoveValue(u32),
    /// A group, and the name of the one that it goes into.
    Nest(u32, Option<String>),
    LookOutside(PathBuf),
    WatchSpace(PathBuf),
    /// Disks with little space left.
    SpaceFound(Vec<LowSpace>),
    /// Whether duplicates go before.
    Consolidate(PathBuf, bool),
    RemovalsChosen(Vec<Removal>),
    /// What moves where, and whether there is room for it.
    GatherPlanned(Vec<PathBuf>, PathBuf, bool),
    /// When it was really taken, and whether that is only for the same day.
    CorrectClock(PhotoId, i64, bool),
    ResetClock(u32),
    SetPreferences(Box<Preferences>),
    KeepNotices(String),
    /// `true` to undo, `false` to do it again.
    Step(bool),
    Want(Vec<Want>),
    WatchStats(bool),
    SaveProfile,
    TakeBack(Arc<Scene>),
    /// For tests: as if the computer had this much from now on.
    PretendMemory(Memory),
    BackUp,
    /// Whether that was possible.
    BackedUp(bool),
    Sampled(Box<Stats>),
    Quit,

    // From jobs.
    /// In place of one that has failed, after what others wait for.
    Failed(Failed),
    /// The next change begins another one.
    LayoutFailed,
    /// A photo that shows which decoder is the best one here.
    TryHeic(PhotoId),
    /// What has to be copied or moved into this folder, and what is not a photo.
    Planned(Bring, PathBuf, Vec<Shot>, Brought),
    /// Some of it is done.
    Brought(Brought),
    /// One photo is written, or why not.
    Exported(PhotoId, Result<(), String>),
    /// Photos left to make JPEG files of, and all of them.
    Converting([usize; 2]),
    /// Which duplicates go, and why others stay.
    RemovalPlanned(Vec<Step>, Vec<String>),
    /// What was moved to the recycle bin for one of them.
    Removed(usize, Moved),
    /// No more follow. With the reason if that was not the last one.
    RemovalDone(Option<String>),
    Scanned {
        folder: FolderId,
        files: Vec<FoundFile>,
    },
    /// The disk of a folder was found in another place. From and to.
    FolderMoved(PathBuf, PathBuf),
    /// The last photo of which the RAW file was hashed. `None` after all.
    RawHashed(Option<PhotoId>),
    /// The last photo of which the location was looked for, `None` after all, and
    /// whether any was found.
    LocationsRead(Option<PhotoId>, bool),
    /// Files in the job, and how many of them failed.
    MetadataRead(usize, usize),
    LayoutReady {
        scene: Arc<Scene>,
        views: Vec<(ViewId, Arc<Scene>)>,
        kept: Kept,
        missing: Vec<PhotoId>,
        unchecked: Vec<PhotoId>,
    },
    /// What a look at each catalog of Lightroom has shown.
    LightroomRead(Vec<(u32, Outcome)>),
    /// A check for damage has ended, and changed what is known.
    Checked(bool),
    /// Photos that are copies of others if they are damaged.
    Suspects(Vec<PhotoId>),
    /// Outside of a check.
    DamageFound,
    /// The file of this photo could not be opened.
    FileGone(PhotoId),
    /// Photos left to compare.
    Comparing(usize),
    /// `None` if the search failed or was cancelled.
    DuplicatesFound(Option<Vec<DuplicateSet>>),
    ThumbStored(PhotoId),
    ThumbFailed(PhotoId),
    /// Their files are at other places now, or were changed.
    Renewed(Vec<PhotoId>),
    /// A GPU could not make these thumbnails. The CPU has to.
    GpuDeclined(PhotoId, Priority),
    /// Photo and size of a read, and whether it was there.
    ThumbRead(PhotoId, ThumbSize, bool),
    /// Photo and requested size.
    /// With what would have cancelled it, by which it is known.
    OriginalDone(PhotoId, u32, Arc<AtomicBool>),
    /// Files changed below these paths.
    DiskChanged(Vec<PathBuf>),
}

struct Loading {
    ticket: Ticket,
    stop: Option<Arc<AtomicBool>>,
}

impl Loading {
    fn cancel(&self) {
        self.ticket.cancel();
        if let Some(stop) = &self.stop {
            stop.store(true, Relaxed);
        }
    }
}

/// Photos on their way into the library.
struct Bringing {
    how: Bring,
    into: PathBuf,
    waiting: VecDeque<Shot>,
    /// Jobs that have not reported yet.
    jobs: usize,
    photos: usize,
    result: Brought,
    request: Asking,
}

/// In the list of unfinished work, and the process that has begun it, if that was an
/// earlier one.
#[derive(Clone, Copy)]
struct Asking {
    id: u32,
    before: Option<u32>,
}

/// When it was asked for, the latest first, whether it is outside the window, and its
/// rank.
type InLine = (Reverse<u64>, bool, u32);

/// A thumbnail that is being made, or will be soon.
struct Making {
    ticket: Ticket,
    priority: Priority,
}

/// Photos that are being exported.
struct Exporting {
    how: Arc<Export>,
    waiting: VecDeque<PhotoId>,
    /// In jobs that have not reported yet.
    running: Vec<PhotoId>,
    all: usize,
    result: Exported,
    /// In the list of unfinished work.
    id: u32,
}

/// Duplicates that are moved to the recycle bin.
struct Removing {
    /// Of the job that runs.
    ticket: Ticket,
    /// `None` while it is not decided yet. Then with the number in the list of unfinished
    /// work.
    steps: Option<(Arc<Vec<Step>>, u32)>,
    left: usize,
    all: usize,
    result: Removed,
}

/// What is kept while the debug overlay is shown.
struct Watch {
    /// Made by the first job, which may take a moment.
    sampler: Arc<Mutex<Option<Sampler>>>,
    next: Instant,
    /// A worker is measuring.
    busy: bool,
}

struct Coordinator {
    events: Events,
    catalog: Arc<Catalog>,
    reader: Reader,
    watcher: Watched,
    work: Lane<Work>,
    /// Only for [`Work::Metadata`].
    headers: Lane<Work>,
    reads: Lane<(PhotoId, ThumbSize)>,
    preferences: Preferences,
    /// Tell which graphics cards there are.
    asks_cards: bool,
    /// Import jobs submitted at a time. The rest waits here, not in the queue.
    import_limit: usize,
    hands: Arc<Hands>,

    scene: Arc<Scene>,
    /// By the name of the criteria.
    slots: HashMap<String, Slots>,
    /// By [`work::places_name`].
    places: HashMap<String, Arc<Places>>,
    epoch: u32,
    /// Shown instead of all photos.
    duplicates: Option<Arc<Vec<DuplicateSet>>>,
    /// Shown in windows of their own.
    views: Vec<(ViewId, Arc<View>)>,
    searching: bool,
    /// The user asked for the result, so show it.
    show_found: bool,
    /// Everything is to move into this folder.
    consolidating: Option<(PathBuf, Stage)>,
    /// Folders that may have nothing left after that.
    emptied: Vec<FolderId>,
    /// Photos have changed since the last search for copies.
    search_due: bool,
    /// Pictures that are being merged.
    merging: usize,
    /// Searches also look for what may be the same picture, since the user has asked for
    /// duplicates once. So photos that come later are not left out.
    search_wide: bool,
    last_search: Option<Instant>,
    layout_running: bool,
    layout_needed: bool,
    /// New hashes can reveal identical files, which are shown once.
    hashes_new: bool,
    last_layout: Option<Instant>,

    tiny: TinyAtlas,
    tiny_changed: bool,

    scanning: HashSet<FolderId>,
    /// Folders that the user has just added. They are what is at their path now,
    /// whichever disk that is.
    chosen: HashSet<FolderId>,
    /// Folders to scan at a given time.
    scan_at: HashMap<FolderId, Instant>,
    /// RAW files of photos after this one may need a hash. Done when idle.
    raw_after: Option<PhotoId>,
    hashing_raw: bool,
    history: History,
    /// Only what these words find is shown.
    search_text: String,
    /// The same for photos of which the location was never looked for.
    locate_after: Option<PhotoId>,
    locating: bool,
    files: VecDeque<(FolderId, Vec<FoundFile>)>,
    file_jobs: usize,
    files_in_jobs: usize,
    /// Photos being copied or moved into the library, one request at a time.
    bringing: Option<Bringing>,
    to_bring: VecDeque<(Vec<PathBuf>, Bring, PathBuf, Asking)>,
    /// The first one is running.
    exporting: VecDeque<Exporting>,
    converting: [usize; 2],
    planning: Option<Asking>,
    removing: Option<Removing>,
    /// Photos have got the positions of others in the catalog.
    slots_changed: bool,
    unfinished: Unfinished,
    /// When it was last told which photos of an export are left.
    left_told: Instant,
    /// See [`Progress::found`].
    found: Arc<AtomicUsize>,
    /// See [`Progress::file`].
    file: Arc<Mutex<String>>,
    /// When to look at that number again.
    count_at: Instant,

    missing: VecDeque<PhotoId>,
    making: HashMap<PhotoId, Making>,
    /// Those in `missing` that are made already, because the user looks at them.
    ahead: HashSet<PhotoId>,
    /// Thumbnails to make before all in `missing`, in this order.
    line: BTreeSet<(InLine, PhotoId)>,
    places_in_line: HashMap<PhotoId, InLine>,
    /// How often the user interface has said what it wants.
    asked: u64,
    /// Got their thumbnails since the last layout began, which may not know it.
    made: HashSet<PhotoId>,
    /// The last one with everything in it, not only what was searched for.
    last_arranged: Option<Arc<Scene>>,
    /// Catalogs of Lightroom to read once or to follow.
    sources: Vec<Origin>,
    /// They have to be read, even if they have not changed.
    sources_due: bool,
    reading_sources: bool,
    /// The user waits for that, or for it to begin.
    reading_for_user: bool,
    /// They were due, but one could not be read then.
    sources_missed: bool,
    /// The next look at them.
    look_at: Instant,
    /// The user knows that these cannot be read.
    told: HashSet<u32>,
    back_up_at: Instant,
    /// In days since 1970, where the computer is, and when to look again.
    today: i64,
    /// Imports that go on, and which the photos of a folder belong to if the user has just
    /// added it.
    open_batches: Vec<Batch>,
    batches: HashMap<FolderId, Batch>,
    last_batch: u64,
    /// The names of the layout that the catalog knows to be shown, and on which day.
    noted: Option<(String, String, i64)>,
    day_at: Instant,
    /// The user was told about this day in earlier years.
    greeted: bool,
    /// What the user has searched for.
    habits: Habits,
    /// Seconds since 1970 when the program started.
    began: u64,
    /// The models for faces are ready, and the user wants them to be used.
    faces_open: bool,
    /// Photos up to this one were looked at. `None` if there are no more.
    faces_after: Option<PhotoId>,
    finding_unseen: bool,
    to_look: VecDeque<Unseen>,
    /// How many are looked at now, and how many at most.
    looking: usize,
    most_looking: usize,
    cores: usize,
    /// Batches with something new since people were guessed.
    faces_new: usize,
    people_due: bool,
    guessing_people: bool,
    desk: Arc<Desk>,
    gallery: Arc<Gallery>,
    looks_open: bool,
    opening_looks: bool,
    /// The wish changed while it was opened.
    looks_wish: bool,
    looks_after: Option<PhotoId>,
    to_see: VecDeque<Unseen>,
    finding_unsighted: bool,
    seeing: usize,
    seen_new: usize,
    fetching_look: Option<Arc<AtomicBool>>,
    /// The model that reads is ready, and the user wants it to be used.
    texts_open: bool,
    opening_texts: bool,
    /// The user has changed that since it began.
    texts_wish: bool,
    /// Photos up to this one are in `to_read`, or were read. `None` if there are no more.
    texts_after: Option<PhotoId>,
    finding_unread: bool,
    to_read: VecDeque<Unseen>,
    /// How many are read now, and how many at most.
    reading: usize,
    most_reading: usize,
    /// Since the last scene.
    texts_new: usize,
    /// Set to stop a download.
    fetching_model: Option<Arc<AtomicBool>>,
    /// The version that runs, and its file.
    program: Option<(String, PathBuf)>,
    /// When to look for a new one, if the user wants that.
    update_at: Instant,
    /// One is on its way. Set to stop it.
    updating: Option<Arc<AtomicBool>>,
    /// The folder of the catalog and the thumbnails.
    data: PathBuf,
    /// Where imported photos go.
    imports: Option<PathBuf>,
    /// Cameras and cards that are connected, and the next look.
    cameras: Vec<String>,
    cameras_at: Instant,
    looking_for_cameras: bool,
    /// The next look for missing drives, and what the last one has seen.
    drives_at: Instant,
    looking_for_drives: bool,
    drives: Seen,
    /// The next look at the free space.
    space_at: Instant,
    looking_at_space: bool,
    /// Disks that the user was told about.
    low: Vec<LowSpace>,
    shortage: Shortage,
    /// The last look at the memory.
    memory_at: Option<Instant>,
    pretended: Option<Memory>,
    backing_up: bool,
    failed: HashSet<PhotoId>,
    /// Photos that got another file while a thumbnail was made from the old one.
    again: HashSet<PhotoId>,

    /// Files that need a look for damage. Done when idle.
    to_check: VecDeque<PhotoId>,
    checking: bool,
    /// Photos not to be checked, and not to be looked for, a second time before
    /// the next full scan.
    checked: HashSet<PhotoId>,
    gone: HashSet<PhotoId>,

    wanted: HashMap<(PhotoId, Source), Want>,
    loading: HashMap<(PhotoId, Source), Loading>,
    /// Originals that were answered and are still on the list of wants, which may
    /// have been sent before the answer was received.
    answered: HashSet<(PhotoId, Source)>,
    watch: Option<Watch>,
    /// How long the last original took, in milliseconds, and its size.
    last_original: LastOriginal,

    progress: Progress,
    reported: Progress,
    last_report: Instant,
}

/// What the engine gets from the system in other ways than as files.
pub(crate) struct Outside {
    pub album: Option<Arc<dyn Album>>,
    pub volumes: ListVolumes,
    pub removable: ListVolumes,
    pub phones: Arc<dyn memories_phone::Phones>,
    /// Notice changes in the folders at once.
    pub watch: bool,
    pub bin: OpenBin,
    pub faces: OpenFaces,
    pub reader: OpenReader,
    pub looker: OpenLooker,
}

pub(crate) fn run(
    data_dir: PathBuf,
    gpus: GpuImport,
    commands: Sender<Command>,
    inbox: Receiver<Command>,
    events: Events,
    max_original: Arc<AtomicU32>,
    outside: Outside,
) {
    let started = Instant::now();
    // Also if the library cannot be opened, because then they are needed.
    let known = backup::backups(&data_dir.join(BACKUPS));
    let last = known.iter().find(|b| b.reason == backup::Reason::Usual);
    // The clock may have been wrong.
    let age = last.map_or(BACKUP_INTERVAL, |b| b.made.elapsed().unwrap_or_default());
    let opened = open(&data_dir);
    events.send(Event::Backups(
        backup::backups(&data_dir.join(BACKUPS)),
        false,
    ));
    let (catalog, db) = match opened {
        Ok(opened) => opened,
        Err(message) => return events.send(Event::Fatal(message)),
    };
    let catalog = Arc::new(catalog);
    let reader = db.reader();
    let preferences = load_preferences(&catalog);
    let notices = catalog.setting(NOTICES).ok().flatten();
    events.send(Event::KeptNotices(notices.unwrap_or_default()));
    let [jpeg, beside] = crate::write_times::kept(&data_dir);
    events.send(Event::OldDates { jpeg, beside });
    let habits = catalog.setting(HABITS).ok().flatten();
    let habits = Habits::read(&habits.unwrap_or_default());
    let snapshot = catalog.snapshot();
    info!(
        "library {} with {} photos in {} folders, opened in {:?}",
        data_dir.display(),
        snapshot.photos.len(),
        snapshot.folders.len(),
        started.elapsed()
    );
    drop(snapshot);
    let recovery = db.recovery();
    if recovery != Default::default() {
        warn!("thumbnails were repaired: {recovery:?}");
    }
    events.send(Event::Preferences(Box::new(preferences.clone())));
    FirstLook::keep(&data_dir, &preferences);

    let mut scheduler = Scheduler::new();
    let own = commands.clone();
    // Whoever waits for a job that fails or hangs has an answer nevertheless.
    let answering = || {
        let (commands, events) = (own.clone(), events.clone());
        move |work: &Work| failing::of_work(work, &commands, &events)
    };
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    let store = {
        let (db, commands) = (Mutex::new(db), Mutex::new(commands.clone()));
        let catalog = catalog.clone();
        let events = Mutex::new(events.clone());
        let config = LaneConfig::new("store", 1, cores * 2).batches(64, u64::MAX);
        let answers = own.clone();
        let fallback = move |store: &work::Store| {
            let photo = store.photo();
            let failed = Command::ThumbFailed(photo);
            failing::of_photo("store a thumbnail", photo, &answers, failed)
        };
        let handler = move |jobs| work::store(&db, &catalog, jobs, &commands, &events);
        scheduler.add_watched_lane(config, handler, fallback)
    };
    let reads = {
        let (reader, commands) = (reader.clone(), Mutex::new(commands.clone()));
        let events = Mutex::new(events.clone());
        let config = LaneConfig::new("read", PARALLEL_READS, 100_000).batches(16, u64::MAX);
        let handler = move |jobs: Vec<Job<(PhotoId, ThumbSize)>>| {
            read_thumbs(&reader, &jobs, &commands, &events)
        };
        let answers = own.clone();
        scheduler.add_watched_lane(config, handler, move |&(photo, size)| {
            let none = Command::ThumbRead(photo, size, false);
            failing::of_photo("read a thumbnail", photo, &answers, none)
        })
    };
    let watcher = {
        let commands = Mutex::new(commands.clone());
        notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            // Our own reading must not trigger another scan.
            let relevant = |event: &notify::Event| !event.kind.is_access();
            if let Some(event) = event.ok().filter(relevant) {
                let commands = commands.lock().unwrap_or_else(PoisonError::into_inner);
                let _ = commands.send(Command::DiskChanged(event.paths));
            }
        })
    };
    let watcher: Watched = Arc::new(Mutex::new(watcher.ok().filter(|_| outside.watch)));
    let spared = preferences.spared_gpus.clone();
    let mode = gpus;
    let hands = Arc::new(Hands::new(mode, cores, spared));
    let gpus = {
        let handler = GpuLane {
            hands: hands.clone(),
            catalog: catalog.clone(),
            store: store.clone(),
            commands: Mutex::new(commands.clone()),
            events: Mutex::new(events.clone()),
        };
        let mut config = LaneConfig::new("gpu", PARALLEL_BATCHES, BATCH_PHOTOS)
            .batches(BATCH_PHOTOS, BATCH_BYTES);
        config.background_workers = PARALLEL_BATCHES;
        let answers = own.clone();
        scheduler.add_watched_lane(
            config,
            move |jobs| handler.run(jobs),
            move |job: &work::GpuJob| {
                let photo = job.photo();
                // The processor makes it instead.
                let again = Command::GpuDeclined(photo, Priority::Import);
                failing::of_photo(
                    "make a thumbnail on a graphics card",
                    photo,
                    &answers,
                    again,
                )
            },
        )
    };
    let last_original = LastOriginal::default();
    let found = Arc::new(AtomicUsize::new(0));
    let file = Arc::new(Mutex::new(String::new()));
    let desk = Arc::new(Desk::default());
    let gallery = Arc::new(Gallery::default());
    let context = Arc::new(Context {
        desk: desk.clone(),
        open_reader: outside.reader,
        gallery: gallery.clone(),
        open_looker: outside.looker,
        library: data_dir.clone(),
        last_original: last_original.clone(),
        hands: hands.clone(),
        gpus,
        catalog: catalog.clone(),
        reader: reader.clone(),
        store,
        commands: Mutex::new(commands),
        events: Mutex::new(events.clone()),
        watcher: watcher.clone(),
        max_original,
        album: outside.album,
        volumes: outside.volumes,
        removable: outside.removable,
        phones: outside.phones,
        bin: outside.bin,
        open_faces: outside.faces,
        eyes: Mutex::new(None),
        found: found.clone(),
        file: file.clone(),
    });
    let headers = {
        let context = context.clone();
        let mut config = LaneConfig::new("headers", PARALLEL_READS, 1000);
        // Nothing the user waits for runs here, so no worker is kept free.
        config.background_workers = PARALLEL_READS;
        scheduler.add_watched_lane(
            config,
            move |jobs: Vec<Job<Work>>| jobs.into_iter().for_each(|job| context.run(job)),
            answering(),
        )
    };
    // One more than the cores, because reading files leaves the CPU idle.
    let work = scheduler.add_watched_lane(
        LaneConfig::new("work", cores + 1, 100_000),
        move |jobs: Vec<Job<Work>>| jobs.into_iter().for_each(|job| context.run(job)),
        answering(),
    );

    memories_nets::limit_cards(preferences.card_limit);
    Coordinator {
        events,
        catalog,
        reader,
        watcher,
        work,
        headers,
        reads,
        preferences: preferences.clone(),
        asks_cards: mode != GpuImport::Off,
        import_limit: cores * 2,
        hands,
        scene: Default::default(),
        slots: HashMap::new(),
        places: HashMap::new(),
        epoch: 1,
        duplicates: None,
        views: Vec::new(),
        searching: false,
        show_found: false,
        consolidating: None,
        emptied: Vec::new(),
        search_due: false,
        merging: 0,
        search_wide: false,
        last_search: None,
        layout_running: false,
        layout_needed: true,
        hashes_new: false,
        last_layout: None,
        tiny: TinyAtlas::default(),
        tiny_changed: false,
        scanning: HashSet::new(),
        chosen: HashSet::new(),
        scan_at: HashMap::new(),
        raw_after: None,
        hashing_raw: false,
        history: History::with_limit(Shortage::None.history()),
        search_text: String::new(),
        locate_after: None,
        locating: false,
        files: VecDeque::new(),
        file_jobs: 0,
        files_in_jobs: 0,
        bringing: None,
        to_bring: VecDeque::new(),
        exporting: VecDeque::new(),
        converting: [0; 2],
        planning: None,
        removing: None,
        slots_changed: false,
        unfinished: Unfinished::open(&data_dir),
        left_told: Instant::now(),
        found,
        file,
        count_at: Instant::now(),
        missing: VecDeque::new(),
        making: HashMap::new(),
        ahead: HashSet::new(),
        line: BTreeSet::new(),
        places_in_line: HashMap::new(),
        asked: 0,
        made: HashSet::new(),
        last_arranged: None,
        sources: Vec::new(),
        sources_due: false,
        reading_sources: false,
        reading_for_user: false,
        sources_missed: false,
        look_at: Instant::now(),
        told: HashSet::new(),
        failed: HashSet::new(),
        again: HashSet::new(),
        to_check: VecDeque::new(),
        checking: false,
        checked: HashSet::new(),
        gone: HashSet::new(),
        wanted: HashMap::new(),
        loading: HashMap::new(),
        answered: HashSet::new(),
        watch: None,
        last_original,
        shortage: Shortage::None,
        memory_at: None,
        pretended: None,
        back_up_at: Instant::now() + BACKUP_INTERVAL.saturating_sub(age),
        today: backup::today().unwrap_or_default(),
        noted: None,
        open_batches: Vec::new(),
        batches: HashMap::new(),
        last_batch: 0,
        day_at: Instant::now(),
        greeted: false,
        habits,
        began: seconds_now(),
        faces_open: false,
        faces_after: Some(PhotoId(0)),
        finding_unseen: false,
        to_look: VecDeque::new(),
        looking: 0,
        most_looking: looking(cores, preferences.processor_limit),
        cores,
        faces_new: 0,
        people_due: false,
        guessing_people: false,
        desk,
        gallery,
        looks_open: false,
        opening_looks: false,
        looks_wish: false,
        looks_after: Some(PhotoId(0)),
        to_see: VecDeque::new(),
        finding_unsighted: false,
        seeing: 0,
        seen_new: 0,
        fetching_look: None,
        texts_open: false,
        opening_texts: false,
        texts_wish: false,
        texts_after: Some(PhotoId(0)),
        finding_unread: false,
        to_read: VecDeque::new(),
        reading: 0,
        most_reading: (cores * 3 / 4).max(1),
        texts_new: 0,
        fetching_model: None,
        program: None,
        update_at: Instant::now(),
        updating: None,
        data: data_dir.clone(),
        imports: None,
        cameras: Vec::new(),
        cameras_at: Instant::now(),
        looking_for_cameras: false,
        drives_at: Instant::now(),
        looking_for_drives: false,
        drives: Seen::new(),
        space_at: Instant::now(),
        looking_at_space: false,
        low: Vec::new(),
        backing_up: false,
        progress: Progress::default(),
        reported: Progress::default(),
        last_report: Instant::now(),
    }
    .run(&inbox);
    // Workers stop here. The catalog finishes its writes when dropped.
    drop(scheduler);
    info!("library closed");
}

fn open(data_dir: &Path) -> Result<(Catalog, ThumbDb), String> {
    std::fs::create_dir_all(data_dir)
        .map_err(|error| format!("Cannot create {}: {error}", data_dir.display()))?;
    // The thumbnail database is locked first, so a second instance of the app
    // stops before it touches the catalog.
    let db = ThumbDb::open(&data_dir.join("thumbs"), Options::default())
        .map_err(|error| error.to_string())?;
    crate::erase::finish(data_dir);
    let path = data_dir.join(backup::CATALOG);
    if path.exists() && (1..Catalog::FORMAT).contains(&backup::format(&path).unwrap_or(0)) {
        let folder = data_dir.join(BACKUPS);
        match backup::back_up(&path, &folder, backup::Reason::Upgrade) {
            Ok(made) => info!("backup before the upgrade: {}", made.display()),
            Err(error) => return Err(format!("No backup before the upgrade is possible: {error}")),
        }
        backup::tidy(&folder);
    }
    let catalog = Catalog::open(&path).map_err(|error| error.to_string())?;
    Ok((catalog, db))
}

fn read_thumbs(
    reader: &Reader,
    jobs: &[Job<(PhotoId, ThumbSize)>],
    commands: &Mutex<Sender<Command>>,
    events: &Mutex<Events>,
) {
    let _scope = scope("read thumbnails").of(jobs.len());
    let wanted: Vec<_> = jobs.iter().map(|job| job.item).collect();
    let mut found = Vec::new();
    let mut done = Vec::new();
    for ((photo, size), result) in wanted.iter().zip(reader.read_many(&wanted)) {
        let thumb = result.ok().flatten();
        done.push(Command::ThumbRead(*photo, *size, thumb.is_some()));
        found.extend(thumb.map(|thumb| (*photo, thumb)));
    }
    if !found.is_empty() {
        let events = events.lock().unwrap_or_else(PoisonError::into_inner);
        events.send(Event::Thumbs(found));
    }
    let commands = commands.lock().unwrap_or_else(PoisonError::into_inner);
    for command in done {
        let _ = commands.send(command);
    }
}

fn load_preferences(catalog: &Catalog) -> Preferences {
    let mut out = Preferences::default();
    let get = |name| catalog.setting(name).ok().flatten();
    let number = |name| get(name).and_then(|value| value.parse::<u32>().ok());
    if let Some(size) = number("max_thumb").and_then(ThumbSize::new) {
        out.settings.max_thumb = size;
    }
    if let Some(memory) = number("photo_memory") {
        if Settings::PHOTO_MEMORY.contains(&memory) {
            out.settings.photo_memory = memory;
        }
    }
    out.export.folder = get("export_folder")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from);
    let quality = number("export_quality").and_then(|n| u8::try_from(n).ok());
    if let Some(quality) = quality.filter(|n| ExportChoices::QUALITIES.contains(n)) {
        out.export.quality = quality;
    }
    if let Some(longest) = number("export_longest").filter(|n| ExportChoices::SIZES.contains(n)) {
        out.export.longest = longest;
    }
    if let Some(seconds) = number("slide_seconds").and_then(|n| u16::try_from(n).ok()) {
        out.slides.seconds = seconds.clamp(1, 3600);
    }
    out.slides.shuffled = get("slides_shuffled").as_deref() == Some("true");
    // One in each line: the number of the group, or a dash, and the name of the screen.
    let places = get("slides_places").unwrap_or_default();
    let place = |line: &str| {
        let (group, screen) = line.split_once(' ')?;
        Some(SlidesPlace {
            group: match group {
                "-" => None,
                id => Some(id.parse().ok()?),
            },
            screen: screen.to_owned(),
        })
    };
    out.slides.places = places.lines().filter_map(place).take(MOST_SHOWS).collect();
    out.ask_cameras = get("ask_cameras").as_deref() != Some("false");
    out.cameras = cameras::read_rules(&get("cameras").unwrap_or_default());
    out.export.plain = get("export_plain").as_deref() == Some("true");
    if let Some(names) = get("criteria") {
        let criteria = names.split('/').filter_map(Criterion::from_name);
        let criteria = criteria.filter(|criterion| !matches!(criterion, Criterion::Inner(..)));
        out.criteria = criteria.take(MOST_CRITERIA).collect();
    }
    let limit = |name| {
        let found = number(name).and_then(|n| u8::try_from(n).ok());
        found.filter(|n| Preferences::LIMITS.contains(n))
    };
    out.processor_limit = limit("processor_limit").unwrap_or(out.processor_limit);
    out.card_limit = limit("card_limit").unwrap_or(out.card_limit);
    let spacing = number("spacing").and_then(|n| u8::try_from(n).ok());
    if let Some(spacing) = spacing.filter(|n| Preferences::SPACINGS.contains(n)) {
        out.spacing = spacing;
    }
    if let Some(motion) = get("motion").and_then(|value| value.parse().ok()) {
        out.motion = motion;
    }
    if let Some(on) = get("recognize_people").and_then(|value| value.parse().ok()) {
        out.people = on;
    }
    if let Some(on) = get("read_text").and_then(|value| value.parse().ok()) {
        out.texts = on;
    }
    if let Some(on) = get("search_content").and_then(|value| value.parse().ok()) {
        out.looks = on;
    }
    if let Some(id) = get("look_model") {
        out.look_model = memories_looking::model(&id).id.into();
    }
    if let Some(id) = get("face_model") {
        out.face_model = memories_faces::model(&id).id.into();
    }
    if let Some(on) = get("look_for_updates").and_then(|value| value.parse().ok()) {
        out.updates = on;
    }
    if let Some(on) = get("remember_searches").and_then(|value| value.parse().ok()) {
        out.habits = on;
    }
    if let Some(on) = get("group_bursts").and_then(|value| value.parse().ok()) {
        out.bursts = on;
    }
    if let Some(on) = get("still").and_then(|value| value.parse().ok()) {
        out.still = on;
    }
    if let Some(on) = get("breathing").and_then(|value| value.parse().ok()) {
        out.breathing = on;
    }
    if let Some(on) = get("smooth").and_then(|value| value.parse().ok()) {
        out.smooth = on;
    }
    if let Some(on) = get("notices").and_then(|value| value.parse().ok()) {
        out.notices = on;
    }
    if let Some(on) = get("system_notices").and_then(|value| value.parse().ok()) {
        out.system_notices = on;
    }
    out.timeline = get("timeline").and_then(|value| value.parse().ok());
    let list = |name| -> Vec<String> {
        let text = get(name).unwrap_or_default();
        let lines = text.lines().filter(|line| !line.is_empty());
        lines.map(str::to_owned).collect()
    };
    (out.silenced, out.skipped) = (list("silenced"), list("skipped"));
    out.screens = list("screens");
    let folders = get("import_folders");
    let folders = folders.and_then(|name| ImportFolders::from_name(&name));
    out.folders = folders.unwrap_or_default();
    out.spared_gpus = list("spared_gpus");
    out.drawing_gpu = get("drawing_gpu").unwrap_or_default();
    if let Some(path) = get("library").filter(|path| !path.is_empty()) {
        out.library = Some(path.into());
    }
    if let Some(path) = get("backup").filter(|path| !path.is_empty()) {
        out.backup = Some(path.into());
    }
    out.font = get("font").unwrap_or_default();
    let level = |name| get(name).and_then(|value| value.parse().ok());
    out.log = Levels {
        console: level("log_console").unwrap_or(LevelFilter::Off),
        file: level("log_file").unwrap_or(LevelFilter::Off),
    };
    if let Some(theme) = get("theme") {
        out.theme = theme;
    }
    out
}

/// The first thing that is different.
fn name_of_change(old: &Preferences, new: &Preferences) -> &'static str {
    if old.criteria != new.criteria {
        "Grouping"
    } else if old.spacing != new.spacing {
        "Photo Density"
    } else if old.theme != new.theme {
        "Background"
    } else if old.font != new.font {
        "Font"
    } else if old.timeline != new.timeline {
        "Timeline"
    } else if old.drawing_gpu != new.drawing_gpu || old.spared_gpus != new.spared_gpus {
        "Graphics cards"
    } else if old.log != new.log {
        "Logging"
    } else {
        "Settings"
    }
}

/// What goes on while the library is consolidated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// For duplicates.
    Search,
    Remove,
    Move,
}

impl Coordinator {
    fn run(mut self, inbox: &Receiver<Command>) {
        self.rescan();
        self.sources_changed();
        self.resume();
        if self.preferences.people {
            self.open_faces();
        }
        if self.asks_cards {
            let _ = self.submit(Work::FindCards, Priority::Maintenance, 0);
        }
        // What was read before can be searched, also if no more is read.
        self.open_texts();
        self.open_looks();
        loop {
            self.schedule();
            let command = match self.next_deadline() {
                None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(at) => inbox.recv_timeout(at.saturating_duration_since(Instant::now())),
            };
            match command {
                Ok(Command::Quit) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(command) => self.try_to_handle(command),
                Err(RecvTimeoutError::Timeout) => {}
            }
            // Take what else has arrived, so that work is planned once for all.
            for command in inbox.try_iter().take(10_000) {
                if matches!(command, Command::Quit) {
                    return;
                }
                self.try_to_handle(command);
            }
        }
    }

    /// An error in one command must not end all others, or the program would still be there,
    /// but do nothing any more.
    fn try_to_handle(&mut self, command: Command) {
        let handle = AssertUnwindSafe(|| self.handle(command));
        if catch_unwind(handle).is_err() {
            self.problem("Something in Memories failed. Other tasks continue.");
        }
    }

    /// Goes on with what an earlier process has not finished.
    fn resume(&mut self) {
        let (mut added, mut exported) = (0, 0);
        for Entry { id, process, task } in self.unfinished.entries().to_vec() {
            let before = Some(process);
            match task {
                Asked::Bring(paths, how, into) => {
                    added += 1;
                    let request = Asking { id, before };
                    self.to_bring.push_back((paths, how, into, request));
                }
                Asked::Export(photos, how) => {
                    exported += 1;
                    let clear = Work::ClearUp(how.folder.clone(), process);
                    let _ = self.headers.submit(Task::new(Priority::Import, clear));
                    self.export(photos, how, id);
                }
                Asked::Remove(files) => {
                    let result = self.note_removed(&files);
                    self.unfinished.done(id);
                    self.events.send(Event::Removed(result));
                }
            }
        }
        if added + exported > 0 {
            info!("unfinished: {added} imports, {exported} exports");
            self.events.send(Event::Resumed { added, exported });
        }
    }

    /// Brings the catalog in line with what an earlier process has moved to the recycle
    /// bin. Moves nothing: the user is not here to be asked.
    fn note_removed(&mut self, files: &[Going]) -> Removed {
        let snapshot = self.catalog.snapshot();
        let mut result = Removed {
            interrupted: true,
            ..Default::default()
        };
        for file in files {
            let Some(folder) = snapshot.folder(file.folder) else {
                continue;
            };
            let path = folder.path.join(&file.path);
            let known = self.catalog.photo_path(file.photo);
            if known.ok() != Some(path.clone()) || !was_moved(&path) {
                continue;
            }
            let photos = &snapshot.photos;
            if let Some(row) = photos.position(file.photo) {
                result.files += 1;
                result.bytes += photos.file_size[row];
            }
            let record = FileRecord {
                id: file.photo,
                path: file.path.clone(),
                raw: None,
                file_size: 0,
                modified: 0,
                missing: false,
            };
            self.is_gone(file.folder, record, file.shown);
        }
        // Everything before this is in the catalog then.
        if let Err(error) = self.catalog.hand_over(Vec::new()).wait() {
            self.unsaved(error);
        }
        result
    }

    /// A file is in the recycle bin. Another one is shown in its place.
    fn is_gone(&mut self, folder: FolderId, record: FileRecord, shown: Option<PhotoId>) {
        // At once, or a folder of which all files are gone would count as not connected.
        // Not waited for, because there can be thousands.
        if let Some(shown) = shown {
            self.catalog.hand_over(vec![(record.id, shown)]);
            self.slots_changed = true;
        }
        self.catalog.set_missing(folder, vec![record], true);
    }

    fn remove(&mut self, files: Vec<Removal>, identical: bool) {
        if !CAN_REMOVE {
            return self.problem("This system has no recycle bin");
        }
        if self.removing.is_some() || files.is_empty() {
            return;
        }
        let all = files.len();
        let work = Work::PlanRemoval(files, identical);
        match self.headers.submit(Task::new(Priority::Import, work)) {
            Ok(ticket) => {
                self.removing = Some(Removing {
                    ticket,
                    steps: None,
                    left: all,
                    all,
                    result: Removed::default(),
                })
            }
            Err(_) => self.events.send(Event::Removed(Removed {
                error: Some("Too much is waiting".into()),
                ..Default::default()
            })),
        }
    }

    fn removal_planned(&mut self, steps: Vec<Step>, refused: Vec<String>) {
        let Some(removing) = &mut self.removing else {
            return;
        };
        (removing.left, removing.all) = (steps.len(), steps.len());
        removing.result.skipped = refused;
        if steps.is_empty() || removing.result.stopped {
            return self.finish_removing(None);
        }
        self.keep_values(&steps);
        let going = steps.iter().map(|step| Going {
            photo: step.photo,
            shown: step.shown,
            folder: step.folder,
            path: step.record.path.clone(),
        });
        let id = self.unfinished.add(Asked::Remove(going.collect()));
        let steps = Arc::new(steps);
        let work = Work::Remove(steps.clone());
        let submitted = self.headers.submit(Task::new(Priority::Import, work));
        let Some(removing) = &mut self.removing else {
            return;
        };
        removing.steps = Some((steps, id));
        match submitted {
            Ok(ticket) => removing.ticket = ticket,
            Err(_) => self.finish_removing(Some("Too much is waiting".into())),
        }
    }

    /// The files that stay get the groups, keywords, stars and so on of those that go. The
    /// user sees them together as one picture.
    fn keep_values(&mut self, steps: &[Step]) {
        let snapshot = self.catalog.snapshot();
        let photos = &snapshot.photos;
        // Also what they have through a group, which may be the folder that the file leaves.
        // Not through a saved search: that finds photos by what they are.
        let spots = things::spots(&snapshot);
        let places = things::place_keys(&snapshot, &spots, [].iter());
        let trips = match things::needs_trips(&spots, [].iter()) {
            true => Trips::find(photos),
            false => Trips::default(),
        };
        let words = self.desk.words(self.gallery.looks());
        let facts = Facts {
            snapshot: &snapshot,
            words: &words,
            places: &places,
            searches: &Searches::new(),
            trips: &trips,
            spots: &spots,
            today: self.today,
        };
        // Files that go by row, and those that stay, with the one that stays.
        let mut heirs: HashMap<u32, PhotoId> = HashMap::new();
        for step in steps {
            for photo in [step.photo, step.heir] {
                heirs.extend(photos.position(photo).map(|row| (row as u32, step.heir)));
            }
        }
        let before = snapshot.fields.clone();
        let fields: &Fields = &snapshot.fields;
        for field in &fields.fields {
            // With its own values, and all of them. The last one is shown of a field that
            // has only one.
            let mut last: HashMap<PhotoId, [Option<u32>; 2]> = HashMap::new();
            for value in fields.values.iter().filter(|v| v.field == field.id) {
                let mut has: HashMap<PhotoId, bool> = HashMap::new();
                for row in facts.rows(value) {
                    if let Some(heir) = heirs.get(&row) {
                        *has.entry(*heir).or_default() |= photos.id[row as usize] == *heir;
                    }
                }
                if field.exclusive {
                    for (heir, own) in has {
                        let entry = last.entry(heir).or_default();
                        entry[1] = Some(value.id);
                        if own {
                            entry[0] = Some(value.id);
                        }
                    }
                } else {
                    let new = has.into_iter().filter(|(_, own)| !own);
                    self.give(
                        new.map(|(heir, _)| heir).collect(),
                        &field.name,
                        &value.name,
                    );
                }
            }
            for (heir, [own, any]) in last {
                let new = any.filter(|_| own != any).and_then(|id| fields.value(id));
                if let Some(value) = new {
                    self.give(vec![heir], &field.name, &value.name);
                }
            }
        }
        let after = self.catalog.snapshot().fields;
        if before != after {
            let name = "Groups and stars of duplicates".into();
            self.remember(name, Change::Fields(before, after));
        }
    }

    fn give(&self, photos: Vec<PhotoId>, field: &str, value: &str) {
        if !photos.is_empty() {
            if let Err(error) = self.catalog.assign(photos, field, value).wait() {
                self.unsaved(error);
            }
        }
    }

    fn removed(&mut self, index: usize, moved: Moved) {
        let Some(removing) = &mut self.removing else {
            return;
        };
        let Some((steps, _)) = &removing.steps else {
            return;
        };
        let step = steps[index].clone();
        removing.left = steps.len() - index - 1;
        removing.result.files += moved.files;
        removing.result.bytes += moved.bytes;
        if let Some(Refusal::Skip(why)) = moved.refusal {
            removing.result.skipped.push(why);
        }
        if moved.files > 0 {
            self.is_gone(step.folder, step.record, step.shown);
            self.layout_needed = true;
        }
    }

    fn finish_removing(&mut self, error: Option<String>) {
        let Some(removing) = self.removing.take() else {
            return;
        };
        let mut result = removing.result;
        result.error = error;
        if let Some((steps, id)) = removing.steps {
            // Everything before this is in the catalog then.
            if let Err(error) = self.catalog.hand_over(Vec::new()).wait() {
                self.unsaved(error);
            }
            self.unfinished.done(id);
            for step in steps.iter() {
                self.scan_at.insert(step.folder, Instant::now());
            }
            // Those that are left still have duplicates.
            if let Some(sets) = self.duplicates.take() {
                let photos = self.catalog.snapshot().photos;
                let left = sets.iter().cloned().filter_map(|set| set.present(&photos));
                let left: Vec<DuplicateSet> = left.collect();
                self.duplicates = (!left.is_empty()).then(|| Arc::new(left));
            }
        }
        let stopped = result.stopped;
        self.events.send(Event::Removed(result));
        self.changed_by_user();
        if let Some((_, Stage::Remove)) = self.consolidating {
            // Whoever stops the first part does not want the second one either.
            match stopped {
                true => self.consolidating = None,
                false => self.gather(),
            }
        }
    }

    /// The number of photos found changes without news.
    fn is_counting(&self) -> bool {
        !self.scanning.is_empty() || self.planning.is_some()
    }

    fn export(&mut self, mut photos: Vec<PhotoId>, how: Export, id: u32) {
        // There is no picture of a video that would be worth a file.
        let known = self.catalog.snapshot().photos;
        let is_video = |photo: PhotoId| known.position(photo).is_some_and(|i| known.is_video(i));
        photos.retain(|photo| !is_video(*photo));
        self.exporting.push_back(Exporting {
            all: photos.len(),
            waiting: photos.into(),
            running: Vec::new(),
            result: Exported {
                folder: how.folder.clone(),
                ..Default::default()
            },
            how: Arc::new(how),
            id,
        });
    }

    /// Not before it is known where photos are copied to. Phones have none.
    fn may_find_cameras(&self) -> bool {
        let phone = cfg!(any(target_os = "android", target_os = "ios"));
        !phone && self.imports.is_some() && !self.looking_for_cameras
    }

    fn folders_searched(&mut self, found: Option<Searched>) {
        let Some(found) = found else { return };
        let count = found.moved.len();
        let own = found.back || found.moved.iter().any(|(id, _)| *id == found.folder);
        for (folder, path) in found.moved {
            info!("a missing folder was found at another place");
            self.handle(Command::MoveFolder(folder, path));
        }
        if found.back {
            self.failed.clear();
            self.gone.clear();
            self.scan_at.insert(found.folder, Instant::now());
        }
        self.events.send(Event::OriginalSearched(match own {
            false => OriginalSearch::Nowhere(found.folder, found.path),
            true if count > 0 => OriginalSearch::Moved(count),
            true => OriginalSearch::Back,
        }));
    }

    /// Whether somebody could put a missing drive back.
    fn misses_drives(&self) -> bool {
        let phone = cfg!(any(target_os = "android", target_os = "ios"));
        let snapshot = &self.scene.snapshot;
        !phone && !self.looking_for_drives && snapshot.folders.iter().any(|f| f.offline)
    }

    fn cameras_found(&mut self, found: Vec<(Camera, Option<usize>)>) {
        let there = |id: &String| found.iter().any(|(camera, _)| camera.id == *id);
        for gone in self.cameras.iter().filter(|id| !there(id)) {
            self.events.send(Event::CameraGone(gone.clone()));
        }
        self.cameras = found.iter().map(|(camera, _)| camera.id.clone()).collect();
        for (camera, count) in found {
            let Some(count) = count.filter(|count| *count > 0) else {
                continue;
            };
            let rules = &self.preferences.cameras;
            let rule = rules.iter().find(|rule| rule.id == camera.id);
            info!("a camera or card with {count} new photos is connected");
            match (rule.map(|rule| rule.always), self.imports.clone()) {
                (Some(true), Some(into)) => {
                    self.act(Command::Bring(camera.folders, Bring::Camera, into));
                }
                (None, _) if self.preferences.ask_cameras => {
                    self.events.send(Event::Camera(camera, count));
                }
                _ => {}
            }
        }
    }

    fn next_deadline(&self) -> Option<Instant> {
        let mut deadlines: Vec<Instant> = self.scan_at.values().copied().collect();
        if self.layout_needed && !self.layout_running {
            deadlines.extend(self.last_layout.map(|at| at + LAYOUT_INTERVAL));
        }
        if self.search_due && !self.searching {
            deadlines.extend(self.last_search.map(|at| at + SEARCH_INTERVAL));
        }
        if self.tiny_changed || self.progress != self.reported {
            deadlines.push(self.last_report + REPORT_INTERVAL);
        }
        if self.is_counting() {
            deadlines.push(self.count_at);
        }
        if !self.sources.is_empty() && !self.reading_sources && self.is_settled() {
            deadlines.push(self.look_at);
        }
        if !self.backing_up && self.is_settled() && !self.scene.snapshot.photos.id.is_empty() {
            deadlines.push(self.back_up_at);
        }
        if self.greeted || self.may_greet() {
            deadlines.push(self.day_at);
        }
        if self.may_find_cameras() {
            deadlines.push(self.cameras_at);
        }
        if self.misses_drives() {
            deadlines.push(self.drives_at);
        }
        if !self.looking_at_space {
            deadlines.push(self.space_at);
        }
        if self.preferences.updates && self.program.is_some() {
            deadlines.push(self.update_at);
        }
        deadlines.extend(self.memory_at.map(|at| at + MEMORY_REST));
        let watch = self.watch.as_ref().filter(|w| !w.busy);
        deadlines.extend(watch.map(|watch| watch.next));
        deadlines.into_iter().min()
    }

    fn handle(&mut self, command: Command) {
        let _scope = scope("engine: command");
        let Some(name) = self.name_of(&command) else {
            return self.act(command);
        };
        info!("the user: {name}");
        let before = self.catalog.snapshot().fields;
        self.act(command);
        let after = self.catalog.snapshot().fields;
        if before != after {
            self.remember(name, Change::Fields(before, after));
        }
    }

    /// What the user calls an action that changes groups, stars, keywords and the like.
    fn name_of(&self, command: &Command) -> Option<String> {
        // Most commands are news of workers, which come by the thousand.
        let of_user = matches!(
            command,
            Command::Assign(..)
                | Command::Unassign(..)
                | Command::Clear(..)
                | Command::Tag(..)
                | Command::Untag(..)
                | Command::SaveSearch(..)
                | Command::RenameValue(..)
                | Command::ChangeMerges(..)
                | Command::ColorValue(..)
                | Command::RemoveValue(..)
                | Command::Nest(..)
        );
        if !of_user {
            return None;
        }
        let fields = self.catalog.snapshot().fields;
        let known = |id: &u32| fields.value(*id).map_or(String::new(), |v| v.name.clone());
        let count = |photos: &[PhotoId]| match photos.len() {
            1 => "one photo".to_owned(),
            count => format!("{count} photos"),
        };
        Some(match command {
            Command::Assign(photos, _, value) => format!("{value} for {}", count(photos)),
            Command::Unassign(photos, value) => {
                format!("{} taken from {}", known(value), count(photos))
            }
            Command::Clear(photos, field) => {
                let name = fields.field(*field).map_or("Value", |f| f.name.as_str());
                format!("{name} taken from {}", count(photos))
            }
            Command::Tag(_, keyword) => format!("{keyword} for a group"),
            Command::Untag(_, value) => format!("{} taken from a group", known(value)),
            Command::SaveSearch(_, group) => format!("Search saved as {group}"),
            Command::ChangeMerges(steps) => match steps.len() {
                1 => "Merged groups: one change".to_owned(),
                count => format!("Merged groups: {count} changes"),
            },
            Command::RenameValue(value, name, _) => format!("{} renamed to {name}", known(value)),
            Command::ColorValue(value, 0) => format!("Color of {} removed", known(value)),
            Command::ColorValue(value, _) => format!("Color of {}", known(value)),
            Command::RemoveValue(value) => format!("{} deleted", known(value)),
            Command::Nest(value, Some(outer)) => format!("{} put into {outer}", known(value)),
            Command::Nest(value, None) => format!("{} taken out", known(value)),
            _ => return None,
        })
    }

    /// Duplicates are gone, or stay. Now everything moves into the folder of the library.
    fn gather(&mut self) {
        let Some((into, step)) = &mut self.consolidating else {
            return;
        };
        *step = Stage::Move;
        let work = Work::Spread(into.clone(), true);
        if self
            .headers
            .submit(Task::new(Priority::Import, work))
            .is_err()
        {
            self.consolidating = None;
        }
    }

    /// Folders that everything was moved out of are not needed any more. One with photos
    /// that were not found again stays, or what is known about them would be lost.
    fn forget_emptied(&mut self) {
        if self.emptied.is_empty() || self.bringing.is_some() || self.planning.is_some() {
            return;
        }
        if !self.to_bring.is_empty() || !self.is_settled() || !self.scan_at.is_empty() {
            return;
        }
        let snapshot = self.catalog.snapshot();
        for folder in std::mem::take(&mut self.emptied) {
            let known = snapshot.folder(folder);
            let empty = !snapshot.photos.folder.iter().any(|other| *other == folder);
            if known.is_some() && empty {
                self.act(Command::RemoveFolder(folder));
            }
        }
    }

    fn correct_clock(&mut self, photo: PhotoId, taken: i64, only_day: bool) {
        let photos = self.catalog.snapshot().photos;
        let Some(row) = photos.position(photo) else {
            return;
        };
        let device = photos.device[row];
        // The time in the file, however it was corrected before.
        let original = match self.catalog.original_taken(photo) {
            Ok(Some(original)) if device != NO_DEVICE => original,
            Ok(_) => return,
            Err(error) => return self.problem(error),
        };
        let shift = taken.saturating_sub(original);
        let first = original - original.rem_euclid(24 * 60 * 60);
        self.set_clock(match only_day {
            true => Clock {
                device,
                first,
                last: first + 24 * 60 * 60,
                shift,
            },
            false => Clock::always(device, shift),
        });
    }

    fn set_clock(&mut self, clock: Clock) {
        let snapshot = self.catalog.snapshot();
        let before = snapshot.clocks;
        let after = Arc::new(with_clock(&before, clock));
        if before == after {
            return;
        }
        let result = self.catalog.set_clocks(after.clone()).wait();
        if result.is_ok() {
            let device = snapshot.devices.iter().find(|d| d.id == clock.device);
            let name = device.map_or("a camera", |device| &device.name);
            self.remember(format!("Clock of {name}"), Change::Clocks(before, after));
        }
        self.after(result);
    }

    fn edit(&mut self, photos: Vec<PhotoId>, change: EditChange) {
        let scene = &self.scene;
        let files = |photo: PhotoId| scene.versions.get(&photo).cloned().unwrap_or(vec![photo]);
        let count = photos.len();
        let chosen: Vec<Vec<PhotoId>> = photos.into_iter().map(files).collect();
        let changes = edits::plan(&self.catalog.snapshot().photos, &chosen, change);
        if changes[1].is_empty() {
            return;
        }
        let result = self.catalog.set_edits(changes[1].clone()).wait();
        if result.is_ok() {
            let name = match count {
                1 => format!("{}: one photo", change.name()),
                _ => format!("{}: {count} photos", change.name()),
            };
            info!("the user: {name}");
            self.remember(name, Change::Edits(Arc::new(changes)));
        }
        self.after(result);
    }

    fn correct_lenses(&mut self, found: &[(PhotoId, Result<KnownLens, NoLens>)]) {
        let photos = self.catalog.snapshot().photos;
        let mut changes = edits::Changes::default();
        for (photo, known) in found {
            let before = photos.edit(*photo);
            let Ok(known) = *known else { continue };
            if photos.position(*photo).is_some() && before.lens.known != known {
                let mut after = before;
                after.lens.known = known;
                changes[0].push((*photo, before));
                changes[1].push((*photo, after));
            }
        }
        if !changes[1].is_empty() {
            let count = changes[1].len();
            let result = self.catalog.set_edits(changes[1].clone()).wait();
            if result.is_ok() {
                let name = match count {
                    1 => "Lens corrected: one photo".to_owned(),
                    _ => format!("Lens corrected: {count} photos"),
                };
                info!("the user: {name}");
                self.remember(name, Change::Edits(Arc::new(changes)));
            }
            self.after(result);
        }
        let count = |why| found.iter().filter(|(_, known)| *known == Err(why)).count();
        self.events.send(Event::LensesCorrected {
            corrected: found.iter().filter(|(_, known)| known.is_ok()).count(),
            unknown: count(NoLens::Unknown),
            already: count(NoLens::Already),
        });
    }

    /// Puts a group into another one, or takes it out of all.
    fn nest(&mut self, inner: u32, outer: Option<&str>) {
        let fields = self.catalog.snapshot().fields;
        let Some(field) = fields.value(inner).map(|value| value.field) else {
            return;
        };
        let around = nest::around(&fields, field);
        let known = outer.and_then(|name| fields.with_name(field, name));
        if let Some(outer) = known {
            if around.get(&inner) == Some(&outer.id) {
                return;
            }
            if nest::path(&around, outer.id).contains(&inner) {
                let name = fields.value(inner).map_or("", |value| &value.name);
                let text = format!(
                    "{} is inside {name} already, so it cannot go around it",
                    outer.name
                );
                return self.problem(text);
            }
        }
        let thing = nest::thing(field, inner);
        let mut result = Ok(());
        // One group is around it at most.
        for value in fields.values_of(field) {
            if value.things.contains(&thing) {
                result = result.and(self.catalog.untag(thing.clone(), value.id).wait());
            }
        }
        let name = fields.fields.iter().find(|other| other.id == field);
        if let (Some(outer), Some(field)) = (outer, name) {
            result = result.and(self.catalog.tag(thing, &field.name, outer).wait().map(drop));
        }
        self.after(result);
    }

    fn tell(&mut self, photos: Vec<PhotoId>, telling: Telling) {
        let named = match &telling {
            Telling::Camera(Some(name)) | Telling::Lens(Some(name)) if !name.trim().is_empty() => {
                let name = name.trim().to_owned();
                let number = match telling {
                    Telling::Lens(_) => self.catalog.lens(name),
                    _ => self.catalog.device(name),
                };
                match number.wait() {
                    Ok(id) => Some(id),
                    Err(error) => return self.unsaved(error),
                }
            }
            _ => None,
        };
        let scene = &self.scene;
        let files = |photo: PhotoId| scene.versions.get(&photo).cloned().unwrap_or(vec![photo]);
        let count = photos.len();
        let correct = matches!(telling, Telling::Lens(Some(_))).then(|| photos.clone());
        let chosen: Vec<Vec<PhotoId>> = photos.into_iter().map(files).collect();
        let told = overview::plan(&self.catalog.snapshot(), &chosen, &telling, named);
        if told[1].is_empty() {
            return;
        }
        let result = self.catalog.set_facts(told[1].clone()).wait();
        if result.is_ok() {
            let what = match telling {
                Telling::Camera(_) => "Camera",
                Telling::Taken(_) | Telling::Later(_) => "Date",
                Telling::Lens(_) => "Lens",
            };
            let name = match count {
                1 => format!("{what} of one photo"),
                _ => format!("{what} of {count} photos"),
            };
            info!("the user: {name}");
            self.remember(name, Change::Facts(Arc::new(told)));
            // Nobody says which lens it was for another reason.
            if let Some(photos) = correct {
                let work = Work::Lenses(photos, false);
                let _ = self.headers.submit(Task::new(Priority::Import, work));
            }
        }
        self.after(result);
    }

    /// An empty note is none.
    fn note(&mut self, photos: Vec<PhotoId>, text: &str) {
        let text: String = text.trim().chars().take(LONGEST_NOTE).collect();
        let text: Option<Arc<str>> = (!text.is_empty()).then(|| text.into());
        let count = photos.len();
        let known = self.catalog.snapshot().photos;
        let scene = &self.scene;
        let files = |photo: PhotoId| scene.versions.get(&photo).cloned().unwrap_or(vec![photo]);
        let mut noted = Noted::default();
        for photo in photos.into_iter().flat_map(files) {
            let before = known.notes.get(&photo).cloned();
            if before != text && known.position(photo).is_some() {
                noted[0].push((photo, before));
                noted[1].push((photo, text.clone()));
            }
        }
        if noted[1].is_empty() {
            return;
        }
        let result = self.catalog.set_notes(noted[1].clone()).wait();
        if result.is_ok() {
            let name = match count {
                1 => "Note for one photo".to_owned(),
                _ => format!("Note for {count} photos"),
            };
            info!("the user: {name}");
            self.remember(name, Change::Notes(Arc::new(noted)));
        }
        self.after(result);
    }

    /// Loads the models if the user wants people to be recognized, or puts them away.
    fn open_faces(&mut self) {
        self.faces_open = false;
        let model = self.preferences.face_model.clone();
        let wanted = self.preferences.people.then_some(model);
        let _ = self.submit(Work::OpenFaces(wanted), Priority::Visible, 0);
    }

    fn open_texts(&mut self) {
        self.texts_open = false;
        self.to_read.clear();
        // One after the other, or an older wish could be the last one that is done.
        self.texts_wish = self.opening_texts;
        if self.opening_texts {
            return;
        }
        self.opening_texts = true;
        let _ = self.submit(
            Work::OpenTexts(self.preferences.texts),
            Priority::Visible,
            0,
        );
    }

    fn open_looks(&mut self) {
        self.looks_open = false;
        self.to_see.clear();
        self.looks_wish = self.opening_looks;
        if self.opening_looks {
            return;
        }
        self.opening_looks = true;
        let wanted = self
            .preferences
            .looks
            .then(|| self.preferences.look_model.clone());
        let _ = self.submit(Work::OpenLooks(wanted), Priority::Visible, 0);
    }

    fn tell_faces(&mut self, faces: &[u32], about: &AboutFaces) {
        let before = self.catalog.snapshot();
        let result = self.tell_faces_with(&before, faces, about);
        let after = self.catalog.snapshot();
        let told: Vec<u32> = faces.to_vec();
        let of = |snapshot: &Snapshot| {
            let known = &snapshot.photos.faces;
            let told = told
                .iter()
                .filter_map(|id| Some((*id, known.get(id)?.told.clone())));
            (snapshot.fields.clone(), told.collect::<Vec<_>>())
        };
        let sides = [of(&before), of(&after)];
        if sides[0] != sides[1] {
            let count = match faces.len() {
                1 => "one face".to_owned(),
                count => format!("{count} faces"),
            };
            let name = match about {
                AboutFaces::Are(name) => format!("{name} for {count}"),
                AboutFaces::AreNot(person) => {
                    let known = before.fields.value(*person);
                    format!("Not {}: {count}", known.map_or("", |value| &value.name))
                }
                AboutFaces::Unknown => format!("Unknown: {count}"),
                AboutFaces::Ignore => format!("Ignored: {count}"),
            };
            self.remember(name, Change::Faces(Arc::new(sides)));
        }
        self.people_due = true;
        self.after(result);
    }

    fn tell_faces_with(
        &mut self,
        before: &Snapshot,
        faces: &[u32],
        about: &AboutFaces,
    ) -> Result<(), memories_catalog::Error> {
        let known = &before.photos.faces;
        let mut person = None;
        if let AboutFaces::Are(name) = about {
            let photos = faces.iter().filter_map(|id| Some(known.get(id)?.photo));
            let photos = self.all_versions(photos.collect());
            person = Some(self.catalog.assign(photos, PERSON, name).wait()?);
        }
        let fields = self.catalog.snapshot().fields;
        let plan = people::plan(known, &fields, faces, about, person);
        for (person, photos) in plan.unassign {
            let photos = self.all_versions(photos);
            self.catalog.unassign(photos, person).wait()?;
        }
        self.catalog.tell_faces(plan.told).wait()
    }

    /// Another file of a picture is shown than when the user changed it. It gets the same.
    fn hand_on_edits(&mut self) {
        let photos = self.catalog.snapshot().photos;
        if photos.edited.is_empty() {
            return;
        }
        let mut new = Vec::new();
        for files in self.scene.versions.values() {
            let changed = files.iter().find(|file| photos.edited.contains_key(file));
            let (Some(changed), Some(first)) = (changed, files.first()) else {
                continue;
            };
            if changed != first {
                let change = EditChange::Edited(photos.edit(*changed));
                let [_, after] = edits::plan(&photos, &[vec![*first]], change);
                let whole = |file| photos.position(file).map(|row| photos.whole(row));
                let same = whole(*changed).zip(whole(*first));
                if same.is_some_and(|(a, b)| memories_duplicates::same_shape(a, b)) {
                    new.extend(after);
                }
            }
        }
        if !new.is_empty() {
            let result = self.catalog.set_edits(new).wait();
            self.after(result);
        }
    }

    fn remember(&mut self, name: String, change: Change) {
        self.history.add(name, change);
        self.send_history(None);
    }

    /// Tells what can be undone now, and what just was.
    fn send_history(&self, done: Option<String>) {
        let [undo, redo] = self.history.names();
        self.events.send(Event::History { undo, redo, done });
    }

    /// Takes the last action back, or does it again.
    fn step(&mut self, undo: bool) {
        let Some(action) = self.history.next(undo).cloned() else {
            return;
        };
        let side = !undo as usize;
        let result = match action.change {
            Change::Fields(before, after) => {
                let target = if undo { before } else { after };
                self.catalog.restore_fields(target).wait()
            }
            Change::Clocks(before, after) => {
                let target = if undo { before } else { after };
                self.catalog.set_clocks(target).wait()
            }
            Change::Facts(told) => self.catalog.set_facts(told[side].clone()).wait(),
            Change::Notes(noted) => self.catalog.set_notes(noted[side].clone()).wait(),
            Change::Faces(told) => {
                let (fields, faces) = &told[side];
                self.people_due = true;
                let result = self.catalog.restore_fields(fields.clone()).wait();
                result.and_then(|()| self.catalog.tell_faces(faces.clone()).wait())
            }
            Change::Edits(changes) => self.catalog.set_edits(changes[side].clone()).wait(),
            Change::Folder(folder, shown) => {
                self.catalog.set_folder_enabled(folder, shown[side]).wait()
            }
            Change::Preferences(both) => {
                let [before, after] = *both;
                let new = if undo { before } else { after };
                self.events.send(Event::Preferences(Box::new(new.clone())));
                self.set_preferences(new);
                Ok(())
            }
        };
        let done = match result {
            Ok(()) => {
                let what = if undo { "Undone" } else { "Done again" };
                Some(format!("{what}: {}", action.name))
            }
            // The folder may be gone. The rest can still be undone.
            Err(_) => None,
        };
        self.history.moved(undo);
        self.send_history(done);
        self.changed_by_user();
    }

    fn act(&mut self, command: Command) {
        match command {
            Command::AddFolder(path) => self.add(path, None, Came::Added),
            Command::AddFiles(folder, names) => self.add(folder, Some(names), Came::Added),
            Command::Bring(paths, how, into) => {
                let task = Asked::Bring(paths.clone(), how, into.clone());
                let id = self.unfinished.add(task);
                let request = Asking { id, before: None };
                self.to_bring.push_back((paths, how, into, request));
            }
            Command::Planned(how, into, shots, result) => {
                let Some(request) = self.planning.take() else {
                    return;
                };
                self.bringing = Some(Bringing {
                    how,
                    into,
                    jobs: 0,
                    photos: shots.iter().map(Shot::photos).sum(),
                    waiting: shots.into(),
                    result,
                    request,
                });
            }
            Command::Brought(result) => {
                if let Some(bringing) = &mut self.bringing {
                    bringing.jobs -= 1;
                    bringing.result.add(result);
                }
            }
            Command::Export(photos, format, folder) => {
                let ExportChoices {
                    quality,
                    longest,
                    plain,
                    ..
                } = self.preferences.export;
                let how = Export {
                    format,
                    folder,
                    quality,
                    longest,
                    plain,
                    again: false,
                };
                let id = self
                    .unfinished
                    .add(Asked::Export(photos.clone(), how.clone()));
                self.export(photos, how, id);
            }
            Command::Converting(left) => self.converting = left,
            Command::Exported(photo, result) => {
                if let Some(running) = self.exporting.front_mut() {
                    if let Some(at) = running.running.iter().position(|p| *p == photo) {
                        running.running.swap_remove(at);
                    }
                    running.result.add(result);
                }
            }
            Command::MoveFolder(folder, path) => {
                self.stop_watching(folder);
                let result = self.catalog.move_folder(folder, path).wait();
                self.failed.clear();
                self.scan_at.insert(folder, Instant::now());
                self.after(result);
            }
            Command::RemoveFolder(folder) => {
                self.stop_working_on(folder);
                let result = self.catalog.remove_folder(folder).wait();
                self.after(result);
            }
            Command::EnableFolder(folder, enabled) => {
                let before = self.catalog.snapshot().folder(folder).map(|f| f.enabled);
                let result = self.catalog.set_folder_enabled(folder, enabled).wait();
                if let (true, Some(before)) = (result.is_ok(), before.filter(|b| *b != enabled)) {
                    let name = if enabled {
                        "Folder shown"
                    } else {
                        "Folder hidden"
                    };
                    self.remember(name.into(), Change::Folder(folder, [before, enabled]));
                }
                self.after(result);
            }
            Command::Lightroom(path, linked) => {
                match self.catalog.add_source(path, linked).wait() {
                    Ok(id) => {
                        self.told.remove(&id);
                        self.sources_changed();
                        self.sources_due = true;
                    }
                    Err(error) => self.unsaved(error),
                }
            }
            Command::Unlink(source) => {
                let _ = self.catalog.remove_source(source).wait();
                self.sources_changed();
            }
            Command::LightroomRead(all) => self.lightroom_read(all),
            Command::Rescan => self.rescan(),
            Command::FindDuplicates => {
                (self.show_found, self.search_wide) = (true, true);
                // One that runs already may have missed the latest photos.
                self.search_due |= self.searching;
                if !self.searching {
                    self.search(Priority::Import);
                }
                self.progress.comparing = 1;
            }
            Command::Comparing(left) => {
                if self.show_found {
                    self.progress.comparing = left.max(1);
                }
            }
            Command::DuplicatesFound(found) => {
                self.searching = false;
                let consolidating = matches!(self.consolidating, Some((_, Stage::Search)));
                if (self.show_found || consolidating) && self.search_due {
                    return self.search(Priority::Import);
                }
                self.progress.comparing = 0;
                self.layout_needed = true;
                if consolidating {
                    let work = Work::ChooseRemovals;
                    if self
                        .headers
                        .submit(Task::new(Priority::Import, work))
                        .is_err()
                    {
                        self.consolidating = None;
                    }
                }
                if !std::mem::take(&mut self.show_found) {
                    return;
                }
                if let Some(sets) = &found {
                    let pairs = self.catalog.snapshot().photos.pairs.clone();
                    let open = pairs.values().filter(|pair| pair.same.is_none()).count();
                    self.events.send(Event::DuplicatesFound(sets.len(), open));
                }
                match found {
                    Some(sets) if sets.is_empty() => {}
                    Some(sets) => {
                        self.duplicates = Some(Arc::new(sets));
                        self.changed_by_user();
                    }
                    None => {}
                }
            }
            Command::Compare(photos) => {
                let work = Work::Compare(photos);
                let _ = self.headers.submit(Task::new(Priority::Visible, work));
            }
            Command::TellSame([a, b], same) => {
                let before = self.catalog.snapshot().photos.told_same(a, b);
                if let Err(error) = self.catalog.tell_same(a, b, same).wait() {
                    self.events.send(Event::Problem(error.to_string()));
                }
                self.layout_needed = true;
                if before != same && (before == Some(true) || same == Some(true)) {
                    // Which photos are copies follows from it.
                    (self.search_due, self.last_search) = (true, None);
                }
            }
            Command::Review(only) => {
                let work = Work::Review(only);
                let _ = self.headers.submit(Task::new(Priority::Visible, work));
            }
            Command::CamerasFound(found) => {
                self.looking_for_cameras = false;
                self.cameras_found(found);
            }
            Command::World => {
                let _ = self
                    .headers
                    .submit(Task::new(Priority::Visible, Work::World));
            }
            Command::Pins(view, scene) => {
                let work = Work::Pins(view, scene);
                let _ = self.headers.submit(Task::new(Priority::Visible, work));
            }
            Command::RemoveDuplicates(files, identical) => self.remove(files, identical),
            Command::StopRemoving => {
                if let Some(removing) = &mut self.removing {
                    removing.result.stopped = true;
                    // One that has not begun never will.
                    if removing.ticket.cancel() {
                        self.finish_removing(None);
                    }
                }
            }
            Command::RemovalPlanned(steps, refused) => self.removal_planned(steps, refused),
            Command::Removed(index, moved) => self.removed(index, moved),
            Command::RemovalDone(error) => self.finish_removing(error),
            Command::ShowAllPhotos => {
                self.duplicates = None;
                self.changed_by_user();
            }
            Command::OpenView(id, view) => {
                self.views.push((id, Arc::new(view)));
                self.changed_by_user();
            }
            Command::CloseView(id) => self.views.retain(|(other, _)| *other != id),
            Command::Edit(photos, change) => self.edit(photos, change),
            Command::Note(photos, text) => self.note(photos, &text),
            Command::FindOriginal(photo) => {
                let work = Work::FindOriginal(photo);
                let _ = self.headers.submit(Task::new(Priority::Visible, work));
            }
            Command::FoldersSearched(found) => self.folders_searched(found),
            Command::Program(version, file) => {
                self.program = Some((version, file));
                self.update_at = Instant::now() + UPDATE_FIRST;
            }
            Command::FetchFaceModel(id) => {
                if self.fetching_model.is_none() {
                    let stop = Arc::new(AtomicBool::new(false));
                    let work = Work::FetchFaceModel(id, stop.clone());
                    if self.submit(work, Priority::Visible, 0).is_some() {
                        self.fetching_model = Some(stop);
                    }
                }
            }
            Command::StopFaceModel => {
                if let Some(stop) = &self.fetching_model {
                    stop.store(true, Relaxed);
                }
            }
            Command::FaceModelFetched(id, news) => {
                self.fetching_model = None;
                let ready = news == FaceModelNews::Ready;
                if ready && self.preferences.people && self.preferences.face_model == id {
                    // Told once it can be used.
                    self.open_faces();
                } else {
                    self.events.send(Event::FaceModel(news));
                }
            }
            Command::FacesOpened(result) => {
                self.faces_open = result.is_ok() && self.preferences.people;
                self.faces_after = Some(PhotoId(0));
                self.to_look.clear();
                self.people_due = true;
                self.events.send(Event::FaceModel(match result {
                    Ok(_) => FaceModelNews::Ready,
                    Err(news) => news,
                }));
            }
            Command::UnseenFound(photos, after) => {
                self.finding_unseen = false;
                if self.faces_open {
                    self.to_look.extend(photos);
                    self.faces_after = after;
                }
            }
            Command::FacesLooked(new) => {
                self.looking = self.looking.saturating_sub(1);
                self.faces_new += new as usize;
                let done =
                    self.looking == 0 && self.to_look.is_empty() && self.faces_after.is_none();
                // Now and then while it goes on, and at the end.
                if self.faces_new >= FACES_NEW || done && self.faces_new > 0 {
                    self.faces_new = 0;
                    self.people_due = true;
                    // Windows get the faces with the next scene.
                    self.layout_needed = true;
                }
            }
            Command::TellFaces(faces, about) => self.tell_faces(&faces, &about),
            Command::GuessPeople => self.people_due = true,
            Command::PeopleGuessed(found) => {
                self.guessing_people = false;
                if let Some(found) = found {
                    self.events.send(Event::People(found));
                }
            }
            Command::TextsOpened(result) => {
                self.opening_texts = false;
                if self.texts_wish {
                    return self.open_texts();
                }
                self.texts_open = result.is_ok() && self.preferences.texts;
                self.texts_after = Some(PhotoId(0));
                self.layout_needed = true;
                self.events.send(Event::TextModel(match result {
                    Ok(()) => FaceModelNews::Ready,
                    Err(news) => news,
                }));
            }
            Command::UnreadFound(photos, after) => {
                self.finding_unread = false;
                if self.texts_open {
                    self.to_read.extend(photos);
                    self.texts_after = after;
                }
            }
            Command::TextRead => {
                self.reading -= 1;
                self.texts_new += 1;
                let done = self.reading == 0 && self.to_read.is_empty();
                // Now and then while it goes on, and at the end.
                if self.texts_new >= TEXTS_NEW || done && self.texts_after.is_none() {
                    self.texts_new = 0;
                    self.layout_needed = true;
                }
            }
            Command::ForgetTexts => {
                // Or they would be read again at once.
                let mut new = self.preferences.clone();
                if std::mem::take(&mut new.texts) {
                    self.set_preferences(new.clone());
                    self.events.send(Event::Preferences(Box::new(new)));
                }
                let _ = self.submit(Work::ForgetTexts, Priority::Visible, 0);
            }
            Command::TextsForgotten(result) => self.after(result),
            Command::FetchLookModel => {
                if self.fetching_look.is_none() {
                    let stop = Arc::new(AtomicBool::new(false));
                    let id = self.preferences.look_model.clone();
                    let work = Work::FetchLookModel(id, stop.clone());
                    if self.submit(work, Priority::Visible, 0).is_some() {
                        self.fetching_look = Some(stop);
                    }
                }
            }
            Command::StopLookModel => {
                if let Some(stop) = &self.fetching_look {
                    stop.store(true, Relaxed);
                }
            }
            Command::LookModelFetched(news) => {
                self.fetching_look = None;
                if news == FaceModelNews::Ready && self.preferences.looks {
                    // Told once it can be used.
                    self.open_looks();
                } else {
                    self.events.send(Event::LookModel(news));
                }
            }
            Command::LooksOpened(result) => {
                self.opening_looks = false;
                if self.looks_wish {
                    return self.open_looks();
                }
                self.looks_open = result.is_ok() && self.preferences.looks;
                self.looks_after = Some(PhotoId(0));
                self.layout_needed = true;
                self.events.send(Event::LookModel(match result {
                    Ok(()) => FaceModelNews::Ready,
                    Err(news) => news,
                }));
            }
            Command::UnsightedFound(photos, after) => {
                self.finding_unsighted = false;
                if self.looks_open {
                    self.to_see.extend(photos);
                    self.looks_after = after;
                }
            }
            Command::PhotoSeen => {
                self.seeing -= 1;
                self.seen_new += 1;
                let done = self.seeing == 0 && self.to_see.is_empty();
                if self.seen_new >= TEXTS_NEW || done && self.looks_after.is_none() {
                    self.seen_new = 0;
                    self.layout_needed = true;
                }
            }
            Command::ForgetLooks => {
                // Or they would be looked at again at once.
                let mut new = self.preferences.clone();
                if std::mem::take(&mut new.looks) {
                    self.set_preferences(new.clone());
                    self.events.send(Event::Preferences(Box::new(new)));
                }
                let _ = self.submit(Work::ForgetLooks, Priority::Visible, 0);
            }
            Command::LooksForgotten(result) => {
                self.layout_needed = true;
                self.after(result)
            }
            Command::ForgetFaces => {
                // Or they would be found again at once.
                let mut new = self.preferences.clone();
                if std::mem::take(&mut new.people) {
                    self.set_preferences(new.clone());
                    self.events.send(Event::Preferences(Box::new(new)));
                }
                let _ = self.submit(Work::ForgetFaces, Priority::Visible, 0);
            }
            Command::FacesForgotten(result) => {
                self.events.send(Event::People(Arc::default()));
                self.after(result);
            }
            Command::LookForUpdate => self.look_for_update(true),
            Command::LookedForUpdate(answered) => {
                let wait = if answered {
                    UPDATE_INTERVAL
                } else {
                    UPDATE_AGAIN
                };
                self.update_at = Instant::now() + wait;
            }
            Command::InstallUpdate(release) => {
                let Some((_, file)) = self.program.clone().filter(|_| self.updating.is_none())
                else {
                    return;
                };
                let stop = Arc::new(AtomicBool::new(false));
                let work = Work::InstallUpdate(release, file, stop.clone());
                if self.submit(work, Priority::Visible, 0).is_some() {
                    self.updating = Some(stop);
                }
            }
            Command::StopUpdate => {
                if let Some(stop) = &self.updating {
                    stop.store(true, Relaxed);
                }
            }
            Command::UpdateDone => self.updating = None,
            Command::SuggestSearches => {
                let work = Work::Examples(
                    Box::new(self.catalog.snapshot()),
                    self.today,
                    self.known_habits(),
                );
                let _ = self.headers.submit(Task::new(Priority::Visible, work));
            }
            Command::KeepNotices(text) => {
                self.catalog.save_setting(NOTICES.into(), text);
            }
            Command::Searched(_) if !self.preferences.habits => {}
            Command::Searched(text) => {
                self.habits.add(&text, seconds_now());
                self.catalog.save_setting(HABITS.into(), self.habits.text());
            }
            Command::ForgetSearches(what) => {
                let now = seconds_now();
                let since = match what {
                    Forget::Session => self.began,
                    Forget::Hour => now.saturating_sub(60 * 60),
                    Forget::Day => now.saturating_sub(24 * 60 * 60),
                    Forget::Month => now.saturating_sub(30 * 24 * 60 * 60),
                    Forget::Year => now.saturating_sub(365 * 24 * 60 * 60),
                    Forget::All => 0,
                };
                self.habits.forget(since);
                self.catalog.save_setting(HABITS.into(), self.habits.text());
            }
            Command::DrivesSeen(seen) => {
                self.looking_for_drives = false;
                for (folder, now) in &seen {
                    // Scanned once for each change, because something else can be at its place.
                    let reachable = now.0 || now.1.is_some();
                    if reachable && self.drives.get(folder) != Some(now) {
                        self.scan_at.insert(*folder, Instant::now());
                        // What could not be made while it was away can be made now.
                        self.try_again(*folder);
                    }
                }
                self.drives = seen;
            }
            Command::Lens(photo) => {
                let work = Work::Lenses(vec![photo], true);
                let _ = self.headers.submit(Task::new(Priority::Visible, work));
            }
            Command::CorrectLenses(photos) => {
                let work = Work::Lenses(photos, false);
                let _ = self.headers.submit(Task::new(Priority::Import, work));
            }
            Command::LensesFound(found) => self.correct_lenses(&found),
            Command::Merge(photos) => {
                for photo in photos {
                    let Some(series) = self.scene.brackets.get(&photo).cloned() else {
                        continue;
                    };
                    let work = Work::Merge(photo, series);
                    if self.submit(work, Priority::Import, 0).is_some() {
                        self.merging += 1;
                    }
                }
            }
            Command::Merged(photo, result) => {
                self.merging = self.merging.saturating_sub(1);
                match result {
                    Ok(()) => self.edit(vec![photo], EditChange::Merged(true)),
                    Err(why) => self.problem(format!("The exposures were not merged: {why}")),
                }
            }
            Command::Tell(photos, telling) => self.tell(photos, telling),
            Command::WriteTimes(photos) => {
                let scene = &self.scene;
                let known = &scene.snapshot.photos;
                let file = |photo: PhotoId| {
                    let row = known.position(photo)?;
                    let taken = known.taken[row];
                    let path = self.catalog.photo_path(photo).ok()?;
                    (taken != memories_catalog::NO_DATE).then_some((path, taken))
                };
                let files = photos.into_iter().filter_map(file).collect();
                let _ = self.submit(Work::WriteTimes(files), Priority::Visible, 0);
            }
            Command::TimesWritten(done) => {
                self.events.send(Event::Warning(done.text()));
                // The changed files are read again.
                self.rescan();
            }
            Command::RestoreTimes => {
                let _ = self.submit(Work::RestoreTimes, Priority::Visible, 0);
            }
            Command::TimesRestored(done) => {
                self.events.send(Event::Warning(done.text()));
                self.rescan();
            }
            Command::Plain(photo, px) => {
                let work = Work::Plain(photo, px);
                let _ = self.headers.submit(Task::new(Priority::Visible, work));
            }
            Command::Assign(photos, field, value) => {
                let photos = self.all_versions(photos);
                // Such as "Conventions/Magfest".
                let names: Vec<&str> = value.split('/').map(str::trim).collect();
                let fields = self.catalog.snapshot().fields;
                let whole = fields.with_name(fields::GROUP, &value).is_some();
                let nested = field == "Group"
                    && !whole
                    && (2..=crate::nest::DEEPEST).contains(&names.len())
                    && names.iter().all(|name| !name.is_empty());
                let name = if nested {
                    names[names.len() - 1]
                } else {
                    &value
                };
                let result = self.catalog.assign(photos, &field, name).wait();
                if let (true, Ok(mut inner)) = (nested, &result) {
                    for outer in names.iter().rev().skip(1) {
                        self.nest(inner, Some(outer));
                        let fields = self.catalog.snapshot().fields;
                        match fields.with_name(fields::GROUP, outer) {
                            Some(value) => inner = value.id,
                            None => break,
                        }
                    }
                }
                self.after(result.map(drop));
            }
            Command::Tag(thing, keyword) => {
                let result = self.catalog.tag(thing, fields::KEYWORD, &keyword).wait();
                self.after(result.map(drop));
            }
            Command::Search(text) => {
                if self.search_text != text {
                    self.search_text = text;
                    self.changed_by_user();
                }
            }
            Command::SaveSearch(text, group) => {
                let thing = Thing::Search(text.trim().to_owned());
                let result = self.catalog.tag(thing, "Group", &group).wait();
                self.after(result.map(drop));
            }
            Command::Untag(thing, value) => {
                let result = self.catalog.untag(thing, value).wait();
                self.after(result);
            }
            Command::Unassign(photos, value) => {
                let photos = self.all_versions(photos);
                let result = self.catalog.unassign(photos, value).wait();
                self.after(result);
            }
            Command::Clear(photos, field) => {
                let photos = self.all_versions(photos);
                let result = self.catalog.clear(photos, field).wait();
                self.after(result);
            }
            Command::RenameValue(value, name, merge) => {
                let result = self.catalog.rename_value(value, &name, merge).wait();
                self.after(result);
            }
            Command::SaveMerges(steps) => {
                let _ = self.submit(Work::BackUpForMerges(steps), Priority::Visible, 0);
            }
            Command::ChangeMerges(steps) => {
                use memories_catalog::Step as MergeStep;
                let whole = steps.into_iter().map(|step| match step {
                    MergeStep::Attribute(value, photos, from) => {
                        MergeStep::Attribute(value, self.all_versions(photos), from)
                    }
                    MergeStep::Take(value, photos) => {
                        MergeStep::Take(value, self.all_versions(photos))
                    }
                    step => step,
                });
                match self.catalog.change_merges(whole.collect()).wait() {
                    Ok(()) => self.changed_by_user(),
                    Err(error) => self.events.send(Event::MergesRefused(error.to_string())),
                }
            }
            Command::ColorValue(value, color) => {
                let result = self.catalog.color_value(value, color).wait();
                self.after(result);
            }
            Command::Nest(value, outer) => self.nest(value, outer.as_deref()),
            Command::RemoveValue(value) => {
                // Groups inside of it go one step out.
                let fields = self.catalog.snapshot().fields;
                if let Some(field) = fields.value(value).map(|value| value.field) {
                    let around = nest::around(&fields, field);
                    let outer = around.get(&value).and_then(|outer| fields.value(*outer));
                    for (inner, _) in around.iter().filter(|(_, outer)| **outer == value) {
                        self.nest(*inner, outer.map(|outer| outer.name.as_str()));
                    }
                }
                let result = self.catalog.remove_value(value).wait();
                self.after(result);
            }
            Command::WatchSpace(library) => {
                self.imports = Some(library);
                self.space_at = Instant::now();
            }
            Command::SpaceFound(low) => {
                self.looking_at_space = false;
                for disk in &low {
                    if !self.low.iter().any(|known| known.total == disk.total) {
                        self.events.send(Event::LowSpace(disk.clone()));
                    }
                }
                self.low = low;
            }
            Command::LookOutside(into) => {
                let work = Work::Spread(into, false);
                let _ = self.headers.submit(Task::new(Priority::Visible, work));
            }
            Command::Consolidate(into, unique) => {
                if self.consolidating.is_some() {
                    return;
                }
                self.consolidating = Some((into, Stage::Search));
                if unique && CAN_REMOVE {
                    // The latest photos may not have been compared yet.
                    self.search_due |= self.searching;
                    if !self.searching {
                        self.search(Priority::Import);
                    }
                    self.progress.comparing = 1;
                } else {
                    self.gather();
                }
            }
            Command::RemovalsChosen(files) => {
                if !matches!(self.consolidating, Some((_, Stage::Search))) {
                    return;
                }
                if files.is_empty() || self.removing.is_some() {
                    return self.gather();
                }
                if let Some((_, step)) = &mut self.consolidating {
                    *step = Stage::Remove;
                }
                self.remove(files, false);
                if self.removing.is_none() {
                    self.gather();
                }
            }
            Command::GatherPlanned(sources, into, fits) => {
                self.consolidating = None;
                if !fits {
                    let text = "There is not enough free space to consolidate the library";
                    self.events.send(Event::Warning(text.into()));
                } else if sources.is_empty() {
                    // Whoever asked for it is told that it is done.
                    let nothing = Brought::default();
                    self.events.send(Event::Brought(Bring::Gather, nothing));
                } else {
                    self.act(Command::Bring(sources, Bring::Gather, into));
                }
            }
            Command::CorrectClock(photo, taken, only_day) => {
                self.correct_clock(photo, taken, only_day);
            }
            Command::ResetClock(device) => self.set_clock(Clock::always(device, 0)),
            Command::Locate(photo) => {
                if let Ok(path) = self.catalog.photo_path(photo) {
                    let has_raw = self.catalog.has_raw(photo).unwrap_or(false);
                    self.events.send(Event::Located(photo, path, has_raw));
                }
            }
            Command::Files(view, photos) => {
                let work = Work::Files(view, photos);
                let _ = self.headers.submit(Task::new(Priority::Visible, work));
            }
            Command::AsJpeg(view, photos) => {
                let how = Export {
                    format: ExportFormat::Jpeg,
                    folder: export::for_clipboard(),
                    quality: self.preferences.export.quality,
                    longest: 0,
                    plain: false,
                    again: false,
                };
                let _ = self.submit(Work::AsJpeg(view, photos, how), Priority::Visible, 0);
            }
            Command::OpenVideo(video) => {
                self.submit(Work::OpenVideo(video), Priority::Visible, 0);
            }
            Command::Stereo(files) => {
                self.submit(Work::Stereo(files), Priority::Visible, 0);
            }
            Command::SetPreferences(new) => {
                let (old, new) = (self.preferences.clone(), *new);
                if old != new {
                    let name = name_of_change(&old, &new).to_owned();
                    self.remember(name, Change::Preferences(Box::new([old, new.clone()])));
                }
                self.set_preferences(new);
            }
            Command::Step(undo) => self.step(undo),
            Command::Want(wants) => self.set_wanted(wants),
            Command::SaveProfile => {
                memories_profile::stop();
                self.submit(Work::SaveProfile, Priority::Visible, 0);
            }
            Command::TakeBack(scene) => drop(scene),
            Command::PretendMemory(memory) => {
                self.pretended = Some(memory);
                self.memory_at = None;
            }
            Command::BackUp => {
                if !self.backing_up {
                    self.back_up(true);
                }
            }
            Command::BackedUp(done) => {
                self.backing_up = false;
                let wait = if done { BACKUP_INTERVAL } else { BACKUP_AGAIN };
                self.back_up_at = Instant::now() + wait;
            }
            Command::WatchStats(false) => self.watch = None,
            Command::WatchStats(true) => {
                self.watch.get_or_insert_with(|| Watch {
                    sampler: Default::default(),
                    next: Instant::now(),
                    busy: false,
                });
            }
            Command::Sampled(mut stats) => {
                // Nobody looks any more if it is off.
                let Some(watch) = &mut self.watch else {
                    return;
                };
                for lane in [self.work.stats(), self.headers.stats(), self.reads.stats()] {
                    stats.jobs_running += lane.running;
                    stats.jobs_waiting += lane.queued.iter().sum::<usize>();
                }
                // The job that measured may still count as running.
                stats.jobs_running = stats.jobs_running.saturating_sub(1);
                let last = self.last_original.lock();
                stats.last_original = *last.unwrap_or_else(PoisonError::into_inner);
                watch.next = Instant::now() + STATS_INTERVAL;
                watch.busy = false;
                self.events.send(Event::Stats(stats));
            }
            Command::Quit => unreachable!("handled by the loop"),
            Command::Checked(changed) => {
                self.checking = false;
                self.layout_needed |= changed;
                if changed {
                    // Damage explains why a photo differs from its copies.
                    (self.search_due, self.last_search) = (true, None);
                }
            }
            Command::Suspects(photos) => {
                let new = photos.into_iter().filter(|p| !self.checked.contains(p));
                self.to_check.extend(new);
            }
            Command::DamageFound => self.layout_needed = true,
            Command::FileGone(photo) => {
                let snapshot = &self.scene.snapshot;
                let row = snapshot.photos.position(photo);
                let folder = row.and_then(|row| snapshot.folder(snapshot.photos.folder[row]));
                let folder = folder.filter(|folder| !folder.offline).map(|f| f.id);
                // Once only: the scan may find it where it cannot be read.
                if let Some(folder) = folder.filter(|_| self.gone.insert(photo)) {
                    self.scan_at.insert(folder, Instant::now());
                }
            }
            Command::FolderMoved(from, to) => self.folder_moved(&from, &to),
            Command::RawHashed(last) => {
                self.hashing_raw = false;
                self.raw_after = last;
            }
            Command::LocationsRead(last, found) => {
                self.locating = false;
                self.locate_after = last;
                // Shown together with the next hashes, not after every few photos.
                self.hashes_new |= found;
            }
            Command::Failed(failed) => {
                let path = failed.photo.and_then(|p| self.catalog.photo_path(p).ok());
                let name = path.as_ref().and_then(|path| path.file_name());
                let name = name.map(|name| name.to_string_lossy());
                self.problem(failed.text(name.as_deref()));
            }
            Command::LayoutFailed => self.layout_running = false,
            Command::TryHeic(photo) => {
                let _ = self.submit(Work::TryHeic(photo), Priority::Maintenance, 0);
            }
            Command::Scanned { folder, files } => {
                debug!("folder {}: {} new or changed files", folder.0, files.len());
                self.scanning.remove(&folder);
                self.raw_after = Some(PhotoId(0));
                self.locate_after = Some(PhotoId(0));
                self.faces_after = Some(PhotoId(0));
                self.to_look.clear();
                self.texts_after = Some(PhotoId(0));
                self.looks_after = Some(PhotoId(0));
                self.to_see.clear();
                for chunk in files.chunks(METADATA_BATCH) {
                    self.files.push_back((folder, chunk.to_vec()));
                }
                // The scan may have marked photos as missing or returned.
                self.layout_needed = true;
            }
            Command::MetadataRead(files, failed) => {
                self.file_jobs -= 1;
                self.files_in_jobs -= files;
                self.progress.failed += failed;
                self.layout_needed = true;
                // They may be in a linked catalog that has not changed.
                self.sources_due |= files > failed && !self.sources.is_empty();
            }
            Command::LayoutReady {
                scene,
                views,
                kept,
                missing,
                unchecked,
            } => {
                self.layout_ready(scene, kept, missing);
                // Photos the user has opened may be waiting as well.
                let known: HashSet<PhotoId> = unchecked.iter().copied().collect();
                self.to_check.retain(|photo| !known.contains(photo));
                let new = unchecked.into_iter();
                let new = new.filter(|photo| !self.checked.contains(photo));
                self.to_check.extend(new);
                for (id, scene) in views {
                    self.events.send(Event::Scene(id, scene));
                }
                self.send_tiny();
            }
            Command::ThumbStored(photo) => {
                self.making.remove(&photo);
                self.again.remove(&photo);
                self.leave_line(photo);
                if self.layout_running {
                    self.made.insert(photo);
                }
                self.progress.thumbs_done += 1;
                self.hashes_new = true;
                self.search_due = true;
                let photos = &self.scene.snapshot.photos;
                if let Some(slot) = photos.position(photo) {
                    self.tiny.renew(slot);
                    self.tiny_changed = true;
                }
                let waiting: Vec<Want> = self
                    .wanted
                    .values()
                    .filter(|want| want.photo == photo)
                    .copied()
                    .collect();
                waiting.into_iter().for_each(|want| self.load(want));
            }
            Command::Renewed(photos) => {
                for photo in photos {
                    self.gone.remove(&photo);
                    if self.failed.remove(&photo) {
                        self.progress.failed = self.progress.failed.saturating_sub(1);
                    }
                    if self.making.contains_key(&photo) {
                        self.again.insert(photo);
                    }
                }
                self.layout_needed = true;
            }
            Command::ThumbFailed(photo) => {
                self.making.remove(&photo);
                if self.again.remove(&photo) {
                    // The next layout finds that it is missing.
                    self.layout_needed = true;
                    return;
                }
                self.failed.insert(photo);
                self.progress.failed += 1;
                // The old ones have to do.
                let waiting = self.wanted.values().filter(|want| want.photo == photo);
                let waiting: Vec<Want> = waiting.copied().collect();
                waiting.into_iter().for_each(|want| self.load(want));
            }
            Command::GpuDeclined(photo, priority) => {
                debug!("the processor has to do photo {}", photo.0);
                self.making.remove(&photo);
                self.make_with(photo, priority, 0, true);
            }
            Command::ThumbRead(photo, size, found) => {
                let key = (photo, Source::Thumb(size));
                self.loading.remove(&key);
                if found {
                    self.wanted.remove(&key);
                } else if let Some(want) = self.wanted.get(&key).copied() {
                    // Damaged or not made yet. Make it, ahead of the import.
                    self.bump(photo, &want);
                }
            }
            Command::OriginalDone(photo, px, of) => {
                let key = (photo, Source::Original(px));
                let own = self.loading.get(&key).and_then(|own| own.stop.as_ref());
                if !own.is_some_and(|own| Arc::ptr_eq(own, &of)) {
                    // It was cancelled too late. If it was asked for again since, the new one is
                    // still on its way, and if it will be, it has to come again.
                    return;
                }
                self.loading.remove(&key);
                self.wanted.remove(&key);
                self.answered.insert(key);
                // The user looks at it, so it is worth knowing.
                let photos = &self.scene.snapshot.photos;
                let row = photos.position(photo);
                let unknown = row.is_some_and(|i| photos.condition[i] == Condition::Unknown);
                if unknown && !self.checked.contains(&photo) {
                    self.to_check.push_front(photo);
                }
            }
            Command::DiskChanged(paths) => {
                let snapshot = self.catalog.snapshot();
                for folder in snapshot.folders.iter() {
                    if paths.iter().any(|path| path.starts_with(&folder.path)) {
                        self.scan_at.insert(folder.id, Instant::now() + WATCH_DELAY);
                    }
                }
            }
        }
    }

    fn stop_working_on(&mut self, folder: FolderId) {
        self.stop_watching(folder);
        self.files.retain(|(owner, _)| *owner != folder);
        self.scan_at.remove(&folder);
    }

    /// Every photo of a folder would be there twice if one around it is known as
    /// well, and would count as a copy of itself.
    fn absorb_inner_folders(&mut self) {
        let snapshot = self.catalog.snapshot();
        let folders = &snapshot.folders;
        let real: HashMap<FolderId, PathBuf> =
            folders.iter().map(|f| (f.id, real_path(&f.path))).collect();
        for inner in folders.iter().filter(|f| f.enabled && !f.offline) {
            // The outermost one.
            let around = folders
                .iter()
                .filter(|f| f.only.is_none() && f.enabled && !f.offline)
                .filter(|f| f.id != inner.id && real[&inner.id].starts_with(&real[&f.id]))
                // Of two names for one place, the first stays.
                .filter(|f| real[&inner.id] != real[&f.id] || f.id < inner.id)
                .min_by_key(|f| (real[&f.id].components().count(), f.id));
            let Some(outer) = around else { continue };
            let below = real[&inner.id].strip_prefix(&real[&outer.id]).ok();
            let names = below.map(|below| below.iter().map(|name| name.to_str()));
            let Some(names) = names.and_then(|names| names.collect::<Option<Vec<_>>>()) else {
                continue;
            };
            let below: String = names.iter().map(|name| format!("{name}/")).collect();
            self.stop_working_on(inner.id);
            let absorb = self.catalog.absorb_folder(inner.id, outer.id, below);
            let result = absorb.wait();
            self.scan_at.insert(outer.id, Instant::now());
            self.after(result);
        }
    }

    /// Windows keeps a watched folder open, which would get in the user's way.
    fn stop_watching(&self, folder: FolderId) {
        let snapshot = self.catalog.snapshot();
        let mut watcher = self.watcher.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((watcher, folder)) = watcher.as_mut().zip(snapshot.folder(folder)) {
            // Fails if it was never watched.
            let _ = watcher.unwatch(&folder.path);
        }
    }

    /// Another file of a picture may be shown one day, and has to be in the same
    /// groups then.
    fn all_versions(&self, mut photos: Vec<PhotoId>) -> Vec<PhotoId> {
        let versions = &self.scene.versions;
        let others = photos.iter().filter_map(|photo| versions.get(photo));
        let others: Vec<PhotoId> = others.flatten().copied().collect();
        photos.extend(others);
        photos
    }

    /// Gives the photos of a folder that failed another chance.
    fn try_again(&mut self, folder: FolderId) {
        let photos = &self.scene.snapshot.photos;
        let of_folder = |photo: &PhotoId| {
            let row = photos.position(*photo);
            row.is_some_and(|row| photos.folder[row] == folder)
        };
        let before = self.failed.len();
        self.failed.retain(|photo| !of_folder(photo));
        let again = before - self.failed.len();
        self.progress.failed = self.progress.failed.saturating_sub(again);
        self.gone.retain(|photo| !of_folder(photo));
        self.layout_needed |= again > 0;
    }

    fn folder_moved(&mut self, from: &Path, to: &Path) {
        // Files that could not be opened may be there now.
        self.failed.clear();
        self.gone.clear();
        // Another folder may have changed places with it.
        for folder in self.catalog.snapshot().folders.iter() {
            if folder.path == from {
                self.scan_at.insert(folder.id, Instant::now());
            }
        }
        // Photos are still copied to the same disk.
        let library = self.preferences.library.as_ref();
        if let Some(rest) = library.and_then(|path| path.strip_prefix(from).ok()) {
            let mut new = self.preferences.clone();
            new.library = Some(to.join(rest).components().collect());
            self.set_preferences(new.clone());
            self.events.send(Event::Preferences(Box::new(new)));
        }
        self.changed_by_user();
    }

    /// A change that could not be saved. Whether the library itself failed, or the change
    /// cannot be made, such as a name that is taken.
    fn unsaved(&self, error: Error) {
        match error {
            Error::Database(_) | Error::Closed => {
                let text = format!("Memories could not save a change. {error}");
                self.events.send(Event::Critical(text));
            }
            _ => self.problem(error),
        }
    }

    fn problem(&self, error: impl std::fmt::Display) {
        self.events.send(Event::Problem(error.to_string()));
    }

    /// `asked` if the user waits for an answer.
    fn look_for_update(&mut self, asked: bool) {
        // Until there is an answer.
        self.update_at = Instant::now() + UPDATE_INTERVAL;
        if let Some((version, _)) = self.program.clone() {
            let _ = self.submit(
                Work::LookForUpdate(version, asked),
                Priority::Maintenance,
                0,
            );
        }
    }

    /// None if the user does not want them to be used.
    fn known_habits(&self) -> Habits {
        match self.preferences.habits {
            true => self.habits.clone(),
            false => Habits::default(),
        }
    }

    fn back_up(&mut self, asked: bool) {
        let work = Work::BackUp(self.preferences.backup.clone(), asked);
        let priority = if asked {
            Priority::Visible
        } else {
            Priority::Maintenance
        };
        self.backing_up = self.submit(work, priority, 0).is_some();
    }

    /// No photos are on their way from the disk into the catalog.
    fn is_settled(&self) -> bool {
        self.scanning.is_empty() && self.file_jobs == 0 && self.files.is_empty()
    }

    fn may_greet(&self) -> bool {
        self.is_settled() && !self.scene.snapshot.photos.id.is_empty()
    }

    /// A new day changes what some searches find. Once a day, tells the user about photos of
    /// earlier years.
    fn look_at_day(&mut self, now: Instant) {
        if !(self.greeted || self.may_greet()) {
            return;
        }
        // Not the time until midnight: a computer that sleeps does not count it.
        self.day_at = now + DAY_INTERVAL;
        match backup::today() {
            Ok(today) if today != self.today => {
                (self.today, self.greeted) = (today, false);
                self.layout_needed = true;
            }
            Ok(_) => {}
            Err(error) => {
                warn!("the day is not known: {error}");
                return;
            }
        }
        if self.greeted || !self.may_greet() {
            return;
        }
        self.greeted = true;
        let last = self.catalog.setting(GREETED).ok().flatten();
        if last.is_some_and(|day| day == self.today.to_string()) {
            return;
        }
        let snapshot = &self.scene.snapshot;
        let taken = &snapshot.photos.taken;
        let shown = snapshot.shown();
        let shown = shown.iter().map(|row| taken[*row as usize]);
        let found = crate::onthisday::find(shown, self.today);
        let count = found.into_iter().filter(|found| *found).count();
        if count >= crate::onthisday::WORTH {
            self.events.send(Event::OnThisDay(count));
            self.catalog
                .save_setting(GREETED.into(), self.today.to_string());
        }
    }

    fn sources_changed(&mut self) {
        self.sources = self.catalog.sources().unwrap_or_default();
        self.sources_due &= !self.sources.is_empty();
        self.look_at = Instant::now();
        let linked = self.sources.iter().filter(|source| source.linked);
        let linked = linked.map(|source| (source.id, source.path.clone()));
        self.events.send(Event::Linked(linked.collect()));
    }

    fn lightroom_read(&mut self, all: Vec<(u32, Outcome)>) {
        self.reading_sources = false;
        self.look_at = Instant::now() + LINK_INTERVAL;
        let unread = |(_, outcome): &(u32, Outcome)| {
            matches!(
                outcome,
                Outcome::InUse | Outcome::Missing | Outcome::Failed(_)
            )
        };
        self.sources_missed &= all.iter().any(unread);
        for (id, outcome) in all {
            // The user may have ended the link meanwhile.
            let Some(source) = self.sources.iter().find(|s| s.id == id).cloned() else {
                continue;
            };
            let first = source.stamp.is_empty();
            match outcome {
                Outcome::Unchanged => {}
                Outcome::InUse => {
                    if first && self.told.insert(id) {
                        self.events.send(Event::Lightroom(Lightroom::Waiting));
                    }
                }
                Outcome::Missing if !first => {}
                Outcome::Missing => {
                    self.problem("The Lightroom catalog is not there");
                    self.forget_source(id);
                }
                Outcome::Failed(why) => {
                    if self.told.insert(id) {
                        self.problem(why);
                    }
                    if first {
                        self.forget_source(id);
                    }
                }
                Outcome::Folders(new) => {
                    let names = new.iter().map(|(name, _)| name.clone());
                    let roots = source.roots.iter().cloned().chain(names).collect();
                    if let Err(error) = self.catalog.set_source_roots(id, roots).wait() {
                        self.problem(error);
                        self.forget_source(id);
                        continue;
                    }
                    for (_, folder) in new {
                        self.add(folder, None, Came::Added);
                    }
                    self.sources_changed();
                    self.sources_due = true;
                }
                Outcome::Read(found) => self.take_over(&source, *found),
            }
        }
    }

    fn forget_source(&mut self, id: u32) {
        let _ = self.catalog.remove_source(id).wait();
        self.sources_changed();
    }

    fn take_over(&mut self, source: &Origin, found: Found) {
        let Found {
            seen,
            given,
            stamp,
            unknown,
            absent,
        } = found;
        let photos = seen.len();
        let before = self.catalog.snapshot().fields;
        let applied = self.catalog.apply_source(source.id, seen, given, stamp);
        let changed = match applied.wait() {
            Ok(changed) => changed,
            Err(error) => {
                self.problem(error);
                0
            }
        };
        let after = self.catalog.snapshot().fields;
        if before != after {
            let name = format!("{changed} photos from Lightroom");
            self.remember(name, Change::Fields(before, after));
            self.changed_by_user();
        }
        let first = source.stamp.is_empty();
        if first || changed > 0 {
            self.events.send(Event::Lightroom(Lightroom::Done {
                first,
                photos,
                changed,
                unknown,
                absent,
            }));
        }
        if source.linked {
            self.sources_changed();
            self.look_at = Instant::now() + LINK_INTERVAL;
        } else {
            self.forget_source(source.id);
        }
    }

    fn after(&mut self, result: Result<(), memories_catalog::Error>) {
        match result {
            Ok(()) => self.changed_by_user(),
            Err(error) => self.unsaved(error),
        }
    }

    /// Shows the result at once instead of waiting for the usual interval.
    fn changed_by_user(&mut self) {
        self.layout_needed = true;
        self.last_layout = None;
    }

    fn rescan(&mut self) {
        // Give files that failed another chance.
        self.failed.clear();
        self.checked.clear();
        self.gone.clear();
        self.progress.failed = 0;
        self.absorb_inner_folders();
        for folder in self.catalog.snapshot().folders.iter() {
            self.scan_at.insert(folder.id, Instant::now());
        }
        self.layout_needed = true;
    }

    fn set_preferences(&mut self, new: Preferences) {
        let old = std::mem::replace(&mut self.preferences, new);
        let now = &self.preferences;
        let faces = (old.people, &old.face_model) != (now.people, &now.face_model);
        let texts = old.texts != now.texts;
        let looks = (old.looks, &old.look_model) != (now.looks, &now.look_model);
        let cards = old.spared_gpus != now.spared_gpus;
        let (people, reads) = (now.people, now.texts);
        memories_nets::limit_cards(now.card_limit);
        self.most_looking = looking(self.cores, now.processor_limit);
        if cards {
            self.hands.choose(now.spared_gpus.clone());
        }
        // Models are loaded for certain cards.
        if faces || cards && people {
            self.open_faces();
        }
        if texts || cards && reads {
            self.open_texts();
        }
        if looks {
            self.open_looks();
        }
        let new = &self.preferences;
        let text = |path: &Option<PathBuf>| {
            let path = path.as_ref();
            path.map_or(String::new(), |path| path.to_string_lossy().into())
        };
        let values = [
            ("max_thumb", new.settings.max_thumb.px().to_string()),
            ("photo_memory", new.settings.photo_memory.to_string()),
            ("export_folder", text(&new.export.folder)),
            ("export_quality", new.export.quality.to_string()),
            ("export_longest", new.export.longest.to_string()),
            ("export_plain", new.export.plain.to_string()),
            ("slide_seconds", new.slides.seconds.to_string()),
            ("slides_shuffled", new.slides.shuffled.to_string()),
            ("slides_places", slides_text(&new.slides.places)),
            ("ask_cameras", new.ask_cameras.to_string()),
            ("cameras", cameras::rules_text(&new.cameras)),
            ("criteria", layout_name(&new.criteria)),
            ("spacing", new.spacing.to_string()),
            ("processor_limit", new.processor_limit.to_string()),
            ("card_limit", new.card_limit.to_string()),
            ("theme", new.theme.clone()),
            ("font", new.font.clone()),
            ("group_bursts", new.bursts.to_string()),
            ("remember_searches", new.habits.to_string()),
            ("look_for_updates", new.updates.to_string()),
            ("recognize_people", new.people.to_string()),
            ("face_model", new.face_model.clone()),
            ("read_text", new.texts.to_string()),
            ("search_content", new.looks.to_string()),
            ("look_model", new.look_model.clone()),
            ("still", new.still.to_string()),
            ("motion", new.motion.to_string()),
            ("breathing", new.breathing.to_string()),
            ("smooth", new.smooth.to_string()),
            ("notices", new.notices.to_string()),
            ("system_notices", new.system_notices.to_string()),
            (
                "timeline",
                new.timeline.map_or(String::new(), |on| on.to_string()),
            ),
            ("silenced", new.silenced.join("\n")),
            ("screens", new.screens.join("\n")),
            ("log_console", new.log.console.to_string()),
            ("log_file", new.log.file.to_string()),
            ("skipped", new.skipped.join("\n")),
            ("library", text(&new.library)),
            ("backup", text(&new.backup)),
            ("import_folders", new.folders.name().into()),
            ("drawing_gpu", new.drawing_gpu.clone()),
            ("spared_gpus", new.spared_gpus.join("\n")),
        ];
        for (name, value) in values {
            // Not waited for. A lost preference is not worth a message.
            self.catalog.save_setting(name.into(), value);
        }
        FirstLook::keep(&self.data, new);
        if old.criteria != new.criteria
            || old.spacing != new.spacing
            || old.bursts != new.bursts
            || old.settings.max_thumb != new.settings.max_thumb
        {
            self.changed_by_user();
        }
    }

    fn layout_ready(&mut self, scene: Arc<Scene>, kept: Kept, missing: Vec<PhotoId>) {
        self.layout_running = false;
        let name = layout_name(&scene.criteria);
        let (slots, places) = kept;
        // Then all of it is saved already.
        let last = self.last_arranged.as_ref().map_or(0, |last| last.arranged);
        let same = scene.arranged > 0 && scene.arranged == last;
        if scene.arranged > 0 {
            self.last_arranged = Some(scene.clone());
        }
        let places_name = work::places_name(&scene.criteria, scene.spacing);
        let (places, new) = if same {
            (places, Vec::new())
        } else {
            let places = self.keep_places(&places_name, &scene, places);
            (places, scene.layout.new_slots.clone())
        };
        let slots = if new.is_empty() {
            slots
        } else {
            let mut all = Arc::unwrap_or_clone(slots);
            // A photo that lost its slot to another one gets a second entry.
            let replaced: HashSet<_> = new.iter().map(|s| (s.photo, s.place)).collect();
            all.retain(|slot| !replaced.contains(&(slot.photo, slot.place)));
            all.extend(&new);
            all.sort_unstable();
            let new = new.iter().map(|s| (s.photo, s.place, s.slot)).collect();
            self.catalog.save_slots(name.clone(), new);
            Arc::new(all)
        };
        let shown = (name.clone(), places_name.clone(), self.today);
        if self.noted.as_ref() != Some(&shown) && self.today > 0 {
            let names = vec![name.clone(), places_name.clone()];
            self.catalog.use_layouts(names, self.today);
            self.noted = Some(shown);
        }
        self.slots.insert(name, slots);
        self.places.insert(places_name, places);

        // Making them again would only cost time. A file that has changed since is
        // another matter.
        let made = std::mem::take(&mut self.made);
        let (photos, max) = (&scene.snapshot.photos, self.preferences.settings.max_thumb);
        let is_made = |photo: &PhotoId| {
            made.contains(photo)
                && photos.position(*photo).is_some_and(|row| {
                    let info = self.reader.info(*photo);
                    info.is_some_and(|info| scene::is_current(&info, photos.picture_key(row), max))
                })
        };
        self.missing = missing
            .into_iter()
            .filter(|photo| !self.making.contains_key(photo) && !self.failed.contains(photo))
            .filter(|photo| !is_made(photo))
            .collect();
        self.ahead.clear();
        self.tiny.extend(scene.epoch, scene.snapshot.photos.len());
        self.scene = scene.clone();
        self.events.send(Event::Scene(MAIN_VIEW, scene));
        self.hand_on_edits();
    }

    /// Remembers where the groups are now. Those that are not shown keep the
    /// place they had, for when they come back.
    fn keep_places(&self, name: &str, scene: &Scene, old: Arc<Places>) -> Arc<Places> {
        let known = |(group, place): &(u64, [f32; 3])| old.get(group) == Some(place);
        // Duplicates and what was found are shown in another layout.
        if scene.duplicates
            || !scene.search.is_empty()
            || scene.layout.places().all(|group| known(&group))
        {
            return old;
        }
        let groups = scene.layout.groups.len();
        let mut all = Arc::unwrap_or_clone(old);
        if all.len() > 3 * groups + 10_000 {
            all.clear();
        }
        all.extend(scene.layout.places());
        self.catalog
            .save_places(name.to_owned(), work::pack_places(&all));
        Arc::new(all)
    }

    fn send_tiny(&mut self) {
        self.tiny_changed = false;
        let photos = &self.scene.snapshot.photos.id;
        for lines in self.tiny.take_changes(photos, &self.reader) {
            self.events.send(Event::Tiny(lines));
        }
    }

    /// Starts whatever can run now. Import work is submitted in small amounts,
    /// so its order can still change and shutting down is quick.
    fn schedule(&mut self) {
        let _scope = scope("engine: schedule");
        self.close_batches();
        let now = Instant::now();
        let due: Vec<FolderId> = self
            .scan_at
            .iter()
            .filter(|(folder, at)| **at <= now && !self.scanning.contains(folder))
            .map(|(folder, _)| *folder)
            .collect();
        // Counted from the beginning by those that start together.
        if !due.is_empty() && !self.is_counting() {
            self.found.store(0, Relaxed);
        }
        for folder in due {
            self.scan_at.remove(&folder);
            let batch = self.batch_of(folder);
            let chosen = self.chosen.contains(&folder);
            if self
                .submit(Work::Scan(folder, chosen, batch), Priority::Import, 0)
                .is_some()
            {
                self.scanning.insert(folder);
                self.chosen.remove(&folder);
            }
        }
        // A folder being scanned must not be due in the past, or this would spin.
        for folder in &self.scanning {
            if let Some(at) = self.scan_at.get_mut(folder) {
                *at = (*at).max(now + WATCH_DELAY);
            }
        }

        if self.count_at <= now {
            self.count_at = now + COUNT_INTERVAL;
        }
        self.sample(now);
        self.look_at_memory(now);
        self.schedule_bringing();
        self.schedule_export();
        while self.file_jobs < 2 * PARALLEL_READS {
            let Some((folder, files)) = self.files.pop_front() else {
                break;
            };
            // Metadata goes before thumbnails: it makes photos appear.
            let count = files.len();
            let work = Work::Metadata(folder, files, self.batch_of(folder));
            if self
                .headers
                .submit(Task::new(Priority::Import, work))
                .is_ok()
            {
                self.file_jobs += 1;
                self.files_in_jobs += count;
            }
        }
        // Not in the middle of an import, and not of nothing.
        let photos = !self.scene.snapshot.photos.id.is_empty();
        if self.back_up_at <= now && !self.backing_up && photos && self.is_settled() {
            self.back_up(false);
        }

        if self.day_at <= now {
            self.look_at_day(now);
        }

        self.forget_emptied();
        if self.may_find_cameras() && self.cameras_at <= now {
            self.cameras_at = now + CAMERA_INTERVAL;
            let work = Work::Cameras(self.cameras.clone());
            self.looking_for_cameras = self.submit(work, Priority::Maintenance, 0).is_some();
        }
        if self.misses_drives() && self.drives_at <= now {
            self.drives_at = now + DRIVE_INTERVAL;
            self.looking_for_drives = self
                .submit(Work::Drives, Priority::Maintenance, 0)
                .is_some();
        }
        if self.space_at <= now && !self.looking_at_space {
            // More often while something fills the disk.
            let busy = !self.is_settled() || self.bringing.is_some() || !self.exporting.is_empty();
            self.space_at = now + if busy { SPACE_BUSY } else { SPACE_INTERVAL };
            let mut folders = vec![self.data.clone()];
            folders.extend(self.imports.clone());
            let work = Work::Space(folders);
            self.looking_at_space = self.submit(work, Priority::Maintenance, 0).is_some();
        }

        if self.preferences.updates && self.update_at <= now {
            self.look_for_update(false);
        }

        // Its photos have to be here first.
        let due = self.sources_due || self.look_at <= now;
        if due && !self.sources.is_empty() && !self.reading_sources && self.is_settled() {
            let anyway = self.sources_due || self.sources_missed;
            let work = Work::Lightroom(self.sources.clone(), anyway);
            if self.submit(work, Priority::Import, 0).is_some() {
                self.reading_sources = true;
                self.reading_for_user = std::mem::take(&mut self.sources_due);
                self.sources_missed = anyway;
            }
        }
        // A GPU works on many photos at a time.
        let batches = (PARALLEL_BATCHES + 1) * BATCH_PHOTOS;
        let limit = self.import_limit + self.hands.now().usable() as usize * batches;
        let limit = self.shortage.at_once(limit);
        self.make_line();
        while self.making.len() < limit {
            let Some(photo) = self.missing.pop_front() else {
                break;
            };
            if !self.ahead.remove(&photo) {
                self.make(photo, Priority::Import, 1);
            }
        }

        let idle = self.scanning.is_empty() && self.file_jobs == 0 && self.making.is_empty();
        if let Some(after) = self.raw_after.filter(|_| idle && !self.hashing_raw) {
            let submitted = self.submit(Work::HashRaw(after), Priority::Maintenance, 0);
            self.hashing_raw = submitted.is_some();
        }
        if self.faces_open {
            // After the thumbnails, because this takes longer and nobody waits for it.
            let quiet = idle && self.missing.is_empty();
            if let Some(after) = self
                .faces_after
                .filter(|_| quiet && !self.finding_unseen && self.to_look.len() < self.most_looking)
            {
                let work = Work::FindUnseen(after, self.scene.clone());
                self.finding_unseen = self.submit(work, Priority::Maintenance, 1).is_some();
            }
            while quiet && self.looking < self.most_looking {
                let Some(photo) = self.to_look.pop_front() else {
                    break;
                };
                let submitted = self.submit(Work::Faces(photo), Priority::Maintenance, 1);
                self.looking += submitted.is_some() as usize;
            }
            if self.people_due && !self.guessing_people {
                self.people_due = false;
                let submitted = self.submit(Work::GuessPeople, Priority::Visible, 1);
                self.guessing_people = submitted.is_some();
            }
        }
        if self.texts_open && idle && self.missing.is_empty() {
            if let Some(after) = self
                .texts_after
                .filter(|_| self.to_read.len() < self.most_reading && !self.finding_unread)
            {
                let work = Work::FindUnread(after, self.scene.clone());
                self.finding_unread = self.submit(work, Priority::Maintenance, 2).is_some();
            }
            while self.reading < self.most_reading {
                let Some(photo) = self.to_read.pop_front() else {
                    break;
                };
                let submitted = self.submit(Work::ReadText(photo), Priority::Maintenance, 2);
                self.reading += submitted.is_some() as usize;
            }
        }
        if self.looks_open && idle && self.missing.is_empty() {
            // Each takes one processor for a moment, and the model much memory.
            let most = (self.most_reading / 2).max(1);
            if let Some(after) = self
                .looks_after
                .filter(|_| self.to_see.len() < most && !self.finding_unsighted)
            {
                let work = Work::FindUnsighted(after, self.scene.clone());
                let submitted = self.submit(work, Priority::Maintenance, 2);
                self.finding_unsighted = submitted.is_some();
            }
            while self.seeing < most {
                let Some(photo) = self.to_see.pop_front() else {
                    break;
                };
                let submitted = self.submit(Work::LookAt(photo), Priority::Maintenance, 2);
                self.seeing += submitted.is_some() as usize;
            }
        }
        if let Some(after) = self.locate_after.filter(|_| idle && !self.locating) {
            let submitted = self.submit(Work::Locate(after), Priority::Maintenance, 0);
            self.locating = submitted.is_some();
        }

        if idle && !self.checking && !self.to_check.is_empty() {
            let count = self.to_check.len().min(CHECK_BATCH);
            let photos: Vec<PhotoId> = self.to_check.drain(..count).collect();
            self.checked.extend(&photos);
            let submitted = self.submit(Work::Check(photos), Priority::Maintenance, 0);
            self.checking = submitted.is_some();
        }

        // Quietly, so that every picture is shown once and at its best.
        let rested = |at: Instant| at.elapsed() >= SEARCH_INTERVAL;
        if idle && self.search_due && !self.searching && self.last_search.is_none_or(rested) {
            self.search(Priority::Maintenance);
        }

        let long_ago = self
            .last_layout
            .is_none_or(|at| at.elapsed() >= HASH_INTERVAL);
        if self.hashes_new && (idle || long_ago) {
            self.hashes_new = false;
            self.layout_needed = true;
        }
        let waited = self
            .last_layout
            .is_none_or(|at| at.elapsed() >= LAYOUT_INTERVAL);
        if self.layout_needed && !self.layout_running && waited {
            self.start_layout();
        }

        self.progress = Progress {
            folders_scanning: self.scanning.len(),
            scanning: self.scanning.iter().min_by_key(|folder| folder.0).copied(),
            found: self.found.load(Relaxed),
            planning: self.planning.is_some(),
            consolidating: self.consolidating.is_some()
                || self
                    .bringing
                    .as_ref()
                    .is_some_and(|b| b.how == Bring::Gather)
                || self
                    .to_bring
                    .iter()
                    .any(|(_, how, ..)| *how == Bring::Gather),
            reading: self.files.front().map(|(folder, _)| *folder),
            bringing: match &self.bringing {
                None => [self.planning.is_some() as usize + self.to_bring.len(); 2],
                Some(b) => {
                    let done = b.result.photos + b.result.known + b.result.failed;
                    [b.photos.saturating_sub(done).max(1), b.photos.max(1)]
                }
            },
            converting: self.converting,
            backing_up: self.backing_up,
            exporting: self.exporting.iter().fold([0; 2], |[left, all], next| {
                let done = next.result.done + next.result.failed;
                [left + next.all - done, all + next.all]
            }),
            removing: match &self.removing {
                None => [0; 2],
                Some(removing) => [removing.left.max(1), removing.all],
            },
            files_left: self
                .files
                .iter()
                .map(|(_, files)| files.len())
                .sum::<usize>()
                + self.files_in_jobs,
            thumbs_left: self.missing.len().saturating_sub(self.ahead.len()) + self.making.len(),
            merging: self.merging,
            lightroom: self.sources_due || self.reading_sources && self.reading_for_user,
            background: self.quiet_work(),
            file: String::new(),
            ..self.progress
        };
        let Progress {
            files_left,
            thumbs_left,
            bringing,
            exporting,
            removing,
            ..
        } = &self.progress;
        if files_left + thumbs_left + bringing[0] + exporting[0] + removing[0] > 0 {
            let file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
            self.progress.file.clone_from(&file);
        }
        if self.last_report.elapsed() >= REPORT_INTERVAL {
            if self.tiny_changed {
                self.last_report = now;
                self.send_tiny();
            }
            if self.progress != self.reported {
                self.last_report = now;
                self.reported = self.progress.clone();
                self.events.send(Event::Progress(self.progress.clone()));
            }
        }
    }

    /// What runs in the background, and how far it is.
    fn quiet_work(&self) -> Vec<Quiet> {
        let snapshot = self.catalog.snapshot();
        let photos = &snapshot.photos;
        let all = photos.len();
        // They go through all photos in their order.
        let until = |last: Option<PhotoId>| match last {
            None => all,
            Some(last) => photos.position(last).map_or(0, |at| at + 1),
        };
        let waiting = self.to_read.len() + self.reading;
        let read = until(self.texts_after).saturating_sub(waiting);
        let unknown = [0; 2];
        [
            (self.searching, Background::Duplicates, unknown),
            (self.checking, Background::Damage, unknown),
            (self.locating, Background::Locations, unknown),
            (self.hashing_raw, Background::RawFiles, unknown),
            (
                self.looking > 0 || self.finding_unseen,
                Background::Faces,
                [until(self.faces_after), all],
            ),
            (self.reading > 0, Background::Texts, [read, all]),
            (
                self.seeing > 0,
                Background::Looks,
                [
                    until(self.looks_after).saturating_sub(self.to_see.len() + self.seeing),
                    all,
                ],
            ),
        ]
        .into_iter()
        .filter(|(running, ..)| *running)
        .map(|(_, what, [done, all])| Quiet { what, done, all })
        .collect()
    }

    /// Gives memory back if the computer has little left.
    fn look_at_memory(&mut self, now: Instant) {
        if self.memory_at.is_some_and(|at| now < at + MEMORY_INTERVAL) {
            return;
        }
        self.memory_at = Some(now);
        let Some(memory) = self.pretended.or_else(stats::memory) else {
            return;
        };
        let level = self.shortage.next(memory);
        if level != self.shortage {
            info!("memory: {level:?}, {} MB left", memory.available >> 20);
            self.shortage = level;
            self.history.set_limit(level.history());
            self.send_history(None);
            self.events.send(Event::Shortage(level));
        }
    }

    /// Has a worker measure, if the debug overlay is shown and it is time.
    fn sample(&mut self, now: Instant) {
        let due = self.watch.as_ref().filter(|w| !w.busy && w.next <= now);
        let Some(sampler) = due.map(|w| w.sampler.clone()) else {
            return;
        };
        let busy = self
            .submit(Work::Sample(sampler), Priority::Visible, 0)
            .is_some();
        if let Some(watch) = &mut self.watch {
            watch.busy = busy;
        }
    }

    /// Adds a folder, or some files directly in it.
    fn add(&mut self, path: PathBuf, names: Option<Vec<String>>, came: Came) {
        let path = self.as_known(path);
        // Every photo would be there twice if a folder around it is known.
        let snapshot = self.catalog.snapshot();
        let around = |f: &&memories_catalog::Folder| {
            f.only.is_none() && f.enabled && path != f.path && path.starts_with(&f.path)
        };
        let known = snapshot.folders.iter().find(around).map(|f| f.id);
        let folder = match (known, names) {
            (Some(folder), _) => Ok(folder),
            (None, None) => self.catalog.add_folder(path).wait(),
            (None, Some(names)) => self.catalog.add_files(path, names).wait(),
        };
        match folder {
            Ok(folder) => {
                self.chosen.insert(folder);
                let batch = self.batch(came);
                self.batches.insert(folder, batch);
                self.scan_at.insert(folder, Instant::now());
                self.absorb_inner_folders();
                self.changed_by_user();
            }
            Err(error) => self.unsaved(error),
        }
    }

    /// Everything of one kind that comes until nothing is on its way is one import, such as
    /// several folders that were dropped together.
    fn batch(&mut self, came: Came) -> Batch {
        if let Some(open) = self.open_batches.iter().find(|open| open.came == came) {
            return *open;
        }
        self.last_batch += 1;
        let batch = Batch {
            number: self.last_batch,
            at: backup::now().unwrap_or(self.today * 24 * 60 * 60),
            came,
        };
        self.open_batches.push(batch);
        batch
    }

    fn batch_of(&mut self, folder: FolderId) -> Batch {
        match self.batches.get(&folder) {
            Some(batch) => *batch,
            None => self.batch(Came::Found),
        }
    }

    /// What comes from now on is another import.
    fn close_batches(&mut self) {
        let coming =
            self.bringing.is_some() || self.planning.is_some() || !self.to_bring.is_empty();
        if self.open_batches.is_empty() || coming || !self.is_settled() || !self.scan_at.is_empty()
        {
            return;
        }
        self.open_batches.clear();
        self.batches.clear();
        let now = backup::now().unwrap_or(self.today * 24 * 60 * 60);
        self.catalog.finish_imports(now);
    }

    /// The same place in the words of a folder that is known, because it can have
    /// several names: through a link, or in other letters on Windows.
    fn as_known(&self, path: PathBuf) -> PathBuf {
        let real = real_path(&path);
        let snapshot = self.catalog.snapshot();
        let around = snapshot.folders.iter().filter(|f| !f.offline);
        let around = around.filter_map(|folder| {
            let rest = real.strip_prefix(real_path(&folder.path)).ok()?;
            Some((rest.components().count(), folder.path.join(rest)))
        });
        let closest = around.min_by_key(|(steps, _)| *steps);
        // Without a separator at the end.
        closest
            .map_or(path, |(_, path)| path)
            .components()
            .collect()
    }

    /// Copies and moves files. One request follows the other, so that all of them
    /// see which names are taken.
    fn schedule_bringing(&mut self) {
        if self.bringing.is_none() && self.planning.is_none() {
            let Some((paths, how, into, request)) = self.to_bring.pop_front() else {
                return;
            };
            let work = Work::Plan(paths, (how, self.preferences.folders), into, request.before);
            let task = Task::new(Priority::Import, work);
            if self.headers.submit(task).is_ok() {
                self.planning = Some(request);
            }
        }
        let Some(bringing) = &mut self.bringing else {
            return;
        };
        while bringing.jobs < PARALLEL_COPIES && !bringing.waiting.is_empty() {
            let count = bringing.waiting.len().min(SHOTS_IN_JOB);
            let shots = bringing.waiting.drain(..count).collect();
            let work = Work::Bring(shots, bringing.how, bringing.into.clone());
            let task = Task::new(Priority::Import, work);
            if self.headers.submit(task).is_err() {
                return;
            }
            bringing.jobs += 1;
        }
        if bringing.jobs > 0 {
            return;
        }
        let Some(done) = self.bringing.take() else {
            return;
        };
        let Asking { id, before } = done.request;
        let again = before.is_some();
        let nothing = done.result == Brought::default();
        // It may have stopped after the last photo and before this.
        if done.how != Bring::Reference
            && (done.result.photos + done.result.known > 0 || again && done.into.is_dir())
        {
            let came = match done.how {
                Bring::Copy | Bring::Camera => Came::Copied,
                _ => Came::Moved,
            };
            self.add(done.into, None, came);
            // The places they came from have changed as well.
            if done.how == Bring::Gather {
                let folders = &self.catalog.snapshot().folders;
                self.emptied = folders.iter().map(|folder| folder.id).collect();
            }
            if done.how.removes() {
                for folder in self.catalog.snapshot().folders.iter() {
                    self.scan_at.insert(folder.id, Instant::now());
                }
            }
        }
        self.unfinished.done(id);
        let news = done.how != Bring::Reference && !(again && nothing);
        if news || done.result.failed > 0 {
            self.events.send(Event::Brought(done.how, done.result));
        }
        if !self.to_bring.is_empty() {
            self.schedule_bringing();
        }
    }

    /// One request after the other, a few photos at a time.
    fn schedule_export(&mut self) {
        while let Some(running) = self.exporting.front_mut() {
            while running.running.len() < PARALLEL_EXPORTS {
                let Some(photo) = running.waiting.pop_front() else {
                    break;
                };
                let work = Work::Export(photo, running.how.clone());
                let task = Task::new(Priority::Import, work);
                if self.headers.submit(task).is_err() {
                    running.waiting.push_front(photo);
                    return;
                }
                running.running.push(photo);
            }
            if !running.running.is_empty() {
                if self.left_told.elapsed() >= LEFT_INTERVAL {
                    let left = running.running.iter().chain(&running.waiting);
                    self.unfinished.left(running.id, left.copied().collect());
                    self.left_told = Instant::now();
                }
                return;
            }
            if let Some(done) = self.exporting.pop_front() {
                self.unfinished.done(done.id);
                let event = Event::Exported(done.how.format, done.result);
                self.events.send(event);
            }
        }
    }

    /// Looks for copies of the same picture.
    fn search(&mut self, priority: Priority) {
        let work = Work::Duplicates(self.catalog.snapshot(), self.search_wide);
        self.searching = self.submit(work, priority, 0).is_some();
        self.search_due = false;
        self.last_search = Some(Instant::now());
    }

    fn start_layout(&mut self) {
        if std::mem::take(&mut self.slots_changed) {
            // They are read again.
            self.slots.clear();
        }
        let snapshot = self.catalog.snapshot();
        let (old, new) = (&self.scene.snapshot.photos.id, &snapshot.photos.id);
        // Rows are only ever appended, except when a folder is removed.
        let appended = match old.last() {
            None => true,
            Some(last) => new.get(old.len() - 1) == Some(last),
        };
        if !appended {
            self.epoch += 1;
        }
        // A field may have gone with its last value.
        let exists = |criterion: &&Criterion| match criterion {
            Criterion::Field(id) => snapshot.fields.field(*id).is_some(),
            _ => true,
        };
        let criteria = self.preferences.criteria.iter().filter(exists);
        let criteria: Vec<Criterion> = criteria.copied().collect();
        let criteria = nest::expanded(&criteria, &snapshot.fields);
        let spacing = self.preferences.spacing;
        let slots = self.slots.get(&layout_name(&criteria)).cloned();
        let places = self.places.get(&work::places_name(&criteria, spacing));
        let shown = self.scene.spacing;
        let other = self.places.get(&work::places_name(&criteria, shown));
        let other = other.filter(|_| shown != spacing && self.scene.criteria == criteria);
        let (places, other) = (places.cloned(), other.map(|other| (other.clone(), shown)));
        let request = Request {
            snapshot,
            criteria,
            spacing,
            epoch: self.epoch,
            max: self.preferences.settings.max_thumb,
            duplicates: self.duplicates.clone(),
            views: self.views.clone(),
            search: self.search_text.clone(),
            today: self.today,
            bursts: self.preferences.bursts,
            last: self.last_arranged.clone(),
            words: self.desk.words(self.gallery.looks()),
        };
        let work = Work::Layout {
            request,
            slots,
            places,
            other,
        };
        if self.submit(work, Priority::Visible, 0).is_some() {
            self.layout_running = true;
            self.layout_needed = false;
            self.last_layout = Some(Instant::now());
        }
    }

    fn submit(&self, work: Work, priority: Priority, rank: u32) -> Option<Ticket> {
        // Everything submitted here is limited well below the capacity, so this
        // fails only while shutting down.
        let task = Task::new(priority, work).rank(rank);
        self.work.submit(task).ok()
    }

    /// Makes a photo's thumbnails unless that is already happening.
    fn make(&mut self, photo: PhotoId, priority: Priority, rank: u32) {
        self.make_with(photo, priority, rank, false);
    }

    fn make_with(&mut self, photo: PhotoId, priority: Priority, rank: u32, cpu_only: bool) {
        let photos = &self.scene.snapshot.photos;
        let Some(row) = photos.position(photo) else {
            return;
        };
        if self.failed.contains(&photo) {
            return;
        }
        if self.making.contains_key(&photo) {
            return;
        }
        let max = self.preferences.settings.max_thumb;
        let work = Work::Thumbnail {
            photo,
            source_key: photos.source_key[row],
            edit: photos.edit(photo),
            max,
            cpu_only,
        };
        self.leave_line(photo);
        if let Some(ticket) = self.submit(work, priority, rank) {
            self.making.insert(photo, Making { ticket, priority });
        }
    }

    /// Moves a photo to the front of the line. Those asked for last come first, and
    /// among them the lower ranks. Nothing is taken out: what the user looked at before
    /// is next.
    fn bump(&mut self, photo: PhotoId, want: &Want) {
        if self.failed.contains(&photo) {
            return;
        }
        if let Some(making) = self.making.get(&photo) {
            // It is handed to the workers already. If it still waits there, it is moved
            // forward among them.
            if making.priority == Priority::Import && making.ticket.withdraw() {
                self.making.remove(&photo);
                self.make(photo, priority(want), want.rank);
            }
            return;
        }
        let place = (Reverse(self.asked), want.near, want.rank);
        if let Some(old) = self.places_in_line.insert(photo, place) {
            self.line.remove(&(old, photo));
        }
        self.line.insert((place, photo));
    }

    fn leave_line(&mut self, photo: PhotoId) {
        if let Some(place) = self.places_in_line.remove(&photo) {
            self.line.remove(&(place, photo));
        }
    }

    /// Hands what the user looks at to the workers, not much more than they can do at
    /// once, so that what is asked for next does not have to wait for it.
    fn make_line(&mut self) {
        let making = self.making.values();
        let mut busy = making.filter(|m| m.priority > Priority::Import).count();
        while let Some(&((_, near, rank), photo)) = self.line.first() {
            // The photo that the user points at does not wait at all.
            if busy > self.import_limit / 2 && rank > 0 {
                break;
            }
            self.leave_line(photo);
            self.ahead.insert(photo);
            let priority = if near {
                Priority::NearViewport
            } else {
                Priority::Visible
            };
            self.make(photo, priority, rank);
            busy += 1;
        }
    }

    fn set_wanted(&mut self, wants: Vec<Want>) {
        self.wanted = wants
            .into_iter()
            .map(|want| ((want.photo, want.source), want))
            .collect();
        self.loading.retain(|key, loading| {
            let keep = self.wanted.contains_key(key);
            if !keep {
                loading.cancel();
            }
            keep
        });
        self.answered.retain(|key| self.wanted.contains_key(key));
        self.asked += 1;
        let wants: Vec<Want> = self.wanted.values().copied().collect();
        wants.into_iter().for_each(|want| self.load(want));
    }

    /// Whether the user changed the photo after its thumbnails were made. They are still good
    /// if there cannot be new ones.
    fn is_outdated(&self, photo: PhotoId) -> bool {
        let photos = &self.scene.snapshot.photos;
        let Some(row) = photos.position(photo) else {
            return false;
        };
        let now = photos.picture_key(row);
        let info = self.reader.info(photo);
        let old = info.is_some_and(|info| info.source_key != now);
        let folder = self.scene.snapshot.folder(photos.folder[row]);
        old && !self.failed.contains(&photo) && folder.is_some_and(|folder| !folder.offline)
    }

    fn load(&mut self, want: Want) {
        let key = (want.photo, want.source);
        if self.loading.contains_key(&key) || self.answered.contains(&key) {
            return;
        }
        let loading = match want.source {
            Source::Thumb(size) => {
                let waiting = self.places_in_line.contains_key(&want.photo);
                if waiting || self.making.contains_key(&want.photo) {
                    self.bump(want.photo, &want);
                    // Loaded when finished.
                    return;
                }
                if self.is_outdated(want.photo) {
                    self.bump(want.photo, &want);
                    return;
                }
                let task = Task::new(priority(&want), (want.photo, size)).rank(want.rank);
                self.reads
                    .submit(task)
                    .ok()
                    .map(|ticket| Loading { ticket, stop: None })
            }
            Source::Original(px) => {
                let stop = Arc::new(AtomicBool::new(false));
                let others = self.scene.versions.get(&want.photo);
                let others = others.map_or(&[][..], |all| &all[1..]);
                let work = Work::Original {
                    photo: want.photo,
                    others: others.to_vec(),
                    px,
                    cancelled: stop.clone(),
                };
                self.submit(work, priority(&want), want.rank)
                    .map(|ticket| Loading {
                        ticket,
                        stop: Some(stop),
                    })
            }
        };
        if let Some(loading) = loading {
            self.loading.insert(key, loading);
        }
    }
}

fn priority(want: &Want) -> Priority {
    if want.near {
        Priority::NearViewport
    } else {
        Priority::Visible
    }
}

/// How many photos are looked at for faces at once.
fn looking(cores: usize, percent: u8) -> usize {
    (cores * usize::from(percent) / 100).max(1)
}
