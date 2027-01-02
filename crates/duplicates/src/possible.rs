//! Finds pictures that may be the same, although something was done to one of them: it was
//! turned, mirrored, cropped a little, or made brighter. Such pairs are never certain, because
//! two shots can look like that as well. They get a confidence, and a person decides.
//!
//! 1. The fingerprint of each photo is looked up as it would be after such a change.
//! 2. [`compare`] lays one picture on the other, evens out the brightness, and looks at what is
//!    different then.
//! 3. [`confidence`] adds what the files say about themselves.

use crate::{Fingerprint, BANDS, MAX_NEIGHBORS};
use memories_codec::image::Image;
use memories_core::unturned;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

/// A part of a picture, in shares of its width and height.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

const WHOLE: Part = Part {
    x: 0.0,
    y: 0.0,
    w: 1.0,
    h: 1.0,
};

/// Most differing bits. More than between unchanged copies, because a turned or cropped
/// thumbnail is not exactly the thumbnail of the turned or cropped photo. Some pairs with more
/// than 9 have no band in common and are overlooked.
pub(crate) const MOST_BITS: u32 = 14;

/// Usual shapes that photos are cropped to.
const SHAPES: [f32; 6] = [1.0, 5.0 / 4.0, 4.0 / 3.0, 3.0 / 2.0, 16.0 / 9.0, 4.0 / 5.0];
/// What is left of each side after a little was cut off.
const TRIMMED: f32 = 0.92;

fn shape(image: &Image) -> f32 {
    image.width as f32 / image.height as f32
}

/// The largest part with this shape, of a picture with the shape `whole`, scaled about its
/// middle.
fn middle(whole: f32, wanted: f32, scale: f32) -> Part {
    let share = wanted / whole;
    let (w, h) = (share.min(1.0) * scale, (1.0 / share).min(1.0) * scale);
    let (x, y) = ((1.0 - w) / 2.0, (1.0 - h) / 2.0);
    Part { x, y, w, h }
}

/// Where a copy with this shape may come from.
fn parts(whole: f32, wanted: f32) -> Vec<Part> {
    let mut out = vec![middle(whole, wanted, 1.0)];
    let part = middle(whole, wanted, TRIMMED);
    // All corners, all edges and the middle.
    for y in [0.0, 0.5, 1.0].map(|share| share * (1.0 - part.h)) {
        out.extend([0.0, 0.5, 1.0].map(|share| Part {
            x: share * (1.0 - part.w),
            y,
            ..part
        }));
    }
    out
}

/// Mean colors of a grid of cells laid over a part of the picture.
fn cells(image: &Image, part: Part, columns: usize, rows: usize) -> Vec<[f32; 3]> {
    /// Points in each direction that stand for a cell.
    const POINTS: usize = 3;
    let (w, h) = (image.width as usize, image.height as usize);
    let places = |start: f32, length: f32, count: usize, pixels: usize| -> Vec<_> {
        let points = count * POINTS;
        let place = |i: usize| {
            let at = start + length * (i as f32 + 0.5) / points as f32;
            let at = (at * pixels as f32 - 0.5).clamp(0.0, (pixels - 1) as f32);
            let first = at as usize;
            (first, (first + 1).min(pixels - 1), at - first as f32)
        };
        (0..points).map(place).collect()
    };
    let across = places(part.x, part.w, columns, w);
    let down = places(part.y, part.h, rows, h);
    let mut out = vec![[0.0; 3]; columns * rows];
    for (j, &(top, bottom, v)) in down.iter().enumerate() {
        let (top, bottom) = (&image.rgb[top * w * 3..], &image.rgb[bottom * w * 3..]);
        for (i, &(left, right, u)) in across.iter().enumerate() {
            let cell = &mut out[j / POINTS * columns + i / POINTS];
            for (c, sum) in cell.iter_mut().enumerate() {
                let at = |row: &[u8], x: usize| row[x * 3 + c] as f32;
                let above = at(top, left) * (1.0 - u) + at(top, right) * u;
                let below = at(bottom, left) * (1.0 - u) + at(bottom, right) * u;
                *sum += above * (1.0 - v) + below * v;
            }
        }
    }
    let scale = 1.0 / (POINTS * POINTS) as f32;
    out.iter().map(|cell| cell.map(|sum| sum * scale)).collect()
}

