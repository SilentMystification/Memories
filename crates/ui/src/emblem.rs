//! How groups look: a color of their own, which never changes by itself, and an emblem that can
//! be seen up close. Both follow from the lasting number of the group until the user chooses
//! others: see [`Value::number`].

use crate::shape::Shapes;
use crate::theme::{contrast, Color, Lch, GROUP_COLORS};
use crate::Point;
use memories_engine::{group_slot, Value, OWN_COLORS};
use std::f32::consts::TAU;
use std::sync::OnceLock;

/// Where the circle of colors begins: at a red.
const FIRST_HUE: f32 = 25.0;
/// So many colors have the same lightness. More of them could not be told apart by the hue.
const ROUND: u32 = 8;
const LIGHTS: [f32; 3] = [0.72, 0.56, 0.86];

/// Places on the circle of colors that are as far as possible from all before: first opposite
/// ends, then the middles between them, and so on. In degrees, for a number from 1.
fn hue(number: u32) -> f32 {
    // 0, 1/2, 1/4, 3/4, 1/8, 5/8, ...
    let part = (number - 1).reverse_bits() as f64 / (1u64 << 32) as f64;
    (part * 360.0) as f32
}

/// All colors by [`group_slot`]. The first one is not used.
fn colors() -> &'static [Color; 256] {
    static COLORS: OnceLock<[Color; 256]> = OnceLock::new();
    COLORS.get_or_init(|| {
        std::array::from_fn(|slot| {
            let number = slot as u32;
            if number > OWN_COLORS {
                let chosen = (number - OWN_COLORS - 1) as usize;
                return GROUP_COLORS[chosen % GROUP_COLORS.len()];
            }
            let number = number.max(1);
            Lch {
                light: LIGHTS[((number - 1) / ROUND) as usize % LIGHTS.len()],
                chroma: 0.19,
                hue: (hue(number) + FIRST_HUE) % 360.0,
            }
            .color()
        })
    })
}

/// The same for the shaders, with four bytes for each. In two halves, because larger arrays have
/// no `Default`.
pub fn palette() -> [[[u32; 4]; 32]; 2] {
    let colors = colors();
    let packed = |slot: usize| {
        let [r, g, b, _] = colors[slot].map(|part| (part * 255.0).round() as u32);
        r | g << 8 | b << 16 | 255 << 24
    };
    std::array::from_fn(|half| {
        std::array::from_fn(|row| std::array::from_fn(|n| packed(half * 128 + row * 4 + n)))
    })
}

/// `None` for what is no group.
pub fn color(value: &Value) -> Option<Color> {
    let slot = group_slot(value);
    (slot > 0).then(|| colors()[slot as usize])
}

/// What there is to choose from.
pub const EMBLEMS: [&str; 24] = [
    "Star", "Heart", "Triangle", "Square", "Diamond", "Hexagon", "Cross", "Moon", "Sun", "Drop",
    "Flower", "Bolt", "Waves", "Mountain", "Tree", "House", "Flag", "Crown", "Anchor", "Fish",
    "Umbrella", "Boat", "Music", "Ring",
];

/// The place among [`EMBLEMS`]. Those that nobody has chosen look like chance, but neighbors
/// have different ones.
pub fn emblem(value: &Value) -> usize {
    match value.emblem {
        0 => (value.number as usize * 7 + 3) % EMBLEMS.len(),
        own => (own as usize - 1) % EMBLEMS.len(),
    }
}

/// A disc in the color of the group with its emblem.
pub fn draw(shapes: &mut Shapes, value: &Value, center: Point, r: f32) {
    if let Some(color) = color(value) {
        draw_with(shapes, emblem(value), color, center, r);
    }
}

pub fn draw_with(shapes: &mut Shapes, emblem: usize, color: Color, center: Point, r: f32) {
    shapes.circle(center, r, color, 0.0, color);
    let inks = [[0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]];
    let dark = contrast(inks[0], color) >= contrast(inks[1], color);
    let ink = if dark { inks[0] } else { inks[1] };
    let (size, width) = (r * 0.56, (r * 0.17).max(1.0));
    for line in lines(emblem) {
        for pair in line.windows(2) {
            let at = |[x, y]: Point| [center[0] + x * size, center[1] + y * size];
            shapes.line(at(pair[0]), at(pair[1]), width, ink);
        }
    }
}

