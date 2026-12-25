//! Circle packing with the front-chain method of Wang et al. (2006), also used
//! by d3-hierarchy. Circles go, in order, to the free place nearest the origin,
//! so appending a circle never moves the earlier ones.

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

/// Like [`enclose`], but stays centered on the origin while that is nearly as
/// good. Otherwise everything would shift a little every time.
pub fn enclose_steadily(circles: &[Circle]) -> Circle {
    let best = enclose(circles);
    let reach = circles.iter().map(|c| c.x.hypot(c.y) + c.r);
    let r = reach.fold(0.0, f64::max);
    if r <= best.r * 1.1 {
        Circle { x: 0.0, y: 0.0, r }
    } else {
        best
    }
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