/// The brightness of a picture, added up from the top left corner, so that the sum over any
/// part of it takes four look-ups.
pub struct Sums {
    width: usize,
    pub(crate) sums: Vec<f32>,
}

impl Sums {
    /// Of a thumbnail of 64 pixels.
    pub fn new(image: &Image) -> Self {
        let (width, height) = (image.width as usize, image.height as usize);
        let row = width + 1;
        let mut sums = vec![0.0; row * (height + 1)];
        for (y, line) in image.rgb.chunks_exact(width * 3).enumerate() {
            let mut sum = 0.0;
            for (x, pixel) in line.as_chunks::<3>().0.iter().enumerate() {
                sum += luminance(&pixel.map(f32::from));
                sums[(y + 1) * row + x + 1] = sums[y * row + x + 1] + sum;
            }
        }
        Self { width, sums }
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        let rows = self.sums.len() / (self.width + 1);
        (self.width as u32, rows as u32 - 1)
    }
}

/// Where the edges of cells lie in one direction: the pixel before each, and how far behind
/// it. Two for each cell.
type Edges = Vec<(u32, f32)>;

/// A grid of cells laid over a turned part of a picture.
#[derive(Debug)]
pub(crate) struct Grid {
    pub across: Edges,
    pub down: Edges,
    /// The part is turned by a quarter: a row of the grid is a column of the picture.
    pub swapped: bool,
    /// One divided by the size of a cell, for each column and for each row of the grid.
    pub columns: Vec<f32>,
    pub rows: Vec<f32>,
}

impl Grid {
    /// As [`Fingerprint::new`] lays it over a thumbnail of 32 pixels with this `shape`.
    fn new(
        (columns, rows): (usize, usize),
        size: (u32, u32),
        orientation: u16,
        part: Part,
        shape: f32,
    ) -> Self {
        let (width, height) = grid_for(shape, 32);
        // The same whole pixels as there: where each cell begins and ends.
        let ends = |count: usize, pixels: usize| -> Vec<f32> {
            let both = (0..count).flat_map(|i| {
                let from = i * pixels / count;
                let to = ((i + 1) * pixels).div_ceil(count).max(from + 1);
                [from, to]
            });
            both.map(|at| at as f32 / pixels as f32).collect()
        };
        let (x, y) = (ends(columns, width), ends(rows, height));
        let swapped = orientation >= 5;
        let edge = |at: f32, pixels: u32| {
            let at = (at * pixels as f32).clamp(0.0, pixels as f32);
            let before = (at as u32).min(pixels - 1);
            (before, at - before as f32)
        };
        // Each direction of the picture depends on one direction of the grid only.
        let (along_x, along_y) = if swapped { (&y, &x) } else { (&x, &y) };
        let place = |at: f32| unturned(orientation, [at, at]);
        let across = along_x.iter().map(|at| part.x + part.w * place(*at)[0]);
        let down = along_y.iter().map(|at| part.y + part.h * place(*at)[1]);
        let sizes = |ends: &[f32]| -> Vec<f32> {
            let cells = ends.as_chunks::<2>().0.iter();
            cells.map(|[from, to]| 1.0 / (to - from)).collect()
        };
        Self {
            across: across.map(|at| edge(at, size.0)).collect(),
            down: down.map(|at| edge(at, size.1)).collect(),
            swapped,
            columns: sizes(&x),
            rows: sizes(&y),
        }
    }

