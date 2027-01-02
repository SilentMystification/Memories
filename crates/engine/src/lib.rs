//! Everything the app does, without a user interface.
//!
//! [`Engine`] methods only send a message, and [`Engine::poll`] never waits, so
//! all of them are safe on the UI thread. One coordinator thread owns the state
//! and gives the work to a [`memories_scheduler::Scheduler`].

#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod album;
mod best_shot;
mod brackets;
mod bring;
mod cameras;
mod cleanup;
mod clock;
mod coordinator;
mod disk;
mod drives;
mod duplicates;
mod edits;
mod erase;
mod export;
mod failing;
mod first_look;
mod gather;
mod gpu_import;
mod grouped;
mod habits;
mod heic;
mod history;
mod lenses;
mod lightroom;
mod live;
mod looking;
mod memory;
mod merged;
mod near;
mod nest;
mod numbers;
mod onthisday;
mod overview;
mod people;
mod phones;
mod pins;
mod possible;
mod prune;
mod reach;
mod reading;
mod review;
mod scene;
mod search;
mod second_disk;
mod side_files;
mod stats;
mod stereo;
mod story;
mod things;
mod timeline;
mod tiny;
mod travel;
mod turns;
mod unfinished;
mod video;
mod volumes;
mod whole;
mod work;
mod write_times;

/// The format of catalogs that this version writes.
pub const CATALOG_FORMAT: i64 = memories_catalog::Catalog::FORMAT;

pub use album::{Album, AlbumPhoto};
pub use best_shot::BestShot;
pub use bring::{Bring, Brought, ImportFolders};
pub use cameras::{Camera, CameraRule};
pub use cleanup::{Cleanup, Spare, LARGE_VIDEO};
pub use clock::{parse_time, shift_text, time_text};
pub use coordinator::{LongTask, Pause};
pub use drives::Search as OriginalSearch;
pub use duplicates::DuplicateSet;
pub use edits::EditChange;
pub use erase::{erase_faces, EraseFaces};
pub use export::{ExportChoices, ExportFormat, Exported};
pub use failing::{is_failure, ENCOUNTERED};
pub use first_look::FirstLook;
pub use gather::{LowSpace, Spread};
pub use gpu_import::GpuImport;
pub use grouped::{slot as group_slot, Grouped, OWN_COLORS};
pub use lenses::{names as lens_names, NoLens};
pub use lightroom::Lightroom;
pub use looking::{Looks, OpenLooker};
pub use memories_catalog::TextLine;
pub use memories_catalog::{
    fields, Came, Clock, Column, Columns, Field, Fields, Finest, Folder, Import, Kind, Snapshot,
    Step, Thing, Trip, Union, Value, NO_DATE,
};
pub use memories_catalog::{Face, FaceTold, People, LONGEST_NOTE, NO_DEVICE};
pub use memories_cluster::{
    calendar, liveliness, tilt, year, Block, Calendar, Cell, CellKind, Criterion, Group, Layout,
    Level, Period, Placed, Shape, DRIFT, GROUP_DRIFT, MAX_LEVELS, MOST_CRITERIA, NO_KEY, ROCKING,
    TILT,
};
pub use memories_codec::{image::Rgba, stereo::Depth};
pub use memories_core::{
    unturned, Edit, Flip, FolderId, KnownLens, Lens, Light, PhotoId, PhotoSource, Settings, Shot,
    ThumbSize,
};
pub use memories_faces::who::Guesses;
pub use memories_faces::{model as face_model, Model as FaceModel, MODELS as FACE_MODELS};
pub use memories_gpu::Card;
/// Whether a file is one of a kind that is shown, by its name.
pub use memories_ingest::{is_photo, is_video};
pub use memories_lenses::CREDIT as LENSES_CREDIT;
pub use memories_lightroom::is_catalog as is_lightroom_catalog;
pub use memories_looking::{Looker, Model as LookModel, MODELS as LOOK_MODELS};
pub use memories_online::update::{self, Release, Track};
pub use memories_phone::{Item as PhoneItem, Phone, Phones};
pub use memories_places::map as world;
pub use memories_places::CREDIT as PLACES_CREDIT;
pub use memories_thumbdb::Thumb;
pub use memories_video::{
    draw_with as draw_videos_with, Ask as VideoAsk, Card as VideoCard, Carry as VideoCarry,
    Frame as VideoFrame, Next as VideoNext, OnCard as VideoOnCard, Picture as VideoPicture,
    Player as VideoPlayer, State as VideoState,
};
pub use memory::Shortage;
pub use near::{Near, CROWDED};
pub use nest::{around as groups_around, path as group_path};
pub use numbers::Numbers;
pub use overview::{next_import, overview, Batch as ImportGroup, Telling};
pub use people::{AboutFaces, FaceModelNews, OpenFaces, PeopleGuess, PEOPLE_FIELD};
pub use pins::{Part as MapPart, Pin, Pins};
pub use possible::Compared;
pub use prune::CAN_REMOVE;
#[doc(hidden)]
pub use prune::{Bin, OpenBin, Refusal};
pub use reading::{OpenReader, Page, TextModelNews, Words};
pub use review::{Picture, RawCopy, Removal, Review, Version};
pub use scene::import_label;
pub use scene::{BasePhoto, Changed, Mark, Scene, Trouble, View};
pub use search::Example;
pub use second_disk::{Alone, Checked, Copied, SecondDisk};
pub use side_files::{SideFiles, SideFilesUndone};
pub use story::{story, Stop};
pub use write_times::{TimesRestored, TimesWritten};

/// Which of the searches to forget: those of this long, up to now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Forget {
    /// Since the program started.
    Session,
    Hour,
    Day,
    Month,
    Year,
    All,
}
pub use search::{complete as complete_search, filters as search_filters, Hint, IS as SEARCH_IS};
pub use stats::{GpuLoad, Memory, Stats, Transfer};
pub use stereo::Stereo;
pub use things::{PlaceKeys, Searches, Spot, Spots};
pub use timeline::{month_of, month_start, Timeline};
pub use tiny::{TinyLines, TINY_LINE, TINY_LINE_BYTES};
pub use travel::{
    find_towns, place_name, AboutTrip, TripClue, TripConflict, TripDevice, TripPart, TripPlace,
};
pub use video::Opened;

pub use memories_catalog::backup::{Backup, Reason, WayBack};

/// What is known about a new version of the program.
#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    /// There is none. Only told if the user has asked.
    Latest,
    /// The same, and there are no alpha builds now, which the user would like.
    NoAlphas,
    Found(Release),
    /// How much of it is there, from 0 to 1.
    Loading(f32),
    /// It runs from the next start on. On Android the system has to install it now.
    Ready(String),
    Stopped,
    /// Why it was not possible. Everything is as it was.
    Failed(String),
}

/// Folder for backups, inside that of the library.
pub const BACKUPS: &str = "backups";

/// Goes back to a backup. The library must not be open, and nobody may wait for this in
/// the user interface. The present state is backed up first.
pub fn restore_backup(library: &Path, backup: &Path) -> Result<(), String> {
    // Nobody may have the files open while they are replaced, such as another window of the
    // program, or a job that hangs.
    let thumbs = library.join("thumbs");
    let _alone = memories_thumbdb::ThumbDb::open(&thumbs, Default::default());
    let _alone = _alone.map_err(|error| error.to_string())?;
    let folder = library.join(BACKUPS);
    let done = memories_catalog::backup::restore(library, &folder, backup);
    let begun = memories_catalog::backup::begun(&library.join(memories_catalog::backup::CATALOG));
    memories_catalog::backup::tidy(&folder, begun);
    done.map_err(|error| error.to_string())
}

