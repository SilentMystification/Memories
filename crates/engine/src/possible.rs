//! Searches for photos that may be the same picture, although one of them was turned, cropped or
//! made brighter, or has another time. They are only told to the user, who decides.

use crate::brackets::exposed_differently;
use crate::duplicates::{are_two_shots, picture, unpack, BATCH};
use memories_catalog::{Columns, NO_DATE, NO_DEVICE};
use memories_codec::image::{Image, Rgba};
use memories_core::{PhotoId, ThumbSize};
use memories_duplicates::{
    changed_prints, compare, confidence, same_name, Comparison, Evidence, Fingerprint, Index, Time,
    LEAST_CONFIDENCE,
};
use memories_log::info;
use memories_scheduler::{each, half};
use memories_thumbdb::Reader;
use std::collections::{HashMap, HashSet};

/// Pairs whose pictures are compared, which takes about a millisecond each.
const MOST_COMPARED: usize = 40_000;
/// Nobody goes through more. The most likely ones are kept.
const MOST_FOUND: usize = 1000;
/// Others with the same time or name that a photo is compared with.
const NEIGHBORS: usize = 8;

/// The difference between two photos, to show it to the user.
#[derive(Clone, Debug)]
pub struct Compared {
    pub photos: [PhotoId; 2],
    /// Of the files, if they are known.
    pub names: [Option<String>; 2],
    /// White where both are the same, once one is laid on the other. `None` if there is no
    /// thumbnail of one of them.
    pub negative: Option<Rgba>,
    /// What was probably done to one of them.
    pub turned: bool,
    pub mirrored: bool,
    pub cropped: bool,
    pub adjusted: bool,
}

impl Compared {
    pub(crate) fn new(
        photos: [PhotoId; 2],
        names: [Option<String>; 2],
        pictures: Option<[Image; 2]>,
    ) -> Self {
        let seen = pictures.map(|[a, b]| {
            let seen = compare(&a, &b);
            (seen, seen.negative(&a, &b))
        });
        let is = |what: fn(&Comparison) -> bool| seen.as_ref().is_some_and(|(seen, _)| what(seen));
        Self {
            photos,
            names,
            turned: is(|seen| matches!(seen.orientation, 3 | 5..=8)),
            mirrored: is(|seen| matches!(seen.orientation, 2 | 4 | 5 | 7)),
            cropped: is(Comparison::is_cropped),
            adjusted: is(Comparison::is_adjusted),
            negative: seen.map(|(_, image)| Rgba {
                width: image.width,
                height: image.height,
                pixels: image
                    .rgb
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .flat_map(|[r, g, b]| [*r, *g, *b, 255])
                    .collect(),
            }),
        }
    }
}

/// How the times of two photos fit together.
fn time(photos: &Columns, a: usize, b: usize) -> Time {
    /// Time zones differ by quarters of an hour.
    const QUARTER: u64 = 900;
    const MOST: u64 = 26 * 3600;
    let (x, y) = (photos.taken[a], photos.taken[b]);
    match x.abs_diff(y) {
        _ if x == NO_DATE || y == NO_DATE => Time::Unknown,
        0 => Time::Same,
        apart if apart.is_multiple_of(QUARTER) && apart <= MOST => Time::OtherZone,
        _ => Time::Different,
    }
}

/// Whether two photos can come from the same one, by what their files say. A copy can lose
/// its camera or get another time, but does not get another camera, and the photos that a
/// camera takes one after the other are no copies.
fn can_be(photos: &Columns, a: usize, b: usize) -> bool {
    let present = |row: usize| !photos.missing[row] && !photos.is_video(row);
    let (x, y) = (photos.device[a], photos.device[b]);
    let known = x != NO_DEVICE && y != NO_DEVICE;
    present(a)
        && present(b)
        && !exposed_differently(photos, a, b)
        && !(known && (x != y || time(photos, a, b) == Time::Different))
        && photos.told_same(photos.id[a], photos.id[b]).is_none()
}