    /// The brightness of each cell, row by row.
    fn cells<const CELLS: usize>(&self, sums: &Sums) -> [f32; CELLS] {
        let mut out = [0.0; CELLS];
        let row = sums.width + 1;
        // All above and to the left of each corner, for the two edges of a line of cells.
        let mut corners = [[0.0f32; 18]; 2];
        for (j, edges) in self.down.as_chunks::<2>().0.iter().enumerate() {
            for (corners, (top, v)) in corners.iter_mut().zip(edges) {
                let above = &sums.sums[*top as usize * row..][..row];
                let below = &sums.sums[(*top as usize + 1) * row..][..row];
                for (corner, (left, u)) in corners.iter_mut().zip(&self.across) {
                    let left = *left as usize;
                    let above = above[left] * (1.0 - u) + above[left + 1] * u;
                    let below = below[left] * (1.0 - u) + below[left + 1] * u;
                    *corner = above * (1.0 - v) + below * v;
                }
            }
            for i in 0..self.across.len() / 2 {
                let (from, to) = (2 * i, 2 * i + 1);
                // Mirrored, a corner can be another one, which only changes the sign.
                let sum = corners[1][to] - corners[1][from] - corners[0][to] + corners[0][from];
                let (column, row) = if self.swapped { (j, i) } else { (i, j) };
                let scale = self.columns[column] * self.rows[row];
                out[row * self.columns.len() + column] = sum.abs() * scale;
            }
        }
        out
    }
}

/// The two grids of each change that is looked for, for thumbnails of one size.
pub(crate) type Changed = Vec<[Grid; 2]>;

fn changed(size: (u32, u32)) -> Changed {
    let whole = size.0 as f32 / size.1 as f32;
    let grids = |orientation: u16, part: Part, shape: f32| {
        [(9, 8), (8, 9)].map(|cells| Grid::new(cells, size, orientation, part, shape))
    };
    let turned = |orientation: u16| {
        let shape = if orientation >= 5 { 1.0 / whole } else { whole };
        grids(orientation, WHOLE, shape)
    };
    let mut out: Changed = (2..=8).map(turned).collect();
    let mut add = |part: Part| out.push(grids(1, part, whole * part.w / part.h));
    parts(whole, whole).into_iter().skip(1).for_each(&mut add);
    // The shape of a small thumbnail is not exact.
    let other = SHAPES.iter().filter(|s| (*s / whole).ln().abs() > 0.06);
    other.for_each(|shape| add(middle(whole, *shape, 1.0)));
    out
}

/// Makes the fingerprints that changed copies of a photo would have. Where to look in a
/// thumbnail depends on its size only, and is kept: most photos have one of a few sizes.
#[derive(Default)]
pub struct Changes(Mutex<HashMap<(u32, u32), Arc<Changed>>>);

impl Changes {
    pub(crate) fn of(&self, size: (u32, u32)) -> Arc<Changed> {
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        known
            .entry(size)
            .or_insert_with(|| Arc::new(changed(size)))
            .clone()
    }

    pub fn prints(&self, sums: &Sums) -> Vec<Fingerprint> {
        let of = |[across, down]: &[Grid; 2]| {
            Fingerprint::from_grids(&across.cells::<72>(sums), &down.cells::<72>(sums))
        };
        self.of(sums.size()).iter().map(of).collect()
    }
}

/// To look up fingerprints that are close to one.
pub struct Index<'a> {
    pub(crate) prints: &'a [Fingerprint],
    /// For each band, all of them ordered by it.
    pub(crate) bands: Vec<Band>,
}

pub(crate) struct Band {
    pub order: Vec<u32>,
    /// Half of each fingerprint, in the same order. Beside each other in memory they are
    /// compared many times faster, and nearly all others differ enough in one half.
    pub halves: Vec<u64>,
    /// Where each value of the band begins.
    pub starts: Vec<u32>,
}

