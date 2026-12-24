use crate::{DuplicateSet, ViewId};
use memories_catalog::Snapshot;
use memories_cluster::{layout, Criterion, Layout, Photos};
use memories_core::{PhotoId, ThumbSize};
use memories_thumbdb::Reader;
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
    /// Same order as `layout.photos`: how many identical files there are of each.
    /// Only one of them is shown.
    pub copies: Vec<u32>,
    /// Only duplicates are shown, one group per picture.
    pub duplicates: bool,
    /// Changes when the meaning of [`BasePhoto::slot`] does.
    pub epoch: u32,
}

impl Scene {
    pub fn photo_id(&self, index: usize) -> PhotoId {
        self.snapshot.photos.id[self.layout.photos[index].row as usize]
    }

    /// All files identical to that of a photo, including itself.
    pub fn copies_of(&self, index: usize) -> Vec<PhotoId> {
        let photos = &self.snapshot.photos;
        let own = self.layout.photos[index].row as usize;
        let content = photos.content[own];
        if content == 0 {
            return vec![photos.id[own]];
        }
        let same = (0..photos.len()).filter(|&row| photos.content[row] == content);
        same.map(|row| photos.id[row]).collect()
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
    let photos = Arc::clone(&snapshot.photos);
    let shown = snapshot.shown();
    let input = Photos {
        id: &photos.id,
        taken: &photos.taken,
        device: &photos.device,
        folder: &photos.folder,
    };
    let (once, copies) = without_copies(&snapshot, &shown);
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
    Built {
        scene: assemble(snapshot, criteria, layout, duplicates, "All photos", epoch)
            .with_copies(if all { HashMap::new() } else { copies }),
        views,
        missing,
    }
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

/// Leaves one of each set of identical files: the oldest in the catalog, if
/// possible in a folder that is connected. Also gives the number of files for
/// each row that has several.
fn without_copies(snapshot: &Snapshot, shown: &[u32]) -> (Vec<u32>, HashMap<u32, u32>) {
    let photos = &snapshot.photos;
    let offline: Vec<_> = snapshot.folders.iter().filter(|f| f.offline).collect();
    let is_offline = |row: u32| {
        let folder = photos.folder[row as usize];
        offline.iter().any(|f| f.id == folder)
    };
    let mut known: Vec<(u128, bool, u32)> = shown
        .iter()
        .map(|&row| (photos.content[row as usize], is_offline(row), row))
        .filter(|(content, ..)| *content != 0)
        .collect();
    known.sort_unstable();
    let mut counts = HashMap::new();
    let mut hidden = HashSet::new();
    for same in known.chunk_by(|a, b| a.0 == b.0) {
        if same.len() > 1 {
            counts.insert(same[0].2, same.len() as u32);
            hidden.extend(same[1..].iter().map(|(.., row)| *row));
        }
    }
    let once = shown.iter().filter(|row| !hidden.contains(row));
    (once.copied().collect(), counts)
}

impl Scene {
    fn with_copies(mut self, counts: HashMap<u32, u32>) -> Self {
        for (copies, placed) in self.copies.iter_mut().zip(&self.layout.photos) {
            *copies = counts.get(&placed.row).copied().unwrap_or(1);
        }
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

    Scene {
        copies: vec![1; layout.photos.len()],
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
    let rows: Vec<u32> = shown
        .iter()
        .copied()
        .filter(|&row| set_of[row as usize] != u32::MAX)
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
