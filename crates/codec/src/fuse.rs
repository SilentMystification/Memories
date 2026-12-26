//! Merges photos of the same scene with different exposures into one that is well exposed
//! everywhere (exposure fusion, after Mertens and others).
//!
//! 1. Every photo is laid on the one in the middle, because a camera in the hand moves.
//! 2. What moved between the photos is only taken from the one in the middle.
//! 3. In small versions, each place takes most from the photo that shows it best, at all sizes
//!    of structures at once, so that no edges appear between the photos.
//! 4. Fine structures of the whole photos are added in the same shares.

use crate::image::Image;
use crate::jpeg::cpu::Split;

/// Why there is no result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// Too few of them, or in different sizes.
    Sizes,
    /// They cannot be laid on each other.
    OtherScene,
}

/// Pixels of the photos for one pixel of the small versions.
const SHRINK: usize = 8;

/// From a place in the photo in the middle to the one in another photo, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Way([f32; 6]);

impl Way {
    const NONE: Self = Self([1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);

    fn at(&self, x: f32, y: f32) -> [f32; 2] {
        let [a, b, c, d, e, f] = self.0;
        [a * x + b * y + c, d * x + e * y + f]
    }

    /// For photos that are larger by this factor.
    fn scaled(mut self, by: f32) -> Self {
        self.0[2] *= by;
        self.0[5] *= by;
        self
    }
}

/// The brightness of a photo, or something similar, as one number for each pixel.
#[derive(Clone)]
struct Plane {
    width: usize,
    height: usize,
    values: Vec<u8>,
}

impl Plane {
    fn of(image: &Image) -> Self {
        let pixels = image.rgb.as_chunks::<3>().0.iter();
        let gray =
            |[r, g, b]: &[u8; 3]| ((*r as u32 * 77 + *g as u32 * 150 + *b as u32 * 29) >> 8) as u8;
        Self {
            width: image.width as usize,
            height: image.height as usize,
            values: pixels.map(gray).collect(),
        }
    }

    fn half(&self) -> Self {
        let (width, height) = (self.width / 2, self.height / 2);
        let mut values = Vec::with_capacity(width * height);
        for y in 0..height {
            let row = &self.values[2 * y * self.width..][..2 * self.width];
            let (above, below) = row.split_at(self.width);
            values.extend((0..width).map(|x| {
                let sum = [
                    above[2 * x],
                    above[2 * x + 1],
                    below[2 * x],
                    below[2 * x + 1],
                ];
                (sum.iter().map(|v| *v as u32).sum::<u32>() / 4) as u8
            }));
        }
        Self {
            width,
            height,
            values,
        }
    }

    /// Each value becomes its rank among all, so that the exposure does not matter any more.
    fn ranked(mut self) -> Self {
        let mut counts = [0usize; 256];
        self.values.iter().for_each(|v| counts[*v as usize] += 1);
        let mut below = 0;
        let all = self.values.len().max(1);
        let ranks = counts.map(|count| {
            let middle = below + count / 2;
            below += count;
            (middle * 255 / all) as u8
        });
        self.values.iter_mut().for_each(|v| *v = ranks[*v as usize]);
        self
    }

