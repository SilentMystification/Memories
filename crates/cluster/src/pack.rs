//! Circle packing with the front-chain method of Wang et al. (2006), also used
//! by d3-hierarchy. Circles go, in order, to the free place nearest the origin,
//! so appending a circle never moves the earlier ones.

use crate::near::Near;
use crate::pattern::random;
use std::cmp::Reverse;
use std::collections::BinaryHeap;

#[derive(Clone, Copy, Debug)]
pub struct Circle {
    pub x: f64,
    pub y: f64,
    pub r: f64,
}

/// Moves `c` so that it touches both `a` and `b`, on a fixed side.
fn touch(b: Circle, a: Circle, c: &mut Circle) {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let d2 = dx * dx + dy * dy;
    let (a2, b2) = ((a.r + c.r).powi(2), (b.r + c.r).powi(2));
    if a2 > b2 {
        let x = (d2 + b2 - a2) / (2.0 * d2);
        let y = (b2 / d2 - x * x).max(0.0).sqrt();
        c.x = b.x - x * dx - y * dy;
        c.y = b.y - x * dy + y * dx;
    } else {
        let x = (d2 + a2 - b2) / (2.0 * d2);
        let y = (a2 / d2 - x * x).max(0.0).sqrt();
        c.x = a.x + x * dx - y * dy;
        c.y = a.y + x * dy + y * dx;
    }
}

fn overlap(a: Circle, b: Circle) -> bool {
    let reach = (a.r + b.r) * (1.0 - 1e-9);
    (a.x - b.x).powi(2) + (a.y - b.y).powi(2) < reach * reach
}

/// Positions circles around the origin. Only their radii are read.
pub fn pack(circles: &mut [Circle]) {
    let count = circles.len();
    if count > 0 {
        (circles[0].x, circles[0].y) = (0.0, 0.0);
    }
    if count > 1 {
        // The first circle stays at the origin whatever follows it.
        (circles[1].x, circles[1].y) = (circles[0].r + circles[1].r, 0.0);
    }
    if count < 3 {
        return;
    }
    let (first, second) = (circles[0], circles[1]);
    touch(second, first, &mut circles[2]);

    // The front is a ring of circle indices around everything placed so far.
    let mut next = vec![0usize; count];
    let mut previous = vec![0usize; count];
    for (from, to) in [(0, 1), (1, 2), (2, 0)] {
        next[from] = to;
        previous[to] = from;
    }
    let (mut a, mut b) = (0, 1);
    let mut i = 2;
    // The third circle takes part in the loop's bookkeeping as already placed.
    let mut placed = true;
    while i < count {
        if !placed {
            let (from, to) = (circles[a], circles[b]);
            touch(from, to, &mut circles[i]);
            // Look both ways along the front for a circle in the way.
            let (mut j, mut k) = (next[b], previous[a]);
            let (mut ahead, mut behind) = (circles[b].r, circles[a].r);
            let blocked = loop {
                if ahead <= behind {
                    if overlap(circles[j], circles[i]) {
                        b = j;
                        break true;
                    }
                    ahead += circles[j].r;
                    j = next[j];
                } else {
                    if overlap(circles[k], circles[i]) {
                        a = k;
                        break true;
                    }
                    behind += circles[k].r;
                    k = previous[k];
                }
                if j == next[k] {
                    break false;
                }
            };
            if blocked {
                // Cut the pocket off the front and try again.
                next[a] = b;
                previous[b] = a;
                continue;
            }
            next[a] = i;
            previous[i] = a;
            next[i] = b;
            previous[b] = i;
        }
        placed = false;
        // Continue at the gap closest to the origin.
        let score = |n: usize| {
            let (p, q) = (circles[n], circles[next[n]]);
            let x = (p.x * q.r + q.x * p.r) / (p.r + q.r);
            let y = (p.y * q.r + q.y * p.r) / (p.r + q.r);
            x * x + y * y
        };
        let mut best = (score(i), i);
        let mut n = next[i];
        while n != i {
            let s = score(n);
            if s < best.0 {
                best = (s, n);
            }
            n = next[n];
        }
        a = best.1;
        b = next[a];
        i += 1;
    }
}

