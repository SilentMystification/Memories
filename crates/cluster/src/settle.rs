//! Keeps groups where the user remembers them.
//!
//! When groups have grown, all of them first move away from the center by the same
//! small factor, which makes room and keeps the arrangement. Then neighbors push
//! each other aside a little. Those that still overlap take the closest free place,
//! large ones first, so that few have to look for one.
//! New ones go near the group before them.

use crate::pack::{enclose, pack_closely, Circle};
use std::collections::HashMap;

/// Rounds of pushing neighbors aside.
const ROUNDS: usize = 60;
/// Once the arrangement needs this much more space than a new one, it is given
/// up. A few groups are found again anywhere, and many of them fill gaps anyway.
const LOOSEST: f64 = 1.7;
const LOOSEST_FEW: f64 = 1.1;
const FEW: usize = 40;

/// Circles this far into each other still count as apart, relative to the size of
/// one. Places are saved with less precision than they are computed.
const TOLERANCE: f64 = 1e-4;

/// Finds circles near a place. They are kept in grids by size, because groups of
/// one photo and of thousands are next to each other.
struct Near {
    grids: HashMap<i32, HashMap<(i32, i32), Vec<u32>>>,
}

impl Near {
    fn new() -> Self {
        Self {
            grids: HashMap::new(),
        }
    }

    /// Circles of up to this radius are in the same grid.
    fn class(r: f64) -> i32 {
        r.max(1e-6).log2().ceil() as i32
    }

