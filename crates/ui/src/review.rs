//! Goes through pictures with duplicates, one at a time with its files side by side, and
//! asks before any of them goes to the recycle bin. What may go is decided by the engine.

use crate::appear::Fade;
use crate::counted::counted;
use crate::overlay::bytes;
use crate::photos::Place;
use crate::theme::{alpha, contrast, mix, rgb, Color, Theme};
use crate::widgets::{Id, Widgets, TARGET};
use crate::{icons::Icon, Rect};
use memories_engine::{Criterion, PhotoId, Picture, Progress, Removal, Removed, Review, Version};
use std::collections::HashMap;
use std::sync::Arc;

/// Seconds to appear, and then for the pictures.
const OPENING: f64 = 0.2;
const PICTURES: f64 = 0.15;

const CLOSE: Id = crate::widgets::Id(1400);
const BACK: Id = crate::widgets::Id(1401);
const NEXT: Id = crate::widgets::Id(1402);
const SKIP: Id = crate::widgets::Id(1403);
/// The files of this picture should go.
const MARK: Id = crate::widgets::Id(1404);
const MOVE: Id = crate::widgets::Id(1405);
const IDENTICAL: Id = crate::widgets::Id(1406);
const STOP: Id = crate::widgets::Id(1407);
/// Other files of the picture.
const PAGE_BACK: Id = crate::widgets::Id(1408);
const PAGE_NEXT: Id = crate::widgets::Id(1409);
const LOOK: Id = crate::widgets::Id(1410);
const GO_ON: Id = crate::widgets::Id(1411);
/// One for each file that is visible.
const FILES: Id = crate::widgets::Id(1420);
const MOST_FILES: usize = 60;

/// Logical pixels.
const PADDING: f32 = 12.0;
const GAP: f32 = 8.0;
const LINE: f32 = 17.0;
/// Of the text about a file.
const TEXT: f32 = 188.0;
/// A file with its picture above the text, or beside it in a low window.
const TALL: f32 = TEXT + 100.0;
const NARROW: f32 = 210.0;
const WIDE: f32 = 320.0;
const WIDEST: f32 = 460.0;
/// Below this, the buttons need two rows.
const ONE_ROW: f32 = 700.0;
const MESSAGE: f32 = 20.0;

/// Around the versions of a picture, from the best to the worst. The last one is for all
/// that are worse. Muted, so that nobody takes them for the colors of photos.
const VERSIONS: [Color; 6] = [
    rgb(0x8DB596),
    rgb(0x7FB5B5),
    rgb(0x8FA9D0),
    rgb(0xA899CF),
    rgb(0xCF99B4),
    rgb(0xB5A79C),
];

/// Darker on a light surface, or it could hardly be seen.
pub fn version_color(rank: usize, theme: &Theme) -> Color {
    let color = VERSIONS[rank.min(VERSIONS.len() - 1)];
    let steps = (0..=10).map(|i| mix(color, theme.ink, i as f32 / 10.0));
    let mut seen = steps.filter(|color| contrast(*color, theme.surface) >= 3.0);
    seen.next().unwrap_or(theme.ink)
}

/// What the system calls it.
pub const BIN: &str = if cfg!(windows) {
    "recycle bin"
} else {
    "trash"
};

/// Such as "3 files, 12 MB".
pub fn amount((files, size): (usize, u64)) -> String {
    format!("{}, {}", counted(files, "file"), bytes(size))
}

/// What the user does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Close,
    /// Another picture.
    Turn(bool),
    /// More files of the same picture.
    Page(bool),
    /// Whether a file stays.
    Toggle(usize),
    /// All files of this picture stay.
    Skip,
    /// The files that do not stay should go, and on to the next picture.
    Mark,
    Move,
    MoveIdentical,
    Stop,
    /// Searches for duplicates.
    Look,
    /// The result was read.
    GoOn,
}