/// More circles than this fill a circle well enough without looking at all pairs.
const FEW: usize = 40;

/// Positions circles so that the circle around all of them is small. Only their
/// radii are read.
pub fn pack_closely(circles: &mut [Circle]) {
    let count = circles.len();
    let mut order: Vec<usize> = (0..count).collect();
    order.sort_by(|&a, &b| circles[b].r.total_cmp(&circles[a].r));
    let mut best = circles.to_vec();
    pack(&mut best);
    let mut radius = enclose(&best).r;
    let mut keep = |order: &[usize], placed: &[Circle]| {
        let r = enclose(placed).r;
        if r < radius * 0.999 {
            radius = r;
            for (&i, circle) in order.iter().zip(placed) {
                best[i] = *circle;
            }
        }
    };
    let mut placed: Vec<Circle> = order.iter().map(|&i| circles[i]).collect();
    pack(&mut placed);
    keep(&order, &placed);
    if (3..=FEW).contains(&count) {
        // Which order is best cannot be known, so try some. Fewer if each takes
        // longer.
        let tries = (3_000_000 / count.pow(4)).clamp(1, 60);
        let mut seed = 1;
        for _ in 0..tries {
            let mut placed: Vec<Circle> = order.iter().map(|&i| circles[i]).collect();
            fill(&mut placed);
            keep(&order, &placed);
            // Swap two neighbors, so that large ones still come early.
            for _ in 0..2 {
                seed = random(seed);
                let i = seed as usize % (count - 1);
                order.swap(i, i + 1);
            }
        }
    }
    if (4..=FEW).contains(&count) {
        squeeze(&mut best);
    }
    if count > FEW {
        let mut filled = circles.to_vec();
        fill_gaps(&mut filled);
        if enclose(&filled).r < radius {
            best = filled;
        }
    }
    circles.copy_from_slice(&best);
}

/// Presses circles together from outside for as long as they give way.
fn squeeze(circles: &mut [Circle]) {
    let mut around = enclose(circles);
    for _ in 0..24 {
        let goal = around.r * 0.985;
        let mut new = circles.to_vec();
        for circle in &mut new {
            circle.x = (circle.x - around.x) * 0.985;
            circle.y = (circle.y - around.y) * 0.985;
        }
        for _ in 0..150 {
            for i in 0..new.len() {
                for j in 0..i {
                    let (a, b) = (new[i], new[j]);
                    let (dx, dy) = (a.x - b.x, a.y - b.y);
                    let distance = dx.hypot(dy).max(1e-9);
                    let depth = a.r + b.r - distance;
                    if depth > 0.0 {
                        // The smaller one gives way more.
                        let share = b.r * b.r / (a.r * a.r + b.r * b.r);
                        let (x, y) = (dx / distance * depth, dy / distance * depth);
                        new[i].x += x * share;
                        new[i].y += y * share;
                        new[j].x -= x * (1.0 - share);
                        new[j].y -= y * (1.0 - share);
                    }
                }
                let out = new[i].x.hypot(new[i].y);
                let room = goal - new[i].r;
                if out > room {
                    new[i].x *= room / out;
                    new[i].y *= room / out;
                }
            }
        }
        // What still overlaps a little moves apart, all by the same factor.
        let mut factor = 1.0f64;
        for (i, a) in new.iter().enumerate() {
            for b in &new[..i] {
                let distance = (a.x - b.x).hypot(a.y - b.y).max(1e-9);
                factor = factor.max((a.r + b.r) / distance);
            }
        }
        for circle in &mut new {
            circle.x *= factor;
            circle.y *= factor;
        }
        let now = enclose(&new);
        if now.r > around.r * 0.999 {
            break;
        }
        circles.copy_from_slice(&new);
        around = now;
    }
}