    fn row(&self, x: usize, y: usize, count: usize) -> &[u8] {
        &self.values[y * self.width + x..][..count]
    }
}

/// How alike two square parts are, from -1 to 1. `None` if there is nothing to see in one.
fn alike(
    a: &Plane,
    [ax, ay]: [usize; 2],
    b: &Plane,
    [bx, by]: [usize; 2],
    side: usize,
) -> Option<f32> {
    let (mut x, mut y, mut xx, mut yy, mut xy) = (0u32, 0u32, 0u64, 0u64, 0u64);
    for row in 0..side {
        let pairs = a
            .row(ax, ay + row, side)
            .iter()
            .zip(b.row(bx, by + row, side));
        for (p, q) in pairs {
            let (p, q) = (*p as u32, *q as u32);
            x += p;
            y += q;
            xx += (p * p) as u64;
            yy += (q * q) as u64;
            xy += (p * q) as u64;
        }
    }
    let n = (side * side) as f64;
    let (x, y) = (x as f64, y as f64);
    let (vx, vy) = (xx as f64 - x * x / n, yy as f64 - y * y / n);
    // Noise alone says nothing.
    let least = 9.0 * n;
    (vx > least && vy > least).then(|| ((xy as f64 - x * y / n) / (vx * vy).sqrt()) as f32)
}

/// Where the parts of one plane are in another: pairs of places.
type Pairs = Vec<([f32; 2], [f32; 2])>;

const PART: usize = 32;

/// Looks for parts of `a` in `b`, up to `reach` pixels from where `way` says.
fn find_parts(a: &Plane, b: &Plane, way: Way, reach: usize, run: Split) -> Pairs {
    const COLUMNS: usize = 14;
    const ROWS: usize = 10;
    if a.width < 2 * PART || a.height < 2 * PART {
        return Vec::new();
    }
    let found = std::sync::Mutex::new(Vec::new());
    run(ROWS, &|row| {
        let mut own = Vec::new();
        for column in 0..COLUMNS {
            let x = column * (a.width - PART) / (COLUMNS - 1);
            let y = row * (a.height - PART) / (ROWS - 1);
            let half = PART as f32 / 2.0;
            let [cx, cy] = way.at(x as f32 + half, y as f32 + half);
            let (sx, sy) = ((cx - half).round() as i64, (cy - half).round() as i64);
            let score = |dx: i64, dy: i64| {
                let (bx, by) = (sx + dx, sy + dy);
                let right = b.width as i64 - PART as i64;
                let bottom = b.height as i64 - PART as i64;
                let inside = (0..=right).contains(&bx) && (0..=bottom).contains(&by);
                let score = || alike(a, [x, y], b, [bx as usize, by as usize], PART);
                inside.then(score).flatten()
            };
            let reach = reach as i64;
            let mut best: Option<(f32, i64, i64)> = None;
            for dy in -reach..=reach {
                for dx in -reach..=reach {
                    if let Some(score) = score(dx, dy) {
                        if best.is_none_or(|best| score > best.0) {
                            best = Some((score, dx, dy));
                        }
                    }
                }
            }
            let Some((top, dx, dy)) = best.filter(|best| best.0 > 0.6) else {
                continue;
            };
            // Between the pixels, where a curve through the neighbors has its top.
            let between = |before: Option<f32>, after: Option<f32>| {
                let (Some(before), Some(after)) = (before, after) else {
                    return 0.0;
                };
                let bend = before + after - 2.0 * top;
                if bend < -1e-6 {
                    ((before - after) / (2.0 * bend)).clamp(-0.5, 0.5)
                } else {
                    0.0
                }
            };
            let fx = between(score(dx - 1, dy), score(dx + 1, dy));
            let fy = between(score(dx, dy - 1), score(dx, dy + 1));
            let to = [(sx + dx) as f32 + half + fx, (sy + dy) as f32 + half + fy];
            own.push(([x as f32 + half, y as f32 + half], to));
        }
        found.lock().unwrap_or_else(|e| e.into_inner()).extend(own);
    });
    let mut found = found.into_inner().unwrap_or_else(|e| e.into_inner());
    // In the same order each time, or sums would differ a little.
    found.sort_by(|a, b| a.0[1].total_cmp(&b.0[1]).then(a.0[0].total_cmp(&b.0[0])));
    found
}

/// The way that most pairs agree on. `near` is how far from it a pair may be, in pixels.
fn agreed(pairs: &Pairs, size: [f32; 2], near: f32) -> Option<Way> {
    const FEWEST: usize = 8;
    if pairs.len() < FEWEST {
        return None;
    }
    let median = |mut all: Vec<f32>| {
        let middle = all.len() / 2;
        *all.select_nth_unstable_by(middle, f32::total_cmp).1
    };
    let moved = |c: usize| median(pairs.iter().map(|(a, b)| b[c] - a[c]).collect());
    // Around the middle of the photo, where numbers stay small.
    let [mx, my] = size.map(|side| side / 2.0);
    let unit = mx.max(my);
    let (dx, dy) = (moved(0), moved(1));
    // For each side: how it changes to the right, downwards, and in the middle.
    let mut fit = [[0.0, 0.0, dx as f64], [0.0, 0.0, dy as f64]];
    let place = |a: &[f32; 2]| [(a[0] - mx) / unit, (a[1] - my) / unit].map(f64::from);
    let error = |fit: &[[f64; 3]; 2], (a, b): &([f32; 2], [f32; 2])| {
        let [x, y] = place(a);
        let off = |c: usize| fit[c][0] * x + fit[c][1] * y + fit[c][2] - (b[c] - a[c]) as f64;
        off(0).hypot(off(1))
    };
    let errors = |fit: &[[f64; 3]; 2]| -> Vec<f32> {
        pairs.iter().map(|pair| error(fit, pair) as f32).collect()
    };
    for _ in 0..30 {
        // Those that are far away count less and less.
        let usual = median(errors(&fit)).max(near / 3.0) as f64;
        let mut sums = [[0.0f64; 3]; 3];
        let mut goals = [[0.0f64; 3]; 2];
        for pair in pairs {
            let weight = 1.0 / (1.0 + (error(&fit, pair) / usual).powi(2)).powi(2);
            let [x, y] = place(&pair.0);
            let row = [x, y, 1.0];
            for i in 0..3 {
                for j in 0..3 {
                    sums[i][j] += weight * row[i] * row[j];
                }
                for (c, goal) in goals.iter_mut().enumerate() {
                    goal[i] += weight * row[i] * (pair.1[c] - pair.0[c]) as f64;
                }
            }
        }
        // A little resistance keeps it stable if all parts are in one corner.
        sums[0][0] += 0.05;
        sums[1][1] += 0.05;
        fit = [solve(sums, goals[0])?, solve(sums, goals[1])?];
    }
    let close = errors(&fit).iter().filter(|e| **e <= near).count();
    // A camera in the hand hardly turns between two shots.
    let usual = fit
        .iter()
        .all(|f| f[0].abs().max(f[1].abs()) < 0.08 * unit as f64);
    if close < FEWEST || close * 3 < pairs.len() || !usual {
        return None;
    }
    let row = |c: usize| {
        let [x, y, middle] = fit[c].map(|v| v as f32);
        let (x, y) = (x / unit, y / unit);
        [x, y, middle - x * mx - y * my]
    };
    let ([a, b, c], [d, e, f]) = (row(0), row(1));
    Some(Way([1.0 + a, b, c, d, 1.0 + e, f]))
}

/// Three equations with three unknown numbers.
fn solve(m: [[f64; 3]; 3], v: [f64; 3]) -> Option<[f64; 3]> {
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let dot = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let whole = dot(m[0], cross(m[1], m[2]));
    if whole.abs() < 1e-12 {
        return None;
    }
    let column = |i: usize| m.map(|row| row[i]);
    let columns = [column(0), column(1), column(2)];
    Some([
        dot(v, cross(columns[1], columns[2])) / whole,
        dot(columns[0], cross(v, columns[2])) / whole,
        dot(columns[0], cross(columns[1], v)) / whole,
    ])
}

/// The whole and its halves, up to the first one that is not longer than this.
fn halves(plane: Plane, longest: usize) -> Vec<Plane> {
    let mut out = vec![plane];
    while let Some(last) = out.last().filter(|p| p.width.max(p.height) > longest) {
        let half = last.half();
        out.push(half);
    }
    out
}

/// By how much `b` is moved against `a`, as a whole.
fn shift(a: &Plane, b: &Plane) -> [i64; 2] {
    let (w, h) = (a.width as i64, a.height as i64);
    let reach = w.max(h) / 8;
    let mut best = (f32::MAX, [0, 0]);
    for dy in -reach..=reach {
        for dx in -reach..=reach {
            let (left, right) = (0.max(-dx), w.min(w - dx));
            let (top, bottom) = (0.max(-dy), h.min(h - dy));
            if right - left < w / 2 || bottom - top < h / 2 {
                continue;
            }
            let count = (right - left) as usize;
            let mut sum = 0u64;
            for y in top..bottom {
                let own = a.row(left as usize, y as usize, count);
                let other = b.row((left + dx) as usize, (y + dy) as usize, count);
                let row = own.iter().zip(other).map(|(a, b)| a.abs_diff(*b) as u32);
                sum += row.sum::<u32>() as u64;
            }
            let mean = sum as f32 / (count as i64 * (bottom - top)) as f32;
            // Less is more likely.
            let score = mean + 0.01 * (dx.abs() + dy.abs()) as f32;
            if score < best.0 {
                best = (score, [dx, dy]);
            }
        }
    }
    best.1
}

/// How `b` lies on `a`, both as made by [`halves`].
fn align(a: &[Plane], b: &[Plane], run: Split) -> Option<Way> {
    let last = a.len() - 1;
    let [dx, dy] = shift(&a[last], &b[last]);
    let mut way = Way([1.0, 0.0, dx as f32, 0.0, 1.0, dy as f32]);
    let mut known = false;
    for level in (0..=last).rev() {
        if level != last {
            way = way.scaled(2.0);
        }
        // What was found in the smaller one can be wrong by a pixel or two there.
        let reach = if known { 3 } else { 6 };
        let pairs = find_parts(&a[level], &b[level], way, reach, run);
        let size = [a[level].width as f32, a[level].height as f32];
        if let Some(better) = agreed(&pairs, size, 1.5) {
            (way, known) = (better, true);
        } else if known {
            // Noise can hide everything in the largest one.
            continue;
        }
    }
    known.then_some(way)
}

/// Colors at a place between the pixels, with a sharp curve through sixteen of them. Outside,
/// the edge goes on.
fn sample(image: &Image, x: f32, y: f32) -> [f32; 3] {
    let (w, h) = (image.width as i64, image.height as i64);
    let (fx, fy) = (x.floor(), y.floor());
    let (tx, ty) = (x - fx, y - fy);
    let weights = |t: f32| {
        let (t2, t3) = (t * t, t * t * t);
        [
            -0.5 * t + t2 - 0.5 * t3,
            1.0 - 2.5 * t2 + 1.5 * t3,
            0.5 * t + 2.0 * t2 - 1.5 * t3,
            -0.5 * t2 + 0.5 * t3,
        ]
    };
    let (wx, wy) = (weights(tx), weights(ty));
    let (fx, fy) = (fx as i64, fy as i64);
    let mut out = [0.0; 3];
    for (j, wy) in wy.iter().enumerate() {
        let row = (fy + j as i64 - 1).clamp(0, h - 1) * w;
        for (i, wx) in wx.iter().enumerate() {
            let at = (row + (fx + i as i64 - 1).clamp(0, w - 1)) as usize * 3;
            for (out, value) in out.iter_mut().zip(&image.rgb[at..at + 3]) {
                *out += wx * wy * *value as f32;
            }
        }
    }
    out
}

/// One row of a photo as it lies on the one in the middle.
fn row_of(image: &Image, way: Way, y: usize, out: &mut [[f32; 3]]) {
    if way == Way::NONE {
        let row = &image.rgb[y * image.width as usize * 3..][..out.len() * 3];
        for (out, pixel) in out.iter_mut().zip(row.as_chunks::<3>().0) {
            *out = pixel.map(f32::from);
        }
        return;
    }
    for (x, out) in out.iter_mut().enumerate() {
        // Middles of pixels are at halves.
        let [px, py] = way.at(x as f32 + 0.5, y as f32 + 0.5);
        *out = sample(image, px - 0.5, py - 0.5);
    }
}

/// Numbers in rows, for colors or for shares.
#[derive(Clone)]
struct Grid<T> {
    width: usize,
    height: usize,
    cells: Vec<T>,
}

type Colors = Grid<[f32; 3]>;

/// Runs a function for each row, and collects them.
fn rows<T: Copy + Default + Send>(
    width: usize,
    height: usize,
    run: Split,
    make: impl Fn(usize, &mut [T]) + Sync,
) -> Grid<T> {
    let mut cells = vec![T::default(); width * height];
    if width > 0 {
        let rows: Vec<_> = cells.chunks_mut(width).map(std::sync::Mutex::new).collect();
        run(height, &|y| {
            make(y, &mut rows[y].lock().unwrap_or_else(|e| e.into_inner()))
        });
    }
    Grid {
        width,
        height,
        cells,
    }
}

/// A photo as it lies on the one in the middle, much smaller.
fn small(image: &Image, way: Way, run: Split) -> Colors {
    let (w, h) = (image.width as usize, image.height as usize);
    let (width, height) = (w.div_ceil(SHRINK), h.div_ceil(SHRINK));
    rows(width, height, run, |row, out: &mut [[f32; 3]]| {
        let mut line = vec![[0.0; 3]; w];
        let lines = row * SHRINK..((row + 1) * SHRINK).min(h);
        let count = lines.len();
        for y in lines {
            row_of(image, way, y, &mut line);
            for (cell, pixels) in out.iter_mut().zip(line.chunks(SHRINK)) {
                let share = 1.0 / (count * pixels.len()) as f32;
                for pixel in pixels {
                    (0..3).for_each(|c| cell[c] += pixel[c] * share);
                }
            }
        }
    })
}

/// A value between the cells, for a place in cells from their middles.
fn between<const N: usize>(
    grid: &Grid<[f32; N]>,
    (x0, x1, tx): (usize, usize, f32),
    (y0, y1, ty): (usize, usize, f32),
) -> [f32; N] {
    let at = |x: usize, y: usize| &grid.cells[y * grid.width + x];
    let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
    std::array::from_fn(|i| {
        let above = a[i] + (b[i] - a[i]) * tx;
        let below = c[i] + (d[i] - c[i]) * tx;
        above + (below - above) * ty
    })
}

/// The two cells around a pixel of something `times` as large, and the share of the second.
fn around(pixel: usize, times: usize, count: usize) -> (usize, usize, f32) {
    let at = ((pixel as f32 + 0.5) / times as f32 - 0.5).clamp(0.0, (count - 1) as f32);
    let first = at as usize;
    (first, (first + 1).min(count - 1), at - first as f32)
}

/// Half as large, with a soft filter.
fn reduced<const N: usize>(grid: &Grid<[f32; N]>) -> Grid<[f32; N]>
where
    [f32; N]: Default,
{
    const SOFT: [f32; 5] = [0.0625, 0.25, 0.375, 0.25, 0.0625];
    let (width, height) = (grid.width.div_ceil(2), grid.height.div_ceil(2));
    let near = |at: usize, i: usize, count: usize| (2 * at + i).saturating_sub(2).min(count - 1);
    let mut cells = Vec::with_capacity(width * height);
    for y in 0..height {
        for x in 0..width {
            let mut sum = [0.0; N];
            for (j, down) in SOFT.iter().enumerate() {
                let row = near(y, j, grid.height) * grid.width;
                for (i, across) in SOFT.iter().enumerate() {
                    let cell = &grid.cells[row + near(x, i, grid.width)];
                    (0..N).for_each(|c| sum[c] += cell[c] * down * across);
                }
            }
            cells.push(sum);
        }
    }
    Grid {
        width,
        height,
        cells,
    }
}

/// Back to a size, smoothly. Cells of [`reduced`] sit on every second one.
fn enlarged<const N: usize>(grid: &Grid<[f32; N]>, width: usize, height: usize) -> Grid<[f32; N]> {
    let place = |at: usize, count: usize| {
        let first = (at / 2).min(count - 1);
        (first, (first + 1).min(count - 1), (at % 2) as f32 * 0.5)
    };
    let mut cells = Vec::with_capacity(width * height);
    for y in 0..height {
        let down = place(y, grid.height);
        cells.extend((0..width).map(|x| between(grid, place(x, grid.width), down)));
    }
    Grid {
        width,
        height,
        cells,
    }
}

fn gray([r, g, b]: [f32; 3]) -> f32 {
    0.299 * r + 0.587 * g + 0.114 * b
}

/// How well each place is shown: neither dark nor bright, with colors and contrast.
fn quality(photo: &Colors) -> Vec<f32> {
    let light: Vec<f32> = photo.cells.iter().map(|cell| gray(*cell)).collect();
    let (w, h) = (photo.width, photo.height);
    let cell = |i: usize| {
        let (x, y) = (i % w, i / w);
        let sides = [
            i - (x > 0) as usize,
            i + (x + 1 < w) as usize,
            i - if y > 0 { w } else { 0 },
            i + if y + 1 < h { w } else { 0 },
        ];
        let around: f32 = sides.iter().map(|side| light[*side]).sum();
        let contrast = (around - 4.0 * light[i]).abs() / 255.0;
        let color = photo.cells[i];
        let mean = color.iter().sum::<f32>() / 3.0;
        let spread = color.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / 3.0;
        let exposed: f32 = color
            .iter()
            .map(|v| (-(v / 255.0 - 0.5).powi(2) / (2.0 * 0.2 * 0.2)).exp())
            .product();
        (contrast + 0.02) * (spread.sqrt() / 255.0 + 0.05) * exposed + 1e-9
    };
    (0..light.len()).map(cell).collect()
}

/// Where something in the photo is not where it was in the one in the middle: 0 there, else 1.
/// The usual brightness that each value has in the other photo tells what to expect.
fn stayed(photo: &Colors, middle: &Colors) -> Vec<f32> {
    const FAR: f32 = 30.0;
    let level = |cell: &[f32; 3]| (gray(*cell) / 8.0).clamp(0.0, 31.0) as usize;
    let mut usual: Vec<Vec<f32>> = vec![Vec::new(); 32];
    for (own, other) in photo.cells.iter().zip(&middle.cells) {
        usual[level(own)].push(gray(*other));
    }
    let usual: Vec<Option<f32>> = usual
        .into_iter()
        .map(|mut all| {
            let half = all.len() / 2;
            let median = |all: &mut [f32]| *all.select_nth_unstable_by(half, f32::total_cmp).1;
            (!all.is_empty()).then(|| median(&mut all))
        })
        .collect();
    let (w, h) = (photo.width, photo.height);
    let moved: Vec<bool> = photo
        .cells
        .iter()
        .zip(&middle.cells)
        .map(|(own, other)| {
            let expected = usual[level(own)].unwrap_or(gray(*own));
            // Black and white say nothing about what is there.
            let seen = (12.0..243.0).contains(&gray(*other)) || (20.0..235.0).contains(&expected);
            seen && (expected - gray(*other)).abs() > FAR
        })
        .collect();
    (0..moved.len())
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let mut near = 0;
            for y in y.saturating_sub(1)..(y + 2).min(h) {
                for x in x.saturating_sub(1)..(x + 2).min(w) {
                    near += moved[y * w + x] as usize;
                }
            }
            // A single cell can be an edge that is not exactly in its place.
            if near >= 2 {
                0.0
            } else {
                1.0
            }
        })
        .collect()
}

