//! Finds copies of the same picture: identical files, and files that were
//! resized, recompressed or converted. Pictures that merely look alike, such as
//! two shots of a burst, are not copies.
//!
//! 1. Equal content hashes are exact copies.
//! 2. A [`Fingerprint`] of 128 brightness comparisons barely changes when a
//!    picture is resized or recompressed. Similar fingerprints are candidates.
//!    So are similar colors of a [`Small`] picture, which also holds in flat areas.
//! 3. [`same_picture`] compares the pixels of two candidates and decides. [`same_parts`] looks
//!    closer, for pairs of which less is certain.
//!
//! Everything works on thumbnails, so originals are not read again.

mod card;
mod possible;
mod small;

pub use card::{NotFound, OnCard, Pending, AT_ONCE};
pub use possible::{
    compare, confidence, same_name, Changes, Comparison, Evidence, Index, Part, Sums, Time,
    LEAST_CONFIDENCE,
};
pub use small::{near, Small};

use memories_codec::image::Image;
use std::collections::HashMap;

/// Most differing bits between copies. With one band more than differences, at
/// least one band is always equal, so no pair is overlooked.
const MAX_BITS: u32 = 9;
const BANDS: usize = MAX_BITS as usize + 1;
/// Photos compared with each other when many share a band, such as black frames.
const MAX_NEIGHBORS: usize = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Fingerprint(pub u128);

fn brightness(p: &[u8; 3]) -> f32 {
    0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32
}

/// Mean brightness of each cell of a grid laid over the image.
fn grid(image: &Image, columns: usize, rows: usize) -> Vec<f32> {
    let (w, h) = (image.width as usize, image.height as usize);
    let mut out = Vec::with_capacity(columns * rows);
    for row in 0..rows {
        for column in 0..columns {
            // Cells overlap or repeat pixels when the image is very small.
            let (x0, y0) = (column * w / columns, row * h / rows);
            let x1 = ((column + 1) * w).div_ceil(columns).max(x0 + 1);
            let y1 = ((row + 1) * h).div_ceil(rows).max(y0 + 1);
            let mut sum = 0.0;
            for y in y0..y1 {
                let line = &image.rgb[(y * w + x0) * 3..(y * w + x1) * 3];
                sum += line.as_chunks::<3>().0.iter().map(brightness).sum::<f32>();
            }
            out.push(sum / ((x1 - x0) * (y1 - y0)) as f32);
        }
    }
    out
}

impl Fingerprint {
    /// From a thumbnail of about 32 pixels.
    pub fn new(image: &Image) -> Self {
        Self::from_grids(&grid(image, 9, 8), &grid(image, 8, 9))
    }

    /// From the brightness of 9 times 8 and of 8 times 9 cells.
    fn from_grids(across: &[f32], down: &[f32]) -> Self {
        let mut bits = 0u128;
        for row in across.as_chunks::<9>().0.iter() {
            for pair in row.windows(2) {
                bits = bits << 1 | (pair[0] < pair[1]) as u128;
            }
        }
        for i in 0..64 {
            bits = bits << 1 | (down[i] < down[i + 8]) as u128;
        }
        Self(bits)
    }

    fn band(self, band: usize) -> u16 {
        let (from, to) = (band * 128 / BANDS, (band + 1) * 128 / BANDS);
        (self.0 >> from) as u16 & ((1 << (to - from)) - 1)
    }
}

/// Pairs of indices whose fingerprints are close, without repetition.
pub fn candidates(fingerprints: &[Fingerprint]) -> Vec<(u32, u32)> {
    let mut pairs = Vec::new();
    let mut order: Vec<u32> = (0..fingerprints.len() as u32).collect();
    let at = |i: u32| fingerprints[i as usize];
    for band in 0..BANDS {
        order.sort_unstable_by_key(|&i| (at(i).band(band), at(i), i));
        for group in order.chunk_by(|&a, &b| at(a).band(band) == at(b).band(band)) {
            for (n, &a) in group.iter().enumerate() {
                for &b in group[n + 1..].iter().take(MAX_NEIGHBORS) {
                    let differing = at(a).0 ^ at(b).0;
                    // Found already through an earlier equal band?
                    let earlier = (0..band).any(|e| at(a).band(e) == at(b).band(e));
                    if differing.count_ones() <= MAX_BITS && !earlier {
                        pairs.push((a.min(b), a.max(b)));
                    }
                }
            }
        }
    }
    pairs.sort_unstable();
    pairs.dedup();
    pairs
}

/// Whether two sizes can be the same picture, allowing for rounding.
pub fn same_shape(a: (u32, u32), b: (u32, u32)) -> bool {
    let (apart, _) = rounded(a, b);
    apart <= 1.5
}

