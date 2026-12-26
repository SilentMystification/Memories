//! Keeps groups where the user remembers them.
//!
//! When groups have grown, all of them first move away from the center by the same
//! small factor, which makes room and keeps the arrangement. Then neighbors push
//! each other aside a little. Those that still overlap take the closest free place,
//! large ones first, so that few have to look for one.
//! New ones go near the group before them.

use crate::near::Near;
use crate::pack::{enclose, pack_closely, Circle};
use memories_profile::scope;

/// Rounds of pushing neighbors aside.
const ROUNDS: usize = 60;
/// Once the arrangement needs this much more space than a new one, it is given up. The
/// user sees every gap between hundreds of days, and finds them by their labels.
const LOOSEST: f64 = 1.13;
/// A few are found again anywhere. For those in between, the edge is drawn in instead.
const LOOSEST_FEW: f64 = 1.1;
const LOOSEST_DRAWN: f64 = 1.35;
/// The best that a new arrangement of many groups does: the share of the circle around
/// all that they cover. While the old one is nearly as good, no new one has to be made.
const DENSEST: f64 = 0.9;
const FEW: usize = 40;
/// From this much more space than a new arrangement on, groups at the edge are pushed
/// inwards, until this much is left. A large new group stands out there otherwise.
const LOOSE: f64 = 1.12;
const TIGHT: f64 = 1.08;
/// Not from this much on, because little would stay where it was.
const HOPELESS: f64 = 2.2;
/// How far the edge moves inwards at a time, the rounds of pushing neighbors aside
/// after it, and how often that may fail to help.
const STEP: f64 = 0.985;
const STEP_ROUNDS: usize = 60;
const PATIENCE: usize = 3;
/// With more groups the edge stays as it is, because this would take long.
const MOST_DRAWN: usize = 400;
/// Most that everything moves apart at a time for the sake of a few that still overlap,
/// and how often.
const SPREAD: f64 = 1.02;
const SPREADS: usize = 5;
/// Spots looked at in one search for free places. Among thousands of groups that have
/// grown, small ones would look at millions. A new arrangement is faster by then.
const MOST_SPOTS: usize = 2_000_000;
/// Up to this many are compared with all others, which is faster than a grid.
const ALL_PAIRS: usize = 1000;

/// Circles this far into each other still count as apart, relative to the size of
/// one. Places are saved with less precision than they are computed.
const TOLERANCE: f64 = 1e-4;

/// How far two circles are into each other.
fn depth(a: &Circle, b: &Circle) -> f64 {
    a.r + b.r - (a.x - b.x).hypot(a.y - b.y)
}