/// Merges small versions at all sizes of structures.
fn blend(photos: &[Colors], shares: &[Vec<f32>]) -> Colors {
    let (width, height) = (photos[0].width, photos[0].height);
    let mut sums: Vec<Grid<[f32; 3]>> = Vec::new();
    for (photo, share) in photos.iter().zip(shares) {
        let mut photo = photo.clone();
        let mut share = Grid {
            width,
            height,
            cells: share.iter().map(|v| [*v]).collect(),
        };
        for level in 0.. {
            let last = photo.width.min(photo.height) <= 2;
            let next = reduced(&photo);
            let mut detail = photo;
            if !last {
                let soft = enlarged(&next, detail.width, detail.height);
                for (own, soft) in detail.cells.iter_mut().zip(&soft.cells) {
                    (0..3).for_each(|c| own[c] -= soft[c]);
                }
            }
            if sums.len() == level {
                sums.push(Grid {
                    width: detail.width,
                    height: detail.height,
                    cells: vec![[0.0; 3]; detail.cells.len()],
                });
            }
            let cells = sums[level].cells.iter_mut();
            for ((sum, own), [share]) in cells.zip(&detail.cells).zip(&share.cells) {
                (0..3).for_each(|c| sum[c] += own[c] * share);
            }
            if last {
                break;
            }
            (photo, share) = (next, reduced(&share));
        }
    }
    let mut out = sums.pop().expect("at least one level");
    while let Some(mut detail) = sums.pop() {
        let soft = enlarged(&out, detail.width, detail.height);
        for (own, soft) in detail.cells.iter_mut().zip(&soft.cells) {
            (0..3).for_each(|c| own[c] += soft[c]);
        }
        out = detail;
    }
    out
}