/// What the window does then.
#[derive(Clone, Debug, PartialEq)]
pub enum Order {
    Close,
    /// Asks the user about these files. `true` if only identical ones may go.
    Ask(Vec<Removal>, (usize, u64), bool),
    Stop,
    Look,
}

/// What the user decided for a picture.
struct Decision {
    keep: Vec<bool>,
    /// The others should go.
    marked: bool,
}

pub struct Reviewing {
    /// Only the picture of this file.
    pub only: Option<PhotoId>,
    review: Option<Arc<Review>>,
    /// The picture that is shown, and the first of its files that is.
    at: usize,
    first: usize,
    /// How many files fit beside each other.
    fitting: usize,
    /// Of the pictures that were shown.
    decisions: HashMap<usize, Decision>,
    /// Why something was not possible.
    message: String,
    /// The user has agreed, and the result is not there yet.
    sent: bool,
    done: Option<Removed>,
    /// Where pictures belong, as of the last frame.
    pub places: Vec<Place>,
    fade: Fade,
    /// How visible the pictures are, which come when everything else is there.
    pictures: f32,
}

impl Reviewing {
    pub fn new(only: Option<PhotoId>) -> Self {
        Self {
            only,
            review: None,
            at: 0,
            first: 0,
            fitting: 1,
            decisions: HashMap::new(),
            message: String::new(),
            sent: false,
            done: None,
            places: Vec::new(),
            fade: Fade::new(OPENING),
            pictures: 0.0,
        }
    }

    pub fn close(&mut self) {
        self.fade.close();
    }

    pub fn is_open(&self) -> bool {
        self.fade.is_open()
    }

    pub fn is_gone(&self) -> bool {
        self.fade.is_gone()
    }

    /// Returns whether it is still moving.
    pub fn update(&mut self, seconds: f64) -> bool {
        let moving = self.fade.update(seconds);
        let goal = self.covers() as u32 as f32;
        let step = (seconds / PICTURES) as f32;
        self.pictures = match goal > 0.0 {
            true => (self.pictures + step).min(goal),
            false => 0.0,
        };
        moving || self.pictures != goal
    }

    /// Nothing behind it can be seen.
    pub fn covers(&self) -> bool {
        self.fade.is_open() && self.fade.shown() == 1.0
    }

    pub fn shown(&self) -> f32 {
        self.fade.shown()
    }

    pub fn pictures(&self) -> f32 {
        self.pictures
    }

    /// The files are known. What was decided stays for pictures that are the same.
    pub fn reviewed(&mut self, review: &Arc<Review>) {
        if self.sent {
            // There will be a newer one.
            return;
        }
        let old = self.review.replace(review.clone());
        let before = std::mem::take(&mut self.decisions);
        self.show(0);
        let Some(old) = old else { return };
        let files = |picture: &Picture| -> Vec<Removal> {
            // All of them, as the user has seen them.
            picture.removals(&vec![false; picture.files.len()])
        };
        let first = |picture: &Picture| picture.files[0].photo;
        let places = review.pictures.iter().enumerate();
        let places: HashMap<PhotoId, usize> = places.map(|(i, p)| (first(p), i)).collect();
        let mut now = None;
        for (index, decision) in before {
            let picture = &old.pictures[index];
            let Some(&place) = places.get(&first(picture)) else {
                continue;
            };
            if files(&review.pictures[place]) == files(picture) {
                self.decisions.insert(place, decision);
            }
            if index == self.at {
                now = Some(place);
            }
        }
        self.show(now.unwrap_or(self.at));
    }

    /// Files were moved, or could not be.
    pub fn removed(&mut self, result: &Removed) {
        self.sent = false;
        self.done = Some(result.clone());
    }

    /// The user has agreed.
    pub fn sent(&mut self) {
        self.sent = true;
        self.message.clear();
    }

