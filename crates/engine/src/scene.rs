use crate::{DuplicateSet, ViewId};
use memories_catalog::{Columns, Condition, Folder, Snapshot, NO_DATE, NO_DEVICE};
use memories_cluster::{layout, Criterion, Layout, Photos};
use memories_core::{FolderId, PhotoId, ThumbSize};
use memories_thumbdb::Reader;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// What the base layer needs to draw a photo. Uploaded to the GPU as is.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct BasePhoto {
    /// Center relative to that of its group, in photo units.
    pub x: f32,
    pub y: f32,
    /// Size. The diagonal is 1.
    pub width: f32,
    pub height: f32,
    /// Position of the 8 px image. See [`crate::TinyLines`].
    pub slot: u32,
    /// Size of the 8 px image: width, then height in the next byte.
    pub tiny_size: u32,
    /// Index of the group that directly holds the photo.
    pub group: u32,
    pub padding: u32,
}

/// Why the user does not see the best that the library had of a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The file shown is damaged, and there is no better one.
    Damaged,
    /// Shown instead of a damaged file.
    OtherDamaged,
    /// Shown instead of a larger file that is gone.
    LargerMissing,
    /// The best file is on a drive that is not connected. Opening the photo
    /// shows another one.
    NotConnected,
}

/// Everything there is to draw. Never changes once published.
#[derive(Debug, Default)]
pub struct Scene {
    pub snapshot: Snapshot,
    pub criteria: Vec<Criterion>,
    pub layout: Layout,
    /// Name of each group in `layout`.
    pub labels: Vec<String>,
    /// Same order as `layout.photos`.
    pub base: Vec<BasePhoto>,
    /// Same order as `layout.photos`: how many files show the same picture. Only
    /// the best of them is shown.
    pub copies: Vec<u32>,
    /// All files of the pictures that have several, by the photo shown.
    pub versions: HashMap<PhotoId, Vec<PhotoId>>,
    pub troubles: HashMap<PhotoId, Trouble>,
    /// Only duplicates are shown, one group per picture.
    pub duplicates: bool,
    /// Changes when the meaning of [`BasePhoto::slot`] does.
    pub epoch: u32,
}

impl Scene {
    pub fn photo_id(&self, index: usize) -> PhotoId {
        self.snapshot.photos.id[self.layout.photos[index].row as usize]
    }

    /// All files that show the same picture as a photo, the best one first.
    pub fn copies_of(&self, index: usize) -> Vec<PhotoId> {
        let photo = self.photo_id(index);
        self.versions.get(&photo).cloned().unwrap_or(vec![photo])
    }

    /// The copies of a photo are identical files, not converted ones.
    pub fn is_identical(&self, index: usize) -> bool {
        let photos = &self.snapshot.photos;
        let content = |photo: PhotoId| Some(photos.content[photos.position(photo)?]);
        let copies = self.copies_of(index);
        let first = content(copies[0]);
        copies.iter().all(|photo| content(*photo) == first)
    }

    /// Pixels of the photo at an index into `base`.
    pub fn photo_size(&self, index: usize) -> (u32, u32) {
        let row = self.layout.photos[index].row as usize;
        let photos = &self.snapshot.photos;
        (photos.width[row], photos.height[row])
    }
}

/// A choice of photos for a window of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    /// Label of the outermost group.
    pub title: String,
    pub photos: Vec<PhotoId>,
    pub criteria: Vec<Criterion>,
}

pub(crate) struct Built {
    pub scene: Scene,
    pub views: Vec<(ViewId, Arc<Scene>)>,
    /// Photos whose thumbnails do not exist or are outdated.
    pub missing: Vec<PhotoId>,
    /// Files to look at for damage, because there are others to choose from or
    /// because they were damaged before.
    pub unchecked: Vec<PhotoId>,
}

/// What to build.
#[derive(Clone)]
pub(crate) struct Request {
    pub snapshot: Snapshot,
    pub criteria: Vec<Criterion>,
    pub epoch: u32,
    pub max: ThumbSize,
    /// Shows only these.
    pub duplicates: Option<Arc<Vec<DuplicateSet>>>,
    pub views: Vec<(ViewId, Arc<View>)>,
}