/// Places circles one by one where the circle around all of them grows least.
fn fill(circles: &mut [Circle]) {
    (circles[0].x, circles[0].y) = (0.0, 0.0);
    (circles[1].x, circles[1].y) = (circles[0].r + circles[1].r, 0.0);
    for i in 2..circles.len() {
        let (placed, rest) = circles.split_at_mut(i);
        let new = &mut rest[0];
        let around = enclose(placed);
        let mut best = f64::MAX;
        let mut at = (0.0, 0.0);
        for a in 0..i {
            for b in (0..i).filter(|b| *b != a) {
                let (a, b) = (placed[a], placed[b]);
                // Too far from each other to touch both.
                if (a.x - b.x).hypot(a.y - b.y) > a.r + b.r + 2.0 * new.r {
                    continue;
                }
                let mut spot = *new;
                touch(b, a, &mut spot);
                let reach = (spot.x - around.x).hypot(spot.y - around.y);
                if reach < best && !placed.iter().any(|other| overlap(*other, spot)) {
                    (best, at) = (reach, (spot.x, spot.y));
                }
            }
        }
        (new.x, new.y) = at;
    }
}

/// Sizes this close to each other look for gaps together.
const ALIKE: f64 = 1.03;

/// Places circles one by one, large ones first, each in the free spot closest to the
/// middle. Unlike with [`pack`], small ones fill the gaps between large ones.
fn fill_gaps(circles: &mut [Circle]) {
    let mut order: Vec<usize> = (0..circles.len()).collect();
    order.sort_by(|&a, &b| circles[b].r.total_cmp(&circles[a].r));
    let mut placed: Vec<Circle> = Vec::with_capacity(circles.len());
    let mut near = Near::new();
    // Pairs that something might fit between, each on one side, and what was in the way
    // there the last time. It is likely in the way of the next size as well.
    let mut pairs: Vec<[u32; 3]> = Vec::new();
    let spot = |placed: &[Circle], [a, b, _]: [u32; 3], r: f64| {
        let mut spot = Circle { x: 0.0, y: 0.0, r };
        touch(placed[b as usize], placed[a as usize], &mut spot);
        spot
    };
    let out = |spot: Circle| spot.x * spot.x + spot.y * spot.y;
    let size = |i: usize| (circles[i].r.max(1e-9).ln() / ALIKE.ln()).floor() as i64;
    let sizes: Vec<i64> = order.iter().map(|&i| size(i)).collect();
    let mut rest = &order[..];
    for alike in sizes.chunk_by(|a, b| a == b) {
        let alike = rest.split_off(..alike.len()).unwrap_or_default();
        // The gaps for this size, the one closest to the middle first. One that turns
        // out to be too small is not looked at again before the next size.
        let r = circles[alike[0]].r;
        let gap = |placed: &[Circle], index: usize, pair: [u32; 3]| {
            let spot = spot(placed, pair, r);
            let blocked = overlap(placed[pair[2] as usize], spot);
            // Never negative, so the order of the bits is that of the numbers.
            (!blocked).then(|| Reverse((out(spot).to_bits(), index)))
        };
        let gaps = pairs.iter().enumerate();
        let mut gaps: BinaryHeap<_> = gaps.filter_map(|(i, &p)| gap(&placed, i, p)).collect();
        for &i in alike {
            let r = circles[i].r;
            let mut new = loop {
                let Some(Reverse((_, index))) = gaps.pop() else {
                    // The first two, as there is always a gap at the edge.
                    let edge = placed.iter().map(|c| c.x.hypot(c.y) + c.r + r);
                    break Circle {
                        x: edge.fold(0.0, f64::max),
                        y: 0.0,
                        r,
                    };
                };
                let spot = spot(&placed, pairs[index], r);
                let mut blocker = pairs[index][2];
                let hits = |other: usize| {
                    blocker = other as u32;
                    overlap(placed[other], spot)
                };
                if !overlap(placed[pairs[index][2] as usize], spot) && !near.any(&spot, hits) {
                    break spot;
                }
                pairs[index][2] = blocker;
            };
            new.r = r;
            let index = placed.len() as u32;
            // Circles that come later are not larger than this one.
            let around = Circle { r: 3.0 * r, ..new };
            let mut beside = Vec::new();
            near.any(&around, |other| {
                if overlap(placed[other], around) {
                    beside.push(other as u32);
                }
                false
            });
            // In the same order every time, unlike the grids.
            beside.sort_unstable();
            placed.push(new);
            near.add(index as usize, &new);
            for other in beside {
                for pair in [[index, other, other], [other, index, other]] {
                    gaps.extend(gap(&placed, pairs.len(), pair));
                    pairs.push(pair);
                }
            }
            circles[i] = new;
        }
    }
}

