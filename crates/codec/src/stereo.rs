//! How far away everything is in a picture for 3D, from the pictures for the two eyes.
//!
//! What is near is further to the left for the right eye than for the left one. By how much
//! is the disparity. It is found by comparing small neighborhoods along each line, and by
//! asking for surfaces that are smooth except where the picture has edges ("semi-global
//! matching", Hirschmüller 2008). Drawing then moves each point by a part of its disparity,
//! which gives the view from any place between the eyes.

use crate::image::Image;

/// Longest side of the pictures that are compared. Larger ones gain little.
const LONGEST: u32 = 400;
/// Longest side of the result, whose edges follow the picture at that size.
const DETAILED: u32 = 640;
/// Disparities to choose from. With more, the pictures are compared at a smaller size.
const MOST: usize = 96;
/// The first look, for the range of disparities and the height of the lenses.
const COARSE: u32 = 3;
/// Shortest side of anything that can be compared.
const SMALLEST: u32 = 32;
/// Largest disparity as a share of the width.
const WIDEST: f32 = 0.2;

/// All lengths are shares of the width, or of the height.
#[derive(Clone, Debug, PartialEq)]
pub struct Depth {
    pub width: u32,
    pub height: u32,
    /// Seen by the left and by the right eye, row by row: how much further to the left the
    /// right eye sees the same point.
    pub eyes: [Vec<f32>; 2],
    /// The smallest and the largest value in `eyes`.
    pub range: [f32; 2],
    /// Of what the picture is probably about.
    pub subject: f32,
    /// Linear light of the right picture divided by that of the left one.
    pub gain: [f32; 3],
    /// Lenses are never quite level. A point at (x, y) for the left eye is lower by
    /// `skew[0] + skew[1] * (x - 0.5) + skew[2] * (y - 0.5)` for the right one.
    pub skew: [f32; 3],
}

/// Compares the pictures for the left and the right eye, which must have the same size.
pub fn depth(left: &Image, right: &Image) -> Option<Depth> {
    let size = (left.width, left.height);
    if size != (right.width, right.height) || left.width.min(left.height) < SMALLEST {
        return None;
    }
    let detailed = [left, right].map(|image| within(image, DETAILED));
    let mut pair = detailed.each_ref().map(|image| within(image, LONGEST));
    let first = coarse(&pair);
    let across = (first.range[1] - first.range[0]) * pair[0].width as f32;
    if across > MOST as f32 {
        let longest = pair[0].width.max(pair[0].height) as f32;
        let longest = (longest * MOST as f32 / across) as u32;
        pair = pair.map(|image| within(&image, longest));
    }
    Some(fine(&pair, &detailed, &first))
}

/// Not larger than that, unless a side would get too short.
fn within(image: &Image, longest: u32) -> Image {
    let (w, h) = (image.width as u64, image.height as u64);
    let long = w.max(h);
    let longest = longest as u64;
    let side = |side: u64| {
        (side * longest.min(long) / long)
            .max(SMALLEST as u64)
            .min(side) as u32
    };
    image.shrunk(side(w), side(h))
}

/// One number per pixel.
#[derive(Clone)]
struct Plane {
    w: usize,
    h: usize,
    data: Vec<u8>,
}

impl Plane {
    fn row(&self, y: usize) -> &[u8] {
        &self.data[y * self.w..][..self.w]
    }

    /// Of a place that can be outside, where the edge goes on.
    fn at(&self, x: isize, y: isize) -> i32 {
        let x = x.clamp(0, self.w as isize - 1) as usize;
        let y = y.clamp(0, self.h as isize - 1) as usize;
        self.data[y * self.w + x] as i32
    }
}

fn luma(image: &Image) -> Plane {
    let pixels = image.rgb.as_chunks::<3>().0.iter();
    let luma =
        pixels.map(|p| ((p[0] as u32 * 77 + p[1] as u32 * 150 + p[2] as u32 * 29) >> 8) as u8);
    Plane {
        w: image.width as usize,
        h: image.height as usize,
        data: luma.collect(),
    }
}

/// What is compared: edges in both directions, and a little of the color, each around 128
/// where brightness must not matter.
fn features(image: &Image) -> Vec<Plane> {
    let luma = luma(image);
    let (w, h) = (luma.w, luma.h);
    let mut across = vec![0; w * h];
    let mut down = vec![0; w * h];
    let edge = |value: i32| (value / 2).clamp(-63, 63) + 128;
    for y in 0..h {
        let above = luma.row(y.saturating_sub(1));
        let here = luma.row(y);
        let below = luma.row((y + 1).min(h - 1));
        for x in 0..w {
            let (l, r) = (x.saturating_sub(1), (x + 1).min(w - 1));
            let at = |row: &[u8], x: usize| row[x] as i32;
            let dx = at(above, r) - at(above, l) + 2 * (at(here, r) - at(here, l)) + at(below, r)
                - at(below, l);
            let dy = at(below, l) - at(above, l) + 2 * (at(below, x) - at(above, x)) + at(below, r)
                - at(above, r);
            across[y * w + x] = edge(dx) as u8;
            down[y * w + x] = edge(dy) as u8;
        }
    }
    let of = |what: fn(&[u8; 3]) -> u8| {
        let pixels = image.rgb.as_chunks::<3>().0.iter();
        pixels.map(what).collect::<Vec<u8>>()
    };
    let plane = |data| Plane { w, h, data };
    vec![
        plane(across),
        plane(down),
        plane(luma.data.iter().map(|l| l / 6).collect()),
        plane(of(|p| (128 + (p[0] as i32 - p[1] as i32) / 4) as u8)),
        plane(of(|p| (128 + (p[2] as i32 - p[1] as i32) / 4) as u8)),
    ]
}

