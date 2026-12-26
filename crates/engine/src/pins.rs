//! Where the photos of a window are on the map, sorted so that those of any part of it, at any
//! zoom, are found at once: with a million photos, a frame needs a few hundred searches in a
//! sorted list.

use crate::Scene;
use memories_core::PhotoId;
use memories_places::{map::project, NOWHERE};
use std::ops::Range;

/// Left, top, right, bottom, each from 0 to 1.
pub type Part = [f64; 4];

/// Finest squares: about 2 m wide at the equator.
const FINEST: u32 = 24;
/// Squares in a row or column that are looked at, whatever is asked for.
const MOST_SQUARES: f64 = 200.0;

/// Photos that are at about the same place, seen from so far.
#[derive(Clone, Debug, PartialEq)]
pub struct Pin {
    /// The middle of all of them, from 0 to 1.
    pub at: [f64; 2],
    pub count: usize,
    /// Of the places in [`Pins::photos`].
    pub ranges: Vec<Range<usize>>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Pins {
    /// The bits of both positions in turn, which keeps neighbors together.
    codes: Vec<u64>,
    /// In the same order.
    pub photos: Vec<PhotoId>,
    /// Of all positions before each photo, and one more at the end.
    sums: Vec<[f64; 2]>,
    /// Photos of the window that have no location.
    pub without: usize,
}

/// Puts a zero before each bit.
fn spread(value: u32) -> u64 {
    let mut v = u64::from(value);
    for (shift, mask) in [
        (16, 0x0000_FFFF_0000_FFFF),
        (8, 0x00FF_00FF_00FF_00FF),
        (4, 0x0F0F_0F0F_0F0F_0F0F),
        (2, 0x3333_3333_3333_3333),
        (1, 0x5555_5555_5555_5555),
    ] {
        v = (v | v << shift) & mask;
    }
    v
}

fn code(x: u32, y: u32) -> u64 {
    spread(x) | spread(y) << 1
}

fn fixed(v: f64) -> u32 {
    (v * 4_294_967_296.0) as u32
}

impl Pins {
    /// Takes a while for very many photos, so not on the thread of the UI.
    pub fn new(scene: &Scene) -> Self {
        let photos = &scene.snapshot.photos;
        let rows = scene.layout.photos.iter().map(|photo| photo.row as usize);
        Self::of(rows.map(|row| (photos.id[row], photos.location[row])))
    }

    fn of(photos: impl Iterator<Item = (PhotoId, [i32; 2])>) -> Self {
        let mut all = Vec::new();
        let mut nowhere = Vec::new();
        for (photo, location) in photos {
            if location == NOWHERE {
                nowhere.push(photo);
                continue;
            }
            let at = project(location);
            all.push((code(fixed(at[0]), fixed(at[1])), photo, at));
        }
        // One photo can be in several groups.
        all.sort_unstable_by_key(|(code, photo, _)| (*code, *photo));
        all.dedup_by_key(|(_, photo, _)| *photo);
        nowhere.sort_unstable();
        nowhere.dedup();
        let mut sum = [0.0; 2];
        let mut sums = vec![sum];
        for (_, _, at) in &all {
            sum = [sum[0] + at[0], sum[1] + at[1]];
            sums.push(sum);
        }
        Self {
            codes: all.iter().map(|(code, ..)| *code).collect(),
            photos: all.iter().map(|(_, photo, _)| *photo).collect(),
            sums,
            without: nowhere.len(),
        }
    }

    fn at(&self, index: usize) -> [f64; 2] {
        [0, 1].map(|axis| self.sums[index + 1][axis] - self.sums[index][axis])
    }

    fn middle(&self, ranges: &[Range<usize>]) -> [f64; 2] {
        let count: usize = ranges.iter().map(Range::len).sum();
        [0, 1].map(|i| {
            let sum = |r: &Range<usize>| self.sums[r.end][i] - self.sums[r.start][i];
            ranges.iter().map(sum).sum::<f64>() / count.max(1) as f64
        })
    }

