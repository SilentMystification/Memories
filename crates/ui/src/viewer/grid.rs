//! The library as a grid: as wide as the window, and scrolled from top to bottom. Zooming
//! changes how many photos are in a row, for which the engine makes a new layout. The photo
//! below the fingers or the mouse stays where it is.

use super::*;
use crate::camera::Strip;
use memories_engine::Shape;

/// Logical pixels from one photo to the next, until the user wants another size.
pub(super) const USUAL: f32 = 120.0;
/// Smaller ones are not worth looking at.
const SMALLEST: f32 = 3.0;
/// The room for the name of a group: a share of that, within these limits.
const NAME: f32 = 0.4;
const NAMES: [f32; 2] = [17.0, 34.0];
/// So much larger than photos can be in the grid, one is opened.
const OPENS: f32 = 1.5;
/// Of its size in the window. A photo smaller than that goes back into the grid.
const LEAVES: f64 = 0.6;
/// Of a turn of the wheel, in logical pixels.
const NOTCH: f32 = 110.0;

/// Possible numbers of photos in a row. Always odd: from far away only every second photo is
/// drawn, and these are not to be below each other.
fn counts() -> impl Iterator<Item = u32> {
    std::iter::successors(Some(3u32), |last| Some((last * 5 / 4 + 1) | 1))
}

/// How many photos of about this size are in a row, and at least two.
fn count_for(width: f32, cell: f32) -> u32 {
    let wanted = (width / cell.max(0.1)).max(1.0);
    let far = |count: &u32| (*count as f32 / wanted).ln().abs();
    let near = counts().take_while(|count| *count as f32 <= wanted * 2.0 + 3.0);
    near.min_by(|a, b| far(a).total_cmp(&far(b))).unwrap_or(3)
}

/// A photo that stays at a place in the window while all others move.
pub(super) type Pivot = ((PhotoId, Option<u64>), Point);

/// What a window knows about its grid.
#[derive(Default)]
pub(super) struct GridView {
    /// Logical pixels from one photo to the next. 0 for the usual size.
    pub cell: f32,
    /// What the engine was asked for last.
    asked: Option<Shape>,
    pub pivot: Option<Pivot>,
    /// Where fingers were last that changed the size.
    at: Point,
}

impl Viewer {
    /// The grid can be scrolled now, and no photo is open.
    pub(super) fn scrolls(&self) -> bool {
        self.scene.layout.is_grid()
            && self.focused.is_none()
            && self.show.is_none()
            && !self.is_single()
            && !self.scene.base.is_empty()
    }

    fn cell(&self) -> f32 {
        match self.grid.cell {
            0.0 => USUAL,
            cell => cell,
        }
    }

    /// Asks the engine for as many photos in a row as fit, if that has changed.
    pub(super) fn shape_grid(&mut self, shared: &Shared) {
        let width = self.size[0] / self.scale;
        let columns = count_for(width, self.cell());
        let name = (width / columns as f32 * NAME).clamp(NAMES[0], NAMES[1]) / width;
        let name = name as f64;
        // Not with each pixel while the size of the window changes.
        let same = |asked: Shape| {
            asked.columns == columns && (0.8..1.25).contains(&(asked.name / name.max(1e-9)))
        };
        if !self.grid.asked.is_some_and(same) {
            let shape = Shape { columns, name };
            self.grid.asked = Some(shape);
            shared.engine.shape_grid(self.id, shape);
        }
    }

    /// What the camera has to know about the grid, if there is one.
    pub(super) fn hold_grid(&mut self) {
        let block = self.scene.layout.blocks.first();
        let s = self.scale;
        // Below the buttons and the line with names, and above the timeline.
        let top = self.insets[1] + 96.0 * s;
        let bottom = self.insets[3] + self.timeline.height(s) + 12.0 * s;
        self.camera.strip = block.filter(|_| !self.is_single()).map(|block| Strip {
            half: block.half,
            ends: [top, bottom],
            open: self.focused.is_some() || self.show.is_some(),
        });
    }

    /// Keeps the grid as wide as the window: once fingers are gone, with the number of photos
    /// in a row that comes closest to what they want.
    pub(super) fn keep_grid(&mut self, shared: &Shared, moving: bool) {
        if !shared.preferences.grid {
            self.grid.asked = None;
            return;
        }
        self.shape_grid(shared);
        if !self.scene.layout.is_grid() || self.is_single() || self.scene.base.is_empty() {
            return;
        }
        let held = self.gestures.is_active();
        let small = self.camera.target().zoom < LEAVES * self.opened_zoom;
        if self.focused.is_some() && self.show.is_none() && small && !held {
            return self.leave_photo();
        }
        if !self.scrolls() || held || moving || self.camera.is_pinching() {
            return;
        }
        // The new one is on its way.
        if self.scene.layout.shape != self.grid.asked {
            return;
        }
        let Some(whole) = self.camera.fit_strip() else {
            return;
        };
        let ratio = self.camera.view.zoom / whole;
        if (ratio - 1.0).abs() < 1e-3 {
            return;
        }
        let width = self.size[0] / self.scale;
        let columns = self.scene.layout.shape.map_or(3, |shape| shape.columns);
        let cell = width / columns as f32 * ratio as f32;
        let at = self.grid.at;
        if cell > OPENS * self.largest_cell() {
            let place = self.camera.to_canvas(at);
            let index = nearest_photo(&self.scene, &self.motion, place);
            return self.open_photo(index);
        }
        let wanted = self.allowed(count_for(width, cell));
        if wanted == columns {
            return self.camera.fill_strip(at);
        }
        self.resize_grid(shared, wanted, at);
    }

