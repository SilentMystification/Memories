//! What pages, cards and side panels have in common: how they come and go, their title, the
//! button that closes them, and the room around them. A change here changes all of them.
//!
//! - A **page** covers the whole window, such as all groups or all trips.
//! - A **card** is in front of what the window shows, such as a question or a list to choose from.
//! - A **side panel** comes from an edge of the window, such as the settings.

use crate::appear::{Drawer, Fade};
use crate::icons::Icon;
use crate::shape::Effect;
use crate::widgets::{Id, Widgets, TARGET};
use crate::{Point, Rect};

/// Around what is in a page or a card, in logical pixels.
pub const PADDING: f32 = 12.0;
/// Between two things in it.
pub const GAP: f32 = 8.0;
/// Seconds for a page or a card to appear.
pub const OPENING: f64 = 0.2;
/// Seconds for the photos of a page, once it covers the window.
const PICTURES: f64 = 0.15;
/// How much darker it is behind a card.
const VEIL: f32 = 0.35;
/// The narrowest window for a page, in logical pixels. All of it is smaller in others.
pub const NARROWEST: f32 = 320.0;
/// The widest button at the bottom of a page, in logical pixels.
pub const WIDEST_BUTTON: f32 = 300.0;

/// Something that fades in and out, and is dropped once it is gone.
pub trait Fades {
    fn fade(&self) -> &Fade;
    fn fade_mut(&mut self) -> &mut Fade;

    fn close(&mut self) {
        self.fade_mut().close();
    }

    fn is_open(&self) -> bool {
        self.fade().is_open()
    }

    /// It has closed and can be dropped.
    fn is_gone(&self) -> bool {
        self.fade().is_gone()
    }

    /// Nothing behind it can be seen.
    fn covers(&self) -> bool {
        self.is_open() && self.shown() == 1.0
    }

    fn shown(&self) -> f32 {
        self.fade().shown()
    }
}

/// For types with a field `fade`.
macro_rules! fades {
    ($($own:ty),+) => {$(
        impl crate::frame::Fades for $own {
            fn fade(&self) -> &crate::appear::Fade {
                &self.fade
            }

            fn fade_mut(&mut self) -> &mut crate::appear::Fade {
                &mut self.fade
            }
        }
    )+};
}
pub(crate) use fades;

/// How much can be seen of the photos on a page. They come once the page covers all.
#[derive(Default)]
pub struct Pictures(f32);

impl Pictures {
    pub fn shown(&self) -> f32 {
        self.0
    }

    /// Returns whether they are still changing.
    pub fn update(&mut self, covers: bool, seconds: f64) -> bool {
        let goal = covers as u32 as f32;
        let step = (seconds / PICTURES) as f32;
        self.0 = (self.0 + step).min(goal);
        self.0 != goal
    }
}

/// A page that is being drawn. All places are in pixels of the window.
pub struct Page {
    pub left: f32,
    pub right: f32,
    /// Below the title.
    pub y: f32,
    /// The button that closes it was pressed.
    pub closed: bool,
    top: f32,
    /// Where the title begins, after the buttons before it.
    title: f32,
    window_scale: f32,
}

impl Page {
    /// Its background and the button that closes it. All of it is smaller in a window that is
    /// lower or narrower than `least`, in logical pixels: everything on it has to be there.
    pub fn begin(ui: &mut Widgets, close: Id, window: Rect, inside: Rect, least: [f32; 2]) -> Self {
        ui.surface(window, 0.0);
        ui.steady = true;
        let window_scale = ui.scale;
        ui.scale = ui.scale.min(inside.w / least[0]).min(inside.h / least[1]);
        Self::over(ui, close, inside, f32::INFINITY, window_scale)
    }

    /// The same with lists that scroll, so nothing gets smaller. It is never wider than
    /// `widest` logical pixels.
    pub fn of_lists(ui: &mut Widgets, close: Id, window: Rect, inside: Rect, widest: f32) -> Self {
        ui.surface(window, 0.0);
        ui.steady = true;
        let scale = ui.scale;
        Self::over(ui, close, inside, widest, scale)
    }

