//! The buttons that float above the photos, and lines that say what is shown.

use crate::icons::Icon;
use crate::theme::FILTER;
use crate::widgets::{Id, Widgets, TARGET};
use crate::{Point, Rect};
use memories_engine::CAN_REMOVE;

const SETTINGS: Id = 900;
const ADD_FOLDER: Id = 901;
const SHOW_ALL: Id = 902;
const LEAVE_DUPLICATES: Id = 904;
const REVIEW: Id = 1412;
const RESOLVE: Id = 1445;
const SEARCH: Id = 1100;
const CHOOSE: Id = 1101;
const CHOSEN: Id = 1102;
const LEAVE_SEARCH: Id = 1103;
const HELP: Id = 1110;
pub const TIMELINE: Id = 1609;
pub const SLIDES: Id = 4310;
pub const MAP: Id = 4311;
pub const SORT: Id = 4312;

/// Logical pixels.
const MARGIN: f32 = 12.0;
const GAP: f32 = 8.0;
/// Of a line with text, at most, and at least if it is beside the buttons.
const LINE: [f32; 2] = [320.0, 200.0];
/// Least width with room for all buttons. In narrower windows, the bar with all months is
/// shown and hidden in the settings.
const ROOMY: f32 = 420.0;

/// The same for the slideshow and the map, which are in menus and in the settings as well.
const WIDE: f32 = 900.0;

/// What was pressed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tool {
    AddFolder,
    ShowAll,
    Search,
    /// Begin or end choosing photos.
    Choose,
    /// Shows or hides the bar with all months.
    Timeline,
    /// Shows the photos of the window one after the other.
    Slides,
    /// Shows where the photos of the window were taken.
    Map,
    /// Goes through the photos to pick some.
    Sort,
    /// Asks what to do with the chosen photos, in a menu at this place.
    Chosen(Point),
    LeaveSearch,
    LeaveDuplicates,
    /// Go through the duplicates to remove some.
    Review,
    /// Decide about photos that may be the same picture.
    Resolve,
    Help,
    Settings,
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
    /// Only what these words find is shown.
    pub search: Option<&'a str>,
    pub found: u32,
    /// Only pictures with copies are shown, and how many.
    pub duplicates: Option<usize>,
    /// Pairs that may be the same picture.
    pub possible: usize,
    /// Covered by what slides in from above.
    pub finding: bool,
    pub panel_open: bool,
    /// Of the gear.
    pub angle: f32,
}

impl Toolbar<'_> {
    /// `inside` is the part of the window that nothing else covers.
    pub fn draw(&self, ui: &mut Widgets, inside: Rect) -> Option<Tool> {
        if self.setup || self.finding {
            return None;
        }
        let s = ui.scale;
        let (margin, target) = (MARGIN * s, TARGET * s);
        let step = target + GAP * s;
        let top = inside.y + margin;
        let mut tool = None;

        // From the left.
        let mut x = inside.x + margin;
        let left = [
            (self.main, ADD_FOLDER, Icon::AddFolder, Tool::AddFolder),
            (true, SHOW_ALL, Icon::ShowAll, Tool::ShowAll),
            (
                !self.single && !self.empty,
                CHOOSE,
                Icon::Select,
                Tool::Choose,
            ),
            (
                self.main && !self.empty && inside.w >= ROOMY * s,
                TIMELINE,
                Icon::Timeline,
                Tool::Timeline,
            ),
            (
                !self.single && !self.empty && inside.w >= WIDE * s,
                SLIDES,
                Icon::Play,
                Tool::Slides,
            ),
            (
                !self.single && !self.empty && inside.w >= WIDE * s,
                MAP,
                Icon::Pin,
                Tool::Map,
            ),
            (
                !self.single && !self.empty && inside.w >= WIDE * s,
                SORT,
                Icon::Check,
                Tool::Sort,
            ),
        ];
        for (_, id, icon, what) in left.into_iter().filter(|(shown, ..)| *shown) {
            if ui.icon_button(id, Rect::new(x, top, target, target), icon) {
                tool = Some(what);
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
            if free {
                middle = Some(center);
            } else {
                x += step;
            }
            if ui.icon_button(SEARCH, Rect::new(at, top, target, target), Icon::Down) {
                tool = Some(Tool::Search);
            }
        }

        // From the right.
        let gear = Rect::new(inside.x + inside.w - margin - target, top, target, target);
        let question = Rect::new(gear.x - step, top, target, target);
        if self.main && !self.panel_open {
            if ui.turning_button(SETTINGS, gear, Icon::Settings, self.angle) {
                tool = Some(Tool::Settings);
            }
            // Not on phones, which have no keys, nor where there is no room for it.
            let phone = cfg!(any(target_os = "android", target_os = "ios"));
            if !phone && question.x >= x && ui.icon_button(HELP, question, Icon::Help) {
                tool = Some(Tool::Help);
            }
        }

        // Beside the buttons, or below them if the window is narrow.
        let start = x + 4.0 * s;
        let end = middle.unwrap_or(question.x - margin);
        let beside = end - margin - start;
        let mut line = if beside >= LINE[1] * s {
            Rect::new(start, top, beside.min(LINE[0] * s), target)
        } else {
            let room = inside.w - 2.0 * margin;
            let y = top + target + margin;
            Rect::new(inside.x + margin, y, room.min(LINE[0] * s), target)
        };
        let choosing = self.choosing.map(|count| match count {
            0 => "Draw around photos, or tap them".to_owned(),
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
        for (label, id, main, what) in [
            (choosing, CHOSEN, true, Tool::Chosen(below)),
            (search, LEAVE_SEARCH, false, Tool::LeaveSearch),
            (duplicates, LEAVE_DUPLICATES, false, Tool::LeaveDuplicates),
            (review, REVIEW, false, Tool::Review),
            (possible, RESOLVE, false, Tool::Resolve),
        ] {
            let Some(label) = label else { continue };
            ui.surface(line, 14.0);
            // Not all photos are there, which must not be overlooked.
            let clicked = match id == LEAVE_SEARCH {
                true => ui.strong_button(id, line, &label, FILTER),
                false => ui.button(id, line, None, &label, main),
            };
            if clicked {
                tool = Some(what);
            }
            line.y += target + margin;
        }
        tool
    }
}
