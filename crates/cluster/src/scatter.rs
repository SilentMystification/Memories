//! Photos within one group: each slot is a place in an irregular pattern.

use crate::pattern::{self, DRIFT};
use crate::{Placed, Slot, Sorted};
use memories_core::PhotoId;

/// Free ring around the photos of a group. Photos have a diagonal of 1.
const MARGIN: f64 = 0.5 + DRIFT + 0.05;

/// Places a group's shown photos around the origin and returns its radius. `name`
/// turns the pattern, so that no two groups look the same.
/// Photos without a saved slot, in order of time, take slots outside all others.
pub(crate) fn fill(
    members: &[Sorted],
    name: u64,
    place: u64,
    saved: &[Slot],
    out: &mut Vec<Placed>,
    new_slots: &mut Vec<Slot>,
) -> f64 {
    let mut slots: Vec<Option<u32>> = members
        .iter()
        .map(|p| {
            let found = saved.binary_search_by_key(&(p.id, place), |s| (s.photo, s.place));
            Some(saved[found.ok()?].slot)
        })
        .collect();
    // A photo whose date changed arrives with a slot from its old group.
    let mut taken: Vec<(u32, PhotoId, usize)> = (0..members.len())
        .filter_map(|i| Some((slots[i]?, members[i].id, i)))
        .collect();
    taken.sort_unstable();
    for pair in taken.windows(2) {
        if pair[0].0 == pair[1].0 {
            slots[pair[1].2] = None;
        }
    }
    let turn = (name >> 32) as f64 / 2f64.powi(32) * std::f64::consts::TAU;
    let (sin, cos) = turn.sin_cos();
    let mut next = taken.last().map_or(0, |last| last.0.saturating_add(1));
    let mut outermost = 0;
    let most = next as usize + slots.iter().filter(|slot| slot.is_none()).count();
    let places = pattern::places(most);
    for (photo, slot) in members.iter().zip(slots) {
        let slot = slot.unwrap_or_else(|| {
            let slot = next;
            next = next.saturating_add(1);
            new_slots.push(Slot {
                photo: photo.id,
                place,
                slot,
            });
            slot
        });
        if photo.shown {
            outermost = outermost.max(slot);
            let [x, y] = pattern::place(&places, slot);
            let (x, y) = (x * cos - y * sin, x * sin + y * cos);
            out.push(Placed {
                row: photo.row,
                x: x as f32,
                y: y as f32,
            });
        }
    }
    // Grow in steps, so that adding a photo rarely pushes other groups around.
    let mut capacity = 1.0f64;
    while capacity < outermost as f64 + 1.0 {
        capacity = (capacity * 1.25).ceil();
    }
    // Later places are never closer to the center.
    let last = (capacity - 1.0).min(u32::MAX as f64) as u32;
    let [x, y] = pattern::place(&pattern::places(last as usize + 1), last);
    x.hypot(y) + MARGIN
}