    fn show(&mut self, index: usize) {
        let count = self.review.as_ref().map_or(0, |r| r.pictures.len());
        self.at = index.min(count.saturating_sub(1));
        self.first = 0;
        self.message.clear();
        if let Some(picture) = self.review.as_ref().and_then(|r| r.pictures.get(self.at)) {
            let decision = || Decision {
                keep: picture.proposed(),
                marked: false,
            };
            self.decisions.entry(self.at).or_insert_with(decision);
        }
    }

    /// The picture that is shown, with what was decided.
    fn now(&self) -> Option<(&Picture, &Decision)> {
        let picture = self.review.as_ref()?.pictures.get(self.at)?;
        Some((picture, self.decisions.get(&self.at)?))
    }

    /// What goes if the user agrees: of all pictures that were marked, or of the only one.
    fn chosen(&self) -> (Vec<Removal>, (usize, u64)) {
        let mut out = (Vec::new(), (0, 0));
        let Some(review) = &self.review else {
            return out;
        };
        for (index, decision) in &self.decisions {
            if decision.marked || self.only.is_some() {
                let picture = &review.pictures[*index];
                out.0.extend(picture.removals(&decision.keep));
                let (files, bytes) = picture.savings(&decision.keep);
                out.1 = (out.1 .0 + files, out.1 .1 + bytes);
            }
        }
        out
    }

    pub fn act(&mut self, act: Act, progress: &Progress) -> Option<Order> {
        let working = self.is_working(progress);
        let reading = self.done.is_some() || self.now().is_none();
        match act {
            Act::Close => return Some(Order::Close),
            Act::Stop => return Some(Order::Stop),
            Act::Look => return Some(Order::Look),
            Act::GoOn => {
                self.done = None;
                self.message.clear();
            }
            // Nothing changes behind the back of the user, and nothing that is not visible.
            _ if working || reading => {}
            Act::Turn(true) => {
                let last = self.review.as_ref().map_or(0, |r| r.pictures.len()) - 1;
                if self.at < last {
                    self.show(self.at + 1);
                }
            }
            Act::Turn(false) => self.show(self.at.saturating_sub(1)),
            Act::Page(next) => {
                let count = self.now().map_or(0, |(picture, _)| picture.files.len());
                let first = match next {
                    true => self.first + self.fitting,
                    false => self.first.saturating_sub(self.fitting),
                };
                if first < count {
                    self.first = first;
                }
            }
            Act::Toggle(file) => {
                let review = self.review.clone()?;
                let picture = &review.pictures[self.at];
                let decision = self.decisions.get_mut(&self.at)?;
                if file < picture.files.len() {
                    let result = picture.toggle(file, &mut decision.keep);
                    decision.marked &= decision.keep.contains(&false);
                    self.message = match result {
                        Ok(()) => String::new(),
                        Err(why) => format!("File {} has to stay. {why}", file + 1),
                    };
                }
            }
            Act::Skip => {
                self.decisions.get_mut(&self.at)?.marked = false;
                return self.act(Act::Turn(true), progress);
            }
            Act::Mark => {
                let decision = self.decisions.get_mut(&self.at)?;
                if decision.keep.contains(&false) {
                    decision.marked = true;
                    return self.act(Act::Turn(true), progress);
                }
                self.message = "All files of this picture stay".into();
            }
            Act::Move => {
                let (files, size) = self.chosen();
                if !files.is_empty() {
                    return Some(Order::Ask(files, size, false));
                }
                self.message = match self.only {
                    Some(_) => "All files of this picture stay".into(),
                    None => "First choose for a picture that its files can go".into(),
                };
            }
            Act::MoveIdentical => {
                let review = self.review.as_ref().filter(|_| self.only.is_none())?;
                if !review.identical.is_empty() {
                    let size = review.identical_savings;
                    return Some(Order::Ask(review.identical.clone(), size, true));
                }
            }
        }
        None
    }

    /// The one that Enter stands for if no control has the focus.
    pub fn usual(&self) -> Act {
        match (&self.done, self.only) {
            (Some(_), _) => Act::GoOn,
            (None, Some(_)) => Act::Move,
            (None, None) => Act::Mark,
        }
    }

