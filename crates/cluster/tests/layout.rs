use memories_cluster::{
    layout, layout_name, Criterion, Field, Layout, Photos, Places, Slot, DRIFT, NO_KEY,
};
use memories_core::{FolderId, PhotoId};
use memories_testkit::catalog::synthetic_catalog;
use std::collections::{HashMap, HashSet};
use std::time::Instant;

use Criterion::{Day, Device, Month, Year};

struct Library {
    id: Vec<PhotoId>,
    taken: Vec<i64>,
    device: Vec<u32>,
    folder: Vec<FolderId>,
    fields: Vec<Field>,
}

impl Library {
    fn new(count: usize) -> Self {
        let photos = synthetic_catalog(count, 6, 3);
        Self {
            id: photos.iter().map(|p| PhotoId(p.id + 1)).collect(),
            taken: photos.iter().map(|p| p.taken).collect(),
            device: photos.iter().map(|p| p.device.into()).collect(),
            folder: vec![FolderId(1); count],
            fields: Vec::new(),
        }
    }

    fn layout(&self, count: usize, criteria: &[Criterion], saved: &[Slot]) -> Layout {
        let shown: Vec<u32> = (0..count as u32).collect();
        layout(self.photos(count), &shown, criteria, saved, &Places::new())
    }

    fn photos(&self, count: usize) -> Photos<'_> {
        Photos {
            id: &self.id[..count],
            taken: &self.taken[..count],
            device: &self.device[..count],
            folder: &self.folder[..count],
            fields: &self.fields,
        }
    }
}

/// Photos have a diagonal of 1, and each can drift. Less the precision far out.
const APART: f32 = 1.0 + 2.0 * DRIFT as f32 - 2e-3;

/// Checks nesting and that nothing overlaps, using a grid to find neighbors.
fn check(layout: &Layout, count: usize) {
    assert_eq!(layout.photos.len(), count);
    let rows: HashSet<u32> = layout.photos.iter().map(|p| p.row).collect();
    assert_eq!(rows.len(), count, "each photo appears once");
    check_places(layout);
}

fn check_places(layout: &Layout) {
    let mut grid: HashMap<(i32, i32), Vec<(f32, f32)>> = HashMap::new();
    for p in &layout.photos {
        let cell = ((p.x / 1.2).floor() as i32, (p.y / 1.2).floor() as i32);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for &(x, y) in grid.get(&(cell.0 + dx, cell.1 + dy)).into_iter().flatten() {
                    let distance = (p.x - x).hypot(p.y - y);
                    assert!(distance >= APART, "photos {distance} apart");
                }
            }
        }
        grid.entry(cell).or_default().push((p.x, p.y));
    }

    for (i, group) in layout.groups.iter().enumerate() {
        let i = i as u32;
        if layout.is_leaf(i) {
            for p in &layout.photos[group.photos.start as usize..group.photos.end as usize] {
                let distance = (p.x as f64 - group.x).hypot(p.y as f64 - group.y);
                assert!(distance + 0.5 + DRIFT <= group.radius + 1e-3);
            }
            continue;
        }
        let children: Vec<_> = layout.children(i).collect();
        let mut start = group.photos.start;
        for (n, &c) in children.iter().enumerate() {
            let child = &layout.groups[c as usize];
            assert_eq!((child.parent, child.depth), (i, group.depth + 1));
            assert_eq!(child.photos.start, start);
            start = child.photos.end;
            let distance = (child.x - group.x).hypot(child.y - group.y);
            assert!(distance + child.radius <= group.radius * 1.000_001);
            for &other in &children[..n] {
                let other = &layout.groups[other as usize];
                let gap = (child.x - other.x).hypot(child.y - other.y);
                assert!(gap >= child.radius + other.radius, "groups overlap");
            }
        }
        assert_eq!(start, group.photos.end);
    }
}

#[test]
fn nothing_overlaps_for_any_criteria() {
    let library = Library::new(20_000);
    let lists: [&[Criterion]; 6] = [
        &[],
        &[Day],
        &[Device, Day],
        &[Day, Device],
        &[Device, Year, Month, Day],
        &[Criterion::Folder],
    ];
    for criteria in lists {
        let result = library.layout(20_000, criteria, &[]);
        check(&result, 20_000);
        assert_eq!(result, library.layout(20_000, criteria, &[]));
    }
}