impl<'a> Index<'a> {
    pub fn new(prints: &'a [Fingerprint]) -> Self {
        let bands = (0..BANDS).map(|band| {
            let of = |i: &u32| prints[*i as usize].band(band);
            let mut order: Vec<u32> = (0..prints.len() as u32).collect();
            order.sort_unstable_by_key(|i| (of(i), *i));
            let mut starts = vec![0u32; (1 << 16) + 1];
            order.iter().for_each(|i| starts[of(i) as usize + 1] += 1);
            for i in 1..starts.len() {
                starts[i] += starts[i - 1];
            }
            Band {
                halves: order
                    .iter()
                    .map(|i| half(band, prints[*i as usize]))
                    .collect(),
                order,
                starts,
            }
        });
        Self {
            prints,
            bands: bands.collect(),
        }
    }

    /// Adds the places of those that are close, some of them more than once.
    pub fn near(&self, print: Fingerprint, found: &mut Vec<u32>) {
        for (number, band) in self.bands.iter().enumerate() {
            let own = print.band(number) as usize;
            let (from, to) = (band.starts[own] as usize, band.starts[own + 1] as usize);
            let to = to.min(from + MAX_NEIGHBORS);
            let own = half(number, print);
            for (half, i) in band.halves[from..to].iter().zip(&band.order[from..to]) {
                if (half ^ own).count_ones() <= MOST_BITS {
                    let far = self.prints[*i as usize].0 ^ print.0;
                    if far.count_ones() <= MOST_BITS {
                        found.push(*i);
                    }
                }
            }
        }
    }
}

/// The half that a band is not in, because the band is the same anyway.
fn half(band: usize, print: Fingerprint) -> u64 {
    match band < BANDS / 2 {
        true => (print.0 >> 64) as u64,
        false => print.0 as u64,
    }
}

/// One picture laid on the other as well as possible.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Comparison {
    /// The second picture is the one that shows more. It lies under the first.
    pub swapped: bool,
    /// How the one that shows more is turned, as in EXIF.
    pub orientation: u16,
    /// What the other shows of it, after turning.
    pub part: Part,
    /// By how much the one that shows more has to be brighter, for each color: a factor, and
    /// what is added.
    light: [(f32, f32); 3],
    /// What is left of the differences, of 255: on average, and in the worst place.
    pub mean: f32,
    pub worst: f32,
    /// How much there is to see at all. A clear sky is like any other.
    pub contrast: f32,
}

fn luminance(cell: &[f32; 3]) -> f32 {
    0.299 * cell[0] + 0.587 * cell[1] + 0.114 * cell[2]
}

/// From -1 to 1. Brightness and contrast do not matter.
fn likeness(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len() as f32;
    let (x, y) = (a.iter().sum::<f32>() / n, b.iter().sum::<f32>() / n);
    let (mut both, mut own, mut other) = (0.0, 0.0, 0.0);
    for (a, b) in a.iter().zip(b) {
        both += (a - x) * (b - y);
        own += (a - x) * (a - x);
        other += (b - y) * (b - y);
    }
    both / (own * other).sqrt().max(1.0)
}

/// Columns and rows of about square cells, `longest` on the longer side.
fn grid_for(shape: f32, longest: usize) -> (usize, usize) {
    let short = |share: f32| ((longest as f32 * share).round() as usize).max(2);
    match shape >= 1.0 {
        true => (longest, short(1.0 / shape)),
        false => (short(shape), longest),
    }
}

/// How much smaller a copy may show the picture: less than half of it is another picture.
const LEAST: f32 = 0.5;

/// The brightness of a picture.
struct Gray {
    width: usize,
    height: usize,
    values: Vec<f32>,
}

impl Gray {
    /// With at most about this many pixels on the longer side, averaged from the picture.
    fn new(image: &Image, longest: u32) -> Self {
        let most = image.width.max(image.height);
        let step = most.div_ceil(longest).max(1) as usize;
        let (w, h) = (image.width as usize, image.height as usize);
        let (width, height) = ((w / step).max(1), (h / step).max(1));
        let (across, down) = (step.min(w), step.min(h));
        let mut values = vec![0.0; width * height];
        for (y, row) in values.chunks_mut(width).enumerate() {
            for line in 0..down {
                let start = (y * step + line) * w * 3;
                let line = &image.rgb[start..start + width * across * 3];
                for (value, pixels) in row.iter_mut().zip(line.chunks_exact(across * 3)) {
                    let pixels = pixels.as_chunks::<3>().0.iter();
                    *value += pixels.map(|p| luminance(&p.map(f32::from))).sum::<f32>();
                }
            }
            row.iter_mut().for_each(|v| *v /= (across * down) as f32);
        }
        Self {
            width,
            height,
            values,
        }
    }

