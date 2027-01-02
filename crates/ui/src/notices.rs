//! Tells the user what is going on and what has finished: cards at the edge of
//! the main window, and optionally notifications of the operating system.

use crate::appear::ease;
use crate::appear::Scroll;
use crate::counted::counted;
use crate::icons::{self, Icon};
use crate::overlay::bytes;
use crate::review::BIN;
use crate::shape::Effect;
use crate::theme::{alpha, Tone};
use crate::widgets::{Id, Interaction, Widgets, TARGET};
use crate::workers::Workers;
use crate::Rect;
use memories_engine::{
    AboutPhotos, Background, BackupAdvice, Bring, Brought, Camera, Columns, ExportFormat, Exported,
    Folder, FolderId, LongTask, LowSpace, Pause, PhotoId, Progress, Quiet, Removed, Snapshot,
};
use std::collections::{HashMap, HashSet};
use std::mem::{discriminant, Discriminant};
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

mod activity;

pub use activity::Activity;

// How long notifications take. Everything else, also the tests, follows from these.

/// Seconds to appear, and to disappear.
const OPENING: f64 = 0.12;
const CLOSING: f64 = 0.16;
/// Seconds that a card is in view before it goes to the shelf.
const READING_TIME: f64 = 5.0;
/// The last of these, in which it fades out, unless the mouse comes to it.
const FADING: f64 = 1.2;
/// Without a touch or a move for this long, nobody is taken to be there.
const AWAY: f64 = 5.0;
/// Seconds to go up into the shelf.
const MERGE: f64 = 0.3;

/// Logical pixels.
const WIDTH: f32 = 360.0;
/// With less room, cards wait until there is more.
const NARROWEST: f32 = 240.0;
const GAP: f32 = 8.0;
const PADDING: f32 = 12.0;
const TITLE_LINE: f32 = 22.0;
const DISMISS: f32 = 88.0;
const ALL_WIDTH: f32 = 116.0;
const NEVER: &str = "Never show again";
pub(crate) const NOT_THIS: &str = "Do not notify me about this version";
pub(crate) const NOT_LATER: &str = "Do not notify me about future versions";
const NOTE_LINE: f32 = 17.0;
/// Notes are cut after this many lines.
const NOTE_LINES: usize = 5;
/// More cards than this are not in view by themselves. Older ones go to the shelf at once.
/// Critical ones and questions are beside this.
const AT_ONCE: usize = 3;
/// So many are kept in the shelf.
const HISTORY: usize = 500;
/// More different problems than this are not worth remembering.
const MAX_PROBLEMS: usize = 100;
/// So many cards of one kind lie on top of each other, until the user wants to see them all.
const STACK: usize = 3;
/// How far those below stick out, and how many do.
const EDGE: f32 = 6.0;
const EDGES: usize = 2;
/// With so many cards, one button closes all.
const MANY: usize = 2;
const DISMISS_ALL: Id = Id(FIRST.0 - 1);
/// The button that opens the shelf.
const SHELF: Id = Id(FIRST.0 - 2);
/// Below that: one button for each kind, which dismisses all of it.
const OF_KIND: Id = Id(FIRST.0 - 3);
/// Identifier of the first close button.
const FIRST: Id = crate::widgets::Id(1 << 40);
/// Added to that for the switch that silences a notice.
const SILENCE: u64 = 1 << 32;
/// Added to that for the button that shows what a notice is about.
const SHOW: u64 = 1 << 33;
const AGAIN: u64 = 1 << 34;
const LINK: u64 = 3 << 34;
/// The numbers of photos in the title and in the note.
const TITLE_LINK: u64 = 1 << 37;
const NOTE_LINK: u64 = 1 << 38;
/// Added to that for the answers about a camera.
const ALWAYS: u64 = 1 << 34;
const IGNORE: u64 = 1 << 35;
/// Added to that for the button that copies the text.
const COPY: u64 = 1 << 36;
/// Seconds for which that button says that it is done.
pub(crate) const COPIED: f64 = 1.5;

/// Seconds without work after which it has really finished: there are short
/// breaks between reading files and making thumbnails.
const SETTLE: f64 = 2.0;
/// Shorter work is not worth a card, only its result is.
const NOTEWORTHY: f64 = 1.0;
/// After this many seconds of work, the user is probably elsewhere.
const LONG: f64 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// Nothing has changed, but it is good to know.
    Info,
    Success,
    /// Something needs a look, but nothing is broken.
    Warning,
    /// Something could not be done.
    Error,
    /// The user has to look at this: it stays in view. Not for usual errors.
    Critical,
    /// A part of the program itself does not work.
    Failure,
    /// The user has to decide something.
    Question,
    /// A new version of the program.
    News,
    /// Photos of earlier years.
    Memory,
}

impl Kind {
    /// The icon tells them apart as well, for those who do not see all colors.
    const ALL: [Self; 9] = [
        Self::Critical,
        Self::Failure,
        Self::Error,
        Self::Warning,
        Self::Question,
        Self::Success,
        Self::Info,
        Self::News,
        Self::Memory,
    ];

    /// For all of a kind.
    fn plural(self) -> &'static str {
        match self {
            Self::Critical => "critical",
            Self::Failure => "failures",
            Self::Error => "errors",
            Self::Warning => "warnings",
            Self::Question => "questions",
            Self::Success => "done",
            Self::Info => "info",
            Self::News => "updates",
            Self::Memory => "memories",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Info => Icon::Note,
            Self::Success => Icon::Check,
            Self::Warning | Self::Error | Self::Critical => Icon::Warning,
            Self::Failure => Icon::Close,
            Self::Question => Icon::Help,
            Self::News => Icon::Star,
            Self::Memory => Icon::Clock,
        }
    }

    fn tone(self) -> Tone {
        match self {
            Self::Info => Tone::Gray,
            Self::Success => Tone::Green,
            Self::Warning => Tone::Orange,
            Self::Error => Tone::Red,
            Self::Critical => Tone::Crimson,
            Self::Failure => Tone::DeepRed,
            Self::Question => Tone::Blue,
            Self::News => Tone::Violet,
            Self::Memory => Tone::Gold,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub kind: Kind,
    pub title: String,
    /// May be empty.
    pub note: String,
}

/// For the operating system to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemNotice {
    pub title: String,
    pub note: String,
}

/// Names of notices in [`memories_engine::Preferences::silenced`]. Problems go by
/// their text.
const IMPORTS: &str = "import";
const FOLDERS: &str = "folders";
const ON_THIS_DAY: &str = "onthisday";
const LOW_SPACE: &str = "lowspace";
const LATER: &str = "latertrip";
const BACKUPS: &str = "backupadvice";

/// There is one card per topic, whose text changes. Those of one kind can be stacked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Topic {
    Import,
    /// Copying or moving photos into the library.
    Bring,
    Export,
    /// Making JPEG files to copy.
    Convert,
    Backup,
    /// Where backups are is not safe.
    BackupAdvice,
    Duplicates,
    Lenses,
    /// Folders whose drive is back.
    Returned,
    /// Moving duplicates to the recycle bin.
    Remove,
    Folders,
    /// By a number for its text.
    Problem(u64),
    /// The same, of what stays in view until it is dismissed.
    Critical(u64),
    /// Photos are damaged.
    Damage,
    /// Photos of this day in earlier years.
    OnThisDay,
    /// A camera or memory card, by a number for its identifier.
    Camera(u64),
    /// Photos that came later fit a trip, by the number of its group.
    Later(u32),
    /// A disk is nearly full.
    Space,
    /// The disk of the library is full, so work waits.
    Room,
    /// Work waits because the program ended too often.
    Careful,
    /// Files that are not opened any more.
    LeftOut,
    Crashed,
    /// What the user has just changed.
    Change,
    /// A new version of the program.
    Update,
    Lightroom,
    /// Pictures of several exposures.
    Merge,
    SecondDisk,
    Cleanup,
    /// A large task waits, by its number.
    Paused(u32),
}

/// What a notice offers besides closing it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Offer {
    /// This search shows what it is about.
    Search(&'static str),
    /// The notice names this file, which a search finds.
    Find(String),
    /// The photo that it is about.
    Photo(PhotoId),
    /// The same for several.
    Photos(Arc<[PhotoId]>),
    /// The photos of these files, which were just added.
    Files(Arc<[PathBuf]>),
    /// What failed for it can be tried once more.
    Again,
    Install,
    Restart,
    /// The new version is on a page of GitHub.
    Page,
    /// Photos that fit this trip are put into it.
    AddToTrip(u32),
    /// The user wants this task to go on, although it changes files.
    GoOn(u32),
    /// The rest of this task is not wanted any more.
    Stop(u32),
    /// Another folder for backups.
    BackupFolder,
}

impl Offer {
    fn of(photos: &[PhotoId]) -> Option<Self> {
        match photos {
            [] => None,
            [photo] => Some(Self::Photo(*photo)),
            all => Some(Self::Photos(all.into())),
        }
    }

    /// What its button is called, and how wide that is.
    fn button(&self) -> (&'static str, f32) {
        match self {
            Self::Again => ("Try again", 96.0),
            Self::Install => ("Install", 84.0),
            Self::Restart => ("Restart", 84.0),
            Self::Page => ("Open", 72.0),
            Self::AddToTrip(_) => ("Add", 72.0),
            Self::GoOn(_) => ("Continue", 92.0),
            Self::Stop(_) => ("Stop", 72.0),
            Self::BackupFolder => ("Choose…", 92.0),
            _ => ("Show", 72.0),
        }
    }

    /// It leads to photos.
    fn shows(&self) -> bool {
        !matches!(
            self,
            Self::Again
                | Self::Install
                | Self::Restart
                | Self::Page
                | Self::AddToTrip(_)
                | Self::GoOn(_)
                | Self::Stop(_)
                | Self::BackupFolder
        )
    }
}

/// What to do with a camera or memory card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraAnswer {
    Once,
    Always,
    Ignore,
}

/// Where a card is among others of its kind.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Own,
    /// The latest of so many, which are below it.
    Top(usize),
    Below,
}

struct Card {
    id: Id,
    topic: Topic,
    /// Stays while it closes, so that a stack goes away as one.
    place: Place,
    notice: Notice,
    /// What to silence if the user does not want to see this again. Empty if it
    /// only appears when asked for.
    names: Vec<String>,
    /// The user has switched on that it never shows again, which counts once it closes.
    never: bool,
    /// What the second button does.
    more: Option<Offer>,
    /// The photos that its note is about, if they are others than those of its title.
    also: Option<Offer>,
    /// It asks what to do with this one, and stays until that is said.
    camera: Option<Camera>,
    /// 0 is hidden, 1 completely visible.
    shown: f32,
    closing: bool,
    /// Seconds until it goes to the shelf.
    left: f64,
    /// It is on its way there, and how far.
    leaving: bool,
    away: f32,
    shelved: bool,
    /// The user has had it in view in the shelf.
    seen: bool,
    /// There was room for it in the last frame, and where.
    visible: bool,
    rect: Rect,
    /// Current and wanted height. 0 before it was drawn.
    height: [f32; 2],
    /// Seconds since its text was copied, up to [`COPIED`].
    copied: f64,
    /// It offers to try once more.
    again: bool,
    /// The new version that it is about.
    version: Option<String>,
}

/// What a large task does, at the beginning of a title.
fn deed(what: LongTask) -> &'static str {
    match what {
        LongTask::Bring(Bring::Move) => "Moving photos",
        LongTask::Bring(Bring::Gather) => "Consolidating the library",
        LongTask::Bring(_) => "Copying photos",
        LongTask::Export => "Exporting",
        LongTask::SecondDisk => "Copying to the second disk",
        LongTask::WriteTimes => "Writing dates into files",
        LongTask::RestoreTimes => "Putting old dates back",
        LongTask::WriteSideFiles => "Writing .xmp files",
        LongTask::UndoSideFiles => "Undoing .xmp files",
        LongTask::RemoveDuplicates => "Removing duplicates",
    }
}

fn thing(what: LongTask) -> &'static str {
    match what {
        LongTask::SecondDisk | LongTask::RemoveDuplicates => "file",
        _ => "photo",
    }
}

/// How many files change, in which way, and whether that can be undone.
fn question(what: LongTask, left: usize) -> String {
    match what {
        LongTask::WriteTimes => format!(
            "Write the dates of {} that are left? JPEG files change, and others get an .xmp \
             file. You can put the old dates back",
            counted(left, "photo")
        ),
        LongTask::RestoreTimes => format!(
            "Put back the old dates of {}? .xmp files that Memories made for dates are removed",
            counted(left, "file")
        ),
        LongTask::WriteSideFiles => format!(
            "Write the .xmp files of {} that are left? You can undo this",
            counted(left, "photo")
        ),
        LongTask::UndoSideFiles => format!(
            "Undo {}? Those that Memories made are removed, and others get back what they said",
            counted(left, ".xmp file")
        ),
        _ => format!(
            "Move {} that are left to the recycle bin? Another copy of each stays",
            counted(left, "duplicate")
        ),
    }
}