#[test]
fn groups_hold_the_right_photos() {
    let library = Library::new(5_000);
    let result = library.layout(5_000, &[Device, Day], &[]);
    for (i, group) in result.groups.iter().enumerate() {
        if !result.is_leaf(i as u32) {
            continue;
        }
        let device = result.groups[group.parent as usize].key;
        for p in &result.photos[group.photos.start as usize..group.photos.end as usize] {
            assert_eq!(library.device[p.row as usize] as i64, device);
            assert_eq!(library.taken[p.row as usize].div_euclid(86_400), group.key);
        }
    }
}

/// Positions within the group, which is what a saved slot fixes.
fn offsets(library: &Library, layout: &Layout) -> HashMap<PhotoId, (f64, f64)> {
    let mut out = HashMap::new();
    for (i, g) in layout.groups.iter().enumerate() {
        if layout.is_leaf(i as u32) {
            for p in &layout.photos[g.photos.start as usize..g.photos.end as usize] {
                let id = library.id[p.row as usize];
                out.insert(id, (p.x as f64 - g.x, p.y as f64 - g.y));
            }
        }
    }
    out
}

fn assert_kept(old: &HashMap<PhotoId, (f64, f64)>, new: &HashMap<PhotoId, (f64, f64)>) {
    for (id, (x, y)) in new {
        if let Some((old_x, old_y)) = old.get(id) {
            assert!((x - old_x).hypot(y - old_y) < 1e-3, "{id:?} moved");
        }
    }
}

#[test]
fn adding_and_hiding_photos_moves_no_saved_slot() {
    let mut library = Library::new(12_000);
    // New photos land among old ones in time, not only at the end.
    for i in 10_000..12_000 {
        library.taken[i] = library.taken[i - 9_000];
        library.device[i] = library.device[i - 9_000];
    }
    let criteria = [Device, Day];
    let old = library.layout(10_000, &criteria, &[]);
    let mut saved = old.new_slots.clone();
    assert_eq!(saved.len(), 10_000);
    saved.sort_unstable();
    let new = library.layout(12_000, &criteria, &saved);
    check(&new, 12_000);
    assert_eq!(new.new_slots.len(), 2_000);
    let old_offsets = offsets(&library, &old);
    assert_kept(&old_offsets, &offsets(&library, &new));

    // Hidden photos keep their slots, which new ones must not take.
    saved.extend(new.new_slots);
    saved.sort_unstable();
    let some: Vec<u32> = (0..12_000).filter(|i| i % 3 != 0).collect();
    let hidden = layout(
        library.photos(12_000),
        &some,
        &criteria,
        &saved,
        &Places::new(),
    );
    check(&hidden, 8_000);
    assert!(hidden.new_slots.is_empty());
    assert_kept(&old_offsets, &offsets(&library, &hidden));
}

/// How far photos moved, sorted, relative to the size of the library.
fn movement(old: &Layout, new: &Layout) -> Vec<f64> {
    let before: HashMap<u32, (f32, f32)> = old.photos.iter().map(|p| (p.row, (p.x, p.y))).collect();
    let moved = new.photos.iter().filter_map(|p| {
        let (x, y) = before.get(&p.row)?;
        Some((p.x - x).hypot(p.y - y) as f64 / old.groups[0].radius)
    });
    let mut moved: Vec<f64> = moved.collect();
    moved.sort_by(f64::total_cmp);
    moved
}

