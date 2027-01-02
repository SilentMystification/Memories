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
use crate::reach::Need;
use crate::reading::{Desk, OpenReader};
use crate::review::{Removal, Step};
use crate::scene::{self, Request, Scene, View};
use crate::search;
use crate::second_disk::SecondDisk;
use crate::stats::{self, Memory, Sampler, Stats};
use crate::things::{self, Facts, Searches};
use crate::tiny::TinyAtlas;
use crate::unfinished::{was_moved, Asked, Entry, Going, Unfinished};
use crate::volumes::ListVolumes;
use crate::work::{
    self, Context, Did, Events, GpuLane, Kept, LastOriginal, Outbox, Planned, Recognition,
    Recognizer, Searched, Slots, Watched, Work,
};
use crate::Forget;
use crate::{
    AboutPhotos, Album, Background, Event, Preferences, Progress, Quiet, Removed, SlidesPlace,
    Source, ViewId, Want, BACKUPS, MAIN_VIEW,
};
use memories_catalog::Unseen;
use memories_catalog::{
    backup, fields, with_clock, Batch, Came, Catalog, Clock, Condition, Error, Fields, FileRecord,
    Source as Origin, Thing, LONGEST_NOTE, NO_DEVICE,
};
use memories_catalog::{Snapshot, PERSON};
use memories_cluster::{layout_name, Criterion, Period, Places, Shape, MOST_CRITERIA};
use memories_core::{FolderId, KnownLens, PhotoId, Priority, Settings, ThumbSize};
use memories_faults::{Fault, Journal};
use memories_ingest::FoundFile;
use memories_log::{debug, error, info, warn, LevelFilter};
use memories_profile::scope;
use memories_scheduler::{Job, Lane, LaneConfig, Scheduler, Task, Ticket};
use memories_thumbdb::{Options, Reader, ThumbDb};
use notify::Watcher as _;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};

mod paused;
pub use paused::{LongTask, Pause};
mod removal;
mod requests;
mod scheduling;
mod settings;
mod sources;
mod trouble;
mod verifying;

/// Files whose metadata is read by one job and stored in one command.
const METADATA_BATCH: usize = 64;
/// Drives answer many small requests at once much faster than one by one. These
/// threads mostly wait, so their number does not depend on the processor. See
/// "Disk access" in docs/architecture.md for the measurements.
const PARALLEL_READS: usize = 16;
/// Jobs that copy or move photos at the same time, and photos in each. Most of the time of a
/// small file is spent on waiting until the drive has it for certain, which a drive does for many
/// at once; see "Disk access" in docs/architecture.md. Drives with moving parts get one file
/// after the other, see `turns.rs`.
pub(crate) const PARALLEL_COPIES: usize = 8;
const SHOTS_IN_JOB: usize = 8;
/// Photos that are exported at the same time. Each needs up to a gigabyte while it is
/// decoded completely.
const PARALLEL_EXPORTS: usize = 2;
/// Between two looks for cameras and memory cards.
const CAMERA_INTERVAL: Duration = Duration::from_secs(3);
/// Between two looks whether missing drives are back.
const DRIVE_INTERVAL: Duration = Duration::from_secs(3);
/// After a look that came to no end, because a drive did not answer.
const STUCK_DRIVES: Duration = Duration::from_secs(60);
/// Longest time until a photo that fails every time is tried again.
const LONGEST_RETRY: Duration = Duration::from_secs(2 * 60);
/// So many of those are looked at together.
const RETRIES: usize = 256;
/// So often a folder is scanned once more because something in it vanished. Windows lists
/// files with some odd names, but never finds them.
const SCANS_AGAIN: u32 = 5;
/// Whether nothing is spread over time to leave the computer to others. For tests.
pub(crate) static HURRY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn soon(usual: Duration) -> Duration {
    match HURRY.load(std::sync::atomic::Ordering::Relaxed) {
        true => (usual / 50).min(Duration::from_millis(60)),
        false => usual,
    }
}
/// A photo whose file could not be read.
struct Gone {
    /// How often it was looked at since.
    tries: u32,
    /// Not tried again before.
    until: Instant,
}

