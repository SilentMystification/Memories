//! What narrows down the library: search, stars, colors and picks, and how photos are
//! grouped. Slides in from the top.
//!
//! Stars, colors and picks are words of the search. So they can be combined with
//! everything else, and saved with it as a group that fills itself.

use crate::appear::Drawer;
use crate::icons::Icon;
use crate::menu::marks;
use crate::panel::criterion_name;
use crate::picker::{Answer, Picker};
use crate::terms::is_either;
use crate::theme::{alpha, LABELS};
use crate::widgets::{Id, Widgets, TARGET};
use crate::{Point, Rect};
use memories_engine::{
    fields, Criterion, Level, Preferences, Snapshot, MOST_CRITERIA, PLACES_CREDIT,
};

/// Logical pixels.
const WIDTH: f32 = 960.0;
/// The most of a window that it takes, if that is wider than high.
const SHARE: f32 = 0.8;
/// From this width on, there are two columns.
const WIDE: f32 = 700.0;
const PADDING: f32 = 16.0;
const GAP: f32 = 8.0;
/// Most of the height of the window, so that some photos stay visible.
const HIGHEST: f32 = 0.85;

/// The button. The slider has the next number.
const LOCATION: Id = crate::widgets::Id(15);
const TRIP: Id = crate::widgets::Id(17);
const IMPORT: Id = crate::widgets::Id(18);
const BURSTS: Id = crate::widgets::Id(43);
const LIVE: Id = crate::widgets::Id(4398);
const STARS: Id = crate::widgets::Id(1130);
const COLORS: Id = crate::widgets::Id(1140);
const FLAGS: Id = crate::widgets::Id(1150);
const ON_THIS_DAY: Id = crate::widgets::Id(1650);
const CLOSE: Id = crate::widgets::Id(1155);
const CLEAR: Id = crate::widgets::Id(1156);
const COPY: Id = crate::widgets::Id(1157);
const PASTE: Id = crate::widgets::Id(1158);
/// Two buttons, where there is room for one column only.
const TABS: Id = crate::widgets::Id(1163);
/// The program cannot use the clipboard there yet.
const CLIPBOARD: bool = !cfg!(target_os = "ios");

/// Words that say whether a photo was picked or rejected, or has no stars.
const FLAG_WORDS: [(&str, &str); 3] = [
    ("✓ Picked", "is:picked"),
    ("✕ Rejected", "is:rejected"),
    ("No stars", "is:unrated"),
];
const COLOR: &str = "color:";

/// What the user did.
#[derive(Clone, Debug, PartialEq)]
pub enum Find {
    /// Keeps what was found.
    Close,
    Preferences(Box<Preferences>),
    /// Search for this instead.
    Text(String),
    Answer(Answer),
    /// Copy the search, or put a copied one there.
    Copy,
    Paste,
}

#[derive(Default)]
pub struct Finder {
    pub drawer: Drawer,
    /// Where there is one column only: whether that has the groups and what to show only, and
    /// not the suggestions.
    pub filtering: bool,
    /// Where it was drawn.
    area: Rect,
    /// Where the scrolled part of it begins.
    top: f32,
    /// Height of everything in it.
    content: f32,
}

fn is_stars(word: &str) -> bool {
    !word.is_empty() && word.chars().all(|c| c == '★')
}

/// Stars that a photo needs, no more and no less.
fn stars(text: &str) -> usize {
    let word = text.split_whitespace().find(|word| is_stars(word));
    word.map_or(0, |word| word.chars().count())
}

fn has(text: &str, word: &str) -> bool {
    let mut words = text.split_whitespace();
    words.any(|other| other.eq_ignore_ascii_case(word))
}

