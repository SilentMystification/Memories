//! Searches the whole library for copies of the same picture.

use memories_catalog::{Catalog, Snapshot, NO_DATE};
use memories_codec::{bc1, image::Image};
use memories_core::{PhotoId, ThumbSize};
use memories_duplicates::{candidates, difference, is_same, same_shape, sets, Fingerprint};
use memories_thumbdb::{Reader, Thumb};
use std::collections::HashMap;

/// Photos that show the same picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DuplicateSet {
    pub photos: Vec<PhotoId>,
    /// All files are identical. Otherwise some were resized or converted.
    pub exact: bool,
}

/// Thumbnails read at a time.
const BATCH: usize = 512;

fn unpack(thumb: &Thumb) -> Image {
    bc1::decode(&thumb.bc1, thumb.width, thumb.height)
}

/// Works from stored hashes and thumbnails, so disconnected folders take part.
/// Calls `progress` with the number of photos left. `None` when cancelled.
pub(crate) fn find(
    snapshot: &Snapshot,
    catalog: &Catalog,
    reader: &Reader,
    progress: &dyn Fn(usize),
    cancelled: &dyn Fn() -> bool,
) -> Result<Option<Vec<DuplicateSet>>, memories_catalog::Error> {
    let photos = &snapshot.photos;
    let rows = snapshot.shown();
    let hashes = catalog.hashes()?;
    let hash = |row: u32| {
        let id = photos.id[row as usize];
        let i = hashes.binary_search_by_key(&id, |h| h.0).ok()?;
        Some(hashes[i].1)
    };

    // One photo stands for all its exact copies in the comparison of pixels.
    let mut pairs = Vec::new();
    let mut first = HashMap::new();
    let mut unique = Vec::new();
    for &row in &rows {
        match hash(row).map(|hash| *first.entry(hash).or_insert(row)) {
            Some(same) if same != row => pairs.push((same, row)),
            _ => unique.push(row),
        }
    }

    let small = ThumbSize::new(32).expect("a valid size");
    let mut compared = Vec::with_capacity(unique.len());
    let mut prints = Vec::with_capacity(unique.len());
    for (n, batch) in unique.chunks(BATCH).enumerate() {
        if cancelled() {
            return Ok(None);
        }
        progress(unique.len() - n * BATCH);
        let wanted: Vec<_> = batch
            .iter()
            .map(|&row| (photos.id[row as usize], small))
            .collect();
        for (&row, thumb) in batch.iter().zip(reader.read_many(&wanted)) {
            // Photos without a thumbnail yet are left out.
            if let Ok(Some(thumb)) = thumb {
                compared.push(row);
                prints.push(Fingerprint::new(&unpack(&thumb)));
            }
        }
    }

    let possible: Vec<(u32, u32)> = candidates(&prints)
        .into_iter()
        .map(|(a, b)| (compared[a as usize], compared[b as usize]))
        .filter(|&(a, b)| {
            let (a, b) = (a as usize, b as usize);
            let size = |i: usize| (photos.width[i], photos.height[i]);
            // Copies keep the time or lose it, but do not get another one.
            let (x, y) = (photos.taken[a], photos.taken[b]);
            same_shape(size(a), size(b)) && (x == y || x == NO_DATE || y == NO_DATE)
        })
        .collect();
    let mut alike = Vec::new();
    let large = ThumbSize::new(256).expect("a valid size");
    for batch in possible.chunks(BATCH / 2) {
        if cancelled() {
            return Ok(None);
        }
        let wanted: Vec<_> = batch
            .iter()
            .flat_map(|&(a, b)| [a, b])
            .map(|row| (photos.id[row as usize], large))
            .collect();
        let thumbs = reader.read_many(&wanted);
        for (pair, thumbs) in batch.iter().zip(thumbs.chunks(2)) {
            if let [Ok(Some(a)), Ok(Some(b))] = thumbs {
                let difference = difference(&unpack(a), &unpack(b));
                if is_same(difference) {
                    alike.push((difference.0, *pair));
                }
            }
        }
    }
    alike.sort_by(|a, b| a.0.total_cmp(&b.0));
    pairs.extend(alike.into_iter().map(|(_, pair)| pair));
    let taken: Vec<Option<i64>> = photos
        .taken
        .iter()
        .map(|&t| (t != NO_DATE).then_some(t))
        .collect();
    let found = sets(&taken, pairs).into_iter().map(|set| {
        let known = hash(set[0]);
        DuplicateSet {
            exact: known.is_some() && set.iter().all(|&row| hash(row) == known),
            photos: set.iter().map(|&row| photos.id[row as usize]).collect(),
        }
    });
    Ok(Some(found.collect()))
}