/// Begins a new library in the place of a damaged or lost one, which must be closed. Takes too
/// long for the thread of the user interface. Everything that is left of the old one is kept.
pub fn begin_anew(library: &Path) -> Result<(), String> {
    memories_catalog::backup::begin_anew(library).map_err(|error| error.to_string())
}

/// Puts a library that a newer version has changed back to how it was before that, so that a
/// version that knows only this `format` can open it. It must not be open. Nothing that the user
/// did is lost: the newer version has never shown it.
pub fn back_to_format(library: &std::path::Path, format: i64) -> Result<(), String> {
    use memories_catalog::backup::{self, Reason, CATALOG};
    let catalog = library.join(CATALOG);
    if !catalog.exists() || backup::format(&catalog).map_err(|e| e.to_string())? <= format {
        return Ok(());
    }
    let folder = library.join(BACKUPS);
    let mut all = backup::backups(&folder).into_iter();
    let usable = |own: &Backup| {
        own.reason == Reason::Upgrade && backup::format(&own.path).is_ok_and(|own| own <= format)
    };
    let before = all.find(usable);
    let before = before.ok_or("there is no backup from before the new version")?;
    backup::restore(library, &folder, &before.path).map_err(|error| error.to_string())
}

/// The program ends, though something may hang. That is no failure of the files that are open.
pub fn end_in_order() {
    coordinator::end_in_order();
}

/// Folder for recordings of the speed, inside that of the library.
pub const PROFILES: &str = "profiles";
#[doc(hidden)]
pub use volumes::{ListVolumes, Volume};

use coordinator::Command;
use memories_log::Levels;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::thread::JoinHandle;

/// Identifies what one window shows.
pub type ViewId = u32;

/// Shows the whole library.
pub const MAIN_VIEW: ViewId = 0;

/// Called whenever an event is waiting, from any thread.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// Choices that are remembered between runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preferences {
    pub settings: Settings,
    /// What photos are grouped by, outermost first.
    pub criteria: Vec<Criterion>,
    /// Distance between photos in percent of the usual one. One of
    /// [`Preferences::SPACINGS`].
    pub spacing: u8,
    /// Photos are in rows and columns, and not in a cloud.
    pub grid: bool,
    /// Photos are in the cells of a calendar, whatever `grid` says.
    pub calendar: Option<Period>,
    /// Photos have the colors of their groups, and not those of their labels.
    pub group_colors: bool,
    /// Looking for faces keeps at most this share of the processors busy, in percent.
    pub processor_limit: u8,
    /// And recognition lets a graphics card work at most this share of the time.
    pub card_limit: u8,
    /// Name of the background theme. Only the UI interprets it.
    pub theme: String,
    /// Family of the font that the user chose. Empty for the usual one of the system.
    pub font: String,
    /// Shows one photo of each burst.
    pub bursts: bool,
    /// Looks for faces in all photos, on this computer. Off until the user wants it.
    pub people: bool,
    /// Reads the text in all photos, on this computer. Off until the user wants it.
    pub texts: bool,
    /// A photo of a phone and its short video are shown as one photo.
    pub live: bool,
    /// PDF files are among the photos, each as its first page.
    pub documents: bool,
    /// Looks at what all photos show, to search for it, on this computer. Off until the user
    /// wants it.
    pub looks: bool,
    /// The ID of one of [`LOOK_MODELS`].
    pub look_model: String,
    /// The ID of one of [`FACE_MODELS`].
    pub face_model: String,
    /// Looks for a new version at each start and once a day, which asks GitHub. Without it, only
    /// when the user presses the button.
    pub updates: bool,
    /// The version that the user does not want to be told about again.
    pub passed_version: String,
    /// Which versions it looks for.
    pub track: Track,
    /// Remembers what the user searches for, to suggest it. Only in the library.
    pub habits: bool,
    /// Nothing leaves its place by itself, whatever the next two say. What answers to
    /// the user still moves a little.
    pub still: bool,
    /// Photos, groups and clouds drift.
    pub motion: bool,
    /// Everything slowly grows and shrinks a little.
    pub breathing: bool,
    /// Movement is drawn as often as the screen shows pictures, with soft edges.
    pub smooth: bool,
    /// Only the program with the windows interprets it.
    pub frames: Frames,
    /// Cards tell what goes on, what is done and what went wrong. Without them, only the log
    /// does.
    pub notices: bool,
    /// Also tells the operating system what happened while no window is in
    /// front.
    pub system_notices: bool,
    /// The screen stays on during long work. Only the program with the windows interprets it.
    pub screen_on: bool,
    /// Also without work, as long as a window can be seen.
    pub screen_always_on: bool,
    /// How photos were chosen the last time, as the program with the windows names it.
    pub choosing: String,
    /// Names of the groups that photos were added to the last time, all in one go.
    pub last_groups: Vec<String>,
    /// What photos were given lately, each as "Group: Name", the latest first.
    pub recent_values: Vec<String>,
    /// Whether the bar with all months is shown, if the user has chosen that. Otherwise
    /// windows that are wide enough show it.
    pub timeline: Option<bool>,
    /// Notices the user does not want to see again. Only the UI interprets them.
    pub silenced: Vec<String>,
    /// The key of the graphics card that draws, or empty for the best one.
    pub drawing_gpu: String,
    /// Keys of those that make no thumbnails and run no models.
    pub spared_gpus: Vec<String>,
    /// Names of the screens that full screen uses together. With less than two, it uses the
    /// one where the window is.
    pub screens: Vec<String>,
    /// Questions that are not asked any more. Only the UI interprets them.
    pub skipped: Vec<String>,
    /// Where photos are copied or moved to, if the user has chosen a place.
    pub library: Option<PathBuf>,
    /// Folders in it for what comes from cameras.
    pub folders: ImportFolders,
    /// Another folder that gets each backup too, best on another disk.
    pub backup: Option<PathBuf>,
    pub export: ExportChoices,
    /// What is logged. Only the UI interprets it.
    pub log: Levels,
    pub slides: Slides,
    /// Offer to copy photos from a camera or memory card that is connected.
    pub ask_cameras: bool,
    /// Devices that need no question.
    pub cameras: Vec<CameraRule>,
}

/// How pictures of the windows get to the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frames {
    /// Each waits for the screen, so that none is torn.
    pub vsync: bool,
    /// While one waits for the screen, a newer one can take its place. Only with `vsync`.
    pub triple: bool,
    /// None is prepared ahead, so the screen follows the hand more closely.
    pub low_latency: bool,
}

impl Default for Frames {
    fn default() -> Self {
        Self {
            vsync: true,
            triple: false,
            low_latency: false,
        }
    }
}

/// How a slideshow goes, and where which one was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slides {
    /// Seconds for each photo.
    pub seconds: u16,
    /// In random order.
    pub shuffled: bool,
    /// Shows that begin together.
    pub places: Vec<SlidesPlace>,
}

/// A slideshow of a group on a screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlidesPlace {
    /// The number of the group of the user, or `None` for the whole library.
    pub group: Option<u32>,
    /// The name that the system has for the screen.
    pub screen: String,
}

impl Default for Slides {
    fn default() -> Self {
        Self {
            seconds: 7,
            shuffled: false,
            places: Vec::new(),
        }
    }
}

impl Preferences {
    /// The user does not want to see this by itself any more.
    pub fn is_silenced(&self, name: &str) -> bool {
        self.silenced.iter().any(|other| other == name)
    }