/// The user finds photos again by where they are, whatever is added. Without the
/// saved places, half of them would move by more than 50%.
#[test]
fn everything_stays_about_where_it_is() {
    const COUNT: usize = 30_000;
    const NEW: usize = 600;
    let mut library = Library::new(COUNT);
    // The last ones are from days all over the years, many of them new ones.
    for i in COUNT - NEW..COUNT {
        let day = library.taken[i * 7 % (COUNT - NEW)] + (i as i64 % 5) * 86_400;
        library.taken[i] = day;
    }
    let shown: Vec<u32> = (0..COUNT as u32).collect();
    for criteria in [&[Day][..], &[Year, Day], &[Device, Year, Day]] {
        let mut saved = Vec::new();
        let mut places = Places::new();
        let mut last: Option<Layout> = None;
        let first = COUNT - NEW;
        // Several times, as over some weeks.
        for count in [first, first, first + 200, first + 400, COUNT] {
            let photos = library.photos(count);
            let new = layout(photos, &shown[..count], criteria, &saved, &places);
            check(&new, count);
            saved.extend(&new.new_slots);
            saved.sort_unstable();
            places.extend(new.places());
            if let Some(last) = &last {
                let moved = movement(last, &new);
                let share = |part: f64| moved[((moved.len() - 1) as f64 * part) as usize];
                println!(
                    "{}: half moved less than {:.2}%, 9 of 10 less than {:.2}%, all {:.1}%",
                    layout_name(criteria),
                    share(0.5) * 100.0,
                    share(0.9) * 100.0,
                    share(1.0) * 100.0
                );
                if last.photos.len() == count {
                    assert!(share(1.0) < 1e-5, "nothing was added");
                }
                assert!(share(0.5) < 0.08 && share(0.9) < 0.2, "not recognizable");
            }
            last = Some(new);
        }
    }
}

#[test]
fn colliding_and_extreme_slots_are_repaired() {
    let library = Library::new(100);
    let saved: Vec<_> = library
        .id
        .iter()
        .map(|&photo| Slot {
            photo,
            place: 0,
            slot: 5,
        })
        .collect();
    let result = library.layout(100, &[], &saved);
    check(&result, 100);
    assert_eq!(result.new_slots.len(), 99);
}

#[test]
fn unknown_values_form_their_own_group() {
    let mut library = Library::new(10);
    library.taken[3] = i64::MIN;
    library.device[4] = u32::MAX;
    let days = library.layout(10, &[Day], &[]);
    assert_eq!(days.groups.last().unwrap().key, NO_KEY);
    let devices = library.layout(10, &[Device], &[]);
    assert_eq!(devices.groups.last().unwrap().key, NO_KEY);
}

#[test]
fn an_empty_library_has_no_groups() {
    let library = Library::new(5);
    assert!(library.layout(0, &[Day], &[]).groups.is_empty());
    let hidden = layout(library.photos(5), &[], &[Day], &[], &Places::new());
    assert!(hidden.groups.is_empty() && hidden.photos.is_empty());
    assert_eq!(layout_name(&[Device, Day]), "device/day");
}

/// Two fields: photos have up to three values in the first, one in the second.
fn with_fields(library: &mut Library) {
    let count = library.id.len() as u32;
    let mut tags = Vec::new();
    for row in 0..count {
        let mut values = vec![row % 5, row % 7 % 5, row % 11 % 5];
        values.truncate(row as usize % 4);
        values.sort_unstable();
        values.dedup();
        tags.extend(values.into_iter().map(|value| (row, value)));
    }
    let stars = (0..count).filter(|row| row % 3 > 0);
    library.fields = vec![
        Field {
            id: 1,
            keys: vec![50, 10, 40, 20, 30],
            members: tags,
        },
        Field {
            id: 2,
            keys: vec![7, 8, 9],
            members: stars.map(|row| (row, row % 3)).collect(),
        },
    ];
}

#[test]
fn fields_group_like_everything_else() {
    use Criterion::Field as By;
    const COUNT: usize = 6_000;
    let mut library = Library::new(COUNT);
    with_fields(&mut library);
    let [tags, stars] = [&library.fields[0], &library.fields[1]];
    for criteria in [
        &[By(1)][..],
        &[Year, By(1)],
        &[By(1), Year, By(2)],
        &[By(2), By(1), Device, Day],
    ] {
        let result = library.layout(COUNT, criteria, &[]);
        let level = |by| criteria.iter().position(|c| *c == by);
        // Where a photo has to be: once for each of its values.
        let several = |row: u32| tags.members.iter().filter(|m| m.0 == row).count().max(1);
        let expected: usize = (0..COUNT as u32).map(several).sum();
        assert_eq!(result.photos.len(), expected);
        check_places(&result);
        for (i, group) in result.groups.iter().enumerate() {
            let rows = &result.photos[group.photos.start as usize..group.photos.end as usize];
            let different: HashSet<u32> = rows.iter().map(|p| p.row).collect();
            assert_eq!(different.len(), group.count as usize);
            for (field, by) in [(tags, By(1)), (stars, By(2))] {
                if level(by) != Some((group.depth as usize).wrapping_sub(1)) {
                    continue;
                }
                let value = field.keys.iter().position(|key| *key == group.key);
                for photo in rows {
                    let has = |v: usize| field.members.binary_search(&(photo.row, v as u32));
                    match value {
                        Some(value) => assert!(has(value).is_ok()),
                        None => {
                            assert_eq!(group.key, NO_KEY);
                            assert!((0..field.keys.len()).all(|v| has(v).is_err()));
                        }
                    }
                }
            }
            assert!(i == 0 || group.parent < i as u32);
        }
    }
    // Groups are placed in the order of the values, not of their keys.
    let result = library.layout(COUNT, &[By(1)], &[]);
    let keys: Vec<i64> = result.groups[1..].iter().map(|g| g.key).collect();
    assert_eq!(keys, [50, 10, 40, 20, 30, NO_KEY]);
}

