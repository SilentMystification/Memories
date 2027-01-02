//! Nested grouping of photos and where each one sits on the canvas.
//!
//! Lengths are in photo units: a photo's diagonal is 1, whatever its shape, so
//! photos whose centers are at least 1 apart never overlap.

pub mod calendar;
mod criteria;
mod grid;
mod motion;
mod near;
mod pack;
mod pattern;
mod scatter;
mod settle;
mod tight;

pub use calendar::{Calendar, Cell, CellKind, Period};
pub use criteria::{layout_name, Criterion, NO_KEY};
pub use grid::{Block, Shape, PHOTO as GRID_PHOTO};

/// The year of a time in seconds since 1970.
pub fn year(seconds: i64) -> i64 {
    criteria::civil(seconds.div_euclid(86_400)).0
}

pub use memories_places::Level;
use memories_profile::scope;
pub use motion::{liveliness, most_tilt, seed, tilt, DRIFT, GROUP_DRIFT, ROCKING, TILT};

use memories_core::{FolderId, PhotoId};
use pack::Circle;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Mutex, OnceLock, PoisonError};

/// Deepest nesting supported, with groups inside groups of the user.
pub const MAX_LEVELS: usize = 8;
/// So many criteria can be chosen.
pub const MOST_CRITERIA: usize = 4;
/// `Group::parent` of the root.
pub const NO_PARENT: u32 = u32::MAX;
/// Space around a group of groups, relative to its radius.
const GROUP_MARGIN: f64 = 0.08;

/// Every known photo, one entry per photo in each slice.
#[derive(Clone, Copy)]
pub struct Photos<'a> {
    pub id: &'a [PhotoId],
    /// Camera-local seconds since 1970, or `i64::MIN` when unknown.
    pub taken: &'a [i64],
    /// `u32::MAX` when unknown.
    pub device: &'a [u32],
    pub folder: &'a [FolderId],
    /// Keys of the places at the levels among the criteria, or [`NO_KEY`]. At one
    /// that is not here, no photo has a place.
    pub places: &'a [(Level, Vec<i64>)],
    /// Keys of the trips, or empty.
    pub trips: &'a [i64],
    /// Numbers of the imports, or empty if no criterion is about them.
    pub imports: &'a [u32],
    /// As `taken`, of the files; or empty if no criterion is about them.
    pub created: &'a [i64],
    /// The directory of each photo, or empty if it is not grouped by folder.
    pub directory: &'a [i64],
    /// Pixels. Only their relation matters.
    pub width: &'a [u32],
    pub height: &'a [u32],
    /// The fields among the criteria. Others are ignored, and photos have no
    /// value in one that is not here.
    pub fields: &'a [Field],
    /// Rows of files that another one stands for, ascending: the same picture, or one of
    /// the same burst. They are not shown and, unlike what is only hidden, give up their
    /// slots.
    pub copies: &'a [u32],
}

/// Values that the user has given to photos. A photo with several is in several
/// groups.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Field {
    /// As in [`Criterion::Field`].
    pub id: u32,
    /// [`Group::key`] of each value, in the order that groups are placed in.
    pub keys: Vec<i64>,
    /// For values inside others: the way to each as indices into `keys`, from the outermost
    /// to itself. Empty if none is inside another one.
    pub paths: Vec<Vec<u32>>,
    /// Index of a photo and index into `keys`. Sorted, without repetitions.
    pub members: Vec<(u32, u32)>,
}

/// Fixes where a photo sits within its group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Slot {
    pub photo: PhotoId,
    /// Tells the groups of a photo apart that is in several. 0 without any
    /// value in a field.
    pub place: u64,
    pub slot: u32,
}

/// Where groups were before, relative to the group around them, and their radius,
/// by [`Group::name`].
pub type Places = HashMap<u64, [f32; 3]>;