    /// The photos in a part of the map. Those closer than about `near` are together, the
    /// largest first. All of their squares count, also beyond the edge of the part.
    pub fn find(&self, part: Part, near: f64) -> Vec<Pin> {
        let level = (1.0 / near.max(1e-9))
            .log2()
            .floor()
            .clamp(0.0, FINEST as f64) as u32;
        let squares = f64::from(1u32 << level);
        let bounds = |low: f64, high: f64| {
            let low = (low.clamp(0.0, 1.0) * squares).floor().min(squares - 1.0);
            let high = (high.clamp(0.0, 1.0) * squares).floor().min(squares - 1.0);
            low as u32..=high.min(low + MOST_SQUARES) as u32
        };
        let shift = 32 - level;
        let mut found: Vec<(Range<usize>, [f64; 2])> = Vec::new();
        for y in bounds(part[1], part[3]) {
            for x in bounds(part[0], part[2]) {
                let first = match shift {
                    32 => 0,
                    _ => code(x << shift, y << shift),
                };
                let last = first | (1u64 << (2 * shift - 1)).wrapping_mul(2).wrapping_sub(1);
                let from = self.codes.partition_point(|code| *code < first);
                let end = from + self.codes[from..].partition_point(|code| *code <= last);
                if from < end {
                    let range = from..end;
                    let at = self.middle(std::slice::from_ref(&range));
                    found.push((range, at));
                }
            }
        }
        found.sort_by_key(|(range, _)| (std::cmp::Reverse(range.len()), range.start));
        // The edge between two squares can go through a town.
        let mut out: Vec<Pin> = Vec::new();
        for (range, at) in found {
            let close = |pin: &&mut Pin| (pin.at[0] - at[0]).hypot(pin.at[1] - at[1]) < 0.8 * near;
            if let Some(pin) = out.iter_mut().find(close) {
                pin.count += range.len();
                pin.ranges.push(range);
            } else {
                out.push(Pin {
                    at,
                    count: range.len(),
                    ranges: vec![range],
                });
            }
        }
        for pin in &mut out {
            pin.at = self.middle(&pin.ranges);
        }
        out
    }

    /// All photos of a pin.
    pub fn photos_of(&self, pin: &Pin) -> Vec<PhotoId> {
        let ranges = pin.ranges.iter().cloned();
        ranges
            .flat_map(|range| &self.photos[range])
            .copied()
            .collect()
    }

    /// The one that is shown for all of them.
    pub fn face(&self, pin: &Pin) -> Option<PhotoId> {
        let range = pin.ranges.first()?;
        self.photos.get(range.start + range.len() / 2).copied()
    }

    /// Where a photo is.
    pub fn place(&self, photo: PhotoId) -> Option<[f64; 2]> {
        let at = self.photos.iter().position(|other| *other == photo)?;
        Some(self.at(at))
    }