/// Slideshows that begin together.
const MOST_SHOWS: usize = 16;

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
/// Between two looks whether all is done, if a test has asked for that.
const QUESTION_INTERVAL: Duration = Duration::from_millis(2);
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
const UPDATE_FIRST: Duration = Duration::from_secs(3);
const UPDATE_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
const UPDATE_AGAIN: Duration = Duration::from_secs(60 * 60);
/// People are guessed after so many batches of photos with new faces.
const FACES_NEW: usize = 24;
/// The search knows new texts after so many photos.
const TEXTS_NEW: usize = 200;
/// The setting with the version of the search for copies that has looked at all photos, and that
/// of this program. A better one looks at all of them again.
const SEARCHED: &str = "copies_searched";
const SEARCH_VERSION: &str = "2";
/// The setting with what the user has searched for.
const HABITS: &str = "searches";
/// The notices that are not dismissed, as the window wrote them.
const NOTICES: &str = "notices";
/// How fast the user types, as the window wrote it.
const TYPING: &str = "typing";
/// How many files that cannot be shown the user was told about.
const IGNORED: &str = "ignored";

fn seconds_now() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    since.map_or(0, |since| since.as_secs())
}
/// Time between two backups.
const BACKUP_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// For so long it waits for the thumbnails of an import.
const BACKUP_PATIENCE: Duration = Duration::from_secs(60 * 60);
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
    /// The user looks at what can be imported from.
    FindDevices,
    ListFolder(PathBuf),
    TryAgain,
    FindFile(ViewId, String),
    PhotosOf(ViewId, Vec<PathBuf>),
    World,
    Pins(ViewId, Arc<Scene>),
    /// `true` if only identical files may go.
    RemoveDuplicates(Vec<Removal>, bool),
    StopRemoving,
    ShowAllPhotos,
    OpenView(ViewId, View),
    ShapeGrid(ViewId, Shape),
    CloseView(ViewId),
    Locate(PhotoId),
    Stereo(Vec<PhotoId>),
    OpenVideo(PhotoId),
    Files(ViewId, Vec<PhotoId>),
    AsJpeg(ViewId, Vec<PhotoId>),
    Assign(Vec<PhotoId>, String, String),
    AddCategory(String),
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
    /// Recognize everything again, in all photos.
    StartOver,
    StartedOver(Result<(), memories_catalog::Error>),
    SuggestSearches,
    Searched(String),
    ForgetSearches(Forget),
    /// What was seen of them, the photos that can be read again, and the paused tasks that can
    /// go on, with where their places were and are.
    DrivesSeen(Seen, Vec<PhotoId>, Vec<(u32, Vec<(PathBuf, PathBuf)>)>),
    /// The look for them has come to no end.
    DrivesStuck,
    /// A folder can be read again. What is in it is still looked through.
    FolderBack,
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
    /// The user has confirmed it.
    RestoreTimes,
    /// The user has confirmed it. `None` for all photos; `true` also adds to files of others.
    WriteSideFiles(Option<Vec<PhotoId>>, bool),
    /// The user has confirmed it.
    UndoSideFiles,
    /// Checks it, or copies these files there.
    SecondDisk(PathBuf, Option<Arc<Vec<crate::Alone>>>),
    StopSecondDisk,
    /// Or stop it.
    CleanUp(bool),
    BestShot(Vec<PhotoId>),
    /// Pictures and videos in a folder that cannot be shown, by their type.
    Ignored(FolderId, BTreeMap<String, usize>),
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
    EmblemValue(u32, u8),
    SetTrip(u32, Option<memories_catalog::Trip>),
    /// Puts photos into the trip with this name.
    AddToTrip(Vec<PhotoId>, String),
    /// The clock of a device goes so many seconds later during a trip.
    TripClock(u32, u32, i64),
    RemoveValue(u32),
    /// A group, and the name of the one that it goes into.
    Nest(u32, Option<String>),
    LookOutside(PathBuf),
    WatchSpace(PathBuf),
    /// Disks with little space left.
    SpaceFound(Vec<LowSpace>),
    /// Something about the library itself has failed.
    Fault(Fault),
    /// Whether the disk of the library has space again.
    Room(bool),
    /// The check has found nothing wrong.
    LibraryGood,
    PretendFull(bool),
    /// See [`crate::Engine::set_behind`].
    Behind(bool),
    /// Its thumbnails could not be stored, and not because of the photo.
    ThumbWaits(PhotoId),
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
    KeepTyping(String),
    /// `true` to undo, `false` to do it again.
    Step(bool),
    Want(Vec<Want>),
    WatchStats(bool),
    SaveProfile,
    TakeBack(Arc<Scene>),
    /// For tests: as if the computer had this much from now on.
    PretendMemory(Memory),
    /// For tests, see [`crate::Engine::tell_when_done`].
    TellWhenDone(u64),
    /// For tests, see [`crate::Engine::pretend_held`].
    PretendHeld(bool),
    /// For tests: reads all photos again now.
    VerifyNow,
    /// Up to this photo, or all. `true` if something is damaged.
    Verified(Option<PhotoId>, bool),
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
    Planned(Planned),
    /// On which disks the places of this unfinished work are.
    DisksFound(u32, Vec<Need>),
    /// Some of it is done, and where the photos are now. Then what is away, so that the rest
    /// has to wait.
    /// The files of new photos, those of photos that were there, and those of
    /// photos that failed, which can have been copied already.
    Brought(Brought, [Vec<PathBuf>; 3], Vec<Need>),
    /// One photo is written, or why not. If something is away, it is written later.
    Exported(PhotoId, Result<(), String>, Vec<Need>),
    /// How one of the tasks of `work/writing.rs` went, what is left of it, and what is away.
    Written(u32, Did, Option<Asked>, Vec<Need>),
    /// Goes on with a paused task, which the user has confirmed.
    GoOn(u32),
    /// The user does not want the rest of a paused task.
    DropPaused(u32),
    /// Photos left to make JPEG files of, and all of them.
    Converting([usize; 2]),
    /// Which duplicates go, and why others stay.
    RemovalPlanned(Vec<Step>, Vec<String>),
    /// What was moved to the recycle bin for one of them.
    /// `true` if its disk is away, so that it is for later.
    Removed(usize, Moved, bool),
    /// No more follow. With the reason if that was not the last one, and what is away.
    RemovalDone(Option<String>, Vec<Need>),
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
    /// The last photo that was asked, or `None` if there are no more.
    CreatedRead(Option<PhotoId>),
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
    /// Files of this folder were there, and are not any more.
    LookAgainAt(FolderId),
    /// The file of a photo itself was read.
    FileRead(PhotoId),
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
    places: Vec<PathBuf>,
    /// Files that come from a phone after these.
    rest: usize,
    /// What has left, so that the rest waits.
    away: Vec<Need>,
    request: Asking,
}

