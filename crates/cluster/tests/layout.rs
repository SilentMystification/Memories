use memories_cluster::{
    layout, layout_name, liveliness, most_tilt, seed, Criterion, Field, Layout, Photos, Places,
    Slot, DRIFT, NO_KEY, TILT,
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
    width: Vec<u32>,
    height: Vec<u32>,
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
            // Lying, standing, square and very wide ones.
            width: (0..count).map(|i| [6, 6, 2, 1, 6, 5][i % 6]).collect(),
            height: (0..count).map(|i| [4, 4, 3, 1, 4, 1][i % 6]).collect(),
            fields: Vec::new(),
        }
    }

    fn layout(&self, count: usize, criteria: &[Criterion], saved: &[Slot]) -> Layout {
        self.spaced(count, criteria, saved, 1.0)
    }

    fn spaced(&self, count: usize, criteria: &[Criterion], saved: &[Slot], spacing: f64) -> Layout {
        let shown: Vec<u32> = (0..count as u32).collect();
        let photos = self.photos(count);
        layout(photos, &shown, criteria, saved, &Places::new(), spacing)
    }

    fn photos(&self, count: usize) -> Photos<'_> {
        Photos {
            id: &self.id[..count],
            taken: &self.taken[..count],
            device: &self.device[..count],
            folder: &self.folder[..count],
            places: &[],
            trips: &[],
            imports: &[],
            created: &[],
            directory: &[],
            width: &self.width[..count],
            height: &self.height[..count],
            fields: &self.fields,
            copies: &[],
        }
    }
}

/// Checks nesting and that nothing overlaps, using a grid to find neighbors.
fn check(library: &Library, layout: &Layout, count: usize) {
    assert_eq!(layout.photos.len(), count);
    let rows: HashSet<u32> = layout.photos.iter().map(|p| p.row).collect();
    assert_eq!(rows.len(), count, "each photo appears once");
    check_places(layout);
    check_shapes(library, layout, 1.0);
}