/// Points on a part of a circle, from one angle to another.
fn arc([x, y]: Point, r: f32, from: f32, to: f32) -> Vec<Point> {
    let steps = 14;
    let angle = |i| from + (to - from) * i as f32 / steps as f32;
    let at = |angle: f32| [x + r * angle.cos(), y + r * angle.sin()];
    (0..=steps).map(|i| at(angle(i))).collect()
}

/// A closed line with so many corners, which are in turn this far from the middle.
fn corners(count: usize, distances: [f32; 2], turned: f32) -> Vec<Point> {
    let corner = |i: usize| {
        let angle = (i as f32 / count as f32 + turned - 0.25) * TAU;
        let r = distances[i % 2];
        [r * angle.cos(), r * angle.sin()]
    };
    (0..=count).map(corner).collect()
}

/// The lines of an emblem, from -1 to 1.
fn lines(emblem: usize) -> Vec<Vec<Point>> {
    let half = TAU / 2.0;
    match EMBLEMS[emblem % EMBLEMS.len()] {
        "Star" => vec![corners(10, [1.1, 0.46], 0.0)],
        "Heart" => {
            let at = |i: i32| {
                let t = i as f32 / 24.0 * TAU;
                let up = 13.0 * t.cos()
                    - 5.0 * (2.0 * t).cos()
                    - 2.0 * (3.0 * t).cos()
                    - (4.0 * t).cos();
                [t.sin().powi(3), -up / 16.0]
            };
            vec![(0..=24).map(at).collect()]
        }
        "Triangle" => vec![corners(3, [1.1; 2], 0.0)],
        "Square" => vec![corners(4, [1.15; 2], 0.125)],
        "Diamond" => vec![corners(4, [1.15, 0.75], 0.0)],
        "Hexagon" => vec![corners(6, [1.05; 2], 0.0)],
        "Cross" => vec![vec![[0.0, -1.0], [0.0, 1.0]], vec![[-1.0, 0.0], [1.0, 0.0]]],
        "Moon" => {
            let mut line = arc([0.0, 0.0], 1.0, 0.16 * TAU, 0.84 * TAU);
            line.extend(arc([0.42, 0.0], 0.84, 0.76 * TAU, 0.24 * TAU));
            line.push(line[0]);
            vec![line]
        }
        "Sun" => {
            let mut all = vec![arc([0.0, 0.0], 0.48, 0.0, TAU)];
            all.extend((0..8).map(|i| {
                let (sin, cos) = (i as f32 / 8.0 * TAU).sin_cos();
                vec![[0.85 * cos, 0.85 * sin], [1.15 * cos, 1.15 * sin]]
            }));
            all
        }
        "Drop" => {
            let mut line = vec![[0.0, -1.1]];
            line.extend(arc([0.0, 0.35], 0.7, -0.06 * TAU, 0.56 * TAU));
            line.push([0.0, -1.1]);
            vec![line]
        }
        "Flower" => {
            let petal = |i| {
                let (sin, cos) = ((i as f32 / 5.0 - 0.25) * TAU).sin_cos();
                arc([0.62 * cos, 0.62 * sin], 0.4, 0.0, TAU)
            };
            (0..5).map(petal).collect()
        }
        "Bolt" => vec![vec![
            [0.25, -1.1],
            [-0.6, 0.15],
            [0.0, 0.15],
            [-0.25, 1.1],
            [0.6, -0.15],
            [0.0, -0.15],
            [0.25, -1.1],
        ]],
        "Waves" => {
            let wave = |y: f32| {
                let at = |i: i32| {
                    let x = i as f32 / 8.0 - 1.0;
                    [x, y + 0.2 * (x * TAU).sin()]
                };
                (0..=16).map(at).collect()
            };
            vec![wave(-0.55), wave(0.0), wave(0.55)]
        }
        "Mountain" => vec![vec![
            [-1.1, 0.75],
            [-0.3, -0.75],
            [0.15, 0.1],
            [0.45, -0.3],
            [1.1, 0.75],
            [-1.1, 0.75],
        ]],
        "Tree" => vec![
            vec![[0.0, -1.1], [0.75, 0.45], [-0.75, 0.45], [0.0, -1.1]],
            vec![[0.0, 0.45], [0.0, 1.1]],
        ],
        "House" => vec![
            vec![[-1.1, 0.0], [0.0, -1.0], [1.1, 0.0]],
            vec![[-0.75, -0.2], [-0.75, 0.9], [0.75, 0.9], [0.75, -0.2]],
        ],
        "Flag" => vec![
            vec![[-0.65, 1.1], [-0.65, -1.0]],
            vec![[-0.65, -1.0], [0.9, -0.5], [-0.65, 0.05]],
        ],
        "Crown" => vec![vec![
            [-0.95, 0.7],
            [-1.0, -0.6],
            [-0.45, 0.05],
            [0.0, -0.85],
            [0.45, 0.05],
            [1.0, -0.6],
            [0.95, 0.7],
            [-0.95, 0.7],
        ]],
        "Anchor" => vec![
            arc([0.0, -0.8], 0.27, 0.0, TAU),
            vec![[0.0, -0.5], [0.0, 1.0]],
            vec![[-0.5, -0.2], [0.5, -0.2]],
            arc([0.0, 0.1], 0.9, 0.03 * TAU, 0.47 * TAU),
        ],
        "Fish" => {
            let mut line = arc([-0.2, 0.42], 0.95, 0.63 * TAU, 0.9 * TAU);
            line.extend([[1.1, 0.5], [1.1, -0.5]]);
            line.extend(arc([-0.2, -0.42], 0.95, 0.1 * TAU, 0.37 * TAU));
            line.push(line[0]);
            vec![line]
        }
        "Umbrella" => {
            let mut line = arc([0.0, 0.05], 1.05, half, TAU);
            line.push(line[0]);
            let mut handle = vec![[0.0, 0.05], [0.0, 0.85]];
            handle.extend(arc([0.25, 0.85], 0.25, half, 0.0));
            vec![line, handle]
        }
        "Boat" => vec![
            vec![
                [-1.1, 0.4],
                [1.1, 0.4],
                [0.65, 1.0],
                [-0.65, 1.0],
                [-1.1, 0.4],
            ],
            vec![[0.0, 0.4], [0.0, -1.1], [0.8, 0.05], [0.0, 0.05]],
        ],
        "Music" => vec![
            arc([-0.5, 0.75], 0.3, 0.0, TAU),
            arc([0.6, 0.55], 0.3, 0.0, TAU),
            vec![[-0.2, 0.75], [-0.2, -0.8], [0.9, -1.0], [0.9, 0.55]],
        ],
        _ => vec![
            arc([0.0, 0.0], 1.0, 0.0, TAU),
            arc([0.0, 0.0], 0.35, 0.0, TAU),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_begin_at_opposite_ends_and_then_fill_the_middles() {
        let hues: Vec<f32> = (1..=8).map(hue).collect();
        assert_eq!(hues, [0.0, 180.0, 90.0, 270.0, 45.0, 225.0, 135.0, 315.0]);
        let all: std::collections::BTreeSet<u32> = palette()
            .iter()
            .flatten()
            .flatten()
            .skip(1)
            .take(64)
            .copied()
            .collect();
        assert_eq!(all.len(), 64, "no two of the first groups are the same");
    }

    #[test]
    fn every_emblem_can_be_drawn_and_looks_different() {
        let all: Vec<Vec<Vec<Point>>> = (0..EMBLEMS.len()).map(lines).collect();
        for (n, one) in all.iter().enumerate() {
            let points = one.iter().flatten().flatten();
            assert!(one.iter().all(|line| line.len() > 1), "{}", EMBLEMS[n]);
            assert!(
                points.clone().all(|part| part.abs() < 1.3),
                "{}",
                EMBLEMS[n]
            );
            assert!(!all[..n].contains(one), "{}", EMBLEMS[n]);
        }
    }
}
