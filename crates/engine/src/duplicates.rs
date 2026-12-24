//! Searches the whole library for copies of the same picture.

use memories_catalog::{Snapshot, NO_DATE};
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
/// Result of a search.
pub(crate) struct Found {
    pub sets: Vec<DuplicateSet>,
    /// Fingerprints that were not known before.
    pub prints: Vec<(PhotoId, u128)>,
}

/// The fingerprint of a photo from its thumbnails, which are ordered like
/// `sizes`.
pub(crate) fn fingerprint(sizes: &[(u32, u32)], levels: &[Vec<u8>]) -> u128 {
    let known = sizes.iter().zip(levels);
    // The one of 32 pixels, or the largest there is.
    let Some((&(w, h), bc1)) = known.take_while(|((w, h), _)| *w.max(h) <= 32).last() else {
        return 0;
    };
    Fingerprint::new(&bc1::decode(bc1, w, h)).0
}

pub(crate) fn find(
    snapshot: &Snapshot,
    reader: &Reader,
    progress: &dyn Fn(usize),
    cancelled: &dyn Fn() -> bool,
) -> Option<Found> {
    let photos = &snapshot.photos;
    // Also in hidden folders, so that showing them needs no new search.
    let rows = (0..photos.len() as u32).filter(|&row| !photos.missing[row as usize]);
    let hash = |row: u32| Some(photos.content[row as usize]).filter(|hash| *hash != 0);

    // One photo stands for all its exact copies in the comparison of pixels.
    let mut pairs = Vec::new();
    let mut first = HashMap::new();
    let mut unique = Vec::new();
    for row in rows {
        match hash(row).map(|hash| *first.entry(hash).or_insert(row)) {
            Some(same) if same != row => pairs.push((same, row)),
            _ => unique.push(row),
        }
    }

    let small = ThumbSize::new(32).expect("a valid size");
    let known = |row: &u32| photos.fingerprint[*row as usize] != 0;
    let (mut compared, unknown): (Vec<u32>, Vec<u32>) = unique.into_iter().partition(known);
    let print = |row: &u32| Fingerprint(photos.fingerprint[*row as usize]);
    let mut prints: Vec<Fingerprint> = compared.iter().map(print).collect();
    let mut new = Vec::new();
    for (n, batch) in unknown.chunks(BATCH).enumerate() {
        if cancelled() {
            return None;
        }
        progress(unknown.len() - n * BATCH);
        let wanted: Vec<_> = batch
            .iter()
            .map(|&row| (photos.id[row as usize], small))
            .collect();
        for (&row, thumb) in batch.iter().zip(reader.read_many(&wanted)) {
            // Photos without a thumbnail yet are left out.
            if let Ok(Some(thumb)) = thumb {
                let print = Fingerprint::new(&unpack(&thumb));
                compared.push(row);
                prints.push(print);
                new.push((photos.id[row as usize], print.0));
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
            return None;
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
    Some(Found {
        sets: found.collect(),
        prints: new,
    })
}