/// Also true if the sides of the copy were rounded to a multiple of 16, as some programs do:
/// 640 x 416 instead of 640 x 427.
pub fn nearly_same_shape(a: (u32, u32), b: (u32, u32)) -> bool {
    let (apart, share) = rounded(a, b);
    apart <= 1.5 || apart < 16.0 && share <= 0.03
}

/// By how many pixels a side of the smaller differs from that of an exact copy, and which
/// share of the side that is.
fn rounded((w1, h1): (u32, u32), (w2, h2): (u32, u32)) -> (f64, f64) {
    let (w1, h1, w2, h2) = (w1 as f64, h1 as f64, w2 as f64, h2 as f64);
    // Scale the larger to the width of the smaller: heights differ by rounding.
    let (small, large) = if w1 <= w2 {
        ((w1, h1), (w2, h2))
    } else {
        ((w2, h2), (w1, h1))
    };
    let expected_h = large.1 * small.0 / large.0;
    let expected_w = large.0 * small.1 / large.1;
    let (h, w) = ((expected_h - small.1).abs(), (expected_w - small.0).abs());
    (h.min(w), (h / small.1).min(w / small.0))
}

/// Compares two thumbnails of up to 256 pixels or so. Compression changes all
/// pixels a little; a different moment changes some of them a lot.
pub fn same_picture(a: &Image, b: &Image) -> bool {
    is_same(difference(a, b))
}

/// Judges a result of [`difference`].
pub fn is_same((mean, worst): (f32, f32)) -> bool {
    mean <= MEAN_LIMIT && worst <= CELL_LIMIT
}

/// Weaker than [`is_same`]: also true for shots of a burst. Damage is one of the
/// possible reasons for the spot.
pub fn is_same_but_for_a_spot((mean, _): (f32, f32)) -> bool {
    mean <= MEAN_LIMIT
}

/// Whether the same parts of both are brighter than the rest. Two pages of text or two pictures
/// of a sky hardly differ in [`difference`], because most of them is empty: this looks at what
/// is not. False if there is nothing to see.
pub fn same_parts(a: &Image, b: &Image) -> bool {
    // Cells of about 4 pixels.
    let (w, h) = (a.width.min(b.width), a.height.min(b.height));
    let (columns, rows) = ((w as usize / 4).max(1), (h as usize / 4).max(1));
    let [a, b] = [a, b].map(|image| {
        let mut cells = grid(image, columns, rows);
        let mean = cells.iter().sum::<f32>() / cells.len() as f32;
        cells.iter_mut().for_each(|cell| *cell -= mean);
        cells
    });
    let sum = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
    let (own, other) = (sum(&a, &a), sum(&b, &b));
    let least = LEAST_CONTRAST * LEAST_CONTRAST * a.len() as f32;
    own.min(other) >= least && sum(&a, &b) >= LEAST_IN_COMMON * (own * other).sqrt()
}

/// Limits for [`same_parts`]. In measurements, copies have at least 0.88 in common, other pages
/// and a small subject that moved at most 0.78.
const LEAST_IN_COMMON: f32 = 0.85;
const LEAST_CONTRAST: f32 = 2.0;

/// Mean and largest difference between averages of 4x4 pixels, of 255.
pub fn difference(a: &Image, b: &Image) -> (f32, f32) {
    let (width, height) = (a.width.min(b.width), a.height.min(b.height));
    let (a, b) = (a.shrunk(width, height), b.shrunk(width, height));
    let cell = 4;
    let (columns, rows) = (
        width.div_ceil(cell) as usize,
        height.div_ceil(cell) as usize,
    );
    let mut total = 0.0;
    let mut worst: f32 = 0.0;
    for row in 0..rows {
        for column in 0..columns {
            // Averaging small cells removes most noise of compression.
            let (mut sum, mut count) = ([0i32; 3], 0);
            for y in row * 4..(row * 4 + 4).min(height as usize) {
                for x in column * 4..(column * 4 + 4).min(width as usize) {
                    let i = (y * width as usize + x) * 3;
                    for (c, sum) in sum.iter_mut().enumerate() {
                        *sum += a.rgb[i + c] as i32 - b.rgb[i + c] as i32;
                    }
                    count += 1;
                }
            }
            let difference = sum.iter().map(|s| s.abs()).sum::<i32>() as f32 / (3 * count) as f32;
            total += difference;
            worst = worst.max(difference);
        }
    }
    (total / (columns * rows) as f32, worst)
}

/// Limits for [`difference`]. In the tests, copies stay below 2.4 and 24, while
/// a subject or camera that moved a little gives at least 76 somewhere, and
/// slightly brighter edits have a mean above 14.
const MEAN_LIMIT: f32 = 4.0;
const CELL_LIMIT: f32 = 36.0;

/// Members of a set that others are compared with before they join it.
const MOST_COMPARED: usize = 32;