    fn add(&mut self, index: usize, circle: &Circle) {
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
    fn any(&self, circle: &Circle, mut visit: impl FnMut(usize) -> bool) -> bool {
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

/// How far two circles are into each other.
fn depth(a: &Circle, b: &Circle) -> f64 {
    a.r + b.r - (a.x - b.x).hypot(a.y - b.y)
}

/// Positions circles. `old` has the place and radius of those that have been
/// somewhere before.
pub fn settle(circles: &mut [Circle], old: &[Option<Circle>]) {
    let known = old.iter().flatten().count();
    let mut fresh = circles.to_vec();
    pack_closely(&mut fresh);
    // Too little to be recognized.
    if known < 2 || known * 4 < circles.len() {
        circles.copy_from_slice(&fresh);
        return;
    }
    let mut order: Vec<usize> = (0..circles.len()).filter(|&i| old[i].is_some()).collect();
    order.sort_by(|&a, &b| circles[b].r.total_cmp(&circles[a].r));
    let area = |sum: f64, c: &Circle| sum + c.r * c.r;
    let now = order.iter().map(|&i| &circles[i]).fold(0.0, area);
    let before = old.iter().flatten().fold(0.0, area);
    // Rounding while saving does not count as growth.
    let grown = (now / before.max(1e-12)).sqrt();
    let factor = if grown > 1.0 + 1e-5 { grown } else { 1.0 };

    for &i in &order {
        if let Some(place) = old[i] {
            (circles[i].x, circles[i].y) = (place.x * factor, place.y * factor);
        }
    }
    push_apart(circles, &order);
    let mut near = Near::new();
    for &i in &order {
        let r = circles[i].r;
        let place = Circle {
            r: 0.0,
            ..circles[i]
        };
        (circles[i].x, circles[i].y) = free_place(circles, &near, place, r);
        near.add(i, &circles[i]);
    }
    for i in 0..circles.len() {
        if old[i].is_some() {
            continue;
        }
        // Beside the one before it in the order of groups, such as the day
        // before.
        let neighbor = circles[if i > 0 { i - 1 } else { order[0] }];
        let r = circles[i].r;
        (circles[i].x, circles[i].y) = free_place(circles, &near, neighbor, r);
        near.add(i, &circles[i]);
    }
    let loosest = if circles.len() <= FEW {
        LOOSEST_FEW
    } else {
        LOOSEST
    };
    if enclose(circles).r > loosest * enclose(&fresh).r {
        circles.copy_from_slice(&fresh);
    }
}

/// Lets neighbors that overlap give way to each other, the smaller ones more.
fn push_apart(circles: &mut [Circle], some: &[usize]) {
    for _ in 0..ROUNDS {
        let mut near = Near::new();
        some.iter().for_each(|&i| near.add(i, &circles[i]));
        let mut shifts: Vec<(usize, f64, f64)> = Vec::new();
        for &i in some {
            let a = circles[i];
            let (mut x, mut y, mut count) = (0.0, 0.0, 0);
            near.any(&a, |j| {
                let b = circles[j];
                let depth = depth(&a, &b);
                if i == j || depth <= TOLERANCE * a.r.min(b.r) {
                    return false;
                }
                let (mut dx, mut dy) = (a.x - b.x, a.y - b.y);
                let mut distance = dx.hypot(dy);
                if distance < 1e-9 {
                    // At the same place. Any direction does, but not the same.
                    (dx, dy) = (i as f64).sin_cos();
                    distance = 1.0;
                }
                let share = b.r * b.r / (a.r * a.r + b.r * b.r);
                let by = (depth + TOLERANCE * a.r.min(b.r)) * share / distance;
                (x, y, count) = (x + dx * by, y + dy * by, count + 1);
                false
            });
            if count > 0 {
                // From several sides at once, the full sum would overshoot.
                let part = 1.2 / (count as f64).sqrt();
                shifts.push((i, x * part, y * part));
            }
        }
        if shifts.is_empty() {
            return;
        }
        for (i, x, y) in shifts {
            circles[i].x += x;
            circles[i].y += y;
        }
    }
}

/// The free place closest to another circle, or to a point if that has no
/// radius. Looks along a spiral.
fn free_place(circles: &[Circle], near: &Near, from: Circle, r: f64) -> (f64, f64) {
    let step = r * 0.2;
    let mut distance = if from.r > 0.0 { from.r + r } else { 0.0 };
    // Outwards first, where there is most room.
    let mut angle = from.y.atan2(from.x);
    loop {
        let place = Circle {
            x: from.x + distance * angle.cos(),
            y: from.y + distance * angle.sin(),
            r,
        };
        let blocked = |i: usize| {
            let other = &circles[i];
            depth(other, &place) > TOLERANCE * r.min(other.r)
        };
        if !near.any(&place, blocked) {
            return (place.x, place.y);
        }
        // One turn moves out by one step.
        let turn = (step / distance.max(step)).min(1.0);
        angle += turn;
        distance += step * turn / std::f64::consts::TAU;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_testkit::Rng;

    fn check(circles: &[Circle]) {
        for (i, a) in circles.iter().enumerate() {
            for b in &circles[..i] {
                assert!(
                    depth(a, b) < 2.0 * TOLERANCE * a.r.min(b.r),
                    "{a:?} and {b:?} overlap"
                );
            }
        }
    }

    fn some(rng: &mut Rng, count: usize) -> Vec<Circle> {
        let radius = |rng: &mut Rng| {
            let small = 1.0 + rng.below(100) as f64 / 50.0;
            // A few are much larger, as with days of a journey.
            small * if rng.below(20) == 0 { 12.0 } else { 1.0 }
        };
        let circle = |r| Circle { x: 0.0, y: 0.0, r };
        (0..count).map(|_| circle(radius(rng))).collect()
    }

    #[test]
    fn nothing_moves_without_a_reason() {
        let mut rng = Rng(5);
        let mut circles = some(&mut rng, 300);
        settle(&mut circles, &[None; 300]);
        check(&circles);
        let old: Vec<_> = circles.iter().copied().map(Some).collect();
        let mut again = circles.clone();
        settle(&mut again, &old);
        let places =
            |circles: &[Circle]| -> Vec<_> { circles.iter().map(|c| (c.x, c.y)).collect() };
        assert_eq!(places(&again), places(&circles));
    }

    #[test]
    fn growth_and_new_ones_change_little() {
        let mut rng = Rng(6);
        for _ in 0..10 {
            let mut circles = some(&mut rng, 300);
            settle(&mut circles, &[None; 300]);
            let before = circles.clone();
            let mut old: Vec<_> = circles.iter().copied().map(Some).collect();
            // One in ten grows, and new ones appear anywhere in the order.
            for circle in circles.iter_mut().step_by(10) {
                circle.r *= 1.3;
            }
            let new = some(&mut rng, 30);
            let mut index: Vec<Option<usize>> = (0..300).map(Some).collect();
            for circle in new {
                let at = rng.below(circles.len() as u64) as usize;
                circles.insert(at, circle);
                old.insert(at, None);
                index.insert(at, None);
            }
            settle(&mut circles, &old);
            check(&circles);
            let radius = enclose(&before).r;
            let mut moved: Vec<f64> = Vec::new();
            for (circle, index) in circles.iter().zip(index) {
                if let Some(old) = index.map(|i| before[i]) {
                    moved.push((circle.x - old.x).hypot(circle.y - old.y) / radius);
                }
            }
            moved.sort_by(f64::total_cmp);
            // Small ones between large ones that grow have to find another place.
            let (half, most) = (moved[moved.len() / 2], moved[moved.len() * 9 / 10]);
            assert!(half < 0.15 && most < 0.35, "half moved {half}, most {most}");
            let grown = enclose(&circles).r / radius;
            assert!(grown < 1.45, "{grown}");
        }
    }

    #[test]
    fn hopeless_arrangements_are_replaced() {
        let mut circles = some(&mut Rng(7), 50);
        // All on top of each other, then far apart.
        let place = |x, r| Some(Circle { x, y: 1.0, r });
        settle(&mut circles, &[place(1.0, 1.0); 50]);
        check(&circles);
        let far: Vec<_> = (0..50)
            .map(|i| place(i as f64 * 1e4, circles[i].r))
            .collect();
        settle(&mut circles, &far);
        check(&circles);
        assert!(enclose(&circles).r < 1e3);
    }
}
