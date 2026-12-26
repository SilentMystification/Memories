//! Searches the whole library for copies of the same picture.

use memories_catalog::{Columns, Condition, Snapshot, NO_DATE, NO_DEVICE};
use memories_codec::{bc1, image::Image};
use memories_core::{PhotoId, ThumbSize};
use memories_duplicates::{
    candidates, difference, is_same, is_same_but_for_a_spot, same_shape, sets, Fingerprint,
};
use memories_thumbdb::{Reader, Thumb};
use std::collections::HashMap;

/// Photos that show the same picture, at least two of them for the same: see
/// [`Columns::duplicates`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DuplicateSet {
    pub photos: Vec<PhotoId>,
    /// All files are identical. Otherwise some were resized or converted.
    pub exact: bool,
}

impl DuplicateSet {
    /// Without files that are missing. `None` if there are no copies then.
    pub fn present(mut self, photos: &Columns) -> Option<Self> {
        let row = |photo: &PhotoId| photos.position(*photo);
        self.photos
            .retain(|photo| row(photo).is_some_and(|row| !photos.missing[row]));
        let rows = self
            .photos
            .iter()
            .filter_map(|photo| photos.position(*photo));
        (photos.duplicates(rows) > 1).then_some(self)
    }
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
    /// Look like others but for a spot. If that is damage, they are copies.
    pub suspects: Vec<PhotoId>,
}

/// Two shots of the same second, by what is known about their files. Their pictures can be more
/// alike than those of a photo and its compressed copy, so looking at them does not help. A
/// copy has another size or type, the name of the original, or needs clearly less space. One
/// that was damaged has exactly as many bytes, which two shots practically never have.
fn are_two_shots(photos: &Columns, a: usize, b: usize) -> bool {
    let camera = photos.device[a] != NO_DEVICE && photos.device[a] == photos.device[b];
    let time = photos.taken[a] != NO_DATE && photos.taken[a] == photos.taken[b];
    let form = photos.whole(a) == photos.whole(b) && photos.kinds[a] == photos.kinds[b];
    let sizes = [a, b].map(|row| photos.file_size[row]);
    let (small, large) = (sizes[0].min(sizes[1]), sizes[0].max(sizes[1]));
    let alike = small != large && small.saturating_mul(13) >= large.saturating_mul(10);
    camera && time && form && alike && photos.name[a] != photos.name[b]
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

/// `plain` makes the thumbnail of 256 pixels of a photo without what the user changed.
pub(crate) fn find(
    snapshot: &Snapshot,
    reader: &Reader,
    plain: &dyn Fn(PhotoId) -> Option<Image>,
    progress: &dyn Fn(usize),
    cancelled: &dyn Fn() -> bool,
) -> Option<Found> {
    let photos = &snapshot.photos;
    // Also in hidden folders, so that showing them needs no new search, and
    // missing files, so that it stays known what the others are copies of.
    let rows = 0..photos.len() as u32;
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
    // One picture of a video says too little about it. Only identical files are the same.
    unique.retain(|&row| !photos.is_video(row as usize));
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
            let size = |i: usize| photos.whole(i);
            // Copies keep the time or lose it, but do not get another one.
            let (x, y) = (photos.taken[a], photos.taken[b]);
            same_shape(size(a), size(b))
                && (x == y || x == NO_DATE || y == NO_DATE)
                && !are_two_shots(photos, a, b)
        })
        .collect();
    let mut alike = Vec::new();
    let mut suspects = Vec::new();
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
            let image = |i: usize| {
                let photo = photos.id[[pair.0, pair.1][i] as usize];
                match photos.edited.contains_key(&photo) {
                    true => plain(photo),
                    false => thumbs[i].as_ref().ok()?.as_ref().map(unpack),
                }
            };
            if let (Some(a), Some(b)) = (image(0), image(1)) {
                let difference = difference(&a, &b);
                let conditions = [pair.0, pair.1].map(|row| photos.condition[row as usize]);
                let damaged = conditions.iter().any(|condition| condition.is_bad());
                // Damage in place keeps the size of the file, while the shots of a
                // burst practically never have the same.
                let size = |row: u32| photos.file_size[row as usize];
                let similar = is_same_but_for_a_spot(difference) && size(pair.0) == size(pair.1);
                if is_same(difference) || similar && damaged {
                    alike.push((difference.0, *pair));
                } else if similar {
                    let rows = [pair.0, pair.1].into_iter().zip(conditions);
                    let unknown = rows.filter(|(_, c)| *c == Condition::Unknown);
                    suspects.extend(unknown.map(|(row, _)| photos.id[row as usize]));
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
    let apart = |a: u32, b: u32| {
        let (a, b) = (a as usize, b as usize);
        let same = photos.content[a] != 0 && photos.content[a] == photos.content[b];
        !same && are_two_shots(photos, a, b)
    };
    let found = sets(&taken, pairs, apart).into_iter().map(|set| {
        let known = hash(set[0]);
        DuplicateSet {
            exact: known.is_some() && set.iter().all(|&row| hash(row) == known),
            photos: set.iter().map(|&row| photos.id[row as usize]).collect(),
        }
    });
    Some(Found {
        sets: found.collect(),
        prints: new,
        suspects,
    })
}
