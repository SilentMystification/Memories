//! Photos within one group: each slot is a place in an irregular pattern.

use crate::motion::{liveliness, most_tilt, seed, DRIFT, TILT};
use crate::pack::{self, Circle};
use crate::pattern::{self, Clumps};
use crate::{round_up, tight, Filled, Known, Placed, Slot, Sorted};
use memories_core::PhotoId;
use memories_profile::scope;

/// Free ring around the photos of a group.
const MARGIN: f64 = 0.12;
/// Groups with more photos than this are round enough.
const MOST_CENTERED: usize = 2000;
/// What stays free between two photos that drift towards each other.
const GAP: f64 = 0.02;
/// One free slot for so many photos is no reason to move any.
const SPARE: usize = 12;

/// Places a group's shown photos around the origin and returns them with its radius. `name`
/// turns the pattern, so that no two groups look the same.
/// Photos without a saved slot, in order of time, take the lowest free slots, which
/// usually are outside all others.
pub(crate) fn fill(members: &[Sorted], name: u64, place: u64, known: &Known) -> Filled {
    let mut new_slots = Vec::new();
    let _scope = scope("arrange: photos").of(members.len());
    let (saved, spacing) = (known.saved, known.spacing);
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
    // When photos have left, such as files that turned out to be copies, the outermost
    // ones move into the gaps. The others stay.
    let count = members.len();
    let end = taken.last().map_or(0, |last| last.0 as usize + 1);
    if end > count + count / SPARE {
        for slot in &mut slots {
            *slot = slot.filter(|slot| (*slot as usize) < count);
        }
    }
    let mut used: Vec<u32> = slots.iter().flatten().copied().collect();
    used.sort_unstable();
    let most = used.last().map_or(0, |last| *last as usize + 1).max(count);
    let mut used = used.into_iter().peekable();
    let mut free = (0..=u32::MAX).filter(move |slot| used.next_if_eq(slot).is_none());
    let places = pattern::places(most);
    let clumps = Clumps::new(name);
    let mut at = Vec::with_capacity(members.len());
    for (photo, slot) in members.iter().zip(slots) {
        let slot = slot.unwrap_or_else(|| {
            let slot = free.next().unwrap_or(u32::MAX);
            new_slots.push(Slot {
                photo: photo.id,
                place,
                slot,
            });
            slot
        });
        let [x, y] = clumps
            .moved(pattern::place(&places, slot))
            .map(|v| v * spacing);
        at.push((slot, [x * cos - y * sin, x * sin + y * cos]));
    }
    // Hidden ones as well, so that showing them moves nothing.
    let lively = liveliness(spacing);
    let sizes: Vec<[f64; 2]> = members
        .iter()
        .map(|photo| {
            let row = photo.row as usize;
            let [w, h] = [known.photos.width[row], known.photos.height[row]];
            let (w, h) = (w.max(1) as f64, h.max(1) as f64);
            let [w, h] = [w, h].map(|side| side / w.hypot(h));
            // Room for it upright as well as tilted.
            let lean = (TILT * lively * most_tilt(seed(photo.id))).sin();
            [w + h * lean, h + w * lean]
        })
        .collect();
    let step = scope("arrange: separate");
    tight::separate(&mut at, &sizes, 2.0 * DRIFT * lively + GAP);
    drop(step);
    // The middle of a few photos is not where the first one is.
    let circles = members.iter().zip(&at).filter(|(photo, _)| photo.shown);
    let circles: Vec<Circle> = circles
        .take(MOST_CENTERED + 1)
        .map(|(_, &(_, [x, y]))| Circle { x, y, r: 0.5 })
        .collect();
    let middle = match circles.len() {
        0 | MOST_CENTERED.. => [0.0; 2],
        _ => {
            let around = pack::enclose(&pack::outermost(circles));
            [around.x, around.y]
        }
    };
    let mut radius = 0f64;
    let mut photos = Vec::with_capacity(members.len());
    for ((photo, (_, at)), size) in members.iter().zip(at).zip(sizes) {
        if photo.shown {
            let [x, y] = [at[0] - middle[0], at[1] - middle[1]];
            // Its farthest corner.
            let corner = (x.abs() + size[0] / 2.0).hypot(y.abs() + size[1] / 2.0);
            radius = radius.max(corner);
            photos.push(Placed {
                row: photo.row,
                x: x as f32,
                y: y as f32,
            });
        }
    }
    // In steps, so that adding a photo rarely pushes other groups around.
    Filled {
        photos,
        new_slots,
        radius: round_up(radius + DRIFT * lively + MARGIN),
    }
}
