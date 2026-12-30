//! Controls that float above the canvas. They are described anew every frame.

use crate::icons::{self, Icon};
use crate::shape::{Effect, Shapes};
use crate::text::{Style, Text};
use crate::theme::{alpha, mix, readable_on, Color, Theme, LABELS};
use crate::{Point, Rect};
use std::collections::HashMap;

/// Smallest side of anything tappable, in logical pixels. About 9 mm on a
/// touchscreen, as platform guidelines recommend.
pub const TARGET: f32 = 48.0;

/// Height of a switch whose note has two lines.
pub const LONG_NOTE: f32 = 72.0;
/// The height of a switch without its note, and of each line of that.
const NOTE_FROM: f32 = 40.0;
const NOTE_LINE: f32 = 16.0;

/// Identifies a control between frames.
/// The number of a control, by which it is told apart from all others. Parts that have a
/// control for each of several things count up from one number.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Id(pub u64);

impl std::ops::Add<u64> for Id {
    type Output = Id;

    fn add(self, more: u64) -> Id {
        Id(self.0 + more)
    }
}

impl std::ops::Sub<u64> for Id {
    type Output = Id;

    fn sub(self, less: u64) -> Id {
        Id(self.0 - less)
    }
}

impl std::ops::AddAssign<u64> for Id {
    fn add_assign(&mut self, more: u64) {
        self.0 += more;
    }
}

impl std::fmt::Display for Id {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// How far a control is from the first of its kind.
impl std::ops::Sub for Id {
    type Output = u64;

    fn sub(self, first: Id) -> u64 {
        self.0 - first.0
    }
}

/// What the pointer and keyboard do to controls.
#[derive(Default)]
pub struct Interaction {
    /// Mouse position, if there is a mouse. Only used for decoration.
    pub hover: Option<Point>,
    /// The control a pointer went down on.
    pub pressed: Option<Id>,
    /// Released on the control it was pressed on. Lasts one frame.
    pub clicked: Option<Id>,
    /// Where the pointer is on the control it went down on, or was released.
    pub pointer: Option<Point>,
    /// Where it went down.
    pub began: Option<Point>,
    /// It is a slider that is being dragged.
    pub sliding: bool,
    /// Steps to move the slider that has the keyboard focus. Lasts one frame.
    pub nudge: i32,
    /// Chosen with the Tab key.
    pub focus: Option<Id>,
    /// Controls of the last frame in drawing order.
    targets: Vec<(Id, Rect)>,
    /// Which of them are sliders.
    sliders: Vec<Id>,
    /// How far each control has reacted: 0 at rest, about 1 hovered, 2 pressed.
    reactions: HashMap<Id, f32>,
    /// Areas that hide the canvas from the pointer.
    blockers: Vec<Rect>,
    /// The control under the mouse or a finger, and for how many seconds.
    touched: Option<(Id, f64)>,
    /// Controls of the last frame that something was in front of.
    behind: Vec<Id>,
    /// The size of the window. Names of controls stay inside of it.
    pub window: [f32; 2],
    /// The name that is shown now.
    pub named: Option<String>,
}

/// Seconds until the name of the control under the mouse, or under a finger that stays,
/// begins to show, and until all of it is there.
const NAME_AFTER: [f64; 2] = [0.45, 0.6];

/// How far a control shakes in logical pixels when the mouse reaches it, and how
/// often in a second at first. It gets slower and stops.
const SHAKE: f64 = 0.7;
const SHAKES_PER_SECOND: f64 = 10.0;
/// Seconds until it is a third as strong and as fast, and until it stops.
const SHAKE_LASTS: f64 = 0.3;
const SHAKE_ENDS: f64 = 1.4;

impl Interaction {
    /// How far the control under the mouse is from its place now, in logical pixels.
    fn shaken(&self) -> [f32; 2] {
        let Some((_, seconds)) = self.touched.filter(|_| self.is_shaking()) else {
            return [0.0; 2];
        };
        let left = (-seconds / SHAKE_LASTS).exp();
        let strength = SHAKE * left;
        let turn = SHAKES_PER_SECOND * SHAKE_LASTS * (1.0 - left) * std::f64::consts::TAU;
        [turn.sin(), 0.6 * (turn * 1.3).sin()].map(|wave| (strength * wave) as f32)
    }

    /// Whether the control under the mouse has not come to rest yet.
    pub fn is_shaking(&self) -> bool {
        self.touched
            .is_some_and(|(_, seconds)| seconds < SHAKE_ENDS)
    }