/// The first photo or video file that a text names, without its folders.
fn file_named(text: &str) -> Option<String> {
    let apart = |c: char| c.is_whitespace() || "\"'()[],;“”".contains(c);
    text.split(apart).find_map(|word| {
        let word = word.trim_end_matches(['.', ':', '!', '?']);
        let name = word.rsplit(['/', '\\']).next()?;
        let file = name.rfind('.').is_some_and(|dot| dot > 0);
        let known = memories_engine::is_photo(name) || memories_engine::is_video(name);
        (file && known).then(|| name.to_owned())
    })
}

/// Where a text says how many photos or files it is about, such as "3 photos".
fn number_of_photos(text: &str) -> Option<Range<usize>> {
    let mut words = text.split(' ').scan(0, |at, word| {
        let from = *at;
        *at += word.len() + 1;
        Some((from, word))
    });
    let mut number: Option<usize> = None;
    words.find_map(|(from, word)| {
        let bare = word.trim_end_matches(|c: char| c.is_ascii_punctuation());
        let nouns = ["photo", "file", "picture", "pair"];
        let singular = bare.strip_suffix('s').unwrap_or(bare);
        if let Some(start) = number.filter(|_| nouns.contains(&singular)) {
            return Some(start..from + bare.len());
        }
        let counts = word.starts_with(|c: char| c.is_ascii_digit())
            && word.chars().all(|c| c.is_ascii_digit() || ".,".contains(c));
        number = match counts || ["one", "One"].contains(&word) {
            true => Some(from),
            false => number.filter(|_| word == "new"),
        };
        None
    })
}

/// What a notice offers for the file that it names.
fn offer_for(notice: &Notice) -> Option<Offer> {
    let name = file_named(&notice.note).or_else(|| file_named(&notice.title));
    name.map(Offer::Find)
}

impl Card {
    fn new(id: Id, topic: Topic, notice: Notice, names: Vec<String>) -> Self {
        let more = offer_for(&notice);
        Self {
            id,
            topic,
            place: Place::Own,
            notice,
            names,
            never: false,
            more,
            also: None,
            again: false,
            version: None,
            camera: None,
            shown: 0.0,
            closing: false,
            left: READING_TIME,
            leaving: false,
            away: 0.0,
            shelved: false,
            seen: false,
            visible: false,
            rect: Rect::default(),
            height: [0.0; 2],
            copied: COPIED,
        }
    }

    fn goal(&self) -> f32 {
        !self.closing as u32 as f32
    }

    fn is_counting(&self) -> bool {
        let there = !self.closing && !self.shelved && !self.leaving;
        self.visible && there && !self.stays()
    }

    /// Until the user has said something about it.
    fn stays(&self) -> bool {
        matches!(self.notice.kind, Kind::Critical | Kind::Question)
    }

    /// How much can be seen of it while its time runs out.
    fn fading(&self) -> f32 {
        match self.shelved || self.stays() {
            true => 1.0,
            false => ease((self.left / FADING).clamp(0.0, 1.0) as f32),
        }
    }

    /// Goes to the shelf, with a movement if it has been seen.
    fn shelve(&mut self) {
        if self.shown == 0.0 || !self.visible {
            (self.shelved, self.leaving, self.away) = (true, false, 1.0);
        } else {
            self.leaving = true;
        }
    }

    /// Title and note, for the clipboard.
    fn text(&self) -> String {
        match &*self.notice.note {
            "" => self.notice.title.clone(),
            note => format!("{}: {note}", self.notice.title),
        }
    }
}

pub struct Notices {
    cards: Vec<Card>,
    /// What the user wants to have in the clipboard.
    to_copy: Option<String>,
    last_id: Id,
    /// Work that is going on is not told here, but in one place.
    pub workers: Workers,
    ongoing: HashMap<Topic, Ongoing>,
    quiet: Vec<Quiet>,
    outbox: Vec<SystemNotice>,
    /// Kinds of which the user wants to see each card.
    spread: HashSet<Discriminant<Topic>>,
    /// Files with which a decoder crashed since the start.
    crashed: Vec<PathBuf>,
    /// Cards that were made or changed since [`Notices::begin_news`].
    fresh: Vec<Id>,
    /// How far the button that closes all is there, and whether it should be.
    all: [f32; 2],
    /// Problems the user has seen. They are not repeated while the app runs.
    seen: HashSet<String>,
    /// The system has shown a problem since the app was last in front.
    told: bool,
    /// The user wants none at all.
    off: bool,
    /// Names of notices that are not wanted.
    pub silenced: Vec<String>,
    /// The version that the user does not want to be told about again, and whether that is so
    /// for all later ones.
    pub(crate) passed: (String, bool),
    /// What the user has just said about that.
    pub(crate) passing: Option<(String, bool)>,
    /// Those of closed cards that are not wanted any more, until they are in the settings.
    unwanted: Vec<String>,
    /// A window of the app is in front.
    pub active: bool,
    /// The second button of a notice was pressed.
    pub pressed: Option<Offer>,
    /// What the user has said about a camera.
    pub answered: Option<(Camera, CameraAnswer)>,
    /// The user does not want photos in this trip.
    pub declined: Option<u32>,
    /// The shelf is open.
    open: bool,
    /// Where it was drawn.
    area: Rect,
    scroll: Scroll,
    /// Seconds since the user has last done something.
    idle: f64,
    /// Those of the last run are here.
    restored: bool,
    /// What is to be kept has changed.
    changed: bool,
}

struct Ongoing {
    title: String,
    note: String,
    /// From 0 to 1, if that is known.
    done: Option<f32>,
}

fn camera_topic(id: &str) -> Topic {
    Topic::Camera(number_of(id))
}

fn number_of(text: &str) -> u64 {
    // As good as different for the few that anybody has.
    let step = |sum: u64, byte: u8| (sum ^ u64::from(byte)).wrapping_mul(0x100_0000_01B3);
    text.bytes().fold(0xCBF2_9CE4_8422_2325, step)
}

impl Topic {
    /// Tells the jobs apart in [`Workers`].
    fn key(&self) -> u64 {
        match self {
            Self::Import => 1,
            Self::Bring => 2,
            Self::Export => 3,
            Self::Remove => 4,
            Self::Duplicates => 5,
            Self::Lightroom => 6,
            Self::Merge => 7,
            _ => 8,
        }
    }
}

/// Added to the number of a [`Background`] there.
const QUIETLY: u64 = 100;

impl Default for Notices {
    fn default() -> Self {
        Self {
            crashed: Vec::new(),
            cards: Vec::new(),
            to_copy: None,
            last_id: FIRST,
            workers: Workers::default(),
            ongoing: HashMap::new(),
            quiet: Vec::new(),
            outbox: Vec::new(),
            spread: HashSet::new(),
            fresh: Vec::new(),
            all: [0.0; 2],
            seen: HashSet::new(),
            told: false,
            off: false,
            silenced: Vec::new(),
            passed: Default::default(),
            passing: None,
            unwanted: Vec::new(),
            active: true,
            pressed: None,
            answered: None,
            declined: None,
            open: false,
            area: Rect::default(),
            scroll: Scroll::default(),
            idle: 0.0,
            restored: false,
            changed: false,
        }
    }
}

impl Notices {
    pub fn iter(&self) -> impl Iterator<Item = &Notice> {
        let open = self.cards.iter();
        let open = open.filter(|card| !card.closing && !self.off);
        open.map(|card| &card.notice)
    }

    fn is_silenced(&self, name: &str) -> bool {
        self.silenced.iter().any(|other| other == name)
    }

    /// Whether there are notices at all. Without them nothing is collected either, so there is
    /// no shelf, and those that there were are gone.
    pub fn allow(&mut self, wanted: bool) {
        self.off = !wanted;
        if self.off {
            self.open = false;
            self.changed |= !self.cards.is_empty();
            self.cards.clear();
        }
    }

    /// The user has done something, so is there.
    pub fn used(&mut self) {
        self.idle = 0.0;
    }

    /// For tests: where the newest card in view is.
    pub fn newest(&self) -> Option<Rect> {
        let shown = |card: &&Card| card.visible && !card.closing && !card.shelved;
        self.cards.iter().rev().find(shown).map(|card| card.rect)
    }

    /// The pointer is on the open shelf.
    pub fn contains(&self, at: crate::Point) -> bool {
        self.open && !self.off && self.area.contains(at)
    }

    pub fn scroll_by(&mut self, pixels: f32) {
        self.scroll.scroll_by(pixels);
    }

    /// The list of the shelf.
    pub fn list(&mut self) -> &mut Scroll {
        &mut self.scroll
    }
    /// Photos are looked at for the cleanup page. `None` when that has ended.
    pub fn cleanup(&mut self, done: Option<[usize; 2]>) {
        let Some([done, all]) = done else {
            return self.dismiss(Topic::Cleanup);
        };
        let note = format!("{done} of {}", counted(all, "photo"));
        let share = (all > 0).then(|| done as f32 / all as f32);
        let title = "Looking for what you could do without";
        self.working(Topic::Cleanup, title, note, share);
    }

    /// Photos are compared with a second disk, or copied there. `None` when that has ended.
    pub fn second_disk(&mut self, copying: bool, done: Option<[usize; 2]>) {
        let Some([done, all]) = done else {
            return self.dismiss(Topic::SecondDisk);
        };
        let (title, what) = match copying {
            true => ("Copying to the second disk", "file"),
            false => ("Checking the second disk", "photo"),
        };
        let note = match all {
            0 => "Listing its files".to_owned(),
            _ => format!("{done} of {}", counted(all, what)),
        };
        let share = (all > 0).then(|| done as f32 / all as f32);
        self.working(Topic::SecondDisk, title, note, share);
    }

    /// Something goes on, until [`Notices::done`] or [`Notices::dismiss`].
    fn working(&mut self, topic: Topic, title: &str, note: String, done: Option<f32>) {
        let title = title.to_owned();
        self.ongoing.insert(topic, Ongoing { title, note, done });
    }

    /// `name` is for notices that come without being asked for.
    fn done(
        &mut self,
        topic: Topic,
        kind: Kind,
        title: &str,
        note: String,
        important: bool,
        name: Option<&str>,
    ) {
        self.ongoing.remove(&topic);
        if name.is_some_and(|name| self.is_silenced(name)) {
            return self.dismiss(topic);
        }
        if important {
            self.tell_system(title, &note);
        }
        let names: Vec<String> = name.map(str::to_owned).into_iter().collect();
        self.show(topic, kind, title, note, &names);
    }

    /// Something that the user has to look at. It stays until it is dismissed.
    pub fn critical(&mut self, text: &str) {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if self.off || self.seen.contains(&text) {
            return;
        }
        let title = "Your attention is necessary";
        self.tell_system(title, &text);
        let topic = Topic::Critical(number_of(&text));
        self.show(topic, Kind::Critical, title, text, &[]);
    }

    /// Photos were found to be damaged.
    pub fn damaged(&mut self, count: usize) {
        // The photo can be gone before what was found about it is stored.
        if count == 0 {
            return;
        }
        let be = if count == 1 { "is" } else { "are" };
        let title = format!("{} {be} damaged", counted(count, "photo"));
        let note = "Restore them from a backup, if you have one.";
        if self.off {
            return;
        }
        // Once, not for each photo that a check finds.
        let open = |card: &Card| card.topic == Topic::Damage && !card.closing;
        if !self.cards.iter().any(open) {
            self.tell_system(&title, note);
        }
        self.show(Topic::Damage, Kind::Critical, &title, note.into(), &[]);
        let mut cards = self.cards.iter_mut();
        if let Some(card) = cards.find(|card| card.topic == Topic::Damage && !card.closing) {
            card.more = Some(Offer::Search("is:damaged"));
        }
    }

    /// Call before what [`Notices::about`] is then called for.
    pub fn begin_news(&mut self) {
        self.fresh.clear();
    }

    /// The photos that the latest news is about. Whoever reads it gets to them by a click.
    pub fn about(&mut self, photos: &AboutPhotos) {
        let files = (!photos.files.is_empty()).then(|| Offer::Files((&*photos.files).into()));
        let done = Offer::of(&photos.done).or(files);
        let failed = Offer::of(&photos.failed);
        let fresh = std::mem::take(&mut self.fresh);
        for card in self.cards.iter_mut().filter(|c| fresh.contains(&c.id)) {
            let bad = matches!(card.notice.kind, Kind::Error | Kind::Critical);
            let (more, also) = match (done.clone(), failed.clone()) {
                (done, Some(failed)) if bad || done.is_none() => (Some(failed), None),
                both => both,
            };
            if more.is_some() {
                (card.more, card.also) = (more, also);
                self.changed = true;
            }
        }
    }

