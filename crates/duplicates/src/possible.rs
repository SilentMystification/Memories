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
const MOST_BITS: u32 = 14;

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

/// The fingerprints that changed copies of a photo would have, from its thumbnail of 64 pixels.
pub fn changed_prints(image: &Image) -> Vec<Fingerprint> {
    let tiny = small(image, 32);
    let turned = |orientation| Fingerprint::new(&tiny.clone().oriented(orientation));
    let mut out: Vec<Fingerprint> = (2..=8).map(turned).collect();
    let whole = shape(image);
    let mut add = |part: Part| {
        // As the thumbnail of such a copy would be, because its few pixels matter.
        let shape = whole * part.w / part.h;
        let (width, height) = grid_for(shape, 32);
        let mut copy = Image::new(width as u32, height as u32);
        let cells = cells(image, part, width, height);
        let pixels = copy.rgb.as_chunks_mut::<3>().0.iter_mut();
        for (pixel, cell) in pixels.zip(cells) {
            *pixel = cell.map(|v| (v + 0.5) as u8);
        }
        out.push(Fingerprint::new(&copy));
    };
    parts(whole, whole).into_iter().skip(1).for_each(&mut add);
    // The shape of a small thumbnail is not exact.
    let other = SHAPES.iter().filter(|s| (*s / whole).ln().abs() > 0.06);
    other.for_each(|shape| add(middle(whole, *shape, 1.0)));
    out
}

/// To look up fingerprints that are close to one.
pub struct Index<'a> {
    prints: &'a [Fingerprint],
    /// For each band, all of them ordered by it.
    orders: Vec<Vec<u32>>,
}

impl<'a> Index<'a> {
    pub fn new(prints: &'a [Fingerprint]) -> Self {
        let order = |band: usize| {
            let mut order: Vec<u32> = (0..prints.len() as u32).collect();
            order.sort_unstable_by_key(|&i| (prints[i as usize].band(band), i));
            order
        };
        let orders = (0..BANDS).map(order).collect();
        Self { prints, orders }
    }

    /// Adds the places of those that are close, some of them more than once.
    pub fn near(&self, print: Fingerprint, found: &mut Vec<u32>) {
        for (band, order) in self.orders.iter().enumerate() {
            let own = print.band(band);
            let of = |i: &u32| self.prints[*i as usize];
            let start = order.partition_point(|i| of(i).band(band) < own);
            let same = order[start..].iter().take(MAX_NEIGHBORS);
            let same = same.take_while(|i| of(i).band(band) == own);
            found.extend(same.filter(|i| (of(i).0 ^ print.0).count_ones() <= MOST_BITS));
        }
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

fn small(image: &Image, longest: u32) -> Image {
    let most = image.width.max(image.height);
    if most <= longest {
        return image.clone();
    }
    let side = |side: u32| (side * longest).div_ceil(most).max(1);
    image.shrunk(side(image.width), side(image.height))
}

/// Where `other` is in `whole`, and how much it is like that part.
fn place(whole: &Image, other: &Image) -> (Part, f32) {
    let (of, wanted) = (shape(whole), shape(other));
    let coarse = (small(whole, 48), small(other, 48));
    let compare = |pictures: &(Image, Image), longest: usize| {
        let (columns, rows) = grid_for(wanted, longest);
        let light = move |image: &Image, part| -> Vec<f32> {
            let cells = cells(image, part, columns, rows);
            cells.iter().map(luminance).collect()
        };
        let goal = light(&pictures.1, WHOLE);
        let whole = pictures.0.clone();
        move |part: Part| likeness(&light(&whole, part), &goal)
    };
    let rate = compare(&coarse, 12);
    let starts = parts(of, wanted).into_iter().map(|part| (part, rate(part)));
    // An untouched copy keeps its place if nothing is clearly better.
    let best = starts.reduce(|a, b| if b.1 > a.1 + 0.002 { b } else { a });
    let (mut part, _) = best.expect("there are parts");
    let fine = (small(whole, 128), small(other, 128));
    let largest = middle(of, wanted, 1.0);
    let mut like = 0.0;
    for (pictures, longest, steps) in [
        (&coarse, 16, &[0.05, 0.025, 0.0125][..]),
        (&fine, 40, &[0.0125, 0.006, 0.003, 0.0015][..]),
    ] {
        let rate = compare(pictures, longest);
        like = rate(part);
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
                let next = next.into_iter().map(|part| (part, rate(part)));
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
    let tiny = [small(a, 32), small(b, 32)];
    // Which of them shows more is only clear once each was laid on the other.
    let placed = [false, true].map(|swapped| {
        let mut best: Option<(f32, u16)> = None;
        let (whole, other) = if swapped {
            (&tiny[1], &tiny[0])
        } else {
            (&tiny[0], &tiny[1])
        };
        let wanted = shape(other);
        let (columns, rows) = grid_for(wanted, 12);
        let light = |image: &Image, part: Part| -> Vec<f32> {
            let cells = cells(image, part, columns, rows);
            cells.iter().map(luminance).collect()
        };
        let goal = light(other, WHOLE);
        for orientation in 1..=8 {
            let whole = whole.clone().oriented(orientation);
            for part in parts(shape(&whole), wanted) {
                if part.w * part.h < LEAST * 0.8 {
                    continue;
                }
                let like = likeness(&light(&whole, part), &goal);
                // The simplest explanation wins if others are hardly better.
                if best.is_none_or(|(least, _)| like > least + 0.002) {
                    best = Some((like, orientation));
                }
            }
        }
        let (_, orientation) = best.unwrap_or((0.0, 1));
        let (whole, other) = if swapped { (b, a) } else { (a, b) };
        let whole = whole.clone().oriented(orientation);
        let (part, like) = place(&whole, other);
        (swapped, orientation, whole, other, part, like)
    });
    let [first, second] = placed;
    let better = second.5 > first.5 + 0.0005;
    let (swapped, orientation, whole, other, part, _) = if better { second } else { first };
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
    fn names_of_copies() {
        assert!(same_name("DSC01234", "dsc01234-edited (2)"));
        assert!(same_name("DSC01234", "DSC01234"));
        assert!(!same_name("DSC01234", "DSC012345"));
        assert!(!same_name("DSC01234", "DSC01235"));
        assert!(!same_name("photo", "photo 2"));
        // A cut in the middle of a character.
        assert!(!same_name("ab123", "äbc1234"));
    }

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