/// A photo is shown at most this many times, however many values it has.
const MOST_PLACES: usize = 64;

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub parent: u32,
    /// 0 for the root, 1 for groups by the first criterion, and so on.
    pub depth: u8,
    /// Value of this level's criterion. See [`Criterion::label`].
    pub key: i64,
    /// The same for this group in every layout with the same criteria.
    pub name: u64,
    /// Absolute center.
    pub x: f64,
    pub y: f64,
    pub radius: f64,
    /// It has everything of the group around it, which has no other groups inside. It stands
    /// for that one, and is not shown.
    pub alone: bool,
    /// Range in [`Layout::photos`], including nested groups.
    pub photos: std::ops::Range<u32>,
    /// Different photos in that range. A photo can be in several nested groups.
    pub count: u32,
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
    pub new_slots: Vec<Slot>,
    /// For each group if they are in a grid. Empty for a cloud, where they are round.
    pub blocks: Vec<Block>,
    /// How they were asked to be, if they are in a grid.
    pub shape: Option<Shape>,
    /// All places of a calendar, if they are in one.
    pub cells: Vec<Cell>,
}

impl Layout {
    /// Photos are in rows and columns. See [`grid`].
    pub fn is_grid(&self) -> bool {
        self.shape.is_some()
    }

    /// How far everything reaches from the middle, to each side.
    pub fn extent(&self) -> f64 {
        match (self.blocks.first(), self.groups.first()) {
            (Some(all), _) => all.half[0].max(all.half[1]),
            (None, Some(all)) => all.radius,
            (None, None) => 1.0,
        }
    }

    /// Whether a place is in a group, that far from its middle.
    pub fn is_inside(&self, group: usize, [dx, dy]: [f64; 2]) -> bool {
        match self.blocks.get(group) {
            Some(Block { half: [w, h], .. }) => dx.abs() <= *w && dy.abs() <= *h,
            None => dx.hypot(dy) <= self.groups[group].radius,
        }
    }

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

    /// To pass to the next call, so that groups stay about where they are.
    pub fn places(&self) -> impl Iterator<Item = (u64, [f32; 3])> + '_ {
        let inside = self.groups.iter().skip(1);
        inside.map(|group| {
            let parent = &self.groups[group.parent as usize];
            let place = [group.x - parent.x, group.y - parent.y, group.radius];
            (group.name, place.map(|v| v as f32))
        })
    }

    /// Groups that directly hold photos.
    pub fn is_leaf(&self, group: u32) -> bool {
        self.groups[group as usize].end == group + 1
    }
}

/// A photo in an innermost group.
#[derive(Clone, Copy)]
struct Member {
    taken: i64,
    id: PhotoId,
    row: u32,
    /// See [`Slot::place`].
    place: u64,
    shown: bool,
}

/// An innermost group: its key at each level.
type Keys = [i64; MAX_LEVELS];

/// One of the groups that a photo is in.
#[derive(Clone, Copy)]
struct Within {
    keys: Keys,
    /// See [`Slot::place`].
    place: u64,
}

impl Within {
    /// The same photo with a value at a level.
    fn with(&self, level: usize, field: &Field, value: u32) -> Self {
        let mut keys = self.keys;
        match field.paths.get(value as usize) {
            None => keys[level] = value.into(),
            Some(path) => {
                for (key, value) in keys[level..].iter_mut().zip(path) {
                    *key = (*value).into();
                }
            }
        }
        // Follows what the value is, not its order, which can change.
        let mark = (field.keys[value as usize] as u64) << 3 | (level as u64 + 1);
        let place = (self.place ^ mark).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        Self {
            keys,
            place: place ^ place >> 32,
        }
    }
}

/// Groups and places photos. The same input always gives the same result.
///
/// `shown` lists the rows to display, ascending. The others keep their slots so
/// that hiding and showing a folder changes nothing. `saved` holds the slots
/// from earlier calls with the same criteria, sorted.
///
/// A photo with a saved slot keeps its position within its group, unless so many others
/// have left the group that it would stay far outside. Groups are sized
/// in steps and start from where they are in `places`, so they move only as far as
/// others need that have grown.
///
/// `spacing` is the distance between photos relative to the usual one. Below 1
/// they are as close as their shapes allow, and still do not overlap at rest.
pub fn layout(
    photos: Photos,
    shown: &[u32],
    criteria: &[Criterion],
    saved: &[Slot],
    places: &Places,
    spacing: f64,
) -> Layout {
    let alone: Run = &|count, run| (0..count).for_each(run);
    layout_with(photos, shown, criteria, saved, places, spacing, alone)
}