    /// Something to know of, which is no failure.
    pub fn warning(&mut self, text: &str) {
        self.problem_as(text, Kind::Warning);
    }

    /// Each problem has a card. A disk that is full is critical.
    /// A problem with one photo, which can be shown, and perhaps be tried again.
    pub fn photo_problem(&mut self, text: &str, photo: PhotoId, again: bool) {
        // It may have been told before, and then been tried again.
        let told = self.last_id;
        self.problem(text);
        if self.last_id == told {
            return;
        }
        if let Some(card) = self.cards.last_mut() {
            card.more = Some(Offer::Photo(photo));
            card.again = again;
        }
    }

    pub fn problem(&mut self, text: &str) {
        if out_of_space(text) {
            return self.critical(text);
        }
        self.problem_as(text, Kind::Error);
    }

    fn problem_as(&mut self, text: &str, usual: Kind) {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if self.off || self.is_silenced(&text) || self.seen.contains(&text) {
            return;
        }
        let topic = Topic::Problem(number_of(&text));
        let open = |card: &&Card| matches!(card.topic, Topic::Problem(_)) && !card.closing;
        let open = self.cards.iter().filter(open);
        let (count, known) = open.fold((0, false), |(count, known), card| {
            (
                count + usize::from(!card.shelved),
                known || card.topic == topic,
            )
        });
        // The same problem often concerns many photos.
        if known || count >= MAX_PROBLEMS {
            return;
        }
        // Its first sentence is the title.
        let failure = text.strip_prefix(memories_engine::ENCOUNTERED);
        let (kind, title) = match memories_engine::is_failure(&text) {
            true => (Kind::Failure, "Memories had a failure"),
            false if usual == Kind::Warning => (usual, "Be aware"),
            false => (usual, "Something went wrong"),
        };
        let text = failure.map_or_else(|| text.clone(), str::to_owned);
        self.told &= !self.active;
        if !self.told {
            self.tell_system(title, &text);
            self.told = !self.active;
        }
        let names = [text.clone()];
        self.show(topic, kind, title, text, &names);
    }

    fn show(&mut self, topic: Topic, kind: Kind, title: &str, note: String, names: &[String]) {
        if self.off {
            return;
        }
        let title = title.to_owned();
        let notice = Notice { kind, title, note };
        let names = names.to_vec();
        // A result that is in the shelf stays there as it is, and so does a critical one that
        // something less grave follows.
        let results = matches!(
            topic,
            Topic::Import
                | Topic::Bring
                | Topic::Export
                | Topic::Duplicates
                | Topic::Lenses
                | Topic::Returned
                | Topic::Remove
                | Topic::Change
                | Topic::Lightroom
                | Topic::Merge
        );
        let critical = notice.kind == Kind::Critical;
        let same = |card: &&mut Card| {
            let kept = card.shelved && results || card.notice.kind == Kind::Critical && !critical;
            card.topic == topic && !card.closing && !kept
        };
        if let Some(card) = self.cards.iter_mut().rev().find(same) {
            // The same news again does not come back into view.
            if card.notice != notice {
                (card.shelved, card.leaving, card.away) = (false, false, 0.0);
                (card.seen, card.left) = (false, READING_TIME);
                self.changed = true;
            }
            if card
                .more
                .as_ref()
                .is_none_or(|more| more.shows() && !matches!(more, Offer::Search(_)))
            {
                card.more = offer_for(&notice);
            }
            card.also = None;
            (card.notice, card.names) = (notice, names);
            self.fresh.push(card.id);
            return;
        }
        self.last_id += 1;
        self.fresh.push(self.last_id);
        self.cards
            .push(Card::new(self.last_id, topic, notice, names));
        self.changed = true;
        self.limit();
    }

    /// Sends the oldest cards to the shelf, if there are too many.
    fn limit(&mut self) {
        self.stack();
        let ordinary = |card: &&Card| {
            let beside = matches!(card.notice.kind, Kind::Critical | Kind::Question);
            let there = !card.closing && !card.shelved && !card.leaving;
            there && card.place != Place::Below && !beside
        };
        let ids: Vec<Id> = self.cards.iter().filter(ordinary).map(|c| c.id).collect();
        for id in ids.iter().take(ids.len().saturating_sub(AT_ONCE)) {
            self.shelve(*id);
        }
        let shelved = self.cards.iter().filter(|card| card.shelved).count();
        let mut over = shelved.saturating_sub(HISTORY);
        self.cards.retain(|card| {
            let drop = card.shelved && over > 0;
            over -= drop as usize;
            !drop
        });
    }

    /// A card and all below it.
    fn stack_of(&self, id: Id) -> Vec<Id> {
        let Some(top) = self.cards.iter().find(|card| card.id == id) else {
            return Vec::new();
        };
        let (kind, place) = (discriminant(&top.topic), top.place);
        let below = |card: &&Card| {
            matches!(place, Place::Top(_))
                && discriminant(&card.topic) == kind
                && card.place == Place::Below
                && !card.shelved
        };
        let mut ids: Vec<Id> = self.cards.iter().filter(below).map(|c| c.id).collect();
        ids.push(id);
        ids
    }

    fn shelve(&mut self, id: Id) {
        for id in self.stack_of(id) {
            if let Some(card) = self.cards.iter_mut().find(|card| card.id == id) {
                // Those below are not drawn, and go at once.
                card.shelve();
            }
        }
    }

    /// A new version of the program, or one that was installed. With `version`, the user can
    /// say that it was enough to tell it once.
    pub fn new_version(&mut self, title: &str, note: &str, more: Offer, version: Option<&str>) {
        self.tell_system(title, note);
        self.show(Topic::Update, Kind::News, title, note.into(), &[]);
        let mut cards = self.cards.iter_mut();
        if let Some(card) = cards.find(|card| card.topic == Topic::Update && !card.closing) {
            card.more = Some(more);
            card.version = version.map(str::to_owned);
        }
    }

    /// The new version that was told is not wanted any more.
    pub fn drop_new_version(&mut self) {
        let mut cards = self.cards.iter();
        if let Some(id) = cards.find(|card| card.topic == Topic::Update).map(|c| c.id) {
            self.close(id);
        }
    }

    /// Photos were taken on this day in earlier years. Comes once a day.
    pub fn on_this_day(&mut self, count: usize) {
        if self.is_silenced(ON_THIS_DAY) {
            return;
        }
        let note = format!("{} from earlier years", counted(count, "photo"));
        let names = [ON_THIS_DAY.to_owned()];
        self.show(Topic::OnThisDay, Kind::Memory, "On this day", note, &names);
        let mut cards = self.cards.iter_mut();
        if let Some(card) = cards.find(|card| card.topic == Topic::OnThisDay && !card.closing) {
            card.more = Some(Offer::Search("is:onthisday"));
        }
    }

    /// So many photos that came later fit each of these trips. Every one is asked about in a
    /// notice of its own, which closes when there are none any more.
    pub fn later(&mut self, trips: &[(u32, &str, usize)]) {
        let topics = self.cards.iter().filter(|card| !card.closing);
        let topics: Vec<Topic> = topics.map(|card| card.topic).collect();
        for topic in topics {
            if matches!(topic, Topic::Later(v) if !trips.iter().any(|trip| trip.0 == v)) {
                self.close_topic(topic);
            }
        }
        if self.is_silenced(LATER) {
            return;
        }
        for (value, name, count) in trips {
            let title = match count {
                1 => format!("1 new photo fits {name}"),
                count => format!("{count} new photos fit {name}"),
            };
            let note = "They are from its days and its cameras. Add them to the trip?";
            let topic = Topic::Later(*value);
            self.show(topic, Kind::Info, &title, note.into(), &[LATER.into()]);
            let mut cards = self.cards.iter_mut();
            if let Some(card) = cards.find(|card| card.topic == topic && !card.closing) {
                card.more = Some(Offer::AddToTrip(*value));
            }
        }
    }

    /// A camera or memory card with new photos was connected. Stays until the user says what to
    /// do with it, or takes it away.
    pub fn camera(&mut self, camera: Camera, count: usize) {
        if count == 0 {
            return;
        }
        let title = format!("{} on “{}”", counted(count, "new photo"), camera.name);
        let note = "Copy them into the library? Nothing on it is changed.";
        self.tell_system(&title, note);
        let topic = camera_topic(&camera.id);
        self.show(topic, Kind::Question, &title, note.into(), &[]);
        let mut cards = self.cards.iter_mut();
        if let Some(card) = cards.find(|card| card.topic == topic && !card.closing) {
            card.camera = Some(camera);
        }
    }

    pub fn camera_gone(&mut self, id: &str) {
        self.close_topic(camera_topic(id));
    }

    /// A disk is nearly full. Stays until the user closes it.
    pub fn low_space(&mut self, disk: &LowSpace) {
        if self.is_silenced(LOW_SPACE) {
            return;
        }
        let title = "The disk is nearly full";
        let note = format!(
            "Only {} of {} are free where {} is",
            bytes(disk.free),
            bytes(disk.total),
            disk.folder.display()
        );
        self.tell_system(title, &note);
        self.show(
            Topic::Space,
            Kind::Warning,
            title,
            note,
            &[LOW_SPACE.into()],
        );
    }

    /// One broken disk could take everything that the user has said about photos.
    pub fn backup_advice(&mut self, advice: &BackupAdvice) {
        if self.is_silenced(BACKUPS) {
            return;
        }
        let (title, note, offer) = match advice {
            BackupAdvice::OnlyHere => (
                "Your backups are on one disk",
                "If this disk fails, you lose your library and all its backups. Choose a second \
                 folder on another disk"
                    .into(),
                Some(Offer::BackupFolder),
            ),
            BackupAdvice::SameDisk => (
                "Both backups are on one disk",
                "The second folder for backups is on the disk of your library. If this disk \
                 fails, you lose both. Choose a folder on another disk"
                    .into(),
                Some(Offer::BackupFolder),
            ),
            BackupAdvice::Old { folder, days } => (
                "The second backup is old",
                format!(
                    "The last backup in {} is {days} days old. Connect its disk, and Memories \
                     makes the next one there",
                    folder.display()
                ),
                None,
            ),
        };
        let names = [BACKUPS.into()];
        self.show(Topic::BackupAdvice, Kind::Warning, title, note, &names);
        let mut cards = self.cards.iter_mut();
        if let Some(card) = cards.find(|c| c.topic == Topic::BackupAdvice && !c.closing) {
            card.more = offer;
        }
    }

    /// The disk of the library is full, or has space again.
    pub fn no_room(&mut self, disk: Option<&LowSpace>) {
        let Some(disk) = disk else {
            self.close_topic(Topic::Room);
            return self.confirm("The disk has space again. Memories continues its work");
        };
        let title = "The disk of your library is full";
        let note = format!(
            "Memories waits. Make some space, and it continues by itself. Only {} are free where \
             {} is",
            bytes(disk.free),
            disk.folder.display()
        );
        self.tell_system(title, &note);
        self.show(Topic::Room, Kind::Critical, title, note, &[]);
    }

    /// Large tasks that wait, for a disk or for an answer. Those that go on are not in the list
    /// any more, and need no news: what they do is told at the bottom left.
    pub fn paused(&mut self, all: &[Pause]) {
        let cards = self.cards.iter().filter(|card| !card.closing);
        let topics: Vec<Topic> = cards.map(|card| card.topic).collect();
        for topic in topics {
            if matches!(topic, Topic::Paused(id) if !all.iter().any(|own| own.id == id)) {
                self.close_topic(topic);
            }
        }
        for own in all {
            let left = match own.left {
                0 => "What is done stays".into(),
                left => format!("{} left", counted(left, thing(own.what))),
            };
            let (title, note, kind, more) = match &own.away {
                Some(_) if own.phone => (
                    format!("{} waits for the phone", deed(own.what)),
                    format!(
                        "Connect the phone and unlock it, and Memories continues by itself. {left}"
                    ),
                    Kind::Warning,
                    Offer::Stop(own.id),
                ),
                Some(away) => (
                    format!("{} waits for a disk", deed(own.what)),
                    format!(
                        "{} is not there. Connect its disk, and Memories continues by itself. \
                         {left}",
                        away.display(),
                    ),
                    Kind::Warning,
                    Offer::Stop(own.id),
                ),
                None => (
                    format!("{} was interrupted", deed(own.what)),
                    question(own.what, own.left),
                    Kind::Question,
                    Offer::GoOn(own.id),
                ),
            };
            let topic = Topic::Paused(own.id);
            self.show(topic, kind, &title, note, &[]);
            let mut cards = self.cards.iter_mut();
            if let Some(card) = cards.find(|card| card.topic == topic && !card.closing) {
                card.more = Some(more);
            }
        }
    }