    fn turned(&self, orientation: u16) -> Self {
        let (width, height) = match orientation >= 5 {
            true => (self.height, self.width),
            false => (self.width, self.height),
        };
        let mut values = Vec::with_capacity(self.values.len());
        for y in 0..height {
            for x in 0..width {
                let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
                let at = [x / width as f32, y / height as f32];
                let [x, y] = unturned(orientation, at);
                let x = ((x * self.width as f32) as usize).min(self.width - 1);
                let y = ((y * self.height as f32) as usize).min(self.height - 1);
                values.push(self.values[y * self.width + x]);
            }
        }
        Self {
            width,
            height,
            values,
        }
    }

    /// The brightness at points in the middle of the cells of a grid over a part.
    fn points(&self, part: Part, columns: usize, rows: usize, out: &mut Vec<f32>) {
        let place = |start: f32, length: f32, i: usize, count: usize, pixels: usize| {
            let at = start + length * (i as f32 + 0.5) / count as f32;
            let at = (at * pixels as f32 - 0.5).clamp(0.0, (pixels - 1) as f32);
            let first = at as usize;
            (first, (first + 1).min(pixels - 1), at - first as f32)
        };
        out.clear();
        for row in 0..rows {
            let (top, bottom, v) = place(part.y, part.h, row, rows, self.height);
            let above = &self.values[top * self.width..][..self.width];
            let below = &self.values[bottom * self.width..][..self.width];
            out.extend((0..columns).map(|column| {
                let (left, right, u) = place(part.x, part.w, column, columns, self.width);
                let a = above[left] + (above[right] - above[left]) * u;
                let b = below[left] + (below[right] - below[left]) * u;
                a + (b - a) * v
            }));
        }
    }
}

/// How much a part of one picture is like all of another one.
struct Rating<'a> {
    whole: &'a Gray,
    goal: Vec<f32>,
    columns: usize,
    rows: usize,
    now: Vec<f32>,
}

impl<'a> Rating<'a> {
    fn new(whole: &'a Gray, other: &Gray, shape: f32, longest: usize) -> Self {
        let (columns, rows) = grid_for(shape, longest);
        let mut goal = Vec::with_capacity(columns * rows);
        other.points(WHOLE, columns, rows, &mut goal);
        Self {
            whole,
            goal,
            columns,
            rows,
            now: Vec::with_capacity(columns * rows),
        }
    }

    fn of(&mut self, part: Part) -> f32 {
        let mut now = std::mem::take(&mut self.now);
        self.whole.points(part, self.columns, self.rows, &mut now);
        let like = likeness(&now, &self.goal);
        self.now = now;
        like
    }
}

/// Brightness at two sizes, for finding the place.
struct Sizes([Gray; 2]);

impl Sizes {
    fn new(image: &Image) -> Self {
        Self([32, 128].map(|longest| Gray::new(image, longest)))
    }
}

