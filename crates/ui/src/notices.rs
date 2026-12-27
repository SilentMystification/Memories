//! Tells the user what is going on and what has finished: cards at the edge of
//! the main window, and optionally notifications of the operating system.

use crate::appear::ease;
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
const NOTE_LINES: usize = 4;
/// Seconds to appear, and to disappear.
const OPENING: f64 = 0.24;
const CLOSING: f64 = 0.16;
/// Seconds that results stay. Problems stay until they are closed.
const READING_TIME: f64 = 6.0;
/// More different problems than this are not worth remembering.
const MAX_PROBLEMS: usize = 100;
/// So many cards of one kind lie on top of each other, until the user wants to see them all.
const STACK: usize = 3;
/// How far those below stick out, and how many do.
const EDGE: f32 = 6.0;
const EDGES: usize = 2;
/// With so many cards, one button closes all.
const MANY: usize = 2;
const DISMISS_ALL: Id = FIRST - 1;
/// Identifier of the first close button.
const FIRST: Id = 1 << 40;
/// Added to that for the switch that silences a notice.
const SILENCE: Id = 1 << 32;
/// Added to that for the button that shows what a notice is about.
const SHOW: Id = 1 << 33;
/// Added to that for the answers about a camera.
const ALWAYS: Id = 1 << 34;
const IGNORE: Id = 1 << 35;
/// Added to that for the button that copies the text.
const COPY: Id = 1 << 36;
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
    fn icon(self) -> Icon {
        match self {
            Self::Info => Icon::Note,
            Self::Success => Icon::Check,
            Self::Warning | Self::Error => Icon::Warning,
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
    /// Seconds until it closes by itself.
    left: f64,
    /// There was room for it in the last frame, and where.
    visible: bool,
    rect: Rect,
    /// Current and wanted height. 0 before it was drawn.
    height: [f32; 2],
    /// Seconds since its text was copied, up to [`COPIED`].
    copied: f64,
}

impl Card {
    fn goal(&self) -> f32 {
        !self.closing as u32 as f32
    }

    fn is_counting(&self) -> bool {
        let waits = matches!(self.more, Some(Offer::Install | Offer::Restart));
        let broken = matches!(self.notice.kind, Kind::Error | Kind::Failure);
        let lasts = matches!(self.topic, Topic::Folders | Topic::Space);
        let stays = broken || lasts || self.camera.is_some() || waits;
        self.visible && !self.closing && !stays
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
        }
    }
}

impl Notices {
    pub fn iter(&self) -> impl Iterator<Item = &Notice> {
        let open = self.cards.iter().filter(|card| !card.closing);
        open.map(|card| &card.notice)
    }

    fn is_silenced(&self, name: &str) -> bool {
        self.silenced.iter().any(|other| other == name)
    }