/// How different two places are for each of so many disparities, next to each other for each
/// pixel.
struct Costs {
    w: usize,
    h: usize,
    /// Disparities.
    n: usize,
    /// The first of them, in pixels.
    from: i32,
    data: Vec<u8>,
}

/// Most that one pixel can cost, so that a few very different ones do not decide.
const WORST: u8 = 60;

impl Costs {
    /// `down` moves the right picture up by so many rows.
    fn new(left: &[Plane], right: &[Plane], from: i32, n: usize, down: i32) -> Self {
        let (w, h) = (left[0].w, left[0].h);
        let mut rows = vec![vec![0u8; w * n]; 3];
        let mut data = vec![0u8; w * h * n];
        let single = |y: usize, out: &mut [u8]| {
            out.fill(0);
            let other = (y as i32 + down).clamp(0, h as i32 - 1) as usize;
            for (left, right) in left.iter().zip(right) {
                // From right to left, so that the disparity grows with the place in it.
                let row = right.row(other);
                let turned: Vec<u8> = (0..w + n)
                    .map(|i| {
                        let x = w as i32 - 1 - from - i as i32;
                        row[x.clamp(0, w as i32 - 1) as usize]
                    })
                    .collect();
                for ((x, value), out) in left.row(y).iter().enumerate().zip(out.chunks_exact_mut(n))
                {
                    let others = &turned[w - 1 - x..][..n];
                    for (out, other) in out.iter_mut().zip(others) {
                        *out = out.saturating_add(value.abs_diff(*other));
                    }
                }
            }
            for value in out.iter_mut() {
                *value = (*value).min(WORST);
            }
        };
        single(0, &mut rows[1]);
        rows[0] = rows[1].clone();
        let mut sums = vec![0u16; w * n];
        for y in 0..h {
            let below = (y + 1).min(h - 1);
            let mut next = std::mem::take(&mut rows[2]);
            single(below, &mut next);
            rows[2] = next;
            let three = rows[0].iter().zip(&rows[1]).zip(&rows[2]);
            for (sum, ((&a, &b), &c)) in sums.iter_mut().zip(three) {
                *sum = a as u16 + b as u16 + c as u16;
            }
            let out = &mut data[y * w * n..][..w * n];
            for (x, out) in out.chunks_exact_mut(n).enumerate() {
                let near = |x: usize| &sums[x * n..][..n];
                let (a, b, c) = (near(x.saturating_sub(1)), near(x), near((x + 1).min(w - 1)));
                for k in 0..n {
                    out[k] = ((a[k] + b[k] + c[k]) / 4) as u8;
                }
            }
            rows.rotate_left(1);
        }
        Self {
            w,
            h,
            n,
            from,
            data,
        }
    }
}

/// Added where the disparity changes by one from a pixel to the next, and where it changes by
/// more. The second is less where the picture has an edge.
const STEP: i16 = 10;
const JUMP: i16 = 90;

/// One line of sums, for each pixel with a place more at both ends.
struct Line {
    n: usize,
    data: Vec<i16>,
    least: Vec<i16>,
}

impl Line {
    fn new(w: usize, n: usize) -> Self {
        Self {
            n: n + 2,
            data: vec![0; w * (n + 2)],
            least: vec![0; w],
        }
    }
}

/// The best sum on a way that ends here, for each disparity, from that of the pixel before.
fn follow(
    costs: &[u8],
    before: &[i16],
    least: i16,
    jump: i16,
    out: &mut [i16],
    sum: &mut [i16],
) -> i16 {
    let n = costs.len();
    let (lower, same, higher) = (&before[..n], &before[1..n + 1], &before[2..n + 2]);
    let jump = least + jump;
    let inner = &mut out[1..n + 1];
    let sum = &mut sum[..n];
    let mut smallest = i16::MAX;
    for k in 0..n {
        let near = lower[k].min(higher[k]) + STEP;
        let value = costs[k] as i16 + same[k].min(near).min(jump) - least;
        inner[k] = value;
        sum[k] += value;
        smallest = smallest.min(value);
    }
    (out[0], out[n + 1]) = (i16::MAX / 2, i16::MAX / 2);
    smallest
}

