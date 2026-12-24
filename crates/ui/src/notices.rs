//! Tells the user what is going on and what has finished: cards at the edge of
//! the main window, and optionally notifications of the operating system.

use crate::icons::{self, Icon};
use crate::menu::ease;
use crate::shape::Effect;
use crate::theme::alpha;
use crate::widgets::{Id, Interaction, Widgets, TARGET};
use crate::Rect;
use memories_engine::{Folder, FolderId, Progress, Snapshot};
use std::collections::HashSet;
use std::sync::Arc;

/// Logical pixels.
const WIDTH: f32 = 360.0;
/// With less room, cards wait until there is more.
const NARROWEST: f32 = 240.0;
const GAP: f32 = 8.0;
const PADDING: f32 = 12.0;
const TITLE_LINE: f32 = 22.0;
const NOTE_LINE: f32 = 17.0;
/// Notes are cut after this many lines.
const NOTE_LINES: usize = 4;
/// Seconds to appear, and to disappear.
const OPENING: f64 = 0.24;
const CLOSING: f64 = 0.16;
/// Seconds that a result stays. Problems stay until they are closed.
const READING_TIME: f64 = 6.0;
/// More cards than this push out the oldest.
const MAX_CARDS: usize = 4;
/// Identifier of the first close button.
const FIRST: Id = 1 << 40;

/// Seconds without work after which it has really finished: there are short
/// breaks between reading files and making thumbnails.
const SETTLE: f64 = 2.0;
/// Shorter work is not worth a card, only its result is.
const NOTEWORTHY: f64 = 1.0;
/// After this many seconds of work, the user is probably elsewhere.
const LONG: f64 = 10.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// Still going on. How much is done, from 0 to 1, if that is known.
    Working(Option<f32>),
    Done,
    Problem,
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

/// There is one card per topic, whose text changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Topic {
    Import,
    Duplicates,
    Folder(FolderId),
    Problem,
}

struct Card {
    id: Id,
    topic: Topic,
    notice: Notice,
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
    /// How far the bar is drawn.
    bar: f32,
}

impl Card {
    fn is_working(&self) -> bool {
        matches!(self.notice.kind, Kind::Working(_))
    }

    fn goal(&self) -> f32 {
        !self.closing as u32 as f32
    }

    fn bar_goal(&self) -> f32 {
        match self.notice.kind {
            Kind::Working(done) => done.unwrap_or(0.0),
            _ => 1.0,
        }
    }

    fn is_counting(&self) -> bool {
        self.visible && !self.closing && self.notice.kind == Kind::Done
    }
}

pub struct Notices {
    cards: Vec<Card>,
    last_id: Id,
    /// Work whose card was closed by the user. Only its result is shown.
    muted: HashSet<Topic>,
    outbox: Vec<SystemNotice>,
    /// A window of the app is in front.
    pub active: bool,
    /// Angle of the icon for work.
    angle: f32,
}

impl Default for Notices {
    fn default() -> Self {
        Self {
            cards: Vec::new(),
            last_id: FIRST,
            muted: HashSet::new(),
            outbox: Vec::new(),
            active: true,
            angle: 0.0,
        }
    }
}

impl Notices {
    pub fn iter(&self) -> impl Iterator<Item = &Notice> {
        let open = self.cards.iter().filter(|card| !card.closing);
        open.map(|card| &card.notice)
    }

    fn working(&mut self, topic: Topic, title: &str, note: String, done: Option<f32>) {
        if !self.muted.contains(&topic) {
            self.show(topic, Kind::Working(done), title, note);
        }
    }

    /// `important` if the user should know even while doing something else.
    fn done(&mut self, topic: Topic, title: String, note: String, important: bool) {
        self.muted.remove(&topic);
        if important {
            self.tell_system(&title, &note);
        }
        self.show(topic, Kind::Done, &title, note);
    }

    pub fn problem(&mut self, text: &str) {
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        // The same problem often concerns many photos.
        let known = |card: &Card| !card.closing && card.notice.note == text;
        if !self.cards.iter().any(known) {
            let title = "Something went wrong";
            self.tell_system(title, &text);
            self.show(Topic::Problem, Kind::Problem, title, text);
        }
    }