    /// Whether there are notices at all. Those that are open go away with them.
    pub fn allow(&mut self, wanted: bool) {
        self.off = !wanted;
        if self.off {
            self.cards.iter_mut().for_each(|card| card.closing = true);
        }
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

    /// Each problem has a card.
    pub fn problem(&mut self, text: &str) {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if self.off || self.is_silenced(&text) || self.seen.contains(&text) {
            return;
        }
        let topic = Topic::Problem(number_of(&text));
        let open = |card: &&Card| matches!(card.topic, Topic::Problem(_)) && !card.closing;
        let open = self.cards.iter().filter(open);
        let (count, known) = open.fold((0, false), |(count, known), card| {
            (count + 1, known || card.topic == topic)
        });
        // The same problem often concerns many photos.
        if known || count >= MAX_PROBLEMS {
            return;
        }
        let (kind, title) = match memories_engine::is_failure(&text) {
            true => (Kind::Failure, "A part of Memories failed"),
            false => (Kind::Error, "Something went wrong"),
        };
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
        let same = |card: &&mut Card| card.topic == topic && !card.closing;
        if let Some(card) = self.cards.iter_mut().find(same) {
            card.left = READING_TIME;
            (card.notice, card.names) = (notice, names);
            return;
        }
        self.last_id += 1;
        self.cards.push(Card {
            id: self.last_id,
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
            visible: false,
            rect: Rect::default(),
            height: [0.0; 2],
            copied: COPIED,
        });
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
        let mut cards = self.cards.iter_mut();
        if let Some(card) = cards.find(|card| card.topic == topic) {
            card.closing = true;
        }
    }

    fn close(&mut self, id: Id) {
        if let Some(card) = self.cards.iter_mut().find(|card| card.id == id) {
            card.closing = true;
            if matches!(card.topic, Topic::Problem(_)) {
                self.seen.extend(card.names.iter().cloned());
            }
        }
    }

    fn close_all(&mut self) {
        let open = self.cards.iter().filter(|card| !card.closing);
        let ids: Vec<Id> = open.map(|card| card.id).collect();
        ids.into_iter().for_each(|id| self.close(id));
    }

    /// Closes a card with all that are below it.
    fn close_stack(&mut self, id: Id) {
        let Some(top) = self.cards.iter().find(|card| card.id == id) else {
            return;
        };
        let (kind, place) = (discriminant(&top.topic), top.place);
        let below = |card: &&Card| {
            matches!(place, Place::Top(_))
                && discriminant(&card.topic) == kind
                && card.place == Place::Below
        };
        let mut ids: Vec<Id> = self
            .cards
            .iter()
            .filter(below)
            .map(|card| card.id)
            .collect();
        ids.push(id);
        ids.into_iter().for_each(|id| self.close(id));
    }

    /// Decides which cards lie on top of each other.
    fn stack(&mut self) {
        let mut kinds: HashMap<Discriminant<Topic>, (usize, Id)> = HashMap::new();
        for card in self.cards.iter().filter(|card| !card.closing) {
            let (count, last) = kinds.entry(discriminant(&card.topic)).or_default();
            (*count, *last) = (*count + 1, card.id.max(*last));
        }
        self.spread
            .retain(|kind| kinds.get(kind).is_some_and(|(count, _)| *count >= STACK));
        for card in self.cards.iter_mut().filter(|card| !card.closing) {
            let kind = discriminant(&card.topic);
            card.place = match kinds[&kind] {
                (count, _) if count < STACK || self.spread.contains(&kind) => Place::Own,
                (count, last) if last == card.id => Place::Top(count),
                _ => Place::Below,
            };
        }
        let open = self.cards.iter().filter(|card| !card.closing).count();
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

    /// Moves everything on by the time that has passed.
    pub fn update(&mut self, seconds: f64, interaction: &Interaction) {
        self.told &= !self.active;
        // Nothing disappears while the user reads or aims at it.
        let held = !self.active
            || self.cards.iter().any(|card| {
                let hovered = interaction.hover.is_some_and(|at| card.rect.contains(at));
                let used = [interaction.pressed, interaction.focus];
                let own = [card.id, card.id + SILENCE, card.id + SHOW, card.id + COPY].map(Some);
                let used = used.iter().any(|id| own.contains(id));
                hovered || used
            });
        let step = 1.0 - (-seconds / 0.07).exp() as f32;
        for card in &mut self.cards {
            card.copied = (card.copied + seconds).min(COPIED);
            if card.is_counting() && !held {
                card.left -= seconds;
                card.closing = card.left <= 0.0;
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
                    || card.visible
                        && (card.shown != card.goal() || card.height[0] != card.height[1])
            })
    }

    /// Frames are needed to count the time.
    pub fn is_waiting(&self) -> bool {
        let waits = |card: &Card| card.copied < COPIED || card.is_counting() && self.active;
        self.cards.iter().any(waits)
    }

    /// Draws the cards from the top right of `area` downwards. Returns the names of notices
    /// that have closed and that the user does not want to see again.
    pub fn draw(&mut self, ui: &mut Widgets, area: Rect) -> Vec<String> {
        let s = ui.scale;
        let width = (WIDTH * s).min(area.w);
        let mut y = area.y;
        let mut closed = None;
        let silence = std::mem::take(&mut self.unwanted);
        self.stack();
        let mut close_all = false;
        if self.all[0] > 0.0 && width >= NARROWEST * s {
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
            y += (TARGET + GAP) * s * self.all[0];
        }
        let mut spread = None;
        for card in &mut self.cards {
            if card.place == Place::Below {
                card.visible = false;
                continue;
            }
            let count = match card.place {
                Place::Top(count) => count,
                _ => 1,
            };
            let stacked = count > 1;
            let title = match card.topic {
                Topic::Problem(_) if stacked => format!("{count} things went wrong"),
                Topic::Camera(_) if stacked => format!("{count} cameras and cards"),
                _ => card.notice.title.clone(),
            };
            let text_x = area.x + area.w - width + 44.0 * s;
            let buttons = match card.names.is_empty() && !card.notice.note.is_empty() {
                true if !stacked => 2.0,
                _ => 1.0,
            };
            let text_width = width - (44.0 + buttons * TARGET) * s;
            let note = &card.notice.note;
            let lines = ui
                .text
                .wrapped(note, 13.0 * s, text_width.max(1.0), NOTE_LINES);
            let text = TITLE_LINE + lines.len() as f32 * NOTE_LINE;
            let button = match card.camera {
                _ if stacked => TARGET + GAP,
                Some(_) => 2.0 * (TARGET + GAP),
                None if card.names.is_empty() => 0.0,
                None => TARGET + GAP,
            };
            let height = text + button + 2.0 * PADDING;
            card.height[1] = (height.max(TARGET + 4.0) * s).round();
            if card.height[0] == 0.0 {
                card.height[0] = card.height[1];
            }
            let rect = Rect::new(area.x + area.w - width, y, width, card.height[0]);
            card.rect = rect;
            card.visible = width >= NARROWEST * s && rect.y + rect.h <= area.y + area.h;
            if !card.visible {
                continue;
            }
            let shown = ease(card.shown);
            ui.inert = card.closing;
            ui.shapes.effect(Effect {
                origin: [rect.x + rect.w, rect.y],
                scale: 0.85 + 0.15 * shown,
                opacity: shown,
                turn: 0.0,
            });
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
            let can_copy = !stacked && !note.is_empty();
            let title_y = rect.y + (PADDING + TITLE_LINE / 2.0) * s;
            let title_y = if lines.is_empty() && button == 0.0 {
                rect.center()[1]
            } else {
                title_y
            };
            let at = [rect.x + 24.0 * s, title_y];
            icons::draw(ui.shapes, icon, at, 8.0 * s, 0.0, tone);
            // Text does not stick out while the card grows.
            ui.shapes.clip(Some(rect));
            ui.label(&title, text_x, title_y, text_width, 15.0, 1.0);
            for (i, line) in lines.iter().enumerate() {
                let line_y = title_y + (TITLE_LINE + (i as f32 - 0.1) * NOTE_LINE) * s;
                ui.label(line, text_x, line_y, text_width + s, 13.0, 0.8);
            }
            ui.shapes.clip(None);
            let target = TARGET * s;
            if can_copy {
                let left = rect.x + rect.w - (1.0 + crossed as u32 as f32) * target;
                let icon = match card.copied < COPIED {
                    true => Icon::Check,
                    false => Icon::Copy,
                };
                let button = Rect::new(left, rect.y, target, target);
                if ui.plain_button(card.id + COPY, button, icon) {
                    card.copied = 0.0;
                    self.to_copy = Some(format!("{title}: {note}"));
                }
            }
            if stacked {
                let (gap, inside) = (GAP * s, PADDING * s);
                let low = rect.y + rect.h - inside - target;
                let wide = DISMISS * s;
                let right = rect.x + rect.w - inside - wide;
                let button = Rect::new(right, low, wide, target);
                if ui.button(card.id, button, None, "Dismiss", true) {
                    closed = Some(card.id);
                }
                let button = Rect::new(right - gap - wide, low, wide, target);
                if ui.button(card.id + SHOW, button, None, "Show all", false) {
                    spread = Some(discriminant(&card.topic));
                }
            } else if card.names.is_empty() {
                let close = Rect::new(rect.x + rect.w - target, rect.y, target, target);
                if ui.plain_button(card.id, close, Icon::Close) {
                    closed = Some(card.id);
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
                        self.answered = Some((camera.clone(), answer));
                        closed = Some(card.id);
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
                    closed = Some(card.id);
                }
                if let Some(more) = card.more {
                    let (name, wide) = match more {
                        Offer::Search(_) => ("Show", 72.0),
                        Offer::Install => ("Install", 84.0),
                        Offer::Restart => ("Restart", 84.0),
                    };
                    if ui.button(card.id + SHOW, place(wide), None, name, true) {
                        self.pressed = Some(more);
                        closed = Some(card.id);
                    }
                }
                let left = rect.x + inside;
                let switch = Rect::new(left, y, right - left, target);
                if ui.small_switch(card.id + SILENCE, switch, NEVER, card.never) {
                    card.never = !card.never;
                }
            }
            // Those below move up while it disappears.
            y += (card.height[0] + (edges as f32 * EDGE + GAP) * s) * shown;
        }
        ui.shapes.effect(Effect::NONE);
        ui.inert = false;
        if let Some(id) = closed {
            self.close_stack(id);
        }
        if close_all {
            self.close_all();
        }
        self.spread.extend(spread);
        silence
    }
}

/// Title, and how far it is.
fn quietly(quiet: &Quiet) -> (&'static str, String) {
    let title = match quiet.what {
        Background::Duplicates => "Comparing photos to find duplicates",
        Background::Faces => "Facial recognition",
        Background::Texts => "Text recognition",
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
        if result.failed > 0 {
            let error = result.error.as_deref().unwrap_or_default();
            let what = counted(result.failed, "photo");
            notices.problem(&format!("{what} could not be {done}: {error}"));
        }
        let mut notes = Vec::new();
        let title = match (result.photos, result.known) {
            (0, 0) if result.failed > 0 => return,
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
            notices.problem(&format!("Removing duplicates stopped: {error}"));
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
                    notices.show(Topic::Folders, Kind::Warning, &title, note.into(), &names);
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

fn counted(count: usize, noun: &str) -> String {
    let plural = if count == 1 { "" } else { "s" };
    format!("{count} {noun}{plural}")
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
        // It has not been seen.
        notices.problem("Two");
        assert_eq!(titles(&notices), ["Something went wrong"]);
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
        notices.problem("Memories failed to load texts. Everything else goes on");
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

    #[test]
    fn results_disappear_and_problems_stay() {
        for rate in [10, 60, 144] {
            let mut notices = Notices::default();
            notices.done(
                Topic::Import,
                Kind::Success,
                "Done",
                String::new(),
                false,
                None,
            );
            notices.problem("Broken");
            let interaction = Interaction::default();
            let step = 1.0 / rate as f64;
            let mut time = 0.0;
            while titles(&notices).len() == 2 {
                // As if both had been drawn.
                notices
                    .cards
                    .iter_mut()
                    .for_each(|card| card.visible = true);
                notices.update(step, &interaction);
                time += step;
                // Without anyone to read it, it waits.
                notices.active = !(2.0..5.0).contains(&time);
                assert!(time < 20.0);
            }
            let expected = READING_TIME + 3.0;
            assert!((time - expected).abs() < 0.3, "{rate} fps: {time}");
            (0..rate).for_each(|_| notices.update(step, &interaction));
            assert_eq!(notices.cards.len(), 1);
            assert_eq!(titles(&notices), ["Something went wrong"]);
        }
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
        assert!(failed.iter().any(|(title, note)| {
            format!("{title} {note}").contains("1 photo could not be moved: a.jpg: full")
        }));
        let nothing = told(Brought::default());
        assert_eq!(nothing[0].0, "There are no photos in what you added");
    }
}