    /// Lets controls react smoothly. Returns whether any still changes.
    pub fn animate(&mut self, seconds: f64) -> bool {
        let step = 1.0 - (-seconds / 0.05).exp() as f32;
        let mut busy = false;
        let under = self.hover.and_then(|at| self.target_at(at));
        self.touched = self.pressed.or(under).map(|id| match self.touched {
            Some((before, age)) if before == id => (id, age + seconds),
            _ => (id, 0.0),
        });
        busy |= self
            .touched
            .is_some_and(|(_, seconds)| seconds < NAME_AFTER[1]);
        let reactions = &mut self.reactions;
        for (id, rect) in &self.targets {
            let goal = if self.pressed == Some(*id) {
                2.0
            } else if self.hover.is_some_and(|at| rect.contains(at)) {
                1.0
            } else {
                0.0
            };
            // New controls start small and grow to their size.
            let now = reactions.entry(*id).or_insert(-4.0);
            *now += (goal - *now) * step;
            if (goal - *now).abs() < 0.01 {
                *now = goal;
            }
            busy |= *now != goal;
        }
        // They stay as they are, or they would grow again once nothing is in front of them.
        // One on top may have the number of one that it covers, and only the one on top counts.
        let free = |id: &&Id| self.targets.iter().all(|(other, _)| other != *id);
        for id in self.behind.iter().filter(free) {
            if let Some(now) = reactions.get_mut(id) {
                *now -= *now * step;
                if now.abs() < 0.01 {
                    *now = 0.0;
                }
                busy |= *now != 0.0;
            }
        }
        reactions.retain(|id, _| {
            self.behind.contains(id) || self.targets.iter().any(|(other, _)| other == id)
        });
        busy
    }

    /// Those of the last frame.
    pub fn targets(&self) -> &[(Id, Rect)] {
        &self.targets
    }

    pub fn target_at(&self, at: Point) -> Option<Id> {
        let hit = |(_, rect): &&(Id, Rect)| rect.contains(at);
        self.targets.iter().rev().find(hit).map(|(id, _)| *id)
    }

    /// A control that is dragged sideways.
    pub fn is_slider(&self, id: Option<Id>) -> bool {
        id.is_some_and(|id| self.sliders.contains(&id))
    }

    /// The pointer is on the interface rather than the canvas.
    pub fn covers(&self, at: Point) -> bool {
        self.target_at(at).is_some() || self.blockers.iter().any(|r| r.contains(at))
    }

    pub fn move_focus(&mut self, backwards: bool) {
        let ids: Vec<Id> = self.targets.iter().map(|(id, _)| *id).collect();
        if ids.is_empty() {
            return;
        }
        let current = ids.iter().position(|id| Some(*id) == self.focus);
        let next = match (current, backwards) {
            (None, false) => 0,
            (None, true) => ids.len() - 1,
            (Some(i), false) => (i + 1) % ids.len(),
            (Some(i), true) => (i + ids.len() - 1) % ids.len(),
        };
        self.focus = Some(ids[next]);
    }

    pub fn focused_rect(&self) -> Option<Rect> {
        let found = self.targets.iter().find(|(id, _)| Some(*id) == self.focus);
        found.map(|(_, rect)| *rect)
    }

    pub fn rect_of(&self, id: Id) -> Option<Rect> {
        let found = self.targets.iter().find(|(other, _)| *other == id);
        found.map(|(_, rect)| *rect)
    }
}

/// What happens to a [`Widgets::track`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Held {
    /// The pointer, while it drags and when it is lifted.
    pub at: Option<Point>,
    pub began: Point,
    pub dragged: bool,
    /// Lifted after a tap or at the end of dragging, or the Enter key.
    pub clicked: bool,
    /// Steps of the arrow keys.
    pub nudge: i32,
    /// From 0 to 2.
    pub reaction: f32,
}

/// Draws one frame of controls.
pub struct Widgets<'a> {
    pub shapes: &'a mut Shapes,
    pub text: &'a mut Text,
    pub interaction: &'a mut Interaction,
    pub theme: &'a Theme,
    /// Physical pixels per logical pixel.
    pub scale: f32,
    clip: Option<Rect>,
    /// Only drawn: it is on its way out and does not react any more.
    pub inert: bool,
    /// Controls do not shake when the mouse reaches them, as in the settings.
    pub steady: bool,
    /// Where a control that shakes is drawn. Text on it can be between two pixels.
    shaking: Option<Rect>,
    targets: Vec<(Id, Rect)>,
    /// Controls that something is in front of now.
    behind: Vec<Id>,
    /// What the next control is called.
    called: Option<String>,
    /// The name of the control that the pointer is on, if one cannot read it there.
    name: Option<(Id, String)>,
    /// Words in small letters that are marked where they are written.
    words: Vec<String>,
    /// All that was written while there are such words, also what had no room.
    texts: String,
}

/// How much was drawn at a moment, to take away what came after it.
pub struct Drawn {
    shapes: usize,
    targets: usize,
    sliders: usize,
    texts: usize,
}