/// The sum over all sizes can become brighter than white. The bright end is pressed together
/// then, instead of cutting it off.
fn tame(blended: &mut Colors) {
    const FROM: f32 = 170.0;
    // Room for the fine structures that come on top.
    const WHITE: f32 = 245.0;
    let brightest = |cell: &[f32; 3]| cell.iter().copied().fold(0.0, f32::max);
    let mut all: Vec<f32> = blended.cells.iter().map(brightest).collect();
    // Single lights may stay white.
    let nearly = all.len() * 995 / 1000;
    let (_, most, _) = all.select_nth_unstable_by(nearly, f32::total_cmp);
    if *most <= WHITE {
        return;
    }
    let scale = (WHITE - FROM) / (*most - FROM);
    for cell in &mut blended.cells {
        let bright = brightest(cell);
        if bright > FROM {
            let factor = (FROM + (bright - FROM) * scale) / bright;
            cell.iter_mut().for_each(|v| *v *= factor);
        }
    }
}

/// Merges photos of the same size into one. `middle` is the one that the others are laid on,
/// and from which moving things are taken.
pub fn fuse(photos: &[Image], middle: usize, run: Split) -> Result<Image, Trouble> {
    let first = photos.get(middle).ok_or(Trouble::Sizes)?;
    let size = (first.width, first.height);
    let same = photos
        .iter()
        .all(|photo| (photo.width, photo.height) == size);
    if photos.len() < 2 || !same || size.0.min(size.1) < 32 {
        return Err(Trouble::Sizes);
    }
    // Which part of a shared photo is where does not need the largest version of huge ones.
    let planes = |photo: &Image| -> Vec<Plane> {
        let all = halves(Plane::of(photo), 160);
        all.into_iter().map(Plane::ranked).collect()
    };
    let base = planes(first);
    let mut ways = Vec::with_capacity(photos.len());
    for (i, photo) in photos.iter().enumerate() {
        let way = match i == middle {
            true => Way::NONE,
            false => align(&base, &planes(photo), run).ok_or(Trouble::OtherScene)?,
        };
        // On a tripod nothing has to be computed, and nothing gets softer.
        let ends = [(0.0, 0.0), (size.0 as f32, 0.0), (0.0, size.1 as f32)];
        let still = ends.into_iter().all(|(x, y)| {
            let [px, py] = way.at(x, y);
            (px - x).abs().max((py - y).abs()) < 0.15
        });
        ways.push(if still { Way::NONE } else { way });
    }
    drop(base);

    let layers: Vec<Colors> = photos
        .iter()
        .zip(&ways)
        .map(|(photo, way)| small(photo, *way, run))
        .collect();
    let mut shares: Vec<Vec<f32>> = layers.iter().map(quality).collect();
    for (i, share) in shares.iter_mut().enumerate().filter(|(i, _)| *i != middle) {
        let stayed = stayed(&layers[i], &layers[middle]);
        // Outside of a photo there is only its edge.
        let inside = |cell: usize| {
            let (x, y) = (cell % layers[i].width, cell / layers[i].width);
            let half = SHRINK as f32 / 2.0;
            let at = [x, y].map(|v| v as f32 * SHRINK as f32 + half);
            let [px, py] = ways[i].at(at[0], at[1]);
            let within = |v: f32, side: u32| (0.0..=side as f32).contains(&v);
            (within(px, size.0) && within(py, size.1)) as u8 as f32
        };
        let cells = share.iter_mut().zip(stayed).enumerate();
        cells.for_each(|(cell, (share, stayed))| *share *= stayed * inside(cell));
    }
    for cell in 0..shares[0].len() {
        let sum: f32 = shares.iter().map(|share| share[cell]).sum();
        shares.iter_mut().for_each(|share| share[cell] /= sum);
    }
    let mut blended = blend(&layers, &shares);
    tame(&mut blended);
    // Fine structures change their source more softly than from cell to cell.
    let soft = |share: &Vec<f32>| {
        let grid = Grid {
            width: blended.width,
            height: blended.height,
            cells: share.iter().map(|v| [*v]).collect(),
        };
        enlarged(&reduced(&grid), grid.width, grid.height)
    };
    let shares: Vec<Grid<[f32; 1]>> = shares.iter().map(soft).collect();

    let (width, height) = (size.0 as usize, size.1 as usize);
    let columns: Vec<_> = (0..width)
        .map(|x| around(x, SHRINK, blended.width))
        .collect();
    let mut out = Image::new(size.0, size.1);
    let lines: Vec<_> = out
        .rgb
        .chunks_mut(width * 3)
        .map(std::sync::Mutex::new)
        .collect();
    // Several rows at a time, or handing them out would take longer than the work.
    const TOGETHER: usize = 16;
    run(height.div_ceil(TOGETHER), &|part| {
        let mut line = vec![[0.0f32; 3]; width];
        let mut sum = vec![[0.0f32; 3]; width];
        for (y, row) in lines
            .iter()
            .enumerate()
            .skip(part * TOGETHER)
            .take(TOGETHER)
        {
            let down = around(y, SHRINK, blended.height);
            for (sum, across) in sum.iter_mut().zip(&columns) {
                *sum = between(&blended, *across, down);
            }
            for (i, photo) in photos.iter().enumerate() {
                row_of(photo, ways[i], y, &mut line);
                for ((sum, own), across) in sum.iter_mut().zip(&line).zip(&columns) {
                    let [share] = between(&shares[i], *across, down);
                    if share > 0.002 {
                        let soft = between(&layers[i], *across, down);
                        (0..3).for_each(|c| sum[c] += (own[c] - soft[c]) * share);
                    }
                }
            }
            let mut row = row.lock().unwrap_or_else(|e| e.into_inner());
            for (pixel, sum) in row.as_chunks_mut::<3>().0.iter_mut().zip(&sum) {
                *pixel = sum.map(|v| (v + 0.5).clamp(0.0, 255.0) as u8);
            }
        }
    });
    drop(lines);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alone(count: usize, run: &(dyn Fn(usize) + Sync)) {
        std::thread::scope(|scope| {
            for thread in 0..4 {
                scope.spawn(move || (thread..count).step_by(4).for_each(run));
            }
        });
    }

    /// Light of a room with a bright window, with fine lines everywhere. `turn`
    /// is how the camera is held, and `subject` is where someone stands.
    fn scene(x: f32, y: f32, subject: f32) -> [f32; 3] {
        let window = (0.55..0.9).contains(&x) && (0.1..0.6).contains(&y);
        let texture = |scale: f32| {
            let a = (x * scale * 7.3 + (y * scale * 3.1).sin() * 2.0).sin();
            let b = (y * scale * 5.9 + (x * scale * 4.3).cos() * 2.0).sin();
            1.0 + 0.35 * a * b
        };
        let base = if window {
            2.2 * texture(20.0)
        } else {
            0.12 * texture(9.0)
        };
        let fine = texture(55.0);
        let tint = if window {
            [0.8, 0.95, 1.1]
        } else {
            [1.1, 0.95, 0.8]
        };
        let person = (x - subject).abs() < 0.04 && y > 0.5;
        let base = if person { 0.5 } else { base };
        tint.map(|tint| base * fine * tint)
    }

    const SIZE: (u32, u32) = (600, 400);

    /// Taken with this many steps more light, moved by pixels and turned by degrees.
    fn shot(steps: f32, [dx, dy]: [f32; 2], degrees: f32, subject: f32) -> Image {
        let mut out = Image::new(SIZE.0, SIZE.1);
        let (sin, cos) = degrees.to_radians().sin_cos();
        for (i, pixel) in out.rgb.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let (px, py) = (i as u32 % SIZE.0, i as u32 / SIZE.0);
            let (x, y) = (px as f32 + 0.5 - 300.0, py as f32 + 0.5 - 200.0);
            let (x, y) = (
                cos * x - sin * y + 300.0 - dx,
                sin * x + cos * y + 200.0 - dy,
            );
            let light = scene(x / 600.0, y / 600.0, subject);
            *pixel = light.map(|v| {
                let v = (v * steps.exp2()).min(1.0);
                (v.powf(1.0 / 2.2) * 255.0 + 0.5) as u8
            });
        }
        out
    }

    /// Mean and spread of the brightness in a part, from 0 to 1 for its sides.
    fn part(image: &Image, [l, t, r, b]: [f32; 4]) -> (f32, f32) {
        let (w, h) = (image.width as f32, image.height as f32);
        let mut all = Vec::new();
        for y in (t * h) as usize..(b * h) as usize {
            for x in (l * w) as usize..(r * w) as usize {
                let at = (y * image.width as usize + x) * 3;
                all.push(gray([0, 1, 2].map(|c| image.rgb[at + c] as f32)));
            }
        }
        let mean = all.iter().sum::<f32>() / all.len() as f32;
        let spread = all.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / all.len() as f32;
        (mean, spread.sqrt())
    }

    const WINDOW: [f32; 4] = [0.6, 0.2, 0.85, 0.8];
    const ROOM: [f32; 4] = [0.05, 0.2, 0.45, 0.7];
    const NOBODY: f32 = 9.0;

    fn difference(a: &Image, b: &Image) -> f32 {
        // Without the edges, where one has nothing to show.
        let mut sum = 0.0;
        let mut count = 0;
        for y in 30..a.height as usize - 30 {
            for x in 30..a.width as usize - 30 {
                let at = (y * a.width as usize + x) * 3;
                sum += a.rgb[at].abs_diff(b.rgb[at]) as f32;
                count += 1;
            }
        }
        sum / count as f32
    }

    #[test]
    fn dark_and_bright_parts_are_both_shown() {
        let still = [-2.0, 0.0, 2.0].map(|steps| shot(steps, [0.0; 2], 0.0, NOBODY));
        let out = fuse(&still, 1, &alone).unwrap();
        // The one in the middle has nothing but white in the window.
        assert!(part(&still[1], WINDOW).1 < 12.0);
        let (window, room) = (part(&out, WINDOW), part(&out, ROOM));
        assert!(window.1 > 15.0 && window.0 < 225.0, "{window:?}");
        assert!(
            room.0 > part(&still[1], ROOM).0 && room.1 > 15.0,
            "{room:?}"
        );
        assert!(window.0 > room.0, "the window is still the brighter one");

        // The same with a camera that moved, by more than whole pixels and turned.
        let held = [
            shot(-2.0, [13.4, -7.7], 0.8, NOBODY),
            still[1].clone(),
            shot(2.0, [-9.2, 11.3], -0.6, NOBODY),
        ];
        let moved = fuse(&held, 1, &alone).unwrap();
        let far = difference(&out, &moved);
        assert!(far < 4.0, "{far}");
    }

    #[test]
    fn who_walks_through_is_there_once() {
        let nobody = [-2.0, 0.0, 2.0].map(|steps| shot(steps, [0.0; 2], 0.0, NOBODY));
        let walking = [(-2.0, 0.1), (0.0, 0.25), (2.0, 0.4)]
            .map(|(steps, subject)| shot(steps, [0.0; 2], 0.0, subject));
        let out = fuse(&walking, 1, &alone).unwrap();
        let without = fuse(&nobody, 1, &alone).unwrap();
        let at = |image: &Image, x: f32| part(image, [x - 0.02, 0.85, x + 0.02, 0.95]).0;
        // Where they were in the others, it looks like without them.
        for x in [0.1, 0.4] {
            let (with, without) = (at(&out, x), at(&without, x));
            assert!((with - without).abs() < 25.0, "{x}: {with} {without}");
        }
        assert!((at(&out, 0.25) - at(&walking[1], 0.25)).abs() < 40.0);
    }

    #[test]
    fn other_photos_are_refused() {
        let one = shot(0.0, [0.0; 2], 0.0, NOBODY);
        let mut other = one.clone();
        for (i, pixel) in other.rgb.iter_mut().enumerate() {
            *pixel = ((i / 3 % 600 / 17 * 31) ^ (i / 1800 / 13 * 57)) as u8;
        }
        assert_eq!(
            fuse(&[one.clone(), other], 0, &alone),
            Err(Trouble::OtherScene)
        );
        let small = one.shrunk(300, 200);
        assert_eq!(fuse(&[one.clone(), small], 0, &alone), Err(Trouble::Sizes));
        assert_eq!(
            fuse(std::slice::from_ref(&one), 0, &alone),
            Err(Trouble::Sizes)
        );
        assert_eq!(fuse(&[], 0, &alone), Err(Trouble::Sizes));
        // Nothing to hold on to.
        let flat = Image::new(600, 400);
        assert_eq!(
            fuse(&[flat.clone(), flat], 0, &alone),
            Err(Trouble::OtherScene)
        );
    }

    /// Run with: cargo test --release -p memories-codec --lib fuse -- --ignored --nocapture
    #[test]
    #[ignore = "measurement"]
    fn measure_five_large_photos() {
        let small: Vec<Image> = [-2.0, -1.0, 0.0, 1.0, 2.0]
            .iter()
            .map(|steps| shot(*steps, [steps * 3.0, steps * 2.0], steps * 0.2, NOBODY))
            .collect();
        let large: Vec<Image> = small
            .iter()
            .map(|image| {
                let mut out = Image::new(6000, 4000);
                for (i, pixel) in out.rgb.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                    let at = (i / 6000 / 10 * 600 + i % 6000 / 10) * 3;
                    pixel.copy_from_slice(&image.rgb[at..at + 3]);
                }
                out
            })
            .collect();
        let start = std::time::Instant::now();
        fuse(&large, 2, &alone).unwrap();
        println!("five photos of 24 MP: {:?}", start.elapsed());
    }
}