    fn over(ui: &mut Widgets, close: Id, inside: Rect, widest: f32, window_scale: f32) -> Self {
        let s = ui.scale;
        let target = TARGET * s;
        let width = (inside.w - 2.0 * PADDING * s).min(widest * s);
        let left = inside.x + (inside.w - width) / 2.0;
        let (right, top) = (left + width, inside.y + PADDING * s);
        let button = Rect::new(right - target, top, target, target);
        Self {
            left,
            right,
            y: top + target + GAP * s,
            closed: ui.icon_button(close, button, Icon::Close),
            top,
            title: left,
            window_scale,
        }
    }

    /// A button before the title.
    pub fn back(&mut self, ui: &mut Widgets, id: Id) -> bool {
        let place = self.next_place(ui.scale);
        ui.icon_button(id, place, Icon::Left)
    }

    /// Two buttons before the title: the one before and the next. Returns whether the next
    /// was pressed, or the one before. They stay where they are when only one is `possible`,
    /// or one would press the wrong one.
    pub fn arrows(&mut self, ui: &mut Widgets, ids: [Id; 2], possible: [bool; 2]) -> Option<bool> {
        let mut pressed = None;
        for (i, label) in ["←", "→"].into_iter().enumerate() {
            let place = self.next_place(ui.scale);
            if possible[i] && ui.button(ids[i], place, None, label, false) {
                pressed = Some(i == 1);
            }
        }
        pressed
    }

    fn next_place(&mut self, s: f32) -> Rect {
        let target = TARGET * s;
        let place = Rect::new(self.title, self.top, target, target);
        self.title += target + GAP * s;
        place
    }

    pub fn title(&self, ui: &mut Widgets, title: &str, note: &str) {
        let (s, target) = (ui.scale, TARGET * ui.scale);
        let room = self.right - target - self.title - 2.0 * GAP * s;
        let middle = self.top + target / 2.0;
        ui.two_lines(self.title + 4.0 * s, middle, room, title, note);
    }

    /// Buttons in rows at the bottom of the window, each with its label, whether it is the main
    /// one, and what it does. Returns what was pressed, and where the room above them ends.
    pub fn buttons<A: Copy>(
        &self,
        ui: &mut Widgets,
        inside: Rect,
        buttons: &[(Id, String, bool, A)],
    ) -> (Option<A>, f32) {
        let s = ui.scale;
        let (gap, target) = (GAP * s, TARGET * s);
        let columns = if inside.w < 700.0 * s { 2 } else { 4 };
        let columns = columns.min(buttons.len()).max(1);
        let width = ((self.right - self.left + gap) / columns as f32 - gap).min(WIDEST_BUTTON * s);
        let rows = buttons.len().div_ceil(columns) as f32;
        let end = inside.y + inside.h - PADDING * s;
        let start = end - rows * (target + gap) + gap;
        let mut pressed = None;
        for (i, (id, label, main, what)) in buttons.iter().enumerate() {
            let rect = Rect::new(
                self.left + (i % columns) as f32 * (width + gap),
                start + (i / columns) as f32 * (target + gap),
                width,
                target,
            );
            if ui.button(*id, rect, None, label, *main) {
                pressed = Some(*what);
            }
        }
        (pressed, start - gap)
    }

    /// After all else on it.
    pub fn end(self, ui: &mut Widgets) {
        ui.steady = false;
        ui.scale = self.window_scale;
    }
}

/// Two buttons at the end of a line, for what does not fit at once: back and on. Returns
/// whether the one that goes on was pressed, or the other, and where the room before them ends.
pub fn pager(ui: &mut Widgets, [back, next]: [Id; 2], [end, y]: Point) -> (Option<bool>, f32) {
    let (gap, target) = (GAP * ui.scale, TARGET * ui.scale);
    let (mut pressed, mut end) = (None, end);
    for (id, icon, on) in [(next, Icon::Down, true), (back, Icon::Up, false)] {
        end -= target;
        if ui.icon_button(id, Rect::new(end, y, target, target), icon) {
            pressed = Some(on);
        }
        end -= gap;
    }
    (pressed, end)
}

/// The height of a card with this height of contents, in logical pixels.
pub fn card_height(contents: f32) -> f32 {
    PADDING / 2.0 + TARGET + GAP + contents + PADDING
}

/// A card that is being drawn. All places are in pixels of the window.
pub struct Card {
    pub area: Rect,
    /// Of what is in it.
    pub left: f32,
    pub width: f32,
    /// Below the title.
    pub y: f32,
    /// The button that closes it was pressed.
    pub closed: bool,
}