impl<'a> Widgets<'a> {
    pub fn new(
        shapes: &'a mut Shapes,
        text: &'a mut Text,
        interaction: &'a mut Interaction,
        theme: &'a Theme,
        scale: f32,
    ) -> Self {
        interaction.blockers.clear();
        interaction.sliders.clear();
        Self {
            shapes,
            text,
            interaction,
            theme,
            scale,
            clip: None,
            inert: false,
            steady: false,
            shaking: None,
            targets: Vec::new(),
            behind: Vec::new(),
            called: None,
            name: None,
            words: Vec::new(),
            texts: String::new(),
        }
    }

    /// Marks these words in what is written from now on, and remembers all texts.
    pub fn look_for(&mut self, words: Vec<String>) {
        (self.words, self.texts) = (words, String::new());
    }

    pub fn drawn(&self) -> Drawn {
        Drawn {
            shapes: self.shapes.list.len(),
            targets: self.targets.len(),
            sliders: self.interaction.sliders.len(),
            texts: self.texts.len(),
        }
    }

    pub fn texts_since(&self, before: &Drawn) -> &str {
        &self.texts[before.texts..]
    }

    /// As if nothing had been drawn since then.
    pub fn back_to(&mut self, before: &Drawn) {
        self.shapes.list.truncate(before.shapes);
        self.targets.truncate(before.targets);
        self.interaction.sliders.truncate(before.sliders);
        self.texts.truncate(before.texts);
    }

    /// `shown` is what there is room for.
    fn note_text(&mut self, text: &str, shown: &str, [x, y]: [f32; 2], size: f32) {
        if self.words.is_empty() {
            return;
        }
        self.texts.push_str(text);
        self.texts.push('\n');
        let small = shown.to_lowercase();
        for word in &self.words {
            let Some(at) = small.find(word.as_str()) else {
                continue;
            };
            // Some signs have another length in small letters.
            let part = |to: usize| shown.get(..to).unwrap_or(shown);
            let from = self.text.width(part(at), size);
            let to = self.text.width(part(at + word.len()), size);
            let edge = 2.0 * self.scale;
            let back = Rect::new(
                x + from - edge,
                y - 0.7 * size,
                to - from + 2.0 * edge,
                1.4 * size,
            );
            let color = alpha(self.theme.accent, 0.35);
            self.shapes.rounded(back, 4.0 * self.scale, color);
        }
    }

    /// What the next button with an icon is called, if its icon says too little.
    pub fn called(&mut self, name: &str) -> &mut Self {
        self.called = Some(name.to_owned());
        self
    }

    fn remember_name(&mut self, id: Id, name: &str) {
        let name = self.called.take().unwrap_or_else(|| name.to_owned());
        if !self.inert && self.interaction.touched.is_some_and(|(now, _)| now == id) {
            self.name = Some((id, name));
        }
    }

    /// The name of the control that the pointer rests on, where it covers no other one.
    fn draw_name(&mut self) {
        self.interaction.named = None;
        let Some((id, name)) = self.name.take() else {
            return;
        };
        let there = self.targets.iter().find(|(other, _)| *other == id);
        let (Some((_, rect)), Some((_, seconds))) = (there, self.interaction.touched) else {
            return;
        };
        let [from, to] = NAME_AFTER;
        let shown = ((seconds - from) / (to - from)).clamp(0.0, 1.0) as f32;
        if shown == 0.0 {
            return;
        }
        let (s, rect) = (self.scale, *rect);
        let [w, h] = self.interaction.window;
        let size = 13.0 * s;
        let name = self.text.fitted(&name, size, w - 32.0 * s);
        let (wide, high) = (self.text.width(&name, size) + 18.0 * s, 26.0 * s);
        let (gap, [middle_x, middle_y]) = (6.0 * s, rect.center());
        let most = (w - wide - gap).max(gap);
        let x = (middle_x - wide / 2.0).clamp(gap, most);
        let y = middle_y - high / 2.0;
        let places = [
            [x, rect.y + rect.h + gap],
            [rect.x + rect.w + gap, y],
            [rect.x - wide - gap, y],
            [x, rect.y - high - gap],
        ];
        let places = places.map(|[x, y]| Rect::new(x, y, wide, high));
        let inside = |r: &&Rect| r.x >= 0.0 && r.y >= 0.0 && r.x + wide <= w && r.y + high <= h;
        let free = |r: &&Rect| !self.targets.iter().any(|(_, other)| other.overlaps(r));
        let mut good = places.iter().filter(inside);
        let best = good.clone().find(free).or_else(|| good.next());
        let (theme, label) = (self.theme, *best.unwrap_or(&places[0]));
        self.shapes.clip(None);
        self.shapes.effect(Effect {
            opacity: shown,
            ..Effect::NONE
        });
        self.shapes.shadow(label, 8.0 * s, 10.0 * s, theme.shadow());
        self.shapes.bordered(
            label,
            8.0 * s,
            theme.surface,
            s.max(1.0),
            alpha(theme.ink, 0.2),
        );
        let at = [label.x + 9.0 * s, label.center()[1]];
        self.text
            .draw(self.shapes, &name, at[0], at[1], size, theme.ink);
        self.shapes.effect(Effect::NONE);
        self.interaction.named = Some(name);
    }

