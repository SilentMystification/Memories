//! The buttons that float above the photos, and lines that say what is shown.

use crate::choosing::Way;
use crate::commands;
use crate::icons;
use crate::icons::Icon;
use crate::shape::Effect;
use crate::terms::{split, without, Terms};
use crate::theme::{alpha, mix, readable_on, FILTER};
use crate::widgets::{Id, Widgets, TARGET};
use crate::workers::is_gone;
use crate::{Key, Point, Rect};
use memories_engine::CAN_REMOVE;

const SETTINGS: Id = crate::widgets::Id(900);
const ADD_FOLDER: Id = crate::widgets::Id(901);
const SHOW_ALL: Id = crate::widgets::Id(902);
const LEAVE_DUPLICATES: Id = crate::widgets::Id(904);
const REVIEW: Id = crate::widgets::Id(1412);
const RESOLVE: Id = crate::widgets::Id(1445);
/// One for each term of the search.
pub const TERMS: Id = crate::widgets::Id(1900);
const MOST_TERMS: usize = 20;
const SEARCH: Id = crate::widgets::Id(1100);
const CHOOSE: Id = crate::widgets::Id(1101);
const CHOSEN: Id = crate::widgets::Id(1102);
const LEAVE_SEARCH: Id = crate::widgets::Id(1103);
const HELP: Id = crate::widgets::Id(1110);
pub const TIMELINE: Id = crate::widgets::Id(1609);
pub const SLIDES: Id = crate::widgets::Id(4310);
pub const MAP: Id = crate::widgets::Id(4311);
pub const SORT: Id = crate::widgets::Id(4312);
pub const RANDOM: Id = crate::widgets::Id(4313);
pub const MORE: Id = crate::widgets::Id(4314);
/// One for each of [`Way::ALL`], and then what else there is below the button.
const WAYS: Id = crate::widgets::Id(4320);
const MINUS: Id = crate::widgets::Id(4324);
const ALL: Id = crate::widgets::Id(4325);
const INVERT: Id = crate::widgets::Id(4326);
const PEOPLE: Id = crate::widgets::Id(4327);

/// What each button is called, and what the key does that does the same. At the left, those
/// with function keys come after the others, in the order of their keys.
pub const BUTTONS: [(Id, &str, Key); 12] = [
    (ADD_FOLDER, "Import", Key::Import),
    (SHOW_ALL, "Show all photos", Key::Home),
    (CHOOSE, "Choose photos", Key::Select),
    (TIMELINE, "Timeline", Key::Timeline),
    (RANDOM, "A random photo", Key::Random),
    (SLIDES, "Slideshow", Key::Slides),
    (MAP, "Photos on the map", Key::Map),
    (PEOPLE, "People", Key::People),
    (SORT, "Sort photos quickly", Key::Sort),
    (SEARCH, "Search and group", Key::Search),
    (HELP, "Help", Key::Help),
    (SETTINGS, "Settings", Key::Settings),
];

/// Such as "Timeline (T)".
fn named(id: Id) -> String {
    let known = BUTTONS.iter().find(|(own, ..)| *own == id);
    let Some((_, name, key)) = known else {
        return String::new();
    };
    let key = commands::written(*key);
    match cfg!(any(target_os = "android", target_os = "ios")) {
        true => (*name).to_owned(),
        false if cfg!(target_os = "macos") => format!("{name} ({})", key.replace("Ctrl", "Cmd")),
        false => format!("{name} ({key})"),
    }
}

/// Logical pixels.
const MARGIN: f32 = 12.0;
const GAP: f32 = 8.0;
/// Of a line with text, at most, and at least if it is beside the buttons.
const LINE: [f32; 2] = [320.0, 200.0];
/// The width of notices.
const NOTICES: f32 = 360.0;
/// The most for what is searched for.
const SEARCHED: f32 = 620.0;
/// Least width with room for all buttons. In narrower windows, the bar with all months is
/// shown and hidden in the settings.
const ROOMY: f32 = 420.0;

/// The same for the slideshow and the map, which are in menus and in the settings as well.
const WIDE: f32 = 900.0;
/// On phones that lie on their side, where all are beside each other and lines are below them.
const WIDE_PHONE: f32 = 640.0;

