//! Nested grouping of photos and where each one sits on the canvas.
//!
//! Lengths are in photo units: a photo's diagonal is 1, whatever its shape, so
//! photos whose centers are at least 1 apart never overlap.

mod criteria;
mod pack;
mod scatter;

pub use criteria::{layout_name, Criterion, NO_KEY};
pub use scatter::photo_offset;

use memories_core::{FolderId, PhotoId};
use pack::Circle;

/// Deepest nesting supported.
pub const MAX_LEVELS: usize = 4;
/// `Group::parent` of the root.
pub const NO_PARENT: u32 = u32::MAX;
/// Space around a group of groups, relative to its radius.
const GROUP_MARGIN: f64 = 0.06;

/// Every known photo, one entry per photo in each slice.
#[derive(Clone, Copy)]
pub struct Photos<'a> {
    pub id: &'a [PhotoId],
    /// Camera-local seconds since 1970, or `i64::MIN` when unknown.
    pub taken: &'a [i64],
    /// `u32::MAX` when unknown.
    pub device: &'a [u32],
    pub folder: &'a [FolderId],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub parent: u32,
    /// 0 for the root, 1 for groups by the first criterion, and so on.
    pub depth: u8,
    /// Value of this level's criterion. See [`Criterion::label`].
    pub key: i64,
    /// Absolute center.
    pub x: f64,
    pub y: f64,
    pub radius: f64,
    /// Range in [`Layout::photos`], including nested groups.
    pub photos: std::ops::Range<u32>,
    /// Index after the last nested group. Groups are stored parents first, so
    /// the children of group `g` start at `g + 1`, each followed by the group
    /// at its own `end`.
    pub end: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    /// Index into the input slices.
    pub row: u32,
    /// Absolute center.
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub groups: Vec<Group>,
    /// Shown photos. Those of one group are next to each other.
    pub photos: Vec<Placed>,
    /// Slots assigned by this call. Save them and pass them in next time.
    pub new_slots: Vec<(PhotoId, u32)>,
}

impl Layout {
    /// Indices of the groups directly inside `group`.
    pub fn children(&self, group: u32) -> impl Iterator<Item = u32> + '_ {
        let end = self.groups[group as usize].end;
        let mut next = group + 1;
        std::iter::from_fn(move || {
            let child = (next < end).then_some(next)?;
            next = self.groups[child as usize].end;
            Some(child)
        })
    }

    /// Groups that directly hold photos.
    pub fn is_leaf(&self, group: u32) -> bool {
        self.groups[group as usize].end == group + 1
    }
}

struct Sorted {
    keys: [i64; MAX_LEVELS],
    taken: i64,
    id: PhotoId,
    row: u32,
    shown: bool,
}

/// Groups and places photos. The same input always gives the same result.
///
/// `shown` lists the rows to display, ascending. The others keep their slots so
/// that hiding and showing a folder changes nothing. `saved` holds the slots
/// from earlier calls with the same criteria, sorted by photo.
///
/// A photo with a saved slot keeps its position within its group. Groups are
/// placed in key order and sized in steps, so they rarely move either.
pub fn layout(
    photos: Photos,
    shown: &[u32],
    criteria: &[Criterion],
    saved: &[(PhotoId, u32)],
) -> Layout {
    assert!(criteria.len() <= MAX_LEVELS);
    let count = photos.id.len();
    assert!(
        photos.taken.len() == count && photos.device.len() == count && photos.folder.len() == count
    );
    let mut is_shown = vec![false; count];
    for &row in shown {
        is_shown[row as usize] = true;
    }
    let mut sorted: Vec<Sorted> = (0..count)
        .map(|i| {
            let mut keys = [0; MAX_LEVELS];
            for (key, criterion) in keys.iter_mut().zip(criteria) {
                *key = criterion.key(photos.taken[i], photos.device[i], photos.folder[i]);
            }
            Sorted {
                keys,
                taken: photos.taken[i],
                id: photos.id[i],
                row: i as u32,
                shown: is_shown[i],
            }
        })
        .collect();
    sorted.sort_unstable_by_key(|p| (p.keys, p.taken, p.id));

    let mut out = Layout::default();
    out.photos.reserve(shown.len());
    build(&mut out, &sorted, criteria.len(), 0, 0, NO_PARENT, saved);
    if out.groups.is_empty() {
        return out;
    }
    // Groups were placed relative to their parent. Parents come first.
    for i in 1..out.groups.len() {
        let parent = out.groups[i].parent as usize;
        let (x, y) = (out.groups[parent].x, out.groups[parent].y);
        out.groups[i].x += x;
        out.groups[i].y += y;
    }
    for group in &out.groups {
        let leaf = group.depth as usize == criteria.len();
        if leaf {
            for photo in &mut out.photos[group.photos.start as usize..group.photos.end as usize] {
                photo.x = (group.x + photo.x as f64) as f32;
                photo.y = (group.y + photo.y as f64) as f32;
            }
        }
    }
    out
}

/// Adds the group holding `members` and everything nested in it. Returns its
/// index, or `None` if nothing in it is shown.
fn build(
    out: &mut Layout,
    members: &[Sorted],
    levels: usize,
    depth: usize,
    key: i64,
    parent: u32,
    saved: &[(PhotoId, u32)],
) -> Option<u32> {
    let index = out.groups.len() as u32;
    let first_photo = out.photos.len() as u32;
    out.groups.push(Group {
        parent,
        depth: depth as u8,
        key,
        x: 0.0,
        y: 0.0,
        radius: 0.0,
        photos: 0..0,
        end: 0,
    });
    let radius = if depth == levels {
        scatter::fill(members, saved, &mut out.photos, &mut out.new_slots)
    } else {
        let mut children = Vec::new();
        for group in members.chunk_by(|a, b| a.keys[depth] == b.keys[depth]) {
            let key = group[0].keys[depth];
            children.extend(build(out, group, levels, depth + 1, key, index, saved));
        }
        let mut circles: Vec<Circle> = children
            .iter()
            .map(|&child| Circle {
                x: 0.0,
                y: 0.0,
                r: out.groups[child as usize].radius * (1.0 + GROUP_MARGIN),
            })
            .collect();
        pack::pack(&mut circles);
        let around = pack::enclose(&circles);
        for (&child, circle) in children.iter().zip(&circles) {
            out.groups[child as usize].x = circle.x - around.x;
            out.groups[child as usize].y = circle.y - around.y;
        }
        if children.is_empty() {
            0.0
        } else {
            round_up(around.r)
        }
    };
    let last_photo = out.photos.len() as u32;
    if last_photo == first_photo {
        out.groups.truncate(index as usize);
        return None;
    }
    let end = out.groups.len() as u32;
    let group = &mut out.groups[index as usize];
    group.radius = radius;
    group.photos = first_photo..last_photo;
    group.end = end;
    Some(index)
}

/// Rounds up in steps of 10%, so that small growth does not resize a group and
/// push its neighbors around.
fn round_up(radius: f64) -> f64 {
    const STEP: f64 = 1.1;
    let rounded = STEP.powf((radius.ln() / STEP.ln()).ceil());
    // Guard against rounding down by a hair in the logarithm.
    rounded.max(radius)
}
