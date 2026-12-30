//! Finds candidates by the colors of very small pictures. A [`crate::Fingerprint`] says which
//! part is brighter than the next, which compression turns around where both are about the
//! same: in a sky, a wall or the dark. The colors themselves hardly change there.

use memories_codec::image::Image;
use std::collections::HashMap;

/// Largest difference of one color of a cell between copies, and of all on average.
const MOST: u8 = 40;
const MOST_ON_AVERAGE: u32 = 6;
/// Photos looked at in one place, when many look the same, such as pages of text.
const MOST_IN_PLACE: usize = 500;
/// Candidates of one photo. The nearest are kept.
const MOST_FOUND: usize = 16;
/// Of a place in the index: brightness of the four quarters, then two colors.
const WIDTHS: [i32; 6] = [24, 24, 24, 24, 20, 20];
/// How far apart copies are there at most.
const REACH: [i32; 6] = [8, 8, 8, 8, 4, 4];

/// The colors of 4 times 4 cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Small([u8; 48]);

impl Small {
    /// From a thumbnail of 8 pixels or more.
    pub fn new(image: &Image) -> Self {
        let (w, h) = (image.width as usize, image.height as usize);
        let mut out = [0; 48];
        for (i, cell) in out.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let (column, row) = (i % 4, i / 4);
            // Cells share pixels if the sides cannot be divided by four.
            let (x0, y0) = (column * w / 4, row * h / 4);
            let x1 = ((column + 1) * w).div_ceil(4).max(x0 + 1);
            let y1 = ((row + 1) * h).div_ceil(4).max(y0 + 1);
            let mut sum = [0u32; 3];
            for y in y0..y1 {
                let line = &image.rgb[(y * w + x0) * 3..(y * w + x1) * 3];
                for pixel in line.as_chunks::<3>().0 {
                    (0..3).for_each(|c| sum[c] += pixel[c] as u32);
                }
            }
            *cell = sum.map(|sum| (sum / ((x1 - x0) * (y1 - y0)) as u32) as u8);
        }
        Self(out)
    }

    /// Sum of all differences, if the two can be copies.
    fn distance(&self, other: &Self) -> Option<u32> {
        let mut sum = 0;
        let mut most = 0;
        for (a, b) in self.0.iter().zip(&other.0) {
            let apart = a.abs_diff(*b);
            sum += apart as u32;
            most = most.max(apart);
        }
        (most <= MOST && sum <= MOST_ON_AVERAGE * 48).then_some(sum)
    }

    fn position(&self) -> [i32; 6] {
        let mut out = [0; 6];
        for (i, [r, g, b]) in self.0.as_chunks::<3>().0.iter().enumerate() {
            let [r, g, b] = [*r, *g, *b].map(i32::from);
            out[i / 8 * 2 + i % 4 / 2] += r + 2 * g + b;
            out[4] += r - g;
            out[5] += b - g;
        }
        let [a, b, c, d, red, blue] = out;
        [a / 16, b / 16, c / 16, d / 16, red / 16, blue / 16]
    }
}

type Place = [i8; 6];

/// Pairs of indices whose small pictures are close, and that `can_be` copies by what else is
/// known about them. `times` are those of the photos, if known: photos that both have one are
/// only compared if it is the same. `None` when `cancelled`, which is asked now and then.
pub fn near(
    small: &[Small],
    times: &[Option<i64>],
    can_be: impl Fn(u32, u32) -> bool,
    cancelled: &dyn Fn() -> bool,
) -> Option<Vec<(u32, u32)>> {
    let mut pairs = Vec::new();
    let mut found: Vec<(u32, u32)> = Vec::new();
    let look = |found: &mut Vec<(u32, u32)>, a: (u32, &Small), b: (u32, &Small)| {
        if let Some(distance) = a.1.distance(b.1).filter(|_| can_be(a.0, b.0)) {
            found.push((distance, b.0));
        }
    };
    let mut keep = |found: &mut Vec<(u32, u32)>, a: u32| {
        found.sort_unstable();
        found.truncate(MOST_FOUND);
        pairs.extend(found.drain(..).map(|(_, b)| (a.min(b), a.max(b))));
    };

    let mut order: Vec<u32> = (0..small.len() as u32).collect();
    let time = |i: u32| times[i as usize];
    order.sort_unstable_by_key(|&i| (time(i), i));
    for group in order.chunk_by(|a, b| time(*a) == time(*b)) {
        if time(group[0]).is_none() {
            continue;
        }
        for (n, &a) in group.iter().enumerate() {
            if n % 1000 == 0 && group.len() > 1 && cancelled() {
                return None;
            }
            for &b in group[n + 1..].iter().take(MOST_IN_PLACE) {
                let [one, other] = [a, b].map(|i| (i, &small[i as usize]));
                look(&mut found, one, other);
            }
            keep(&mut found, a);
        }
    }

    // All in their places, and those without a time look around. Each with its picture, so that
    // those of a place are read one after the other.
    let place =
        |at: [i32; 6]| -> Place { std::array::from_fn(|c| at[c].div_euclid(WIDTHS[c]) as i8) };
    let all = order.iter().map(|&i| {
        let own = small[i as usize];
        (place(own.position()), i, own)
    });
    let mut placed: Vec<(Place, u32, Small)> = all.collect();
    placed.sort_unstable_by_key(|(place, i, _)| (*place, *i));
    let mut places: HashMap<Place, &[(Place, u32, Small)]> = HashMap::new();
    for group in placed.chunk_by(|a, b| a.0 == b.0) {
        places.insert(group[0].0, group);
    }
    let without = placed.iter().filter(|(_, i, _)| time(*i).is_none());
    for (n, (own, a, picture)) in without.enumerate() {
        if n % 1000 == 0 && cancelled() {
            return None;
        }
        let at = picture.position();
        // Where a copy can be in each direction, if this one is close to the edge.
        let next: [Option<i8>; 6] = std::array::from_fn(|c| {
            let within = at[c].rem_euclid(WIDTHS[c]);
            match within {
                _ if within < REACH[c] => Some(own[c] - 1),
                _ if within >= WIDTHS[c] - REACH[c] => Some(own[c] + 1),
                _ => None,
            }
        });
        for which in 0u32..1 << own.len() {
            let other = |c: usize| which >> c & 1 == 1;
            if (0..own.len()).any(|c| other(c) && next[c].is_none()) {
                continue;
            }
            let there = std::array::from_fn(|c| next[c].filter(|_| other(c)).unwrap_or(own[c]));
            let Some(group) = places.get(&there) else {
                continue;
            };
            for (_, b, other) in group.iter().take(MOST_IN_PLACE) {
                // The other one looks as well, if it has no time either.
                if b > a || time(*b).is_some() {
                    look(&mut found, (*a, picture), (*b, other));
                }
            }
        }
        keep(&mut found, *a);
    }
    pairs.sort_unstable();
    pairs.dedup();
    Some(pairs)
}