/// In a window that is higher than wide, the buttons are below each other at the left. Of
/// these, as many as there is room for, and the first ones first.
const SPARE: [Id; 7] = [MAP, TIMELINE, RANDOM, MORE, SLIDES, SORT, HELP];
/// All the others, which are always there.
const NEEDED: usize = 6;

/// Between buttons below each other, at least. They move together before one is left out.
const LEAST_GAP: f32 = 2.0;

/// The height for buttons below each other. The line with messages stays free.
fn height(inside: Rect, s: f32) -> f32 {
    inside.h - (3.0 * MARGIN + 40.0) * s
}

/// How many buttons fit below each other.
fn rows(inside: Rect, s: f32) -> usize {
    let free = height(inside, s) + LEAST_GAP * s;
    (free / ((TARGET + LEAST_GAP) * s)).max(0.0) as usize
}

/// What the buttons take at the left of `inside`, or nothing if they are in a row at the top:
/// in a window of the size `window` that is wide, or too small for a column.
pub fn column(window: [f32; 2], inside: Rect, s: f32) -> f32 {
    match window[1] > window[0] && rows(inside, s) >= NEEDED {
        true => (MARGIN + TARGET) * s,
        false => 0.0,
    }
}

/// What was pressed.
#[derive(Clone, Debug, PartialEq)]
pub enum Tool {
    AddFolder,
    ShowAll,
    Search,
    /// Begin or end choosing photos.
    Choose,
    /// Choose them like this.
    Way(Way),
    /// Take photos away, or add them again.
    Minus,
    ChooseAll,
    Invert,
    /// Shows whose faces were found.
    People,
    /// Shows or hides the bar with all months.
    Timeline,
    /// Fills the window with any of its photos.
    Random,
    /// Shows the photos of the window one after the other.
    Slides,
    /// Shows where the photos of the window were taken.
    Map,
    /// Goes through the photos to pick some.
    Sort,
    /// Asks what to do with the chosen photos, in a menu at this place.
    Chosen(Point),
    LeaveSearch,
    /// These words instead.
    SearchFor(String),
    LeaveDuplicates,
    /// Go through the duplicates to remove some.
    Review,
    /// Decide about photos that may be the same picture.
    Resolve,
    Help,
    Settings,
    /// Asks what else to do with the program and library, in a menu at this place.
    More(Point),
}

pub struct Toolbar<'a> {
    /// The window with the whole library.
    pub main: bool,
    /// A window with a single photo.
    pub single: bool,
    /// The first-time setup covers everything.
    pub setup: bool,
    /// There are no folders.
    pub empty: bool,
    /// Photos are being chosen, and how many there are.
    pub choosing: Option<usize>,
    /// Fingers and mouse choose, and how.
    pub way: Option<Way>,
    pub minus: bool,
    /// How far the ways to choose have grown out of their button.
    pub grown: f32,
    /// The bar with all months is there.
    pub timeline: bool,
    pub help: bool,
    /// The user wants faces to be recognized.
    pub people: bool,
    /// Only what these words find is shown.
    pub search: Option<&'a str>,
    pub found: u32,
    /// How it is drawn.
    pub terms: &'a Terms,
    /// Only pictures with copies are shown, and how many.
    pub duplicates: Option<usize>,
    /// Pairs that may be the same picture.
    pub possible: usize,
    /// How much can be seen of the lines that say why not all photos are there.
    pub clear: f32,
    /// Covered by what slides in from above.
    pub finding: bool,
    pub panel_open: bool,
    /// The same for the buttons if they are a column, which can always be pressed.
    pub faint: f32,
    /// From [`column`].
    pub column: f32,
    /// Of the gear.
    pub angle: f32,
}

