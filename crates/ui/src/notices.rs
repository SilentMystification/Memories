//! Tells the user what is going on and what has finished: cards at the edge of
//! the main window, and optionally notifications of the operating system.

use crate::appear::ease;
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
    Background, Bring, Brought, Camera, ExportFormat, Exported, Folder, FolderId, LowSpace,
    Progress, Quiet, Removed, Snapshot,
};
use std::collections::{HashMap, HashSet};
use std::mem::{discriminant, Discriminant};
use std::sync::Arc;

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
const NOTE_LINE: f32 = 17.0;
/// Notes are cut after this many lines.
const NOTE_LINES: usize = 5;
/// Seconds to appear, and to disappear.
const OPENING: f64 = 0.24;
const CLOSING: f64 = 0.16;
/// Seconds that a card is in view before it goes to the shelf.
const READING_TIME: f64 = 10.0;
/// Without a touch or a move for this long, nobody is taken to be there.
const AWAY: f64 = 5.0;
/// Seconds to go up into the shelf.
const MERGE: f64 = 0.3;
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
    /// A disk is nearly full.
    Space,
    /// What the user has just changed.
    Change,
    /// A new version of the program.
    Update,
    Lightroom,
    /// Pictures of several exposures.
    Merge,
}

/// What a notice offers besides closing it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Offer {
    /// This search shows what it is about.
    Search(&'static str),
    Install,
    Restart,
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
}

