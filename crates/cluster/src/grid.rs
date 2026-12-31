//! The other way to arrange photos: in rows as wide as the window, from top to bottom, as in the
//! photo app of a phone. Each group begins a new line with its name above it. A window that is
//! to show larger or smaller photos asks for another number of them in each row.

use crate::{calendar, Calendar, Layout, NO_PARENT};

/// The longer side of every photo.
pub const PHOTO: f64 = 0.92;
/// Between photos at the usual spacing, and at least.
const GAPS: [f64; 2] = [0.02, 0.06];
/// The room above the names of groups around others is so much larger with each level.
pub(crate) const OUTER: f64 = 1.25;
pub(crate) const MOST: f64 = 1.6;

/// What a window wants.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    /// Photos in each row.
    pub columns: u32,
    /// Room for the name of a group, as a share of the width of all.
    pub name: f64,
    /// Groups are in the cells of a calendar, and not below each other.
    pub calendar: Option<Calendar>,
}

impl Default for Shape {
    fn default() -> Self {
        Self {
            columns: 9,
            name: 0.04,
            calendar: None,
        }
    }
}

/// Where a group is in the grid.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Block {
    /// Half of its width and height. The middle is that of the group.
    pub half: [f64; 2],
    /// The room for its name, from the middle of the group: left, lower edge, and height.
    pub name: [f64; 3],
}

/// Places the groups and their photos, which are there in the right order already.
pub(crate) fn arrange(out: &mut Layout, spacing: f64, shape: Shape) {
    let step = PHOTO + GAPS[0] + GAPS[1] * spacing;
    if let Some(own) = shape.calendar {
        return calendar::arrange(out, step, shape, own);
    }
    let columns = shape.columns.max(1) as usize;
    let half = columns as f64 * step / 2.0;
    let deepest = out.groups.iter().map(|group| group.depth).max();
    let deepest = deepest.unwrap_or(0);
    out.shape = Some(shape);
    out.blocks = vec![Block::default(); out.groups.len()];

    // From the top, and around the middle in the end.
    let mut y = 0.0;
    // The upper edge of each, and then the lower one. Groups come before those inside.
    let mut edges = vec![[0.0f64; 2]; out.groups.len()];
    for index in 0..out.groups.len() {
        edges[index] = [y, y];
        let group = &out.groups[index];
        if index > 0 && !group.alone {
            let larger = OUTER.powi((deepest - group.depth).into()).min(MOST);
            let name = shape.name.max(0.0) * 2.0 * half * larger;
            y += name;
            out.blocks[index].name = [-half, y, name];
        }
        if !out.is_leaf(index as u32) {
            continue;
        }
        let photos = out.groups[index].photos.clone();
        let rows = photos.len().div_ceil(columns);
        for (i, photo) in photos.enumerate() {
            let photo = &mut out.photos[photo as usize];
            photo.x = (((i % columns) as f64 + 0.5) * step - half) as f32;
            photo.y = (y + ((i / columns) as f64 + 0.5) * step) as f32;
        }
        y += rows as f64 * step;
        edges[index][1] = y;
    }
    for index in (0..out.groups.len()).rev() {
        let parent = out.groups[index].parent;
        if parent != NO_PARENT {
            let below = edges[index][1];
            let around = &mut edges[parent as usize][1];
            *around = around.max(below);
        }
    }
    let middle = y / 2.0;
    for photo in &mut out.photos {
        photo.y = (photo.y as f64 - middle) as f32;
    }
    for (index, [top, below]) in edges.into_iter().enumerate() {
        let group = &mut out.groups[index];
        (group.x, group.y) = (0.0, (top + below) / 2.0 - middle);
        let block = &mut out.blocks[index];
        block.half = [half, (below - top) / 2.0];
        group.radius = block.half[0].hypot(block.half[1]);
        block.name[1] -= (top + below) / 2.0;
    }
}