/// Sums over eight ways to each pixel.
fn aggregate(costs: &Costs, luma: &Plane) -> Vec<i16> {
    let Costs { w, h, n, .. } = *costs;
    let mut sums = vec![0i16; w * h * n];
    let jump = |a: u8, b: u8| (JUMP - 3 * a.abs_diff(b) as i16).max(2 * STEP + 4);
    for backwards in [false, true] {
        let new = || std::array::from_fn::<Line, 3, _>(|_| Line::new(w, n));
        let (mut before, mut now) = (new(), new());
        let mut beside = [vec![0i16; n + 2], vec![0i16; n + 2]];
        for row in 0..h {
            let y = if backwards { h - 1 - row } else { row };
            let above = match (row, backwards) {
                (0, _) => y,
                (_, false) => y - 1,
                (_, true) => y + 1,
            };
            let (here, other) = (luma.row(y), luma.row(above));
            let mut least = 0;
            beside[0].fill(0);
            for i in 0..w {
                let x = if backwards { w - 1 - i } else { i };
                let cost = &costs.data[(y * w + x) * n..][..n];
                let sum = &mut sums[(y * w + x) * n..][..n];
                let near = if backwards {
                    (x + 1).min(w - 1)
                } else {
                    x.saturating_sub(1)
                };
                let [last, next] = &mut beside;
                least = follow(cost, last, least, jump(here[x], here[near]), next, sum);
                beside.swap(0, 1);
                // From the three pixels above, or below.
                for (way, from) in [x.wrapping_sub(1), x, x + 1].into_iter().enumerate() {
                    let from = if from < w { from } else { x };
                    let (before, now) = (&before[way], &mut now[way]);
                    let m = before.n;
                    now.least[x] = follow(
                        cost,
                        &before.data[from * m..][..m],
                        before.least[from],
                        jump(here[x], other[from]),
                        &mut now.data[x * m..][..m],
                        sum,
                    );
                }
            }
            std::mem::swap(&mut before, &mut now);
        }
    }
    sums
}

/// Stands for "not known".
const NONE: f32 = f32::MIN;

/// The best disparity of each pixel in both pictures, in pixels. Those that the other one does
/// not confirm are [`NONE`].
fn best(costs: &Costs, sums: &[i16]) -> [Vec<f32>; 2] {
    let Costs { w, h, n, from, .. } = *costs;
    let mut maps = [vec![NONE; w * h], vec![NONE; w * h]];
    // The least sum so far with its disparity in the lower bits.
    let packed = |sum: i16, k: usize| (sum as i32) << 8 | k as i32;
    let disparity = |packed: i32| (packed & 255) as usize;
    let mut left = vec![0usize; w];
    let mut least = vec![0; w];
    for y in 0..h {
        let row = &sums[y * w * n..][..w * n];
        let of = |x: usize, k: usize| row[x * n + k];
        least.fill(i32::MAX);
        for (x, sums) in row.chunks_exact(n).enumerate() {
            let all = sums.iter().enumerate().map(|(k, sum)| packed(*sum, k));
            left[x] = disparity(all.fold(i32::MAX, i32::min));
            // The same sums, as the right eye sees them: further left with each disparity.
            let first = x as i32 - from;
            let outside = (first - (w as i32 - 1)).max(0);
            let inside = (first + 1).min(n as i32);
            if outside < inside {
                let places = (first - inside + 1) as usize..=(first - outside) as usize;
                let places = least[places].iter_mut().rev();
                for (k, least) in (outside as usize..).zip(places) {
                    *least = packed(sums[k], k).min(*least);
                }
            }
        }
        let right: Vec<usize> = least.iter().map(|least| disparity(*least)).collect();
        // Between two whole pixels, by a parabola through the neighbors.
        let precise = |x: usize, k: usize, slope: i32| {
            let value = |step: i32| {
                let k = k as i32 + step;
                let x = x as i32 + slope * step;
                let inside = (0..n as i32).contains(&k) && (0..w as i32).contains(&x);
                inside.then(|| of(x as usize, k as usize) as f32)
            };
            let whole = (from + k as i32) as f32;
            match (value(-1), value(0), value(1)) {
                (Some(a), Some(b), Some(c)) if a + c > 2.0 * b => {
                    whole + ((a - c) / (2.0 * (a + c - 2.0 * b))).clamp(-0.5, 0.5)
                }
                _ => whole,
            }
        };
        for x in 0..w {
            let k = left[x];
            let there = x as i32 - from - k as i32;
            if (0..w as i32).contains(&there) && right[there as usize].abs_diff(k) <= 1 {
                maps[0][y * w + x] = precise(x, k, 0);
            }
            let k = right[x];
            let there = x as i32 + from + k as i32;
            if (0..w as i32).contains(&there) && left[there as usize].abs_diff(k) <= 1 {
                maps[1][y * w + x] = precise(there as usize, k, 1);
            }
        }
    }
    maps
}