    fn show(&mut self, topic: Topic, kind: Kind, title: &str, note: String) {
        let title = title.to_owned();
        let notice = Notice { kind, title, note };
        let same = |card: &&mut Card| card.topic == topic && !card.closing;
        let known = self.cards.iter_mut().find(same);
        if let Some(card) = known.filter(|_| topic != Topic::Problem) {
            (card.notice, card.left) = (notice, READING_TIME);
            return;
        }
        self.last_id += 1;
        self.cards.push(Card {
            id: self.last_id,
            topic,
            notice,
            shown: 0.0,
            closing: false,
            left: READING_TIME,
            visible: false,
            rect: Rect::default(),
            height: [0.0; 2],
            bar: 0.0,
        });
        if self.iter().count() > MAX_CARDS {
            let old = |card: &&mut Card| !card.closing && !card.is_working();
            if let Some(card) = self.cards.iter_mut().find(old) {
                card.closing = true;
            }
        }
    }

    /// Work ended without a result worth mentioning.
    fn dismiss(&mut self, topic: Topic) {
        self.muted.remove(&topic);
        let same = |card: &&mut Card| card.topic == topic && card.is_working();
        self.cards
            .iter_mut()
            .filter(same)
            .for_each(|c| c.closing = true);
    }

    fn close(&mut self, id: Id) {
        if let Some(card) = self.cards.iter_mut().find(|card| card.id == id) {
            card.closing = true;
            if card.is_working() {
                self.muted.insert(card.topic);
            }
        }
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

    pub fn take_outbox(&mut self, wanted: bool) -> Vec<SystemNotice> {
        let taken = std::mem::take(&mut self.outbox);
        if wanted {
            taken
        } else {
            Vec::new()
        }
    }

    /// Moves everything on by the time that has passed.
    pub fn update(&mut self, seconds: f64, interaction: &Interaction, turning: bool) {
        // Nothing disappears while the user reads or aims at it.
        let held = !self.active
            || self.cards.iter().any(|card| {
                let hovered = interaction.hover.is_some_and(|at| card.rect.contains(at));
                let used = [interaction.pressed, interaction.focus].contains(&Some(card.id));
                hovered || used
            });
        let step = 1.0 - (-seconds / 0.07).exp() as f32;
        for card in &mut self.cards {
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
            let bar = card.bar_goal();
            approach(&mut card.bar, bar, step, 0.002);
            let [height, goal] = &mut card.height;
            approach(height, *goal, step, 0.5);
        }
        self.cards
            .retain(|card| !(card.closing && card.shown == 0.0));
        if turning {
            let turn = std::f64::consts::TAU;
            self.angle = ((self.angle as f64 + seconds * 2.0) % turn) as f32;
        }
    }

    /// The next frame is needed at once.
    pub fn is_moving(&self) -> bool {
        self.cards.iter().any(|card| {
            // What has no room does not move visibly.
            card.closing
                || card.visible
                    && (card.shown != card.goal()
                        || card.height[0] != card.height[1]
                        || card.bar != card.bar_goal())
        })
    }

    /// Frames are needed for slow movement or to count the time.
    pub fn is_waiting(&self, turning: bool) -> bool {
        self.cards.iter().any(|card| {
            card.is_counting() && self.active || card.visible && card.is_working() && turning
        })
    }

    /// Draws the cards from the top right of `area` downwards.
    pub fn draw(&mut self, ui: &mut Widgets, area: Rect) {
        let s = ui.scale;
        let width = (WIDTH * s).min(area.w);
        let mut y = area.y;
        let mut closed = None;
        for card in &mut self.cards {
            let text_x = area.x + area.w - width + 44.0 * s;
            let text_width = width - (44.0 + TARGET) * s;
            let note = &card.notice.note;
            let lines = ui
                .text
                .wrapped(note, 13.0 * s, text_width.max(1.0), NOTE_LINES);
            let bar = matches!(card.notice.kind, Kind::Working(Some(_)));
            let text = TITLE_LINE + lines.len() as f32 * NOTE_LINE;
            let height = text + bar as u32 as f32 * 12.0 + 2.0 * PADDING;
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
            });
            ui.surface(rect, 14.0);
            let theme = ui.theme;
            let (icon, angle) = match card.notice.kind {
                Kind::Working(_) => (Icon::Rescan, self.angle),
                Kind::Done => (Icon::Check, 0.0),
                Kind::Problem => (Icon::Warning, 0.0),
            };
            let title_y = rect.y + (PADDING + TITLE_LINE / 2.0) * s;
            let title_y = if lines.is_empty() && !bar {
                rect.center()[1]
            } else {
                title_y
            };
            let at = [rect.x + 24.0 * s, title_y];
            icons::draw(ui.shapes, icon, at, 8.0 * s, angle, theme.accent);
            // Text does not stick out while the card grows.
            ui.shapes.clip(Some(rect));
            ui.label(&card.notice.title, text_x, title_y, text_width, 15.0, 1.0);
            for (i, line) in lines.iter().enumerate() {
                let line_y = title_y + (TITLE_LINE + (i as f32 - 0.1) * NOTE_LINE) * s;
                ui.label(line, text_x, line_y, text_width + s, 13.0, 0.8);
            }
            if bar {
                let line = Rect::new(
                    text_x,
                    rect.y + rect.h - (PADDING + 4.0) * s,
                    text_width,
                    4.0 * s,
                );
                ui.shapes.rounded(line, 2.0 * s, alpha(theme.ink, 0.15));
                let filled = Rect {
                    w: line.w * card.bar.clamp(0.0, 1.0),
                    ..line
                };
                ui.shapes.rounded(filled, 2.0 * s, theme.accent);
            }
            ui.shapes.clip(None);

            let target = TARGET * s;
            let close = Rect::new(rect.x + rect.w - target, rect.y, target, target);
            let (clicked, reaction) = ui.target(card.id, close);
            let (_, highlight) = ui.alive(close, reaction);
            let round = close.inset(6.0 * s);
            ui.shapes
                .rounded(round, 10.0 * s, alpha(theme.ink, highlight));
            let ink = alpha(theme.ink, 0.8);
            icons::draw(ui.shapes, Icon::Close, close.center(), 7.0 * s, 0.0, ink);
            if clicked {
                closed = Some(card.id);
            }
            // Those below move up while it disappears.
            y += (card.height[0] + GAP * s) * shown;
        }
        ui.shapes.effect(Effect::NONE);
        ui.inert = false;
        if let Some(id) = closed {
            self.close(id);
        }
    }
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
        }
    }
}

