//! The third way to arrange photos: a calendar. It is scrolled as the grid is, but the date
//! decides where a group goes: in the cell of its month, day or hour. In each cell, photos are
//! in rows, by the other groups that the user has chosen. All cells of a row are as high as
//! the fullest one needs.

use crate::criteria::civil;
use crate::grid::{Block, Shape, MOST, OUTER};
use crate::{Criterion, Layout, NO_KEY};
use memories_core::date::days;

/// What is one page of the calendar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Period {
    /// With a cell for each month.
    Year,
    /// With a row for each week, and a cell for each day.
    Month,
    /// With a cell for each day.
    Week,
    /// With a row for each hour that has photos.
    Day,
}

impl Period {
    pub const ALL: [Self; 4] = [Self::Year, Self::Month, Self::Week, Self::Day];

    /// Stable name, used in saved data.
    pub fn name(self) -> &'static str {
        match self {
            Self::Year => "year",
            Self::Month => "month",
            Self::Week => "week",
            Self::Day => "day",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|period| period.name() == name)
    }

    /// What the pages and the cells are groups by.
    pub fn criteria(self) -> [Criterion; 2] {
        match self {
            Self::Year => [Criterion::Year, Criterion::Month],
            Self::Month => [Criterion::Month, Criterion::Day],
            Self::Week => [Criterion::Week, Criterion::Day],
            Self::Day => [Criterion::Day, Criterion::Hour],
        }
    }

    /// Cells beside each other. Those of a year can be in more or fewer rows.
    pub fn across(self, high: bool) -> u32 {
        match self {
            Self::Year if high => 3,
            Self::Year => 4,
            Self::Month | Self::Week => 7,
            Self::Day => 1,
        }
    }
}

/// How a window wants its calendar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Calendar {
    pub period: Period,
    /// Cells beside each other. See [`Period::across`].
    pub across: u32,
    /// There is room for the names of the groups in a cell.
    pub names: bool,
}

impl Calendar {
    pub fn new(period: Period) -> Self {
        Self {
            period,
            across: period.across(false),
            names: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellKind {
    /// Above a column. The key is the day of the week, from 0 for Monday.
    Weekday,
    /// The key is that of the second one of [`Period::criteria`].
    Date,
}

/// A place in the calendar, also if no photo is in it. From the top to the bottom.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    pub kind: CellKind,
    pub key: i64,
    /// Its group, if it has photos.
    pub group: Option<u32>,
    /// Absolute center, and half of its width and height.
    pub center: [f64; 2],
    pub half: [f64; 2],
    /// Height of the room for its name, at the top.
    pub name: f64,
}

/// Between cells, as a share of the width of all.
const GUTTER: f64 = 0.006;
/// The least height for photos in a cell, as a share of its width.
const LEAST: f64 = 0.35;

/// The keys of all cells of a page, and how many places are empty before the first one.
fn page(period: Period, key: i64, present: impl Iterator<Item = i64>) -> (usize, Vec<i64>) {
    match period {
        Period::Year => (0, (0..12).map(|month| key * 12 + month).collect()),
        Period::Month => {
            let first = |month: i64| days(month.div_euclid(12), month.rem_euclid(12) + 1, 1);
            let (from, to) = (first(key), first(key + 1));
            (weekday(from) as usize, (from..to).collect())
        }
        Period::Week => (0, (key..key + 7).collect()),
        Period::Day => (0, present.collect()),
    }
}

/// From 0 for Monday.
pub fn weekday(day: i64) -> i64 {
    // The first day of 1970 was a Thursday.
    (day.rem_euclid(7) + 3) % 7
}

/// Such as `(2024, 6, 3)`.
pub fn date(day: i64) -> (i64, i64, i64) {
    civil(day)
}

struct Making<'a> {
    out: &'a mut Layout,
    /// From one photo to the next.
    step: f64,
    /// Height of a name in a cell. 0 without room for names.
    name: f64,
    /// Left, upper, right and lower edge of each group.
    edges: Vec<[f64; 4]>,
}

impl Making<'_> {
    /// Photos of a group in rows, and of all groups in it below each other. Returns the lower
    /// edge.
    fn flow(&mut self, group: u32, [x, top]: [f64; 2], columns: usize, named: bool) -> f64 {
        let index = group as usize;
        let wide = columns as f64 * self.step;
        let mut y = top;
        if named && self.name > 0.0 && !self.out.groups[index].alone {
            y += self.name;
            self.out.blocks[index].name = [x, y, self.name];
        }
        if self.out.is_leaf(group) {
            let photos = self.out.groups[index].photos.clone();
            let rows = photos.len().div_ceil(columns);
            for (i, photo) in photos.enumerate() {
                let photo = &mut self.out.photos[photo as usize];
                photo.x = (x + ((i % columns) as f64 + 0.5) * self.step) as f32;
                photo.y = (y + ((i / columns) as f64 + 0.5) * self.step) as f32;
            }
            y += rows as f64 * self.step;
        } else {
            let inside: Vec<u32> = self.out.children(group).collect();
            for child in inside {
                y = self.flow(child, [x, y], columns, true);
            }
        }
        self.edges[index] = [x, top, x + wide, y];
        y
    }
}