    pub fn finish(mut self) {
        self.draw_name();
        if let Some(rect) = self
            .targets
            .iter()
            .find(|(id, _)| Some(*id) == self.interaction.focus)
            .map(|(_, rect)| rect.inset(-3.0 * self.scale))
        {
            self.shapes.bordered(
                rect,
                16.0 * self.scale,
                [0.0; 4],
                2.0 * self.scale,
                self.theme.accent,
            );
        }
        let focus = self.interaction.focus;
        if !self.targets.iter().any(|(id, _)| Some(*id) == focus) {
            // The control has gone away.
            self.interaction.focus = None;
        }
        self.interaction.targets = self.targets;
        self.interaction.behind = self.behind;
        self.interaction.clicked = None;
        self.interaction.nudge = 0;
    }

    /// Nothing of the canvas below it can be reached, and none of the controls so far.
    pub fn block(&mut self, rect: Rect) {
        if !self.inert {
            let behind = std::mem::take(&mut self.targets);
            self.behind.extend(behind.into_iter().map(|(id, _)| id));
            self.interaction.blockers.push(rect);
        }
    }

    /// A button that cannot be pressed now.
    pub fn blocked_button(&mut self, rect: Rect, label: &str) {
        let ink = self.theme.ink;
        self.shapes
            .rounded(rect, 12.0 * self.scale, alpha(ink, 0.04));
        let size = 15.0 * self.scale;
        let label = self.text.fitted(label, size, rect.w - 16.0 * self.scale);
        let width = self.text.width(&label, size);
        let [x, y] = rect.center();
        self.write(&label, [x - width / 2.0, y], size, alpha(ink, 0.35));
    }

    pub fn clip(&mut self, rect: Option<Rect>) {
        self.clip = rect;
        self.shapes.clip(rect);
    }

    /// Background of a group of controls. Keeps the pointer off the canvas.
    pub fn surface(&mut self, rect: Rect, radius: f32) {
        if !self.inert {
            self.interaction.blockers.push(rect);
        }
        self.shapes.shadow(
            rect,
            radius * self.scale,
            18.0 * self.scale,
            self.theme.shadow(),
        );
        let border = alpha(self.theme.ink, 0.12);
        self.shapes.bordered(
            rect,
            radius * self.scale,
            alpha(self.theme.surface, 0.94),
            self.scale.max(1.0),
            border,
        );
    }

    /// Makes an area tappable. Returns whether it was activated, and
    /// its reaction, to pass to [`Widgets::alive`].
    pub fn target(&mut self, id: Id, rect: Rect) -> (bool, f32) {
        let smallest = TARGET * self.scale - 0.5;
        debug_assert!(rect.w >= smallest && rect.h >= smallest, "too small to tap");
        if self.inert {
            return (false, 0.0);
        }
        // Parts scrolled out of view cannot be tapped.
        let visible = match self.clip {
            None => rect,
            Some(clip) => {
                let (left, top) = (rect.x.max(clip.x), rect.y.max(clip.y));
                Rect::new(
                    left,
                    top,
                    ((rect.x + rect.w).min(clip.x + clip.w) - left).max(0.0),
                    ((rect.y + rect.h).min(clip.y + clip.h) - top).max(0.0),
                )
            }
        };
        // A click on one would press the other as well.
        debug_assert!(
            self.targets.iter().all(|(other, _)| *other != id),
            "two controls have the number {id}"
        );
        self.targets.push((id, visible));
        let reaction = self.interaction.reactions.get(&id).copied();
        (
            self.interaction.clicked == Some(id),
            reaction.unwrap_or(-4.0),
        )
    }

    /// Where to draw a control, and how strongly to highlight it. It grows when
    /// it appears or is hovered, and gives way under a finger.
    pub fn alive(&mut self, rect: Rect, reaction: f32) -> (Rect, f32) {
        let grow = if reaction > 1.0 {
            2.0 - 4.0 * (reaction - 1.0)
        } else {
            2.0 * reaction
        };
        let highlight = 0.09 * reaction.max(0.0);
        let mut rect = rect.inset(-grow * self.scale);
        if reaction > 0.0 && !self.steady {
            let [dx, dy] = self.interaction.shaken();
            rect.x += dx * reaction * self.scale;
            rect.y += dy * reaction * self.scale;
            self.shaking = self.interaction.is_shaking().then_some(rect);
        }
        (rect, highlight)
    }

