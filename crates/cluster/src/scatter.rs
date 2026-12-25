//! Photos within one group: a sunflower spiral with a little jitter.

use crate::{Placed, Slot, Sorted};
use memories_core::PhotoId;

/// Jitter radius. Two neighbors can approach each other by twice this.
const JITTER: f64 = 0.04;
/// On a spiral with radius `sqrt(n + 0.5)`, no two points are closer than 1.546.
const SPACING: f64 = (1.0 + 2.0 * JITTER) / 1.546;
/// Free ring around the photos of a group.
const MARGIN: f64 = 0.6;

/// Position of a photo relative to the center of its group.
pub fn photo_offset(photo: PhotoId, slot: u32) -> (f64, f64) {
    let golden_angle = std::f64::consts::PI * (3.0 - 5f64.sqrt());
    let radius = SPACING * (slot as f64 + 0.5).sqrt();
    let (sin, cos) = (slot as f64 * golden_angle).sin_cos();
    // The jitter follows the photo, so it needs no storage.
    let mut bits = photo.0.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    bits ^= bits >> 32;
    let angle = (bits & 0xFFFF) as f64 / 65_536.0 * std::f64::consts::TAU;
    let distance = JITTER * ((bits >> 16 & 0xFFFF) as f64 / 65_536.0).sqrt();
    (
        radius * cos + distance * angle.cos(),
        radius * sin + distance * angle.sin(),
    )
}

/// Places a group's shown photos around the origin and returns its radius.
/// Photos without a saved slot, in order of time, take slots outside all others.
pub(crate) fn fill(
    members: &[Sorted],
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
    let mut next = taken.last().map_or(0, |last| last.0.saturating_add(1));
    let mut outermost = 0;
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
            let (x, y) = photo_offset(photo.id, slot);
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
    SPACING * capacity.sqrt() + MARGIN
}
