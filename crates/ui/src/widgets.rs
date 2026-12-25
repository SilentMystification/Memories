//! Controls that float above the canvas. They are described anew every frame.

use crate::icons::{self, Icon};
use crate::shape::Shapes;
use crate::text::Text;
use crate::theme::{alpha, mix, Color, Theme};
use crate::{Point, Rect};
use std::collections::HashMap;

/// Smallest side of anything tappable, in logical pixels. About 9 mm on a
/// touchscreen, as platform guidelines recommend.
pub const TARGET: f32 = 48.0;

/// Identifies a control between frames.
pub type Id = u64;

/// What the pointer and keyboard do to controls.
#[derive(Default)]
pub struct Interaction {
    /// Mouse position, if there is a mouse. Only used for decoration.
    pub hover: Option<Point>,
    /// The control a pointer went down on.
    pub pressed: Option<Id>,
    /// Released on the control it was pressed on. Lasts one frame.
    pub clicked: Option<Id>,
    /// Chosen with the Tab key.
    pub focus: Option<Id>,
    /// Controls of the last frame in drawing order.
    targets: Vec<(Id, Rect)>,
    /// How far each control has reacted: 0 at rest, about 1 hovered, 2 pressed.
    reactions: HashMap<Id, f32>,
    /// Areas that hide the canvas from the pointer.
    blockers: Vec<Rect>,
}

impl Interaction {
    /// Lets controls react smoothly. Returns whether any still changes.
    pub fn animate(&mut self, seconds: f64) -> bool {
        let step = 1.0 - (-seconds / 0.05).exp() as f32;
        let mut busy = false;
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
        reactions.retain(|id, _| self.targets.iter().any(|(other, _)| other == id));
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
    targets: Vec<(Id, Rect)>,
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
        Self {
            shapes,
            text,
            interaction,
            theme,
            scale,
            clip: None,
            inert: false,
            targets: Vec::new(),
        }
    }

    pub fn finish(self) {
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
        self.interaction.clicked = None;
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
        self.shapes
            .shadow(rect, radius * self.scale, 18.0 * self.scale);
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
        self.targets.push((id, visible));
        let reaction = self.interaction.reactions.get(&id).copied();
        (
            self.interaction.clicked == Some(id),
            reaction.unwrap_or(-4.0),
        )
    }

    /// Where to draw a control, and how strongly to highlight it. It grows when
    /// it appears or is hovered, and gives way under a finger.
    pub fn alive(&self, rect: Rect, reaction: f32) -> (Rect, f32) {
        let grow = if reaction > 1.0 {
            2.0 - 4.0 * (reaction - 1.0)
        } else {
            2.0 * reaction
        };
        let highlight = 0.09 * reaction.max(0.0);
        (rect.inset(-grow * self.scale), highlight)
    }

    pub fn icon_button(&mut self, id: Id, rect: Rect, icon: Icon) -> bool {
        self.turning_button(id, rect, icon, 0.0)
    }

    /// An icon without a surface of its own, for use on one.
    pub fn plain_button(&mut self, id: Id, rect: Rect, icon: Icon) -> bool {
        let s = self.scale;
        let (clicked, reaction) = self.target(id, rect);
        let (_, highlight) = self.alive(rect, reaction);
        let back = alpha(self.theme.ink, highlight);
        self.shapes.rounded(rect.inset(6.0 * s), 10.0 * s, back);
        let ink = alpha(self.theme.ink, 0.8);
        icons::draw(self.shapes, icon, rect.center(), 7.0 * s, 0.0, ink);
        clicked
    }

    /// An icon button whose icon is turned by an angle.
    pub fn turning_button(&mut self, id: Id, rect: Rect, icon: Icon, angle: f32) -> bool {
        let (clicked, reaction) = self.target(id, rect);
        let (rect, highlight) = self.alive(rect, reaction);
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
        self.shapes.rounded(rect, 12.0 * self.scale, fill);
        let size = 15.0 * self.scale;
        let space = if icon.is_some() {
            30.0 * self.scale
        } else {
            0.0
        };
        let label = self
            .text
            .fitted(label, size, rect.w - space - 16.0 * self.scale);
        let width = self.text.width(&label, size) + space;
        let [x, y] = rect.center();
        let left = x - width / 2.0;
        if let Some(icon) = icon {
            let at = [left + 9.0 * self.scale, y];
            icons::draw(self.shapes, icon, at, 8.0 * self.scale, 0.0, ink);
        }
        self.text
            .draw(self.shapes, &label, left + space, y, size, ink);
        clicked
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
        self.two_lines(rect.x + 12.0 * s, rect.center()[1], width, label, note);
        clicked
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
        let text = self.text.fitted(text, size, width);
        let color: Color = alpha(self.theme.ink, opacity);
        self.text.draw(self.shapes, &text, x, y, size, color);
    }
}