    /// Work in the background waits after many crashes, or goes on.
    pub fn careful(&mut self, careful: bool) {
        if !careful {
            return self.close_topic(Topic::Careful);
        }
        let title = "Memories has stopped several times";
        let note = "Your photos are safe. To prevent this, work in the background waits now. \
                    Select Refresh library in the settings to continue it";
        self.show(Topic::Careful, Kind::Critical, title, note.into(), &[]);
    }

    /// The program ended twice while it read these.
    pub fn left_out(&mut self, files: &[PathBuf]) {
        let why = "Memories stopped two times while it read";
        self.say_left_out(Topic::LeftOut, files, why);
    }

    /// Nothing else has ended, so only this one is told.
    pub fn decoder_crashed(&mut self, file: PathBuf) {
        if !self.crashed.contains(&file) {
            self.crashed.push(file);
        }
        let files = std::mem::take(&mut self.crashed);
        let why = "Memories goes on, but a decoder crashed when it read";
        self.say_left_out(Topic::Crashed, &files, why);
        self.crashed = files;
    }

    fn say_left_out(&mut self, topic: Topic, files: &[PathBuf], why: &str) {
        let Some(first) = files.first() else { return };
        let name = first.file_name().unwrap_or_default().to_string_lossy();
        let what = match files.len() {
            1 => name.into_owned(),
            count => format!("{name} and {}", counted(count - 1, "other file")),
        };
        let title = format!("{} left out", counted(files.len(), "file"));
        let note = format!(
            "{why} {what}. It does not open {} any more. Select \
             Refresh library in the settings to try again",
            if files.len() == 1 { "it" } else { "them" }
        );
        self.show(topic, Kind::Critical, &title, note, &[]);
    }

    pub fn library_damaged(&mut self) {
        self.critical("Your library is damaged. What you change now is not saved");
    }

    /// Confirms something that is not visible otherwise.
    pub fn confirm(&mut self, title: &str) {
        self.confirm_with(title, String::new());
    }

    /// Like [`Notices::confirm`], about photos that can then be shown.
    pub fn confirm_photos(&mut self, title: &str, photos: &[PhotoId]) {
        self.begin_news();
        self.confirm(title);
        self.about(&AboutPhotos {
            done: photos.to_vec(),
            ..Default::default()
        });
    }

    /// The same for one.
    pub fn confirm_photo(&mut self, title: &str, photo: PhotoId) {
        self.confirm(title);
        let same = |card: &&mut Card| !card.closing && card.notice.title == title;
        if let Some(card) = self.cards.iter_mut().rev().find(same) {
            card.more = Some(Offer::Photo(photo));
        }
    }

    /// Says which file it is in what was confirmed about this photo.
    pub fn name_photo(&mut self, photo: PhotoId, name: &str) {
        let of = |card: &&mut Card| {
            card.topic == Topic::Change && card.more == Some(Offer::Photo(photo))
        };
        for card in self.cards.iter_mut().filter(of) {
            if card.notice.note.is_empty() {
                card.notice.note = name.to_owned();
                self.changed = true;
            }
        }
    }

    pub fn confirm_with(&mut self, title: &str, note: String) {
        self.done(Topic::Change, Kind::Success, title, note, false, None);
    }

    /// Work ended without a result worth mentioning.
    fn dismiss(&mut self, topic: Topic) {
        self.ongoing.remove(&topic);
    }

    fn close_topic(&mut self, topic: Topic) {
        for card in self.cards.iter_mut().filter(|card| card.topic == topic) {
            card.closing = true;
            self.changed = true;
        }
    }

    fn close(&mut self, id: Id) {
        if let Some(card) = self.cards.iter_mut().find(|card| card.id == id) {
            card.closing = true;
            self.changed = true;
            if matches!(card.topic, Topic::Critical(_)) {
                self.seen.insert(card.notice.note.clone());
            }
            if matches!(card.topic, Topic::Problem(_)) {
                self.seen.extend(card.names.iter().cloned());
            }
        }
    }

    pub(crate) fn close_all(&mut self) {
        let open = self.cards.iter().filter(|card| !card.closing);
        let ids: Vec<Id> = open.map(|card| card.id).collect();
        ids.into_iter().for_each(|id| self.close(id));
    }

    /// Those that are not in the shelf.
    fn close_shown(&mut self) {
        let shown = |card: &&Card| !card.closing && !card.shelved;
        let ids: Vec<Id> = self.cards.iter().filter(shown).map(|c| c.id).collect();
        ids.into_iter().for_each(|id| self.close(id));
    }

    /// Closes a card with all that are below it.
    fn close_stack(&mut self, id: Id) {
        for id in self.stack_of(id) {
            self.close(id);
        }
    }

    /// Decides which cards lie on top of each other.
    fn stack(&mut self) {
        let mut kinds: HashMap<Discriminant<Topic>, (usize, Id)> = HashMap::new();
        let stacked = |card: &&Card| !card.closing && !card.shelved;
        for card in self.cards.iter().filter(stacked) {
            let (count, last) = kinds.entry(discriminant(&card.topic)).or_default();
            (*count, *last) = (*count + 1, card.id.max(*last));
        }
        self.spread
            .retain(|kind| kinds.get(kind).is_some_and(|(count, _)| *count >= STACK));
        self.cards
            .iter_mut()
            .filter(|card| card.shelved)
            .for_each(|card| card.place = Place::Own);
        for card in self.cards.iter_mut().filter(|c| !c.closing && !c.shelved) {
            let kind = discriminant(&card.topic);
            card.place = match kinds[&kind] {
                (count, _) if count < STACK || self.spread.contains(&kind) => Place::Own,
                (count, last) if last == card.id => Place::Top(count),
                _ => Place::Below,
            };
        }
        let open = |card: &&Card| !card.closing && (self.open || !card.shelved);
        let open = self.cards.iter().filter(open).count();
        self.all[1] = (open >= MANY) as u32 as f32;
    }

    fn tell_system(&mut self, title: &str, note: &str) {
        if !self.active {
            self.outbox.push(SystemNotice {
                title: title.to_owned(),
                note: note.to_owned(),
            });
        }
    }

    /// Shows at once what turning them on means, and whether the system allows it.
    pub fn confirm_system(&mut self) {
        self.outbox.push(SystemNotice {
            title: "Notifications are on".into(),
            note: "They appear while Memories is in the background.".into(),
        });
    }

    pub fn take_copy(&mut self) -> Option<String> {
        self.to_copy.take()
    }

    pub fn take_outbox(&mut self, wanted: bool) -> Vec<SystemNotice> {
        let taken = std::mem::take(&mut self.outbox);
        if wanted {
            taken
        } else {
            Vec::new()
        }
    }

    /// The notices of the last run, as [`Notices::take_to_keep`] gave them.
    pub fn restore(&mut self, text: &str) {
        if std::mem::replace(&mut self.restored, true) {
            return;
        }
        let mut old = Vec::new();
        for line in text.lines().take(HISTORY) {
            let Some(mut card) = read_card(line) else {
                continue;
            };
            // It may have been told again already.
            let problem = matches!(card.topic, Topic::Problem(_));
            if problem && self.cards.iter().any(|new| new.topic == card.topic) {
                continue;
            }
            self.last_id += 1;
            card.id = self.last_id;
            old.push(card);
        }
        if self.off {
            // What was stored goes as well.
            self.changed |= !old.is_empty();
            return;
        }
        self.cards.splice(0..0, old);
    }

    /// All that are not dismissed, to be kept for the next start. `None` if nothing has
    /// changed, or if those of the last run are not here yet.
    pub fn take_to_keep(&mut self) -> Option<String> {
        if !self.restored || !std::mem::take(&mut self.changed) {
            return None;
        }
        let open = self.cards.iter().filter(|card| !card.closing);
        Some(open.filter_map(write_card).collect())
    }

    /// Moves everything on by the time that has passed.
    pub fn update(&mut self, seconds: f64, interaction: &Interaction) {
        self.told &= !self.active;
        self.idle += seconds;
        // Nothing goes away while the user reads or aims at it, or is not there.
        let is_used = |card: &Card| {
            let hovered = interaction.hover.is_some_and(|at| card.rect.contains(at));
            let used = [interaction.pressed, interaction.focus];
            let own = [0, SILENCE, SHOW, COPY, ALWAYS].map(|part| Some(card.id + part));
            let used = used.iter().any(|id| own.contains(id));
            card.visible && (hovered || used)
        };
        let held = !self.active || self.cards.iter().any(is_used);
        let away = self.idle >= AWAY;
        self.scroll.update(seconds);
        let step = 1.0 - (-seconds / 0.07).exp() as f32;
        let mut expired = Vec::new();
        for card in &mut self.cards {
            card.copied = (card.copied + seconds).min(COPIED);
            // It comes back, with time to read it.
            if card.is_counting() && card.left < READING_TIME / 2.0 && is_used(card) {
                card.left = READING_TIME / 2.0;
            }
            // What has begun to fade does not stay half visible.
            if card.is_counting() && !held && (!away || card.left < FADING) {
                // A frame after a long rest does not count for all of it.
                card.left -= seconds.min(0.1);
                if card.left <= 0.0 {
                    expired.push(card.id);
                }
            }
            if card.leaving {
                card.away = (card.away + (seconds / MERGE) as f32).min(1.0);
                if card.away == 1.0 {
                    (card.leaving, card.shelved) = (false, true);
                    self.changed = true;
                }
            }
            let change = if card.closing {
                -seconds / CLOSING
            } else {
                seconds / OPENING
            };
            card.shown = (card.shown + change as f32).clamp(0.0, 1.0);
            let [height, goal] = &mut card.height;
            approach(height, *goal, step, 0.5);
        }
        for id in expired {
            self.shelve(id);
        }
        // By the user or by themselves.
        for card in self.cards.iter_mut().filter(|card| card.closing) {
            if std::mem::take(&mut card.never) {
                self.unwanted.append(&mut card.names.clone());
            }
        }
        self.cards
            .retain(|card| !(card.closing && card.shown == 0.0));
        let mut ongoing: Vec<_> = self.ongoing.iter().collect();
        ongoing.sort_by_key(|(topic, _)| topic.key());
        for (topic, work) in ongoing {
            let (title, note) = (&work.title, &work.note);
            self.workers.tell(topic.key(), title, note, work.done, true);
        }
        for quiet in &self.quiet {
            let (title, note) = quietly(quiet);
            let done = (quiet.all > 0).then(|| quiet.done as f32 / quiet.all as f32);
            let key = QUIETLY + quiet.what as u64;
            self.workers.tell(key, title, &note, done, false);
        }
        self.stack();
        let [shown, goal] = &mut self.all;
        approach(shown, *goal, step, 0.01);
    }

    /// The next frame is needed at once.
    pub fn is_moving(&self) -> bool {
        self.all[0] != self.all[1]
            || self.scroll.is_coasting()
            || self.cards.iter().any(|card| {
                // What has no room does not move visibly.
                card.closing
                    || card.leaving
                    || self.active && card.is_counting() && card.left < FADING
                    || card.visible
                        && (card.shown != card.goal() || card.height[0] != card.height[1])
            })
    }

    /// Frames are needed to count the time.
    pub fn is_waiting(&self) -> bool {
        let here = self.active && self.idle < AWAY;
        let waits = |card: &Card| card.copied < COPIED || card.is_counting() && here;
        self.cards.iter().any(waits)
    }