    pub fn icon_button(&mut self, id: Id, rect: Rect, icon: Icon) -> bool {
        self.turning_button(id, rect, icon, 0.0)
    }

    /// Around a button that has switched something on.
    pub fn outline(&mut self, rect: Rect) {
        let s = self.scale;
        let accent = self.theme.accent;
        let around = rect.inset(-3.0 * s);
        self.shapes
            .bordered(around, 17.0 * s, [0.0; 4], 2.5 * s, accent);
    }

    /// An icon without a surface of its own, for use on one.
    pub fn plain_button(&mut self, id: Id, rect: Rect, icon: Icon) -> bool {
        self.remember_name(id, icon.name());
        let s = self.scale;
        let (clicked, reaction) = self.target(id, rect);
        let (rect, highlight) = self.alive(rect, reaction);
        let back = alpha(self.theme.ink, highlight);
        self.shapes.rounded(rect.inset(6.0 * s), 10.0 * s, back);
        let ink = alpha(self.theme.ink, 0.8);
        icons::draw(self.shapes, icon, rect.center(), 7.0 * s, 0.0, ink);
        clicked
    }

    /// An icon on a button like those with a text, for use on a surface.
    pub fn icon_field(&mut self, id: Id, rect: Rect, icon: Icon) -> bool {
        self.remember_name(id, icon.name());
        let s = self.scale;
        let (clicked, reaction) = self.target(id, rect);
        let (rect, highlight) = self.alive(rect, reaction);
        let ink = self.theme.ink;
        let back = alpha(ink, 0.08 + highlight);
        self.shapes.rounded(rect, 12.0 * s, back);
        icons::draw(self.shapes, icon, rect.center(), 11.0 * s, 0.0, ink);
        clicked
    }

    /// Like [`Widgets::plain_button`], and shows whether it is on.
    pub fn switch_button(&mut self, id: Id, rect: Rect, icon: Icon, on: bool) -> bool {
        if on {
            let s = self.scale;
            let back = alpha(self.theme.accent, 0.45);
            self.shapes.rounded(rect.inset(6.0 * s), 10.0 * s, back);
        }
        self.plain_button(id, rect, icon)
    }

    /// An icon button whose icon is turned by an angle.
    pub fn turning_button(&mut self, id: Id, rect: Rect, icon: Icon, angle: f32) -> bool {
        self.remember_name(id, icon.name());
        let (clicked, reaction) = self.target(id, rect);
        let (rect, highlight) = self.alive(rect, reaction);
        let shaken = self.interaction.shaken()[0] * reaction.max(0.0);
        let angle = angle + if self.steady { 0.0 } else { 0.09 * shaken };
        self.surface(rect, 14.0);
        self.shapes
            .rounded(rect, 14.0 * self.scale, alpha(self.theme.ink, highlight));
        icons::draw(
            self.shapes,
            icon,
            rect.center(),
            11.0 * self.scale + (rect.w - TARGET * self.scale) * 0.25,
            angle,
            self.theme.ink,
        );
        clicked
    }

    /// A wide button with text and an optional icon.
    pub fn button(
        &mut self,
        id: Id,
        rect: Rect,
        icon: Option<Icon>,
        label: &str,
        main: bool,
    ) -> bool {
        let (clicked, reaction) = self.target(id, rect);
        let (rect, highlight) = self.alive(rect, reaction);
        let theme = self.theme;
        let (fill, ink) = if main {
            (mix(theme.accent, theme.ink, highlight), theme.surface)
        } else {
            (alpha(theme.ink, 0.08 + highlight), theme.ink)
        };
        if self.fill_button(rect, icon, label, fill, ink) || self.called.is_some() {
            self.remember_name(id, label);
        }
        clicked
    }

    /// For something that cannot be undone. `share` is how much of the time it was held.
    pub fn held_button(&mut self, id: Id, rect: Rect, label: &str, share: f32, chosen: bool) {
        let (_, reaction) = self.target(id, rect);
        let s = self.scale;
        let (color, ink) = (LABELS[0], self.theme.ink);
        let back = alpha(color, 0.22 + 0.06 * reaction.max(0.0));
        self.shapes.rounded(rect, 12.0 * s, back);
        if share > 0.0 {
            let done = Rect {
                w: (rect.w * share).max(24.0 * s),
                ..rect
            };
            self.shapes.rounded(done, 12.0 * s, color);
        }
        let border = if chosen { 2.5 * s } else { 1.5 * s };
        self.shapes
            .bordered(rect, 12.0 * s, [0.0; 4], border, color);
        let size = 15.0 * s;
        let label = self.text.fitted(label, size, rect.w - 16.0 * s);
        let width = self.text.width(&label, size);
        let [x, y] = rect.center();
        self.write(&label, [x - width / 2.0, y], size, ink);
    }