/// Where `other` is in `whole`, and how much it is like that part. `of` and `wanted` are their
/// shapes.
fn place(whole: &Sizes, other: &Sizes, of: f32, wanted: f32) -> (Part, f32) {
    let mut rating = Rating::new(&whole.0[0], &other.0[0], wanted, 16);
    let mut best: Option<(Part, f32)> = None;
    for part in parts(of, wanted) {
        let like = rating.of(part);
        // An untouched copy keeps its place if nothing is clearly better.
        if best.is_none_or(|best| like > best.1 + 0.002) {
            best = Some((part, like));
        }
    }
    let (mut part, mut like) = best.expect("there are parts");
    let largest = middle(of, wanted, 1.0);
    for (size, longest, steps) in [
        (0, 16, &[0.05, 0.025, 0.0125][..]),
        (1, 64, &[0.0125, 0.006, 0.003, 0.0015, 0.0008][..]),
    ] {
        let mut rating = Rating::new(&whole.0[size], &other.0[size], wanted, longest);
        like = rating.of(part);
        for step in steps {
            // Each round can only get better, and there are not many.
            for _ in 0..12 {
                let moved = |x: f32, y: f32, scale: f32| {
                    let size = (part.w / largest.w + scale).clamp(LEAST.sqrt(), 1.0);
                    let (w, h) = (largest.w * size, largest.h * size);
                    let (x, y) = (
                        part.x + (part.w - w) / 2.0 + x,
                        part.y + (part.h - h) / 2.0 + y,
                    );
                    let (x, y) = (x.clamp(0.0, 1.0 - w), y.clamp(0.0, 1.0 - h));
                    Part { x, y, w, h }
                };
                let next = [
                    moved(*step, 0.0, 0.0),
                    moved(-step, 0.0, 0.0),
                    moved(0.0, *step, 0.0),
                    moved(0.0, -step, 0.0),
                    moved(0.0, 0.0, *step),
                    moved(0.0, 0.0, -step),
                ];
                let next = next.into_iter().filter(|next| *next != part);
                let next = next.map(|part| (part, rating.of(part)));
                let Some(best) = next.max_by(|a, b| a.1.total_cmp(&b.1)) else {
                    break;
                };
                if best.1 <= like + 1e-5 {
                    break;
                }
                (part, like) = best;
            }
        }
    }
    (part, like)
}

/// How to make `below` most like `above`, for each color. What is only in one of them does
/// not count, or it would change all the rest.
fn light(below: &[[f32; 3]], above: &[[f32; 3]]) -> [(f32, f32); 3] {
    let fit = |a: &[[f32; 3]], b: &[[f32; 3]]| [0, 1, 2].map(|color| fitted(a, b, color));
    let mut light = fit(below, above);
    for _ in 0..3 {
        let left = |a: &[f32; 3], b: &[f32; 3]| -> f32 {
            (0..3).map(|c| left_over(a[c], b[c], light[c])).sum()
        };
        let all: Vec<f32> = below.iter().zip(above).map(|(a, b)| left(a, b)).collect();
        let mut order = all.clone();
        let middle = order.len() / 2;
        let (_, middle, _) = order.select_nth_unstable_by(middle, f32::total_cmp);
        let most = *middle * 2.5 + 3.0;
        let pairs = below.iter().zip(above).zip(&all);
        let alike = pairs
            .filter(|(_, left)| **left <= most)
            .map(|((a, b), _)| (*a, *b));
        let (a, b): (Vec<_>, Vec<_>) = alike.unzip();
        light = fit(&a, &b);
    }
    light
}

/// The factor and what is added that make `a` most like `b`.
fn fitted(a: &[[f32; 3]], b: &[[f32; 3]], color: usize) -> (f32, f32) {
    let n = a.len() as f32;
    let mean = |cells: &[[f32; 3]]| cells.iter().map(|cell| cell[color]).sum::<f32>() / n;
    let (x, y) = (mean(a), mean(b));
    let (mut both, mut own) = (0.0, 0.0);
    for (a, b) in a.iter().zip(b) {
        both += (a[color] - x) * (b[color] - y);
        own += (a[color] - x) * (a[color] - x);
    }
    // Without contrast, there is nothing to tell the factor by.
    let factor = if own > n {
        (both / own).clamp(0.4, 2.5)
    } else {
        1.0
    };
    (factor, y - factor * x)
}