/// In the list of unfinished work, and the process that has begun it, if that was an
/// earlier one.
#[derive(Clone, Default)]
struct Asking {
    id: u32,
    before: Option<u32>,
    /// What was asked for. A phone comes in batches, each planned anew.
    paths: Vec<PathBuf>,
    /// The batches before this one, and how many photos there are in all, or 0.
    so_far: Brought,
    places: Vec<PathBuf>,
    all: usize,
    /// What was there already before a pause. It is found again, but counts once.
    seen: HashSet<PathBuf>,
    /// Copied, but their photo failed after that. They are found again as well, and were not
    /// counted yet.
    half: HashSet<PathBuf>,
    /// Photos that were left at the last pause, or 0.
    left: usize,
    /// How often in a row a phone has not answered.
    stuck: usize,
}

/// A phone that hangs more often in a row is not asked again, because each time costs a thread.
const MOST_STUCK: usize = 3;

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
    /// These wait for a disk that is away.
    rest: VecDeque<PhotoId>,
    away: Vec<Need>,
    all: usize,
    result: Exported,
    about: AboutPhotos,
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
    /// Only identical files may go.
    identical: bool,
    /// These wait for a disk that is away.
    rest: Vec<Step>,
    away: Vec<Need>,
    result: Removed,
    about: AboutPhotos,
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
    /// Jobs of [`Self::work`] submit to these two.
    gpus: Lane<work::GpuJob>,
    store: Lane<work::Store>,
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
    /// How large photos are in the grid of each window.
    shapes: HashMap<ViewId, Shape>,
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
    ignored: HashMap<FolderId, BTreeMap<String, usize>>,
    /// Folders that the user has just added. They are what is at their path now,
    /// whichever disk that is.
    chosen: HashSet<FolderId>,
    /// Folders to scan at a given time.
    scan_at: HashMap<FolderId, Instant>,
    /// RAW files of photos after this one may need a hash. Done when idle.
    raw_pass: Pass,
    history: History,
    /// Only what these words find is shown.
    search_text: String,
    /// The same for photos of which the location was never looked for.
    locations_pass: Pass,
    creations_pass: Pass,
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
    writing: Vec<paused::Writing>,
    /// Large tasks that wait for a disk, or for the user.
    paused: Vec<paused::Paused>,
    /// Ends what is done with a second disk.
    second_disk: Arc<AtomicBool>,
    cleanup: Arc<AtomicBool>,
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
    faces_pass: Pass,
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
    looks_pass: Pass,
    to_see: VecDeque<Unseen>,
    seeing: usize,
    seen_new: usize,
    fetching_look: Option<Arc<AtomicBool>>,
    /// The model that reads is ready, and the user wants it to be used.
    texts_open: bool,
    opening_texts: bool,
    /// The user has changed that since it began.
    texts_wish: bool,
    /// Photos up to this one are in `to_read`, or were read. `None` if there are no more.
    texts_pass: Pass,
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
    /// Who waits until everything is done, and whether a look for cameras and one for drives
    /// have to begin first.
    questions: Vec<u64>,
    /// See [`Command::PretendHeld`].
    held: bool,
    /// Nothing is there to be copied into a backup.
    in_memory: bool,
    looks_due: [bool; 2],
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
    troubles: trouble::Troubles,
    journal: Arc<Journal>,
    /// The last look at the memory.
    memory_at: Option<Instant>,
    pretended: Option<Memory>,
    backing_up: bool,
    /// The user asked for one while another was made. That may go to another folder.
    backup_asked: bool,
    failed: HashSet<PhotoId>,
    /// Photos that got another file while a thumbnail was made from the old one.
    again: HashSet<PhotoId>,

    /// Files that need a look for damage. Done when idle.
    to_check: VecDeque<PhotoId>,
    checking: bool,
    verifying: verifying::Verifying,
    /// Photos not to be checked, and not to be looked for, a second time before
    /// the next full scan.
    checked: HashSet<PhotoId>,
    gone: HashMap<PhotoId, Gone>,
    /// How often folders were scanned once more because something in them vanished.
    scanned_again: HashMap<FolderId, u32>,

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
    /// One that is only in memory, instead of the files in the folder.
    pub library: Option<(Arc<Catalog>, ThumbDb)>,
}