/// Value below which a share of all is.
fn quantile(sorted: &[f32], share: f32) -> f32 {
    let last = sorted.len().saturating_sub(1);
    sorted
        .get((last as f32 * share) as usize)
        .copied()
        .unwrap_or(0.0)
}

fn sorted(values: impl Iterator<Item = f32>) -> Vec<f32> {
    let mut values: Vec<f32> = values.filter(|value| *value != NONE).collect();
    values.sort_unstable_by(f32::total_cmp);
    values
}

struct Coarse {
    /// Shares of the width.
    range: [f32; 2],
    /// By how much of the height the right picture is lower.
    down: f32,
    size: (usize, usize),
    /// In shares of the width.
    map: Vec<f32>,
}

fn coarse(pair: &[Image; 2]) -> Coarse {
    let (w, h) = (pair[0].width / COARSE, pair[0].height / COARSE);
    let small = pair.each_ref().map(|image| image.shrunk(w, h));
    let [left, right] = small.each_ref().map(features);
    let reach = (w as f32 * WIDEST) as i32;
    let n = 2 * reach as usize + 1;
    let (mut found, mut least) = (None, u64::MAX);
    for down in [0, -1, 1, -2, 2] {
        let costs = Costs::new(&left, &right, -reach, n, down);
        let pixels = costs.data.chunks_exact(n);
        let total = pixels.map(|costs| costs.iter().fold(u8::MAX, |a, b| a.min(*b)) as u64);
        let total: u64 = total.sum();
        if total < least {
            (found, least) = (Some((costs, down)), total);
        }
    }
    let (costs, down) = found.expect("one is the least");
    let sums = aggregate(&costs, &luma(&small[0]));
    let [map, _] = best(&costs, &sums);
    let all = sorted(map.iter().copied());
    // Not what few pixels say, and a little room at both ends.
    let room = 1.5;
    let range = [quantile(&all, 0.005) - room, quantile(&all, 0.995) + room];
    Coarse {
        range: range.map(|d| d / w as f32),
        down: down as f32 / h as f32,
        size: (w as usize, h as usize),
        map: map
            .iter()
            .map(|d| if *d == NONE { NONE } else { d / w as f32 })
            .collect(),
    }
}

/// Finds out how the lenses are turned to each other, from places that can be recognized well.
fn skew(left: &Plane, right: &Plane, coarse: &Coarse) -> [f32; 3] {
    const HALF: isize = 4;
    const BLOCK: i32 = 81;
    const REACH: i32 = 3;
    let (w, h) = (left.w as isize, left.h as isize);
    let guess = (coarse.down * h as f32).round() as i32;
    let mut points = Vec::new();
    let step = (w.max(h) / 24).max(8);
    let edge = HALF + REACH as isize + COARSE as isize * 2;
    for y in (edge..h - edge).step_by(step as usize) {
        for x in (edge..w - edge).step_by(step as usize) {
            let (cw, ch) = coarse.size;
            let cx = (x as usize * cw / w as usize).min(cw - 1);
            let cy = (y as usize * ch / h as usize).min(ch - 1);
            let known = coarse.map[cy * cw + cx];
            if known == NONE {
                continue;
            }
            // Only edges that lie down tell anything about the height.
            let block = || (-HALF..=HALF).flat_map(|v| (-HALF..=HALF).map(move |u| (u, v)));
            let steep =
                block().map(|(u, v)| (left.at(x + u, y + v + 1) - left.at(x + u, y + v)).abs());
            if steep.sum::<i32>() < 5 * BLOCK {
                continue;
            }
            let disparity = (known * w as f32).round() as isize;
            let difference = |down: i32| {
                let beside = -(COARSE as isize)..=COARSE as isize;
                let sums = beside.map(|dx| {
                    let there = (x - disparity + dx, y + (guess + down) as isize);
                    let pairs = block()
                        .map(|(u, v)| (left.at(x + u, y + v), right.at(there.0 + u, there.1 + v)));
                    // Whatever the difference in brightness.
                    let mean = pairs.clone().map(|(a, b)| a - b).sum::<i32>() / BLOCK;
                    pairs.map(|(a, b)| (a - b - mean).abs()).sum::<i32>()
                });
                sums.min().unwrap_or(i32::MAX)
            };
            let all: Vec<i32> = (-REACH..=REACH).map(difference).collect();
            let least = (0..all.len()).min_by_key(|i| all[*i]).unwrap_or(0);
            if least == 0 || least + 1 == all.len() || all[least] > 8 * BLOCK {
                continue;
            }
            let [a, b, c] = [all[least - 1], all[least], all[least + 1]].map(|v| v as f32);
            let between = if a + c > 2.0 * b {
                (a - c) / (2.0 * (a + c - 2.0 * b))
            } else {
                0.0
            };
            let down = (guess + least as i32 - REACH) as f32 + between;
            points.push([x as f32 / w as f32 - 0.5, y as f32 / h as f32 - 0.5, down]);
        }
    }
    let middle = quantile(&sorted(points.iter().map(|p| p[2])), 0.5);
    let mut plane = [middle, 0.0, 0.0];
    if points.len() >= 24 {
        // Least squares, in which points that do not fit count less each time.
        for _ in 0..8 {
            let mut m = [[0f64; 4]; 3];
            for [x, y, down] in &points {
                let off = down - (plane[0] + plane[1] * x + plane[2] * y);
                let weight = 1.0 / (1.0 + (off / 0.4).powi(2)) as f64;
                let row = [1.0, *x as f64, *y as f64, *down as f64];
                for i in 0..3 {
                    for j in 0..4 {
                        m[i][j] += weight * row[i] * row[j];
                    }
                }
            }
            let Some(solved) = solve(m) else { break };
            plane = solved.map(|v| v as f32);
        }
    }
    // Lenses are not that far off. Then it was something else.
    let most = 0.02 * h as f32;
    if plane[1].abs() > most || plane[2].abs() > most || (plane[0] - middle).abs() > most {
        plane = [middle, 0.0, 0.0];
    }
    plane.map(|v| v / h as f32)
}

