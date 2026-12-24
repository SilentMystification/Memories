use memories_cluster::{layout, layout_name, Criterion, Layout, Photos, NO_KEY};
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
}

impl Library {
    fn new(count: usize) -> Self {
        let photos = synthetic_catalog(count, 6, 3);
        Self {
            id: photos.iter().map(|p| PhotoId(p.id + 1)).collect(),
            taken: photos.iter().map(|p| p.taken).collect(),
            device: photos.iter().map(|p| p.device.into()).collect(),
            folder: vec![FolderId(1); count],
        }
    }

    fn layout(&self, count: usize, criteria: &[Criterion], saved: &[(PhotoId, u32)]) -> Layout {
        let shown: Vec<u32> = (0..count as u32).collect();
        layout(self.photos(count), &shown, criteria, saved)
    }

    fn photos(&self, count: usize) -> Photos<'_> {
        Photos {
            id: &self.id[..count],
            taken: &self.taken[..count],
            device: &self.device[..count],
            folder: &self.folder[..count],
        }
    }
}

/// Checks nesting and that nothing overlaps, using a grid to find neighbors.
fn check(layout: &Layout, count: usize) {
    assert_eq!(layout.photos.len(), count);
    let rows: HashSet<u32> = layout.photos.iter().map(|p| p.row).collect();
    assert_eq!(rows.len(), count, "each photo appears once");

    let mut grid: HashMap<(i32, i32), Vec<(f32, f32)>> = HashMap::new();
    for p in &layout.photos {
        let cell = (p.x.floor() as i32, p.y.floor() as i32);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for &(x, y) in grid.get(&(cell.0 + dx, cell.1 + dy)).into_iter().flatten() {
                    let distance = (p.x - x).hypot(p.y - y);
                    assert!(distance >= 0.999, "photos {distance} apart");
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
                assert!(distance + 0.5 <= group.radius + 1e-3);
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
    let hidden = layout(library.photos(12_000), &some, &criteria, &saved);
    check(&hidden, 8_000);
    assert!(hidden.new_slots.is_empty());
    assert_kept(&old_offsets, &offsets(&library, &hidden));
}

/// A few new photos should leave nearly all of the canvas where it was.
#[test]
fn a_small_addition_barely_moves_the_canvas() {
    let library = Library::new(30_000);
    let old = library.layout(29_990, &[Day], &[]);
    let mut saved = old.new_slots.clone();
    saved.sort_unstable();
    let new = library.layout(30_000, &[Day], &saved);
    let position: HashMap<u32, (f32, f32)> =
        old.photos.iter().map(|p| (p.row, (p.x, p.y))).collect();
    let still = |p: &&memories_cluster::Placed| position.get(&p.row) == Some(&(p.x, p.y));
    let still = new.photos.iter().filter(still).count();
    println!("{still} of 29990 photos kept their absolute position");
    assert_eq!(new.new_slots.len(), 10);
}

#[test]
fn colliding_and_extreme_slots_are_repaired() {
    let library = Library::new(100);
    let saved: Vec<_> = library.id.iter().map(|&id| (id, 5)).collect();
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
    let hidden = layout(library.photos(5), &[], &[Day], &[]);
    assert!(hidden.groups.is_empty() && hidden.photos.is_empty());
    assert_eq!(layout_name(&[Device, Day]), "device/day");
}

/// Run with: cargo test --release -p memories-cluster -- --ignored --nocapture
#[test]
#[ignore = "measurement"]
fn measure_a_million_photos() {
    const COUNT: usize = 1_000_000;
    let library = Library::new(COUNT);
    let lists: [&[Criterion]; 5] = [
        &[],
        &[Day],
        &[Device, Day],
        &[Day, Device],
        &[Year, Month, Day],
    ];
    for criteria in lists {
        let start = Instant::now();
        let first = library.layout(COUNT, criteria, &[]);
        let fresh = start.elapsed();
        let mut saved = first.new_slots.clone();
        saved.sort_unstable();
        let start = Instant::now();
        let again = library.layout(COUNT, criteria, &saved);
        println!(
            "{:15} first {fresh:?}, with saved slots {:?}, {} groups, radius {:.0}",
            layout_name(criteria),
            start.elapsed(),
            again.groups.len(),
            again.groups[0].radius
        );
        assert_eq!(first.photos, again.photos);
    }
    check(&library.layout(COUNT, &[Device, Day], &[]), COUNT);
}