/// Like [`enclose`], but stays centered on the origin while that is nearly as
/// good. Otherwise everything would shift a little every time.
pub fn enclose_steadily(circles: &[Circle]) -> Circle {
    let best = enclose(circles);
    let reach = circles.iter().map(|c| c.x.hypot(c.y) + c.r);
    let r = reach.fold(0.0, f64::max);
    if r <= best.r * 1.02 {
        Circle { x: 0.0, y: 0.0, r }
    } else {
        best
    }
}

/// Of circles of the same size, those that a circle around all of them can touch: the
/// corners of their convex hull. The first one stays the first.
pub fn outermost(circles: Vec<Circle>) -> Vec<Circle> {
    // Not worth it.
    if circles.len() < 12 {
        return circles;
    }
    debug_assert!(circles.windows(2).all(|pair| pair[0].r == pair[1].r));
    let first = circles[0];
    let mut sorted = circles;
    sorted.sort_unstable_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    let mut hull = vec![first];
    // One way along the lower side, and back along the upper one.
    let mut side = |circles: &mut dyn Iterator<Item = &Circle>| {
        let start = hull.len();
        for c in circles {
            while let [.., a, b] = hull[start..] {
                if (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x) > 0.0 {
                    break;
                }
                hull.pop();
            }
            hull.push(*c);
        }
    };
    side(&mut sorted.iter());
    side(&mut sorted.iter().rev());
    hull
}