pub(crate) fn build(request: Request, slots: &[(PhotoId, u32)], reader: &Reader) -> Built {
    let Request {
        snapshot,
        criteria,
        epoch,
        max,
        duplicates,
        views,
    } = request;
    let duplicates = duplicates.as_deref().map(Vec::as_slice);
    let shown = snapshot.shown();
    let (once, versions) = without_copies(&snapshot, &shown);
    let snapshot = with_borrowed_facts(snapshot, &versions);
    let photos = Arc::clone(&snapshot.photos);
    let input = Photos {
        id: &photos.id,
        taken: &photos.taken,
        device: &photos.device,
        folder: &photos.folder,
    };
    let layout = match duplicates {
        None => layout(input, &once, &criteria, slots),
        Some(sets) => duplicate_layout(input, &shown, sets),
    };
    let all = duplicates.is_some();
    let views = views
        .iter()
        .map(|(id, view)| (*id, Arc::new(view_scene(&snapshot, &shown, view, epoch))))
        .collect();
    let offline: Vec<_> = snapshot.folders.iter().filter(|f| f.offline).collect();
    let missing = shown
        .iter()
        .map(|&row| row as usize)
        .filter(|&row| !offline.iter().any(|f| f.id == photos.folder[row]))
        .filter(|&row| match reader.info(photos.id[row]) {
            None => true,
            Some(info) => {
                // Making thumbnails is also what hashes a photo.
                photos.content[row] == 0
                    || info.source_key != photos.source_key[row]
                    || (info.max < max && info.width.max(info.height) > info.max.px())
            }
        })
        .map(|row| photos.id[row])
        .collect();
    let unchecked = unchecked(&photos, &shown, &versions)
        .filter(|&row| !offline.iter().any(|f| f.id == photos.folder[row]))
        .map(|row| photos.id[row])
        .collect();
    let mut scene = assemble(snapshot, criteria, layout, duplicates, "All photos", epoch);
    if !all {
        scene.add_troubles(&versions);
        scene = scene.with_versions(versions);
    }
    Built {
        scene,
        views,
        missing,
        unchecked,
    }
}

fn unchecked<'a>(
    photos: &'a Columns,
    shown: &'a [u32],
    versions: &'a HashMap<u32, Vec<u32>>,
) -> impl Iterator<Item = usize> + 'a {
    let content = |row: u32| photos.content[row as usize];
    // Identical files are equally good, so there is nothing to choose.
    let sets = versions
        .values()
        .filter(move |rows| rows.iter().any(|&row| content(row) != content(rows[0])));
    let new = sets
        .flatten()
        .filter(|&&row| photos.condition[row as usize] == Condition::Unknown);
    // A file can be repaired without looking any different from outside.
    let bad = shown
        .iter()
        .filter(|&&row| photos.condition[row as usize].is_bad());
    new.chain(bad).map(|&row| row as usize)
}

/// Places only the photos of a view. Their positions are not saved.
fn view_scene(snapshot: &Snapshot, shown: &[u32], view: &View, epoch: u32) -> Scene {
    let photos = &snapshot.photos;
    let mut rows: Vec<u32> = view
        .photos
        .iter()
        .filter_map(|photo| photos.position(*photo))
        .map(|row| row as u32)
        .filter(|row| shown.binary_search(row).is_ok())
        .collect();
    rows.sort_unstable();
    rows.dedup();
    fn pick<T: Copy>(column: &[T], rows: &[u32]) -> Vec<T> {
        rows.iter().map(|&row| column[row as usize]).collect()
    }
    let (id, taken) = (pick(&photos.id, &rows), pick(&photos.taken, &rows));
    let (device, folder) = (pick(&photos.device, &rows), pick(&photos.folder, &rows));
    let input = Photos {
        id: &id,
        taken: &taken,
        device: &device,
        folder: &folder,
    };
    let all: Vec<u32> = (0..rows.len() as u32).collect();
    let mut layout = layout(input, &all, &view.criteria, &[]);
    layout.new_slots.clear();
    for placed in &mut layout.photos {
        placed.row = rows[placed.row as usize];
    }
    let criteria = view.criteria.clone();
    assemble(snapshot.clone(), criteria, layout, None, &view.title, epoch)
}