    /// From loose to close together. Even at the last one, photos at rest do not
    /// overlap.
    pub const SPACINGS: [u8; 7] = [120, 110, 100, 90, 80, 70, 65];
    /// What the limits for recognition can be, in percent. 100 is no limit.
    pub const LIMITS: [u8; 5] = [25, 50, 75, 90, 100];

    /// Photos are in rows, as a grid or in a calendar.
    pub fn in_rows(&self) -> bool {
        self.grid || self.calendar.is_some()
    }

    pub fn moves(&self) -> bool {
        self.motion && !self.still
    }

    pub fn breathes(&self) -> bool {
        self.breathing && !self.still
    }
}

impl Preferences {
    /// With the groups and names that were given last there.
    fn with_last_used_of(mut self, other: &Self) -> Self {
        self.last_groups.clone_from(&other.last_groups);
        self.recent_values.clone_from(&other.recent_values);
        self
    }

    fn differs_only_in_last_used(&self, other: &Self) -> bool {
        self != other && self.clone().with_last_used_of(other) == *other
    }
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            settings: Settings::default(),
            criteria: vec![Criterion::Year, Criterion::Day],
            spacing: 100,
            grid: false,
            calendar: None,
            group_colors: false,
            processor_limit: 90,
            card_limit: 90,
            theme: "Midnight".into(),
            font: String::new(),
            bursts: true,
            habits: true,
            updates: true,
            passed_version: String::new(),
            track: Track::Release,
            people: false,
            texts: false,
            documents: false,
            live: true,
            looks: false,
            look_model: LOOK_MODELS[0].id.into(),
            face_model: FACE_MODELS[0].id.into(),
            still: false,
            motion: true,
            breathing: true,
            smooth: true,
            frames: Frames::default(),
            notices: true,
            system_notices: false,
            // Phones stop programs when it goes off. Computers go on.
            screen_on: cfg!(any(target_os = "android", target_os = "ios")),
            screen_always_on: false,
            choosing: String::new(),
            last_groups: Vec::new(),
            recent_values: Vec::new(),
            timeline: None,
            silenced: Vec::new(),
            screens: Vec::new(),
            drawing_gpu: String::new(),
            spared_gpus: Vec::new(),
            skipped: Vec::new(),
            library: None,
            folders: ImportFolders::default(),
            backup: None,
            export: ExportChoices::default(),
            log: Levels::OFF,
            slides: Slides::default(),
            ask_cameras: true,
            cameras: Vec::new(),
        }
    }
}

/// Work that nobody waits for. It is done when nothing else is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Background {
    /// Looks for files that show the same picture.
    Duplicates,
    /// Notes the contents of RAW files, to recognize them when they are moved.
    RawFiles,
    /// Reads where photos were taken.
    Locations,
    /// Looks for faces.
    Faces,
    /// Reads text in photos.
    Texts,
    /// Looks at what photos show.
    Looks,
    /// Looks for damaged files.
    Damage,
}

/// What is wrong with where the backups are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackupAdvice {
    /// There is no second folder for them.
    OnlyHere,
    /// The second folder is on the disk of the library.
    SameDisk,
    /// The disk of the second folder was away for so many days.
    Old { folder: PathBuf, days: u32 },
}

/// Something of [`Background`] that is running.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quiet {
    pub what: Background,
    /// Photos that are done, and all of them. Both are 0 if that is not known.
    pub done: usize,
    pub all: usize,
}

/// Background work, for display.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    pub folders_scanning: usize,
    /// One of them.
    pub scanning: Option<FolderId>,
    /// Photos seen so far by the running scans, and in what the user is adding.
    pub found: usize,
    /// What the user is adding is looked through before it is copied or moved.
    pub planning: bool,
    /// The library is being consolidated, from the first look to the last move.
    pub consolidating: bool,
    /// Photos left to copy or move, and all of the running ones.
    pub bringing: [usize; 2],
    /// Photos left to export, and all of the running ones.
    pub exporting: [usize; 2],
    /// Photos left to make JPEG files of, to be copied elsewhere, and all of them.
    pub converting: [usize; 2],
    /// A backup of the catalog is being made.
    pub backing_up: bool,
    /// Pictures that are merged from several exposures.
    pub merging: usize,
    /// Duplicates left to move to the recycle bin, and all of them.
    pub removing: [usize; 2],
    /// Files whose metadata has not been read yet.
    pub files_left: usize,
    /// The folder of the next of them.
    pub reading: Option<FolderId>,
    pub thumbs_left: usize,
    /// Thumbnails made since the app started.
    pub thumbs_done: usize,
    /// Photos not yet compared by the search for duplicates.
    pub comparing: usize,
    /// Photos that could not be read.
    pub failed: usize,
    /// Those of them that are in the library.
    pub unreadable: Vec<PhotoId>,
    /// A catalog of Lightroom is being read, or will be when the folders are.
    pub lightroom: bool,
    /// Name of the file that was begun last by any of this, or empty.
    pub file: String,
    /// What goes on while nothing else has to be done. Not part of [`Self::is_idle`].
    pub background: Vec<Quiet>,
}

impl Progress {
    pub fn is_idle(&self) -> bool {
        self.folders_scanning
            + self.bringing[0]
            + self.exporting[0]
            + self.converting[0]
            + self.merging
            + self.removing[0]
            + self.files_left
            + self.thumbs_left
            + self.comparing
            + self.lightroom as usize
            == 0
    }
}

/// The photos that some news is about, so that whoever reads it can look at them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AboutPhotos {
    pub done: Vec<PhotoId>,
    /// Those with which something is wrong.
    pub failed: Vec<PhotoId>,
    /// Files whose photos may not be in the library yet: see [`Engine::photos_of`].
    pub files: Vec<PathBuf>,
}

/// How the removal of duplicates went.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Removed {
    /// Files that are in the recycle bin now, with RAW files.
    pub files: usize,
    pub bytes: u64,
    /// Files that stay, and why.
    pub skipped: Vec<String>,
    /// Why nothing more was moved.
    pub error: Option<String>,
    /// The user has stopped it.
    pub stopped: bool,
    /// It ended with the app when that last ran. What is left comes as [`Event::Paused`].
    pub interrupted: bool,
}

/// Pixels of a photo file, reduced to about the requested size.
#[derive(Clone, Debug)]
pub struct Original {
    pub photo: PhotoId,
    /// Which version of it: see [`Columns::picture_key`].
    pub key: u64,
    pub width: u32,
    pub height: u32,
    /// EXIF orientation, 1 to 8, by which the pixels have to be turned to be
    /// upright. Drawing does that for nothing; turning them first takes long.
    pub orientation: u16,
    /// sRGB with an opaque fourth channel.
    pub rgba: Vec<u8>,
    /// Cannot get any sharper.
    pub full: bool,
    /// From another file of the same picture, because this one could not be read.
    pub substitute: bool,
}