    /// Draws the shelf and the cards below it from the top right of `area` downwards. Returns
    /// the names of notices that have closed and that the user does not want to see again.
    pub fn draw(&mut self, ui: &mut Widgets, area: Rect) -> Vec<String> {
        let s = ui.scale;
        let silence = std::mem::take(&mut self.unwanted);
        let width = (WIDTH * s).min(area.w);
        self.stack();
        let shelf = |card: &Card| !card.closing && card.shelved;
        let has_shelf = self.cards.iter().any(shelf);
        self.open &= has_shelf;
        if self.off || width < NARROWEST * s {
            self.cards.iter_mut().for_each(|card| card.visible = false);
            return silence;
        }
        let left = area.x + area.w - width;
        let mut y = area.y;
        let mut out = Drawn::default();
        let mut close_all = false;
        // The bell stays in the corner, and "Dismiss all" is beside it.
        let has_bell = has_shelf || self.cards.iter().any(|card| card.leaving);
        if self.all[0] > 0.0 {
            let wide = ALL_WIDTH * s;
            let beside = if has_bell { (TARGET + GAP) * s } else { 0.0 };
            let button = Rect::new(area.x + area.w - wide - beside, y, wide, TARGET * s);
            ui.inert = self.all[1] == 0.0;
            ui.shapes.effect(Effect {
                origin: [button.x + button.w, button.y],
                scale: 1.0,
                opacity: self.all[0],
                turn: 0.0,
            });
            ui.surface(button, 14.0);
            close_all = ui.button(DISMISS_ALL, button, None, "Dismiss all", false);
            ui.inert = false;
            ui.shapes.effect(Effect::NONE);
        }
        // The shelf is at the top, and what goes into it moves up to here.
        let side = TARGET * s;
        let header = Rect::new(area.x + area.w - side, y, side, side);
        if has_bell {
            self.draw_header(ui, header);
        }
        if has_bell || self.all[0] > 0.0 {
            y += (TARGET + GAP) * s;
        }
        if self.open {
            let view = Rect::new(left, y, width, (area.y + area.h - y).max(0.0));
            self.draw_shelf(ui, view, &mut out);
        } else {
            self.area = Rect::default();
            for card in &mut self.cards {
                if card.place == Place::Below || card.shelved {
                    card.visible = false;
                    continue;
                }
                let count = match card.place {
                    Place::Top(count) => count,
                    _ => 1,
                };
                let height = measure(ui, card, count, width);
                let mut rect = Rect::new(left, y, width, height);
                card.rect = rect;
                card.visible = rect.y + rect.h <= area.y + area.h;
                if !card.visible {
                    continue;
                }
                let (shown, away) = (ease(card.shown), ease(card.away));
                ui.inert = card.closing || card.leaving;
                rect.y += (header.y - rect.y) * away;
                ui.shapes.effect(Effect {
                    origin: [rect.x + rect.w, rect.y],
                    scale: (0.85 + 0.15 * shown) * (1.0 - 0.3 * away),
                    opacity: shown * (1.0 - away) * card.fading(),
                    turn: 0.0,
                });
                draw_card(ui, card, rect, count, None, &self.passed, &mut out);
                // Those below move up while it disappears.
                let edges = if count > 1 { EDGES } else { 0 };
                y += (card.height[0] + (edges as f32 * EDGE + GAP) * s) * shown * (1.0 - away);
            }
        }
        ui.shapes.effect(Effect::NONE);
        ui.inert = false;
        self.finish(out, close_all);
        silence
    }

    /// What has been pressed.
    fn finish(&mut self, out: Drawn, close_all: bool) {
        if let Some(id) = out.copy {
            let ids = self.stack_of(id);
            let cards = self.cards.iter().filter(|card| ids.contains(&card.id));
            let texts: Vec<String> = cards.map(Card::text).collect();
            self.to_copy = Some(texts.join("\n"));
        }
        if out.passing.is_some() {
            self.passing = out.passing;
        }
        if let Some(answer) = out.answered {
            self.answered = Some(answer);
        }
        self.pressed = out.pressed.or_else(|| self.pressed.take());
        if let Some(id) = out.closed {
            let card = self.cards.iter().find(|card| card.id == id);
            match (card.map(|c| (c.topic, c.notice.kind)), &self.pressed) {
                (Some((Topic::Later(value), _)), None) => self.declined = Some(value),
                // Whoever does not want it to go on is not asked at each start.
                (Some((Topic::Paused(id), Kind::Question)), None) => {
                    self.pressed = Some(Offer::Stop(id));
                }
                _ => {}
            }
            self.close_stack(id);
        }
        if let Some(kind) = out.kind {
            let of = |card: &&Card| !card.closing && card.notice.kind == kind;
            let ids: Vec<Id> = self.cards.iter().filter(of).map(|c| c.id).collect();
            ids.into_iter().for_each(|id| self.close(id));
        }
        if close_all {
            match self.open {
                true => self.close_all(),
                false => self.close_shown(),
            }
        }
        self.spread.extend(out.spread);
    }

    /// The bell that opens the shelf, with how much is new in it.
    fn draw_header(&mut self, ui: &mut Widgets, rect: Rect) {
        let s = ui.scale;
        ui.surface(rect, 14.0);
        let (clicked, reaction) = ui.target(SHELF, rect);
        let (rect, highlight) = ui.alive(rect, reaction);
        let ink = ui.theme.ink;
        let held = if self.open { 0.12 } else { 0.0 };
        ui.shapes
            .rounded(rect, 14.0 * s, alpha(ink, highlight + held));
        icons::draw(ui.shapes, Icon::Bell, rect.center(), 11.0 * s, 0.0, ink);
        // One number for all of it, in the color of the most serious.
        let count: usize = Kind::ALL.into_iter().map(|k| self.unseen(k)).sum();
        if let Some(worst) = Kind::ALL.into_iter().find(|k| self.unseen(*k) > 0) {
            let text = count.to_string();
            let wide = ui.text.width(&text, 11.0 * s);
            let badge = (wide + 8.0 * s).max(18.0 * s);
            let right = rect.x + rect.w - 3.0 * s;
            let middle = rect.y + 12.0 * s;
            let place = Rect::new(right - badge, middle - 9.0 * s, badge, 18.0 * s);
            ui.shapes
                .rounded(place, 9.0 * s, ui.theme.tone(worst.tone()));
            let dark = crate::theme::Color::from([0.05, 0.05, 0.08, 1.0]);
            ui.text.draw(
                ui.shapes,
                &text,
                right - (badge + wide) / 2.0,
                middle,
                11.0 * s,
                dark,
            );
        }
        if clicked {
            self.open = !self.open;
            self.scroll.rewind();
        }
    }

    fn unseen(&self, kind: Kind) -> usize {
        let new =
            |card: &&Card| !card.closing && card.shelved && !card.seen && card.notice.kind == kind;
        self.cards.iter().filter(new).count()
    }

    /// Everything that is not dismissed, newest first, in a list that scrolls.
    fn draw_shelf(&mut self, ui: &mut Widgets, view: Rect, out: &mut Drawn) {
        let s = ui.scale;
        let (gap, target) = (GAP * s, TARGET * s);
        self.area = view;
        ui.surface(view, 14.0);
        ui.clip(Some(view));
        let top = self.scroll.start(view.y);
        let mut y = top + gap;
        let kinds: Vec<Kind> = Kind::ALL
            .into_iter()
            .filter(|kind| {
                let of = |card: &Card| !card.closing && card.notice.kind == *kind;
                self.cards.iter().any(of)
            })
            .collect();
        let half = (view.w - 3.0 * gap) / 2.0;
        for (i, kind) in kinds.iter().enumerate() {
            let x = view.x + gap + (i % 2) as f32 * (half + gap);
            let rect = Rect::new(x, y + (i / 2) as f32 * (target + gap), half, target);
            let label = format!("Dismiss {}", kind.plural());
            if ui.button(OF_KIND - i as u64, rect, None, &label, false) {
                out.kind = Some(*kind);
            }
        }
        y += kinds.len().div_ceil(2) as f32 * (target + gap);
        for card in self.cards.iter_mut().rev() {
            // What is far from view keeps the height that it had.
            let near = y < view.y + view.h && y + card.height[0].max(view.h) > view.y;
            let height = match near || card.height[0] == 0.0 {
                true => measure(ui, card, 1, view.w - 2.0 * gap),
                false => card.height[0],
            };
            let rect = Rect::new(view.x + gap, y, view.w - 2.0 * gap, height);
            card.rect = rect;
            let inside = (rect.y + rect.h).min(view.y + view.h) - rect.y.max(view.y);
            card.visible = inside > 0.0;
            if card.visible {
                if inside >= (rect.h / 2.0).min(view.h / 2.0) && !card.seen {
                    card.seen = true;
                    self.changed = true;
                }
                ui.inert = card.closing;
                ui.shapes.effect(Effect {
                    origin: [rect.x + rect.w, rect.y],
                    scale: 1.0,
                    opacity: if card.closing { ease(card.shown) } else { 1.0 },
                    turn: 0.0,
                });
                draw_card(ui, card, rect, 1, Some(view), &self.passed, out);
            }
            y += height + gap;
        }
        ui.shapes.effect(Effect::NONE);
        ui.inert = false;
        ui.clip(None);
        self.scroll.end(y, view.y + view.h);
    }
}

/// What was done with the cards that were drawn.
#[derive(Default)]
struct Drawn {
    closed: Option<Id>,
    spread: Option<Discriminant<Topic>>,
    copy: Option<Id>,
    kind: Option<Kind>,
    pressed: Option<Offer>,
    answered: Option<(Camera, CameraAnswer)>,
    passing: Option<(String, bool)>,
}

fn title_of(card: &Card, count: usize) -> String {
    let stacked = count > 1;
    match card.topic {
        Topic::Problem(_) if stacked => format!("{count} things went wrong"),
        Topic::Critical(_) if stacked => format!("{count} things need your attention"),
        Topic::Camera(_) if stacked => format!("{count} cameras and cards"),
        _ => card.notice.title.clone(),
    }
}

/// A part of a line that leads somewhere.
struct Link {
    at: [f32; 2],
    size: f32,
    /// The area that can be pressed goes further up than down, so that it leaves room for the
    /// line below.
    up: bool,
}

impl Link {
    fn draw(
        self,
        ui: &mut Widgets,
        id: Id,
        line: &str,
        part: Range<usize>,
        card: Rect,
        view: Option<Rect>,
    ) -> bool {
        let s = ui.scale;
        let [x, y] = self.at;
        let before = ui.text.width(&line[..part.start], self.size * s);
        let wide = ui.text.width(&line[part], self.size * s);
        let tall = TARGET * s;
        let top = if self.up {
            y - tall + 10.0 * s
        } else {
            y - 10.0 * s
        };
        ui.shapes.clip(view);
        let place = Rect::new(x + before, top, wide.max(tall), tall);
        let clicked = ui.target(id, place).0;
        ui.shapes.clip(Some(card.within(view)));
        let under = Rect::new(x + before, y + (self.size / 2.0 + 1.5) * s, wide, 1.5 * s);
        let color = ui.theme.accent;
        ui.shapes.rounded(under, 0.0, color);
        clicked
    }
}

/// The lines of the note, and the room for buttons below it.
fn parts(ui: &mut Widgets, card: &Card, count: usize, width: f32) -> (Vec<String>, f32, f32) {
    let s = ui.scale;
    let stacked = count > 1;
    let crossed = !stacked && card.names.is_empty();
    let buttons = 1.0 + crossed as u32 as f32;
    let text_width = width - (44.0 + buttons * TARGET) * s;
    let lines = ui
        .text
        .wrapped(&card.notice.note, 13.0 * s, text_width.max(1.0), NOTE_LINES);
    let button = match card.camera {
        _ if stacked => TARGET + GAP,
        Some(_) => 2.0 * (TARGET + GAP),
        None if card.version.is_some() => 3.0 * (TARGET + GAP),
        None if card.topic == Topic::Update && card.more.is_some() => TARGET + GAP,
        None if card.names.is_empty() => 0.0,
        None => TARGET + GAP,
    };
    (lines, button, text_width)
}

/// How high the card is now, which grows and shrinks smoothly.
fn measure(ui: &mut Widgets, card: &mut Card, count: usize, width: f32) -> f32 {
    let (lines, button, _) = parts(ui, card, count, width);
    let text = TITLE_LINE + lines.len() as f32 * NOTE_LINE;
    let height = text + button + 2.0 * PADDING;
    card.height[1] = (height.max(TARGET + 4.0) * ui.scale).round();
    if card.height[0] == 0.0 {
        card.height[0] = card.height[1];
    }
    card.height[0]
}