    /// The part of the map with all photos of these ranges, or with all there are.
    pub fn bounds(&self, ranges: Option<&[Range<usize>]>) -> Option<Part> {
        let all = std::slice::from_ref(&(0..self.photos.len())).to_vec();
        let mut out: Option<Part> = None;
        for i in ranges.unwrap_or(&all).iter().cloned().flatten() {
            let [x, y] = self.at(i);
            let [left, top, right, bottom] = out.unwrap_or([x, y, x, y]);
            out = Some([left.min(x), top.min(y), right.max(x), bottom.max(y)]);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROME: [i32; 2] = [41_900_000, 12_500_000];
    const PARIS: [i32; 2] = [48_850_000, 2_350_000];
    const SYDNEY: [i32; 2] = [-33_870_000, 151_210_000];

    fn pins(all: &[(u64, [i32; 2])]) -> Pins {
        Pins::of(all.iter().map(|(id, at)| (PhotoId(*id), *at)))
    }

    const WORLD: Part = [0.0, 0.0, 1.0, 1.0];

    #[test]
    fn photos_of_a_place_are_together_and_come_apart_up_close() {
        let near = [ROME[0] + 2_000, ROME[1]];
        let all = pins(&[
            (1, ROME),
            (2, near),
            (3, PARIS),
            (4, SYDNEY),
            (5, NOWHERE),
            // Twice in the window, as in two groups.
            (3, PARIS),
        ]);
        assert_eq!((all.photos.len(), all.without), (4, 1));
        let counts = |part, near| -> Vec<usize> {
            let found = all.find(part, near);
            found.iter().map(|pin| pin.count).collect()
        };
        assert_eq!(counts(WORLD, 2.0), [4]);
        assert_eq!(counts(WORLD, 0.1), [3, 1]);
        assert_eq!(counts(WORLD, 0.01), [2, 1, 1]);
        let [x, y] = project(ROME);
        let around = [x - 1e-4, y - 1e-4, x + 1e-4, y + 1e-4];
        assert_eq!(counts(around, 1e-3), [2]);
        assert_eq!(counts(around, 1e-6), [1, 1]);
        assert_eq!(counts([0.0, 0.0, 0.1, 0.1], 0.01), [0; 0]);

        let rome = &all.find(WORLD, 0.01)[0];
        let mut photos = all.photos_of(rome);
        photos.sort();
        assert_eq!(photos, [PhotoId(1), PhotoId(2)]);
        assert!(photos.contains(&all.face(rome).unwrap()));
        assert!((rome.at[0] - x).abs() < 1e-6);
        let bounds = all.bounds(Some(&rome.ranges)).unwrap();
        assert!(bounds[3] > bounds[1] && bounds[2] - bounds[0] < 1e-6);
        assert!(all.bounds(None).unwrap()[2] > 0.9);
        let there = all.place(PhotoId(4)).unwrap();
        let expected = project(SYDNEY);
        assert!((0..2).all(|i| (there[i] - expected[i]).abs() < 1e-9));
        assert_eq!(all.place(PhotoId(5)), None);
        assert_eq!(pins(&[]).find(WORLD, 0.1), []);
        assert_eq!(pins(&[]).bounds(None), None);
    }

    /// Compared with looking at each photo.
    #[test]
    fn every_photo_is_in_exactly_one_pin() {
        let mut random = 7u64;
        let mut next = |below: i64| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random % below as u64) as i64
        };
        let all: Vec<(u64, [i32; 2])> = (0..2000)
            .map(|id| {
                let latitude = next(170_000_000) - 85_000_000;
                let longitude = next(360_000_000) - 180_000_000;
                (id, [latitude as i32, longitude as i32])
            })
            .collect();
        let all = pins(&all);
        for near in [0.5, 0.03, 0.007] {
            let found = all.find(WORLD, near);
            let mut photos: Vec<_> = found.iter().flat_map(|pin| all.photos_of(pin)).collect();
            photos.sort();
            assert_eq!(photos.len(), 2000);
            photos.dedup();
            assert_eq!(photos.len(), 2000);
            assert_eq!(found.iter().map(|pin| pin.count).sum::<usize>(), 2000);
        }
    }

    #[test]
    #[ignore = "measurement"]
    fn measure_a_million_photos() {
        let photo = |id: u64| {
            let n = id.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let at = [n % 140_000_000, (n >> 32) % 340_000_000];
            (id, [at[0] as i32 - 70_000_000, at[1] as i32 - 170_000_000])
        };
        let all: Vec<_> = (0..1_000_000).map(photo).collect();
        let start = std::time::Instant::now();
        let all = pins(&all);
        println!("made in {:?}", start.elapsed());
        let start = std::time::Instant::now();
        let found = all.find(WORLD, 0.05);
        println!("{} pins in {:?}", found.len(), start.elapsed());
    }
}