/// Lays two thumbnails of up to 256 pixels or so on each other.
pub fn compare(a: &Image, b: &Image) -> Comparison {
    let sizes = [Sizes::new(a), Sizes::new(b)];
    let shapes = [shape(a), shape(b)];
    // Which of them shows more is only clear once each was laid on the other.
    let mut placed: Option<(f32, bool, u16, Part)> = None;
    for swapped in [false, true] {
        let (whole, other) = (swapped as usize, !swapped as usize);
        let wanted = shapes[other];
        let mut best: Option<(f32, u16)> = None;
        for orientation in 1..=8 {
            let turned = sizes[whole].0[0].turned(orientation);
            let own = match orientation >= 5 {
                true => 1.0 / shapes[whole],
                false => shapes[whole],
            };
            let mut rating = Rating::new(&turned, &sizes[other].0[0], wanted, 12);
            for part in parts(own, wanted) {
                if part.w * part.h < LEAST * 0.8 {
                    continue;
                }
                let like = rating.of(part);
                // The simplest explanation wins if others are hardly better.
                if best.is_none_or(|(least, _)| like > least + 0.002) {
                    best = Some((like, orientation));
                }
            }
        }
        let Some((like, orientation)) = best else {
            continue;
        };
        // Nothing will make these the same, and most pairs are like that.
        if like < 0.5 {
            continue;
        }
        let own = match orientation >= 5 {
            true => 1.0 / shapes[whole],
            false => shapes[whole],
        };
        let turned = Sizes([0, 1].map(|i| sizes[whole].0[i].turned(orientation)));
        let (part, like) = place(&turned, &sizes[other], own, wanted);
        if placed.is_none_or(|(least, ..)| like > least + 0.0005) {
            placed = Some((like, swapped, orientation, part));
        }
        // All of it fits as it is, so there is nothing more in the other one.
        if like > 0.995 && part.w * part.h > 0.98 {
            break;
        }
    }
    let largest = middle(shapes[0], shapes[1], 1.0);
    let (_, swapped, orientation, part) = placed.unwrap_or((0.0, false, 1, largest));
    let (whole, other) = if swapped { (b, a) } else { (a, b) };
    let whole = whole.clone().oriented(orientation);
    // As fine as `difference`, but not finer than what there is to compare.
    let longest = other.width.max(other.height).div_ceil(4).max(8) as usize;
    let (columns, rows) = grid_for(shape(other), longest);
    let below = cells(&whole, part, columns, rows);
    let above = cells(other, WHOLE, columns, rows);
    let light = light(&below, &above);
    let (mut total, mut worst) = (0.0, 0f32);
    for (below, above) in below.iter().zip(&above) {
        let left: f32 = (0..3)
            .map(|c| left_over(below[c], above[c], light[c]))
            .sum();
        total += left / 3.0;
        worst = worst.max(left / 3.0);
    }
    let count = above.len() as f32;
    let mean = above.iter().map(luminance).sum::<f32>() / count;
    let square = |cell| (luminance(cell) - mean).powi(2);
    Comparison {
        swapped,
        orientation,
        part,
        light,
        mean: total / count,
        worst,
        contrast: (above.iter().map(square).sum::<f32>() / count).sqrt(),
    }
}

/// Like `below` made brighter, against `above`.
fn left_over(below: f32, above: f32, (factor, more): (f32, f32)) -> f32 {
    ((below * factor + more).clamp(0.0, 255.0) - above).abs()
}

impl Comparison {
    pub fn is_cropped(&self) -> bool {
        self.part.w.min(self.part.h) < 0.985
    }

    /// Brighter, darker, or in other colors.
    pub fn is_adjusted(&self) -> bool {
        let far = |&(factor, more): &(f32, f32)| {
            // At the dark and at the bright end.
            [40.0, 215.0]
                .iter()
                .any(|light| (light * factor + more - light).abs() > 6.0)
        };
        self.light.iter().any(far)
    }

