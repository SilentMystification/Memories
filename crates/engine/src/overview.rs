//! What came with an import, in groups by what the files say themselves: the camera, the
//! dates, the types and whether there are places. And what the user can add to that.

use memories_catalog::{Fact, Import, Snapshot, NO_DATE, NO_DEVICE, NO_LOCATION};
use memories_core::PhotoId;

/// Photos of one import with the same camera, or without any.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Batch {
    /// Its number and name. `None` if the files do not say it, and nobody else did.
    pub camera: Option<(u32, String)>,
    pub photos: Vec<PhotoId>,
    pub videos: usize,
    /// First and last date.
    pub taken: Option<[i64; 2]>,
    /// Photos without a date.
    pub undated: usize,
    /// Photos with a place.
    pub located: usize,
    /// Of the files, such as JPG and ARW, the most frequent first.
    pub kinds: Vec<&'static str>,
    /// Photos of which the user has said the camera or the date.
    pub told: usize,
}

/// Those without a camera first, then the largest.
pub fn overview(snapshot: &Snapshot, import: u32) -> Vec<Batch> {
    let photos = &snapshot.photos;
    let mut groups: Vec<(u32, Vec<usize>)> = Vec::new();
    let imports = photos.import.iter().enumerate();
    for (row, _) in imports.filter(|(row, id)| **id == import && !photos.missing[*row]) {
        let device = photos.device[row];
        match groups.iter_mut().find(|(other, _)| *other == device) {
            Some((_, rows)) => rows.push(row),
            None => groups.push((device, vec![row])),
        }
    }
    let mut out: Vec<Batch> = groups
        .into_iter()
        .map(|(device, rows)| batch(snapshot, device, &rows))
        .collect();
    out.sort_by_key(|batch| {
        (
            batch.camera.is_some(),
            std::cmp::Reverse(batch.photos.len()),
        )
    });
    out
}

fn batch(snapshot: &Snapshot, device: u32, rows: &[usize]) -> Batch {
    let photos = &snapshot.photos;
    let count = |fits: &dyn Fn(usize) -> bool| rows.iter().filter(|row| fits(**row)).count();
    let dates = || rows.iter().map(|&row| photos.taken[row]);
    let dates = || dates().filter(|taken| *taken != NO_DATE);
    let mut kinds: Vec<(&'static str, usize)> = Vec::new();
    for &row in rows {
        for name in photos.kinds[row].iter().filter_map(|kind| kind.name()) {
            match kinds.iter_mut().find(|(other, _)| *other == name) {
                Some((_, count)) => *count += 1,
                None => kinds.push((name, 1)),
            }
        }
    }
    kinds.sort_by_key(|(name, count)| (std::cmp::Reverse(*count), *name));
    Batch {
        camera: (device != NO_DEVICE).then(|| {
            (
                device,
                snapshot.device_name(device).unwrap_or_default().into(),
            )
        }),
        photos: rows.iter().map(|&row| photos.id[row]).collect(),
        videos: count(&|row| photos.is_video(row)),
        taken: dates().min().zip(dates().max()).map(|(a, b)| [a, b]),
        undated: count(&|row| photos.taken[row] == NO_DATE),
        located: count(&|row| photos.location[row] != NO_LOCATION),
        kinds: kinds.into_iter().map(|(name, _)| name).collect(),
        told: count(&|row| photos.facts.contains_key(&photos.id[row])),
    }
}

/// The import before or after another one that still has photos.
pub fn next_import(snapshot: &Snapshot, from: u32, later: bool) -> Option<&Import> {
    let photos = &snapshot.photos;
    let there = |import: &&Import| {
        let mut rows = photos.import.iter().zip(&photos.missing);
        rows.any(|(id, missing)| *id == import.id && !missing)
    };
    let all = snapshot.imports.iter();
    match later {
        true => all.filter(|import| import.id > from).find(there),
        false => all.rev().filter(|import| import.id < from).find(there),
    }
}

/// For [`crate::Engine::tell`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Telling {
    /// The name of a camera, which can be a new one. `None` for what the files say.
    Camera(Option<String>),
    /// When the first of the photos was taken; the others follow in their order, a minute
    /// apart. `None` for what the files say.
    Taken(Option<i64>),
    /// Each was taken so many seconds later than the program has it, or earlier if the
    /// number is below zero. So the time between them stays. A photo without a date stays
    /// without one.
    Later(i64),
    /// Where they were taken, in millionths of a degree. `None` for what the files say.
    Place(Option<[i32; 2]>),
    /// The name of a lens. `None` for what the files say.
    Lens(Option<String>),
}

/// Of photos that get one date together, so that they are not taken for a burst.
const APART: i64 = 60;

/// Facts before and after.
pub(crate) type Told = [Vec<(PhotoId, Fact)>; 2];

/// `chosen` are the files of each photo, which all get the same. `named` is the number of the
/// name in `telling`.
pub(crate) fn plan(
    snapshot: &Snapshot,
    chosen: &[Vec<PhotoId>],
    telling: &Telling,
    named: Option<u32>,
) -> Told {
    let photos = &snapshot.photos;
    let mut out = Told::default();
    for (n, files) in chosen.iter().enumerate() {
        for &file in files
            .iter()
            .filter(|file| photos.position(**file).is_some())
        {
            let before = photos.fact(file);
            let after = match telling {
                Telling::Camera(_) => Fact {
                    device: named,
                    ..before
                },
                Telling::Later(by) => {
                    let row = photos.position(file).expect("filtered above");
                    let taken = photos.taken[row];
                    let known = taken != NO_DATE;
                    Fact {
                        taken: if known {
                            Some(taken.saturating_add(*by))
                        } else {
                            before.taken
                        },
                        ..before
                    }
                }
                Telling::Place(at) => Fact {
                    place: *at,
                    ..before
                },
                Telling::Lens(_) => Fact {
                    lens: named,
                    ..before
                },
                Telling::Taken(taken) => Fact {
                    taken: taken.map(|taken| taken.saturating_add(n as i64 * APART)),
                    ..before
                },
            };
            if before != after {
                out[0].push((file, before));
                out[1].push((file, after));
            }
        }
    }
    for side in &mut out {
        side.sort_unstable_by_key(|(photo, _)| *photo);
        side.dedup_by_key(|(photo, _)| *photo);
    }
    out
}