/// Three equations with three unknowns.
fn solve(mut m: [[f64; 4]; 3]) -> Option<[f64; 3]> {
    for i in 0..3 {
        let pivot = (i..3).max_by(|a, b| m[*a][i].abs().total_cmp(&m[*b][i].abs()))?;
        m.swap(i, pivot);
        if m[i][i].abs() < 1e-9 {
            return None;
        }
        for j in 0..3 {
            if j != i {
                let part = m[j][i] / m[i][i];
                let row = m[i];
                m[j].iter_mut().zip(row).for_each(|(a, b)| *a -= part * b);
            }
        }
    }
    Some(std::array::from_fn(|i| m[i][3] / m[i][i]))
}

/// The right picture as if its lens was level with the left one.
fn leveled(image: &Image, skew: [f32; 3]) -> Image {
    let (w, h) = (image.width as usize, image.height as usize);
    let down = |x: usize, y: f32| {
        let (x, y) = (x as f32 / w as f32 - 0.5, y / h as f32 - 0.5);
        (skew[0] + skew[1] * x + skew[2] * y) * h as f32
    };
    let corners = [(0, 0.0), (w, 0.0), (0, h as f32), (w, h as f32)];
    if corners.iter().all(|(x, y)| down(*x, *y).abs() < 0.15) {
        return image.clone();
    }
    let mut out = Image::new(image.width, image.height);
    for (i, pixel) in out.rgb.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let (x, y) = (i % w, i / w);
        let from = (y as f32 + down(x, y as f32)).clamp(0.0, h as f32 - 1.0);
        let (row, part) = (from as usize, from.fract());
        let next = (row + 1).min(h - 1);
        for (c, out) in pixel.iter_mut().enumerate() {
            let at = |row: usize| image.rgb[(row * w + x) * 3 + c] as f32;
            *out = (at(row) * (1.0 - part) + at(next) * part + 0.5) as u8;
        }
    }
    out
}

fn fine(pair: &[Image; 2], detailed: &[Image; 2], first: &Coarse) -> Depth {
    let [left, right] = pair;
    let w = left.width as usize;
    let skew = skew(&luma(left), &luma(right), first);
    let right = leveled(right, skew);
    let gain = gain(left, &right, first);
    let bounds = first.range.map(|d| d * w as f32);
    let from = bounds[0].floor() as i32;
    let n = ((bounds[1].ceil() as i32 - from + 1).max(4) as usize).min(MOST + 4);
    // As many as a processor compares at once.
    let n = n.next_multiple_of(16);
    let balanced = with_gain(left, gain);
    let costs = Costs::new(&features(&balanced), &features(&right), from, n, 0);
    let sums = aggregate(&costs, &luma(left));
    let maps = best(&costs, &sums);
    drop((costs, sums));
    let [a, b] = maps;
    let eyes = [
        finished(a, left, &detailed[0]),
        finished(b, &right, &leveled(&detailed[1], skew)),
    ];
    let (w, h) = (detailed[0].width as usize, detailed[0].height as usize);
    let all = eyes.iter().flatten();
    let range = all.fold([f32::MAX, f32::MIN], |[low, high], d| {
        [low.min(*d), high.max(*d)]
    });
    // What is in the middle, and rather what is near there than what is behind it.
    let middle = (h / 4..h * 3 / 4).flat_map(|y| (w / 4..w * 3 / 4).map(move |x| y * w + x));
    let middle = sorted(middle.map(|i| eyes[0][i]));
    let subject = quantile(&middle, 0.6);
    let share = |d: f32| d / w as f32;
    Depth {
        width: w as u32,
        height: h as u32,
        range: range.map(share),
        subject: share(subject),
        eyes: eyes.map(|map| map.into_iter().map(share).collect()),
        gain,
        skew,
    }
}