    /// What is different, as a negative: white where the pictures are the same. As large as
    /// the one that shows less.
    pub fn negative(&self, a: &Image, b: &Image) -> Image {
        /// Small differences could not be seen otherwise.
        const STRONGER: f32 = 4.0;
        let (whole, other) = if self.swapped { (b, a) } else { (a, b) };
        let whole = whole.clone().oriented(self.orientation);
        let (columns, rows) = (other.width as usize, other.height as usize);
        let below = cells(&whole, self.part, columns, rows);
        let mut out = Image::new(other.width, other.height);
        let pixels = out.rgb.as_chunks_mut::<3>().0.iter_mut();
        let above = other.rgb.as_chunks::<3>().0;
        for ((pixel, above), below) in pixels.zip(above).zip(&below) {
            for c in 0..3 {
                let left = left_over(below[c], above[c] as f32, self.light[c]);
                // Noise of compression is in every copy.
                pixel[c] = (255.0 - (left - 2.0).max(0.0) * STRONGER).max(0.0) as u8;
            }
        }
        out
    }
}

/// What the files of two pictures say about themselves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Evidence {
    pub time: Time,
    /// One has the name of the other, perhaps with something added.
    pub same_name: bool,
    /// Both look like files that the same camera wrote one after the other.
    pub two_shots: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Time {
    /// At least one does not say it.
    #[default]
    Unknown,
    Same,
    /// The clock was set to another time zone in between.
    OtherZone,
    Different,
}

/// Below this, a pair is not worth the time of the user.
pub const LEAST_CONFIDENCE: u8 = 25;

/// How likely two pictures are the same, in percent. Never 100: only the user knows.
pub fn confidence(seen: &Comparison, evidence: Evidence) -> u8 {
    // As a logarithm of odds, so that independent hints add up. In the tests, copies leave less
    // than 4 and 20, and something that moved leaves 60 or more in the worst place.
    let mut odds = 4.0;
    odds -= (seen.mean - 1.5).max(0.0) * 0.7;
    odds -= (seen.worst - 18.0).max(0.0) * 0.08;
    odds -= (24.0 - seen.contrast).max(0.0) * 0.2;
    odds -= seen.is_cropped() as u8 as f32 * 0.5;
    odds += match evidence.time {
        Time::Unknown => 0.0,
        Time::Same => 1.0,
        Time::OtherZone => -0.3,
        Time::Different => -1.0,
    };
    odds += evidence.same_name as u8 as f32;
    odds -= evidence.two_shots as u8 as f32 * 5.5;
    let share = 1.0 / (1.0 + (-odds).exp());
    ((share * 100.0).round() as u8).clamp(1, 99)
}

/// Whether one name is the other with something added, such as `IMG_1234` and
/// `IMG_1234-edited (2)`. Both without extension. Names without any number say nothing.
pub fn same_name(a: &str, b: &str) -> bool {
    let (short, long) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    let digits = short.bytes().filter(u8::is_ascii_digit).count();
    let start = long.get(..short.len());
    let rest = long.get(short.len()..).unwrap_or_default();
    let goes_on = rest.bytes().next().is_some_and(|b| b.is_ascii_digit());
    digits >= 3 && !goes_on && start.is_some_and(|start| start.eq_ignore_ascii_case(short))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_files_add_to_the_confidence() {
        let seen = Comparison {
            swapped: false,
            orientation: 1,
            part: WHOLE,
            light: [(1.0, 0.0); 3],
            mean: 2.0,
            worst: 20.0,
            contrast: 50.0,
        };
        let of = |time, same_name, two_shots| {
            let evidence = Evidence {
                time,
                same_name,
                two_shots,
            };
            confidence(&seen, evidence)
        };
        assert!(of(Time::Same, true, false) > 97);
        assert!(of(Time::Different, false, false) < of(Time::Unknown, false, false));
        // However alike they are.
        assert!((LEAST_CONFIDENCE..50).contains(&of(Time::Same, false, true)));
        let flat = Comparison {
            contrast: 2.0,
            ..seen
        };
        assert!(confidence(&flat, Evidence::default()) < 45);
    }
}
