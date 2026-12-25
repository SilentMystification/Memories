//! Photos closer together than their diagonals allow, by their real shapes.

use crate::pattern::random;

/// Side of a grid cell. No photo and the gap beside it are longer, so those that
/// touch are in neighboring cells.
const CELL: f64 = 1.45;
/// Distance between the rings on which a free spot is looked for.
const RING: f64 = 0.09;
/// Directions on a ring, as cosine and sine, to both sides in turn.
const TURNS: [[f64; 2]; 16] = {
    // Of 0, 22.5, 45 and 67.5 degrees.
    const A: f64 = 0.923_879_532_511_286_7;
    const B: f64 = std::f64::consts::FRAC_1_SQRT_2;
    const C: f64 = 0.382_683_432_365_089_8;
    [
        [1.0, 0.0],
        [A, C],
        [A, -C],
        [B, B],
        [B, -B],
        [C, A],
        [C, -A],
        [0.0, 1.0],
        [0.0, -1.0],
        [-C, A],
        [-C, -A],
        [-B, B],
        [-B, -B],
        [-A, C],
        [-A, -C],
        [-1.0, 0.0],
    ]
};

const NONE: u32 = u32::MAX;

/// Moves photos that would overlap to the closest free spot. `at` has the slot of
/// each and its center, `sizes` how wide and high it is. `gap` stays free between
/// two of them.
///
/// Lower slots go first and never give way to higher ones. So photos that are
/// added later, in higher slots, do not move those that are there.
pub(crate) fn separate(at: &mut [(u32, [f64; 2])], sizes: &[[f64; 2]], gap: f64) {
    let mut order: Vec<u32> = (0..at.len() as u32).collect();
    order.sort_unstable_by_key(|&i| at[i as usize].0);
    let mut heads = vec![NONE; (at.len() * 2).next_power_of_two()];
    let mut links = vec![NONE; at.len()];
    let cell = |at: [f64; 2]| at.map(|v| (v / CELL).floor() as i32);
    let mask = heads.len() - 1;
    let entry =
        |[x, y]: [i32; 2]| random((x as u32 as u64) << 32 | y as u32 as u64) as usize & mask;

    // Centers around the photo that is being placed, and how far it has to be from
    // each of them to one of the sides.
    let mut around: Vec<[f64; 4]> = Vec::new();
    for i in order {
        let i = i as usize;
        let (_, wish) = at[i];
        let [cx, cy] = cell(wish);
        let mut reach = 0;
        let mut ring = 0;
        // Outwards first, where there is most room.
        let out = wish[0].hypot(wish[1]);
        let out = if out > 0.0 {
            wish.map(|v| v / out)
        } else {
            [1.0, 0.0]
        };
        let to = 'search: loop {
            // Everything that a spot on this ring could touch.
            let needed = (ring as f64 * RING / CELL).ceil() as i32 + 1;
            if needed > reach {
                reach = needed;
                around.clear();
                for (x, y) in (cx - reach..=cx + reach)
                    .flat_map(|x| (cy - reach..=cy + reach).map(move |y| (x, y)))
                {
                    let mut next = heads[entry([x, y])];
                    while next != NONE {
                        let other = next as usize;
                        let center = at[other].1;
                        // Others can share the entry.
                        if cell(center) == [x, y] {
                            let apart = |k: usize| (sizes[i][k] + sizes[other][k]) / 2.0 + gap;
                            around.push([center[0], center[1], apart(0), apart(1)]);
                        }
                        next = links[other];
                    }
                }
            }
            let turns = if ring == 0 { &TURNS[..1] } else { &TURNS[..] };
            for [cos, sin] in turns {
                let away = ring as f64 * RING;
                let spot = [
                    wish[0] + away * (out[0] * cos - out[1] * sin),
                    wish[1] + away * (out[0] * sin + out[1] * cos),
                ];
                let hits =
                    |[x, y, w, h]: &[f64; 4]| (spot[0] - x).abs() < *w && (spot[1] - y).abs() < *h;
                match around.iter().position(hits) {
                    None => {
                        break 'search spot;
                    }
                    // It is likely in the way of the next spot as well.
                    Some(found) => around.swap(0, found),
                }
            }
            ring += 1;
        };
        at[i].1 = to;
        let head = &mut heads[entry(cell(to))];
        links[i] = std::mem::replace(head, i as u32);
    }
}
