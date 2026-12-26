//! Finds circles near a place, among circles of very different sizes.

use crate::pack::Circle;
use crate::pattern::random;
use std::collections::{BTreeMap, HashMap};
use std::hash::{BuildHasherDefault, Hasher};

/// For the numbers of cells. Much faster than the usual one, and there is nobody who
/// could choose them to do harm.
#[derive(Default)]
struct CellHasher(u64);

impl Hasher for CellHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        bytes.iter().for_each(|&byte| self.write_i32(byte.into()));
    }

    fn write_i32(&mut self, number: i32) {
        self.0 = random(self.0 ^ number as u32 as u64);
    }
}

type Cells = HashMap<(i32, i32), Vec<u32>, BuildHasherDefault<CellHasher>>;

/// Finds circles near a place. They are kept in grids by size, because groups of
/// one photo and of thousands are next to each other.
pub(crate) struct Near {
    grids: BTreeMap<i32, Cells>,
}

impl Near {
    pub fn new() -> Self {
        Self {
            grids: BTreeMap::new(),
        }
    }

    /// Circles of up to this radius are in the same grid.
    fn class(r: f64) -> i32 {
        r.max(1e-6).log2().ceil() as i32
    }

    pub fn add(&mut self, index: usize, circle: &Circle) {
        let class = Self::class(circle.r);
        let cell = 2.0 * 2f64.powi(class);
        let at = (
            (circle.x / cell).floor() as i32,
            (circle.y / cell).floor() as i32,
        );
        let grid = self.grids.entry(class).or_default();
        grid.entry(at).or_default().push(index as u32);
    }

    /// Calls `visit` for all circles that may touch one, until it returns true.
    /// Returns whether it did.
    pub fn any(&self, circle: &Circle, mut visit: impl FnMut(usize) -> bool) -> bool {
        for (class, grid) in &self.grids {
            let largest = 2f64.powi(*class);
            let cell = 2.0 * largest;
            let reach = circle.r + largest;
            let range =
                |v: f64| ((v - reach) / cell).floor() as i32..=((v + reach) / cell).floor() as i32;
            let (across, down) = (range(circle.x), range(circle.y));
            let cells = across.clone().count() * down.clone().count();
            if cells > grid.len() {
                // A large circle among small ones.
                if grid.values().flatten().any(|&i| visit(i as usize)) {
                    return true;
                }
                continue;
            }
            for x in across {
                for y in down.clone() {
                    let found = grid.get(&(x, y)).into_iter().flatten();
                    if found.copied().any(|i| visit(i as usize)) {
                        return true;
                    }
                }
            }
        }
        false
    }
}