/// Positions circles. `old` has the place and radius of those that have been
/// somewhere before.
pub fn settle(circles: &mut [Circle], old: &[Option<Circle>]) {
    let known = old.iter().flatten().count();
    // Too little to be recognized.
    if known < 2 || known * 4 < circles.len() {
        let _scope = scope("arrange: pack new");
        return pack_closely(circles);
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
    make_room(circles, &order);
    let mut spots = MOST_SPOTS;
    let Some(mut near) = place_freely(circles, &order, &mut spots) else {
        return pack_closely(circles);
    };
    for i in 0..circles.len() {
        if old[i].is_some() {
            continue;
        }
        // Beside the one before it in the order of groups, such as the day
        // before.
        let neighbor = circles[if i > 0 { i - 1 } else { order[0] }];
        let r = circles[i].r;
        let Some(place) = free_place(circles, &near, neighbor, r, &mut spots) else {
            return pack_closely(circles);
        };
        (circles[i].x, circles[i].y) = place;
        near.add(i, &circles[i]);
    }
    let loosest = if circles.len() <= FEW {
        LOOSEST_FEW
    } else if circles.len() <= MOST_DRAWN {
        LOOSEST_DRAWN
    } else {
        LOOSEST
    };
    let whole = circles.iter().fold(0.0, area);
    if circles.len() > FEW && enclose(circles).r <= LOOSE * (whole / DENSEST).sqrt() {
        return;
    }
    let mut fresh = circles.to_vec();
    let step = scope("arrange: pack new");
    pack_closely(&mut fresh);
    drop(step);
    let best = enclose(&fresh).r;
    let loose = LOOSE * best..HOPELESS * best;
    if circles.len() <= MOST_DRAWN && loose.contains(&enclose(circles).r) {
        draw_in(circles, best * TIGHT);
    }
    if enclose(circles).r > loosest * best {
        circles.copy_from_slice(&fresh);
    }
}

/// Moves the edge inwards until everything is inside this radius or gives way no
/// more. Groups in the middle move only as far as they are pushed.
fn draw_in(circles: &mut [Circle], radius: f64) {
    let _scope = scope("arrange: draw in").of(circles.len());
    let around = enclose(circles);
    let mut order: Vec<usize> = (0..circles.len()).collect();
    order.sort_by(|&a, &b| circles[b].r.total_cmp(&circles[a].r));
    let mut best = around.r;
    let mut goal = around.r;
    let mut new = circles.to_vec();
    let mut useless = 0;
    let mut spots = MOST_SPOTS;
    while best > radius && useless < PATIENCE {
        goal = (goal * STEP).max(radius);
        for _ in 0..STEP_ROUNDS {
            for circle in &mut new {
                let (x, y) = (circle.x - around.x, circle.y - around.y);
                let (out, room) = (x.hypot(y), (goal - circle.r).max(0.0));
                if out > room {
                    circle.x = around.x + x * room / out;
                    circle.y = around.y + y * room / out;
                }
            }
            if !push_once(&mut new, &order) {
                break;
            }
        }
        let mut done = new.clone();
        if place_freely(&mut done, &order, &mut spots).is_none() {
            return;
        }
        let now = enclose(&done).r;
        if now < best * 0.998 {
            best = now;
            useless = 0;
            circles.copy_from_slice(&done);
        } else {
            useless += 1;
        }
    }
}

/// Gives circles that still overlap the closest free place, in this order. `None` if
/// that takes more than this many spots.
fn place_freely(circles: &mut [Circle], order: &[usize], spots: &mut usize) -> Option<Near> {
    let mut near = Near::new();
    for &i in order {
        let r = circles[i].r;
        let place = Circle {
            r: 0.0,
            ..circles[i]
        };
        (circles[i].x, circles[i].y) = free_place(circles, &near, place, r, spots)?;
        near.add(i, &circles[i]);
    }
    Some(near)
}

/// Lets neighbors that overlap give way to each other, the smaller ones more.
fn push_apart(circles: &mut [Circle], some: &[usize]) {
    for _ in 0..ROUNDS {
        if !push_once(circles, some) {
            return;
        }
    }
}

/// Neighbors push each other aside. In a dense arrangement they cannot, so all move apart
/// by the same small factor, and try again.
fn make_room(circles: &mut [Circle], some: &[usize]) {
    for _ in 0..SPREADS {
        push_apart(circles, some);
        let mut factor = 1.0f64;
        for_neighbors(circles, some, |i, j| {
            let (a, b) = (circles[i], circles[j]);
            let distance = (a.x - b.x).hypot(a.y - b.y).max(1e-9);
            factor = factor.max((a.r + b.r) / distance);
        });
        if factor <= 1.0 + TOLERANCE {
            return;
        }
        let by = factor.min(SPREAD);
        for &i in some {
            circles[i].x *= by;
            circles[i].y *= by;
        }
        if factor <= SPREAD {
            return;
        }
    }
}

/// Calls `meet` for all pairs that may overlap.
fn for_neighbors(circles: &[Circle], some: &[usize], mut meet: impl FnMut(usize, usize)) {
    if some.len() <= ALL_PAIRS {
        for (n, &i) in some.iter().enumerate() {
            some[..n].iter().for_each(|&j| meet(i, j));
        }
    } else {
        let mut near = Near::new();
        for &i in some {
            near.any(&circles[i], |j| {
                meet(i, j);
                false
            });
            near.add(i, &circles[i]);
        }
    }
}

/// One round of it. Returns whether any overlapped.
fn push_once(circles: &mut [Circle], some: &[usize]) -> bool {
    let mut shifts = vec![(0.0, 0.0, 0u32); circles.len()];
    let meet = |i: usize, j: usize| {
        let (a, b) = (circles[i], circles[j]);
        let (mut dx, mut dy) = (a.x - b.x, a.y - b.y);
        let reach = a.r + b.r;
        if dx * dx + dy * dy >= reach * reach {
            return;
        }
        let mut distance = dx.hypot(dy);
        let least = TOLERANCE * a.r.min(b.r);
        let depth = reach - distance;
        if depth <= least {
            return;
        }
        if distance < 1e-9 {
            // At the same place. Any direction does, but not the same.
            (dx, dy) = (i as f64).sin_cos();
            distance = 1.0;
        }
        let by = (depth + least) / distance;
        let share = b.r * b.r / (a.r * a.r + b.r * b.r);
        for (k, by) in [(i, by * share), (j, by * (share - 1.0))] {
            let (x, y, count) = shifts[k];
            shifts[k] = (x + dx * by, y + dy * by, count + 1);
        }
    };
    for_neighbors(circles, some, meet);
    let mut pushed = false;
    for (circle, (x, y, count)) in circles.iter_mut().zip(shifts) {
        if count > 0 {
            // From several sides at once, the full sum would overshoot.
            let part = 1.2 / (count as f64).sqrt();
            circle.x += x * part;
            circle.y += y * part;
            pushed = true;
        }
    }
    pushed
}

/// The free place closest to another circle, or to a point if that has no
/// radius. Looks along a spiral, at no more than this many spots.
fn free_place(
    circles: &[Circle],
    near: &Near,
    from: Circle,
    r: f64,
    spots: &mut usize,
) -> Option<(f64, f64)> {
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
            return Some((place.x, place.y));
        }
        *spots = spots.checked_sub(1)?;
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
            println!("grown {grown:.3}, half moved {half:.3}, most {most:.3}");
            // Packed anew, it would grow 1.01 to 1.15 times.
            assert!(grown < 1.3, "{grown}");
        }
    }

    /// Years of days, from many cameras. Each day has one of a few sizes, as the layout
    /// makes them, and a few are far larger.
    #[test]
    fn many_groups_are_dense_and_quick() {
        for count in [1000, 5000, 20_000] {
            let mut rng = Rng(count as u64);
            let mut circles = some(&mut rng, count);
            for circle in &mut circles {
                circle.r = 1.05f64.powi((circle.r.ln() / 1.05f64.ln()).ceil() as i32);
            }
            let filled = |circles: &[Circle]| {
                let area: f64 = circles.iter().map(|c| c.r * c.r).sum();
                area / enclose(circles).r.powi(2)
            };
            let mut start = std::time::Instant::now();
            settle(&mut circles, &vec![None; count]);
            let took = start.elapsed();
            println!("{count}: filled {:.3} in {took:?}", filled(&circles));
            assert!(filled(&circles) > 0.85, "{count}: {}", filled(&circles));
            // Several times what it needs, for a machine that does other things.
            assert!(took.as_secs() < 10, "{count}: {took:?}");
            let mut near = Near::new();
            for (i, circle) in circles.iter().enumerate() {
                let hits = |j: usize| depth(circle, &circles[j]) > 1e-6;
                assert!(!near.any(circle, hits), "{i} overlaps");
                near.add(i, circle);
            }
            // The user puts up with gaps while days grow, but not with large ones.
            let mut stayed = 0;
            let times = if count > 1000 { 2 } else { 12 };
            for _ in 0..times {
                let old: Vec<_> = circles.iter().copied().map(Some).collect();
                let before = circles.clone();
                for _ in 0..count / 10 {
                    let at = rng.below(count as u64) as usize;
                    circles[at].r *= 1.05;
                }
                start = std::time::Instant::now();
                settle(&mut circles, &old);
                let took = start.elapsed();
                let radius = enclose(&before).r;
                let mut moved: Vec<f64> = before
                    .iter()
                    .zip(&circles)
                    .map(|(a, b)| (a.x - b.x).hypot(a.y - b.y) / radius)
                    .collect();
                moved.sort_by(f64::total_cmp);
                let half = moved[count / 2];
                println!(
                    "{count} grown: filled {:.3} in {took:?}, half moved {half:.3}",
                    filled(&circles)
                );
                // Up to 0.05 when they stay, and 0.86 or more when arranged anew.
                stayed += (half < 0.1) as usize;
                assert!(took.as_secs() < 10, "{count}: {took:?}");
                assert!(filled(&circles) > 0.67, "{count}: {}", filled(&circles));
            }
            // Only rarely is everything arranged anew.
            assert!(stayed * 4 >= times * 3, "{count}: {stayed} of {times}");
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
