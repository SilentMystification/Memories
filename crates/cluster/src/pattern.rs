//! Irregular places for photos, from the center outwards.
//!
//! Points are thrown at random, a little farther out each time, and stay where
//! they are not too close to an earlier one. The sequence never changes, however
//! many are needed, so a slot always means the same place. It is made once and
//! shared by all groups.

use std::sync::{Arc, LazyLock, Mutex, PoisonError};

/// Least distance of two places. Photos have a diagonal of 1. This must
/// never change, or all photos get new places.
const APART: f64 = 1.2;
/// Some places want up to this much more distance to earlier ones, so that there
/// are tight spots and loose ones.
const ROOM: f64 = 0.5;
/// Points thrown per area of 1. More would fill gaps that make it irregular.
const THROWN: f64 = 6.0;
/// Slots beyond this get a simpler place, because a damaged catalog could ask for
/// any of them. 4 million in one group.
const LIMIT: usize = 1 << 22;
/// Points made at a time.
const STEP: usize = 4096;
/// Entries of the grid to begin with. A power of two.
const CELLS: usize = 1 << 12;

const NONE: u32 = u32::MAX;

#[derive(Default)]
struct Pattern {
    places: Arc<Vec<[f32; 2]>>,
    /// Which place is in each cell, by a hash of the cell's position. Places in
    /// different cells with the same entry are linked.
    cells: Vec<u32>,
    links: Vec<u32>,
    thrown: u64,
}

static PATTERN: LazyLock<Mutex<Pattern>> = LazyLock::new(Default::default);

/// SplitMix64. Never the same number twice in a row, not even zero.
pub(crate) fn random(seed: u64) -> u64 {
    let mut x = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ x >> 30).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ x >> 27).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ x >> 31
}

/// A direction. Without sine and cosine, whose last digit can differ between
/// systems: one other decision would move all places after it.
fn direction(mut seed: u64) -> [f64; 2] {
    loop {
        seed = random(seed);
        let [x, y] = [seed & 0xFFFF_FFFF, seed >> 32].map(|n| n as f64 / 2f64.powi(31) - 1.0);
        let square = x * x + y * y;
        if (0.01..=1.0).contains(&square) {
            let length = square.sqrt();
            return [x / length, y / length];
        }
    }
}

fn cell([x, y]: [f64; 2]) -> [i32; 2] {
    // So large that everything too close is in this cell or beside it.
    const SIDE: f64 = APART + ROOM;
    [x / SIDE, y / SIDE].map(|v| v.floor() as i32)
}

impl Pattern {
    fn entry(&self, [x, y]: [i32; 2]) -> usize {
        let hash = random((x as u32 as u64) << 32 | y as u32 as u64);
        hash as usize & (self.cells.len() - 1)
    }

    fn is_free(&self, at: [f64; 2], apart: f64) -> bool {
        let [cx, cy] = cell(at);
        for x in cx - 1..=cx + 1 {
            for y in cy - 1..=cy + 1 {
                let mut next = self.cells[self.entry([x, y])];
                while next != NONE {
                    let other = self.places[next as usize].map(f64::from);
                    let [dx, dy] = [other[0] - at[0], other[1] - at[1]];
                    if dx * dx + dy * dy < apart * apart {
                        return false;
                    }
                    next = self.links[next as usize];
                }
            }
        }
        true
    }

    fn link(&mut self, place: usize) {
        let entry = self.entry(cell(self.places[place].map(f64::from)));
        self.links
            .push(std::mem::replace(&mut self.cells[entry], place as u32));
    }

    fn grow(&mut self, count: usize) {
        let mut places = std::mem::take(&mut self.places);
        // Layouts that are being made keep the shorter list.
        Arc::make_mut(&mut places);
        self.places = places;
        while self.places.len() < count {
            if self.places.len() >= self.cells.len() {
                self.cells = vec![NONE; (self.cells.len() * 4).max(CELLS)];
                self.links.clear();
                (0..self.places.len()).for_each(|place| self.link(place));
            }
            let radius = (self.thrown as f64 / (THROWN * std::f64::consts::PI)).sqrt();
            let [x, y] = direction(self.thrown);
            // As precise as it is kept, so that the check is about the result.
            let at = [x * radius, y * radius].map(|v| v as f32);
            let wish = (random(!self.thrown) >> 32) as f64 / 2f64.powi(32);
            self.thrown += 1;
            if self.is_free(at.map(f64::from), APART + ROOM * wish * wish) {
                Arc::make_mut(&mut self.places).push(at);
                self.link(self.places.len() - 1);
            }
        }
    }
}

/// At least the first `count` places, up to a limit.
pub(crate) fn places(count: usize) -> Arc<Vec<[f32; 2]>> {
    let mut pattern = PATTERN.lock().unwrap_or_else(PoisonError::into_inner);
    let count = count.min(LIMIT);
    if pattern.places.len() < count {
        pattern.grow(count.next_multiple_of(STEP));
    }
    pattern.places.clone()
}

