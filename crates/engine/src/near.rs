//! Which photos of a large group are where. Without it, a frame would look at every photo of
//! a group to find the few that are in the window, which takes much too long with many
//! thousand. Made with the positions of the photos, off the thread of the UI.

use crate::scene::BasePhoto;
use memories_cluster::Layout;
use std::collections::HashMap;
use std::ops::Range;

/// Groups with fewer photos are looked through as a whole.
pub const CROWDED: usize = 2000;

/// About as many photos are in one cell.
const IN_A_CELL: f32 = 16.0;

/// Where the photos of the crowded groups are, relative to the centers of their groups.
#[derive(Debug, Default)]
pub struct Near {
    groups: HashMap<u32, Cells>,
    places: Places,
}

/// Where each photo of the library is in the arrangement, which can be more than once.
#[derive(Debug, Default)]
struct Places {
    /// Where the places of each row begin in `all`, and where the last ones end.
    starts: Vec<u32>,
    all: Vec<u32>,
}

impl Places {
    fn of(layout: &Layout) -> Self {
        let rows = layout.photos.iter().map(|placed| placed.row as usize);
        let count = rows.clone().max().map_or(0, |last| last + 1);
        let mut starts = vec![0u32; count + 1];
        rows.clone().for_each(|row| starts[row + 1] += 1);
        for i in 1..starts.len() {
            starts[i] += starts[i - 1];
        }
        let mut next = starts.clone();
        let mut all = vec![0; layout.photos.len()];
        for (index, row) in rows.enumerate() {
            all[next[row] as usize] = index as u32;
            next[row] += 1;
        }
        Self { starts, all }
    }
}

#[derive(Debug)]
struct Cells {
    left: f32,
    top: f32,
    side: f32,
    columns: usize,
    rows: usize,
    /// Where each cell begins in `photos`, row by row, and where the last one ends.
    starts: Vec<u32>,
    photos: Vec<u32>,
}

impl Cells {
    fn of(base: &[BasePhoto], range: Range<usize>) -> Self {
        let photos = &base[range.clone()];
        let low = |all: fn(&BasePhoto) -> f32| photos.iter().map(all).fold(f32::MAX, f32::min);
        let high = |all: fn(&BasePhoto) -> f32| photos.iter().map(all).fold(f32::MIN, f32::max);
        let (left, top) = (low(|p| p.x), low(|p| p.y));
        let (wide, tall) = (high(|p| p.x) - left, high(|p| p.y) - top);
        let area = wide.max(1.0) * tall.max(1.0);
        let side = (area * IN_A_CELL / photos.len() as f32).sqrt().max(1.0);
        // No more cells than photos, however they are spread.
        let side = side.max(wide.max(tall) / 1024.0);
        let columns = (wide / side) as usize + 1;
        let rows = (tall / side) as usize + 1;
        let cell = |p: &BasePhoto| {
            let column = (((p.x - left) / side) as usize).min(columns - 1);
            let row = (((p.y - top) / side) as usize).min(rows - 1);
            row * columns + column
        };
        let mut starts = vec![0u32; columns * rows + 1];
        for photo in photos {
            starts[cell(photo) + 1] += 1;
        }
        for i in 1..starts.len() {
            starts[i] += starts[i - 1];
        }
        let mut next = starts.clone();
        let mut sorted = vec![0; photos.len()];
        for (index, photo) in range.zip(photos) {
            let at = &mut next[cell(photo)];
            sorted[*at as usize] = index as u32;
            *at += 1;
        }
        Self {
            left,
            top,
            side,
            columns,
            rows,
            starts,
            photos: sorted,
        }
    }
}

impl Near {
    pub fn of(layout: &Layout, base: &[BasePhoto]) -> Self {
        let groups = (0..layout.groups.len() as u32).filter(|&i| layout.is_leaf(i));
        let crowded = groups.filter_map(|i| {
            let photos = &layout.groups[i as usize].photos;
            let range = photos.start as usize..photos.end as usize;
            (range.len() >= CROWDED).then(|| (i, Cells::of(base, range)))
        });
        Self {
            groups: crowded.collect(),
            places: Places::of(layout),
        }
    }