    /// With a color of its own, for what must not be overlooked.
    pub fn strong_button(&mut self, id: Id, rect: Rect, label: &str, color: Color) -> bool {
        let (clicked, reaction) = self.target(id, rect);
        let (rect, highlight) = self.alive(rect, reaction);
        let ink = readable_on(color);
        if self.fill_button(rect, None, label, mix(color, ink, highlight), ink) {
            self.remember_name(id, label);
        }
        clicked
    }

    /// Returns whether the label had to be shortened.
    fn fill_button(
        &mut self,
        rect: Rect,
        icon: Option<Icon>,
        label: &str,
        fill: Color,
        ink: Color,
    ) -> bool {
        self.shapes.rounded(rect, 12.0 * self.scale, fill);
        let size = 15.0 * self.scale;
        let space = if icon.is_some() {
            30.0 * self.scale
        } else {
            0.0
        };
        let whole = label;
        let label = self
            .text
            .fitted(label, size, rect.w - space - 16.0 * self.scale);
        let width = self.text.width(&label, size) + space;
        let [x, y] = rect.center();
        let left = x - width / 2.0;
        self.note_text(whole, &label, [left + space, y], size);
        if let Some(icon) = icon {
            let at = [left + 9.0 * self.scale, y];
            icons::draw(self.shapes, icon, at, 8.0 * self.scale, 0.0, ink);
        }
        self.write(&label, [left + space, y], size, ink);
        label != whole
    }

    fn write(&mut self, text: &str, at: [f32; 2], size: f32, color: Color) {
        let moving = self.shaking.is_some_and(|rect| rect.contains(at));
        let style = Style::Regular;
        self.text
            .draw_styled(self.shapes, text, at, size, color, style, moving);
    }

    /// How high a [`Widgets::toggle`] of this width has to be to show all of its note.
    pub fn toggle_height(&mut self, note: &str, width: f32) -> f32 {
        let s = self.scale;
        let lines = self.text.wrapped(note, 12.0 * s, width - 80.0 * s, 6);
        (NOTE_FROM + NOTE_LINE * lines.len().max(1) as f32) * s
    }

    /// A row with a label, a smaller note and a switch.
    pub fn toggle(&mut self, id: Id, rect: Rect, label: &str, note: &str, on: bool) -> bool {
        let (clicked, reaction) = self.target(id, rect);
        let (rect, highlight) = self.alive(rect, reaction);
        self.shapes
            .rounded(rect, 12.0 * self.scale, alpha(self.theme.ink, highlight));
        let s = self.scale;
        let switch = Rect::new(
            rect.x + rect.w - 56.0 * s,
            rect.center()[1] - 13.0 * s,
            44.0 * s,
            26.0 * s,
        );
        let color = if on {
            self.theme.accent
        } else {
            alpha(self.theme.ink, 0.25)
        };
        self.shapes.rounded(switch, 13.0 * s, color);
        let knob = if on { switch.w - 13.0 * s } else { 13.0 * s };
        let at = [switch.x + knob, switch.center()[1]];
        self.shapes
            .circle(at, 9.5 * s, self.theme.surface, 0.0, self.theme.surface);
        let width = switch.x - rect.x - 24.0 * s;
        let (left, middle) = (rect.x + 12.0 * s, rect.center()[1]);
        // A high one has room for a longer note.
        let room = ((rect.h / s - NOTE_FROM) / NOTE_LINE + 0.01) as usize;
        if room > 1 {
            let lines = self.text.wrapped(note, 12.0 * s, width, room);
            if let [first, more @ ..] = &lines[..] {
                let top = middle - more.len() as f32 * NOTE_LINE / 2.0 * s;
                self.two_lines(left, top, width, label, first);
                for (i, line) in more.iter().enumerate() {
                    let y = top + (10.0 + (i + 1) as f32 * NOTE_LINE) * s;
                    self.label(line, left, y, width, 12.0, 0.7);
                }
                return clicked;
            }
        }
        self.two_lines(left, middle, width, label, note);
        clicked
    }

    /// A small switch before its text, for something that hardly matters.
    pub fn small_switch(&mut self, id: Id, rect: Rect, label: &str, on: bool) -> bool {
        let (clicked, reaction) = self.target(id, rect);
        let (rect, highlight) = self.alive(rect, reaction);
        let s = self.scale;
        let (ink, middle) = (self.theme.ink, rect.center()[1]);
        self.shapes.rounded(rect, 10.0 * s, alpha(ink, highlight));
        let switch = Rect::new(rect.x + 4.0 * s, middle - 9.0 * s, 32.0 * s, 18.0 * s);
        let color = if on {
            self.theme.accent
        } else {
            alpha(ink, 0.25)
        };
        self.shapes.rounded(switch, 9.0 * s, color);
        let knob = if on { switch.w - 9.0 * s } else { 9.0 * s };
        let at = [switch.x + knob, middle];
        let surface = self.theme.surface;
        self.shapes.circle(at, 6.5 * s, surface, 0.0, surface);
        let left = switch.x + switch.w + 8.0 * s;
        self.label(label, left, middle, rect.x + rect.w - left, 13.0, 0.85);
        clicked
    }