#[derive(Debug)]
pub enum Event {
    /// Sent once at the start.
    Preferences(Box<Preferences>),
    /// Something that the user has to look at, such as a backup that failed. Not for usual
    /// errors, which are [`Event::Problem`].
    Critical(String),
    /// Something to know of before it goes wrong, such as too little free space.
    Warning(String),
    /// How many JPEG files can get their old date back, and how many `.xmp` files that were
    /// made for dates can be removed. See [`Engine::restore_times`].
    OldDates {
        jpeg: usize,
        beside: usize,
    },
    /// Pictures and videos in the folders that cannot be shown, by their type. `true` if there
    /// are more than the user was told about.
    Ignored(std::collections::BTreeMap<String, usize>, bool),
    /// How [`Engine::check_second_disk`] and [`Engine::copy_to_second_disk`] go.
    SecondDisk(SecondDisk),
    /// How [`Engine::clean_up`] goes.
    Cleanup(Cleanup),
    /// Answer to [`Engine::best_shot`].
    BestShot(BestShot),
    /// Answer to [`Engine::write_side_files`].
    SideFiles(SideFiles),
    /// How many `.xmp` files [`Engine::undo_side_files`] is about.
    SideFilesKept(usize),
    /// Any other news, and the photos that it is about.
    About(Box<Event>, AboutPhotos),
    /// Answer to [`Engine::photos_of`].
    PhotosOf(ViewId, Vec<PhotoId>),
    /// Photos were newly found to be damaged. So many are now.
    Damaged(usize),
    /// Sent once at the start: what was last given to [`Engine::keep_notices`].
    KeptNotices(String),
    /// Sent once at the start: what was last given to [`Engine::keep_typing`].
    KeptTyping(String),
    /// New photos, groups or positions, for [`MAIN_VIEW`] or one from
    /// [`Engine::open_view`].
    Scene(ViewId, Arc<Scene>),
    /// 8 px images for [`BasePhoto::slot`].
    Tiny(TinyLines),
    Thumbs(Vec<(PhotoId, Thumb)>),
    Original(Original),
    /// Answer to [`Engine::plain`]. `None` if the file cannot be read.
    Plain(PhotoId, Option<Box<Original>>),
    /// Answer to [`Engine::stereo`], with the first of the files that were named. `None` if
    /// none of them can be shown in 3D.
    Stereo(PhotoId, Option<Box<Stereo>>),
    /// Answer to [`Engine::open_video`].
    Video(PhotoId, Opened),
    /// See [`Engine::watch_stats`].
    Stats(Box<Stats>),
    /// The wanted original cannot be read, and neither can any other file of the
    /// same picture. Keep showing the thumbnail.
    Unreadable(PhotoId),
    /// Files of these could not be read, and can be now. Ask for their originals again.
    Readable(Vec<PhotoId>),
    Progress(Progress),
    /// Answer to [`Engine::locate`], and whether there is a RAW file as well.
    Located(PhotoId, PathBuf, bool),
    /// Answer to [`Engine::files`]: those that are there, with their sizes.
    Files(ViewId, Vec<(PathBuf, u64)>),
    /// This was not finished when the app last ran, and goes on now: how often photos
    /// were to be added, and exported.
    Resumed {
        added: usize,
        exported: usize,
    },
    /// All large tasks that wait now: for a disk that is away, after which they go on by
    /// themselves, or for the user. Comes whenever that changes.
    Paused(Vec<Pause>),
    /// Photos were copied or moved into the library.
    Brought(Bring, Brought),
    /// Answer to [`Engine::export`].
    Exported(ExportFormat, Exported),
    /// Answer to [`Engine::find_duplicates`]: how many pictures have copies, and how
    /// many pairs may be the same picture. Not sent if the search was stopped.
    DuplicatesFound(usize, usize),
    /// So many photos were taken on this day in earlier years. Sent once a day, if there are
    /// enough. The search `is:onthisday` shows them.
    OnThisDay(usize),
    /// A disk that matters to the library is nearly full. Comes again only after there was
    /// enough space in between.
    LowSpace(LowSpace),
    /// One broken disk would take the library and its backups, or nearly so.
    BackupAdvice(BackupAdvice),
    /// Answer to [`Engine::look_outside`].
    Spread(Spread),
    /// Answer to [`Engine::find_original`].
    OriginalSearched(OriginalSearch),
    /// News about a new version of the program.
    Update(Update),
    /// News about the model for faces that is chosen.
    FaceModel(FaceModelNews),
    /// News about the model that reads text.
    TextModel(TextModelNews),
    /// News about the model for searching by what photos show.
    LookModel(FaceModelNews),
    /// Who faces probably are. Comes while photos are looked through, and after answers.
    People(Arc<PeopleGuess>),
    /// Changes of merged groups were not saved, and why.
    MergesRefused(String),
    /// What can be searched for, see [`Engine::suggest_searches`].
    Examples(Arc<Vec<Example>>),
    /// Answer to [`Engine::lens`]: the name of the lens, and what it does to this photo.
    Lens(PhotoId, Option<String>, Result<KnownLens, NoLens>),
    /// Answer to [`Engine::correct_lenses`]: numbers of photos.
    LensesCorrected {
        corrected: usize,
        unknown: usize,
        already: usize,
    },
    /// Answer to [`Engine::compare`].
    Compared(Arc<Compared>),
    /// Answer to [`Engine::review_duplicates`].
    Review(Arc<Review>),
    /// A camera or memory card with so many new photos was connected. To be answered with
    /// [`Engine::bring`] and [`Bring::Camera`], or not at all.
    Camera(Camera, usize),
    /// It was taken away again.
    CameraGone(String),
    /// Answer to [`Engine::find_devices`].
    Devices(Vec<(Camera, usize)>),
    /// Answer to [`Engine::list_folder`]: the names of the folders in it.
    Folders(PathBuf, Vec<String>),
    /// Like [`Event::Problem`], about one photo. `true` if [`Engine::try_again`] can
    /// help.
    PhotoProblem(String, PhotoId, bool),
    /// Answer to [`Engine::find_file`]: a photo whose file has this name.
    FileFound(ViewId, String, Option<PhotoId>),
    /// Answer to [`Engine::world`].
    World(Arc<world::Map>),
    /// Answer to [`Engine::pins`].
    Pins(ViewId, Arc<Pins>),
    /// Answer to [`Engine::remove_duplicates`].
    Removed(Removed),
    /// Names of what [`Engine::undo`] and [`Engine::redo`] would do, if anything, and
    /// what one of them has just done.
    History {
        undo: Option<String>,
        redo: Option<String>,
        done: Option<String>,
    },
    /// What makes thumbnails now, or why a GPU does not.
    Importer(String),
    /// The graphics cards of this computer.
    Cards(Vec<Card>),
    /// The computer has little memory left, or enough again.
    Shortage(Shortage),
    /// About a catalog of Lightroom.
    Lightroom(Lightroom),
    /// The catalogs of Lightroom that are linked, with their numbers. At the start and
    /// after each change.
    Linked(Vec<(u32, PathBuf)>),
    /// All backups in the folder of the library, the latest first. At the start, and when
    /// there is a new one. `true` if the user has asked for that.
    Backups(Vec<Backup>, bool),
    /// Answer to [`Engine::save_profile`]: the file, or why there is none.
    Profiled(Result<PathBuf, String>),
    /// Answer to [`Engine::tell_when_done`].
    #[doc(hidden)]
    Done(u64),
    /// Something the user should know, such as a full disk.
    Problem(String),
    /// The library cannot be opened. No more events follow.
    Fatal(String),
    /// An error in the engine has ended it. It can be opened again. No more events follow.
    Stopped,
    /// The library is damaged or lost, and how it can be had back. Nothing can be saved, and
    /// nothing runs in the background any more. See [`begin_anew`] and [`restore_backup`].
    LibraryDamaged(Option<WayBack>),
    /// The disk of the library is full, and how full it is. Work in the background waits.
    /// `None` when it goes on.
    NoRoom(Option<LowSpace>),
    /// The program has ended several times soon after its start. Work in the background waits
    /// until [`Engine::rescan`]. `false` when it goes on.
    Careful(bool),
    /// These files are not opened any more, because the program ended twice while it did.
    /// [`Engine::rescan`] tries them again.
    LeftOut(Vec<PathBuf>),
    /// A decoder has crashed with this file, which is not opened any more until
    /// [`Engine::rescan`]. Nothing else has ended.
    DecoderCrashed(PathBuf),
}