/// Disparities for every pixel of `image`, which can be larger than `map`: what is not known
/// is filled in, and surfaces become smooth. Edges are where the picture has them.
fn finished(mut map: Vec<f32>, small: &Image, image: &Image) -> Vec<f32> {
    let (w, h) = (small.width as usize, small.height as usize);
    remove_specks(&mut map, w, w * h / 400);
    let known: Vec<f32> = map.iter().map(|d| (*d != NONE) as u8 as f32).collect();
    fill(&mut map, w);
    // What was filled in follows what is known around it, as far as the color is the same.
    let sure: Vec<f32> = known.iter().map(|k| k.max(0.02)).collect();
    let mut guess = map.clone();
    smooth(&mut guess, &sure, small, 14.0, f32::INFINITY, 2);
    for ((d, guess), known) in map.iter_mut().zip(&guess).zip(&known) {
        if *known == 0.0 {
            *d = *guess;
        }
    }
    let map = median(&map, w);
    let (wide, high) = (image.width as usize, image.height as usize);
    let larger = wide as f32 / w as f32;
    let mut out = Vec::with_capacity(wide * high);
    let mut sure = Vec::with_capacity(wide * high);
    for y in 0..high {
        for x in 0..wide {
            let i = (y * h / high) * w + x * w / wide;
            out.push(map[i] * larger);
            sure.push(known[i].max(0.1));
        }
    }
    smooth(&mut out, &sure, image, 8.0 * larger, 0.7 * larger, 1);
    // Pixels at an edge have some of both colors. They have to move with what is in front, or
    // a trace of it would stay behind.
    widened(&out, wide)
}

/// The nearest of the values beside, above and below each place.
fn widened(map: &[f32], w: usize) -> Vec<f32> {
    let mut out = map.to_vec();
    for (out, map) in out.chunks_exact_mut(w).zip(map.chunks_exact(w)) {
        for (out, near) in out[1..].iter_mut().zip(map.windows(3)) {
            *out = near[0].max(near[1]).max(near[2]);
        }
    }
    let raise = |out: &mut [f32], other: &[f32]| {
        for (out, other) in out.iter_mut().zip(other) {
            *out = out.max(*other);
        }
    };
    raise(&mut out[w..], map);
    raise(&mut out, &map[w..]);
    out
}

/// Small areas that are far from everything around them are mistakes.
fn remove_specks(map: &mut [f32], w: usize, smallest: usize) {
    let mut seen = vec![false; map.len()];
    let mut area = Vec::new();
    for start in 0..map.len() {
        if seen[start] || map[start] == NONE {
            continue;
        }
        area.clear();
        area.push(start);
        seen[start] = true;
        let mut next = 0;
        while let Some(&i) = area.get(next) {
            next += 1;
            let x = i % w;
            let around = [
                (x > 0).then(|| i - 1),
                (x + 1 < w).then_some(i + 1),
                i.checked_sub(w),
                Some(i + w).filter(|i| *i < map.len()),
            ];
            for other in around.into_iter().flatten() {
                if !seen[other] && map[other] != NONE && (map[other] - map[i]).abs() < 1.0 {
                    seen[other] = true;
                    area.push(other);
                }
            }
        }
        if area.len() < smallest {
            area.iter().for_each(|i| map[*i] = NONE);
        }
    }
}

/// What only one eye sees is behind what hides it from the other one, so it is as far away as
/// the further one of what is known beside it.
fn fill(map: &mut [f32], w: usize) {
    let mut above: Option<Vec<f32>> = None;
    let mut empty = 0;
    for row in map.chunks_exact_mut(w) {
        let mut last = NONE;
        let mut x = 0;
        while x < w {
            if row[x] != NONE {
                last = row[x];
                x += 1;
                continue;
            }
            let end = (x..w).find(|i| row[*i] != NONE).unwrap_or(w);
            let next = row.get(end).copied().unwrap_or(NONE);
            let value = match (last == NONE, next == NONE) {
                (true, true) => break,
                (true, false) => next,
                (false, true) => last,
                (false, false) => last.min(next),
            };
            row[x..end].fill(value);
            x = end;
        }
        if row[0] != NONE {
            above = Some(row.to_vec());
        } else if let Some(above) = &above {
            row.copy_from_slice(above);
        } else {
            empty += 1;
        }
    }
    // Rows before the first one of which anything is known.
    let first = map.get(empty * w..(empty + 1) * w).map(<[f32]>::to_vec);
    let first = first.unwrap_or_else(|| vec![0.0; w]);
    for row in map.chunks_exact_mut(w).take(empty) {
        row.copy_from_slice(&first);
    }
}