    fn is_working(&self, progress: &Progress) -> bool {
        self.sent || progress.removing[0] > 0
    }

    pub fn draw(
        &mut self,
        ui: &mut Widgets,
        window: Rect,
        inside: Rect,
        progress: &Progress,
    ) -> Option<Act> {
        self.places.clear();
        let window_scale = ui.scale;
        ui.surface(window, 0.0);
        ui.steady = true;
        let rows = |s: f32| 1.0 + (inside.w < ONE_ROW * s) as u32 as f32;
        // Everything has to be there, so all of it is smaller in a tiny window.
        let least = 2.0 * PADDING + (1.0 + rows(ui.scale)) * (TARGET + GAP);
        let least = least + TEXT + 8.0 + MESSAGE + GAP;
        ui.scale = ui.scale.min(inside.h / least).min(inside.w / WIDE);
        let s = ui.scale;
        let (padding, gap, target) = (PADDING * s, GAP * s, TARGET * s);
        let (left, right) = (inside.x + padding, inside.x + inside.w - padding);
        let mut act = None;

        let top = inside.y + padding;
        let close = Rect::new(right - target, top, target, target);
        if ui.icon_button(CLOSE, close, Icon::Close) {
            act = Some(Act::Close);
        }
        let working = self.is_working(progress);
        let count = self.review.as_ref().map_or(0, |r| r.pictures.len());
        let shows = !working && self.done.is_none() && count > 0;
        let mut x = left;
        if shows && count > 1 {
            for (id, label, next) in [(BACK, "←", false), (NEXT, "→", true)] {
                let rect = Rect::new(x, top, target, target);
                if ui.button(id, rect, None, label, false) {
                    act = Some(Act::Turn(next));
                }
                x += target + gap;
            }
        }
        let (title, note) = self.heading(shows, count);
        let middle = top + target / 2.0;
        ui.two_lines(x + 4.0 * s, middle, close.x - x - 2.0 * gap, &title, &note);

        // From below.
        let buttons = self.buttons(working, shows);
        let columns = if inside.w < ONE_ROW * s { 2 } else { 4 };
        let columns = columns.min(buttons.len()).max(1);
        let width = (right - left + gap) / columns as f32 - gap;
        let width = width.min(WIDEST * s);
        // Long labels get a row of their own if there is room for one more.
        let mut places: Vec<(usize, usize, bool)> = Vec::new();
        let roomy = inside.h > (least + 200.0) * s;
        let (mut row, mut next) = (0, 0);
        for (_, label, ..) in &buttons {
            let long = columns == 2 && ui.text.width(label, 15.0 * s) + 24.0 * s > width;
            let whole = long && roomy;
            if next == columns || whole && next > 0 {
                (row, next) = (row + 1, 0);
            }
            places.push((row, next, whole));
            next = if whole { columns } else { next + 1 };
        }
        let rows = places.last().map_or(0, |(row, ..)| row + 1) as f32;
        let mut bottom = inside.y + inside.h - padding - rows * (target + gap) + gap;
        for ((id, label, main, what), (row, column, whole)) in buttons.iter().zip(places) {
            let rect = Rect::new(
                left + column as f32 * (width + gap),
                bottom + row as f32 * (target + gap),
                if whole { right - left } else { width },
                target,
            );
            if ui.button(*id, rect, None, label, *main) {
                act = Some(*what);
            }
        }
        bottom -= gap;
        let area = Rect::new(
            left,
            top + target + gap,
            right - left,
            bottom - top - target - gap,
        );
        if !shows {
            self.draw_news(ui, area, working, progress);
        } else {
            act = self.draw_files(ui, area).or(act);
        }
        ui.steady = false;
        ui.scale = window_scale;
        act
    }