/// Leaves one photo of each picture that has several files, and gives all rows
/// of those pictures by the one that is left, the best first.
///
/// Damaged files come last, and those that cannot be read at all after them.
/// Otherwise the best has the most pixels. Of equally large ones, one with a date is
/// better, then one in a connected folder, then the larger file, because it was
/// compressed less, and then the oldest in the catalog.
fn without_copies(snapshot: &Snapshot, shown: &[u32]) -> (Vec<u32>, HashMap<u32, Vec<u32>>) {
    let photos = &snapshot.photos;
    // Identical files belong together before any search. If one of them is part
    // of a set already, the others are as well.
    let mut of_content: HashMap<u128, u64> = HashMap::new();
    for &row in shown {
        let (content, picture) = (photos.content[row as usize], photos.picture[row as usize]);
        if content != 0 && picture != 0 {
            of_content.insert(content, picture);
        }
    }
    let key = |row: u32| {
        let (content, picture) = (photos.content[row as usize], photos.picture[row as usize]);
        let picture = Some(picture).filter(|picture| *picture != 0);
        // Photo IDs are far below the values of hashes, so the two do not mix.
        match picture.or_else(|| of_content.get(&content).copied()) {
            Some(picture) => picture.into(),
            None => content,
        }
    };
    let offline: Vec<_> = snapshot.folders.iter().filter(|f| f.offline).collect();
    let mut known: Vec<(u128, u32)> = shown
        .iter()
        .map(|&row| (key(row), row))
        .filter(|(key, _)| *key != 0)
        .collect();
    known.sort_unstable();
    let mut versions = HashMap::new();
    let mut hidden = HashSet::new();
    for same in known
        .chunk_by(|a, b| a.0 == b.0)
        .filter(|same| same.len() > 1)
    {
        let mut rows: Vec<u32> = same.iter().map(|(_, row)| *row).collect();
        rows.sort_by_key(|&row| {
            let i = row as usize;
            let pixels = photos.width[i] as u64 * photos.height[i] as u64;
            (
                photos.condition[i].max(Condition::Good),
                Reverse(pixels),
                photos.taken[i] == NO_DATE,
                offline.iter().any(|f| f.id == photos.folder[i]),
                Reverse(photos.file_size[i]),
                row,
            )
        });
        hidden.extend(rows[1..].iter().copied());
        versions.insert(rows[0], rows);
    }
    let once = shown.iter().filter(|row| !hidden.contains(row));
    (once.copied().collect(), versions)
}

/// The best version of a picture may have lost its date or camera. A copy that
/// still has them tells where the picture belongs.
fn with_borrowed_facts(mut snapshot: Snapshot, versions: &HashMap<u32, Vec<u32>>) -> Snapshot {
    let photos = Arc::clone(&snapshot.photos);
    for (&best, rows) in versions {
        let best = best as usize;
        let rows = || rows.iter().map(|&row| row as usize);
        if photos.taken[best] == NO_DATE {
            let known = rows().map(|row| photos.taken[row]).find(|t| *t != NO_DATE);
            if let Some(taken) = known {
                Arc::make_mut(&mut snapshot.photos).taken[best] = taken;
            }
        }
        if photos.device[best] == NO_DEVICE {
            let known = rows()
                .map(|row| photos.device[row])
                .find(|d| *d != NO_DEVICE);
            if let Some(device) = known {
                Arc::make_mut(&mut snapshot.photos).device[best] = device;
            }
        }
    }
    snapshot
}

impl Scene {
    /// Finds photos that take the place of a better one. `versions` is by row.
    fn add_troubles(&mut self, versions: &HashMap<u32, Vec<u32>>) {
        let photos = &self.snapshot.photos;
        let pixels = |row: usize| photos.width[row] as u64 * photos.height[row] as u64;
        let folders = |wanted: &dyn Fn(&Folder) -> bool| -> HashSet<FolderId> {
            let folders = self.snapshot.folders.iter();
            folders.filter(|f| wanted(f)).map(|f| f.id).collect()
        };
        let enabled = folders(&|f| f.enabled);
        let offline = folders(&|f| f.offline);
        // Largest missing file of each picture.
        let mut gone: HashMap<u64, u64> = HashMap::new();
        for row in (0..photos.len()).filter(|&row| photos.missing[row]) {
            if photos.picture[row] != 0 && enabled.contains(&photos.folder[row]) {
                let largest = gone.entry(photos.picture[row]).or_default();
                *largest = pixels(row).max(*largest);
            }
        }
        for placed in &self.layout.photos {
            let row = placed.row as usize;
            if photos.condition[row].is_bad() {
                continue;
            }
            let others = versions.get(&placed.row).map_or(&[][..], |rows| &rows[1..]);
            let others = || others.iter().map(|&row| row as usize);
            let bad = |other: usize| photos.condition[other].is_bad();
            let connected = |other: usize| !offline.contains(&photos.folder[other]);
            let larger_gone = || {
                gone.get(&photos.picture[row])
                    .is_some_and(|&n| n > pixels(row))
            };
            let trouble = if others().any(|other| bad(other) && pixels(other) >= pixels(row)) {
                Trouble::OtherDamaged
            } else if larger_gone() {
                Trouble::LargerMissing
            } else if !connected(row) && others().any(|other| connected(other) && !bad(other)) {
                Trouble::NotConnected
            } else {
                continue;
            };
            self.troubles.insert(photos.id[row], trouble);
        }
    }