/// The middle one of the nine values around each place.
fn median(map: &[f32], w: usize) -> Vec<f32> {
    let mut out = map.to_vec();
    let rows: Vec<&[f32]> = map.chunks_exact(w).collect();
    for (rows, out) in rows.windows(3).zip(out[w..].chunks_exact_mut(w)) {
        // Each three from above, sorted. The compiler does many at once.
        let columns: Vec<[f32; 3]> = (0..w)
            .map(|x| {
                let (a, b, c) = (rows[0][x], rows[1][x], rows[2][x]);
                let (low, high) = (a.min(b), a.max(b));
                [low.min(c), low.max(high.min(c)), high.max(c)]
            })
            .collect();
        for (near, out) in columns.windows(3).zip(&mut out[1..]) {
            let middle = |a: f32, b: f32, c: f32| a.min(b).max(a.max(b).min(c));
            let highest_low = near[0][0].max(near[1][0]).max(near[2][0]);
            let lowest_high = near[0][2].min(near[1][2]).min(near[2][2]);
            let inner = middle(near[0][1], near[1][1], near[2][1]);
            *out = middle(highest_low, inner, lowest_high);
        }
    }
    out
}

/// Means over about `reach` pixels, which do not go across edges: neither those of the picture
/// nor steps of about `step` in the map (a recursive filter after Gastal and Oliveira, 2011).
/// `sure` is how much each value counts.
fn smooth(map: &mut [f32], sure: &[f32], image: &Image, reach: f32, step: f32, rounds: usize) {
    let (w, h) = (image.width as usize, image.height as usize);
    // How much is passed on between two neighbors.
    let decay = (-std::f32::consts::SQRT_2 / reach).exp();
    let color = reach / 40.0;
    let pixels = image.rgb.as_chunks::<3>().0;
    let table: Vec<f32> = (0..=255 * 3)
        .map(|i| decay.powf(1.0 + i as f32 * color))
        .collect();
    let pass = |i: usize, j: usize| {
        let (a, b) = (pixels[i], pixels[j]);
        let difference: usize = (0..3).map(|c| a[c].abs_diff(b[c]) as usize).sum();
        let away = (map[i] - map[j]) / step;
        table[difference] / (1.0 + (away * away) * (away * away))
    };
    let mut across = vec![0f32; w * h];
    let mut down = vec![0f32; w * h];
    for i in 0..w * h {
        if i % w > 0 {
            across[i] = pass(i - 1, i);
        }
        if i >= w {
            down[i] = pass(i - w, i);
        }
    }
    let mut values: Vec<f32> = map.iter().zip(sure).map(|(d, sure)| d * sure).collect();
    let mut weights = sure.to_vec();
    // The same for the values and for how sure they are. Dividing them comes last.
    for sums in [&mut values, &mut weights] {
        for _ in 0..rounds {
            for (row, across) in sums.chunks_exact_mut(w).zip(across.chunks_exact(w)) {
                let mut last = row[0];
                for (value, part) in row.iter_mut().zip(across) {
                    *value += (last - *value) * part;
                    last = *value;
                }
                for x in (1..w).rev() {
                    row[x - 1] += (row[x] - row[x - 1]) * across[x];
                }
            }
            let mix = |to: &mut [f32], from: &[f32], parts: &[f32]| {
                for ((to, from), part) in to.iter_mut().zip(from).zip(parts) {
                    *to += (from - *to) * part;
                }
            };
            for y in 1..h {
                let (above, here) = sums.split_at_mut(y * w);
                mix(&mut here[..w], &above[(y - 1) * w..], &down[y * w..][..w]);
            }
            for y in (1..h).rev() {
                let (above, here) = sums.split_at_mut(y * w);
                mix(&mut above[(y - 1) * w..], &here[..w], &down[y * w..][..w]);
            }
        }
    }
    for ((d, value), weight) in map.iter_mut().zip(values).zip(weights) {
        *d = value / weight.max(1e-6);
    }
}

fn linear(value: u8) -> f32 {
    (value as f32 / 255.0).powf(2.2)
}

/// How much brighter the right picture is, for each color, where both show the same.
fn gain(left: &Image, right: &Image, coarse: &Coarse) -> [f32; 3] {
    let (w, h) = (left.width as usize, left.height as usize);
    let (cw, ch) = coarse.size;
    let mut ratios: [Vec<f32>; 3] = Default::default();
    for (i, disparity) in coarse.map.iter().enumerate() {
        let (x, y) = ((i % cw) * w / cw, (i / cw) * h / ch);
        let there = x as f32 - disparity * w as f32;
        if *disparity == NONE || there < 0.0 || there >= w as f32 {
            continue;
        }
        for (c, ratios) in ratios.iter_mut().enumerate() {
            let a = left.rgb[(y * w + x) * 3 + c];
            let b = right.rgb[(y * w + there as usize) * 3 + c];
            // Neither noise nor what is too bright to be measured.
            if (30..245).contains(&a) && (30..245).contains(&b) {
                ratios.push(linear(b) / linear(a));
            }
        }
    }
    ratios.map(|ratios| {
        if ratios.len() < 100 {
            return 1.0;
        }
        quantile(&sorted(ratios.into_iter()), 0.5).clamp(0.5, 2.0)
    })
}