/// The text with another word in place of those that `old` finds. With a space at the
/// end, so that the user can go on typing.
pub(crate) fn with_word(text: &str, old: impl Fn(&str) -> bool, new: Option<&str>) -> String {
    let kept: Vec<&str> = text.split_whitespace().filter(|word| !old(word)).collect();
    // The new word is for all of what is there, not only for the last part.
    let alternatives = kept.iter().any(|word| is_either(word));
    let mut out = kept.join(" ");
    if let Some(new) = new {
        if alternatives && !is_bracketed(&out) {
            out = format!("({out})");
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(new);
    }
    if !out.is_empty() {
        out.push(' ');
    }
    out
}

/// Whether alternatives are only inside of brackets.
fn is_bracketed(text: &str) -> bool {
    let mut depth = 0;
    let mut outside = String::new();
    for letter in text.chars() {
        match letter {
            '(' => depth += 1,
            ')' => depth -= 1,
            letter if depth == 0 => outside.push(letter),
            _ => {}
        }
    }
    let mut words = outside.split_whitespace();
    !words.any(is_either)
}

/// One column.
struct Column {
    left: f32,
    width: f32,
    y: f32,
}

impl Column {
    fn heading(&mut self, ui: &mut Widgets, text: &str) {
        let s = ui.scale;
        self.y += 6.0 * s;
        ui.label(text, self.left, self.y + 10.0 * s, self.width, 13.0, 0.7);
        self.y += 24.0 * s;
    }
}

impl Finder {
    /// The pointer is on it.
    pub fn contains(&self, at: Point) -> bool {
        self.drawer.is_visible() && self.area.contains(at)
    }

    /// Scrolls so that the control with the keyboard focus is visible.
    pub fn reveal(&mut self, target: Rect, scale: f32) {
        let end = self.area.y + self.area.h - (TARGET + 2.0 * GAP) * scale;
        if target.y < self.top {
            self.drawer.scroll_by(target.y - self.top);
        } else if target.y + target.h > end {
            self.drawer.scroll_by(target.y + target.h - end);
        }
    }

    /// `text` is what is searched for now.
    pub fn draw(
        &mut self,
        ui: &mut Widgets,
        inside: Rect,
        picker: Option<&mut Picker>,
        text: &str,
        preferences: &Preferences,
        snapshot: &Snapshot,
    ) -> Option<Find> {
        let s = ui.scale;
        let (gap, target, padding) = (GAP * s, TARGET * s, PADDING * s);
        let shown = self.drawer.shown();
        ui.inert = !self.drawer.open;
        // Photos are still visible, but not what matters now.
        let window = Rect::new(
            0.0,
            0.0,
            inside.w + 2.0 * inside.x,
            inside.h + 2.0 * inside.y,
        );
        let veil = ui.theme.veil(0.4 * shown);
        ui.shapes.rounded(window, 0.0, veil);

        // Lying down, photos stay visible on both sides of it.
        let most = match inside.w > inside.h {
            // But not so narrow that it loses its second column.
            true => (SHARE * inside.w).max(WIDE * s + 2.0 * padding),
            false => inside.w,
        };
        let width = (WIDTH * s).min(most).min(inside.w);
        let inner = width - 2.0 * padding;
        let two = inner >= WIDE * s;
        let bar = target + gap;
        let first = 420.0 * s;
        let content = if self.content > 0.0 {
            self.content
        } else {
            first
        };
        let height = match two {
            true => content + bar,
            // It stays as high as it is when the other one of its two parts is shown.
            false => HIGHEST * inside.h,
        };
        let height = height.min(HIGHEST * inside.h).max(bar + target);
        let height = height.min(inside.h);
        let hidden = (1.0 - shown) * (height + inside.y);
        let area = Rect::new(
            inside.x + (inside.w - width) / 2.0,
            inside.y - hidden,
            width,
            height,
        );
        self.area = area;
        ui.surface(area, 16.0);
        let half = (inner - 2.0 * padding) / 2.0;
        let mut find = None;
        let mut picker = picker;
        // Above what is scrolled, so that the way to the other part is always there.
        let mut head = 0.0;
        if !two {
            let left = area.x + padding;
            let mut y = area.y + gap;
            if let Some(picker) = &mut picker {
                if picker.draw_field(ui, Rect::new(left, y, inner, target)) {
                    self.filtering = false;
                }
                y += target + gap;
            }
            let wide = (inner - gap) / 2.0;
            for (i, name) in ["Suggestions", "Categories and grouping"]
                .into_iter()
                .enumerate()
            {
                let rect = Rect::new(left + i as f32 * (wide + gap), y, wide, target);
                let front = self.filtering == (i == 1);
                if ui.button(TABS + i as u64, rect, None, name, front) {
                    self.filtering = i == 1;
                }
            }
            head = y + target - area.y;
        }
        let view = Rect::new(
            area.x,
            area.y + head,
            area.w,
            (height - bar - head).max(0.0),
        );
        self.top = view.y;
        ui.clip(Some(view));
        let top = self.drawer.start(view.y);

        let mut column = Column {
            left: area.x + padding,
            width: if two { half } else { inner },
            y: top + gap,
        };
        let mut lowest = column.y;
        if let Some(picker) = picker {
            let known = &snapshot.fields;
            // It has all of the height and stays where it is, and only its suggestions are
            // scrolled. Where not even a few of them fit, all moves together.
            let field = if two { 0.0 } else { target + gap };
            let least = picker.least_height(column.width, s) - field;
            let stays = view.h - gap >= least;
            let height = (view.h - gap).max(least);
            let y = if stays { view.y + gap } else { column.y };
            let at = [column.left, y, column.width];
            if two || !self.filtering {
                let (answer, end) = match two {
                    true => picker.draw_search(ui, at, height, view, known),
                    false => picker.draw_suggestions(ui, at, height, view, known),
                };
                find = answer.map(Find::Answer);
                // For the height of the window.
                lowest = if stays { top + gap + least } else { end };
            } else {
                picker.hide_suggestions();
            }
        }
        // The groups and what to show only are beside it, if there is room.
        if two {
            column = Column {
                left: area.x + padding + half + 2.0 * padding,
                width: half,
                y: top,
            };
        }
        if two || self.filtering {
            find = find.or(grouping(ui, &mut column, preferences, snapshot));
            find = find.or(filters(ui, &mut column, text, snapshot));
            lowest = lowest.max(column.y);
        }
        self.content = lowest - top;
        self.drawer.end(lowest, view.y + view.h);
        ui.clip(None);

        let [middle, _] = area.center();
        let y = area.y + height - bar + gap / 2.0;
        let close = Rect::new(middle - target / 2.0, y, target, target);
        if ui
            .called("Close the search")
            .plain_button(CLOSE, close, Icon::Up)
        {
            find = Some(Find::Close);
        }
        let room = middle - target / 2.0 - area.x - padding - gap;
        if !text.trim().is_empty() && room >= target {
            let wide = room.min(150.0 * s);
            let clear = Rect::new(area.x + padding, y, wide, target);
            if ui.button(CLEAR, clear, None, "Show all", false) {
                find = Some(Find::Text(String::new()));
            }
        }
        // At the right, for those without a keyboard.
        if CLIPBOARD && room >= 2.0 * target + gap {
            let paste = Rect::new(area.x + area.w - padding - target, y, target, target);
            let copy = Rect::new(paste.x - gap - target, y, target, target);
            let named = ui.called("Paste a search");
            if named.plain_button(PASTE, paste, Icon::Paste) {
                find = Some(Find::Paste);
            }
            if !text.trim().is_empty() {
                let named = ui.called("Copy this search");
                if named.plain_button(COPY, copy, Icon::Copy) {
                    find = Some(Find::Copy);
                }
            }
        }
        ui.inert = false;
        find
    }
}

fn filters(ui: &mut Widgets, column: &mut Column, text: &str, snapshot: &Snapshot) -> Option<Find> {
    let s = ui.scale;
    let (gap, target) = (GAP * s, TARGET * s);
    let mut find = None;
    column.heading(ui, "Show only");
    let row = |column: &Column| Rect::new(column.left, column.y, column.width, target);

    let count = stars(text);
    let rect = row(column);
    let tapped = marks(ui, STARS, rect, rect, |ui, n, at| {
        let ink = ui.theme.ink;
        let on = n < count;
        let color = if on {
            ui.theme.accent
        } else {
            alpha(ink, 0.25)
        };
        let size = 24.0 * s;
        ui.text
            .draw(ui.shapes, "★", at[0] - size / 2.0, at[1], size, color);
    });
    if let Some(n) = tapped {
        // The same again takes it away.
        let new = (n + 1 != count).then(|| "★".repeat(n + 1));
        find = Some(Find::Text(with_word(text, is_stars, new.as_deref())));
    }
    column.y += target + gap;

    let words: Vec<String> = snapshot
        .fields
        .values_of(fields::COLOR)
        .iter()
        .take(LABELS.len())
        .map(|value| format!("{COLOR}{}", value.name.to_lowercase()))
        .collect();
    if !words.is_empty() {
        // Both ways to write it are the same.
        let usual = text.replace("colour:", COLOR);
        let rect = row(column);
        let tapped = marks(ui, COLORS, rect, rect, |ui, n, at| {
            let on = words.get(n).is_some_and(|word| has(&usual, word));
            let line = if on { 3.0 * s } else { 0.0 };
            let ink = ui.theme.ink;
            ui.shapes.circle(at, 12.0 * s, LABELS[n], line, ink);
        });
        if let Some(word) = tapped.and_then(|n| words.get(n)) {
            let new = (!has(&usual, word)).then_some(word.as_str());
            let old = |word: &str| word.to_lowercase().starts_with(COLOR);
            find = Some(Find::Text(with_word(&usual, old, new)));
        }
        column.y += target + gap;
    }

    let cell = (column.width - 2.0 * gap) / 3.0;
    for (i, (name, word)) in FLAG_WORDS.into_iter().enumerate() {
        let x = column.left + i as f32 * (cell + gap);
        let on = has(text, word);
        let rect = Rect::new(x, column.y, cell, target);
        if ui.button(FLAGS + i as u64, rect, None, name, on) {
            // A photo cannot be picked and rejected.
            let old = |other: &str| match i {
                2 => other.eq_ignore_ascii_case(word),
                _ => FLAG_WORDS[..2]
                    .iter()
                    .any(|(_, word)| other.eq_ignore_ascii_case(word)),
            };
            find = Some(Find::Text(with_word(text, old, (!on).then_some(word))));
        }
    }
    column.y += target + gap;
    let word = "is:onthisday";
    let on = has(text, word);
    if ui.button(
        ON_THIS_DAY,
        row(column),
        None,
        "On this day in earlier years",
        on,
    ) {
        let old = |other: &str| other.eq_ignore_ascii_case(word);
        find = Some(Find::Text(with_word(text, old, (!on).then_some(word))));
    }
    column.y += target + gap;
    find
}

fn grouping(
    ui: &mut Widgets,
    column: &mut Column,
    preferences: &Preferences,
    snapshot: &Snapshot,
) -> Option<Find> {
    let s = ui.scale;
    let (gap, target) = (GAP * s, TARGET * s);
    let mut change = None;
    let mut set = |edit: &dyn Fn(&mut Preferences)| {
        let mut new = preferences.clone();
        edit(&mut new);
        change = Some(Find::Preferences(new.into()));
    };
    column.heading(ui, "Group photos by, in the order you tap");
    let (left, width) = (column.left, column.width);
    let mut y = column.y;
    let columns = ((width / (120.0 * s)) as usize).max(3);
    let cell = (width - gap * (columns - 1) as f32) / columns as f32;
    // Groups and tags of the user work like all others.
    let fields = snapshot.fields.fields.iter();
    let own = fields.map(|field| (Id(100) + field.id as u64, Criterion::Field(field.id)));
    // One button for location. The slider below says how fine it is.
    let is_place = |criterion: &Criterion| matches!(criterion, Criterion::Location(_));
    let place = preferences.criteria.iter().find(|c| is_place(c)).copied();
    let location = (
        LOCATION,
        place.unwrap_or(Criterion::Location(Level::default())),
    );
    let trip = (TRIP, Criterion::Trip);
    let import = (IMPORT, Criterion::Import);
    // The numbers after 14 are taken by the others.
    let usual = [10, 11, 12, 13, 14, 1160, 1161, 1162]
        .map(Id)
        .into_iter()
        .zip(Criterion::ALL)
        .chain([location, trip, import]);
    let all: Vec<(Id, Criterion)> = usual.chain(own).collect();
    for (i, &(id, criterion)) in all.iter().enumerate() {
        let rect = Rect::new(
            left + (i % columns) as f32 * (cell + gap),
            y + (i / columns) as f32 * (target + gap),
            cell,
            target,
        );
        let position = preferences.criteria.iter().position(|c| *c == criterion);
        let name = criterion_name(criterion, snapshot);
        let label = match position {
            Some(n) => format!("{}  {name}", n + 1),
            None => name.to_owned(),
        };
        if ui.button(id, rect, None, &label, position.is_some()) {
            set(&|new| match position {
                Some(n) => drop(new.criteria.remove(n)),
                None if new.criteria.len() < MOST_CRITERIA => new.criteria.push(criterion),
                None => {}
            });
        }
    }
    y += all.len().div_ceil(columns) as f32 * (target + gap);
    if let Some(Criterion::Location(level)) = place {
        let now = Level::ALL.iter().position(|other| *other == level);
        let now = now.unwrap_or(0);
        let room = 104.0 * s;
        let middle = y + target / 2.0;
        ui.label(level_name(level), left, middle, room, 13.0, 0.85);
        let slider = Rect::new(left + room, y, (width - room).max(target), target);
        let chosen = ui.slider(LOCATION + 1, slider, Level::ALL.len(), now);
        if chosen != now {
            let new_level = Criterion::Location(Level::ALL[chosen]);
            set(&|new| {
                let places = new.criteria.iter_mut().filter(|c| is_place(c));
                places.for_each(|criterion| *criterion = new_level);
            });
        }
        y += target;
        ui.label(PLACES_CREDIT, left, y + 6.0 * s, width, 12.0, 0.7);
        y += 14.0 * s + gap;
    }
    let toggle = Rect::new(left, y, width, 56.0 * s);
    let (name, note) = (
        "Bursts as one photo",
        "Three or more in quick succession, the middle one on top",
    );
    if ui.toggle(BURSTS, toggle, name, note, preferences.bursts) {
        set(&|new| new.bursts = !new.bursts);
    }
    y += toggle.h + gap;
    let toggle = Rect::new(left, y, width, 56.0 * s);
    let (name, note) = ("Live Photos as one photo", "A photo and its short video");
    if ui.toggle(LIVE, toggle, name, note, preferences.live) {
        set(&|new| new.live = !new.live);
    }
    column.y = y + toggle.h + gap;
    change
}

fn level_name(level: Level) -> &'static str {
    match level {
        Level::Neighborhood => "Neighborhood",
        Level::Town => "Town",
        Level::City => "City",
        Level::State => "State",
        Level::Country => "Country",
        Level::Continent => "Continent",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_are_words_of_the_search() {
        let rated = |text: &str, count: usize| {
            let new = "★".repeat(count);
            with_word(text, is_stars, (count > 0).then_some(new.as_str()))
        };
        assert_eq!(rated("", 3), "★★★ ");
        assert_eq!(rated("rome ★★★ 2023", 5), "rome 2023 ★★★★★ ");
        assert_eq!(rated("★★★ ", 0), "");
        assert_eq!((stars("rome ★★★★ "), stars("4 stars")), (4, 0));
        assert!(has("rome IS:picked", "is:picked") && !has("-is:picked", "is:picked"));
    }

    #[test]
    fn a_filter_is_for_all_alternatives() {
        let add = |text: &str| with_word(text, is_stars, Some("★"));
        assert_eq!(add("rome or paris"), "(rome or paris) ★ ");
        assert_eq!(add("(rome or paris) ★★"), "(rome or paris) ★ ");
        assert_eq!(add("rome, paris"), "(rome, paris) ★ ");
        assert_eq!(
            add("(a or b) or (c or d)"),
            "((a or b) or (c or d)) ★ ",
            "brackets at both ends are not one pair"
        );
        assert_eq!(add("near:rome,50km"), "near:rome,50km ★ ");
    }
}