fn draw_card(
    ui: &mut Widgets,
    card: &mut Card,
    rect: Rect,
    count: usize,
    view: Option<Rect>,
    passed: &(String, bool),
    out: &mut Drawn,
) {
    let s = ui.scale;
    let stacked = count > 1;
    let title = title_of(card, count);
    let text_x = rect.x + 44.0 * s;
    let (lines, button, text_width) = parts(ui, card, count, rect.w);
    // The number of photos leads to them: in the title, and in the note, where it can be about
    // others.
    let shown = card.more.clone().filter(|more| more.shows() && !stacked);
    let in_title = shown.as_ref().and_then(|_| number_of_photos(&title));
    let in_note = match card.also.clone().filter(|_| !stacked) {
        Some(also) => Some(also),
        None => shown.clone().filter(|_| in_title.is_none()),
    };
    let edges = if stacked { EDGES } else { 0 };
    for i in (1..=edges).rev().map(|i| i as f32) {
        let below = Rect::new(rect.x, rect.y + i * EDGE * s, rect.w, rect.h);
        let side = 1.5 * i * EDGE * s;
        let below = Rect {
            x: below.x + side,
            w: below.w - 2.0 * side,
            ..below
        };
        ui.surface(below, 14.0);
    }
    ui.surface(rect, 14.0);
    let theme = ui.theme;
    // The color says what kind of news it is, before anything is read.
    let tone = theme.tone(card.notice.kind.tone());
    ui.shapes.bordered(
        rect,
        14.0 * s,
        alpha(tone, 0.035),
        1.5 * s,
        alpha(tone, 0.9),
    );
    let icon = card.notice.kind.icon();
    // At the right, and beside the cross where that is there.
    let crossed = !stacked && card.names.is_empty();
    let title_y = rect.y + (PADDING + TITLE_LINE / 2.0) * s;
    let title_y = if lines.is_empty() && button == 0.0 {
        rect.center()[1]
    } else {
        title_y
    };
    let at = [rect.x + 24.0 * s, title_y];
    icons::draw(ui.shapes, icon, at, 8.0 * s, 0.0, tone);
    // Text does not stick out while the card grows.
    ui.shapes.clip(Some(rect.within(view)));
    ui.label(&title, text_x, title_y, text_width, 15.0, 1.0);
    // The name of the file in the text leads to it.
    let link = match card.more {
        Some(Offer::Find(_) | Offer::Photo(_)) if !stacked => file_named(&card.notice.note),
        _ => None,
    };
    // One without a button for it leads to its photo wherever it is pressed.
    // Not while there is no room to tap it, as in a very small window or while the card grows.
    let room = rect.w >= 3.0 * TARGET * s && rect.h >= TARGET * s;
    let leads = |more: &Offer| !matches!(more, Offer::Find(_));
    let whole = room && crossed && shown.as_ref().is_some_and(leads);
    if whole {
        let place = Rect {
            w: rect.w - 2.0 * TARGET * s,
            ..rect
        };
        let (clicked, reaction) = ui.target(card.id + LINK, place);
        let light = alpha(theme.ink, 0.05 * reaction.clamp(0.0, 1.0));
        ui.shapes.rounded(rect, 14.0 * s, light);
        if clicked {
            out.pressed = card.more.clone();
        }
    }
    if let Some(part) = in_title {
        let place = Link {
            at: [text_x, title_y],
            size: 15.0,
            up: true,
        };
        // Pressed anywhere else, the card leads to the same photos.
        let clicked = place.draw(ui, card.id + TITLE_LINK, &title, part, rect, view);
        if clicked && !whole {
            out.pressed = shown.clone();
        }
    }
    let mut in_note = in_note;
    for (i, line) in lines.iter().enumerate() {
        let line_y = title_y + (TITLE_LINE + (i as f32 - 0.1) * NOTE_LINE) * s;
        ui.label(line, text_x, line_y, text_width + s, 13.0, 0.8);
        let part = in_note.as_ref().and_then(|_| number_of_photos(line));
        if let (Some(part), Some(offer)) = (part, in_note.clone()) {
            in_note = None;
            let place = Link {
                at: [text_x, line_y],
                size: 13.0,
                up: false,
            };
            if place.draw(ui, card.id + NOTE_LINK, line, part, rect, view) {
                out.pressed = Some(offer);
            }
        }
        let Some((name, at)) = link
            .as_ref()
            .and_then(|n| Some((n, line.find(n.as_str())?)))
        else {
            continue;
        };
        let before = ui.text.width(&line[..at], 13.0 * s);
        let wide = ui.text.width(name, 13.0 * s);
        ui.shapes.clip(view);
        let tall = TARGET * s;
        let place = Rect::new(text_x + before, line_y - tall / 2.0, wide.max(tall), tall);
        if !whole && ui.target(card.id + LINK, place).0 {
            out.pressed = card.more.clone();
        }
        ui.shapes.clip(Some(rect.within(view)));
        let under = Rect::new(text_x + before, line_y + 8.0 * s, wide, 1.5 * s);
        let color = ui.theme.accent;
        ui.shapes.rounded(under, 0.0, color);
    }
    ui.shapes.clip(view);
    let target = TARGET * s;
    let left = rect.x + rect.w - (1.0 + crossed as u32 as f32) * target;
    let copy = match card.copied < COPIED {
        true => Icon::Check,
        false => Icon::Copy,
    };
    let button = Rect::new(left, rect.y, target, target);
    if ui.plain_button(card.id + COPY, button, copy) {
        card.copied = 0.0;
        out.copy = Some(card.id);
    }
    // How long it stays in view.
    if !card.shelved && card.notice.kind != Kind::Critical {
        let share = (card.left / READING_TIME).clamp(0.0, 1.0) as f32;
        let (inside, high) = (14.0 * s, 3.0 * s);
        let y = rect.y + rect.h - high - 2.0 * s;
        let bar = Rect::new(rect.x + inside, y, (rect.w - 2.0 * inside) * share, high);
        ui.shapes.rounded(bar, high / 2.0, alpha(tone, 0.8));
    }
    if stacked {
        let (gap, inside) = (GAP * s, PADDING * s);
        let low = rect.y + rect.h - inside - target;
        let wide = DISMISS * s;
        let right = rect.x + rect.w - inside - wide;
        let button = Rect::new(right, low, wide, target);
        if ui.button(card.id, button, None, "Dismiss", true) {
            out.closed = Some(card.id);
        }
        let button = Rect::new(right - gap - wide, low, wide, target);
        if ui.button(card.id + SHOW, button, None, "Show all", false) {
            out.spread = Some(discriminant(&card.topic));
        }
    } else if card.names.is_empty() {
        let close = Rect::new(rect.x + rect.w - target, rect.y, target, target);
        if ui.plain_button(card.id, close, Icon::Close) {
            out.closed = Some(card.id);
        }
        if let Some(more) = card.more.clone().filter(|_| card.topic == Topic::Update) {
            let (gap, inside) = (GAP * s, PADDING * s);
            let low = rect.y + rect.h - inside - target;
            let (name, wide) = more.button();
            let place = Rect::new(rect.x + rect.w - inside - wide * s, low, wide * s, target);
            if ui.button(card.id + SHOW, place, None, name, true) {
                out.pressed = Some(more);
                out.closed = Some(card.id);
            }
            if let Some(version) = &card.version {
                let row = |up: f32| {
                    let y = low - up * (target + gap);
                    Rect::new(rect.x + inside, y, rect.w - 2.0 * inside, target)
                };
                let (this, later) = (passed.0 == *version, passed.1);
                if ui.small_switch(card.id + SILENCE, row(2.0), NOT_THIS, this) {
                    let told = if this { String::new() } else { version.clone() };
                    out.passing = Some((told, later));
                }
                if ui.small_switch(card.id + ALWAYS, row(1.0), NOT_LATER, later) {
                    out.passing = Some((passed.0.clone(), !later));
                }
            }
        }
        if let Some(camera) = &card.camera {
            let (gap, inside) = (GAP * s, PADDING * s);
            let (left, wide) = (rect.x + inside, rect.w - 2.0 * inside);
            let half = (wide - gap) / 2.0;
            let low = rect.y + rect.h - inside - target;
            let up = low - gap - target;
            let mut answer = None;
            let once = Rect::new(left, up, wide, target);
            if ui.button(card.id + SHOW, once, None, "Import once", true) {
                answer = Some(CameraAnswer::Once);
            }
            let always = Rect::new(left, low, half, target);
            if ui.button(card.id + ALWAYS, always, None, "Always import", false) {
                answer = Some(CameraAnswer::Always);
            }
            let ignore = Rect::new(left + half + gap, low, half, target);
            if ui.button(card.id + IGNORE, ignore, None, "Always ignore", false) {
                answer = Some(CameraAnswer::Ignore);
            }
            if let Some(answer) = answer {
                out.answered = Some((camera.clone(), answer));
                out.closed = Some(card.id);
            }
        }
    } else {
        // From the right, so that what is pressed most is where the cross would be.
        let (gap, inside) = (GAP * s, PADDING * s);
        let y = rect.y + rect.h - inside - target;
        let mut right = rect.x + rect.w - inside;
        let mut place = |width: f32| {
            right -= width * s + gap;
            Rect::new(right + gap, y, width * s, target)
        };
        let main = card.more.is_none();
        if ui.button(card.id, place(DISMISS), None, "Dismiss", main) {
            out.closed = Some(card.id);
        }
        if let Some(more) = card.more.clone() {
            let (name, wide) = more.button();
            if ui.button(card.id + SHOW, place(wide), None, name, true) {
                out.pressed = Some(more);
                out.closed = Some(card.id);
            }
        }
        if card.again && ui.button(card.id + AGAIN, place(96.0), None, "Try again", false) {
            out.pressed = Some(Offer::Again);
            out.closed = Some(card.id);
        }
        let left = rect.x + inside;
        let switch = Rect::new(left, y, right - left, target);
        // Beside three buttons there is no room, and it is about one file only.
        if !card.again && ui.small_switch(card.id + SILENCE, switch, NEVER, card.never) {
            card.never = !card.never;
        }
    }
}

/// Topics whose notices are kept. The others are told again by the program while they hold.
const KEPT: [(Topic, &str); 13] = [
    (Topic::Damage, "damage"),
    (Topic::Update, "update"),
    (Topic::Import, "import"),
    (Topic::Bring, "bring"),
    (Topic::Export, "export"),
    (Topic::Duplicates, "duplicates"),
    (Topic::Lenses, "lenses"),
    (Topic::Returned, "returned"),
    (Topic::Remove, "remove"),
    (Topic::OnThisDay, "onthisday"),
    (Topic::Change, "change"),
    (Topic::Lightroom, "lightroom"),
    (Topic::Merge, "merge"),
];

/// Of more photos than this, the notice does not lead to them after the program was closed.
const MOST_KEPT: usize = 5_000;

/// One line, its parts apart by tabs.
fn write_card(card: &Card) -> Option<String> {
    // Its button to install or restart only works in the run that told it.
    if matches!(
        card.more,
        Some(
            Offer::Install
                | Offer::Restart
                | Offer::Page
                | Offer::GoOn(_)
                | Offer::Stop(_)
                | Offer::BackupFolder
        )
    ) {
        return None;
    }
    let topic = match card.topic {
        Topic::Problem(number) => format!("problem {number}"),
        Topic::Critical(number) => format!("critical {number}"),
        topic => KEPT.iter().find(|(kept, _)| *kept == topic)?.1.to_owned(),
    };
    let kind = Kind::ALL
        .iter()
        .position(|kind| *kind == card.notice.kind)?;
    let plain = |text: &str| {
        text.replace('\\', "\\\\")
            .replace('\t', "\\t")
            .replace('\n', "\\n")
            .replace('\r', "")
    };
    // The photos that it leads to, if they are known, and those of its note. Not very many,
    // because this is written often.
    let list = |offer: &Option<Offer>| match offer {
        Some(Offer::Photo(photo)) => photo.0.to_string(),
        Some(Offer::Photos(photos)) if photos.len() <= MOST_KEPT => {
            let photos: Vec<String> = photos.iter().map(|photo| photo.0.to_string()).collect();
            photos.join(",")
        }
        _ => String::new(),
    };
    let photo = match (list(&card.more), list(&card.also)) {
        (more, also) if also.is_empty() && more.is_empty() => String::new(),
        (more, also) if also.is_empty() => format!("\t{more}"),
        (more, also) => format!("\t{more}\t{also}"),
    };
    Some(format!(
        "{kind}\t{topic}\t{}\t{}\t{}\t{}{photo}\n",
        card.seen as u8,
        plain(&card.notice.title),
        plain(&card.notice.note),
        plain(&card.names.join("\n")),
    ))
}

fn read_card(line: &str) -> Option<Card> {
    let read = |text: &str| {
        let mut out = String::new();
        let mut letters = text.chars();
        while let Some(letter) = letters.next() {
            out.push(match letter {
                '\\' => match letters.next()? {
                    't' => '\t',
                    'n' => '\n',
                    other => other,
                },
                other => other,
            });
        }
        Some(out)
    };
    let mut parts = line.split('\t');
    let kind = *Kind::ALL.get(parts.next()?.parse::<usize>().ok()?)?;
    let topic = parts.next()?;
    let topic = match topic.split_once(' ') {
        Some(("problem", number)) => Topic::Problem(number.parse().ok()?),
        Some(("critical", number)) => Topic::Critical(number.parse().ok()?),
        _ => KEPT.iter().find(|(_, name)| *name == topic)?.0,
    };
    let seen = parts.next()? == "1";
    let title = read(parts.next()?)?;
    let note = read(parts.next()?)?;
    let names = read(parts.next()?)?;
    let names = names.lines().map(str::to_owned).collect();
    let mut card = Card::new(Id(0), topic, Notice { kind, title, note }, names);
    card.seen = seen;
    let mut list = || -> Option<Offer> {
        let photos = parts.next()?.split(',').map(|photo| photo.parse().ok());
        let photos: Vec<PhotoId> = photos.map(|p| p.map(PhotoId)).collect::<Option<_>>()?;
        Offer::of(&photos)
    };
    let (more, also) = (list(), list());
    card.more = more.or(card.more);
    card.also = also;
    if topic == Topic::Damage {
        card.more = Some(Offer::Search("is:damaged"));
    }
    if topic == Topic::OnThisDay {
        card.more = Some(Offer::Search("is:onthisday"));
    }
    // A critical one stays in view until it is dismissed.
    if kind != Kind::Critical {
        (card.shelved, card.away) = (true, 1.0);
    }
    Some(card)
}