fn check_places(layout: &Layout) {
    for (i, group) in layout.groups.iter().enumerate() {
        let i = i as u32;
        if layout.is_leaf(i) {
            for p in &layout.photos[group.photos.start as usize..group.photos.end as usize] {
                let distance = (p.x as f64 - group.x).hypot(p.y as f64 - group.y);
                assert!(distance + 0.35 <= group.radius + 1e-3);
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
        check(&library, &result, 20_000);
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

type Place = (f64, f64);

/// How far each photo of a group has moved among the others. As a whole they can
/// shift, to stay in the middle.
fn moved_among(pairs: &[(Place, Place)]) -> Vec<f64> {
    let middle = |part: fn((f64, f64)) -> f64| {
        let shifts = pairs.iter().map(|(old, new)| part(*new) - part(*old));
        let mut shifts: Vec<f64> = shifts.collect();
        shifts.sort_by(f64::total_cmp);
        shifts.get(shifts.len() / 2).copied().unwrap_or(0.0)
    };
    let (x, y) = (middle(|p| p.0), middle(|p| p.1));
    let moved = |((old_x, old_y), (new_x, new_y)): &(Place, Place)| {
        (new_x - old_x - x).hypot(new_y - old_y - y)
    };
    pairs.iter().map(moved).collect()
}

fn assert_kept(library: &Library, old: &Layout, new: &Layout) {
    let old = offsets(library, old);
    let now = offsets(library, new);
    for (i, group) in new.groups.iter().enumerate() {
        if new.is_leaf(i as u32) {
            let photos = &new.photos[group.photos.start as usize..group.photos.end as usize];
            let ids = photos.iter().map(|p| library.id[p.row as usize]);
            let pairs: Vec<_> = ids
                .filter_map(|id| Some((*old.get(&id)?, now[&id])))
                .collect();
            let moved = moved_among(&pairs);
            assert!(moved.iter().all(|by| *by < 1e-3), "{moved:?}");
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
    check(&library, &new, 12_000);
    assert_eq!(new.new_slots.len(), 2_000);
    assert_kept(&library, &old, &new);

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
        1.0,
    );
    check(&library, &hidden, 8_000);
    assert!(hidden.new_slots.is_empty());
    assert_kept(&library, &old, &hidden);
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
            let new = layout(photos, &shown[..count], criteria, &saved, &places, 1.0);
            check(&library, &new, count);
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
fn copies_leave_no_gaps() {
    let library = Library::new(2_000);
    let old = library.layout(2_000, &[], &[]);
    let mut saved = old.new_slots.clone();
    saved.sort_unstable();
    // As after an import of a folder and its backup.
    let (some, copies): (Vec<u32>, Vec<u32>) = (0..2_000).partition(|i| i % 5 < 2);
    let arrange = |saved: &[Slot]| {
        let photos = Photos {
            copies: &copies,
            ..library.photos(2_000)
        };
        layout(photos, &some, &[], saved, &Places::new(), 1.0)
    };
    let new = arrange(&saved);
    check(&library, &new, 800);
    let fresh = arrange(&[]);
    assert!(new.groups[0].radius <= fresh.groups[0].radius * 1.06);
    assert!(new.groups[0].radius < old.groups[0].radius * 0.7);
    // Only the outermost have moved, into the gaps.
    let slot = |photo| saved.iter().find(|s| s.photo == photo).unwrap().slot;
    let outside = some
        .iter()
        .filter(|&&i| slot(library.id[i as usize]) >= 800);
    assert_eq!(new.new_slots.len(), outside.count());
    // And nothing moves the next time.
    let moved: HashSet<PhotoId> = new.new_slots.iter().map(|s| s.photo).collect();
    saved.retain(|s| !moved.contains(&s.photo));
    saved.extend(&new.new_slots);
    saved.sort_unstable();
    assert!(arrange(&saved).new_slots.is_empty());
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
    check(&library, &result, 100);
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
    let hidden = layout(library.photos(5), &[], &[Day], &[], &Places::new(), 1.0);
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
            paths: Vec::new(),
            keys: vec![50, 10, 40, 20, 30],
            members: tags,
        },
        Field {
            id: 2,
            paths: Vec::new(),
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
    // The first values of some photos took them out of the group without. Those
    // beside them can use the room, and nothing else moves.
    let mut groups: HashMap<i64, Vec<_>> = HashMap::new();
    for (at, p) in &new {
        if let Some(before) = old.get(at) {
            groups.entry(at.0).or_default().push((*before, *p));
        }
    }
    let moved: Vec<f64> = groups
        .values()
        .flat_map(|pairs| moved_among(pairs))
        .collect();
    let few = moved.iter().filter(|by| **by > 1e-3).count();
    println!("{few} of {} moved", moved.len());
    assert!(few * 10 < moved.len());
    assert!(moved.iter().all(|by| *by < 2.0));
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
        let again = layout(
            library.photos(COUNT),
            &shown,
            criteria,
            &saved,
            &places,
            1.0,
        );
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
    check(&library, &library.layout(COUNT, &[Device, Day], &[]), COUNT);
}

/// Photos cannot cover each other, wherever they drift, upright and tilted.
fn check_shapes(library: &Library, layout: &Layout, spacing: f64) {
    let lively = liveliness(spacing);
    let size = |row: u32| {
        let row = row as usize;
        let (w, h) = (library.width[row] as f64, library.height[row] as f64);
        let (w, h) = (w / w.hypot(h), h / w.hypot(h));
        let lean = TILT * lively * most_tilt(seed(library.id[row]));
        let turned = |a: f64, b: f64| a.max(a * lean.cos() + b * lean.sin());
        [turned(w, h) as f32, turned(h, w) as f32]
    };
    let between = (2.0 * DRIFT * lively) as f32;
    let cell = |v: f32| (v / 1.4).floor() as i32;
    type Cell = Vec<([f32; 2], [f32; 2])>;
    let mut grid: HashMap<(i32, i32), Cell> = HashMap::new();
    for p in &layout.photos {
        let (at, [w, h]) = ((cell(p.x), cell(p.y)), size(p.row));
        for (dx, dy) in (-1..=1).flat_map(|x| (-1..=1).map(move |y| (x, y))) {
            for &([x, y], [ow, oh]) in grid.get(&(at.0 + dx, at.1 + dy)).into_iter().flatten() {
                let gap_x = (p.x - x).abs() - (w + ow) / 2.0;
                let gap_y = (p.y - y).abs() - (h + oh) / 2.0;
                assert!(gap_x.max(gap_y) > between, "gaps of {gap_x} and {gap_y}");
            }
        }
        grid.entry(at).or_default().push(([p.x, p.y], [w, h]));
    }
}

#[test]
fn photos_come_closer_without_overlapping_and_stay_about_where_they_are() {
    const COUNT: usize = 20_000;
    let library = Library::new(COUNT);
    for criteria in [&[][..], &[Day], &[Device, Day]] {
        let usual = library.layout(COUNT, criteria, &[]);
        let mut last = f64::MAX;
        for spacing in [1.2, 0.9, 0.8, 0.7, 0.65] {
            let start = Instant::now();
            let result = library.spaced(COUNT, criteria, &[], spacing);
            let took = start.elapsed();
            check_places(&result);
            check_shapes(&library, &result, spacing);
            let radius = result.groups[0].radius;
            // Groups grow in steps, so two settings can come out alike.
            assert!(radius <= last * 1.01, "{radius} at {spacing}");
            last = radius;
            let share = radius / usual.groups[0].radius;
            let (old, new) = (offsets(&library, &usual), offsets(&library, &result));
            let mut away: Vec<f64> = Vec::new();
            for (i, group) in result.groups.iter().enumerate() {
                if result.is_leaf(i as u32) {
                    let photos = group.photos.start as usize..group.photos.end as usize;
                    let ids = result.photos[photos].iter();
                    let ids = ids.map(|p| library.id[p.row as usize]);
                    let closer = |(x, y): (f64, f64)| (x * spacing, y * spacing);
                    let pairs: Vec<_> = ids.map(|id| (closer(old[&id]), new[&id])).collect();
                    away.extend(moved_among(&pairs));
                }
            }
            away.sort_by(f64::total_cmp);
            let [half, most, all] = [COUNT / 2, COUNT * 99 / 100, COUNT - 1].map(|i| away[i]);
            println!(
                "{} {spacing}: radius {share:.2}, away {half:.2} {most:.2} {all:.2}, {took:?}",
                layout_name(criteria)
            );
            // In photos. The user finds them by where they are. The closest setting
            // leaves hardly any room, so more of them have to give way.
            let limits = if spacing < 0.7 {
                [0.7, 1.9]
            } else {
                [0.5, 1.5]
            };
            assert!(half < limits[0] && most < limits[1] && all < 5.0);
            // Adding photos moves none of those that are there.
            let some = library.spaced(COUNT / 2, criteria, &[], spacing);
            let mut saved = some.new_slots.clone();
            saved.sort_unstable();
            let more = library.spaced(COUNT, criteria, &saved, spacing);
            assert_kept(&library, &some, &more);
        }
        assert!(last < 0.8 * usual.groups[0].radius, "much closer");
    }
}

/// Run with: cargo test --release -p memories-cluster -- --ignored --nocapture
#[test]
#[ignore = "measurement"]
fn measure_a_million_photos_close_together() {
    const COUNT: usize = 1_000_000;
    let library = Library::new(COUNT);
    for criteria in [&[][..], &[Year, Day]] {
        for spacing in [1.0, 0.8, 0.7, 0.65] {
            let start = Instant::now();
            library.spaced(COUNT, criteria, &[], spacing);
            let took = start.elapsed();
            println!("{} at {spacing}: {took:?}", layout_name(criteria));
        }
    }
}

/// Several processors at once, in whatever order, make the same picture.
#[test]
fn the_order_of_the_work_changes_nothing() {
    let library = Library::new(3000);
    let criteria = [Criterion::Year, Criterion::Day];
    let photos = || library.photos(3000);
    let shown: Vec<u32> = (0..3000).collect();
    let places = Default::default();
    let backwards: memories_cluster::Run = &|count, run| {
        std::thread::scope(|threads| {
            for part in 0..3 {
                threads.spawn(move || {
                    let own = (0..count).rev().filter(|i| i % 3 == part);
                    own.for_each(run);
                });
            }
        });
    };
    let one = memories_cluster::layout(photos(), &shown, &criteria, &[], &places, 1.0);
    let other =
        memories_cluster::layout_with(photos(), &shown, &criteria, &[], &places, 1.0, backwards);
    assert!(one.groups.len() > 10 && one == other);
}