impl Toolbar<'_> {
    /// `inside` is the part of the window that nothing else covers. Also returns where the
    /// lines are that step back in front of a photo.
    pub fn draw(&self, ui: &mut Widgets, inside: Rect) -> (Option<Tool>, Option<Rect>) {
        if self.setup || self.finding {
            return (None, None);
        }
        let s = ui.scale;
        let (margin, target) = (MARGIN * s, TARGET * s);
        let step = target + GAP * s;
        let top = inside.y + margin;
        let mut tool = None;
        let tall = self.column > 0.0;
        let photos = !self.single && !self.empty;
        let phone = cfg!(any(target_os = "android", target_os = "ios"));
        let needed = NEEDED - usize::from(!self.people);
        let spare = SPARE.into_iter().filter(|id| match *id {
            TIMELINE => self.main && !self.empty,
            // Not on phones, which have no keys.
            MORE | HELP => self.main && !phone,
            _ => photos,
        });
        let spare: Vec<Id> = match tall {
            true => spare.take(rows(inside, s).saturating_sub(needed)).collect(),
            // The last ones are at the right, where it is seen whether there is room.
            false => spare
                .filter(|id| match *id {
                    TIMELINE | RANDOM => inside.w >= ROOMY * s,
                    SLIDES | MAP | SORT => inside.w >= if phone { WIDE_PHONE } else { WIDE } * s,
                    _ => true,
                })
                .collect(),
        };
        let fits = |id: Id| spare.contains(&id);
        // The next place in the column.
        let mut low = top;
        let count = (needed + spare.len()) as f32;
        let gap = (height(inside, s) - count * target) / (count - 1.0);
        let down = target + gap.clamp(LEAST_GAP * s, GAP * s);
        let mut next = || {
            let rect = Rect::new(inside.x + margin, low, target, target);
            low += down;
            rect
        };

        // In a row they are above most photos, and in a column in front of them.
        let faint = Effect {
            opacity: if tall && self.way.is_none() {
                self.faint
            } else {
                1.0
            },
            ..Effect::NONE
        };
        ui.shapes.effect(faint);

        // From the left, or from above. Those with a function key are last, in the order of the keys.
        let mut x = inside.x + margin;
        let mut chooser = None;
        let left = [
            (self.main, ADD_FOLDER, Icon::AddFolder, Tool::AddFolder),
            (true, SHOW_ALL, Icon::ShowAll, Tool::ShowAll),
            (photos, CHOOSE, Icon::Select, Tool::Choose),
            (fits(TIMELINE), TIMELINE, Icon::Timeline, Tool::Timeline),
            (fits(RANDOM), RANDOM, Icon::Dice, Tool::Random),
            (fits(SLIDES), SLIDES, Icon::Play, Tool::Slides),
            (fits(MAP), MAP, Icon::Pin, Tool::Map),
            (
                self.main && !self.empty && self.people,
                PEOPLE,
                Icon::Person,
                Tool::People,
            ),
            (fits(SORT), SORT, Icon::Check, Tool::Sort),
        ];
        for (_, id, icon, what) in left.into_iter().filter(|(shown, ..)| *shown) {
            let rect = match tall {
                true => next(),
                false => Rect::new(x, top, target, target),
            };
            if id == CHOOSE {
                chooser = Some(rect);
            }
            if ui.called(&named(id)).icon_button(id, rect, icon) {
                tool = Some(what);
            }
            let on = match id {
                CHOOSE => self.way.is_some(),
                TIMELINE => self.timeline,
                _ => false,
            };
            if on {
                ui.outline(rect);
            }
            x += step;
        }

        // What slides in from above hangs in the middle, or beside the others if there is
        // no room for it.
        let mut middle = None;
        if self.main && !self.empty {
            let center = inside.x + (inside.w - target) / 2.0;
            let free = center >= x && center + 3.0 * step <= inside.x + inside.w;
            let at = if free { center } else { x };
            let rect = match tall {
                true => next(),
                false => Rect::new(at, top, target, target),
            };
            if free {
                middle = Some(center);
            } else {
                x += step;
            }
            if ui
                .called(&named(SEARCH))
                .icon_button(SEARCH, rect, Icon::Down)
            {
                tool = Some(Tool::Search);
            }
        }

        // From the right, or last in the column.
        let gear = Rect::new(inside.x + inside.w - margin - target, top, target, target);
        let question = Rect::new(gear.x - step, top, target, target);
        let more = Rect::new(question.x - step, top, target, target);
        let (has_more, has_question) = match tall {
            true => (fits(MORE), fits(HELP)),
            // Not where there is no room for it.
            false => (fits(MORE) && more.x >= x, fits(HELP) && question.x >= x),
        };
        // Where the lines end that are beside the buttons.
        let end = middle.unwrap_or(more.x - margin);
        let (more, question, gear) = match tall {
            true => (
                if has_more { next() } else { more },
                if has_question { next() } else { question },
                next(),
            ),
            false => (more, question, gear),
        };
        if self.main && !self.panel_open {
            if ui.called(&named(SETTINGS)).turning_button(
                SETTINGS,
                gear,
                Icon::Settings,
                self.angle,
            ) {
                tool = Some(Tool::Settings);
            }
            if has_question
                && ui
                    .called(&named(HELP))
                    .icon_button(HELP, question, Icon::Help)
            {
                tool = Some(Tool::Help);
            }
            if has_question && self.help {
                ui.outline(question);
            }
            if has_more
                && ui
                    .called("Library and program")
                    .icon_button(MORE, more, Icon::More)
            {
                tool = Some(Tool::More(match tall {
                    true => [more.x + step, more.y],
                    false => [more.x, more.y + target],
                }));
            }
        }

        ui.shapes.effect(Effect::NONE);
        let ways = chooser.filter(|_| self.grown > 0.01);
        let ways = ways.and_then(|from| self.draw_ways(ui, inside, from, &mut tool));

        // Beside the buttons, or below them if the window is narrow.
        let right = inside.x + inside.w - margin;
        let start = x + 4.0 * s;
        let beside = end - margin - start;
        let mut line = if tall {
            let x = inside.x + self.column + margin;
            Rect::new(x, top, (right - x).min(LINE[0] * s), target)
        } else if beside >= LINE[1] * s {
            Rect::new(start, top, beside.min(LINE[0] * s), target)
        } else {
            // Not where the ways to choose are.
            let left = ways.map_or(inside.x, |ways| ways.x + ways.w);
            let room = inside.x + inside.w - left - 2.0 * margin;
            let y = top + target + margin;
            Rect::new(left + margin, y, room.min(LINE[0] * s).max(target), target)
        };
        let choosing = self.choosing.map(|count| match count {
            0 => self.way.unwrap_or_default().text().to_owned(),
            1 => "1 photo chosen: what to do…".to_owned(),
            count => format!("{count} photos chosen: what to do…"),
        });
        let search = self.search;
        let search =
            search.map(|text| format!("Filtered by: {text}  ·  {}  ·  Show all", self.found));
        let duplicates = self.duplicates;
        let review = duplicates.filter(|sets| *sets > 0 && CAN_REMOVE);
        let review = review.map(|_| "Remove duplicates…".to_owned());
        let possible = Some(self.possible).filter(|n| *n > 0 && duplicates.is_some());
        let possible = possible.map(|n| format!("Possible duplicates: {n}…"));
        let duplicates = duplicates.map(|sets| format!("{sets} duplicated  ·  Show all photos"));
        let below = [line.x, line.y + target];
        let mut lines: Option<Rect> = None;
        let inert = ui.inert;
        for (label, id, main, what) in [
            (choosing, CHOSEN, true, Tool::Chosen(below)),
            (search, LEAVE_SEARCH, false, Tool::LeaveSearch),
            (duplicates, LEAVE_DUPLICATES, false, Tool::LeaveDuplicates),
            (review, REVIEW, false, Tool::Review),
            (possible, RESOLVE, false, Tool::Resolve),
        ] {
            let Some(label) = label else { continue };
            // What is chosen is what the user works with, and stays.
            let stays = id == CHOSEN;
            if !stays {
                if self.clear == 0.0 {
                    continue;
                }
                ui.inert = inert || is_gone(self.clear);
                ui.shapes.effect(Effect {
                    opacity: self.clear,
                    ..Effect::NONE
                });
            }
            if let Some(ways) = ways.filter(|_| tall && id != CHOSEN) {
                // These are where the ways to choose come out, and make room.
                let free = ways.y + ways.h + margin;
                line.y += (free - line.y).max(0.0) * self.grown;
            }
            if let Some(text) = self.search.filter(|_| id == LEAVE_SEARCH) {
                // Not all photos are there, which must not be overlooked.
                // Wider than the others, and below the buttons if there is more room.
                let room = match tall {
                    true => right - line.x,
                    false => inside.w - 2.0 * margin,
                };
                // Notices are at the right.
                let free = (room - (NOTICES + MARGIN) * s).max(LINE[0] * s);
                let most = (SEARCHED * s).min(free).min(room);
                let own = match tall || beside >= most {
                    true => Rect { w: most, ..line },
                    false => Rect {
                        x: inside.x + margin,
                        y: line.y.max(top + target + margin),
                        w: most,
                        h: line.h,
                    },
                };
                line.y = own.y;
                let (what, height) = self.filter_box(ui, own, text);
                tool = what.or(tool);
                lines = Some(Rect { h: height, ..own });
                line.y += height + margin;
                continue;
            }
            ui.surface(line, 14.0);
            if self.choosing == Some(0) && id == CHOSEN {
                // There is nothing to do with them yet.
                let (padding, y) = (16.0 * s, line.center()[1]);
                ui.label(
                    &label,
                    line.x + padding,
                    y,
                    line.w - 2.0 * padding,
                    15.0,
                    0.9,
                );
            } else if ui.button(id, line, None, &label, main) {
                tool = Some(what);
            }
            if !stays {
                // They are below each other.
                let all = lines.unwrap_or(line);
                let (left, right) = (all.x.min(line.x), (all.x + all.w).max(line.x + line.w));
                let low = line.y + line.h;
                lines = Some(Rect::new(left, all.y, right - left, low - all.y));
            }
            line.y += target + margin;
        }
        ui.shapes.effect(Effect::NONE);
        ui.inert = inert;
        (tool, lines)
    }

    /// The ways to choose photos, which grow down from the button `from`, or to the right if
    /// the buttons are below each other. Returns where they are.
    fn draw_ways(
        &self,
        ui: &mut Widgets,
        inside: Rect,
        from: Rect,
        tool: &mut Option<Tool>,
    ) -> Option<Rect> {
        let step = from.h + GAP * ui.scale;
        let icons = [Icon::Lasso, Icon::Area, Icon::Brush, Icon::Groups];
        let ways = Way::ALL.into_iter().zip(icons).enumerate();
        let ways = ways.map(|(i, (way, icon))| {
            (
                WAYS + i as u64,
                icon,
                "",
                self.way == Some(way),
                Tool::Way(way),
            )
        });
        let others = [
            (
                MINUS,
                Icon::Minus,
                "Take photos away",
                self.minus,
                Tool::Minus,
            ),
            (ALL, Icon::All, "", false, Tool::ChooseAll),
            (INVERT, Icon::Invert, "", false, Tool::Invert),
        ];
        // Beside each other as well, in a window that is not high.
        let rows = ((inside.y + inside.h - from.y - from.h) / step).floor() as usize;
        let rows = rows.max(1);
        let across = ((inside.x + inside.w - from.x - from.w) / step).floor() as usize;
        let across = across.max(1);
        let inert = ui.inert;
        ui.inert |= self.way.is_none();
        let grown = self.grown;
        let mut area = from;
        // The last ones come out from behind the others.
        for (i, (id, icon, name, on, what)) in ways
            .chain(others)
            .enumerate()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            let (row, column) = match self.column > 0.0 {
                true => (i / across, i % across + 1),
                false => (i % rows + 1, i / rows),
            };
            let rect = Rect {
                x: from.x + column as f32 * step * grown,
                y: from.y + row as f32 * step * grown,
                ..from
            };
            area.w = area.w.max(rect.x + rect.w - from.x);
            area.h = area.h.max(rect.y + rect.h - from.y);
            ui.shapes.effect(Effect {
                opacity: grown,
                ..Effect::NONE
            });
            let name = if name.is_empty() { icon.name() } else { name };
            if ui.called(name).icon_button(id, rect, icon) {
                *tool = Some(what);
            }
            if on {
                ui.outline(rect);
            }
        }
        ui.shapes.effect(Effect::NONE);
        ui.inert = inert;
        Some(area)
    }

    /// What is searched for, each term with a cross that takes it away, and a button that
    /// takes away all.
    fn filter_box(&self, ui: &mut Widgets, line: Rect, text: &str) -> (Option<Tool>, f32) {
        let s = ui.scale;
        let gap = 6.0 * s;
        let all = format!("{}  ·  Show all", self.found);
        let wide = ui.text.width(&all, 13.0 * s) + 24.0 * s;
        let title = "Filtered by:";
        let start = line.x + ui.text.width(title, 13.0 * s) + 22.0 * s;
        let terms = split(text);
        let widths: Vec<f32> = terms
            .iter()
            .map(|term| {
                let own = self.terms.width(ui.text, &text[term.clone()], 14.0 * s, s);
                (own + 36.0 * s).max(TARGET * s)
            })
            .collect();
        let whole = widths.iter().map(|wide| wide + gap).sum::<f32>();
        // On a line of their own if there is no room beside the rest.
        let two = whole > line.x + line.w - wide - gap - start;
        let high = if two { 2.0 * line.h } else { line.h };
        let back = Rect { h: high, ..line };
        ui.surface(back, 14.0);
        ui.shapes.rounded(back, 14.0 * s, FILTER);
        let mut tool = None;
        let white = readable_on(FILTER);
        // From the right: how many there are, and all of them again.
        let end = Rect::new(line.x + line.w - wide, line.y, wide, line.h);
        let (clicked, reaction) = ui.target(LEAVE_SEARCH, end);
        let back = end.inset(4.0 * s);
        let light = alpha(white, 0.14 + 0.12 * reaction.max(0.0));
        ui.shapes.rounded(back, 10.0 * s, light);
        let y = line.center()[1];
        let ink = end.x + 12.0 * s;
        ui.text.draw(ui.shapes, &all, ink, y, 13.0 * s, white);
        if clicked {
            tool = Some(Tool::LeaveSearch);
        }
        ui.text
            .draw(ui.shapes, title, line.x + 12.0 * s, y, 13.0 * s, white);
        let (mut x, room, line) = match two {
            true => {
                let below = Rect {
                    y: line.y + line.h - 4.0 * s,
                    ..line
                };
                (line.x + 8.0 * s, line.w - 16.0 * s, below)
            }
            false => (start, end.x - gap - start, line),
        };
        let y = line.center()[1];
        // The first ones that fit. A single one is shortened.
        let mut left = room;
        let more = 34.0 * s;
        for (i, (term, wide)) in terms.iter().zip(&widths).enumerate().take(MOST_TERMS) {
            let last = i + 1 == terms.len();
            let most = if last || whole <= room {
                left
            } else {
                left - more
            };
            if *wide > most && i > 0 || most < TARGET * s {
                let rest = format!("+{}", terms.len() - i);
                ui.text
                    .draw(ui.shapes, &rest, x + 4.0 * s, y, 13.0 * s, white);
                break;
            }
            let wide = wide.min(most);
            let rect = Rect::new(x, line.y, wide, line.h);
            let (clicked, reaction) = ui.target(TERMS + i as u64, rect);
            let chip = Rect::new(x, line.y + 6.0 * s, wide, line.h - 12.0 * s);
            let fill = mix(ui.theme.surface, ui.theme.ink, 0.10 * reaction.max(0.0));
            ui.shapes.rounded(chip, 9.0 * s, fill);
            let own = &text[term.clone()];
            self.terms
                .draw(ui, own, [x + 9.0 * s, y], 14.0, wide - 30.0 * s);
            let cross = [x + wide - 14.0 * s, y];
            icons::draw(ui.shapes, Icon::Close, cross, 5.0 * s, 0.0, ui.theme.ink);
            if clicked {
                tool = Some(Tool::SearchFor(without(text, term)));
            }
            x += wide + gap;
            left -= wide + gap;
        }
        (tool, high)
    }
}