/// Title, and how far it is.
fn quietly(quiet: &Quiet) -> (&'static str, String) {
    let title = match quiet.what {
        Background::Duplicates => "Comparing photos to find duplicates",
        Background::Faces => "Facial recognition",
        Background::Texts => "Text recognition",
        Background::Looks => "Seeing what photos show",
        Background::RawFiles => "Reading RAW files, to know them if they are moved",
        Background::Locations => "Reading where photos were taken",
        Background::Damage => "Checking photos for damage",
    };
    let note = match quiet.all {
        0 => String::new(),
        all => format!("{} of {}", quiet.done, counted(all, "photo")),
    };
    (title, note)
}

/// Moves a value towards its goal, which it reaches.
fn approach(value: &mut f32, goal: f32, step: f32, close: f32) {
    *value += (goal - *value) * step;
    if (goal - *value).abs() < close {
        *value = goal;
    }
}

/// Whether a message says that there was no room left to write, in the words of the system
/// or of the catalog.
fn out_of_space(text: &str) -> bool {
    // The numbers of the errors of each system for a full disk.
    let number = if cfg!(windows) { 112 } else { 28 };
    text.contains(&format!("(os error {number})")) || text.contains("database or disk is full")
}

#[cfg(test)]
mod tests {
    use super::*;

    const IDLE: Progress = Progress {
        bringing: [0; 2],
        merging: 0,
        exporting: [0; 2],
        converting: [0; 2],
        backing_up: false,
        removing: [0; 2],
        folders_scanning: 0,
        scanning: None,
        found: 0,
        planning: false,
        consolidating: false,
        reading: None,
        files_left: 0,
        thumbs_left: 0,
        thumbs_done: 0,
        comparing: 0,
        failed: 0,
        unreadable: Vec::new(),
        lightroom: false,
        file: String::new(),
        background: Vec::new(),
    };

    fn titles(notices: &Notices) -> Vec<&str> {
        notices.iter().map(|n| n.title.as_str()).collect()
    }

    /// What goes on, which is not told with cards.
    fn working(notices: &Notices) -> Vec<&str> {
        let all = notices.ongoing.values();
        all.map(|work| work.title.as_str()).collect()
    }

    /// The app has started and found nothing new among ten photos.
    fn started() -> (Activity, Notices) {
        let (mut activity, mut notices) = (Activity::default(), Notices::default());
        activity.count(10);
        activity.update(0.0, &IDLE, &mut notices);
        activity.update(SETTLE, &IDLE, &mut notices);
        assert!(titles(&notices).is_empty(), "starting is not news");
        assert!(activity.checked && activity.due().is_none());
        (activity, notices)
    }

    #[test]
    fn an_import_is_one_job_and_its_result_a_card() {
        let (mut activity, mut notices) = started();
        notices.active = false;
        let reading = Progress {
            files_left: 5,
            ..IDLE
        };
        activity.update(10.0, &reading, &mut notices);
        assert!(working(&notices).is_empty(), "may be over in a moment");
        activity.update(11.5, &reading, &mut notices);
        assert_eq!(working(&notices), ["Importing: reading files"]);
        assert!(titles(&notices).is_empty());
        activity.count(15);
        // A break between two kinds of work is not the end.
        activity.update(12.0, &IDLE, &mut notices);
        assert_eq!(activity.due(), Some(12.0 + SETTLE));
        assert_eq!(working(&notices), ["Importing: reading files"]);
        assert!(titles(&notices).is_empty());
        let making = Progress {
            thumbs_left: 1,
            thumbs_done: 3,
            failed: 1,
            ..IDLE
        };
        activity.update(13.0, &making, &mut notices);
        assert_eq!(notices.ongoing[&Topic::Import].done, Some(0.75));
        let idle = Progress {
            thumbs_left: 0,
            ..making
        };
        activity.update(25.0, &idle, &mut notices);
        activity.update(27.0, &idle, &mut notices);
        let all: Vec<&Notice> = notices.iter().collect();
        assert_eq!(all.len(), 1);
        assert!(working(&notices).is_empty());
        assert_eq!(all[0].kind, Kind::Warning, "one could not be read");
        assert_eq!(all[0].title, "5 photos added");
        assert_eq!(all[0].note, "1 file could not be read");
        // Only the result reaches the system, not each step.
        assert_eq!(notices.take_outbox(true).len(), 1);
    }

    #[test]
    fn news_that_arrive_together_are_counted_as_well() {
        let (mut activity, mut notices) = (Activity::default(), Notices::default());
        // The first frame took so long that the import is already over.
        activity.count(0);
        activity.count(9);
        let idle = Progress {
            thumbs_done: 9,
            ..IDLE
        };
        activity.update(0.0, &idle, &mut notices);
        activity.update(SETTLE, &idle, &mut notices);
        assert_eq!(titles(&notices), ["9 photos added"]);
        // One folder is removed and another one added.
        activity.count(2);
        activity.asked();
        activity.count(6);
        activity.update(10.0, &idle, &mut notices);
        activity.update(10.0 + SETTLE, &idle, &mut notices);
        assert_eq!(titles(&notices), ["4 photos added"]);
    }

    /// A photo that was changed gets new thumbnails, and a card would lie on top of it.
    #[test]
    fn thumbnails_made_again_are_only_told_after_long_work() {
        for (seconds, expected) in [(3.0, &[][..]), (LONG, &["Thumbnails are ready"][..])] {
            let (mut activity, mut notices) = started();
            let making = Progress {
                thumbs_left: 1,
                ..IDLE
            };
            let done = Progress {
                thumbs_done: IDLE.thumbs_done + 1,
                ..IDLE
            };
            for (now, progress) in [
                (10.0, &making),
                (10.0 + seconds, &making),
                (10.0 + seconds, &done),
                (10.0 + seconds + SETTLE, &done),
            ] {
                activity.update(now, progress, &mut notices);
            }
            assert_eq!(titles(&notices), expected, "after {seconds} s");
            assert!(working(&notices).is_empty());
        }
    }

    #[test]
    fn an_empty_result_is_only_told_to_those_who_asked() {
        let (mut activity, mut notices) = started();
        let scanning = Progress {
            folders_scanning: 1,
            ..IDLE
        };
        activity.update(10.0, &scanning, &mut notices);
        activity.update(12.0, &IDLE, &mut notices);
        activity.update(14.0, &IDLE, &mut notices);
        assert!(titles(&notices).is_empty());

        // Even if the engine was too fast to be seen working.
        activity.asked();
        activity.update(20.0, &IDLE, &mut notices);
        assert_eq!(working(&notices), ["Importing: looking for photos"]);
        activity.update(22.0, &IDLE, &mut notices);
        assert_eq!(titles(&notices), ["No new photos found"]);
    }

    #[test]
    fn folders_are_reported_once_when_they_come_and_go() {
        let folder = |offline| {
            Arc::new(vec![Folder {
                only: None,
                volume: None,
                id: FolderId(1),
                path: "/media/Holiday".into(),
                enabled: true,
                offline,
            }])
        };
        let (mut activity, mut notices) = (Activity::default(), Notices::default());
        // Not connected when the app last ran. It may be by now.
        activity.folders = folder(true);
        activity.update(0.0, &IDLE, &mut notices);
        assert!(titles(&notices).is_empty());
        activity.update(SETTLE, &IDLE, &mut notices);
        activity.update(SETTLE + 1.0, &IDLE, &mut notices);
        assert_eq!(titles(&notices), ["“Holiday” is not connected"]);
        activity.folders = folder(false);
        activity.update(10.0, &IDLE, &mut notices);
        assert_eq!(titles(&notices), ["“Holiday” has returned"]);
    }

    #[test]
    fn silenced_notices_stay_away() {
        let (mut activity, mut notices) = started();
        notices.silenced = vec![IMPORTS.into(), FOLDERS.into(), "Known".into()];
        notices.active = false;
        notices.problem("Known");
        let reading = Progress {
            files_left: 5,
            ..IDLE
        };
        activity.folders = Arc::new(vec![Folder {
            only: None,
            volume: None,
            id: FolderId(1),
            path: "/media/Holiday".into(),
            enabled: true,
            offline: true,
        }]);
        activity.update(10.0, &reading, &mut notices);
        activity.count(15);
        activity.update(30.0, &reading, &mut notices);
        assert!(titles(&notices).is_empty());
        activity.update(31.0, &IDLE, &mut notices);
        activity.update(33.0, &IDLE, &mut notices);
        assert!(titles(&notices).is_empty());
        assert!(notices.take_outbox(true).is_empty());
        // Whoever asks gets an answer.
        activity.asked();
        activity.update(40.0, &IDLE, &mut notices);
        activity.update(42.0, &IDLE, &mut notices);
        assert_eq!(titles(&notices), ["No new photos found"]);
        assert!(notices.cards[0].names.is_empty(), "nothing to silence");
    }