fn with_gain(image: &Image, gain: [f32; 3]) -> Image {
    let tables: [[u8; 256]; 3] = gain.map(|gain| {
        std::array::from_fn(|i| ((linear(i as u8) * gain).powf(1.0 / 2.2) * 255.0 + 0.5) as u8)
    });
    let mut out = image.clone();
    for pixel in out.rgb.as_chunks_mut::<3>().0 {
        for (value, table) in pixel.iter_mut().zip(&tables) {
            *value = table[*value as usize];
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_testkit::Rng;

    const W: usize = 320;
    const H: usize = 240;

    /// Spots of all sizes, which can be recognized everywhere.
    fn texture(seed: u64) -> Vec<[u8; 3]> {
        let mut rng = Rng(seed);
        let grid: Vec<[f32; 3]> = (0..200 * 80)
            .map(|_| std::array::from_fn(|_| rng.below(200) as f32 + 25.0))
            .collect();
        let of = |x: usize, y: usize| {
            let (cx, cy) = (x / 5, y / 5);
            let (px, py) = ((x % 5) as f32 / 5.0, (y % 5) as f32 / 5.0);
            std::array::from_fn(|c| {
                let at = |x: usize, y: usize| grid[y * 200 + x][c];
                let above = at(cx, cy) * (1.0 - px) + at(cx + 1, cy) * px;
                let below = at(cx, cy + 1) * (1.0 - px) + at(cx + 1, cy + 1) * px;
                (above * (1.0 - py) + below * py) as u8
            })
        };
        (0..H + 20)
            .flat_map(|y| (0..2 * W).map(move |x| (x, y)))
            .map(|(x, y)| of(x, y))
            .collect()
    }

    /// Something near in front of a wall. Both are moved by so many pixels between the eyes,
    /// and the right picture is lower and darker.
    fn pair(wall: i32, near: i32, lower: usize) -> [Image; 2] {
        let (behind, front) = (texture(1), texture(2));
        let eye = |right: bool| {
            let mut image = Image::new(W as u32, H as u32);
            for (i, pixel) in image.rgb.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let (x, y) = (i % W, i / W + if right { 0 } else { lower });
                let moved = |by: i32| (x as i32 + 160 + if right { by } else { 0 }) as usize;
                let place = moved(near);
                let on_it = (280..370).contains(&place) && (80..180).contains(&y);
                let from = if on_it {
                    front[y * 2 * W + place]
                } else {
                    behind[y * 2 * W + moved(wall)]
                };
                *pixel = from.map(|c| if right { (c as f32 * 0.9) as u8 } else { c });
            }
            image
        };
        [eye(false), eye(true)]
    }

    #[test]
    fn finds_how_far_things_have_moved() {
        // Also with lenses that point in different directions, as those of the Nintendo 3DS.
        for (wall, near, lower) in [(2, 14, 0), (-38, -25, 0), (4, 20, 3)] {
            let [left, right] = pair(wall, near, lower);
            let found = depth(&left, &right).unwrap();
            assert_eq!((found.width, found.height), (W as u32, H as u32));
            for (eye, map) in found.eyes.iter().enumerate() {
                // In the middle of the near thing, and beside it.
                let move_by = |by: i32| if eye == 1 { by } else { 0 };
                let here = 325 - 160 - move_by(near);
                for (x, expected) in [(here, near), (here - 90, wall), (here + 90, wall)] {
                    let at = |y: usize| map[y * W + x as usize] * W as f32;
                    let mean = (110..150).map(at).sum::<f32>() / 40.0;
                    let off = (mean - expected as f32).abs();
                    assert!(off < 0.5, "{mean} instead of {expected} at {x} of {eye}");
                }
            }
            let off = (found.skew[0] - lower as f32 / H as f32).abs();
            assert!(off < 0.4 / H as f32, "{:?} for {lower}", found.skew);
            assert!(
                found.gain.iter().all(|g| (0.7..0.9).contains(g)),
                "{:?}",
                found.gain
            );
            let subject = found.subject * W as f32;
            assert!(subject > wall as f32 - 1.0 && subject < near as f32 + 1.0);
        }
    }

    #[test]
    fn odd_pictures_do_no_harm() {
        let blank = Image::new(200, 100);
        let found = depth(&blank, &blank).unwrap();
        assert!(found
            .eyes
            .iter()
            .flatten()
            .all(|d| d.is_finite() && d.abs() <= 0.3));
        assert!(depth(&blank, &Image::new(100, 200)).is_none());
        assert!(depth(&Image::new(3, 3), &Image::new(3, 3)).is_none());
        assert!(depth(&Image::new(0, 0), &Image::new(0, 0)).is_none());
        // Very long ones, and noise that has nothing in common.
        let mut rng = Rng(3);
        for (w, h) in [(3000, 32), (33, 1200), (97, 61)] {
            let mut noise = || {
                let mut image = Image::new(w, h);
                image.rgb.fill_with(|| rng.next_u64() as u8);
                image
            };
            let found = depth(&noise(), &noise()).unwrap();
            assert!(found.eyes.iter().flatten().all(|d| d.is_finite()));
            assert_eq!(found.eyes[0].len(), (found.width * found.height) as usize);
        }
    }
}