/// Joins pairs into sets. Those that the user `told` are the same always join, whatever
/// their times are. Pass the most certain of the other `pairs` first. `taken` holds the
/// capture time of every photo, if known: photos with different times never
/// share a set, even if a copy without a time matches both of them. The same goes for two
/// that `apart` says are different.
///
/// Sets are ordered by their first member, and so are the members. Photos
/// without a partner are left out.
pub fn sets(
    taken: &[Option<i64>],
    told: &[(u32, u32)],
    pairs: impl IntoIterator<Item = (u32, u32)>,
    apart: impl Fn(u32, u32) -> bool,
) -> Vec<Vec<u32>> {
    let count = taken.len();
    // Of each set, stored at its root.
    let mut taken = taken.to_vec();
    let mut parent: Vec<u32> = (0..count as u32).collect();
    // Of each set with several members, at its root. Enough of them to tell.
    let mut some: HashMap<u32, Vec<u32>> = HashMap::new();
    fn root(parent: &mut [u32], mut i: u32) -> u32 {
        while parent[i as usize] != i {
            // Halving the path keeps later searches short.
            parent[i as usize] = parent[parent[i as usize] as usize];
            i = parent[i as usize];
        }
        i
    }
    let told = told.iter().map(|pair| (*pair, true));
    for ((a, b), told) in told.chain(pairs.into_iter().map(|pair| (pair, false))) {
        let (a, b) = (root(&mut parent, a), root(&mut parent, b));
        let (first, second) = (a.min(b) as usize, a.max(b) as usize);
        if let (Some(x), Some(y)) = (taken[first], taken[second]) {
            if x != y && !told {
                continue;
            }
        }
        if a == b {
            continue;
        }
        let of = |root: usize| some.get(&(root as u32)).cloned();
        let mut own = of(first).unwrap_or_else(|| vec![first as u32]);
        let other = of(second).unwrap_or_else(|| vec![second as u32]);
        if !told && own.iter().any(|a| other.iter().any(|b| apart(*a, *b))) {
            continue;
        }
        own.extend(other);
        own.truncate(MOST_COMPARED);
        some.remove(&(second as u32));
        some.insert(first as u32, own);
        taken[first] = taken[first].or(taken[second]);
        parent[second] = first as u32;
    }
    let mut members: HashMap<u32, Vec<u32>> = HashMap::new();
    for i in 0..count as u32 {
        let root = root(&mut parent, i);
        if root != i {
            members.entry(root).or_insert_with(|| vec![root]).push(i);
        }
    }
    let mut out: Vec<Vec<u32>> = members.into_values().collect();
    out.sort_unstable();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_testkit::Rng;

    #[test]
    fn joins_pairs() {
        let result = sets(&[None; 8], &[], [(5, 6), (1, 3), (3, 7), (6, 5)], |_, _| {
            false
        });
        assert_eq!(result, [vec![1, 3, 7], vec![5, 6]]);
        assert!(sets(&[None; 3], &[], [], |_, _| false).is_empty());
    }

    #[test]
    fn a_copy_of_two_shots_joins_only_one() {
        let shots = |a: u32, b: u32| a.min(b) == 0 && a.max(b) == 1;
        let result = sets(&[None; 4], &[], [(0, 2), (1, 2), (3, 1)], shots);
        assert_eq!(result, [[0, 2], [1, 3]]);
        // Unless the user knows better, also against the times.
        let taken = [Some(1), Some(2), None, None];
        let result = sets(&taken, &[(0, 1)], [(0, 2)], shots);
        assert_eq!(result, [[0, 1, 2]]);
    }

    #[test]
    fn a_copy_without_a_time_does_not_join_two_photos() {
        let taken = [Some(1), Some(2), None, None, Some(2)];
        // Photo 2 matches 1 best. Photo 3 is a copy of 2.
        let result = sets(
            &taken,
            &[],
            [(1, 2), (2, 3), (0, 3), (0, 2), (1, 4)],
            |_, _| false,
        );
        assert_eq!(result, [vec![1, 2, 3, 4]]);
    }

    #[test]
    fn finds_every_close_pair() {
        let mut rng = Rng(1);
        let mut random = || (rng.next_u64() as u128) << 64 | rng.next_u64() as u128;
        let mut prints: Vec<Fingerprint> = (0..2000).map(|_| Fingerprint(random())).collect();
        let mut expected = Vec::new();
        for i in 0..200u32 {
            // Up to nine bits, spread over different bands.
            let bits = (0..i % 10).fold(0, |b, n| b | 1u128 << ((i * 7 + n * 17) % 128));
            expected.push((i, prints.len() as u32));
            prints.push(Fingerprint(prints[i as usize].0 ^ bits));
        }
        assert_eq!(candidates(&prints), expected);
    }
}