    #[test]
    fn the_system_is_told_only_in_the_background_and_if_wanted() {
        let mut notices = Notices::default();
        notices.problem("One");
        assert!(notices.take_outbox(true).is_empty());
        notices.active = false;
        notices.problem("Two");
        assert!(notices.take_outbox(false).is_empty());
        notices.active = true;
        notices.update(0.1, &Interaction::default());
        notices.active = false;
        notices.problem("Three");
        notices.problem("Four");
        let told = notices.take_outbox(true);
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].note, "Three");
    }

    /// Enough for whatever goes away by itself.
    const LONG_AFTER: f64 = 10.0 * (READING_TIME + AWAY);

    /// As if all that is not in the shelf had been drawn, for so many seconds.
    fn pass(notices: &mut Notices, seconds: f64, there: bool) {
        for _ in 0..(seconds * 20.0).round() as usize {
            let shown = notices.cards.iter_mut();
            shown.for_each(|card| card.visible = !card.shelved);
            if there {
                notices.used();
            }
            notices.update(0.05, &Interaction::default());
        }
    }

    fn in_view(notices: &mut Notices) -> usize {
        notices.stack();
        let in_view = |card: &&Card| {
            !card.closing && !card.shelved && !card.leaving && card.place != Place::Below
        };
        notices.cards.iter().filter(in_view).count()
    }

    fn shelved(notices: &Notices) -> usize {
        notices.cards.iter().filter(|card| card.shelved).count()
    }

    fn result(notices: &mut Notices, title: &str) {
        notices.confirm(title);
    }

    #[test]
    fn a_card_goes_to_the_shelf_when_it_has_been_read() {
        let mut notices = Notices::default();
        result(&mut notices, "Done");
        notices.problem("Broken");
        pass(&mut notices, READING_TIME / 2.0, true);
        assert_eq!((in_view(&mut notices), shelved(&notices)), (2, 0));
        pass(&mut notices, READING_TIME, true);
        assert_eq!((in_view(&mut notices), shelved(&notices)), (0, 2));
        assert_eq!(notices.unseen(Kind::Success), 1);
        assert_eq!(notices.unseen(Kind::Error), 1);
        assert_eq!(titles(&notices).len(), 2, "nothing is lost");
        assert!(!notices.is_waiting());
    }

    #[test]
    fn a_question_stays_until_it_is_answered() {
        let mut notices = Notices::default();
        let camera = Camera {
            id: "a".into(),
            name: "Card".into(),
            folders: Vec::new(),
        };
        notices.camera(camera, 1);
        pass(&mut notices, LONG_AFTER, true);
        assert_eq!(in_view(&mut notices), 1);
        notices.camera_gone("a");
        assert_eq!(in_view(&mut notices), 0);
    }

    #[test]
    fn cards_wait_while_nobody_is_there() {
        let mut notices = Notices::default();
        result(&mut notices, "Done");
        // In the background, however much the pointer moves.
        notices.active = false;
        pass(&mut notices, LONG_AFTER, true);
        assert_eq!(in_view(&mut notices), 1);
        // In front, but left alone.
        pass(&mut notices, AWAY, false);
        notices.active = true;
        pass(&mut notices, LONG_AFTER, false);
        assert_eq!(in_view(&mut notices), 1);
        assert!(!notices.is_waiting(), "no frames are drawn for nobody");
        pass(&mut notices, READING_TIME * 1.5, true);
        assert_eq!(in_view(&mut notices), 0);
    }

    #[test]
    fn only_what_is_critical_stays_and_usual_errors_are_not() {
        let (mut activity, mut notices) = started();
        notices.problem("IMG_1.jpg cannot be read");
        notices.problem("Memories had a failure. It could not load texts. Other tasks continue.");
        let partly = Brought {
            photos: 5,
            failed: 1,
            ..Default::default()
        };
        activity.brought(Bring::Copy, &partly, &mut notices);
        assert!(notices.iter().all(|notice| notice.kind != Kind::Critical));
        let nothing = Brought {
            failed: 5,
            ..Default::default()
        };
        activity.brought(Bring::Copy, &nothing, &mut notices);
        pass(&mut notices, LONG_AFTER, true);
        let left: Vec<Kind> = notices
            .cards
            .iter()
            .filter(|card| !card.shelved)
            .map(|card| card.notice.kind)
            .collect();
        assert_eq!(left, [Kind::Critical]);
    }

    #[test]
    fn too_little_space_warns_and_a_full_disk_is_critical() {
        let (mut activity, mut notices) = started();
        notices.warning("There is not enough free space to consolidate the library");
        assert_eq!(notices.cards[0].notice.kind, Kind::Warning);
        let number = if cfg!(windows) { 112 } else { 28 };
        let full = format!("a.jpg: no room (os error {number})");
        // Also if other photos came in before.
        let result = Brought {
            photos: 5,
            failed: 1,
            error: Some(full.clone()),
            ..Default::default()
        };
        activity.brought(Bring::Copy, &result, &mut notices);
        notices.problem(&format!("1 photo could not be exported: {full}"));
        notices.problem("catalog: database or disk is full");
        let cards = notices.cards.iter();
        let critical = cards.filter(|card| card.notice.kind == Kind::Critical);
        assert_eq!(critical.count(), 3);
    }

    #[test]
    fn a_full_disk_is_told_until_there_is_space() {
        let (_, mut notices) = started();
        let disk = LowSpace {
            folder: "/library".into(),
            free: 3 << 20,
            total: 1 << 30,
        };
        notices.no_room(Some(&disk));
        notices.no_room(Some(&disk));
        notices.careful(true);
        notices.left_out(&["/photos/a.mov".into(), "/photos/b.mov".into()]);
        let open = |notices: &Notices| {
            let cards = notices.cards.iter().filter(|card| !card.closing);
            let titles = cards.map(|card| card.notice.title.clone());
            titles.collect::<Vec<_>>()
        };
        let told = open(&notices);
        assert_eq!(told.len(), 3, "{told:?}");
        assert!(told.contains(&"2 files left out".into()), "{told:?}");
        notices.decoder_crashed("/photos/c.heic".into());
        assert!(open(&notices).contains(&"1 file left out".into()));
        pass(&mut notices, LONG_AFTER, true);
        assert_eq!(open(&notices).len(), 4, "they stay");
        notices.no_room(None);
        notices.careful(false);
        let told = open(&notices);
        assert!(!told.iter().any(|title| title.contains("is full")));
        assert!(told.contains(&"2 files left out".into()), "{told:?}");
    }

    #[test]
    fn a_task_that_waits_is_told_until_it_goes_on() {
        let (_, mut notices) = started();
        let waits = Pause {
            id: 3,
            what: LongTask::Bring(Bring::Copy),
            left: 12,
            away: Some("/card".into()),
            phone: false,
        };
        let asks = Pause {
            id: 4,
            what: LongTask::WriteTimes,
            left: 1,
            away: None,
            phone: false,
        };
        let phone = Pause {
            id: 5,
            phone: true,
            ..waits.clone()
        };
        notices.paused(&[phone]);
        let card = notices.cards.iter().find(|card| !card.closing).unwrap();
        assert!(card.notice.title.ends_with("waits for the phone"));
        notices.paused(&[waits, asks.clone()]);
        let open = |notices: &Notices| {
            let cards = notices.cards.iter().filter(|card| !card.closing);
            let cards = cards.map(|card| (card.notice.title.clone(), card.more.clone()));
            cards.collect::<Vec<_>>()
        };
        let told = open(&notices);
        assert_eq!(told.len(), 2, "{told:?}");
        assert!(told.contains(&(
            "Copying photos waits for a disk".into(),
            Some(Offer::Stop(3))
        )));
        notices.paused(&[asks]);
        let told = open(&notices);
        let question = "Writing dates into files was interrupted";
        assert_eq!(told, [(question.into(), Some(Offer::GoOn(4)))]);
        // Who says no is not asked again.
        let id = notices.cards.iter().find(|card| !card.closing).unwrap().id;
        let closed = Drawn {
            closed: Some(id),
            ..Default::default()
        };
        notices.finish(closed, false);
        assert_eq!(notices.pressed.take(), Some(Offer::Stop(4)));
    }

    #[test]
    fn critical_ones_stay_until_dismissed_and_after_a_restart() {
        let (mut activity, mut notices) = started();
        notices.restore("");
        notices.critical("The backup has failed: the disk is full");
        notices.damaged(2);
        let stopped = Removed {
            error: Some("no access".into()),
            ..Default::default()
        };
        activity.removed(&stopped, &mut notices);
        let partly = Brought {
            photos: 5,
            failed: 1,
            ..Default::default()
        };
        activity.brought(Bring::Gather, &partly, &mut notices);
        pass(&mut notices, LONG_AFTER, true);
        let critical = |notices: &Notices| {
            let cards = notices.cards.iter().filter(|card| !card.shelved);
            cards.filter(|c| c.notice.kind == Kind::Critical).count()
        };
        assert_eq!(critical(&notices), 4);
        let text = notices.take_to_keep().unwrap();
        let mut again = Notices::default();
        again.restore(&text);
        assert_eq!(critical(&again), 4);
        again.close_all();
        again.critical("The backup has failed: the disk is full");
        assert!(titles(&again).is_empty(), "it was read");
    }

    #[test]
    fn they_are_kept_until_they_are_dismissed() {
        let mut first = Notices::default();
        first.restore("");
        first.problem("Broken\twith\ttabs\nand lines \\ more");
        result(&mut first, "Done");
        let text = first.take_to_keep().unwrap();
        assert_eq!(first.take_to_keep(), None, "nothing has changed");
        let mut second = Notices::default();
        assert_eq!(
            second.take_to_keep(),
            None,
            "not before the old ones are here"
        );
        second.restore(&text);
        assert_eq!(
            second.iter().collect::<Vec<_>>(),
            first.iter().collect::<Vec<_>>()
        );
        assert_eq!(in_view(&mut second), 0, "they do not come into view again");
        let id = second.cards[0].id;
        second.close(id);
        let text = second.take_to_keep().unwrap();
        let mut third = Notices::default();
        third.restore(&text);
        assert_eq!(titles(&third), ["Done"]);
        third.close_all();
        assert_eq!(third.take_to_keep().as_deref(), Some(""));
        let mut broken = Notices::default();
        broken.restore("nonsense\n99\tchange\t0\ta\tb\t\n2\tproblem x\t0\ta\tb\t");
        assert!(titles(&broken).is_empty());
    }

    /// Whatever says something about photos leads to them, also after a restart.
    #[test]
    fn notices_lead_to_the_photos_that_they_are_about() {
        let part = |text: &'static str| number_of_photos(text).map(|part| &text[part]);
        for (text, expected) in [
            ("3 photos are damaged", Some("3 photos")),
            ("Lens corrected in 1 photo", Some("1 photo")),
            ("moved to the bin: 12 files, first a.jpg", Some("12 files")),
            ("Undo: Lens corrected: one photo", Some("one photo")),
            ("5 new photos on a card", Some("5 new photos")),
            ("2 folders are not connected", None),
            ("1 other file left where it was", None),
            ("Photos 3", None),
        ] {
            assert_eq!(part(text), expected, "{text}");
        }
        let ids = |ids: &[u64]| ids.iter().copied().map(PhotoId).collect::<Vec<_>>();
        let offer = |all: &[u64]| Offer::of(&ids(all));
        let mut notices = Notices::default();
        notices.restore("");
        let about = AboutPhotos {
            done: ids(&[1, 2]),
            failed: ids(&[3]),
            ..Default::default()
        };
        let result = Exported {
            done: 2,
            failed: 1,
            ..Default::default()
        };
        notices.begin_news();
        Activity::default().exported(ExportFormat::Jpeg, &result, &mut notices);
        notices.about(&about);
        notices.confirm_photos("2 photos added to Rome", &ids(&[4, 5]));
        notices.begin_news();
        notices.confirm("Something else");
        let more = |notices: &Notices| -> Vec<Option<Offer>> {
            notices.cards.iter().map(|card| card.more.clone()).collect()
        };
        // What failed, what did not, and what came after the photos of others were told.
        assert_eq!(more(&notices)[..2], [offer(&[3]), offer(&[1, 2])]);
        assert_eq!(notices.cards[1].also, offer(&[3]));
        assert_eq!(more(&notices).last(), Some(&None));
        let mut again = Notices::default();
        again.restore(&notices.take_to_keep().unwrap());
        assert_eq!(more(&again), more(&notices));
        assert_eq!(again.cards[1].also, offer(&[3]));
        // This one has a search of its own, and a card without other buttons.
        let mut notices = Notices::default();
        notices.damaged(2);
        assert_eq!(more(&notices), [Some(Offer::Search("is:damaged"))]);
    }

    #[test]
    fn what_was_copied_is_told_once_and_completely() {
        let told = |result: Brought| {
            let (mut activity, mut notices) = (Activity::default(), Notices::default());
            let progress = Progress {
                bringing: [3, 4],
                ..IDLE
            };
            activity.update(0.0, &progress, &mut notices);
            assert_eq!(notices.ongoing[&Topic::Bring].note, "3 photos left");
            activity.brought(Bring::Move, &result, &mut notices);
            activity.update(0.1, &IDLE, &mut notices);
            let texts = notices.iter().map(|n| (n.title.clone(), n.note.clone()));
            texts.collect::<Vec<_>>()
        };
        let all = told(Brought {
            photos: 2,
            known: 1,
            others: 3,
            ..Default::default()
        });
        let note = "1 were there already, 3 other files left where they were";
        assert_eq!(
            all,
            [("2 photos moved into the library".into(), note.into())]
        );
        let failed = told(Brought {
            failed: 1,
            error: Some("a.jpg: full".into()),
            ..Default::default()
        });
        assert_eq!(
            failed,
            [("1 photo could not be moved".into(), "a.jpg: full".into())]
        );
        let nothing = told(Brought::default());
        assert_eq!(nothing[0].0, "There are no photos in what you added");
    }
}

#[cfg(test)]
mod named {
    use super::*;

    #[test]
    fn a_notice_that_names_a_file_can_show_it() {
        let named = |text| file_named(text);
        let video = "There is no picture of the video clip.mp4 yet: busy.";
        assert_eq!(named(video).as_deref(), Some("clip.mp4"));
        let path = "D:\\Pictures\\2019\\IMG_1.JPG: access denied";
        assert_eq!(named(path).as_deref(), Some("IMG_1.JPG"));
        assert_eq!(
            named("IMG_1.jpg cannot be read").as_deref(),
            Some("IMG_1.jpg")
        );
        assert_eq!(named("The disk is full. See backup.zip"), None);
        assert_eq!(named(".jpg files are supported"), None);

        let mut notices = Notices::default();
        notices.problem("IMG_1.jpg cannot be read");
        let find = Some(Offer::Find("IMG_1.jpg".into()));
        assert_eq!(notices.cards[0].more, find);
    }

    /// It fades at the end of its time, unless the mouse comes to it.
    #[test]
    fn a_card_fades_out_and_comes_back_under_the_mouse() {
        let mut notices = Notices {
            active: true,
            ..Notices::default()
        };
        notices.confirm_photo("Photo added to Rome", PhotoId(7));
        notices.name_photo(PhotoId(7), "a.jpg");
        assert_eq!(notices.cards[0].notice.note, "a.jpg");
        let rect = Rect::new(0.0, 0.0, 100.0, 50.0);
        (notices.cards[0].visible, notices.cards[0].rect) = (true, rect);
        let mut hand = Interaction::default();
        for _ in 0..1000 {
            if notices.cards[0].left <= FADING / 2.0 {
                break;
            }
            notices.used();
            notices.update(0.05, &hand);
        }
        assert!(notices.cards[0].fading() < 1.0 && notices.is_moving());
        hand.hover = Some([50.0, 25.0]);
        notices.update(0.05, &hand);
        assert_eq!(notices.cards[0].fading(), 1.0);
        hand.hover = None;
        for _ in 0..(2.0 * READING_TIME / 0.05) as usize {
            notices.used();
            notices.update(0.05, &hand);
        }
        assert!(notices.cards[0].shelved);
    }

    #[test]
    fn a_failure_with_a_photo_shows_it_and_can_be_tried_again() {
        let mut notices = Notices::default();
        let text = "Memories had a failure. It could not read the text in a.jpg.";
        notices.photo_problem(text, PhotoId(7), true);
        assert_eq!(notices.cards[0].more, Some(Offer::Photo(PhotoId(7))));
        assert!(notices.cards[0].again);
        // Also after the next start.
        let kept = write_card(&notices.cards[0]).unwrap();
        let read = read_card(kept.trim_end_matches('\n')).unwrap();
        assert_eq!(read.more, Some(Offer::Photo(PhotoId(7))));
    }
}