    /// A small box to tick, with its text beside it.
    pub fn checkbox(&mut self, id: Id, rect: Rect, label: &str, on: bool) -> bool {
        let (clicked, reaction) = self.target(id, rect);
        let (rect, highlight) = self.alive(rect, reaction);
        let s = self.scale;
        let fill = alpha(self.theme.ink, highlight);
        self.shapes.rounded(rect, 10.0 * s, fill);
        let size = 20.0 * s;
        let middle = rect.center()[1];
        let square = Rect::new(rect.x + 8.0 * s, middle - size / 2.0, size, size);
        let (fill, line) = if on {
            (self.theme.accent, self.theme.accent)
        } else {
            (alpha(self.theme.ink, 0.06), alpha(self.theme.ink, 0.5))
        };
        self.shapes.bordered(square, 5.0 * s, fill, 1.5 * s, line);
        if on {
            let ink = self.theme.surface;
            icons::draw(self.shapes, Icon::Check, square.center(), 6.5 * s, 0.0, ink);
        }
        let left = square.x + size + 8.0 * s;
        let room = rect.x + rect.w - left;
        self.label(label, left, middle, room, 13.0, 0.9);
        clicked
    }

    /// A switch that cannot be used now, because of another one or because it is always on.
    pub fn disabled_toggle(&mut self, rect: Rect, label: &str, note: &str, on: bool) {
        let before = std::mem::replace(&mut self.inert, true);
        self.shapes.effect(Effect {
            opacity: 0.4,
            ..Effect::NONE
        });
        self.toggle(Id(0), rect, label, note, on);
        self.shapes.effect(Effect::NONE);
        self.inert = before;
    }

    /// Chooses one of several steps by dragging, a tap or the arrow keys. Returns
    /// the step that is chosen now.
    pub fn slider(&mut self, id: Id, rect: Rect, steps: usize, step: usize) -> usize {
        let (chosen, x, reaction) = self.slide(id, rect, steps, step);
        let s = self.scale;
        let last = steps.saturating_sub(1).max(1);
        let y = rect.center()[1];
        let (left, right) = (x(0), x(last));
        let faint = alpha(self.theme.ink, 0.25);
        let accent = self.theme.accent;
        let track = |to: f32| Rect::new(left, y - 2.0 * s, to - left, 4.0 * s);
        self.shapes.rounded(track(right), 2.0 * s, faint);
        self.shapes.rounded(track(x(chosen)), 2.0 * s, accent);
        for step in 0..=last {
            let color = if step <= chosen { accent } else { faint };
            self.shapes.circle([x(step), y], 4.0 * s, color, 0.0, color);
        }
        let radius = (11.0 + reaction.clamp(0.0, 2.0)) * s;
        let border = self.theme.surface;
        self.shapes
            .circle([x(chosen), y], radius, accent, 2.0 * s, border);
        chosen
    }

    /// The same for colors: the track shows what each step gives.
    pub fn color_slider(
        &mut self,
        id: Id,
        rect: Rect,
        steps: usize,
        step: usize,
        color: impl Fn(usize) -> Color,
    ) -> usize {
        let (chosen, x, reaction) = self.slide(id, rect, steps, step);
        let s = self.scale;
        let last = steps.saturating_sub(1).max(1);
        let (y, half) = (rect.center()[1], 7.0 * s);
        let (left, right) = (x(0), x(last));
        let line = alpha(self.theme.ink, 0.35);
        let around = Rect::new(
            left - s,
            y - half - s,
            right - left + 2.0 * s,
            2.0 * (half + s),
        );
        self.shapes.rounded(around, 3.0 * s, line);
        const PIECES: usize = 36;
        let wide = (right - left) / PIECES as f32;
        for i in 0..PIECES {
            let from = left + i as f32 * wide;
            // Up to the end, below the next ones, so that nothing shows between.
            let piece = Rect::new(from, y - half, right - from, 2.0 * half);
            self.shapes
                .rounded(piece, 0.0, color(i * last / (PIECES - 1)));
        }
        let radius = (13.0 + reaction.clamp(0.0, 2.0)) * s;
        let ink = self.theme.ink;
        self.shapes
            .circle([x(chosen), y], radius, color(chosen), 3.0 * s, ink);
        chosen
    }