    fn heading(&self, shows: bool, count: usize) -> (String, String) {
        let title = "Remove duplicates".to_owned();
        let Some((picture, decision)) = self.now().filter(|_| shows) else {
            return (title, String::new());
        };
        let all = picture.files.len();
        let stay = decision.keep.iter().filter(|keep| **keep).count();
        let mut note = match stay == all {
            true => format!("All {all} files stay"),
            false => format!("{stay} of {all} files stay"),
        };
        if decision.marked {
            note += "  ·  Chosen, but nothing has moved yet";
        }
        match count {
            1 => (title, note),
            _ => (format!("Picture {} of {count}", self.at + 1), note),
        }
    }

    fn buttons(&self, working: bool, shows: bool) -> Vec<(Id, String, bool, Act)> {
        if working {
            return vec![(STOP, "Stop".into(), true, Act::Stop)];
        }
        if self.done.is_some() {
            return vec![(GO_ON, "Go on".into(), true, Act::GoOn)];
        }
        let Some((picture, decision)) = self.now().filter(|_| shows) else {
            // Not while the files are being looked up.
            let look = self.review.is_some() && self.only.is_none();
            let look = look.then(|| (LOOK, "Look for duplicates".into(), true, Act::Look));
            return look.into_iter().collect();
        };
        let (_, chosen) = self.chosen();
        let size = match chosen.0 {
            0 => String::new(),
            _ => format!(" {}", amount(chosen)),
        };
        let to_bin = (MOVE, format!("Move{size} to the {BIN}…"), chosen.0 > 0);
        let to_bin = (to_bin.0, to_bin.1, to_bin.2, Act::Move);
        if self.only.is_some() {
            return vec![to_bin];
        }
        let own = picture.savings(&decision.keep);
        let mark = match own.0 {
            0 => "All files stay".into(),
            _ => format!("{} can go", amount(own)),
        };
        let mut out = vec![
            (SKIP, "Keep all, next".into(), false, Act::Skip),
            (MARK, mark, own.0 > 0 && !decision.marked, Act::Mark),
            to_bin,
        ];
        let all = self.review.as_ref().map(|r| r.identical_savings);
        if let Some(all) = all.filter(|(files, _)| *files > 0) {
            let label = format!("All identical: {}…", amount(all));
            out.push((IDENTICAL, label, false, Act::MoveIdentical));
        }
        out
    }

    /// Text in place of the files.
    fn draw_news(&self, ui: &mut Widgets, area: Rect, working: bool, progress: &Progress) {
        let s = ui.scale;
        let mut lines: Vec<(String, f32)> = Vec::new();
        if working {
            let [left, all] = progress.removing;
            lines.push(("Removing duplicates".into(), 20.0));
            lines.push((format!("{left} of {all} files left"), 14.0));
            lines.push((progress.file.clone(), 14.0));
        } else if let Some(done) = &self.done {
            let moved = (done.files, done.bytes);
            lines.push((format!("Moved to the {BIN}: {}", amount(moved)), 20.0));
            if done.stopped {
                lines.push(("You have stopped it".into(), 14.0));
            }
            if let Some(error) = &done.error {
                lines.push((format!("It stopped early: {error}"), 14.0));
            }
            if !done.skipped.is_empty() {
                let stay = counted(done.skipped.len(), "file");
                lines.push((format!("Because of doubt, not moved: {stay}"), 14.0));
            }
            lines.extend(done.skipped.iter().map(|why| (why.clone(), 13.0)));
        } else if self.review.is_none() {
            lines.push(("Looking at the files…".into(), 16.0));
        } else {
            lines.push(("There are no duplicates that are known".into(), 16.0));
        }
        let mut y = area.y + 12.0 * s;
        let end = area.y + area.h;
        let count = lines.len();
        for (i, (line, size)) in lines.into_iter().enumerate() {
            let parts = ui.text.wrapped(&line, size * s, area.w, 3);
            let high = (size + 5.0) * s;
            let rest = if i + 1 < count { high } else { 0.0 };
            if y + parts.len() as f32 * high + rest > end {
                let more = format!("… and {} more, which are in the log", count - i);
                return ui.label(&more, area.x, y + high / 2.0, area.w, size, 0.8);
            }
            for part in parts {
                ui.label(&part, area.x, y + high / 2.0, area.w, size, 0.95);
                y += high;
            }
            y += 4.0 * s;
        }
    }