impl Card {
    /// Before the card itself: the window behind it is darker, and nothing there can be
    /// reached.
    pub fn veil(ui: &mut Widgets, fade: &Fade, window: Rect) {
        ui.inert = !fade.is_open();
        ui.veil(window, VEIL * fade.shown());
    }

    /// Its background, its title, and the button that closes it. The size is in logical
    /// pixels.
    pub fn begin(
        ui: &mut Widgets,
        fade: &Fade,
        close: Id,
        inside: Rect,
        [width, height]: [f32; 2],
        title: &str,
    ) -> Self {
        let s = ui.scale;
        let (width, height) = ((width * s).min(inside.w), height * s);
        let area = Rect::new(
            inside.x + (inside.w - width) / 2.0,
            // A little above the middle, where one looks.
            inside.y + ((inside.h - height) * 0.3).max(0.0),
            width,
            height,
        );
        let shown = fade.shown();
        ui.inert = !fade.is_open();
        ui.shapes.effect(Effect {
            origin: [area.x + width / 2.0, area.y],
            scale: 0.9 + 0.1 * shown,
            opacity: shown,
            turn: 0.0,
        });
        // Nothing shines through, or it could not be read well.
        let color = ui.theme.surface;
        ui.shapes.rounded(area, 16.0 * s, color);
        ui.surface(area, 16.0);
        let (padding, target) = (PADDING * s, TARGET * s);
        let (left, y) = (area.x + padding, area.y + padding / 2.0);
        let inner = width - 2.0 * padding;
        ui.label(title, left, y + target / 2.0, inner - target, 16.0, 1.0);
        let button = Rect::new(area.x + width - padding / 2.0 - target, y, target, target);
        Self {
            area,
            left,
            width: inner,
            y: y + target + GAP * s,
            closed: ui.icon_button(close, button, Icon::Close),
        }
    }

    /// After all else on it. `scale` is that of the window.
    pub fn end(ui: &mut Widgets, scale: f32) {
        ui.shapes.effect(Effect::NONE);
        ui.inert = false;
        ui.scale = scale;
    }
}

/// The edge of the window that a side panel comes from.
#[derive(Clone, Copy, Default, PartialEq)]
pub enum Side {
    #[default]
    Left,
    Right,
}

/// A panel at an edge of the window.
#[derive(Default)]
pub struct SidePanel {
    pub drawer: Drawer,
    /// What the system covers at each side of the window: left, top, right, bottom.
    pub insets: [f32; 4],
    /// Beside a part of the screen that is cut off, and not below it.
    pub apart: bool,
    side: Side,
}

/// What is in a side panel. All places are in pixels of the window.
pub struct Contents {
    pub panel: Rect,
    pub left: f32,
    pub width: f32,
    /// Where its first line begins.
    pub y: f32,
    /// What the system covers at the bottom.
    pub below: f32,
}

/// The width of a side panel, in logical pixels, if the window is that wide.
const WIDTH: f32 = 400.0;
/// Around what is in it.
const BESIDE: f32 = 16.0;

impl SidePanel {
    pub fn new(side: Side) -> Self {
        Self {
            side,
            ..Self::default()
        }
    }

    /// Where it is now in a window of this size, also while it slides in.
    pub fn rect(&self, [w, h]: [f32; 2], scale: f32) -> Rect {
        let edge = match self.side {
            Side::Left => self.insets[0],
            Side::Right => self.insets[2],
        };
        let (width, edge) = match self.apart {
            true => (WIDTH * scale, edge),
            false => ((WIDTH * scale + edge).min(w), 0.0),
        };
        let x = match self.side {
            Side::Left => edge + width * (self.drawer.shown() - 1.0),
            Side::Right => w - edge - width * self.drawer.shown(),
        };
        Rect::new(x, 0.0, width, h)
    }

    /// Its background.
    pub fn begin(&self, ui: &mut Widgets, window: [f32; 2]) -> Contents {
        let s = ui.scale;
        let panel = self.rect(window, s);
        ui.surface(panel, 0.0);
        let [left, above, right, below] = self.insets;
        let (left, right) = match (self.apart, self.side) {
            (true, _) => (0.0, 0.0),
            (_, Side::Left) => (left, 0.0),
            (_, Side::Right) => (0.0, right),
        };
        Contents {
            panel,
            left: panel.x + left + BESIDE * s,
            width: panel.w - left - right - 2.0 * BESIDE * s,
            y: above + GAP * s,
            below,
        }
    }
}