    fn with_versions(mut self, versions: HashMap<u32, Vec<u32>>) -> Self {
        for (copies, placed) in self.copies.iter_mut().zip(&self.layout.photos) {
            *copies = versions
                .get(&placed.row)
                .map_or(1, |rows| rows.len() as u32);
        }
        let id = |row: u32| self.snapshot.photos.id[row as usize];
        self.versions = versions
            .into_iter()
            .map(|(best, rows)| (id(best), rows.into_iter().map(id).collect()))
            .collect();
        self
    }
}

fn assemble(
    snapshot: Snapshot,
    criteria: Vec<Criterion>,
    layout: Layout,
    duplicates: Option<&[DuplicateSet]>,
    title: &str,
    epoch: u32,
) -> Scene {
    let photos = Arc::clone(&snapshot.photos);
    let labels = layout
        .groups
        .iter()
        .map(|group| match group.depth.checked_sub(1) {
            None if duplicates.is_some() => "Duplicates".into(),
            Some(_) if duplicates.is_some() => {
                let exact = duplicates.is_some_and(|sets| sets[group.key as usize].exact);
                let kind = if exact { "Identical" } else { "Converted" };
                kind.into()
            }
            None => title.into(),
            Some(level) => label(&snapshot, criteria[level as usize], group.key),
        })
        .collect();
    let leaves = (0..layout.groups.len()).filter(|&i| layout.is_leaf(i as u32));
    let base = leaves
        .flat_map(|i| {
            let photos = layout.groups[i].photos.clone();
            photos.map(move |photo| (i, photo as usize))
        })
        .map(|(i, photo)| {
            let (group, placed) = (&layout.groups[i], &layout.photos[photo]);
            let row = placed.row as usize;
            let (w, h) = (photos.width[row].max(1), photos.height[row].max(1));
            let diagonal = (w as f32).hypot(h as f32);
            let (tiny_w, tiny_h) = ThumbSize::MIN.fit(w, h);
            BasePhoto {
                x: (placed.x as f64 - group.x) as f32,
                y: (placed.y as f64 - group.y) as f32,
                width: w as f32 / diagonal,
                height: h as f32 / diagonal,
                slot: placed.row,
                tiny_size: tiny_w | tiny_h << 8,
                group: i as u32,
                padding: 0,
            }
        })
        .collect();

    let rows = layout.photos.iter().map(|placed| placed.row as usize);
    let damaged = rows.filter(|&row| photos.condition[row].is_bad());
    let troubles = damaged.map(|row| (photos.id[row], Trouble::Damaged));
    Scene {
        troubles: troubles.collect(),
        copies: vec![1; layout.photos.len()],
        versions: HashMap::new(),
        snapshot,
        criteria,
        layout,
        labels,
        base,
        duplicates: duplicates.is_some(),
        epoch,
    }
}