    fn draw_files(&mut self, ui: &mut Widgets, area: Rect) -> Option<Act> {
        let review = self.review.clone()?;
        let picture = review.pictures.get(self.at)?;
        let keep = self.decisions.get(&self.at)?.keep.clone();
        let count = picture.files.len();
        let ranks = picture.ranks();
        let s = ui.scale;
        let (gap, target) = (GAP * s, TARGET * s);
        let mut act = None;

        let message = MESSAGE * s;
        let room = |bar: f32| area.h - bar - gap;
        let grid = |high: f32| {
            let beside = high < TALL * s;
            let least = if beside { WIDE } else { NARROW } * s;
            let columns = ((area.w + gap) / (least + gap)) as usize;
            // Side by side is the point of it, even on a phone.
            let columns = columns.max(if beside { 1 } else { 2 });
            let rows = ((high + gap) / (TALL * s + gap)) as usize;
            (beside, columns, columns * rows.max(1))
        };
        let (_, _, fitting) = grid(room(message));
        let paged = count > fitting;
        let bar = if paged { target } else { message };
        let high = room(bar);
        let (beside, columns, fitting) = grid(high);
        self.fitting = fitting.min(MOST_FILES);
        self.first = self.first / self.fitting * self.fitting;
        let shown = self.first..count.min(self.first + self.fitting);
        let columns = columns.min(shown.len()).max(1);
        let rows = shown.len().div_ceil(columns) as f32;
        let width = ((area.w + gap) / columns as f32 - gap).min(WIDEST * s);
        let height = (high + gap) / rows - gap;
        let start = area.x + (area.w - columns as f32 * (width + gap) + gap) / 2.0;
        for (i, file) in shown.clone().enumerate() {
            let card = Rect::new(
                start + (i % columns) as f32 * (width + gap),
                area.y + (i / columns) as f32 * (height + gap),
                width,
                height,
            );
            let about = Card {
                number: file + 1,
                version: &picture.files[file],
                stays: keep[file],
                word: picture.word(file),
                color: version_color(ranks[file], ui.theme),
                reason: picture.reason(file, &keep),
            };
            if about.draw(ui, FILES + i as u64, card, beside, &mut self.places) {
                act = Some(Act::Toggle(file));
            }
        }

        let y = area.y + area.h - bar;
        let mut end = area.x + area.w;
        if paged {
            for (id, icon, next) in [(PAGE_NEXT, Icon::Down, true), (PAGE_BACK, Icon::Up, false)] {
                end -= target;
                if ui.icon_button(id, Rect::new(end, y, target, target), icon) {
                    act = Some(Act::Page(next));
                }
                end -= gap;
            }
        }
        let hint = "Press a file to change whether it stays";
        let mut text = match self.message.as_str() {
            "" => hint.to_owned(),
            message => message.to_owned(),
        };
        if paged && self.message.is_empty() {
            text = format!(
                "Files {} to {} of {count}  ·  {hint}",
                shown.start + 1,
                shown.end
            );
        }
        let strength = if self.message.is_empty() { 0.7 } else { 1.0 };
        ui.label(&text, area.x, y + bar / 2.0, end - area.x, 14.0, strength);
        act
    }
}

/// One file.
struct Card<'a> {
    number: usize,
    version: &'a Version,
    stays: bool,
    /// How it compares with the best one, also as the color of the outline.
    word: &'static str,
    color: Color,
    reason: String,
}