    /// There are at least three photos in a row, and each can be seen whole.
    fn largest_cell(&self) -> f32 {
        self.size[0] / self.scale / self.fewest() as f32
    }

    fn fewest(&self) -> u32 {
        let [w, h] = self.size;
        let shown = |count: &u32| w / *count as f32 <= 0.8 * h;
        counts().take(20).find(shown).unwrap_or(3)
    }

    /// Not smaller than can be seen.
    fn allowed(&self, wanted: u32) -> u32 {
        let width = self.size[0] / self.scale;
        let most = counts().take_while(|count| width / *count as f32 >= SMALLEST);
        let most = most.last().unwrap_or(3).max(self.fewest());
        wanted.clamp(self.fewest(), most)
    }

    fn resize_grid(&mut self, shared: &Shared, columns: u32, at: Point) {
        self.grid.cell = self.size[0] / self.scale / columns as f32;
        self.grid.pivot = self.pivot(at);
        self.shape_grid(shared);
    }

    /// The photo at a place in the window or closest to it.
    pub(super) fn pivot(&self, at: Point) -> Option<Pivot> {
        let place = self.camera.to_canvas(at);
        let index = nearest_photo(&self.scene, &self.motion, place)?;
        let [x, y] = self.motion.photo(&self.scene, index);
        let group = name(&self.scene, self.scene.base.get(index)?.group);
        let spot = (self.scene.photo_id(index), group);
        Some((spot, self.camera.to_window(x, y)))
    }

    /// Larger or smaller photos, for keys and the wheel. The next larger size than the largest
    /// one is an open photo.
    pub(super) fn step_grid(&mut self, shared: &Shared, at: Point, closer: bool) {
        let width = self.size[0] / self.scale;
        let now = count_for(width, self.cell());
        let next = match closer {
            true => counts().take_while(|count| *count < now).last(),
            false => counts().find(|count| *count > now),
        };
        let next = next.filter(|next| *next >= self.fewest());
        match next {
            Some(next) => {
                let next = self.allowed(next);
                if next != now {
                    self.resize_grid(shared, next, at);
                }
            }
            None => {
                let place = self.camera.to_canvas(at);
                let index = nearest_photo(&self.scene, &self.motion, place);
                self.open_photo(index);
            }
        }
    }

    /// The wheel scrolls, and with Ctrl it changes the size.
    pub(super) fn wheel_in_grid(&mut self, shared: &Shared, at: Point, notches: f32) {
        self.close_menu();
        match self.held[1] {
            true if notches != 0.0 => self.step_grid(shared, at, notches > 0.0),
            true => {}
            false => self.camera.glide(0.0, -notches * NOTCH * self.scale),
        }
    }

    pub(super) fn pinch_grid(&mut self, at: Point, factor: f32) {
        self.close_menu();
        self.grid.at = at;
        self.camera.zoom_now(at, factor);
    }

    /// From an open photo back to the grid, with that photo in the middle.
    pub(super) fn leave_photo(&mut self) {
        let index = self.focused.take().or(self.selected);
        let index = index.filter(|index| *index < self.scene.base.len());
        self.hold_grid();
        self.camera.turn_upright();
        match index {
            Some(index) => {
                let [_, y] = self.motion.photo(&self.scene, index);
                self.camera.scroll_to(y, self.size[1] / 2.0);
            }
            None => self.camera.show_all(),
        }
    }

    /// The name of a group comes to the top of the window.
    pub(super) fn show_group_in_grid(&mut self, index: usize) {
        let (Some(block), Some(group)) = (
            self.scene.layout.blocks.get(index),
            self.scene.layout.groups.get(index),
        ) else {
            return;
        };
        let top = group.y - block.half[1];
        self.focused = None;
        self.hold_grid();
        self.camera.turn_upright();
        let below = self.camera.strip.map_or(0.0, |strip| strip.ends[0]);
        self.camera.scroll_to(top, below);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_have_about_as_many_photos_as_fit() {
        let first: Vec<u32> = counts().take(8).collect();
        assert_eq!(first, [3, 5, 7, 9, 13, 17, 23, 29]);
        // A phone, and a wide window.
        assert_eq!(count_for(390.0, USUAL), 3);
        assert_eq!(count_for(1920.0, USUAL), 17);
        // Asking for exactly the size that there is changes nothing.
        for count in counts().take(20) {
            assert_eq!(count_for(1000.0, 1000.0 / count as f32), count);
        }
        assert!(count_for(1000.0, 0.0) > 1000);
    }
}