impl Card {
    fn new(id: Id, topic: Topic, notice: Notice, names: Vec<String>) -> Self {
        Self {
            id,
            topic,
            place: Place::Own,
            notice,
            names,
            never: false,
            more: None,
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
        self.visible && there && self.notice.kind != Kind::Critical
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
    /// Those of closed cards that are not wanted any more, until they are in the settings.
    unwanted: Vec<String>,
    /// A window of the app is in front.
    pub active: bool,
    /// The second button of a notice was pressed.
    pub pressed: Option<Offer>,
    /// What the user has said about a camera.
    pub answered: Option<(Camera, CameraAnswer)>,
    /// The shelf is open.
    open: bool,
    /// Where it was drawn.
    area: Rect,
    scroll: f32,
    overflow: f32,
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
            cards: Vec::new(),
            to_copy: None,
            last_id: FIRST,
            workers: Workers::default(),
            ongoing: HashMap::new(),
            quiet: Vec::new(),
            outbox: Vec::new(),
            spread: HashSet::new(),
            all: [0.0; 2],
            seen: HashSet::new(),
            told: false,
            off: false,
            silenced: Vec::new(),
            unwanted: Vec::new(),
            active: true,
            pressed: None,
            answered: None,
            open: false,
            area: Rect::default(),
            scroll: 0.0,
            overflow: 0.0,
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

    /// The pointer is on the open shelf.
    pub fn contains(&self, at: crate::Point) -> bool {
        self.open && !self.off && self.area.contains(at)
    }

    pub fn scroll_by(&mut self, pixels: f32) {
        self.scroll = (self.scroll + pixels).clamp(0.0, self.overflow);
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

    /// Something to know of, which is no failure.
    pub fn warning(&mut self, text: &str) {
        self.problem_as(text, Kind::Warning);
    }

    /// Each problem has a card. A disk that is full is critical.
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
            (card.notice, card.names) = (notice, names);
            return;
        }
        self.last_id += 1;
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

    /// A new version of the program, or one that was installed.
    pub fn new_version(&mut self, title: &str, note: &str, more: Option<Offer>) {
        self.tell_system(title, note);
        self.show(Topic::Update, Kind::News, title, note.into(), &[]);
        let mut cards = self.cards.iter_mut();
        if let Some(card) = cards.find(|card| card.topic == Topic::Update && !card.closing) {
            card.more = more;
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

    /// Confirms something that is not visible otherwise.
    pub fn confirm(&mut self, title: &str) {
        self.confirm_with(title, String::new());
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
        let held = !self.active
            || self.idle >= AWAY
            || self.cards.iter().any(|card| {
                let hovered = interaction.hover.is_some_and(|at| card.rect.contains(at));
                let used = [interaction.pressed, interaction.focus];
                let own = [card.id, card.id + SILENCE, card.id + SHOW, card.id + COPY].map(Some);
                let used = used.iter().any(|id| own.contains(id));
                card.visible && (hovered || used)
            });
        let step = 1.0 - (-seconds / 0.07).exp() as f32;
        let mut expired = Vec::new();
        for card in &mut self.cards {
            card.copied = (card.copied + seconds).min(COPIED);
            if card.is_counting() && !held {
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
            || self.cards.iter().any(|card| {
                // What has no room does not move visibly.
                card.closing
                    || card.leaving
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
        let mut taken = 0.0;
        if self.all[0] > 0.0 {
            let wide = ALL_WIDTH * s;
            let button = Rect::new(area.x + area.w - wide, y, wide, TARGET * s);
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
            taken = (ALL_WIDTH + GAP) * s * self.all[0];
        }
        // The shelf is at the top, and what goes into it moves up to here.
        let header = Rect::new(left, y, width - taken, TARGET * s);
        let leaving = self.cards.iter().any(|card| card.leaving);
        if has_shelf || leaving {
            self.draw_header(ui, header);
        }
        if has_shelf || leaving || self.all[0] > 0.0 {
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
                    opacity: shown * (1.0 - away),
                    turn: 0.0,
                });
                draw_card(ui, card, rect, count, None, &mut out);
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
        if let Some(answer) = out.answered {
            self.answered = Some(answer);
        }
        self.pressed = out.pressed.or(self.pressed);
        if let Some(id) = out.closed {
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

    /// The button that opens the shelf, with how many of each kind are new in it.
    fn draw_header(&mut self, ui: &mut Widgets, rect: Rect) {
        let s = ui.scale;
        ui.surface(rect, 14.0);
        let (clicked, reaction) = ui.target(SHELF, rect);
        let (rect, highlight) = ui.alive(rect, reaction);
        let ink = ui.theme.ink;
        ui.shapes.rounded(rect, 14.0 * s, alpha(ink, highlight));
        let middle = rect.center()[1];
        let icon = if self.open { Icon::Up } else { Icon::Down };
        icons::draw(
            ui.shapes,
            icon,
            [rect.x + 20.0 * s, middle],
            7.0 * s,
            0.0,
            ink,
        );
        let mut right = rect.x + rect.w - 8.0 * s;
        for kind in Kind::ALL.into_iter().rev() {
            let count = self.unseen(kind);
            if count == 0 {
                continue;
            }
            let text = count.to_string();
            let wide = ui.text.width(&text, 12.0 * s);
            let badge = (wide + 10.0 * s).max(20.0 * s);
            right -= badge;
            let place = Rect::new(right, middle - 10.0 * s, badge, 20.0 * s);
            let tone = ui.theme.tone(kind.tone());
            ui.shapes.rounded(place, 10.0 * s, tone);
            let dark = crate::theme::Color::from([0.05, 0.05, 0.08, 1.0]);
            ui.text.draw(
                ui.shapes,
                &text,
                right + (badge - wide) / 2.0,
                middle,
                12.0 * s,
                dark,
            );
            right -= 4.0 * s;
        }
        let room = right - (rect.x + 36.0 * s);
        if room >= ui.text.width("Notifications", 14.0 * s) {
            ui.label("Notifications", rect.x + 36.0 * s, middle, room, 14.0, 0.9);
        }
        if clicked {
            self.open = !self.open;
            self.scroll = 0.0;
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
        self.scroll = self.scroll.clamp(0.0, self.overflow);
        let top = view.y - self.scroll;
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
                draw_card(ui, card, rect, 1, Some(view), out);
            }
            y += height + gap;
        }
        ui.shapes.effect(Effect::NONE);
        ui.inert = false;
        ui.clip(None);
        self.overflow = (y - top - view.h).max(0.0);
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
}

/// The part of `rect` that is inside of the view.
fn within(rect: Rect, view: Option<Rect>) -> Rect {
    let Some(view) = view else {
        return rect;
    };
    let (x, y) = (rect.x.max(view.x), rect.y.max(view.y));
    let right = (rect.x + rect.w).min(view.x + view.w);
    let low = (rect.y + rect.h).min(view.y + view.h);
    Rect::new(x, y, (right - x).max(0.0), (low - y).max(0.0))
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
    out: &mut Drawn,
) {
    let s = ui.scale;
    let stacked = count > 1;
    let title = title_of(card, count);
    let text_x = rect.x + 44.0 * s;
    let (lines, button, text_width) = parts(ui, card, count, rect.w);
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
    ui.shapes.clip(Some(within(rect, view)));
    ui.label(&title, text_x, title_y, text_width, 15.0, 1.0);
    for (i, line) in lines.iter().enumerate() {
        let line_y = title_y + (TITLE_LINE + (i as f32 - 0.1) * NOTE_LINE) * s;
        ui.label(line, text_x, line_y, text_width + s, 13.0, 0.8);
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
            if ui.button(card.id + IGNORE, ignore, None, "Ignore device", false) {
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
        if let Some(more) = card.more {
            let (name, wide) = match more {
                Offer::Search(_) => ("Show", 72.0),
                Offer::Install => ("Install", 84.0),
                Offer::Restart => ("Restart", 84.0),
            };
            if ui.button(card.id + SHOW, place(wide), None, name, true) {
                out.pressed = Some(more);
                out.closed = Some(card.id);
            }
        }
        let left = rect.x + inside;
        let switch = Rect::new(left, y, right - left, target);
        if ui.small_switch(card.id + SILENCE, switch, NEVER, card.never) {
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

/// One line, its parts apart by tabs.
fn write_card(card: &Card) -> Option<String> {
    // Its button to install or restart only works in the run that told it.
    if matches!(card.more, Some(Offer::Install | Offer::Restart)) {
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
    Some(format!(
        "{kind}\t{topic}\t{}\t{}\t{}\t{}\n",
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

/// Turns the engine's numbers into notices about work and folders.
pub struct Activity {
    /// Reading files and making thumbnails, including short breaks.
    import: Option<Import>,
    /// Photos in the library.
    photos: usize,
    /// Those the user knows about, once the library has been read. Not taken when
    /// an import starts: news arrive in batches, and the first photos may come
    /// together with the news of the start.
    photos_told: Option<usize>,
    thumbs_told: usize,
    folders: Arc<Vec<Folder>>,
    /// Folders that the user was told are not connected.
    offline: HashSet<FolderId>,
    /// The first look at the folders has finished. What is known about them
    /// before that is from the last time the app ran.
    checked: bool,
    /// Most photos left to compare in the running search for duplicates.
    comparing: usize,
    /// Photos are being copied or moved.
    bringing: bool,
    /// Photos are being exported.
    exporting: bool,
    /// JPEG files are being made.
    converting: bool,
    /// Duplicates are being removed.
    removing: bool,
}

struct Import {
    /// Set by the first update.
    started: Option<f64>,
    idle_since: Option<f64>,
    /// The user waits for the result.
    asked: bool,
    /// Has a card.
    shown: bool,
}

impl Import {
    fn new(asked: bool) -> Self {
        Self {
            started: None,
            idle_since: None,
            asked,
            shown: false,
        }
    }
}

impl Default for Activity {
    fn default() -> Self {
        Self {
            // The engine looks at all folders when it starts.
            import: Some(Import::new(false)),
            photos: 0,
            photos_told: None,
            thumbs_told: 0,
            folders: Default::default(),
            offline: HashSet::new(),
            checked: false,
            comparing: 0,
            bringing: false,
            exporting: false,
            converting: false,
            removing: false,
        }
    }
}

impl Activity {
    /// The user started looking for photos.
    pub fn asked(&mut self) {
        let import = self.import.get_or_insert_with(|| Import::new(true));
        import.asked = true;
        // Counts again from now, as the engine may not have started yet.
        import.idle_since = None;
    }

    /// Something else is reported instead of an empty result.
    pub fn failed(&mut self) {
        if let Some(import) = &mut self.import {
            import.asked = false;
        }
    }

    pub fn library(&mut self, snapshot: &Snapshot) {
        self.count(snapshot.photos.len());
        self.folders = snapshot.folders.clone();
    }

    fn count(&mut self, photos: usize) {
        self.photos = photos;
        // Fewer after a folder was removed.
        self.photos_told = Some(self.photos_told.map_or(photos, |told| told.min(photos)));
    }

    pub fn brought(&mut self, how: Bring, result: &Brought, notices: &mut Notices) {
        self.bringing = false;
        let done = if matches!(how, Bring::Move | Bring::Gather) {
            "moved"
        } else {
            "copied"
        };
        let error = result.error.as_deref().unwrap_or_default();
        let what = counted(result.failed, "photo");
        let failed = format!("{what} could not be {done}");
        // An import of which nothing came in needs the user. One photo among many does not.
        // So does a consolidation that has not copied everything.
        if result.failed > 0 && (result.photos == 0 || how == Bring::Gather) {
            let note = error.to_owned();
            let title = &failed;
            return notices.done(Topic::Bring, Kind::Critical, title, note, true, None);
        }
        if result.failed > 0 {
            notices.problem(&format!("{failed}: {error}"));
        }
        let mut notes = Vec::new();
        let title = match (result.photos, result.known) {
            (0, 0) if how == Bring::Gather => "All photos are in the library".to_owned(),
            (0, 0) => "There are no photos in what you added".to_owned(),
            (0, _) => "All photos are in the library already".to_owned(),
            (new, known) => {
                if known > 0 {
                    notes.push(format!("{known} were there already"));
                }
                format!("{} {done} into the library", counted(new, "photo"))
            }
        };
        match result.others {
            0 => {}
            1 => notes.push("1 other file left where it was".into()),
            n => notes.push(format!("{n} other files left where they were")),
        }
        let note = notes.join(", ");
        let kind = match result.photos {
            _ if result.failed > 0 => Kind::Warning,
            0 if how != Bring::Gather => Kind::Info,
            _ => Kind::Success,
        };
        notices.done(Topic::Bring, kind, &title, note, true, None);
    }

    /// Numbers of photos: corrected, with an unknown lens, and corrected by their file.
    pub fn lenses_corrected(&self, counts: [usize; 3], notices: &mut Notices) {
        let [corrected, unknown, already] = counts;
        let title = match corrected {
            0 => "No lens was corrected".to_owned(),
            _ => format!("Lens corrected in {}", counted(corrected, "photo")),
        };
        let mut note = Vec::new();
        if unknown > 0 {
            note.push(format!(
                "Not known: the lens of {}",
                counted(unknown, "photo")
            ));
        }
        if already > 0 {
            let photos = counted(already, "photo");
            note.push(format!("Done before with numbers from the file: {photos}"));
        }
        let kind = if corrected > 0 {
            Kind::Success
        } else {
            Kind::Info
        };
        notices.done(Topic::Lenses, kind, &title, note.join(" · "), true, None);
    }

    pub fn exported(&mut self, format: ExportFormat, result: &Exported, notices: &mut Notices) {
        self.exporting = false;
        if result.failed > 0 {
            let error = result.error.as_deref().unwrap_or_default();
            let what = counted(result.failed, "photo");
            notices.problem(&format!("{what} could not be exported: {error}"));
        }
        if result.done == 0 {
            return notices.dismiss(Topic::Export);
        }
        let title = format!(
            "{} exported as {}",
            counted(result.done, "photo"),
            format.name()
        );
        let note = result.folder.display().to_string();
        let kind = match result.failed {
            0 => Kind::Success,
            _ => Kind::Warning,
        };
        notices.done(Topic::Export, kind, &title, note, true, None);
    }

    pub fn removed(&mut self, result: &Removed, notices: &mut Notices) {
        self.removing = false;
        if let Some(error) = &result.error {
            notices.critical(&format!("Removing duplicates stopped: {error}"));
        }
        let moved = format!("{} moved to the {BIN}", counted(result.files, "file"));
        let mut notes = Vec::new();
        if result.files > 0 {
            notes.push(bytes(result.bytes));
        }
        if result.interrupted {
            notes.push("Removing duplicates was interrupted and does not go on".into());
        }
        if let Some(why) = result.skipped.first() {
            let stay = counted(result.skipped.len(), "file");
            notes.push(format!("not moved because of doubt: {stay}, first {why}"));
        }
        if result.files + result.skipped.len() == 0 && !result.interrupted {
            return notices.dismiss(Topic::Remove);
        }
        let kind = match result.error.is_some() || result.interrupted || !result.skipped.is_empty()
        {
            true => Kind::Warning,
            false => Kind::Success,
        };
        notices.done(Topic::Remove, kind, &moved, notes.join(" · "), true, None);
    }

    pub fn duplicates_found(&mut self, count: usize, possible: usize, notices: &mut Notices) {
        self.comparing = 0;
        let title = match count {
            0 => "No duplicates found".to_owned(),
            _ => format!("{} with duplicates", counted(count, "picture")),
        };
        let note = match possible {
            0 => String::new(),
            _ => format!(
                "{} may be the same picture. You decide with \"Possible duplicates\" in the settings",
                counted(possible, "pair")
            ),
        };
        let kind = if count > 0 { Kind::Success } else { Kind::Info };
        notices.done(Topic::Duplicates, kind, &title, note, true, None);
    }

    /// When the next update is due without news.
    pub fn due(&self) -> Option<f64> {
        let import = self.import.as_ref()?;
        import.idle_since.map(|since| since + SETTLE)
    }

    pub fn update(&mut self, now: f64, progress: &Progress, notices: &mut Notices) {
        notices.quiet.clone_from(&progress.background);
        self.update_import(now, progress, notices);
        let named = |rest: String| named(progress, rest);
        // Its parts are told as one job, also those between them.
        let consolidating = "Consolidating the library";
        let [left, all] = progress.bringing;
        let waits = left == 0 && progress.removing[0] == 0;
        if progress.consolidating && waits {
            self.bringing = true;
            let note = "looking for what to move".into();
            notices.working(Topic::Bring, consolidating, note, None);
        } else if left > 0 {
            self.bringing = true;
            let done = 1.0 - left as f32 / all.max(1) as f32;
            let note = if progress.planning {
                match progress.found {
                    0 => "looking through what you added".into(),
                    found => format!("{} found so far", counted(found, "photo")),
                }
            } else {
                named(format!("{} left", counted(left, "photo")))
            };
            let done = (!progress.planning).then_some(done);
            let title = match progress.consolidating {
                true => consolidating,
                false => "Adding to the library",
            };
            notices.working(Topic::Bring, title, note, done);
        } else if std::mem::take(&mut self.bringing) {
            notices.dismiss(Topic::Bring);
        }
        // One photo is made before there is anything to watch.
        let [left, all] = progress.converting;
        if left > 0 && all > 1 {
            self.converting = true;
            let done = (all - left) as f32 / all as f32;
            let note = format!("{} of {}", all - left, counted(all, "photo"));
            notices.working(Topic::Convert, "Making JPEG files", note, Some(done));
        } else if std::mem::take(&mut self.converting) {
            notices.dismiss(Topic::Convert);
        }
        let [left, all] = progress.exporting;
        if left > 0 {
            self.exporting = true;
            let done = 1.0 - left as f32 / all.max(1) as f32;
            let note = named(format!("{} left", counted(left, "photo")));
            notices.working(Topic::Export, "Exporting", note, Some(done));
        } else if std::mem::take(&mut self.exporting) {
            notices.dismiss(Topic::Export);
        }
        let [left, all] = progress.removing;
        if left > 0 {
            self.removing = true;
            let done = 1.0 - left as f32 / all.max(1) as f32;
            let note = named(format!("{} left", counted(left, "file")));
            let title = match progress.consolidating {
                true => "Consolidating: removing duplicates",
                false => "Removing duplicates",
            };
            notices.working(Topic::Remove, title, note, Some(done));
        } else if std::mem::take(&mut self.removing) {
            notices.dismiss(Topic::Remove);
        }
        if progress.comparing > 0 {
            self.comparing = self.comparing.max(progress.comparing);
            let left = progress.comparing;
            // The first number is only a sign that the search has started.
            let known = self.comparing > 1;
            let note = known.then(|| format!("{} left", counted(left, "photo")));
            let done = known.then(|| 1.0 - left as f32 / self.comparing as f32);
            let title = "Looking for duplicates";
            let note = note.unwrap_or_default();
            notices.working(Topic::Duplicates, title, note, done);
        } else if std::mem::take(&mut self.comparing) > 0 {
            notices.dismiss(Topic::Duplicates);
        }
        match progress.backing_up {
            true => notices.working(Topic::Backup, "Making a backup", String::new(), None),
            false => notices.dismiss(Topic::Backup),
        }
        match progress.lightroom {
            true => {
                let title = "Reading the Lightroom catalog";
                notices.working(Topic::Lightroom, title, String::new(), None);
            }
            false => notices.dismiss(Topic::Lightroom),
        }
        match progress.merging {
            0 => notices.dismiss(Topic::Merge),
            count => {
                let note = format!("{} left", counted(count, "picture"));
                notices.working(Topic::Merge, "Merging exposures", note, None);
            }
        }
        if self.checked {
            self.update_folders(notices);
        }
    }

    fn update_import(&mut self, now: f64, progress: &Progress, notices: &mut Notices) {
        let left = progress.files_left + progress.thumbs_left;
        let busy = left + progress.folders_scanning > 0;
        if busy && self.import.is_none() {
            self.import = Some(Import::new(false));
        }
        let Some(import) = &mut self.import else {
            return;
        };
        let started = *import.started.get_or_insert(now);
        if busy {
            import.idle_since = None;
        } else {
            let since = *import.idle_since.get_or_insert(now);
            if now - since >= SETTLE {
                self.finish_import(now, progress, notices);
                return;
            }
        }
        let thumbs = progress.thumbs_done.saturating_sub(self.thumbs_told);
        import.shown |= import.asked || (left > 0 && now - started >= NOTEWORTHY);
        if !import.shown {
            return;
        }
        let named = |rest: String| named(progress, rest);
        let inside = |id: Option<FolderId>| {
            let folder = self.folders.iter().find(|folder| Some(folder.id) == id);
            let name = folder.and_then(|folder| folder.path.file_name());
            name.map_or(String::new(), |name| {
                format!(" in “{}”", name.to_string_lossy())
            })
        };
        let (title, note, done) = if progress.files_left > 0 {
            let left = counted(progress.files_left, "file");
            let note = named(format!("{left} left{}", inside(progress.reading)));
            ("Importing: reading files", note, None)
        } else if progress.folders_scanning > 0 || !busy {
            let place = inside(progress.scanning);
            let note = match progress.found {
                0 => place.trim_start().to_owned(),
                found => format!("{found} found so far{place}"),
            };
            ("Importing: looking for photos", note, None)
        } else {
            let left = progress.thumbs_left;
            let done = thumbs as f32 / (thumbs + left) as f32;
            let note = named(format!("{left} left"));
            ("Importing: making thumbnails", note, Some(done))
        };
        // Keep the last text during short breaks.
        if busy || import.asked && thumbs == 0 {
            notices.working(Topic::Import, title, note, done);
        }
    }

    fn finish_import(&mut self, now: f64, progress: &Progress, notices: &mut Notices) {
        self.checked = true;
        let Some(import) = self.import.take() else {
            return;
        };
        let added = self.photos - self.photos_told.unwrap_or(self.photos);
        self.photos_told = self.photos_told.map(|_| self.photos);
        let thumbs = progress.thumbs_done > self.thumbs_told;
        self.thumbs_told = progress.thumbs_done;
        let title = if added > 0 {
            format!("{} added", counted(added, "photo"))
        } else if import.asked {
            "No new photos found".into()
        } else if import.shown && thumbs {
            "Thumbnails are ready".into()
        } else {
            return notices.dismiss(Topic::Import);
        };
        let note = match progress.failed {
            0 => String::new(),
            failed => format!("{} could not be read", counted(failed, "file")),
        };
        let lasted = now - import.started.unwrap_or(now);
        let important = import.asked || lasted >= LONG;
        let name = (!import.asked).then_some(IMPORTS);
        let kind = match added {
            _ if progress.failed > 0 => Kind::Warning,
            0 => Kind::Info,
            _ => Kind::Success,
        };
        notices.done(Topic::Import, kind, &title, note, important, name);
    }

    fn update_folders(&mut self, notices: &mut Notices) {
        let offline: HashSet<FolderId> = {
            let folders = self.folders.iter().filter(|folder| folder.offline);
            folders.map(|folder| folder.id).collect()
        };
        if offline == self.offline {
            return;
        }
        let new = offline.iter().any(|id| !self.offline.contains(id));
        let old = std::mem::replace(&mut self.offline, offline);
        let name = |ids: &HashSet<FolderId>| {
            let folder = self.folders.iter().find(|folder| ids.contains(&folder.id));
            let path = folder.map(|folder| &folder.path)?;
            let name = path.file_name().unwrap_or(path.as_os_str());
            Some(name.to_string_lossy().into_owned())
        };
        let back: HashSet<FolderId> = old.difference(&self.offline).copied().collect();
        // It can also have been removed from the library.
        if let Some(name) = name(&back) {
            let known = |id: &&FolderId| self.folders.iter().any(|folder| folder.id == **id);
            let title = match back.iter().filter(known).count() {
                1 => format!("“{name}” has returned"),
                count => format!("{count} folders have returned"),
            };
            let note = "Its photos can be opened again".to_owned();
            notices.done(
                Topic::Returned,
                Kind::Success,
                &title,
                note,
                true,
                Some(FOLDERS),
            );
        }
        // One drive can hold many folders, so they share a card.
        match self.offline.len() {
            0 => notices.close_topic(Topic::Folders),
            count if !notices.is_silenced(FOLDERS) => {
                let title = match name(&self.offline) {
                    Some(name) if count == 1 => format!("“{name}” is not connected"),
                    _ => format!("{count} folders are not connected"),
                };
                let note = "Their photos stay visible. If a folder was moved, find it again \
                            in the settings.";
                if new {
                    notices.tell_system(&title, note);
                    let names = [FOLDERS.to_owned()];
                    notices.show(Topic::Folders, Kind::Critical, &title, note.into(), &names);
                }
            }
            _ => {}
        }
    }
}

/// With the name of the file that is worked on before the rest.
fn named(progress: &Progress, rest: String) -> String {
    match &*progress.file {
        "" => rest,
        file => format!("{file}, {rest}"),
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
    fn consolidating_is_one_job_from_the_first_look_to_the_last_move() {
        let mut notices = Notices::default();
        let mut watch = Activity::default();
        let mut see = |progress: Progress, notices: &mut Notices| {
            watch.update(1.0, &progress, notices);
        };
        let looking = Progress {
            consolidating: true,
            ..Default::default()
        };
        see(looking.clone(), &mut notices);
        let title = "Consolidating the library";
        assert_eq!(notices.ongoing[&Topic::Bring].title, title);
        let moving = Progress {
            bringing: [3, 4],
            ..looking.clone()
        };
        see(moving, &mut notices);
        assert_eq!(notices.ongoing[&Topic::Bring].title, title);
        see(Progress::default(), &mut notices);
        assert!(!notices.ongoing.contains_key(&Topic::Bring));
    }

    #[test]
    fn making_jpegs_of_several_photos_shows_how_far_it_is() {
        let mut notices = Notices::default();
        let mut watch = Activity::default();
        let making = |converting| Progress {
            converting,
            ..Default::default()
        };
        watch.update(1.0, &making([1, 1]), &mut notices);
        assert!(!notices.ongoing.contains_key(&Topic::Convert), "one photo");
        watch.update(2.0, &making([2, 3]), &mut notices);
        assert_eq!(notices.ongoing[&Topic::Convert].title, "Making JPEG files");
        watch.update(3.0, &making([0, 0]), &mut notices);
        assert!(!notices.ongoing.contains_key(&Topic::Convert));
    }

    #[test]
    fn a_backup_is_listed_while_it_is_made() {
        let mut notices = Notices::default();
        let mut watch = Activity::default();
        let making = |backing_up| Progress {
            backing_up,
            ..Default::default()
        };
        watch.update(1.0, &making(true), &mut notices);
        assert_eq!(notices.ongoing[&Topic::Backup].title, "Making a backup");
        watch.update(2.0, &making(false), &mut notices);
        assert!(!notices.ongoing.contains_key(&Topic::Backup));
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

    #[test]
    fn a_scan_says_where_it_is_and_what_it_has_found() {
        let (mut activity, mut notices) = started();
        activity.folders = Arc::new(vec![Folder {
            only: None,
            volume: None,
            id: FolderId(1),
            path: "/media/Holiday".into(),
            enabled: true,
            offline: false,
        }]);
        activity.asked();
        let mut scanning = Progress {
            folders_scanning: 1,
            scanning: Some(FolderId(1)),
            ..IDLE
        };
        let mut note = |progress: &Progress| {
            activity.update(10.0, progress, &mut notices);
            notices.ongoing[&Topic::Import].note.clone()
        };
        assert_eq!(note(&scanning), "in “Holiday”");
        scanning.found = 1200;
        assert_eq!(note(&scanning), "1200 found so far in “Holiday”");
        let reading = Progress {
            files_left: 7,
            reading: Some(FolderId(1)),
            ..IDLE
        };
        assert_eq!(note(&reading), "7 files left in “Holiday”");
        let making = Progress {
            thumbs_left: 7,
            file: "IMG_1.jpg".into(),
            ..IDLE
        };
        assert_eq!(note(&making), "IMG_1.jpg, 7 left");
        let planning = Progress {
            bringing: [1; 2],
            planning: true,
            found: 3,
            ..IDLE
        };
        activity.update(11.0, &planning, &mut notices);
        assert_eq!(notices.ongoing[&Topic::Bring].note, "3 photos found so far");
    }

    #[test]
    fn all_that_runs_in_the_background_is_told_with_numbers() {
        let (mut activity, mut notices) = started();
        let quiet = |what, done, all| Quiet { what, done, all };
        let progress = Progress {
            background: vec![
                quiet(Background::Duplicates, 0, 0),
                quiet(Background::Faces, 1204, 9876),
                quiet(Background::Texts, 1, 4),
            ],
            thumbs_left: 5,
            ..IDLE
        };
        for time in 0..4 {
            activity.update(10.0 + time as f64, &progress, &mut notices);
            notices.update(1.0, &Interaction::default());
            let workers = &mut notices.workers;
            workers.update(1.0, Some(1.0), None, false);
        }
        let jobs = notices.workers.jobs();
        assert_eq!(jobs.len(), 4);
        assert_eq!(jobs[1].1, "");
        let (title, note, done) = jobs[2];
        assert_eq!((title, note), ("Facial recognition", "1204 of 9876 photos"));
        assert!((done.unwrap() - 0.122).abs() < 0.001);
        assert_eq!(jobs[3].0, "Text recognition");
        assert!(titles(&notices).is_empty(), "no cards for that");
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
    fn a_search_is_told_with_its_result_only() {
        let (mut activity, mut notices) = started();
        let comparing = Progress {
            comparing: 100,
            ..IDLE
        };
        activity.update(10.0, &comparing, &mut notices);
        assert_eq!(working(&notices), ["Looking for duplicates"]);
        assert!(titles(&notices).is_empty());
        activity.duplicates_found(1, 0, &mut notices);
        activity.update(12.0, &IDLE, &mut notices);
        assert_eq!(titles(&notices), ["1 picture with duplicates"]);
        // A search that is stopped just disappears.
        activity.update(20.0, &comparing, &mut notices);
        assert_eq!(working(&notices), ["Looking for duplicates"]);
        activity.update(21.0, &IDLE, &mut notices);
        assert!(working(&notices).is_empty());
        assert_eq!(titles(&notices).len(), 1);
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
    fn many_problems_share_a_card() {
        let mut notices = Notices {
            active: false,
            ..Default::default()
        };
        for i in 0..20 {
            notices.problem("The disk is full");
            notices.problem(&format!("Problem {i}"));
        }
        assert_eq!(notices.cards.len(), 21);
        assert_eq!(notices.take_outbox(true).len(), 1, "the system hears once");
        notices.stack();
        let top = notices.cards.last().unwrap();
        assert_eq!(
            (top.place, &*top.notice.note),
            (Place::Top(21), "Problem 19")
        );
        let below = notices.cards.iter().filter(|c| c.place == Place::Below);
        assert_eq!(below.count(), 20);
        // What the user has read and closed does not come back.
        let id = top.id;
        notices.close_stack(id);
        notices.problem("The disk is full");
        assert!(titles(&notices).is_empty());
        notices.problem("Something new");
        assert_eq!(titles(&notices), ["Something went wrong"]);
    }

    #[test]
    fn nothing_appears_while_they_are_off() {
        let mut notices = Notices::default();
        notices.problem("One");
        notices.allow(false);
        assert!(titles(&notices).is_empty(), "those that are open go away");
        notices.problem("Two");
        notices.confirm("Changed");
        notices.working(Topic::Import, "Work", String::new(), None);
        assert!(titles(&notices).is_empty());
        notices.allow(true);
        assert!(titles(&notices).is_empty(), "nothing was collected");
        // It has not been seen.
        notices.problem("Two");
        assert_eq!(titles(&notices), ["Something went wrong"]);
    }

    #[test]
    fn switching_them_off_empties_what_is_stored() {
        let mut first = Notices::default();
        first.restore("");
        first.confirm("Done");
        let text = first.take_to_keep().unwrap();
        let mut off = Notices::default();
        off.allow(false);
        off.restore(&text);
        assert!(titles(&off).is_empty());
        assert_eq!(off.take_to_keep().as_deref(), Some(""));
    }

    #[test]
    fn cards_are_stacked_from_three_of_a_kind_on() {
        let mut notices = Notices::default();
        let places = |notices: &mut Notices| -> Vec<Place> {
            notices.stack();
            notices.cards.iter().map(|card| card.place).collect()
        };
        notices.confirm("Changed");
        assert_eq!((places(&mut notices).len(), notices.all[1]), (1, 0.0));
        notices.problem("One");
        notices.problem("Two");
        assert_eq!(places(&mut notices), [Place::Own; 3]);
        assert_eq!(notices.all[1], 1.0, "one button for all");
        notices.problem("Three");
        use Place::*;
        assert_eq!(places(&mut notices), [Own, Below, Below, Top(3)]);
        let kind = discriminant(&notices.cards[1].topic);
        notices.spread.insert(kind);
        assert_eq!(places(&mut notices), [Own; 4]);
        // One less, and it begins anew.
        notices.close_stack(notices.cards[1].id);
        assert_eq!(titles(&notices).len(), 3);
        assert_eq!(places(&mut notices).len(), 4);
        notices.problem("Four");
        assert_eq!(places(&mut notices)[2..], [Below, Below, Top(3)]);
        notices.close_all();
        assert!(titles(&notices).is_empty());
        notices.problem("Two");
        assert!(titles(&notices).is_empty(), "it was seen");
    }

    #[test]
    fn each_kind_of_news_has_its_color() {
        let (mut activity, mut notices) = started();
        let kind = |notices: &Notices| notices.iter().last().unwrap().kind;
        activity.duplicates_found(0, 0, &mut notices);
        assert_eq!(kind(&notices), Kind::Info);
        activity.duplicates_found(3, 0, &mut notices);
        assert_eq!(kind(&notices), Kind::Success);
        notices.low_space(&LowSpace {
            folder: "/photos".into(),
            free: 1,
            total: 100,
        });
        assert_eq!(kind(&notices), Kind::Warning);
        notices.problem("IMG_1.jpg cannot be read");
        assert_eq!(kind(&notices), Kind::Error);
        notices.problem("Memories had a failure. It could not load texts. Other tasks continue.");
        assert_eq!(kind(&notices), Kind::Failure);
        notices.on_this_day(4);
        assert_eq!(kind(&notices), Kind::Memory);
        notices.new_version("Version 2", "", None);
        assert_eq!(kind(&notices), Kind::News);
        use Kind::*;
        let all = [
            Info, Success, Warning, Error, Failure, Question, News, Memory,
        ];
        let tones: HashSet<Tone> = all.map(Kind::tone).into();
        assert_eq!(tones.len(), all.len());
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
    fn a_card_goes_to_the_shelf_after_ten_seconds_with_somebody_there() {
        let mut notices = Notices::default();
        result(&mut notices, "Done");
        notices.problem("Broken");
        pass(&mut notices, 9.0, true);
        assert_eq!((in_view(&mut notices), shelved(&notices)), (2, 0));
        pass(&mut notices, 2.0, true);
        assert_eq!((in_view(&mut notices), shelved(&notices)), (0, 2));
        assert_eq!(notices.unseen(Kind::Success), 1);
        assert_eq!(notices.unseen(Kind::Error), 1);
        assert_eq!(titles(&notices).len(), 2, "nothing is lost");
        assert!(!notices.is_waiting());
    }

    #[test]
    fn cards_wait_while_nobody_is_there() {
        let mut notices = Notices::default();
        result(&mut notices, "Done");
        // In the background, however much the pointer moves.
        notices.active = false;
        pass(&mut notices, 60.0, true);
        assert_eq!(in_view(&mut notices), 1);
        // In front, but left alone.
        notices.active = true;
        pass(&mut notices, 60.0, false);
        assert_eq!(in_view(&mut notices), 1);
        assert!(!notices.is_waiting(), "no frames are drawn for nobody");
        pass(&mut notices, 11.0, true);
        assert_eq!(in_view(&mut notices), 0);
    }

    #[test]
    fn a_flood_never_fills_the_window() {
        for active in [true, false] {
            let mut notices = Notices {
                active,
                ..Default::default()
            };
            let (mut activity, _) = started();
            for i in 0..300 {
                notices.problem(&format!("Problem {i}"));
                result(&mut notices, &format!("Change {i}"));
                activity.duplicates_found(i, 0, &mut notices);
                notices.on_this_day(i + 1);
                activity.lenses_corrected([i, 0, 0], &mut notices);
                assert!(in_view(&mut notices) <= AT_ONCE, "at step {i}");
            }
            assert!(shelved(&notices) <= HISTORY);
            // And there is no long run of them afterwards.
            notices.active = true;
            pass(&mut notices, READING_TIME + 1.0, true);
            assert_eq!(in_view(&mut notices), 0);
        }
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
        pass(&mut notices, 60.0, true);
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
    fn nothing_is_said_about_no_photos() {
        let (_, mut notices) = started();
        notices.damaged(0);
        assert!(notices.cards.is_empty());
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
        pass(&mut notices, 60.0, true);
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

    #[test]
    fn a_card_and_the_shelf_copy_their_text() {
        let mut notices = Notices::default();
        notices.problem("It broke");
        let id = notices.cards[0].id;
        let out = Drawn {
            copy: Some(id),
            ..Default::default()
        };
        notices.finish(out, false);
        assert_eq!(
            notices.take_copy().as_deref(),
            Some("Something went wrong: It broke")
        );
    }

    #[test]
    fn all_of_one_kind_can_be_dismissed() {
        let mut notices = Notices::default();
        for i in 0..5 {
            notices.problem(&format!("Problem {i}"));
            result(&mut notices, &format!("Change {i}"));
        }
        let out = Drawn {
            kind: Some(Kind::Error),
            ..Default::default()
        };
        notices.finish(out, false);
        assert!(notices.iter().all(|notice| notice.kind == Kind::Success));
        assert!(!titles(&notices).is_empty());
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
