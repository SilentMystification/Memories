//! What can be done with a photo or group. Opened by a right click, a long press
//! or the menu key.

use crate::shape::Effect;
use crate::widgets::{Widgets, TARGET};
use crate::{Point, Rect};
use memories_engine::Scene;

pub struct Menu {
    at: Point,
    /// Indices into the scene that the entries were made for.
    pub photo: Option<usize>,
    pub group: Option<u32>,
    entries: Vec<(String, Choice)>,
    /// 0 is hidden, 1 completely open.
    shown: f32,
    closing: bool,
}

/// Holds indices into the scene that the menu was opened for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Photo(usize),
    PhotoWindow(usize),
    Details(usize),
    /// All files that show the same picture.
    Copies(usize),
    Group(u32),
    GroupWindow(u32),
}

/// Identifier of the first entry.
const FIRST: u64 = 910;
/// Logical pixels.
const WIDTH: f32 = 300.0;
const GAP: f32 = 6.0;
/// Seconds to open completely, and to close.
const OPENING: f64 = 0.22;
const CLOSING: f64 = 0.13;
/// Size when it starts to appear.
const SMALLEST: f32 = 0.8;

/// Fast at first, then settling gently.
pub fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

impl Menu {
    /// For the photo and the group at a place. `None` if there is neither.
    pub fn new(at: Point, scene: &Scene, photo: Option<usize>, group: Option<u32>) -> Option<Self> {
        let entries = Self::entries(scene, photo, group);
        (!entries.is_empty()).then_some(Self {
            at,
            photo,
            group,
            entries,
            shown: 0.0,
            closing: false,
        })
    }

    /// The library has changed, and the photo and group have new indices.
    pub fn renew(&mut self, scene: &Scene, photo: Option<usize>, group: Option<u32>) {
        self.entries = Self::entries(scene, photo, group);
        (self.photo, self.group) = (photo, group);
    }

    fn entries(scene: &Scene, photo: Option<usize>, group: Option<u32>) -> Vec<(String, Choice)> {
        let mut entries = Vec::new();
        if let Some(index) = photo {
            entries.extend([
                ("Open photo".into(), Choice::Photo(index)),
                ("Photo in new window".into(), Choice::PhotoWindow(index)),
                ("Photo details".into(), Choice::Details(index)),
            ]);
            let copies = scene.copies.get(index).copied().unwrap_or(1);
            if copies > 1 {
                let kind = if scene.is_identical(index) {
                    "identical files"
                } else {
                    "versions"
                };
                let label = format!("Show {copies} {kind}");
                entries.push((label, Choice::Copies(index)));
            }
        }
        if let Some(index) = group {
            let name = &scene.labels[index as usize];
            entries.extend([
                (format!("Show {name}"), Choice::Group(index)),
                (format!("{name} in new window"), Choice::GroupWindow(index)),
            ]);
        }
        entries
    }

    pub fn close(&mut self) {
        self.closing = true;
    }

    pub fn is_open(&self) -> bool {
        !self.closing
    }

    /// It has closed and can be dropped.
    pub fn is_gone(&self) -> bool {
        self.closing && self.shown == 0.0
    }

    /// Returns whether it is still moving.
    pub fn update(&mut self, seconds: f64) -> bool {
        let (goal, step) = if self.closing {
            (0.0, -seconds / CLOSING)
        } else {
            (1.0, seconds / OPENING)
        };
        self.shown = (self.shown + step as f32).clamp(0.0, 1.0);
        self.shown != goal
    }

    /// Returns what was chosen. Entries can be chosen from the first moment, at
    /// the place where they will be.
    pub fn draw(&self, ui: &mut Widgets, [w, h]: [f32; 2]) -> Option<Choice> {
        let s = ui.scale;
        let (gap, row) = (GAP * s, TARGET * s);
        let width = (WIDTH * s).min(w);
        let count = self.entries.len() as f32;
        let height = count * (row + gap) + gap;
        // Beside the pointer, but always completely inside the window.
        let area = Rect::new(
            self.at[0].min(w - width).max(0.0),
            self.at[1].min(h - height).max(0.0),
            width,
            height,
        );
        ui.inert = self.closing;
        // Out of the point that was pressed.
        let effect = Effect {
            origin: self.at,
            scale: SMALLEST + (1.0 - SMALLEST) * ease(self.shown),
            opacity: ease(self.shown),
        };
        ui.shapes.effect(effect);
        ui.surface(area, 16.0);
        let mut chosen = None;
        for (i, (label, choice)) in self.entries.iter().enumerate() {
            // One entry after the other, all within the opening time.
            let delay = if self.closing {
                0.0
            } else {
                0.4 * i as f32 / count
            };
            let own = ease((self.shown - delay) / (1.0 - delay));
            ui.shapes.effect(Effect {
                opacity: effect.opacity * own,
                ..effect
            });
            let y = area.y + gap + i as f32 * (row + gap);
            let rect = Rect::new(area.x + gap, y, width - 2.0 * gap, row);
            if ui.button(FIRST + i as u64, rect, None, label, false) {
                chosen = Some(*choice);
            }
        }
        ui.shapes.effect(Effect::NONE);
        ui.inert = false;
        chosen
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_and_closes_in_small_steps() {
        let scene = Scene::default();
        assert!(Menu::new([0.0; 2], &scene, None, None).is_none());
        let mut menu = Menu::new([0.0; 2], &scene, Some(0), None).unwrap();
        let run = |menu: &mut Menu| {
            let mut frames = 0;
            let mut last = ease(menu.shown);
            loop {
                let moving = menu.update(1.0 / 60.0);
                frames += 1;
                let now = ease(menu.shown);
                assert!((now - last).abs() < 0.35, "jumps from {last} to {now}");
                last = now;
                if !moving {
                    return frames;
                }
            }
        };
        let opening = run(&mut menu);
        assert!((10..=16).contains(&opening), "{opening} frames");
        assert!(menu.is_open() && menu.shown == 1.0);
        menu.close();
        assert!(!menu.is_open() && !menu.is_gone());
        let closing = run(&mut menu);
        assert!((5..=opening).contains(&closing), "{closing} frames");
        assert!(menu.is_gone());

        // Closed half way: it turns around from where it is.
        let mut menu = Menu::new([0.0; 2], &scene, Some(0), None).unwrap();
        menu.update(0.1);
        let half = menu.shown;
        menu.close();
        menu.update(0.001);
        assert!((menu.shown - half).abs() < 0.02);
    }
}