    /// The step that is chosen now, where each of them is, and how strongly the
    /// slider answers to the pointer.
    fn slide(
        &mut self,
        id: Id,
        rect: Rect,
        steps: usize,
        step: usize,
    ) -> (usize, impl Fn(usize) -> f32 + use<>, f32) {
        let (clicked, reaction) = self.target(id, rect);
        if !self.inert {
            self.interaction.sliders.push(id);
        }
        let s = self.scale;
        let (left, length) = (rect.x + 14.0 * s, rect.w - 28.0 * s);
        let last = steps.saturating_sub(1).max(1);
        let dragged = self.interaction.sliding && self.interaction.pressed == Some(id);
        let held = clicked || dragged;
        let mut chosen = step.min(last);
        if let Some(at) = self.interaction.pointer.filter(|_| held) {
            let share = ((at[0] - left) / length).clamp(0.0, 1.0);
            chosen = (share * last as f32).round() as usize;
        }
        if self.interaction.focus == Some(id) {
            let nudged = chosen as i64 + self.interaction.nudge as i64;
            chosen = nudged.clamp(0, last as i64) as usize;
        }
        let x = move |step: usize| left + length * step as f32 / last as f32;
        (chosen, x, reaction)
    }

    /// An area that is tapped or dragged sideways, and answers to the arrow keys. What it
    /// shows is up to the caller.
    pub fn track(&mut self, id: Id, rect: Rect) -> Held {
        let (clicked, reaction) = self.target(id, rect);
        if self.inert {
            return Held::default();
        }
        self.interaction.sliders.push(id);
        let dragged = self.interaction.sliding && self.interaction.pressed == Some(id);
        let focused = self.interaction.focus == Some(id);
        Held {
            at: self.interaction.pointer.filter(|_| clicked || dragged),
            began: self.interaction.began.unwrap_or_default(),
            dragged,
            clicked,
            nudge: if focused { self.interaction.nudge } else { 0 },
            reaction: reaction.clamp(0.0, 2.0),
        }
    }

    /// One of several, with a note below it.
    pub fn checkbox_with_note(
        &mut self,
        id: Id,
        rect: Rect,
        label: &str,
        note: &str,
        on: bool,
    ) -> bool {
        let clicked = self.checkbox(id, rect, "", on);
        let left = rect.x + 40.0 * self.scale;
        let width = rect.x + rect.w - left - 8.0 * self.scale;
        self.two_lines(left, rect.center()[1], width, label, note);
        clicked
    }

    /// Like [`Widgets::choice`], but it cannot be pressed now.
    pub fn blocked_choice(&mut self, rect: Rect, label: &str, note: &str) {
        let s = self.scale;
        self.shapes
            .rounded(rect, 12.0 * s, alpha(self.theme.ink, 0.04));
        let [left, middle] = [rect.x + 14.0 * s, rect.center()[1]];
        let width = rect.w - 28.0 * s;
        self.label(label, left, middle - 8.0 * s, width, 15.0, 0.35);
        self.label(note, left, middle + 10.0 * s, width, 12.0, 0.6);
    }

    /// A wide button with a label and a smaller note.
    pub fn choice(&mut self, id: Id, rect: Rect, label: &str, note: &str) -> bool {
        let (clicked, reaction) = self.target(id, rect);
        let (rect, highlight) = self.alive(rect, reaction);
        let s = self.scale;
        let fill = alpha(self.theme.ink, 0.08 + highlight);
        self.shapes.rounded(rect, 12.0 * s, fill);
        let width = rect.w - 28.0 * s;
        self.two_lines(rect.x + 14.0 * s, rect.center()[1], width, label, note);
        clicked
    }

    pub fn two_lines(&mut self, x: f32, y: f32, width: f32, label: &str, note: &str) {
        let s = self.scale;
        let offset = if note.is_empty() { 0.0 } else { 10.0 * s };
        self.label(label, x, y - offset, width, 15.0, 1.0);
        if !note.is_empty() {
            self.label(note, x, y + offset, width, 12.0, 0.7);
        }
    }

    /// One line of text, shortened to `width`. `size` is in logical pixels.
    pub fn label(&mut self, text: &str, x: f32, y: f32, width: f32, size: f32, opacity: f32) {
        let size = size * self.scale;
        let whole = text;
        let text = self.text.fitted(text, size, width);
        self.note_text(whole, &text, [x, y], size);
        let color: Color = alpha(self.theme.ink, opacity);
        self.write(&text, [x, y], size, color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A control that covers another may take its number, as the tabs of the editor do.
    #[test]
    fn a_covered_control_does_not_hold_back_the_one_with_its_number() {
        let rect = Rect::new(0.0, 0.0, 48.0, 48.0);
        let mut interaction = Interaction {
            hover: Some(rect.center()),
            targets: vec![(Id(1), rect)],
            behind: vec![Id(1)],
            ..Default::default()
        };
        let settled = (0..600).any(|_| !interaction.animate(1.0 / 60.0));
        assert!(settled, "it goes on to move");
        assert_eq!(interaction.reactions[&Id(1)], 1.0);
    }
}
