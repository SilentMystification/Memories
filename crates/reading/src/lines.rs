//! From a map that says for each pixel how likely there is text to the places of lines. The
//! model marks only the core of each line, so that lines close to each other stay apart, and
//! each has to grow again.

use crate::Corners;

/// From here on, a pixel is text.
const TEXT: f32 = 0.3;
/// The mean inside of a line has to be this.
const LINE: f32 = 0.5;
/// How much a line grows: this times its size by its circumference.
const GROW: f32 = 1.6;
/// Smaller ones are spots.
const SMALLEST: f32 = 3.0;
/// Of one picture. A page of a newspaper has more, but nobody waits for all of it.
const MOST: usize = 500;

/// The lines in a map, in its pixels, from top to bottom.
pub fn find(map: &[f32], width: usize, height: usize) -> Vec<Corners> {
    if width == 0 || height == 0 || map.len() != width * height {
        return Vec::new();
    }
    let text = |x: usize, y: usize| map[y * width + x] > TEXT;
    // One pixel wider to the left and above, so that thin parts hold together.
    let wide = |x: usize, y: usize| {
        let (left, above) = (x.saturating_sub(1), y.saturating_sub(1));
        text(x, y) || text(left, y) || text(x, above) || text(left, above)
    };
    let mut seen = vec![false; map.len()];
    let mut out: Vec<(f32, Corners)> = Vec::new();
    let mut open = Vec::new();
    for start in 0..map.len() {
        if seen[start] || !wide(start % width, start / width) {
            continue;
        }
        seen[start] = true;
        open.push(start);
        // Of each row, only the ends count for the outline.
        let mut ends: Vec<[f32; 2]> = Vec::new();
        while let Some(at) = open.pop() {
            let (x, y) = (at % width, at / width);
            let mut inner = 0;
            for (dx, dy) in NEIGHBORS {
                let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                if nx < 0 || ny < 0 || nx >= width as i64 || ny >= height as i64 {
                    continue;
                }
                let next = ny as usize * width + nx as usize;
                if !wide(nx as usize, ny as usize) {
                    continue;
                }
                inner += (dy == 0) as usize;
                if !std::mem::replace(&mut seen[next], true) {
                    open.push(next);
                }
            }
            if inner < 2 {
                ends.push([x as f32, y as f32]);
            }
        }
        let Some(core) = smallest_rectangle(&mut ends) else {
            continue;
        };
        let (along, across) = (side(core, 0), side(core, 1));
        if along.min(across) < SMALLEST || mean(map, width, height, &core) < LINE {
            continue;
        }
        let grown = along * across * GROW / (2.0 * (along + across));
        let corners = reading_order(grow(core, grown));
        let top = corners.iter().map(|c| c[1]).fold(f32::MAX, f32::min);
        out.push((top, corners));
        if out.len() == MOST {
            break;
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.into_iter().map(|(_, corners)| corners).collect()
}

const NEIGHBORS: [(i64, i64); 8] = [
    (-1, -1),
    (0, -1),
    (1, -1),
    (-1, 0),
    (1, 0),
    (-1, 1),
    (0, 1),
    (1, 1),
];

/// The length of a side, by the corner where it begins.
pub(crate) fn side(corners: Corners, i: usize) -> f32 {
    let [[ax, ay], [bx, by]] = [corners[i], corners[(i + 1) % 4]];
    (bx - ax).hypot(by - ay)
}

/// All that is needed to go around some points, in order.
fn hull(points: &mut Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    points.dedup();
    if points.len() < 3 {
        return points.clone();
    }
    let turns = |a: [f32; 2], b: [f32; 2], c: [f32; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]) > 0.0
    };
    let half = |all: &mut dyn Iterator<Item = &[f32; 2]>| {
        let mut out: Vec<[f32; 2]> = Vec::new();
        for point in all {
            while out.len() > 1 && !turns(out[out.len() - 2], out[out.len() - 1], *point) {
                out.pop();
            }
            out.push(*point);
        }
        out.pop();
        out
    };
    let mut out = half(&mut points.iter());
    out.extend(half(&mut points.iter().rev()));
    out
}

/// The rectangle with the least area around some points, in any direction.
fn smallest_rectangle(points: &mut Vec<[f32; 2]>) -> Option<Corners> {
    let hull = hull(points);
    let mut best: Option<(f32, Corners)> = None;
    for i in 0..hull.len() {
        let [[ax, ay], [bx, by]] = [hull[i], hull[(i + 1) % hull.len()]];
        let length = (bx - ax).hypot(by - ay);
        if length == 0.0 {
            continue;
        }
        let (ux, uy) = ((bx - ax) / length, (by - ay) / length);
        let mut ends = [f32::MAX, f32::MIN, f32::MAX, f32::MIN];
        for [x, y] in &hull {
            let (along, across) = (x * ux + y * uy, y * ux - x * uy);
            ends = [
                ends[0].min(along),
                ends[1].max(along),
                ends[2].min(across),
                ends[3].max(across),
            ];
        }
        let area = (ends[1] - ends[0]) * (ends[3] - ends[2]);
        if best.is_none_or(|(least, _)| area < least) {
            let place =
                |along: f32, across: f32| [along * ux - across * uy, along * uy + across * ux];
            let corners = [
                place(ends[0], ends[2]),
                place(ends[1], ends[2]),
                place(ends[1], ends[3]),
                place(ends[0], ends[3]),
            ];
            best = Some((area, corners));
        }
    }
    best.map(|(_, corners)| corners)
}