pub(crate) struct Search<'a> {
    pub photos: &'a Columns,
    pub reader: &'a Reader,
    /// Makes the thumbnail of a photo without what the user changed.
    pub plain: &'a (dyn Fn(PhotoId) -> Option<Image> + Sync),
    /// The name of a file without its type.
    pub name: &'a dyn Fn(PhotoId) -> Option<String>,
    pub progress: &'a dyn Fn(usize),
    pub cancelled: &'a dyn Fn() -> bool,
}

impl Search<'_> {
    /// `rows` and `prints` belong together: one photo of all that are identical. `near` are
    /// pairs whose fingerprints are close. `sets` are the certain copies. Returns the most
    /// likely pairs first, and `None` when cancelled.
    pub fn run(
        &self,
        rows: &[u32],
        prints: &[Fingerprint],
        near: impl Iterator<Item = (u32, u32)>,
        sets: &[Vec<u32>],
    ) -> Option<Vec<(PhotoId, PhotoId, u8)>> {
        let photos = self.photos;
        let numbered = sets.iter().enumerate();
        let set: HashMap<u32, usize> = numbered
            .flat_map(|(i, set)| set.iter().map(move |row| (*row, i)))
            .collect();
        // Those without copies are a set of their own.
        let set = |row: u32| set.get(&row).map_or((1, row as usize), |set| (0, *set));
        let of_sets = |a: u32, b: u32| {
            let (a, b) = (set(a), set(b));
            (a.min(b), a.max(b))
        };
        // One that the user has decided about stands for all copies of both.
        let row = |photo| photos.position(photo).map(|row| row as u32);
        let told = photos.pairs.iter().filter(|(_, pair)| pair.same.is_some());
        let told: HashSet<_> = told
            .filter_map(|((a, b), _)| Some(of_sets(row(*a)?, row(*b)?)))
            .collect();
        let wanted = |a: u32, b: u32| {
            let sets = of_sets(a, b);
            sets.0 != sets.1 && can_be(photos, a as usize, b as usize) && !told.contains(&sets)
        };
        let mut pairs = HashSet::new();
        let mut add = |a: u32, b: u32| {
            if a != b && pairs.len() < MOST_COMPARED && wanted(a, b) {
                pairs.insert((a.min(b), a.max(b)));
            }
        };

        // What the files say needs no pictures, so that a small part of a photo is found too.
        let two_shots = |a: u32, b: u32| are_two_shots(photos, a as usize, b as usize);
        let mut order: Vec<u32> = rows.to_vec();
        for by_name in [false, true] {
            let key = |row: u32| match by_name {
                true => photos.name[row as usize] as i64,
                false => photos.taken[row as usize],
            };
            order.sort_unstable_by_key(|row| (key(*row), *row));
            for group in order.chunk_by(|a, b| key(*a) == key(*b)) {
                if !by_name && key(group[0]) == NO_DATE {
                    continue;
                }
                for (n, a) in group.iter().enumerate() {
                    let others = group[n + 1..].iter().take(NEIGHBORS);
                    others
                        .filter(|b| !two_shots(*a, **b))
                        .for_each(|b| add(*a, *b));
                }
            }
        }
        near.for_each(|(a, b)| add(a, b));
        self.changed(rows, prints, &mut add)?;

        let mut pairs: Vec<(u32, u32)> = pairs.into_iter().collect();
        pairs.sort_unstable();
        info!("{} pairs of photos may be the same picture", pairs.len());
        let mut found = self.compared(&pairs)?;
        found.sort_by_key(|(a, b, likely)| (std::cmp::Reverse(*likely), *a, *b));
        // Copies of the same two pictures are one question.
        let mut asked = HashSet::new();
        found.retain(|(a, b, _)| asked.insert(of_sets(*a, *b)));
        found.truncate(MOST_FOUND);
        let id = |row: u32| photos.id[row as usize];
        let found = found
            .into_iter()
            .map(|(a, b, likely)| (id(a), id(b), likely));
        Some(found.collect())
    }

    /// Looks for turned, mirrored and cropped copies.
    fn changed(
        &self,
        rows: &[u32],
        prints: &[Fingerprint],
        add: &mut dyn FnMut(u32, u32),
    ) -> Option<()> {
        let size = ThumbSize::new(64).expect("a valid size");
        let index = Index::new(prints);
        for (n, batch) in rows.chunks(BATCH).enumerate() {
            if (self.cancelled)() {
                return None;
            }
            (self.progress)(rows.len() - n * BATCH);
            let wanted: Vec<_> = batch
                .iter()
                .map(|row| (self.photos.id[*row as usize], size))
                .collect();
            let thumbs = self.reader.read_many(&wanted);
            let (photos, plain) = (self.photos, self.plain);
            let thumbs = thumbs.into_iter().map(|thumb| thumb.ok().flatten());
            let all: Vec<_> = wanted.iter().zip(thumbs).collect();
            let near = each(half(), &all, |((photo, _), thumb)| {
                let image = match photos.edited.contains_key(photo) {
                    true => plain(*photo),
                    false => thumb.as_ref().map(unpack),
                };
                let mut near = Vec::new();
                if let Some(image) = image.filter(|image| image.width.min(image.height) >= 8) {
                    for print in changed_prints(&image) {
                        index.near(print, &mut near);
                    }
                }
                near.sort_unstable();
                near.dedup();
                near
            });
            for (row, near) in batch.iter().zip(near) {
                near.iter()
                    .for_each(|other| add(*row, rows[*other as usize]));
            }
        }
        Some(())
    }

    /// Looks at the pictures of each pair.
    fn compared(&self, pairs: &[(u32, u32)]) -> Option<Vec<(u32, u32, u8)>> {
        let photos = self.photos;
        let mut found = Vec::new();
        for (n, batch) in pairs.chunks(BATCH / 4).enumerate() {
            if (self.cancelled)() {
                return None;
            }
            (self.progress)(pairs.len() - n * (BATCH / 4));
            let pictures = pictures(photos, self.reader, self.plain, batch);
            let seen = each(half(), &pictures, |pair| match pair {
                [Some(first), Some(second)] => Some(compare(first, second)),
                _ => None,
            });
            for ((a, b), seen) in batch.iter().zip(seen) {
                let Some(seen) = seen else { continue };
                let (x, y) = (*a as usize, *b as usize);
                let mut evidence = Evidence {
                    time: time(photos, x, y),
                    same_name: false,
                    two_shots: are_two_shots(photos, x, y),
                };
                // Reading names takes a moment, and does not help those that look different.
                let best = Evidence {
                    same_name: true,
                    ..evidence
                };
                if confidence(&seen, best) < LEAST_CONFIDENCE {
                    continue;
                }
                let name = |row: usize| (self.name)(photos.id[row]);
                let names = (name(x), name(y));
                if let (Some(a), Some(b)) = names {
                    evidence.same_name = same_name(&a, &b);
                }
                let likely = confidence(&seen, evidence);
                if likely >= LEAST_CONFIDENCE {
                    found.push((*a, *b, likely));
                }
            }
        }
        Some(found)
    }
}

/// The pictures of 256 pixels of pairs of photos, without what the user changed.
pub(crate) fn pictures(
    photos: &Columns,
    reader: &Reader,
    plain: &(dyn Fn(PhotoId) -> Option<Image> + Sync),
    pairs: &[(u32, u32)],
) -> Vec<[Option<Image>; 2]> {
    let large = ThumbSize::new(256).expect("a valid size");
    let rows = pairs.iter().flat_map(|(a, b)| [*a, *b]);
    let ids: Vec<PhotoId> = rows.map(|row| photos.id[row as usize]).collect();
    let wanted: Vec<_> = ids.iter().map(|photo| (*photo, large)).collect();
    let thumbs = reader.read_many(&wanted);
    let both = ids.as_chunks::<2>().0.iter().zip(thumbs.as_chunks::<2>().0);
    both.map(|(ids, thumbs)| [0, 1].map(|i| picture(photos, plain, ids[i], &thumbs[i])))
        .collect()
}