    /// Where the photo of a row is in `layout.photos`, in ascending order. Empty if it is not
    /// shown.
    pub fn places(&self, row: usize) -> &[u32] {
        let Places { starts, all } = &self.places;
        match (starts.get(row), starts.get(row + 1)) {
            (Some(start), Some(end)) => &all[*start as usize..*end as usize],
            _ => &[],
        }
    }

    /// Calls `found` for every photo of `group` whose center is in the rectangle from `low`
    /// to `high`, and for some around it. Positions are those of [`BasePhoto`]. Returns
    /// `false` for a group that is not crowded: all of its photos have to be looked at.
    pub fn within(
        &self,
        group: u32,
        low: [f32; 2],
        high: [f32; 2],
        mut found: impl FnMut(u32),
    ) -> bool {
        let Some(cells) = self.groups.get(&group) else {
            return false;
        };
        let span = |from: f32, to: f32, start: f32, count: usize| {
            let first = ((from - start) / cells.side).floor().max(0.0) as usize;
            let end = ((to - start) / cells.side).floor() + 1.0;
            first..(end.max(0.0) as usize).min(count)
        };
        let columns = span(low[0], high[0], cells.left, cells.columns);
        if columns.start >= columns.end {
            return true;
        }
        for row in span(low[1], high[1], cells.top, cells.rows) {
            let row = row * cells.columns;
            let from = cells.starts[row + columns.start] as usize;
            let to = cells.starts[row + columns.end] as usize;
            cells.photos[from..to].iter().for_each(|&i| found(i));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_photo_is_found_in_all_its_places() {
        let placed = |row| memories_cluster::Placed {
            row,
            x: 0.0,
            y: 0.0,
        };
        let layout = Layout {
            photos: [4, 1, 4, 0].map(placed).to_vec(),
            ..Default::default()
        };
        let near = Near::of(&layout, &[]);
        let places = [&[3][..], &[1], &[], &[], &[0, 2], &[], &[]];
        for (row, expected) in places.into_iter().enumerate() {
            assert_eq!(near.places(row), expected, "row {row}");
        }
        assert!(Near::of(&Layout::default(), &[]).places(0).is_empty());
        assert!(Near::default().places(0).is_empty());
    }

    #[test]
    fn what_is_in_a_rectangle_is_found_without_the_rest() {
        let side = 100;
        let photo = |i: usize| BasePhoto {
            x: (i % side) as f32,
            y: (i / side) as f32,
            width: 0.8,
            height: 0.6,
            slot: 0,
            tiny_size: 0,
            group: 0,
            seed: 0,
        };
        let base: Vec<BasePhoto> = (0..side * side).map(photo).collect();
        let near = Near {
            groups: [(0, Cells::of(&base, 0..base.len()))].into(),
            places: Places::default(),
        };
        let found = |low, high| {
            let mut found = Vec::new();
            assert!(near.within(0, low, high, |i| found.push(i as usize)));
            found.sort_unstable();
            found
        };
        let some = found([10.0, 20.0], [13.0, 22.0]);
        for row in 20..=22 {
            for column in 10..=13 {
                assert!(some.contains(&(row * side + column)), "{column} {row}");
            }
        }
        assert!(some.len() < 200, "{} of {}", some.len(), base.len());
        assert_eq!(found([-9.0, -9.0], [999.0, 999.0]).len(), base.len());
        assert_eq!(found([200.0, 0.0], [300.0, 10.0]), []);
        assert_eq!(found([0.0, -50.0], [10.0, -40.0]), []);
        assert!(!near.within(1, [0.0; 2], [1.0; 2], |_| panic!("no such group")));
    }
}