/// Of the map inside of a rectangle.
fn mean(map: &[f32], width: usize, height: usize, corners: &Corners) -> f32 {
    let ([a, b, _, d], count) = (*corners, |length: f32| (length.ceil() as usize).max(1));
    let (along, across) = (count(side(*corners, 0)), count(side(*corners, 3)));
    let mut sum = 0.0;
    for i in 0..along * across {
        let u = ((i % along) as f32 + 0.5) / along as f32;
        let v = ((i / along) as f32 + 0.5) / across as f32;
        let place = |c: usize| a[c] + (b[c] - a[c]) * u + (d[c] - a[c]) * v;
        let x = (place(0).round().max(0.0) as usize).min(width - 1);
        let y = (place(1).round().max(0.0) as usize).min(height - 1);
        sum += map[y * width + x];
    }
    sum / (along * across) as f32
}

/// By a distance to all sides.
fn grow(corners: Corners, by: f32) -> Corners {
    let [a, b, _, d] = corners;
    let unit = |from: [f32; 2], to: [f32; 2]| {
        let length = (to[0] - from[0]).hypot(to[1] - from[1]).max(1e-6);
        [
            (to[0] - from[0]) / length * by,
            (to[1] - from[1]) / length * by,
        ]
    };
    let (u, v) = (unit(a, b), unit(a, d));
    let signs = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
    std::array::from_fn(|i| {
        let (s, t) = signs[i];
        // The map says it for the middle of each pixel.
        [0, 1].map(|c| corners[i][c] + s * u[c] + t * v[c] + 0.5)
    })
}

/// Begins with the upper left corner. High ones are columns, which are read from top to
/// bottom; those begin with the upper right corner.
fn reading_order(corners: Corners) -> Corners {
    let first = (0..4).min_by(|a, b| {
        let sum = |i: &usize| corners[*i][0] + corners[*i][1];
        sum(a).total_cmp(&sum(b))
    });
    let from = first.unwrap_or(0);
    // Clockwise already, since the sides were measured to the right of each other.
    let turned = |from: usize| std::array::from_fn(|i| corners[(from + i) % 4]);
    let level: Corners = turned(from);
    match side(level, 1) >= 1.5 * side(level, 0) {
        true => turned(from + 1),
        false => level,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A map with some rectangles, by their middle, half sizes and angle.
    fn map(size: usize, all: &[([f32; 2], [f32; 2], f32)]) -> Vec<f32> {
        let inside = |i: usize| {
            let (x, y) = ((i % size) as f32 + 0.5, (i / size) as f32 + 0.5);
            all.iter().any(|([cx, cy], [w, h], angle)| {
                let (sin, cos) = angle.sin_cos();
                let (dx, dy) = (x - cx, y - cy);
                (dx * cos + dy * sin).abs() <= *w && (dy * cos - dx * sin).abs() <= *h
            })
        };
        (0..size * size)
            .map(|i| 0.9 * inside(i) as u8 as f32)
            .collect()
    }

    #[test]
    fn lines_grow_back_to_the_height_of_their_letters() {
        let found = find(&map(200, &[([100.0, 150.0], [60.0, 6.0], 0.0)]), 200, 200);
        assert_eq!(found.len(), 1);
        let [[left, top], [right, _], [_, below], _] = found[0];
        // 120 x 12 grows by 1440 * 1.6 / 264 = 8.7 to each side.
        for (is, wanted) in [(left, 31.3), (right, 168.7), (top, 135.3), (below, 164.7)] {
            assert!((is - wanted).abs() < 2.0, "{is} {wanted}");
        }
    }

    #[test]
    fn slanted_ones_and_columns_begin_where_one_starts_to_read() {
        for angle in [-0.4, -0.1, 0.0, 0.2, 0.45] {
            let found = find(&map(300, &[([150.0, 150.0], [90.0, 8.0], angle)]), 300, 300);
            let [first, second, ..] = found[0];
            let along = [second[0] - first[0], second[1] - first[1]];
            assert!((along[1].atan2(along[0]) - angle).abs() < 0.05, "{found:?}");
        }
        // Down along the right side.
        let found = find(&map(300, &[([150.0, 150.0], [8.0, 90.0], 0.0)]), 300, 300);
        let [first, second, third, _] = found[0];
        assert!(first[0] > 155.0 && first[1] < 70.0 && second[1] > 230.0 && third[0] < 145.0);
    }

    #[test]
    fn neighbors_stay_apart_and_spots_are_nothing() {
        let all = [
            ([60.0, 60.0], [40.0, 5.0], 0.0),
            ([60.0, 80.0], [40.0, 5.0], 0.0),
            ([150.0, 150.0], [1.0, 1.0], 0.0),
        ];
        let found = find(&map(200, &all), 200, 200);
        assert_eq!(found.len(), 2);
        assert!(found[0][0][1] < found[1][0][1], "from top to bottom");
        // At the edges, and of odd sizes, nothing goes wrong.
        let whole = vec![1.0; 40 * 30];
        assert_eq!(find(&whole, 40, 30).len(), 1);
        for (map, width, height) in [(&whole[..0], 0, 0), (&whole[..], 41, 30), (&whole, 1, 1200)] {
            find(map, width, height);
        }
        let checks: Vec<f32> = (0..200 * 200).map(|i| (i % 4 == 0) as u8 as f32).collect();
        find(&checks, 200, 200);
        assert!(find(&[f32::NAN; 100], 10, 10).is_empty());
    }
}