impl Event {
    /// The news itself, for who does not show the photos.
    pub fn without_photos(self) -> Self {
        match self {
            Self::About(news, _) => *news,
            other => other,
        }
    }
}

/// One image the UI would like to draw but does not have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Want {
    pub photo: PhotoId,
    pub source: Source,
    /// Lower is loaded first, for example the distance to the cursor.
    pub rank: u32,
    /// Outside the window but close to it.
    pub near: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    Thumb(ThumbSize),
    /// The photo file, with its longest side at least this many pixels.
    Original(u32),
}

pub struct Engine {
    commands: Sender<Command>,
    events: Receiver<Event>,
    thread: Option<JoinHandle<()>>,
    max_original: Arc<AtomicU32>,
}

impl Engine {
    /// Nothing is downloaded or looked for on the internet any more, for tests.
    #[doc(hidden)]
    pub fn stay_offline() {
        memories_online::forbid();
    }

    /// For tests: every engine of this process looks for drives, cameras and changed folders,
    /// arranges photos and reports much more often. Each test calls it, so all have the same.
    pub fn hurry() {
        coordinator::HURRY.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// For tests: [`Event::Done`] with this number comes once everything asked for before is
    /// done and told, and nothing more begins because of it. By then it has also looked for
    /// drives and cameras again. What is only planned for later does not count.
    #[doc(hidden)]
    pub fn tell_when_done(&self, number: u64) {
        self.send(Command::TellWhenDone(number));
    }

    /// For tests: as if the system had told that these files have changed.
    #[doc(hidden)]
    pub fn pretend_changed(&self, paths: Vec<PathBuf>) {
        self.send(Command::DiskChanged(paths));
    }

    /// For tests: photos whose files end like this make the decoder crash.
    #[doc(hidden)]
    pub fn pretend_crashes(end: &'static [u8]) {
        let _ = work::CRASHES.set(end);
    }

    /// For tests: reads all photos again now, to find what a disk has damaged.
    #[doc(hidden)]
    pub fn verify_now(&self) {
        self.send(Command::VerifyNow);
    }

    /// For tests that hold back what photos are made of: [`Engine::tell_when_done`] does not
    /// wait for that.
    #[doc(hidden)]
    pub fn pretend_held(&self, held: bool) {
        self.send(Command::PretendHeld(held));
    }

    /// For tests: as if the disk of the library were full.
    #[doc(hidden)]
    pub fn pretend_full(&self, full: bool) {
        self.send(Command::PretendFull(full));
    }

    /// Nobody can see the program now, on a phone. The system may end it then, which is no
    /// failure.
    pub fn set_behind(&self, behind: bool) {
        self.send(Command::Behind(behind));
    }

    /// One without a library. It does nothing and has no news.
    pub fn idle() -> Self {
        Self {
            commands: channel().0,
            events: channel().1,
            thread: None,
            max_original: Default::default(),
        }
    }

    /// Opens or creates the library stored in `data_dir`. Returns at once;
    /// failures arrive as [`Event::Fatal`].
    pub fn start(data_dir: PathBuf, gpus: GpuImport, waker: Waker) -> Self {
        Self::with_album(data_dir, gpus, None, waker)
    }

    /// Also gives access to photos that are not files. Add the album's root like
    /// a folder to see them.
    pub fn with_album(
        data_dir: PathBuf,
        gpus: GpuImport,
        album: Option<Arc<dyn Album>>,
        waker: Waker,
    ) -> Self {
        let volumes = volumes::of_this_computer();
        let outside = (volumes, volumes::removable_ones(), true);
        Self::with_outside(data_dir, gpus, album, outside, waker)
    }

    /// For tests: like [`Engine::with_album`], but nothing happens that the test has not asked
    /// for. Folders are not watched, and what is connected to this computer is not there.
    #[doc(hidden)]
    pub fn undisturbed(
        data_dir: PathBuf,
        gpus: GpuImport,
        album: Option<Arc<dyn Album>>,
        waker: Waker,
    ) -> Self {
        let none = Arc::new(Vec::new) as ListVolumes;
        let outside = (volumes::of_this_computer(), none, false);
        Self::with_outside(data_dir, gpus, album, outside, waker)
    }

    /// For tests: everything is in memory. The library begins with what these have, and photos
    /// are only those of an album. The folder does not have to be there, and is only made for
    /// what a test does beyond that. No two engines may share it.
    #[doc(hidden)]
    pub fn in_memory(
        data_dir: PathBuf,
        library: (Arc<memories_catalog::Catalog>, memories_thumbdb::ThumbDb),
        album: Arc<dyn Album>,
        waker: Waker,
    ) -> Self {
        let outside = coordinator::Outside {
            album: Some(album),
            volumes: Arc::new(Vec::new),
            library: Some(library),
            ..coordinator::Outside::pretended()
        };
        Self::with(data_dir, GpuImport::Off, outside, waker)
    }

    /// For tests: with disks that can be exchanged.
    #[doc(hidden)]
    pub fn with_volumes(
        data_dir: PathBuf,
        gpus: GpuImport,
        album: Option<Arc<dyn Album>>,
        volumes: ListVolumes,
        waker: Waker,
    ) -> Self {
        // The disks are folders that get other names. Windows does not allow that
        // while something in them is watched, unlike pulling out a real disk.
        let all = volumes.clone();
        let removable = move || all().into_iter().filter(|v| v.removable).collect();
        let outside = (volumes, Arc::new(removable) as ListVolumes, false);
        Self::with_outside(data_dir, gpus, album, outside, waker)
    }

    /// For tests: with phones that are not real.
    #[doc(hidden)]
    pub fn with_phones(data_dir: PathBuf, phones: Arc<dyn Phones>, waker: Waker) -> Self {
        let outside = coordinator::Outside {
            phones,
            ..coordinator::Outside::pretended()
        };
        Self::with(data_dir, GpuImport::Off, outside, waker)
    }

    /// For tests: with another place than the recycle bin of this computer.
    #[doc(hidden)]
    pub fn with_bin(data_dir: PathBuf, gpus: GpuImport, bin: OpenBin, waker: Waker) -> Self {
        let outside = coordinator::Outside {
            bin,
            ..coordinator::Outside::pretended()
        };
        Self::with(data_dir, gpus, outside, waker)
    }

    /// For tests: with other models for faces.
    #[doc(hidden)]
    pub fn with_faces(data_dir: PathBuf, gpus: GpuImport, faces: OpenFaces, waker: Waker) -> Self {
        let outside = coordinator::Outside {
            faces,
            ..coordinator::Outside::pretended()
        };
        Self::with(data_dir, gpus, outside, waker)
    }

    /// For tests: with another model that says what photos show. Its files only have to be
    /// there.
    #[doc(hidden)]
    pub fn with_looker(data_dir: PathBuf, looker: OpenLooker, waker: Waker) -> Self {
        let outside = coordinator::Outside {
            looker,
            ..coordinator::Outside::pretended()
        };
        Self::with(data_dir, GpuImport::Off, outside, waker)
    }

    /// For tests: with another model that reads text.
    #[doc(hidden)]
    pub fn with_reader(data_dir: PathBuf, reader: OpenReader, waker: Waker) -> Self {
        let outside = coordinator::Outside {
            reader,
            ..coordinator::Outside::pretended()
        };
        Self::with(data_dir, GpuImport::Off, outside, waker)
    }

    fn with_outside(
        data_dir: PathBuf,
        gpus: GpuImport,
        album: Option<Arc<dyn Album>>,
        (volumes, removable, watch): (ListVolumes, ListVolumes, bool),
        waker: Waker,
    ) -> Self {
        let outside = coordinator::Outside {
            album,
            volumes,
            removable,
            phones: match watch {
                true => memories_phone::of_this_computer(),
                false => memories_phone::none(),
            },
            watch,
            bin: prune::of_this_computer(),
            faces: people::real_models(),
            reader: reading::real_reader(),
            looker: looking::real_looker(),
            library: None,
        };
        Self::with(data_dir, gpus, outside, waker)
    }

    fn with(
        data_dir: PathBuf,
        gpus: GpuImport,
        outside: coordinator::Outside,
        waker: Waker,
    ) -> Self {
        let (commands, inbox) = channel();
        let (sender, events) = channel();
        let own = commands.clone();
        let max_original = Arc::new(AtomicU32::new(work::MAX_ORIGINAL));
        let shared = max_original.clone();
        let thread = std::thread::Builder::new()
            .name("engine".into())
            .spawn(move || {
                let events = work::Events { sender, waker };
                let told = events.clone();
                let run = || coordinator::run(data_dir, gpus, own, inbox, events, shared, outside);
                memories_faults::fall::needed();
                if memories_faults::catch("the library", run).is_err() {
                    told.send(Event::Stopped);
                }
            })
            .expect("the OS can start a thread");
        Self {
            commands,
            events,
            thread: Some(thread),
            max_original,
        }
    }

    /// Longest side in pixels of what [`Source::Original`] may give. Larger
    /// photos are made smaller. 8192 if this is never called.
    pub fn set_largest_original(&self, pixels: u32) {
        self.max_original.store(pixels, Relaxed);
    }

    /// The next event, if one is waiting.
    pub fn poll(&self) -> Option<Event> {
        self.events.try_recv().ok()
    }

    fn send(&self, command: Command) {
        // Fails only after a fatal error, which was reported.
        let _ = self.commands.send(command);
    }

    pub fn add_folder(&self, path: PathBuf) {
        self.send(Command::AddFolder(path));
    }

    /// Adds files and folders. Copies and moves them into the folder `into`, which
    /// belongs to the library then.
    pub fn bring(&self, paths: Vec<PathBuf>, how: Bring, into: PathBuf) {
        self.send(Command::Bring(paths, how, into));
    }

    /// Adds the folders of a Lightroom catalog, and takes over stars, colors, flags,
    /// keywords and collections. A linked one is followed until [`Engine::unlink`].
    /// The catalog is only read, and what the user changes here stays.
    pub fn import_lightroom(&self, catalog: PathBuf, linked: bool) {
        self.send(Command::Lightroom(catalog, linked));
    }

    /// Writes copies of these photos into a folder outside the library, with the quality
    /// and size of [`Preferences::export`]. Never replaces a file.
    pub fn export(&self, photos: Vec<PhotoId>, format: ExportFormat, folder: PathBuf) {
        self.send(Command::Export(photos, format, folder));
    }

    /// Goes on at once with a task of [`Event::Paused`]. For one that was interrupted, **only
    /// after the user has confirmed it**: it changes or removes files.
    pub fn go_on(&self, paused: u32) {
        self.send(Command::GoOn(paused));
    }

    /// Ends a task of [`Event::Paused`]. What it has done stays.
    pub fn drop_paused(&self, paused: u32) {
        self.send(Command::DropPaused(paused));
    }

    /// For tests: as if the computer had this much memory.
    #[doc(hidden)]
    pub fn pretend_memory(&self, memory: Memory) {
        self.send(Command::PretendMemory(memory));
    }

    /// For a scene that is no longer shown: the engine frees its memory, so that the UI
    /// does not have to.
    pub fn take_back(&self, scene: Arc<Scene>) {
        self.send(Command::TakeBack(scene));
    }

    /// Makes a backup now. There is one each day anyway.
    pub fn back_up(&self) {
        self.send(Command::BackUp);
    }

    /// Follows a catalog of [`Event::Linked`] no more. What it has given stays.
    pub fn unlink(&self, catalog: u32) {
        self.send(Command::Unlink(catalog));
    }

    /// Downloads a model for faces from GitHub, because the user wants it. Answered with
    /// [`Event::FaceModel`].
    pub fn fetch_face_model(&self, id: &str) {
        self.send(Command::FetchFaceModel(id.into()));
    }

    pub fn stop_face_model(&self) {
        self.send(Command::StopFaceModel);
    }

    /// The user says something about faces, by their numbers in `Columns::faces`.
    pub fn tell_faces(&self, faces: Vec<u32>, about: AboutFaces) {
        self.send(Command::TellFaces(faces, about));
    }

    /// Guesses anew who faces are. Answered with [`Event::People`].
    pub fn guess_people(&self) {
        self.send(Command::GuessPeople);
    }

    /// Deletes everything that was read in photos, and reads no more.
    pub fn fetch_look_model(&self) {
        self.send(Command::FetchLookModel);
    }

    pub fn stop_look_model(&self) {
        self.send(Command::StopLookModel);
    }

    pub fn forget_looks(&self) {
        self.send(Command::ForgetLooks);
    }

    pub fn forget_texts(&self) {
        self.send(Command::ForgetTexts);
    }

    /// Forgets all faces and what was said about them. The groups of people stay.
    pub fn forget_faces(&self) {
        self.send(Command::ForgetFaces);
    }

    /// Recognizes faces, text and what photos show in all photos again, as far as the user
    /// wants each of them. What was said about faces stays.
    pub fn recognize_again(&self) {
        self.send(Command::StartOver);
    }

    /// Tells which version runs and where it is. Without that, there are no updates.
    pub fn set_program(&self, version: &str, file: PathBuf) {
        self.send(Command::Program(version.into(), file));
    }

    /// Asks GitHub for a new version now, because the user has asked for it.
    pub fn look_for_update(&self) {
        self.send(Command::LookForUpdate);
    }

    /// Backs up the library, and then downloads a version and puts it in the place of this
    /// one, which goes on running. Answered with [`Event::Update`].
    pub fn install_update(&self, release: Release) {
        self.send(Command::InstallUpdate(release));
    }

    pub fn stop_update(&self) {
        self.send(Command::StopUpdate);
    }

    /// Looks for searches that find something: first those that the user has done most often,
    /// then others for what is in the library. Answered with [`Event::Examples`].
    pub fn suggest_searches(&self) {
        self.send(Command::SuggestSearches);
    }

    /// The user has completed a search, and it found something.
    pub fn searched(&self, text: &str) {
        self.send(Command::Searched(text.into()));
    }

    /// Forgets what the user has searched for.
    pub fn forget_searches(&self, what: Forget) {
        self.send(Command::ForgetSearches(what));
    }

    /// Looks for the file of a photo that is missing: at its place, on other drives and in
    /// folders that were moved. If its folder is found, all of its photos belong together with
    /// their files again. Answered with [`Event::OriginalSearched`].
    pub fn find_original(&self, photo: PhotoId) {
        self.send(Command::FindOriginal(photo));
    }

    /// Tells where a folder is now, after it was moved or renamed. Its photos
    /// are recognized there even if the structure inside changed as well.
    pub fn move_folder(&self, folder: FolderId, path: PathBuf) {
        self.send(Command::MoveFolder(folder, path));
    }

    /// Forgets a folder. Its files are not touched.
    pub fn remove_folder(&self, folder: FolderId) {
        self.send(Command::RemoveFolder(folder));
    }

    pub fn set_folder_enabled(&self, folder: FolderId, enabled: bool) {
        self.send(Command::EnableFolder(folder, enabled));
    }

    /// Looks for connected phones, cameras and memory cards, also those that the user
    /// was asked about before.
    pub fn find_devices(&self) {
        self.send(Command::FindDevices);
    }

    /// Looks once more at the photos that could not be read for text, faces or what
    /// they show. Those that succeeded are not done again.
    pub fn try_again(&self) {
        self.send(Command::TryAgain);
    }

    /// The photos of these files. That of an `.xmp` file is the one beside it.
    pub fn photos_of(&self, view: ViewId, files: Vec<PathBuf>) {
        self.send(Command::PhotosOf(view, files));
    }

    /// Looks for a photo by the name of its file, for a message that names one.
    pub fn find_file(&self, view: ViewId, name: String) {
        self.send(Command::FindFile(view, name));
    }

    /// Looks which folders are in one, for where the system has no window to
    /// choose a folder. Hidden ones are left out.
    pub fn list_folder(&self, folder: PathBuf) {
        self.send(Command::ListFolder(folder));
    }

    /// Looks for new, changed and deleted files in all folders.
    pub fn rescan(&self) {
        self.send(Command::Rescan);
    }

    /// Searches for copies of the same picture, then shows only those, one group
    /// per picture. Nothing is deleted.
    pub fn find_duplicates(&self) {
        self.send(Command::FindDuplicates);
    }

    /// Asks how two photos differ. The pairs that may be the same picture are in
    /// [`memories_catalog::Columns::pairs`], once [`Engine::find_duplicates`] has looked.
    pub fn compare(&self, photos: [PhotoId; 2]) {
        self.send(Command::Compare(photos));
    }

    /// The user says whether two photos are the same picture, or takes it back. The same ones
    /// become duplicates like all others. Files stay as they are.
    pub fn tell_same(&self, photos: [PhotoId; 2], same: Option<bool>) {
        self.send(Command::TellSame(photos, same));
    }

    /// Asks which files of the pictures with duplicates should stay, or only for the
    /// picture of one photo. Changes nothing.
    pub fn review_duplicates(&self, only: Option<PhotoId>) {
        self.send(Command::Review(only));
    }

    /// Coasts, borders and cities. They stay on the computer, like all places.
    pub fn world(&self) {
        self.send(Command::World);
    }

    /// Where the photos of a window are.
    pub fn pins(&self, view: ViewId, scene: Arc<Scene>) {
        self.send(Command::Pins(view, scene));
    }

    /// Moves files to the recycle bin of the system. Ask the user before, with their
    /// number and size. Each file is compared once more just before, and stays if there is
    /// any doubt. With `identical`, only files go that are the same as one that stays, byte
    /// by byte.
    pub fn remove_duplicates(&self, files: Vec<Removal>, identical: bool) {
        self.send(Command::RemoveDuplicates(files, identical));
    }

    /// Stops after the file that is being moved. What is in the recycle bin stays there.
    pub fn stop_removing(&self) {
        self.send(Command::StopRemoving);
    }

    /// Photos are copied and moved into this folder, so its disk needs some free space.
    pub fn watch_space(&self, library: PathBuf) {
        self.send(Command::WatchSpace(library));
    }

    /// Finds out how much is in other folders than this one, and whether there is room for
    /// it. Changes nothing.
    pub fn look_outside(&self, library: PathBuf) {
        self.send(Command::LookOutside(library));
    }

    /// Moves everything that is shown into this folder. Ask the user before. Each original
    /// is removed only after its copy was compared. With `unique`, duplicates go to the
    /// recycle bin first, and the best file of each picture stays. Goes on after a restart.
    pub fn consolidate(&self, library: PathBuf, unique: bool) {
        self.send(Command::Consolidate(library, unique));
    }

    /// Goes back from duplicates to all photos.
    pub fn show_all_photos(&self) {
        self.send(Command::ShowAllPhotos);
    }

    /// Shows some photos apart from the others, as [`Event::Scene`] with this ID.
    /// It follows changes of the library until it is closed.
    pub fn open_view(&self, id: ViewId, view: View) {
        debug_assert_ne!(id, MAIN_VIEW);
        self.send(Command::OpenView(id, view));
    }

    /// How many photos are in a row of the grid of a window. It gets a new scene.
    pub fn shape_grid(&self, id: ViewId, shape: Shape) {
        self.send(Command::ShapeGrid(id, shape));
    }

    pub fn close_view(&self, id: ViewId) {
        self.send(Command::CloseView(id));
    }

    /// Gives photos a value in a field, for example a group, a tag or stars. Both
    /// are created if they are new. All files of the same pictures get it.
    pub fn assign(&self, photos: Vec<PhotoId>, field: &str, value: &str) {
        self.send(Command::Assign(photos, field.into(), value.into()));
    }

    /// Makes a category without photos, such as "Cosplayer". In the catalog it is a field.
    pub fn add_category(&self, name: &str) {
        self.send(Command::AddCategory(name.into()));
    }

    /// Changes how photos are shown, never their files. All files of the same pictures are
    /// changed.
    pub fn edit(&self, photos: Vec<PhotoId>, change: EditChange) {
        self.send(Command::Edit(photos, change));
    }

    /// Writes a note about photos, or takes it away with an empty text. It is only in the
    /// catalog, never in a file.
    pub fn note(&self, photos: Vec<PhotoId>, text: String) {
        self.send(Command::Note(photos, text));
    }

    /// Asks what is known about the lens of a photo.
    pub fn lens(&self, photo: PhotoId) {
        self.send(Command::Lens(photo));
    }

    /// Corrects bent lines and dark corners by what is known about the lens of each photo, at
    /// its focal length and aperture. Can be undone.
    pub fn correct_lenses(&self, photos: Vec<PhotoId>) {
        self.send(Command::CorrectLenses(photos));
    }

    /// Merges the exposures that each of these photos stands for into one picture, which is shown
    /// instead and can be changed like any other. It is kept in the folder of the library, and
    /// the files of the photos stay as they are. Can be undone.
    pub fn merge(&self, photos: Vec<PhotoId>) {
        self.send(Command::Merge(photos));
    }

    /// Says what the files of these photos do not: the camera, or when they were taken. The
    /// files stay as they are. `photos` are in the order in which they get their dates.
    pub fn tell(&self, photos: Vec<PhotoId>, telling: Telling) {
        self.send(Command::Tell(photos, telling));
    }

    /// Writes the date that the program has for these photos into their files: into JPEG files,
    /// and into a new `.xmp` file beside all others. **Only after the user has confirmed it.**
    /// Answered with an [`Event::Warning`] that says what was done.
    pub fn write_times(&self, photos: Vec<PhotoId>) {
        self.send(Command::WriteTimes(photos));
    }

    /// Puts back what was in the files before [`Self::write_times`]. Only after the user has
    /// confirmed it.
    pub fn restore_times(&self) {
        self.send(Command::RestoreTimes);
    }

    /// Writes what the user said about these photos, or about all, into `.xmp` files beside
    /// them. **Only after the user has confirmed it.** Photos that have a file of another
    /// program are left out, and are in the answer, [`Event::SideFiles`]. With `add`, their
    /// files get what they do not say yet.
    pub fn write_side_files(&self, photos: Option<Vec<PhotoId>>, add: bool) {
        self.send(Command::WriteSideFiles(photos, add));
    }
    /// Looks for a copy of each photo in this folder on another disk. Only one of this and
    /// [`Self::copy_to_second_disk`] goes on at a time. See [`Event::SecondDisk`].
    pub fn check_second_disk(&self, folder: PathBuf) {
        self.send(Command::SecondDisk(folder, None));
    }

    /// Copies files that [`Self::check_second_disk`] has found there. Nothing is replaced.
    pub fn copy_to_second_disk(&self, folder: PathBuf, files: Arc<Vec<Alone>>) {
        self.send(Command::SecondDisk(folder, Some(files)));
    }

    /// Looks at all shots of a burst for the sharpest one with open eyes. Nothing changes.
    /// See [`Event::BestShot`].
    pub fn best_shot(&self, shots: Vec<PhotoId>) {
        self.send(Command::BestShot(shots));
    }

    /// Looks for blurred photos, screenshots and very large videos. Nothing changes. Only one
    /// goes on at a time. See [`Event::Cleanup`].
    pub fn clean_up(&self) {
        self.send(Command::CleanUp(true));
    }

    pub fn stop_cleanup(&self) {
        self.send(Command::CleanUp(false));
    }

    pub fn stop_second_disk(&self) {
        self.send(Command::StopSecondDisk);
    }

    /// Removes the files that [`Self::write_side_files`] made, and gives those of other
    /// programs back what they were. Only after the user has confirmed it.
    pub fn undo_side_files(&self) {
        self.send(Command::UndoSideFiles);
    }

    /// Asks for all of a photo, without what the user changed. Its longest side has about as
    /// many pixels, if there are that many.
    pub fn plain(&self, photo: PhotoId, px: u32) {
        self.send(Command::Plain(photo, px));
    }

    /// Shows only the photos that fit some words, or all if there are none. Lasts until
    /// the program ends.
    pub fn search(&self, text: &str) {
        self.send(Command::Search(text.into()));
    }

    /// Makes a group of all photos that these words find, also of later ones.
    pub fn save_search(&self, text: &str, group: &str) {
        self.send(Command::SaveSearch(text.into(), group.into()));
    }

    /// Takes the last action of the user back: changes of groups, keywords, stars and
    /// so on, of the settings, and which folders are shown. Files are never part of it.
    pub fn undo(&self) {
        self.send(Command::Step(true));
    }

    /// Does again what was undone last.
    pub fn redo(&self) {
        self.send(Command::Step(false));
    }

    /// Gives a keyword to a group, as [`Scene::thing`] names it. All photos have it that
    /// belong there, also later.
    pub fn tag(&self, thing: Thing, keyword: &str) {
        self.send(Command::Tag(thing, keyword.into()));
    }

    /// Takes a keyword away from a group.
    pub fn untag(&self, thing: Thing, value: u32) {
        self.send(Command::Untag(thing, value));
    }

    /// Changes what was merged into groups: all of these steps, or none if one is not possible.
    /// The library is backed up first. If that fails, nothing is changed either, which
    /// [`Event::MergesRefused`] tells.
    /// They can be tried before with [`Fields::apply`].
    pub fn change_merges(&self, steps: Vec<Step>) {
        self.send(Command::SaveMerges(steps));
    }

    /// Puts a group into another one, which can be new, or takes it out with `None`.
    pub fn nest(&self, value: u32, outer: Option<&str>) {
        self.send(Command::Nest(value, outer.map(str::to_owned)));
    }

    /// Gives a group a color, see [`Value::color`]. 0 takes it away.
    pub fn color_group(&self, value: u32, color: u8) {
        self.send(Command::ColorValue(value, color));
    }

    /// Makes a trip of a group, or with `None` an ordinary one again. See [`AboutTrip`].
    pub fn set_trip(&self, value: u32, trip: Option<Trip>) {
        self.send(Command::SetTrip(value, trip));
    }

    /// Puts photos into a group and makes a trip of it if it is none. Without photos, only that.
    pub fn add_to_trip(&self, photos: Vec<PhotoId>, name: &str) {
        self.send(Command::AddToTrip(photos, name.to_owned()));
    }

    /// The clock of a device showed `by` seconds too little during the days of a trip, besides
    /// what is corrected already. No file is changed.
    pub fn move_trip_clock(&self, value: u32, device: u32, by: i64) {
        self.send(Command::TripClock(value, device, by));
    }

    /// Gives a group an emblem, see [`Value::emblem`]. 0 for the one that it has by itself.
    pub fn emblem_of_group(&self, value: u32, emblem: u8) {
        self.send(Command::EmblemValue(value, emblem));
    }

    /// Takes a value away again. See [`Value::id`].
    pub fn unassign(&self, photos: Vec<PhotoId>, value: u32) {
        self.send(Command::Unassign(photos, value));
    }

    /// Takes all values of a field away. See [`Field::id`].
    pub fn clear(&self, photos: Vec<PhotoId>, field: u32) {
        self.send(Command::Clear(photos, field));
    }

    /// If the field has another value with this name, the two become one with `merge`,
    /// and nothing but an [`Event::Problem`] happens without it. Ask the user before.
    pub fn rename_value(&self, value: u32, name: &str, merge: bool) {
        self.send(Command::RenameValue(value, name.into(), merge));
    }

    /// The clock of the camera of this photo was wrong, and the photo was really taken at
    /// that time. All its photos move by as much, or only those of the same day.
    pub fn correct_clock(&self, photo: PhotoId, taken: i64, only_day: bool) {
        self.send(Command::CorrectClock(photo, taken, only_day));
    }

    /// The clock of this device was right after all.
    pub fn reset_clock(&self, device: u32) {
        self.send(Command::ResetClock(device));
    }

    /// Forgets a value. The photos stay.
    pub fn remove_value(&self, value: u32) {
        self.send(Command::RemoveValue(value));
    }

    /// Asks for the pictures for both eyes from the first of these files that has them. See
    /// [`Scene::stereo_files`].
    pub fn stereo(&self, files: Vec<PhotoId>) {
        self.send(Command::Stereo(files));
    }

    /// Asks for all files of these photos, with their RAW files.
    pub fn files(&self, view: ViewId, photos: Vec<PhotoId>) {
        self.send(Command::Files(view, photos));
    }

    /// The same as JPEG files: copies in a folder for temporary files, with what the user has
    /// changed. Those that are JPEGs already are given as they are.
    pub fn as_jpeg(&self, view: ViewId, photos: Vec<PhotoId>) {
        self.send(Command::AsJpeg(view, photos));
    }

    /// Asks for a player of a video.
    pub fn open_video(&self, video: PhotoId) {
        self.send(Command::OpenVideo(video));
    }

    pub fn locate(&self, photo: PhotoId) {
        self.send(Command::Locate(photo));
    }

    /// Keeps the notices that the user has not dismissed, for the next start.
    pub fn keep_notices(&self, text: String) {
        self.send(Command::KeepNotices(text));
    }

    /// Keeps how fast the user types, for the next start.
    pub fn keep_typing(&self, text: String) {
        self.send(Command::KeepTyping(text));
    }

    pub fn set_preferences(&self, preferences: Preferences) {
        self.send(Command::SetPreferences(preferences.into()));
    }

    /// Sends [`Event::Stats`] once a second while on. Nothing is measured while
    /// off.
    pub fn watch_stats(&self, on: bool) {
        self.send(Command::WatchStats(on));
    }

    /// Ends the recording that `memories_profile::start` began, and saves it in the
    /// folder [`PROFILES`] of the library. What was asked for before is still part of
    /// it. [`Event::Profiled`] tells where it is.
    pub fn save_profile(&self) {
        self.send(Command::SaveProfile);
    }

    /// Replaces the list of wanted images. Loads that are no longer in it are
    /// cancelled, so send the complete list whenever the view changes.
    pub fn want(&self, wants: Vec<Want>) {
        self.send(Command::Want(wants));
    }
}

impl Drop for Engine {
    /// Waits for running jobs. That usually takes about as long as decoding one photo, but
    /// longer if a drive or a driver does not answer. So do not drop it on the UI thread
    /// while there is a window.
    fn drop(&mut self) {
        self.send(Command::Quit);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