impl Activity {
    /// The user started looking for photos.
    pub fn asked(&mut self, notices: &mut Notices) {
        let import = self.import.get_or_insert_with(|| Import::new(true));
        import.asked = true;
        // Counts again from now, as the engine may not have started yet.
        import.idle_since = None;
        notices.muted.remove(&Topic::Import);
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

    pub fn duplicates_found(&mut self, count: usize, notices: &mut Notices) {
        self.comparing = 0;
        let title = match count {
            0 => "No duplicates found".into(),
            _ => format!("{} with duplicates", counted(count, "picture")),
        };
        notices.done(Topic::Duplicates, title, String::new(), true);
    }

    /// When the next update is due without news.
    pub fn due(&self) -> Option<f64> {
        let import = self.import.as_ref()?;
        import.idle_since.map(|since| since + SETTLE)
    }

    pub fn update(&mut self, now: f64, progress: &Progress, notices: &mut Notices) {
        self.update_import(now, progress, notices);
        if progress.comparing > 0 {
            self.comparing = self.comparing.max(progress.comparing);
            let left = progress.comparing;
            // The first number is only a sign that the search has started.
            let known = self.comparing > 1;
            let note = known.then(|| format!("{} left", counted(left, "photo")));
            let done = known.then(|| 1.0 - left as f32 / self.comparing as f32);
            let title = "Looking for duplicates";
            notices.working(Topic::Duplicates, title, note.unwrap_or_default(), done);
        } else if std::mem::take(&mut self.comparing) > 0 {
            notices.dismiss(Topic::Duplicates);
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
        let (title, note, done) = if progress.files_left > 0 {
            let note = format!("{} left to read", counted(progress.files_left, "file"));
            ("Adding photos", note, None)
        } else if progress.folders_scanning > 0 || !busy {
            ("Looking for photos", String::new(), None)
        } else {
            let left = progress.thumbs_left;
            let done = thumbs as f32 / (thumbs + left) as f32;
            ("Making thumbnails", format!("{left} left"), Some(done))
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
        notices.done(Topic::Import, title, note, important);
    }

    fn update_folders(&mut self, notices: &mut Notices) {
        for folder in self.folders.iter() {
            let name = folder.path.file_name().unwrap_or(folder.path.as_os_str());
            let name = name.to_string_lossy();
            let topic = Topic::Folder(folder.id);
            if folder.offline && self.offline.insert(folder.id) {
                let title = format!("“{name}” is not connected");
                let note = "Its photos stay visible. If the folder was moved, find it again \
                            in the settings.";
                notices.tell_system(&title, note);
                notices.show(topic, Kind::Problem, &title, note.into());
            } else if !folder.offline && self.offline.remove(&folder.id) {
                let title = format!("“{name}” is connected again");
                notices.done(topic, title, String::new(), true);
            }
        }
        let exists = |id: &FolderId| self.folders.iter().any(|folder| folder.id == *id);
        self.offline.retain(exists);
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
        folders_scanning: 0,
        files_left: 0,
        thumbs_left: 0,
        thumbs_done: 0,
        comparing: 0,
        failed: 0,
    };

    fn titles(notices: &Notices) -> Vec<&str> {
        notices.iter().map(|n| n.title.as_str()).collect()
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
    fn an_import_has_one_card_from_start_to_result() {
        let (mut activity, mut notices) = started();
        notices.active = false;
        let reading = Progress {
            files_left: 5,
            ..IDLE
        };
        activity.update(10.0, &reading, &mut notices);
        assert!(titles(&notices).is_empty(), "may be over in a moment");
        activity.update(11.5, &reading, &mut notices);
        assert_eq!(titles(&notices), ["Adding photos"]);
        activity.count(15);
        // A break between two kinds of work is not the end.
        activity.update(12.0, &IDLE, &mut notices);
        assert_eq!(activity.due(), Some(12.0 + SETTLE));
        assert_eq!(titles(&notices), ["Adding photos"]);
        let making = Progress {
            thumbs_left: 1,
            thumbs_done: 3,
            failed: 1,
            ..IDLE
        };
        activity.update(13.0, &making, &mut notices);
        let kind = notices.iter().next().unwrap().kind;
        assert_eq!(kind, Kind::Working(Some(0.75)));
        let idle = Progress {
            thumbs_left: 0,
            ..making
        };
        activity.update(25.0, &idle, &mut notices);
        activity.update(27.0, &idle, &mut notices);
        let all: Vec<&Notice> = notices.iter().collect();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].kind, Kind::Done);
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
        activity.asked(&mut notices);
        activity.count(6);
        activity.update(10.0, &idle, &mut notices);
        activity.update(10.0 + SETTLE, &idle, &mut notices);
        assert_eq!(titles(&notices), ["4 photos added"]);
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
        activity.asked(&mut notices);
        activity.update(20.0, &IDLE, &mut notices);
        assert_eq!(titles(&notices), ["Looking for photos"]);
        activity.update(22.0, &IDLE, &mut notices);
        assert_eq!(titles(&notices), ["No new photos found"]);
    }

    #[test]
    fn a_closed_card_returns_only_with_the_result() {
        let (mut activity, mut notices) = started();
        let comparing = Progress {
            comparing: 100,
            ..IDLE
        };
        activity.update(10.0, &comparing, &mut notices);
        assert_eq!(titles(&notices), ["Looking for duplicates"]);
        notices.close(notices.cards[0].id);
        activity.update(11.0, &comparing, &mut notices);
        assert!(titles(&notices).is_empty());
        activity.duplicates_found(1, &mut notices);
        activity.update(12.0, &IDLE, &mut notices);
        assert_eq!(titles(&notices), ["1 picture with duplicates"]);
        // A search that is stopped just disappears.
        activity.update(20.0, &comparing, &mut notices);
        assert_eq!(titles(&notices), ["Looking for duplicates"]);
        activity.update(21.0, &IDLE, &mut notices);
        assert!(titles(&notices).is_empty());
    }

    #[test]
    fn folders_are_reported_once_when_they_come_and_go() {
        let folder = |offline| {
            Arc::new(vec![Folder {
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
        assert_eq!(titles(&notices), ["“Holiday” is connected again"]);
    }

    #[test]
    fn many_problems_do_not_fill_the_window() {
        let mut notices = Notices::default();
        for i in 0..20 {
            notices.problem("The disk is full");
            notices.problem(&format!("Problem {i}"));
        }
        assert_eq!(notices.iter().count(), MAX_CARDS);
        assert_eq!(notices.iter().last().unwrap().note, "Problem 19");
    }

    #[test]
    fn the_system_is_told_only_in_the_background_and_if_wanted() {
        let mut notices = Notices::default();
        notices.problem("One");
        assert!(notices.take_outbox(true).is_empty());
        notices.active = false;
        notices.problem("Two");
        assert!(notices.take_outbox(false).is_empty());
        notices.problem("Three");
        notices.problem("Three");
        let told = notices.take_outbox(true);
        assert_eq!(told.len(), 1);
        assert_eq!(told[0].note, "Three");
    }

    #[test]
    fn results_disappear_and_problems_stay() {
        for rate in [10, 60, 144] {
            let mut notices = Notices::default();
            notices.done(Topic::Import, "Done".into(), String::new(), false);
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
                notices.update(step, &interaction, false);
                time += step;
                // Without anyone to read it, it waits.
                notices.active = !(2.0..5.0).contains(&time);
                assert!(time < 20.0);
            }
            let expected = READING_TIME + 3.0;
            assert!((time - expected).abs() < 0.3, "{rate} fps: {time}");
            (0..rate).for_each(|_| notices.update(step, &interaction, false));
            assert_eq!(notices.cards.len(), 1);
            assert_eq!(titles(&notices), ["Something went wrong"]);
        }
    }
}
