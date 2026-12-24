use crate::DuplicateSet;
use memories_catalog::Snapshot;
use memories_cluster::{layout, Criterion, Layout, Photos};
use memories_core::{PhotoId, ThumbSize};
use memories_thumbdb::Reader;
use std::sync::Arc;

/// What the base layer needs to draw a photo. Uploaded to the GPU as is.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct BasePhoto {
    /// Center, in photo units.
    pub x: f32,
    pub y: f32,
    /// Size. The diagonal is 1.
    pub width: f32,
    pub height: f32,
    /// Position of the 8 px image. See [`crate::TinyLines`].
    pub slot: u32,
    /// Size of the 8 px image: width, then height in the next byte.
    pub tiny_size: u32,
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
    /// Only duplicates are shown, one group per picture.
    pub duplicates: bool,
    /// Changes when the meaning of [`BasePhoto::slot`] does.
    pub epoch: u32,
}

impl Scene {
    pub fn photo_id(&self, index: usize) -> PhotoId {
        self.snapshot.photos.id[self.layout.photos[index].row as usize]
    }

    /// Pixels of the photo at an index into `base`.
    pub fn photo_size(&self, index: usize) -> (u32, u32) {
        let row = self.layout.photos[index].row as usize;
        let photos = &self.snapshot.photos;
        (photos.width[row], photos.height[row])
    }
}

pub(crate) struct Built {
    pub scene: Scene,
    /// Photos whose thumbnails do not exist or are outdated.
    pub missing: Vec<PhotoId>,
}

pub(crate) fn build(
    snapshot: Snapshot,
    criteria: Vec<Criterion>,
    slots: &[(PhotoId, u32)],
    epoch: u32,
    max: ThumbSize,
    reader: &Reader,
    duplicates: Option<&[DuplicateSet]>,
) -> Built {
    let photos = Arc::clone(&snapshot.photos);
    let shown = snapshot.shown();
    let input = Photos {
        id: &photos.id,
        taken: &photos.taken,
        device: &photos.device,
        folder: &photos.folder,
    };
    let layout = match duplicates {
        None => layout(input, &shown, &criteria, slots),
        Some(sets) => duplicate_layout(input, &shown, sets),
    };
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
            None => "All photos".into(),
            Some(level) => label(&snapshot, criteria[level as usize], group.key),
        })
        .collect();
    let base = layout
        .photos
        .iter()
        .map(|placed| {
            let row = placed.row as usize;
            let (w, h) = (photos.width[row].max(1), photos.height[row].max(1));
            let diagonal = (w as f32).hypot(h as f32);
            let (tiny_w, tiny_h) = ThumbSize::MIN.fit(w, h);
            BasePhoto {
                x: placed.x,
                y: placed.y,
                width: w as f32 / diagonal,
                height: h as f32 / diagonal,
                slot: placed.row,
                tiny_size: tiny_w | tiny_h << 8,
            }
        })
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
                !photos.hashed[row]
                    || info.source_key != photos.source_key[row]
                    || (info.max < max && info.width.max(info.height) > info.max.px())
            }
        })
        .map(|row| photos.id[row])
        .collect();
    Built {
        scene: Scene {
            snapshot,
            criteria,
            layout,
            labels,
            base,
            duplicates: duplicates.is_some(),
            epoch,
        },
        missing,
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
