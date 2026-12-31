use memories_cluster::{
    grid, layout, layout_name, liveliness, most_tilt, seed, Criterion, Field, Layout, Photos,
    Places, Shape, Slot, DRIFT, NO_KEY, TILT,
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

fn photos_in_first_row(layout: &Layout) -> Vec<f32> {
    let first = layout.photos[0].y;
    let row = layout.photos.iter().take_while(|photo| photo.y == first);
    row.map(|photo| photo.x).collect()
}

/// Groups are below each other in a grid, whatever their number and size, and all of it is
/// about as wide as high.
#[test]
fn a_grid_has_rows_and_columns_and_a_name_above_each_group() {
    let library = Library::new(6000);
    let shown: Vec<u32> = (0..6000).collect();
    let photos = || library.photos(6000);
    let shape = Shape {
        columns: 7,
        name: 0.05,
        calendar: None,
    };
    for criteria in [&[][..], &[Year], &[Day], &[Year, Month, Device]] {
        let made = grid(photos(), &shown, criteria, 1.0, shape);
        let cloud = library.layout(6000, criteria, &[]);
        // The same groups with the same photos.
        let groups = |layout: &Layout| -> Vec<_> {
            let all = layout.groups.iter();
            all.map(|g| (g.name, g.parent, g.photos.clone(), g.count))
                .collect()
        };
        assert_eq!(groups(&made), groups(&cloud), "{criteria:?}");
        assert!(made.is_grid() && !cloud.is_grid() && made.new_slots.is_empty());

        let wide = made.blocks[0].half[0];
        assert!(made.blocks.iter().all(|block| block.half[0] == wide));
        let row = photos_in_first_row(&made);
        assert!(row.len() == 7 && ((row[6] - row[0]) as f64) < 2.0 * wide - 0.9);
        let mut cells = HashSet::new();
        let mut blocks: Vec<[f64; 4]> = Vec::new();
        for (i, (group, block)) in made.groups.iter().zip(&made.blocks).enumerate() {
            let [w, h] = block.half;
            let [left, below, name] = block.name;
            // Inside of the one around it.
            if let Some(around) = made.groups.get(group.parent as usize) {
                let [aw, ah] = made.blocks[group.parent as usize].half;
                assert!((group.x - around.x).abs() + w <= aw + 1e-6);
                assert!((group.y - around.y).abs() + h <= ah + 1e-6);
                let place = (left + w).abs() < 1e-6 && below > -h;
                assert!(
                    group.alone || name > 0.3 && place,
                    "{:?} in {:?}",
                    block,
                    criteria
                );
            }
            if !made.is_leaf(i as u32) {
                continue;
            }
            blocks.push([group.x - w, group.y - h, group.x + w, group.y + h]);
            let own = &made.photos[group.photos.start as usize..group.photos.end as usize];
            let taken = |p: &memories_cluster::Placed| library.taken[p.row as usize];
            assert!(own.is_sorted_by_key(taken), "the oldest first");
            for photo in own {
                let (x, y) = (photo.x as f64 - group.x, photo.y as f64 - group.y);
                assert!(made.is_inside(i, [x, y]));
                assert!(name == 0.0 || y - 0.46 > below - 1e-2, "below the name");
                let cell = [photo.x, photo.y].map(|v| (v * 20.0).round() as i64);
                assert!(cells.insert(cell), "two at one place");
            }
        }
        // One below the other.
        for two in blocks.windows(2) {
            assert!((two[0][3] - two[1][1]) < 1e-6, "{two:?}");
        }
    }
    let nothing = grid(photos(), &[], &[Year], 1.0, shape);
    assert!(nothing.photos.is_empty());
}

/// For somebody who measures: `cargo test --release -p memories-cluster -- --ignored grid`.
#[test]
#[ignore = "a measurement"]
fn measure_a_grid_of_a_million() {
    let library = Library::new(1_000_000);
    let shown: Vec<u32> = (0..1_000_000).collect();
    for criteria in [&[Year][..], &[Year, Day]] {
        let start = Instant::now();
        let made = grid(
            library.photos(1_000_000),
            &shown,
            criteria,
            1.0,
            Shape::default(),
        );
        eprintln!(
            "{criteria:?}: {:?}, {:?}",
            start.elapsed(),
            made.blocks[0].half
        );
    }
}

/// Every photo is in the cell of its date, and cells are beside and below each other.
#[test]
fn a_calendar_has_a_cell_for_each_date() {
    use memories_cluster::{Calendar, CellKind, Period};
    let mut library = Library::new(3000);
    library.taken[7] = i64::MIN;
    let shown: Vec<u32> = (0..3000).collect();
    for period in Period::ALL {
        for (across, names) in [(period.across(false), true), (period.across(true), false)] {
            let calendar = Calendar {
                period,
                across,
                names,
            };
            let shape = Shape {
                columns: across * 3,
                name: 0.05,
                calendar: Some(calendar),
            };
            let criteria = [&period.criteria()[..], &[Device]].concat();
            let made = grid(library.photos(3000), &shown, &criteria, 1.0, shape);
            let wide = made.blocks[0].half[0];
            assert_eq!(made.photos.len(), 3000);
            // Photos are in all groups around them.
            for (i, group) in made.groups.iter().enumerate() {
                for photo in &made.photos[group.photos.start as usize..group.photos.end as usize] {
                    let away = [photo.x as f64 - group.x, photo.y as f64 - group.y];
                    assert!(made.is_inside(i, away), "{period:?}: {away:?}");
                }
                // Names are at the top of their own group.
                let ([left, below, high], block) = (made.blocks[i].name, &made.blocks[i]);
                if high > 0.0 {
                    let top = below - high;
                    assert!((left + block.half[0]).abs() < 1e-6);
                    assert!((top + block.half[1]).abs() < 1e-6, "{period:?} {group:?}");
                } else {
                    let own_name = names && group.depth > 2 || group.depth == 1;
                    let undated = made.photos[group.photos.start as usize].row == 7;
                    assert!(!own_name || undated, "{period:?} {group:?}");
                }
            }
            let mut dated = 0;
            for (i, cell) in made.cells.iter().enumerate() {
                assert!(cell.center[0].abs() + cell.half[0] <= wide + 1e-6);
                if let Some(next) = made.cells.get(i + 1) {
                    let below = cell.center[1] + cell.half[1];
                    let beside = cell.center[0] + cell.half[0] < next.center[0] - next.half[0];
                    let same_row = (cell.center[1] - next.center[1]).abs() < 1e-6;
                    let above = below <= next.center[1] - next.half[1] + 1e-6;
                    assert!(same_row && beside || above, "{cell:?} {next:?}");
                }
                let Some(group) = cell.group else { continue };
                assert_eq!(cell.kind, CellKind::Date);
                let group = &made.groups[group as usize];
                assert_eq!((group.key, group.depth), (cell.key, 2));
                assert!((group.x - cell.center[0]).abs() < 1e-6);
                dated += group.count;
            }
            assert_eq!(dated, 2999);
        }
    }
    // June 2024 begins on a Saturday.
    let mut one = Library::new(1);
    one.taken[0] = 19_877 * 86_400;
    let shape = Shape {
        calendar: Some(Calendar::new(Period::Month)),
        ..Shape::default()
    };
    let criteria = Period::Month.criteria();
    let june = grid(one.photos(1), &[0], &criteria, 1.0, shape).cells;
    let (names, days) = june.split_at(7);
    assert!(names.iter().all(|cell| cell.kind == CellKind::Weekday));
    assert_eq!(days.len(), 30);
    assert_eq!(days[0].center[0], names[5].center[0]);
    assert_eq!(days[2].center[0], names[0].center[0]);
    assert!(days[2].group.is_some() && days[2].key == 19_877);
    let nothing = grid(one.photos(1), &[], &criteria, 1.0, shape);
    assert!(nothing.photos.is_empty() && nothing.cells.is_empty());
}