/// One group per set. Positions are not saved, because sets come and go.
fn duplicate_layout(photos: Photos, shown: &[u32], sets: &[DuplicateSet]) -> Layout {
    let mut set_of = vec![u32::MAX; photos.id.len()];
    for (i, set) in sets.iter().enumerate() {
        for photo in &set.photos {
            if let Ok(row) = photos.id.binary_search(photo) {
                set_of[row] = i as u32;
            }
        }
    }
    // Hidden folders can leave a single one, which is no duplicate then.
    let mut counts = vec![0u32; sets.len() + 1];
    let count_at = |row: u32| (set_of[row as usize] as usize).min(sets.len());
    shown.iter().for_each(|&row| counts[count_at(row)] += 1);
    let rows: Vec<u32> = shown
        .iter()
        .copied()
        .filter(|&row| count_at(row) < sets.len() && counts[count_at(row)] > 1)
        .collect();
    // Grouping by device does what is needed, with sets in place of devices.
    let photos = Photos {
        device: &set_of,
        ..photos
    };
    let mut layout = layout(photos, &rows, &[Criterion::Device], &[]);
    layout.new_slots.clear();
    layout
}

fn label(snapshot: &Snapshot, criterion: Criterion, key: i64) -> String {
    let name = match criterion {
        Criterion::Device => snapshot.device_name(key as u32).map(str::to_owned),
        Criterion::Folder => snapshot
            .folders
            .iter()
            .find(|folder| folder.id.0 as i64 == key)
            .map(|folder| match folder.path.file_name() {
                Some(name) => name.to_string_lossy().into_owned(),
                None => folder.path.display().to_string(),
            }),
        _ => criterion.date_label(key),
    };
    name.unwrap_or_else(|| {
        match criterion {
            Criterion::Device => "Unknown device",
            Criterion::Folder => "Unknown folder",
            _ => "Unknown date",
        }
        .into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_testkit::Rng;

    fn library(count: usize) -> Snapshot {
        let mut rng = Rng(2);
        let photos = Columns {
            id: (1..=count as u64).map(PhotoId).collect(),
            folder: vec![FolderId(1); count],
            taken: vec![5; count],
            device: vec![1; count],
            width: vec![6000; count],
            height: vec![4000; count],
            source_key: vec![0; count],
            content: (0..count)
                .map(|_| (rng.next_u64() as u128) << 64 | 1)
                .collect(),
            file_size: vec![1000; count],
            fingerprint: vec![0; count],
            picture: vec![0; count],
            condition: vec![Condition::Unknown; count],
            missing: vec![false; count],
        };
        Snapshot {
            photos: Arc::new(photos),
            ..Default::default()
        }
    }

    #[test]
    fn chooses_the_best_version() {
        let mut snapshot = library(7);
        let photos = Arc::make_mut(&mut snapshot.photos);
        photos.picture = vec![1, 1, 1, 0, 0, 1, 0];
        photos.width = vec![3000, 6000, 6000, 100, 100, 6000, 100];
        photos.taken[1] = NO_DATE;
        photos.file_size[5] = 2000;
        // Row 6 is identical to row 0, but came after the last search.
        photos.content[6] = photos.content[0];
        let (once, versions) = without_copies(&snapshot, &[0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(once, [3, 4, 5]);
        // Largest file of the dated ones, then the undated one, then smaller ones.
        assert_eq!(versions[&5], [5, 2, 1, 0, 6]);
        // Damaged files are the last choice, but better than unreadable ones.
        let mut worse = snapshot.clone();
        let photos = Arc::make_mut(&mut worse.photos);
        photos.condition[5] = Condition::Unreadable;
        photos.condition[2] = Condition::Damaged;
        photos.condition[1] = Condition::Good;
        let (_, versions) = without_copies(&worse, &[0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(versions[&1], [1, 0, 6, 2, 5]);
        // Hidden ones do not count.
        let (once, versions) = without_copies(&snapshot, &[0, 3]);
        assert_eq!((once, versions.len()), (vec![0, 3], 0));
    }

    /// Run with: cargo test --release -p memories-engine -- --ignored --nocapture
    #[test]
    #[ignore = "measurement"]
    fn measure_a_million_photos() {
        let mut snapshot = library(1_000_000);
        let photos = Arc::make_mut(&mut snapshot.photos);
        for (i, picture) in photos.picture[..100_000].iter_mut().enumerate() {
            *picture = (i as u64 / 2) * 2 + 1;
        }
        let shown: Vec<u32> = (0..1_000_000).collect();
        let start = std::time::Instant::now();
        let (once, versions) = without_copies(&snapshot, &shown);
        println!("choosing versions: {:?}", start.elapsed());
        assert_eq!((once.len(), versions.len()), (950_000, 50_000));
    }
}