/// Runs a function for each number below the first argument, in any order and also at the same
/// time.
pub type Run<'a> = &'a dyn Fn(usize, &(dyn Fn(usize) + Sync));

/// The same with several processors, which `run` divides the groups among.
pub fn layout_with(
    photos: Photos,
    shown: &[u32],
    criteria: &[Criterion],
    saved: &[Slot],
    places: &Places,
    spacing: f64,
    run: Run,
) -> Layout {
    let known = (saved, places, false);
    arrange(photos, shown, criteria, known, spacing, run)
}

/// The same groups in rows and columns. Nothing is remembered for it: photos are in the order
/// in which they were taken.
pub fn grid(
    photos: Photos,
    shown: &[u32],
    criteria: &[Criterion],
    spacing: f64,
    shape: Shape,
) -> Layout {
    let alone: Run = &|count, run| (0..count).for_each(run);
    let nothing = Places::new();
    let mut out = arrange(
        photos,
        shown,
        criteria,
        (&[], &nothing, true),
        spacing,
        alone,
    );
    grid::arrange(&mut out, spacing, shape);
    out
}

fn arrange(
    photos: Photos,
    shown: &[u32],
    criteria: &[Criterion],
    (saved, places, grid): (&[Slot], &Places, bool),
    spacing: f64,
    run: Run,
) -> Layout {
    assert!(criteria.len() <= MAX_LEVELS);
    let count = photos.id.len();
    assert!(
        photos.taken.len() == count && photos.device.len() == count && photos.folder.len() == count
    );
    assert!(photos.width.len() == count && photos.height.len() == count);
    let step = scope("arrange: sort").of(count);
    let mut is_shown = vec![false; count];
    for &row in shown {
        is_shown[row as usize] = true;
    }
    let mut is_copy = vec![false; count];
    for &row in photos.copies {
        is_copy[row as usize] = !is_shown[row as usize];
    }
    // For each level: the field it is about, and how far its members were read.
    let mut fields: Vec<Option<(&Field, usize)>> = criteria
        .iter()
        .map(|criterion| match criterion {
            Criterion::Field(id) => photos.fields.iter().find(|f| f.id == *id).map(|f| (f, 0)),
            _ => None,
        })
        .collect();
    let located: Vec<Option<&[i64]>> = criteria
        .iter()
        .map(|criterion| match criterion {
            Criterion::Location(level) => {
                let known = photos.places.iter().find(|(other, _)| other == level);
                known.map(|(_, keys)| keys.as_slice())
            }
            Criterion::Trip => Some(photos.trips).filter(|keys| !keys.is_empty()),
            _ => None,
        })
        .collect();
    assert!(located.iter().flatten().all(|keys| keys.len() == count));
    // All photos with the number of their group, because there are far fewer groups than photos.
    let mut members: Vec<(u32, Member)> = Vec::with_capacity(count);
    let mut groups: Vec<Keys> = Vec::new();
    let mut numbers: HashMap<Keys, u32> = HashMap::new();
    // Most are in the same one as the photo before.
    let mut last = (None, 0);
    let mut within: Vec<Within> = Vec::new();
    for i in 0..count {
        let mut keys = [0; MAX_LEVELS];
        for ((key, criterion), located) in keys.iter_mut().zip(criteria).zip(&located) {
            *key = match located {
                Some(keys) => keys[i],
                None if *criterion == Criterion::Import => {
                    let import = photos.imports.get(i);
                    Criterion::import_key(import.copied().unwrap_or(0))
                }
                None if *criterion == Criterion::Folder => {
                    photos.directory.get(i).copied().unwrap_or(NO_KEY)
                }
                None => {
                    let taken = match criterion.is_created() {
                        true => photos.created.get(i).copied().unwrap_or(i64::MIN),
                        false => photos.taken[i],
                    };
                    criterion.key(taken, photos.device[i], photos.folder[i])
                }
            };
        }
        if is_copy[i] {
            for (field, read) in fields.iter_mut().flatten() {
                while field.members.get(*read).is_some_and(|m| m.0 == i as u32) {
                    *read += 1;
                }
            }
            continue;
        }
        within.clear();
        within.push(Within { keys, place: 0 });
        for (level, field) in fields.iter_mut().enumerate() {
            let Some((field, read)) = field else { continue };
            let start = *read;
            while field.members.get(*read).is_some_and(|m| m.0 == i as u32) {
                *read += 1;
            }
            let values = &field.members[start..*read];
            // One entry for each combination of values.
            for old in 0..within.len() {
                for &(_, value) in values.iter().skip(1) {
                    if within.len() >= MOST_PLACES {
                        break;
                    }
                    let entry = within[old].with(level, field, value);
                    within.push(entry);
                }
                if let Some(&(_, value)) = values.first() {
                    within[old] = within[old].with(level, field, value);
                }
            }
        }
        for Within { keys, place } in &within {
            if last.0 != Some(*keys) {
                let number = numbers.entry(*keys).or_insert_with(|| {
                    groups.push(*keys);
                    groups.len() as u32 - 1
                });
                last = (Some(*keys), *number);
            }
            let member = Member {
                taken: photos.taken[i],
                id: photos.id[i],
                row: i as u32,
                place: *place,
                shown: is_shown[i],
            };
            members.push((last.1, member));
        }
    }
    let (groups, mut members) = by_group(groups, &members);
    drop(step);

    // Only with fields can a group hold a photo twice.
    let several = fields.iter().any(Option::is_some);
    let mut seen = vec![0; if several { count } else { 0 }];
    let mut out = Layout::default();
    out.photos.reserve(shown.len());
    if !groups.is_empty() {
        let known = Known {
            photos,
            spacing,
            saved,
            places,
            grid,
            keys: criteria
                .iter()
                .map(|criterion| match criterion {
                    Criterion::Field(id) | Criterion::Inner(id, _) => {
                        let field = photos.fields.iter().find(|field| field.id == *id);
                        field.map(|field| field.keys.as_slice())
                    }
                    _ => None,
                })
                .collect(),
            inner: criteria
                .iter()
                .map(|criterion| matches!(criterion, Criterion::Inner(..)))
                .collect(),
        };
        // The photos of each innermost group depend on nothing else.
        let mut leaves = Vec::new();
        find_leaves(&groups, &known, 0, (0, FIRST_NAME), &mut leaves);
        let filled: Vec<OnceLock<Filled>> = leaves.iter().map(|_| OnceLock::new()).collect();
        let mut rest = &mut members[..];
        let parts = groups.iter().map(|(_, count)| {
            let (part, others) = std::mem::take(&mut rest).split_at_mut(*count);
            rest = others;
            Mutex::new(part)
        });
        let parts: Vec<Mutex<&mut [Member]>> = parts.collect();
        run(leaves.len(), &|i| {
            let mut members = parts[i].lock().unwrap_or_else(PoisonError::into_inner);
            members.sort_by_key(|member| (member.taken, member.id));
            let (members, name) = (&**members, leaves[i]);
            let _ = filled[i].set(match grid {
                true => in_order(members),
                false => scatter::fill(members, name, members[0].place, &known),
            });
        });
        let filled = filled.into_iter();
        let filled = filled.map(|one| one.into_inner().unwrap_or_default());
        let filled: Vec<Filled> = filled.collect();
        // The same for those in one group of the level above. Above that are only a few.
        let level = criteria.len().saturating_sub(1);
        let mut start = 0;
        let around = groups.chunk_by(|(a, _), (b, _)| a[..level] == b[..level]);
        let around = around.map(|inner| {
            start += inner.len();
            start - inner.len()..start
        });
        let around: Vec<Range<usize>> = around.collect();
        let settled: Vec<OnceLock<Settled>> = around.iter().map(|_| OnceLock::new()).collect();
        run(around.len(), &|i| {
            let inner = filled[around[i].clone()]
                .iter()
                .zip(&leaves[around[i].clone()]);
            let shown = inner.filter(|(one, _)| !one.photos.is_empty());
            let inner: Vec<(f64, u64)> = shown.map(|(one, name)| (one.radius, *name)).collect();
            let _ = settled[i].set(settle_inside(&inner, &known));
        });
        let settled = settled.into_iter();
        let mut settled = settled.map(|one| one.into_inner().unwrap_or_default());
        let place = (0, 0, NO_PARENT);
        let made = (&mut filled.into_iter() as &mut _, &mut settled as &mut _);
        build(&mut out, &groups, &known, place, made, &mut seen);
    }
    if out.groups.is_empty() || grid {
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

/// Sorts the groups by their keys, and puts the members of each next to each other. Returns how
/// many each group has.
fn by_group(groups: Vec<Keys>, members: &[(u32, Member)]) -> (Vec<(Keys, usize)>, Vec<Member>) {
    let Some((_, any)) = members.first() else {
        return Default::default();
    };
    let mut counts = vec![0; groups.len()];
    members.iter().for_each(|(n, _)| counts[*n as usize] += 1);
    let mut order: Vec<usize> = (0..groups.len()).collect();
    order.sort_unstable_by_key(|n| groups[*n]);
    let mut next = vec![0; groups.len()];
    let mut end = 0;
    for n in &order {
        next[*n] = end;
        end += counts[*n];
    }
    let mut out = vec![*any; members.len()];
    for (n, member) in members {
        let at = &mut next[*n as usize];
        out[*at] = *member;
        *at += 1;
    }
    let groups = order.into_iter().map(|n| (groups[n], counts[n]));
    (groups.collect(), out)
}

/// What is the same for all groups.
struct Known<'a> {
    photos: Photos<'a>,
    spacing: f64,
    saved: &'a [Slot],
    places: &'a Places,
    /// Only the groups are wanted, and not where they are.
    grid: bool,
    /// For each level by a field: the key of each value.
    keys: Vec<Option<&'a [i64]>>,
    /// For each level: whether it is inside of groups by the same field.
    inner: Vec<bool>,
}

/// The photos of one group.
#[derive(Default)]
struct Filled {
    /// Only those that are shown.
    photos: Vec<Placed>,
    new_slots: Vec<Slot>,
    radius: f64,
}

/// Where the groups inside of another one are, and what is around them.
type Settled = (Vec<Circle>, Option<Circle>);

/// Puts groups beside each other, of which the radius and the name are known.
fn settle_inside(inner: &[(f64, u64)], known: &Known) -> Settled {
    let circle = |(radius, _): &(f64, u64)| Circle {
        x: 0.0,
        y: 0.0,
        r: radius * (1.0 + GROUP_MARGIN),
    };
    let mut circles: Vec<Circle> = inner.iter().map(circle).collect();
    if known.grid || circles.is_empty() {
        return (circles, None);
    }
    let _scope = scope("arrange: groups").of(circles.len());
    let old = inner.iter().map(|(_, name)| {
        let [x, y, r] = known.places.get(name)?.map(f64::from);
        let r = r * (1.0 + GROUP_MARGIN);
        Some(Circle { x, y, r })
    });
    let old: Vec<Option<Circle>> = old.collect();
    settle::settle(&mut circles, &old);
    let around = pack::enclose_steadily(&circles);
    (circles, Some(around))
}

/// For the grid, which places them later.
fn in_order(members: &[Member]) -> Filled {
    let shown = members.iter().filter(|member| member.shown);
    let (x, y) = (0.0, 0.0);
    Filled {
        photos: shown.map(|one| Placed { row: one.row, x, y }).collect(),
        ..Filled::default()
    }
}

/// Around the first group.
const FIRST_NAME: u64 = 17;

/// The key and the name of a group at this depth. `around` is the name of the one around it.
fn named(known: &Known, depth: usize, key: i64, around: u64) -> (i64, u64) {
    // Values of fields are numbered in the order they are placed in.
    let values = depth.checked_sub(1).and_then(|level| known.keys[level]);
    let key = match values {
        Some(values) if key != NO_KEY => values[key as usize],
        _ => key,
    };
    let name = (around ^ key as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    (key, name ^ name >> 29)
}

/// The names of the innermost groups, in the order in which [`build`] comes to them.
fn find_leaves(
    groups: &[(Keys, usize)],
    known: &Known,
    depth: usize,
    (key, around): (i64, u64),
    out: &mut Vec<u64>,
) {
    let (_, name) = named(known, depth, key, around);
    if depth == known.keys.len() {
        return out.push(name);
    }
    for inner in groups.chunk_by(|(a, _), (b, _)| a[depth] == b[depth]) {
        find_leaves(inner, known, depth + 1, (inner[0].0[depth], name), out);
    }
}

/// Adds the group around these innermost ones and everything nested in it. Returns its
/// index, or `None` if nothing in it is shown.
fn build(
    out: &mut Layout,
    groups: &[(Keys, usize)],
    known: &Known,
    (depth, key, parent): (usize, i64, u32),
    // Of the innermost groups, and of those right around them.
    (filled, settled): (
        &mut dyn Iterator<Item = Filled>,
        &mut dyn Iterator<Item = Settled>,
    ),
    seen: &mut [u32],
) -> Option<u32> {
    let levels = known.keys.len();
    let around = out
        .groups
        .get(parent as usize)
        .map_or(FIRST_NAME, |g| g.name);
    let (key, name) = named(known, depth, key, around);
    let index = out.groups.len() as u32;
    let first_photo = out.photos.len() as u32;
    out.groups.push(Group {
        parent,
        depth: depth as u8,
        key,
        name,
        x: 0.0,
        y: 0.0,
        radius: 0.0,
        alone: false,
        photos: 0..0,
        count: 0,
        end: 0,
    });
    let radius = if depth == levels {
        let own = filled.next().unwrap_or_default();
        out.photos.extend(own.photos);
        out.new_slots.extend(own.new_slots);
        own.radius
    } else {
        let mut children = Vec::new();
        for inner in groups.chunk_by(|(a, _), (b, _)| a[depth] == b[depth]) {
            let key = inner[0].0[depth];
            let place = (depth + 1, key, index);
            children.extend(build(
                out,
                inner,
                known,
                place,
                (&mut *filled, &mut *settled),
                seen,
            ));
        }
        let (circles, around) = match depth + 1 == levels {
            true => settled.next().unwrap_or_default(),
            false => {
                let inner = children.iter().map(|child| &out.groups[*child as usize]);
                let inner: Vec<_> = inner.map(|group| (group.radius, group.name)).collect();
                settle_inside(&inner, known)
            }
        };
        let alone = known.inner[depth] && groups[0].0[depth] == NO_KEY && children.len() == 1;
        if let (true, [child], [circle]) = (alone, &children[..], &circles[..]) {
            // Nothing is inside of this group. It is as large as its photos need it.
            out.groups[*child as usize].alone = true;
            let end = out.groups.len() as u32;
            let radius = circle.r;
            let last_photo = out.photos.len() as u32;
            let count = out.groups[*child as usize].count;
            let group = &mut out.groups[index as usize];
            (group.radius, group.end, group.count) = (radius, end, count);
            group.photos = first_photo..last_photo;
            return Some(index);
        }
        let around = around.unwrap_or(Circle {
            x: 0.0,
            y: 0.0,
            r: 1.0,
        });
        for (&child, circle) in children.iter().zip(&circles) {
            // As precise as it is saved, so that it is the same after a restart.
            let group = &mut out.groups[child as usize];
            group.x = (circle.x - around.x) as f32 as f64;
            group.y = (circle.y - around.y) as f32 as f64;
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
    let mut count = last_photo - first_photo;
    if !seen.is_empty() && depth < levels {
        // Each group leaves its own mark, so nothing has to be cleared.
        let mark = index + 1;
        count = 0;
        for photo in &out.photos[first_photo as usize..] {
            let seen = &mut seen[photo.row as usize];
            count += (*seen != mark) as u32;
            *seen = mark;
        }
    }
    let group = &mut out.groups[index as usize];
    group.radius = radius;
    group.photos = first_photo..last_photo;
    group.count = count;
    group.end = end;
    Some(index)
}

/// Rounds up in steps of 5%, so that small growth does not resize a group and
/// push its neighbors around.
fn round_up(radius: f64) -> f64 {
    const STEP: f64 = 1.05;
    let rounded = STEP.powf((radius.ln() / STEP.ln()).ceil());
    // Guard against rounding down by a hair in the logarithm.
    rounded.max(radius)
}