/// Places the groups and their photos. The first two levels are [`Period::criteria`].
pub(crate) fn arrange(out: &mut Layout, step: f64, shape: Shape, calendar: Calendar) {
    let across = calendar.across.max(1) as usize;
    // As many photos beside each other in each cell.
    let columns = (shape.columns as usize / across).max(1);
    let cell = columns as f64 * step;
    let gutters = (across - 1) as f64;
    let wide = across as f64 * cell / (1.0 - gutters * GUTTER);
    let (gutter, left) = (wide * GUTTER, -wide / 2.0);
    let name = shape.name.max(0.0) * wide;
    let title = name * (OUTER * OUTER).min(MOST);

    out.shape = Some(shape);
    out.blocks = vec![Block::default(); out.groups.len()];
    if out.groups.is_empty() {
        return;
    }
    let edges = vec![[left, 0.0, -left, 0.0]; out.groups.len()];
    let mut making = Making {
        out,
        step,
        name: if calendar.names { name } else { 0.0 },
        edges,
    };
    let mut cells = Vec::new();
    let mut y = 0.0;
    let pages: Vec<u32> = making.out.children(0).collect();
    for index in pages {
        let top = y;
        y += title;
        making.out.blocks[index as usize].name = [left, y, title];
        let key = making.out.groups[index as usize].key;
        let inside: Vec<u32> = making.out.children(index).collect();
        if key == NO_KEY {
            // Without a date, there is one cell as wide as all of them. It needs no name.
            let columns = ((wide / step + 1e-6) as usize).max(1);
            for child in inside {
                making.out.groups[child as usize].alone = true;
                y = making.flow(child, [left, y], columns, false);
            }
            making.edges[index as usize] = [left, top, -left, y];
            continue;
        }
        let center = |column: usize| left + column as f64 * (cell + gutter) + cell / 2.0;
        if calendar.period == Period::Month {
            cells.extend((0..across).map(|column| Cell {
                kind: CellKind::Weekday,
                key: column as i64,
                group: None,
                center: [center(column), y + name / 2.0],
                half: [cell / 2.0, name / 2.0],
                name,
            }));
            y += name;
        }
        let key_of = |child: &u32| making.out.groups[*child as usize].key;
        let present: Vec<(i64, u32)> = inside.iter().map(|child| (key_of(child), *child)).collect();
        let (before, keys) = page(calendar.period, key, present.iter().map(|(key, _)| *key));
        let mut place = 0;
        while place < before + keys.len() {
            // Up to the end of this row.
            let end = (place / across + 1) * across;
            let row = place.max(before)..end.min(before + keys.len());
            let first = cells.len();
            let least = if calendar.period == Period::Day {
                0.0
            } else {
                step.max(LEAST * cell)
            };
            let mut below = y + name + least;
            for place in row {
                let key = keys[place - before];
                let group = present.binary_search_by_key(&key, |(key, _)| *key).ok();
                let group = group.map(|at| present[at].1);
                let middle = center(place % across);
                if let Some(group) = group {
                    let at = [middle - cell / 2.0, y + name];
                    below = below.max(making.flow(group, at, columns, false));
                }
                cells.push(Cell {
                    kind: CellKind::Date,
                    key,
                    group,
                    center: [middle, y],
                    half: [cell / 2.0, 0.0],
                    name,
                });
            }
            for own in &mut cells[first..] {
                own.half[1] = (below - y) / 2.0;
                own.center[1] = (below + y) / 2.0;
                if let Some(group) = own.group {
                    let [x, w] = [own.center[0], own.half[0]];
                    making.edges[group as usize] = [x - w, y, x + w, below];
                    making.out.blocks[group as usize].name = [x - w, y + name, name];
                }
            }
            y = below + gutter;
            place = end;
        }
        making.edges[index as usize] = [left, top, -left, y];
    }
    let edges = std::mem::take(&mut making.edges);
    let middle = y / 2.0;
    for photo in &mut out.photos {
        photo.y = (photo.y as f64 - middle) as f32;
    }
    for cell in &mut cells {
        cell.center[1] -= middle;
    }
    out.cells = cells;
    for (index, [x, top, right, below]) in edges.into_iter().enumerate() {
        let below = if index == 0 { y } else { below };
        let group = &mut out.groups[index];
        let center = [(x + right) / 2.0, (top + below) / 2.0];
        (group.x, group.y) = (center[0], center[1] - middle);
        let block = &mut out.blocks[index];
        block.half = [(right - x) / 2.0, (below - top) / 2.0];
        group.radius = block.half[0].hypot(block.half[1]);
        block.name[0] -= center[0];
        block.name[1] -= center[1];
    }
}