impl Outside {
    /// For tests: nothing that is connected to this computer.
    pub fn pretended() -> Self {
        Self {
            album: None,
            volumes: crate::volumes::of_this_computer(),
            removable: Arc::new(Vec::new),
            phones: memories_phone::none(),
            watch: false,
            bin: crate::prune::of_this_computer(),
            faces: crate::people::real_models(),
            reader: crate::reading::real_reader(),
            looker: crate::looking::real_looker(),
            library: None,
        }
    }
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
    let in_memory = outside.library.is_some();
    let opened = outside.library.map_or_else(|| open(&data_dir), Ok);
    events.send(Event::Backups(
        backup::backups(&data_dir.join(BACKUPS)),
        false,
    ));
    let (catalog, db) = match opened {
        Ok(opened) => opened,
        Err(Unopened::Fatal(message)) => return events.send(Event::Fatal(message)),
        Err(Unopened::Damaged(why)) => {
            error!("the library is damaged: {why}");
            let way = backup::way_back(&data_dir, &data_dir.join(BACKUPS));
            return events.send(Event::LibraryDamaged(way));
        }
    };
    let (journal, past) = match in_memory {
        true => (Journal::none(), Default::default()),
        false => Journal::open(&data_dir, &this_build()),
    };
    let told = events.clone();
    journal.tell(move |file| told.send(Event::DecoderCrashed(file)));
    let _open = Open::new(&journal);
    let reader = db.reader();
    let preferences = settings::load(&catalog);
    let notices = catalog.setting(NOTICES).ok().flatten();
    events.send(Event::KeptNotices(notices.unwrap_or_default()));
    let typing = catalog.setting(TYPING).ok().flatten();
    events.send(Event::KeptTyping(typing.unwrap_or_default()));
    let [jpeg, beside] = crate::write_times::kept(&data_dir);
    events.send(Event::OldDates { jpeg, beside });
    events.send(Event::SideFilesKept(crate::side_files::kept(&data_dir)));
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
    let searched = catalog.setting(SEARCHED).ok().flatten();
    let search_due = !snapshot.photos.is_empty() && searched.as_deref() != Some(SEARCH_VERSION);
    drop(snapshot);
    let recovery = db.recovery();
    if recovery != Default::default() {
        warn!("thumbnails were repaired: {recovery:?}");
    }
    events.send(Event::Preferences(Box::new(preferences.clone())));
    if !in_memory {
        FirstLook::keep(&data_dir, &preferences);
    }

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
        let config = LaneConfig::new("store", 1, cores * 2).batches(64, u64::MAX);
        let answers = own.clone();
        let fallback = move |store: &work::Store| {
            let photo = store.photo();
            let failed = Command::ThumbFailed(photo);
            failing::of_photo("store a thumbnail", photo, &answers, failed)
        };
        let handler = move |jobs| work::store(&db, &catalog, jobs, &commands);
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
    let out = Arc::new(Outbox {
        commands: Mutex::new(commands),
        events: Mutex::new(events.clone()),
    });
    let recognizer = Recognizer {
        library: data_dir.clone(),
        catalog: catalog.clone(),
        hands: hands.clone(),
        desk: desk.clone(),
        open_reader: outside.reader,
        gallery: gallery.clone(),
        open_looker: outside.looker,
        open_faces: outside.faces,
        eyes: Mutex::new(None),
        out: out.clone(),
    };
    let context = Arc::new(Context {
        recognizer,
        blurred: Default::default(),
        journal: journal.clone(),
        out,
        library: data_dir.clone(),
        last_original: last_original.clone(),
        hands: hands.clone(),
        gpus: gpus.clone(),
        catalog: catalog.clone(),
        reader: reader.clone(),
        store: store.clone(),
        watcher: watcher.clone(),
        max_original,
        album: outside.album,
        volumes: outside.volumes,
        removable: outside.removable,
        phones: outside.phones,
        listed: Default::default(),
        bin: outside.bin,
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
        gpus,
        store,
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
        shapes: HashMap::new(),
        searching: false,
        show_found: false,
        consolidating: None,
        emptied: Vec::new(),
        search_due,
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
        ignored: HashMap::new(),
        chosen: HashSet::new(),
        scan_at: HashMap::new(),
        raw_pass: Pass::default(),
        history: History::with_limit(Shortage::None.history()),
        search_text: String::new(),
        locations_pass: Pass::default(),
        creations_pass: Pass::from_the_start(),
        files: VecDeque::new(),
        file_jobs: 0,
        files_in_jobs: 0,
        bringing: None,
        to_bring: VecDeque::new(),
        exporting: VecDeque::new(),
        converting: [0; 2],
        planning: None,
        removing: None,
        writing: Vec::new(),
        paused: Vec::new(),
        second_disk: Default::default(),
        cleanup: Default::default(),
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
        verifying: Default::default(),
        checked: HashSet::new(),
        gone: HashMap::new(),
        scanned_again: HashMap::new(),
        wanted: HashMap::new(),
        loading: HashMap::new(),
        answered: HashSet::new(),
        watch: None,
        last_original,
        shortage: Shortage::None,
        troubles: Default::default(),
        journal,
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
        faces_pass: Pass::from_the_start(),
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
        looks_pass: Pass::from_the_start(),
        to_see: VecDeque::new(),
        seeing: 0,
        seen_new: 0,
        fetching_look: None,
        texts_open: false,
        opening_texts: false,
        texts_wish: false,
        texts_pass: Pass::from_the_start(),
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
        questions: Vec::new(),
        held: false,
        in_memory,
        looks_due: [false; 2],
        drives_at: Instant::now(),
        looking_for_drives: false,
        drives: Seen::new(),
        space_at: Instant::now(),
        looking_at_space: false,
        low: Vec::new(),
        backing_up: false,
        backup_asked: false,
        progress: Progress::default(),
        reported: Progress::default(),
        last_report: Instant::now(),
    }
    .run(&inbox, past);
    // Workers stop here. The catalog finishes its writes when dropped.
    drop(scheduler);
    info!("library closed");
}

/// Why there is no library.
enum Unopened {
    Fatal(String),
    Damaged(String),
}

impl From<Error> for Unopened {
    fn from(error: Error) -> Self {
        match error {
            Error::Damaged(why) => Self::Damaged(why),
            error => Self::Fatal(error.to_string()),
        }
    }
}

/// Changes with each version and each build.
fn this_build() -> String {
    let file = std::env::current_exe().and_then(std::fs::metadata);
    let made = file.and_then(|about| about.modified()).ok();
    let made = made.and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok());
    let made = made.unwrap_or_default().as_secs();
    format!("{} {made}", env!("CARGO_PKG_VERSION"))
}