#[test]
fn photos_stay_in_place_when_they_get_more_values() {
    use Criterion::Field as By;
    let mut library = Library::new(3_000);
    with_fields(&mut library);
    let old = library.layout(3_000, &[By(1)], &[]);
    let mut saved = old.new_slots.clone();
    saved.sort_unstable();
    let again = library.layout(3_000, &[By(1)], &saved);
    assert_eq!((&again.photos, again.new_slots.len()), (&old.photos, 0));
    // A new value, which is even placed before the others, for some photos.
    let field = &mut library.fields[0];
    field.keys.insert(0, 60);
    field.members.iter_mut().for_each(|m| m.1 += 1);
    field.members.extend((0..100).map(|row| (row * 7, 0)));
    field.members.sort_unstable();
    let new = library.layout(3_000, &[By(1)], &saved);
    assert_eq!(new.new_slots.len(), 100);
    let place = |layout: &Layout| -> HashMap<(i64, u32), (f64, f64)> {
        let mut out = HashMap::new();
        for g in &layout.groups[1..] {
            for p in &layout.photos[g.photos.start as usize..g.photos.end as usize] {
                out.insert((g.key, p.row), (p.x as f64 - g.x, p.y as f64 - g.y));
            }
        }
        out
    };
    let (old, new) = (place(&old), place(&new));
    for (at, (x, y)) in &new {
        // The first values of some photos took them out of the group without.
        if let Some((old_x, old_y)) = old.get(at) {
            assert!((x - old_x).hypot(y - old_y) < 1e-3, "{at:?} moved");
        }
    }
}

/// Run with: cargo test --release -p memories-cluster -- --ignored --nocapture
#[test]
#[ignore = "measurement"]
fn measure_a_million_photos() {
    const COUNT: usize = 1_000_000;
    let library = Library::new(COUNT);
    let mut library = library;
    with_fields(&mut library);
    let lists: [&[Criterion]; 7] = [
        &[],
        &[Day],
        &[Device, Day],
        &[Day, Device],
        &[Year, Month, Day],
        &[Criterion::Field(1)],
        &[Criterion::Field(2), Year, Criterion::Field(1)],
    ];
    for criteria in lists {
        let start = Instant::now();
        let first = library.layout(COUNT, criteria, &[]);
        let fresh = start.elapsed();
        let mut saved = first.new_slots.clone();
        saved.sort_unstable();
        let start = Instant::now();
        let places = first.places().collect();
        let shown: Vec<u32> = (0..COUNT as u32).collect();
        let again = layout(library.photos(COUNT), &shown, criteria, &saved, &places);
        println!(
            "{:15} first {fresh:?}, with saved slots {:?}, {} groups, radius {:.0}",
            layout_name(criteria),
            start.elapsed(),
            again.groups.len(),
            again.groups[0].radius
        );
        let places =
            |layout: &Layout| -> Vec<_> { layout.photos.iter().map(|p| (p.x, p.y)).collect() };
        let mut pairs = places(&first).into_iter().zip(places(&again));
        assert!(pairs.all(|(a, b)| (a.0 - b.0).hypot(a.1 - b.1) < 0.1));
    }
    check(&library.layout(COUNT, &[Device, Day], &[]), COUNT);
}