/// A circle around all others, close to the smallest possible, by the method of
/// Badoiu and Clarkson: step towards the farthest circle, ever less.
pub fn enclose(circles: &[Circle]) -> Circle {
    let reach = |x: f64, y: f64, c: &Circle| (c.x - x).hypot(c.y - y) + c.r;
    let farthest = |x: f64, y: f64| {
        circles
            .iter()
            .max_by(|a, b| reach(x, y, a).total_cmp(&reach(x, y, b)))
    };
    let (mut x, mut y) = circles.first().map_or((0.0, 0.0), |c| (c.x, c.y));
    let mut best = Circle { x, y, r: f64::MAX };
    for step in 1..=200 {
        let Some(far) = farthest(x, y) else {
            return Circle { r: 0.0, ..best };
        };
        let r = reach(x, y, far);
        if r < best.r {
            best = Circle { x, y, r };
        }
        // Towards the far side of that circle, not just its center.
        let distance = (far.x - x).hypot(far.y - y);
        if distance > 0.0 {
            let share = r / distance / (step + 1) as f64;
            x += (far.x - x) * share;
            y += (far.y - y) * share;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_outermost_ones_matter() {
        let mut seed = 5;
        let mut next = || {
            seed = random(seed);
            (seed >> 40) as f64 / 1e6
        };
        for count in [1, 2, 11, 12, 40, 500] {
            for flat in [1.0, 0.0] {
                let circle = |_| Circle {
                    x: next(),
                    y: next() * flat,
                    r: 0.5,
                };
                let all: Vec<Circle> = (0..count).map(circle).collect();
                let (few, whole) = (outermost(all.clone()), enclose(&all));
                assert!(count < 500 || few.len() < 60, "{}", few.len());
                let found = enclose(&few);
                assert_eq!((found.x, found.y, found.r), (whole.x, whole.y, whole.r));
            }
        }
    }

    /// Few circles must not form a line or branch out.
    #[test]
    fn few_circles_fill_the_circle_around_them() {
        let sizes: [&[f64]; 7] = [
            &[1.0, 1.0, 1.0],
            &[1.0, 1.0, 1.0, 1.0],
            &[1.0; 7],
            &[10.0, 2.0, 2.0, 2.0],
            &[
                34.0, 34.0, 18.5, 17.4, 16.6, 14.9, 10.8, 7.9, 7.1, 4.3, 2.1, 0.8,
            ],
            &[23.0, 20.7, 10.8, 0.6],
            &[25.5, 23.2, 23.0, 20.7, 14.4, 10.8, 2.1, 0.8, 0.6],
        ];
        // The best known for equal ones, and what is good for the others.
        let good = [2.155, 2.415, 3.001, 12.2, 72.0, 44.0, 63.0];
        for (sizes, good) in sizes.iter().zip(good) {
            let circle = |r: &f64| Circle {
                x: 0.0,
                y: 0.0,
                r: *r,
            };
            let mut circles: Vec<Circle> = sizes.iter().map(circle).collect();
            pack_closely(&mut circles);
            for (i, a) in circles.iter().enumerate() {
                assert!(!circles[..i].iter().any(|b| overlap(*a, *b)), "{circles:?}");
            }
            let r = enclose(&circles).r;
            println!("{} circles: {r:.2}", sizes.len());
            assert!(r < good * 1.02, "{r} instead of {good} for {sizes:?}");
        }
    }
    use memories_testkit::Rng;

    fn packed(count: usize, seed: u64) -> Vec<Circle> {
        let mut rng = Rng(seed);
        let mut circles: Vec<Circle> = (0..count)
            .map(|_| Circle {
                x: 0.0,
                y: 0.0,
                // Four orders of magnitude, mostly small.
                r: 10f64.powf(rng.below(4000) as f64 / 1000.0 * rng.below(2) as f64),
            })
            .collect();
        pack(&mut circles);
        circles
    }

    #[test]
    fn circles_never_overlap() {
        for seed in 0..60 {
            let circles = packed(1 + seed as usize * 5, seed);
            for (i, &a) in circles.iter().enumerate() {
                for &b in &circles[i + 1..] {
                    let gap = (a.x - b.x).hypot(a.y - b.y) - a.r - b.r;
                    assert!(gap > -1e-6 * (a.r + b.r), "seed {seed}: {a:?} {b:?}");
                }
            }
        }
    }

    #[test]
    fn appending_does_not_move_earlier_circles() {
        let all = packed(200, 8);
        for count in [1, 2, 3, 50, 199] {
            for (a, b) in packed(count, 8).iter().zip(&all) {
                assert_eq!((a.x, a.y), (b.x, b.y));
            }
        }
    }

    #[test]
    fn equal_circles_pack_densely() {
        let mut circles = vec![
            Circle {
                x: 0.0,
                y: 0.0,
                r: 1.0
            };
            1000
        ];
        pack(&mut circles);
        let reach = circles.iter().map(|c| c.x.hypot(c.y) + 1.0);
        let reach = reach.fold(0.0, f64::max);
        assert!(1000.0 / (reach * reach) > 0.7, "radius {reach}");
    }

    #[test]
    fn enclosing_circles_are_tight() {
        let at = |x, y, r| Circle { x, y, r };
        let two = enclose(&[at(0.0, 0.0, 1.0), at(10.0, 0.0, 3.0)]);
        assert!(
            (two.r - 7.0).abs() < 0.1 && (two.x - 6.0).abs() < 0.1,
            "{two:?}"
        );
        let one = enclose(&[at(4.0, 5.0, 2.0)]);
        assert!((one.x, one.y, one.r) == (4.0, 5.0, 2.0));
        for seed in 0..30 {
            let circles = packed(1 + seed as usize * 7, seed);
            let around = enclose(&circles);
            for c in &circles {
                assert!((c.x - around.x).hypot(c.y - around.y) + c.r <= around.r * (1.0 + 1e-9));
            }
        }
    }
}
