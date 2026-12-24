//! What can be done with a photo or group. Opened by a right click, a long press
//! or the menu key.

use crate::widgets::{Widgets, TARGET};
use crate::{Point, Rect};
use memories_engine::Scene;

pub struct Menu {
    pub at: Point,
    /// Index into the scene's photos.
    pub photo: Option<usize>,
    /// Index into the scene's groups.
    pub group: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Photo(usize),
    PhotoWindow(usize),
    Details(usize),
    Group(u32),
    GroupWindow(u32),
}

/// Identifier of the first entry.
const FIRST: u64 = 910;
/// Logical pixels.
const WIDTH: f32 = 300.0;
const GAP: f32 = 6.0;

impl Menu {
    fn entries(&self, scene: &Scene) -> Vec<(String, Choice)> {
        let mut out = Vec::new();
        if let Some(index) = self.photo {
            out.extend([
                ("Open photo".into(), Choice::Photo(index)),
                ("Photo in new window".into(), Choice::PhotoWindow(index)),
                ("Photo details".into(), Choice::Details(index)),
            ]);
        }
        if let Some(index) = self.group {
            let name = &scene.labels[index as usize];
            out.extend([
                (format!("Show {name}"), Choice::Group(index)),
                (format!("{name} in new window"), Choice::GroupWindow(index)),
            ]);
        }
        out
    }

    /// Returns what was chosen.
    pub fn draw(&self, ui: &mut Widgets, [w, h]: [f32; 2], scene: &Scene) -> Option<Choice> {
        let s = ui.scale;
        let (gap, row) = (GAP * s, TARGET * s);
        let entries = self.entries(scene);
        let width = (WIDTH * s).min(w);
        let height = entries.len() as f32 * (row + gap) + gap;
        // Beside the pointer, but always completely inside the window.
        let area = Rect::new(
            self.at[0].min(w - width).max(0.0),
            self.at[1].min(h - height).max(0.0),
            width,
            height,
        );
        ui.surface(area, 16.0);
        let mut chosen = None;
        for (i, (label, choice)) in entries.into_iter().enumerate() {
            let y = area.y + gap + i as f32 * (row + gap);
            let rect = Rect::new(area.x + gap, y, width - 2.0 * gap, row);
            if ui.button(FIRST + i as u64, rect, None, &label, false) {
                chosen = Some(choice);
            }
        }
        chosen
    }
}