/// The libraries that are open.
static OPEN: Mutex<Vec<Weak<Journal>>> = Mutex::new(Vec::new());

/// Closes the journal when everything else has ended.
struct Open(Arc<Journal>);

impl Open {
    fn new(journal: &Arc<Journal>) -> Self {
        let mut all = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
        all.retain(|other| other.strong_count() > 0);
        all.push(Arc::downgrade(journal));
        Self(journal.clone())
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        self.0.close();
    }
}

pub(crate) fn end_in_order() {
    let all = OPEN.lock().unwrap_or_else(PoisonError::into_inner);
    let all = all.iter().filter_map(Weak::upgrade);
    all.for_each(|journal| journal.close());
}

fn open(data_dir: &Path) -> Result<(Arc<Catalog>, ThumbDb), Unopened> {
    std::fs::create_dir_all(data_dir).map_err(|error| {
        Unopened::Fatal(format!("Cannot create {}: {error}", data_dir.display()))
    })?;
    // The thumbnail database is locked first, so a second instance of the app
    // stops before it touches the catalog.
    let db = ThumbDb::open(&data_dir.join("thumbs"), Options::default())
        .map_err(|error| Unopened::Fatal(error.to_string()))?;
    if crate::turns::has_moving_parts(data_dir) {
        info!("the library is on a hard disk");
        db.reader().on_hard_disk();
    }
    crate::erase::finish(data_dir);
    let path = data_dir.join(backup::CATALOG);
    // There are only backups of libraries with photos, so this one has lost its contents. A new
    // one in its place would look as if the user had never had any.
    if backup::is_empty(&path) && !backup::backups(&data_dir.join(BACKUPS)).is_empty() {
        return Err(Unopened::Damaged("the file is empty".into()));
    }
    if path.exists() && (1..Catalog::FORMAT).contains(&backup::format(&path).unwrap_or(0)) {
        let folder = data_dir.join(BACKUPS);
        match backup::back_up(&path, &folder, backup::Reason::Upgrade) {
            Ok(made) => info!("backup before the upgrade: {}", made.display()),
            Err(error @ Error::Damaged(_)) => return Err(error.into()),
            Err(error) => {
                let text = format!("No backup before the upgrade is possible: {error}");
                return Err(Unopened::Fatal(text));
            }
        }
        backup::tidy(&folder, backup::begun(&path));
    }
    let catalog = Catalog::open(&path)?;
    Ok((Arc::new(catalog), db))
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

/// The first thing that is different.
fn name_of_change(old: &Preferences, new: &Preferences) -> &'static str {
    if old.criteria != new.criteria {
        "Grouping"
    } else if old.spacing != new.spacing {
        "Photo Density"
    } else if old.grid != new.grid {
        "Grid or cloud"
    } else if old.calendar != new.calendar {
        "Calendar"
    } else if old.group_colors != new.group_colors {
        "Colors of labels or groups"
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

/// Goes through all photos in the order of their numbers, a part at a time.
#[derive(Default)]
struct Pass {
    /// All up to this one are done. `None` if there are no more.
    after: Option<PhotoId>,
    /// A part is being done.
    running: bool,
    /// There are new photos since that part began, which it may not have seen.
    again: bool,
}

impl Pass {
    fn from_the_start() -> Self {
        Self {
            after: Some(PhotoId(0)),
            ..Self::default()
        }
    }

    /// What was done already is found to be done, and left out.
    fn restart(&mut self) {
        self.after = Some(PhotoId(0));
        self.again = self.running;
    }

    /// A part is done, and goes on after `last`. `false` if all begins again instead.
    fn ended(&mut self, last: Option<PhotoId>) -> bool {
        self.running = false;
        let counts = !std::mem::take(&mut self.again);
        if counts {
            self.after = last;
        }
        counts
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
    fn run(mut self, inbox: &Receiver<Command>, past: memories_faults::Past) {
        self.begin_after(past);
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
            let quiet = self.is_quiet();
            self.schedule();
            // Nothing ran before, and nothing has begun now. What ran has sent its results
            // before, so nothing in the inbox means that all is done.
            let quiet = quiet && self.is_quiet();
            let command = match self.next_deadline() {
                _ if quiet => inbox.recv_timeout(Duration::ZERO),
                // Nobody tells when the last job has ended.
                _ if !self.questions.is_empty() => inbox.recv_timeout(QUESTION_INTERVAL),
                None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(at) => inbox.recv_timeout(at.saturating_duration_since(Instant::now())),
            };
            match command {
                Ok(Command::Quit) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(command) => self.try_to_handle(command),
                Err(RecvTimeoutError::Timeout) if quiet => {
                    let answers = std::mem::take(&mut self.questions).into_iter();
                    answers.for_each(|number| self.events.send(Event::Done(number)));
                }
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

    /// Somebody waits for that, and nothing runs or has to be told.
    fn is_quiet(&self) -> bool {
        let looks = [self.may_find_cameras(), self.misses_drives()];
        // What may not begin is not waited for.
        let waits = self.troubles.hold();
        !self.questions.is_empty()
            && (waits || !(self.looks_due[0] && looks[0] || self.looks_due[1] && looks[1]))
            && (waits || self.held || !(self.search_due || self.hashes_new))
            && !(self.layout_needed || self.layout_running || self.tiny_changed)
            && self.progress == self.reported
            // A change that the system told of waits a little for more of them.
            && (waits || self.scan_at.is_empty())
            && (self.held || self.work.is_idle())
            && self.headers.is_idle()
            && self.reads.is_idle()
            && self.gpus.is_idle()
            && self.store.is_idle()
    }

    /// An error in one command must not end all others, or the program would still be there,
    /// but do nothing any more.
    fn try_to_handle(&mut self, command: Command) {
        if memories_faults::catch("a command", || self.handle(command)).is_err() {
            self.problem("Something in Memories failed. Other tasks continue.");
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
            rest: VecDeque::new(),
            away: Vec::new(),
            about: AboutPhotos::default(),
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
        let away = || snapshot.folders.iter().any(|f| f.offline);
        let photos = !phone && (!self.gone.is_empty() || away());
        !self.looking_for_drives && (photos || self.waits_for_disks())
    }

    fn cameras_found(&mut self, found: Vec<(Camera, Option<usize>)>) {
        let there = |id: &String| found.iter().any(|(camera, _)| camera.id == *id);
        for gone in self.cameras.iter().filter(|id| !there(id)) {
            self.events.send(Event::CameraGone(gone.clone()));
        }
        self.cameras = found.iter().map(|(camera, _)| camera.id.clone()).collect();
        for (camera, count) in found {
            if self.is_coming(&camera.folders) {
                // Its photos were asked for already, and go on by themselves.
                continue;
            }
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
        let mut deadlines: Vec<Instant> = Vec::new();
        if self.layout_needed && !self.layout_running {
            deadlines.extend(self.last_layout.map(|at| at + soon(LAYOUT_INTERVAL)));
        }
        if self.search_due && !self.searching {
            deadlines.extend(self.last_search.map(|at| at + soon(SEARCH_INTERVAL)));
        }
        if self.tiny_changed || self.progress != self.reported {
            deadlines.push(self.last_report + soon(REPORT_INTERVAL));
        }
        if self.is_counting() {
            deadlines.push(self.count_at);
        }
        deadlines.extend(self.memory_at.map(|at| at + MEMORY_REST));
        let watch = self.watch.as_ref().filter(|w| !w.busy);
        deadlines.extend(watch.map(|watch| watch.next));
        if self.troubles.hold() {
            // Nothing else begins.
            deadlines.extend(self.troubles.deadline());
            return deadlines.into_iter().min();
        }
        deadlines.extend(self.scan_at.values());
        deadlines.extend(self.troubles.check_at().filter(|_| self.is_settled()));
        if !self.sources.is_empty() && !self.reading_sources && self.is_settled() {
            deadlines.push(self.look_at);
        }
        deadlines.extend(self.next_backup());
        deadlines.extend(self.next_verifying());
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
                | Command::AddCategory(..)
                | Command::Unassign(..)
                | Command::Clear(..)
                | Command::Tag(..)
                | Command::Untag(..)
                | Command::SaveSearch(..)
                | Command::RenameValue(..)
                | Command::ChangeMerges(..)
                | Command::ColorValue(..)
                | Command::EmblemValue(..)
                | Command::SetTrip(..)
                | Command::AddToTrip(..)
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
            Command::AddCategory(name) => format!("Category {name}"),
            Command::Assign(photos, _, value) => format!("{value} for {}", count(photos)),
            Command::Unassign(photos, value) => {
                format!("{} taken from {}", known(value), count(photos))
            }
            Command::Clear(photos, field) => {
                let name = fields.field(*field).map_or("Value", |f| f.shown());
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
            Command::EmblemValue(value, _) => format!("Emblem of {}", known(value)),
            Command::AddToTrip(photos, name) if photos.is_empty() => format!("Trip {name}"),
            Command::AddToTrip(photos, name) => format!("{name} for {}", count(photos)),
            Command::SetTrip(value, _) => format!("Trip {}", known(value)),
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
        let those = |fits: &dyn Fn(&Result<KnownLens, NoLens>) -> bool| -> Vec<PhotoId> {
            let found = found.iter().filter(|(_, known)| fits(known));
            found.map(|(photo, _)| *photo).collect()
        };
        let corrected = those(&|known| known.is_ok());
        let unknown = those(&|known| *known == Err(NoLens::Unknown));
        let already = those(&|known| *known == Err(NoLens::Already));
        let news = Event::LensesCorrected {
            corrected: corrected.len(),
            unknown: unknown.len(),
            already: already.len(),
        };
        let others = if unknown.is_empty() { already } else { unknown };
        self.tell_about(news, corrected, others);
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
                Telling::Place(_) => "Place",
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
        let _ = self.submit(
            Work::Recognition(Recognition::OpenFaces(wanted)),
            Priority::Visible,
            0,
        );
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
            Work::Recognition(Recognition::OpenTexts(self.preferences.texts)),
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
        let _ = self.submit(
            Work::Recognition(Recognition::OpenLooks(wanted)),
            Priority::Visible,
            0,
        );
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
        self.send_history();
    }

    /// Tells what can be undone now.
    fn send_history(&self) {
        let [undo, redo] = self.history.names();
        let done = None;
        self.events.send(Event::History { undo, redo, done });
    }

    /// News with the photos that it is about.
    fn tell_about(&self, news: Event, done: Vec<PhotoId>, failed: Vec<PhotoId>) {
        let about = AboutPhotos {
            done,
            failed,
            files: Vec::new(),
        };
        self.events.send(Event::About(Box::new(news), about));
    }

    /// The same for files that may not be in the library yet.
    fn tell_about_files(&self, news: Event, files: Vec<PathBuf>) {
        let about = AboutPhotos {
            files,
            ..Default::default()
        };
        self.events.send(Event::About(Box::new(news), about));
    }

    /// Tells about files that cannot be shown, once for all folders, and again only if there
    /// are more.
    fn tell_ignored(&mut self) {
        let snapshot = self.catalog.snapshot();
        self.ignored
            .retain(|folder, _| snapshot.folder(*folder).is_some());
        let mut all: BTreeMap<String, usize> = BTreeMap::new();
        for (kind, count) in self.ignored.values().flatten() {
            *all.entry(kind.clone()).or_default() += count;
        }
        let count: usize = all.values().sum();
        let told = self.catalog.setting(IGNORED).ok().flatten();
        let told = told.and_then(|told| told.parse().ok()).unwrap_or(0);
        if count > told {
            let _ = self.catalog.save_setting(IGNORED.into(), count.to_string());
        }
        self.events.send(Event::Ignored(all, count > told));
    }

    /// Takes the last action back, or does it again.
    fn step(&mut self, undo: bool) {
        let Some(action) = self.history.next(undo).cloned() else {
            return;
        };
        let side = !undo as usize;
        let photos = action.change.photos();
        let result = match action.change {
            Change::Fields(before, after) => {
                self.people_due = true;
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
                let new = new.with_last_used_of(&self.preferences);
                self.events.send(Event::Preferences(Box::new(new.clone())));
                self.set_preferences(new);
                Ok(())
            }
        };
        let done = match result {
            Ok(()) => {
                let what = if undo { "Undo" } else { "Redo" };
                Some(format!("{what}: {}", action.name))
            }
            // The folder may be gone. The rest can still be undone.
            Err(_) => None,
        };
        self.history.moved(undo);
        let [undo, redo] = self.history.names();
        let news = Event::History { undo, redo, done };
        self.tell_about(news, photos, Vec::new());
        self.changed_by_user();
    }

    fn set_preferences(&mut self, new: Preferences) {
        let old = std::mem::replace(&mut self.preferences, new);
        let now = &self.preferences;
        let faces = (old.people, &old.face_model) != (now.people, &now.face_model);
        let texts = old.texts != now.texts;
        let looks = (old.looks, &old.look_model) != (now.looks, &now.look_model);
        let cards = old.spared_gpus != now.spared_gpus;
        let documents = old.documents != now.documents;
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
        for (name, value) in settings::written(new) {
            // Not waited for. A lost preference is not worth a message.
            self.catalog.save_setting(name.into(), value);
        }
        if !self.in_memory {
            FirstLook::keep(&self.data, new);
        }
        let changed = old.criteria != new.criteria
            || old.spacing != new.spacing
            || old.grid != new.grid
            || old.calendar != new.calendar
            || old.bursts != new.bursts
            || old.live != new.live
            || old.settings.max_thumb != new.settings.max_thumb;
        if changed {
            self.changed_by_user();
        }
        if documents {
            self.rescan();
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
        // Nor has a grid anything to remember.
        let (places, new) = if same || scene.layout.is_grid() {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Photos can arrive while a part is being done that began before.
    #[test]
    fn a_pass_begins_again_for_new_photos() {
        let mut pass = Pass::from_the_start();
        pass.running = true;
        pass.restart();
        assert!(!pass.ended(None), "it has not seen the new ones");
        assert_eq!((pass.after, pass.running), (Some(PhotoId(0)), false));
        pass.running = true;
        assert!(pass.ended(Some(PhotoId(7))));
        assert_eq!(pass.after, Some(PhotoId(7)));
        // While nothing runs, it only begins at the start.
        pass.restart();
        pass.running = true;
        assert!(pass.ended(None) && pass.after.is_none());
    }
}