impl Card<'_> {
    /// Returns whether it was pressed.
    fn draw(
        &self,
        ui: &mut Widgets,
        id: Id,
        rect: Rect,
        beside: bool,
        places: &mut Vec<Place>,
    ) -> bool {
        let s = ui.scale;
        let v = self.version;
        let (clicked, reaction) = ui.target(id, rect);
        let theme = ui.theme;
        let fill = alpha(theme.ink, 0.05 + 0.05 * reaction.max(0.0));
        // The color tells the version, and the width whether it stays.
        let line = if self.stays { 4.0 } else { 2.0 } * s;
        ui.shapes.bordered(rect, 12.0 * s, fill, line, self.color);
        let padding = 8.0 * s;
        let inner = rect.inset(padding);
        let (picture, text) = if beside {
            let wide = inner.w * 0.4;
            let rest = inner.w - wide - padding;
            (
                Rect::new(inner.x, inner.y, wide, inner.h),
                Rect::new(inner.x + wide + padding, inner.y, rest, inner.h),
            )
        } else {
            let high = inner.h - (TEXT - 8.0) * s;
            (
                Rect::new(inner.x, inner.y, inner.w, high),
                Rect::new(inner.x, inner.y + high, inner.w, inner.h - high),
            )
        };
        ui.shapes.rounded(picture, 6.0 * s, alpha(theme.ink, 0.06));
        places.push(Place {
            photo: v.photo,
            pixels: (v.width, v.height),
            rect: picture,
            part: None,
        });

        let mut y = text.y + 14.0 * s;
        let state = match self.stays {
            true => format!("{}  ·  Stays  ·  {}", self.number, self.word),
            false => format!("{}  ·  Can go  ·  {}", self.number, self.word),
        };
        let color = if self.stays { theme.accent } else { theme.ink };
        let state = ui.text.fitted(&state, 16.0 * s, text.w);
        ui.text.draw(ui.shapes, &state, text.x, y, 16.0 * s, color);
        y += 20.0 * s;
        for line in self.lines(ui, text.w) {
            ui.label(&line, text.x, y, text.w, 13.0, 0.9);
            y += LINE * s;
        }
        clicked
    }

    fn lines(&self, ui: &mut Widgets, width: f32) -> Vec<String> {
        let v = self.version;
        let size = 13.0 * ui.scale;
        let mut lines = ui.text.wrapped(&self.reason, size, width, 2);
        let mut facts = vec![v.kind.to_owned(), bytes(v.size)];
        if v.width > 0 {
            facts.insert(1, format!("{} × {}", v.width, v.height));
        }
        if let Some(raw) = &v.raw {
            facts.push(format!("with a RAW file, {}", bytes(raw.size)));
        }
        facts.retain(|fact| !fact.is_empty());
        lines.extend(ui.text.wrapped(&facts.join("  ·  "), size, width, 2));
        lines.push(match v.taken.map(date) {
            Some(date) => date,
            None => "No date".into(),
        });
        lines.push(v.device.clone().unwrap_or("No camera".into()));
        let name = v.path.file_name().unwrap_or_default().to_string_lossy();
        lines.push(name.into_owned());
        // The end of a long path says more than its beginning.
        let mut folder = v.path.parent().unwrap_or(&v.path);
        let whole = folder.display().to_string();
        let mut shown = whole.clone();
        while ui.text.wrapped(&shown, size, width, 3).len() > 2 {
            let mut parts = folder.components();
            parts.next();
            folder = parts.as_path();
            if folder.as_os_str().is_empty() {
                shown = whole;
                break;
            }
            shown = format!("…{}{}", std::path::MAIN_SEPARATOR, folder.display());
        }
        lines.extend(ui.text.wrapped(&shown, size, width, 2));
        lines
    }
}

pub fn date(taken: i64) -> String {
    let day = Criterion::Day.date_label(taken.div_euclid(86_400));
    let minutes = taken.rem_euclid(86_400) / 60;
    let day = day.unwrap_or_default();
    format!("{day} {:02}:{:02}", minutes / 60, minutes % 60)
}