/// The place of a slot. `places` must have been asked for it.
pub(crate) fn place(places: &[[f32; 2]], slot: u32) -> [f64; 2] {
    match places.get(slot as usize) {
        Some(place) => place.map(f64::from),
        None => {
            // A regular spiral, farther out than all others.
            let radius = 1.3 * APART * (slot as f64).sqrt();
            let golden_angle = std::f64::consts::PI * (3.0 - 5f64.sqrt());
            let (sin, cos) = (slot as f64 * golden_angle).sin_cos();
            [radius * cos, radius * sin]
        }
    }
}

/// Side of the squares that each have one clump or gap, in photo units.
const CLUMP: f64 = 4.5;
/// Farthest that a photo is moved at random, on top of that.
const JITTER: f64 = 0.6;

/// Draws photos together in some spots and apart in others, so that a group does
/// not look evenly filled. `name` makes every group different. The same place
/// always moves alike, and the middle stays.
pub(crate) struct Clumps {
    name: u64,
    middle: [f64; 2],
}

impl Clumps {
    pub fn new(name: u64) -> Self {
        let mut clumps = Self {
            name,
            middle: [0.0; 2],
        };
        clumps.middle = clumps.moved([0.0; 2]);
        clumps
    }

    pub fn moved(&self, at: [f64; 2]) -> [f64; 2] {
        let share = |hash: u64, from: u32| (hash >> from & 0xFFFF) as f64 / 65536.0;
        let [cx, cy] = at.map(|v| (v / CLUMP).floor());
        let mut to = at;
        for (dx, dy) in (-1..=1).flat_map(|x| (-1..=1).map(move |y| (x, y))) {
            let (x, y) = (cx + dx as f64, cy + dy as f64);
            let hash = random(self.name ^ (x as i32 as u32 as u64) << 32 ^ y as i32 as u32 as u64);
            let center = [x + share(hash, 0), y + share(hash, 16)].map(|v| v * CLUMP);
            let reach = CLUMP * (0.6 + 0.4 * share(hash, 32));
            // Above 0 it draws photos in, below it pushes them away.
            let pull = 0.95 * share(hash, 48) - 0.3;
            let away = [at[0] - center[0], at[1] - center[1]];
            let near = 1.0 - (away[0] * away[0] + away[1] * away[1]) / (reach * reach);
            if near > 0.0 {
                (0..2).for_each(|k| to[k] -= away[k] * pull * near);
            }
        }
        let hash = random(at[0].to_bits() ^ at[1].to_bits().rotate_left(32) ^ self.name);
        let by = JITTER * share(hash, 32);
        let [x, y] = direction(hash);
        let to = [
            to[0] + x * by - self.middle[0],
            to[1] + y * by - self.middle[1],
        ];
        // Not farther out, or the group would need more room.
        let inwards = at[0].hypot(at[1]) / to[0].hypot(to[1]).max(1e-9);
        to.map(|v| v * inwards.min(1.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_are_apart_dense_and_always_the_same() {
        let few = places(10);
        let many = places(30_000);
        assert_eq!(few[..10], many[..10]);
        // The order that photos already have must survive every new version.
        let sum = many[..20_000].iter().flatten().map(|v| v.to_bits() as u64);
        assert_eq!(sum.sum::<u64>(), 87_273_980_222_308);
        let length = |p: &[f32; 2]| (p[0] as f64).hypot(p[1] as f64);
        for (i, p) in many.iter().enumerate().take(3000) {
            for q in &many[..i] {
                let distance = length(&[p[0] - q[0], p[1] - q[1]]);
                assert!(distance > APART - 1e-4, "{distance}");
            }
            assert!(i == 0 || length(p) >= length(&many[i - 1]) - 1e-3);
        }
        // Area per photo. The closest regular pattern has 0.866 * APART².
        let area = std::f64::consts::PI * length(&many[29_999]).powi(2) / 30_000.0;
        println!("area per photo {area:.2}");
        assert!(area < 1.7 * APART * APART);
        // No two gaps are alike: distances to the nearest neighbor differ.
        let nearest = |i: usize| {
            let others = many[..3000].iter().enumerate().filter(|(j, _)| *j != i);
            let distance = |q: &[f32; 2]| length(&[many[i][0] - q[0], many[i][1] - q[1]]);
            others.map(|(_, q)| distance(q)).fold(f64::MAX, f64::min)
        };
        let far = (0..1000).filter(|&i| nearest(i) > 1.15 * APART).count();
        println!("{far} of 1000 have more room");
        assert!((100..700).contains(&far));
    }

    #[test]
    fn slots_beyond_the_limit_are_outside() {
        let end = 1.3 * APART * (LIMIT as f64).sqrt();
        let [x, y] = place(&[], u32::MAX);
        assert!(x.hypot(y) > end);
        // How far the last regular place is, by the area that each one needs.
        let last = (1.6 * APART * APART * LIMIT as f64 / std::f64::consts::PI).sqrt();
        assert!(last < end - APART);
    }
}
