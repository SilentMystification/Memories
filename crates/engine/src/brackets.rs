//! Finds photos of the same scene that a camera took with different exposures, to be merged or
//! chosen from later. They are shown as one picture.

use crate::scene::Mark;
use memories_catalog::{Columns, NO_DATE, NO_DEVICE};
use memories_core::PhotoId;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};

/// Cameras take from 3 to 9.
const FEWEST: usize = 3;
const MOST: usize = 9;
/// Seconds between the end of an exposure and the beginning of the next one. Some cameras need
/// as long as the exposure itself to remove noise.
const GAP: i64 = 2;
/// Two exposures are the same with less than this between them, in steps. Cameras round what
/// they write.
const SAME: f32 = 0.2;
/// If the camera does not say that it is a series, it has to look like one: this many steps
/// from the darkest to the brightest.
const RANGE: f32 = 0.9;

/// By the photo that is shown for them: all of a series, from the darkest to the brightest.
pub(crate) type Brackets = HashMap<PhotoId, Vec<PhotoId>>;

/// Whether the files say that two photos were exposed differently. A copy keeps this or loses
/// it.
pub(crate) fn exposed_differently(photos: &Columns, a: usize, b: usize) -> bool {
    let (x, y) = (photos.shot[a], photos.shot[b]);
    let light = x.light().zip(y.light());
    light.is_some_and(|(x, y)| (x - y).abs() > SAME)
}

/// Photos that can be in a series or a burst, because the same camera took enough of them one
/// after the other. All others need no closer look, which is most of the work for a large
/// library. `gap` is the most seconds between two photos of a burst.
pub(crate) fn close_ones(photos: &Columns, shown: &[u32], gap: i64) -> Vec<u32> {
    let camera = |i: usize| {
        let (w, h) = photos.whole(i);
        // Two cameras with the same number only mean that more photos are looked at.
        let parts = [photos.device[i], photos.folder[i].0, w, h];
        parts.into_iter().fold(17u64, |all, part| {
            (all ^ part as u64)
                .wrapping_mul(0x9E37_79B9_7F4A_7C15)
                .rotate_left(29)
        })
    };
    let known = |i: &usize| photos.taken[*i] != NO_DATE && photos.device[*i] != NO_DEVICE;
    let rows = shown.iter().map(|&row| row as usize).filter(known);
    // Together with the row, or each comparison would have to look it up.
    let mut all: Vec<(u64, i64, u32)> = rows
        .map(|i| (camera(i), photos.taken[i], i as u32))
        .collect();
    all.sort_unstable();
    let mut out = Vec::new();
    let mut start = 0;
    // Until when the next one belongs to those before. After a long exposure, that is later.
    let mut until = i64::MIN;
    for (at, &(camera, taken, row)) in all.iter().enumerate() {
        if at > start && (camera != all[at - 1].0 || taken > until) {
            keep(&all[start..at], &mut out);
            (start, until) = (at, i64::MIN);
        }
        let open = photos.shot[row as usize].time.div_ceil(1_000_000) as i64;
        until = until.max(taken.saturating_add(gap.max(GAP + 2 * open)));
    }
    keep(&all[start..], &mut out);
    // As they were in `shown`, whatever that means to others.
    out.sort_unstable();
    out
}

fn keep(group: &[(u64, i64, u32)], out: &mut Vec<u32>) {
    if group.len() >= FEWEST {
        out.extend(group.iter().map(|(.., row)| row));
    }
}

/// Takes rows out that are hidden.
pub(crate) fn hide(shown: &mut Vec<u32>, hidden: &HashSet<u32>) {
    if hidden.is_empty() {
        return;
    }
    let mut is_hidden = vec![false; shown.iter().max().map_or(0, |last| *last as usize + 1)];
    for &row in hidden {
        if let Some(own) = is_hidden.get_mut(row as usize) {
            *own = true;
        }
    }
    shown.retain(|row| !is_hidden[*row as usize]);
}

/// Leaves one photo of each series: a picked one, then the one with the most stars, and else
/// the one in the middle. `close` are from [`close_ones`]. Returns the series, and the rows of all others.
pub(crate) fn without_brackets(
    photos: &Columns,
    shown: &mut Vec<u32>,
    close: &[u32],
    marks: &HashMap<PhotoId, Mark>,
) -> (Brackets, HashSet<u32>) {
    let light = |row: u32| photos.shot[row as usize].light();
    let taken = |row: u32| photos.taken[row as usize];
    let camera = |row: u32| {
        let i = row as usize;
        let focal = photos.shot[i].focal;
        let kind = photos.kinds[i][0].role() as u8;
        (
            photos.device[i],
            photos.folder[i],
            photos.whole(i),
            focal,
            kind,
        )
    };
    let known = |row: &u32| {
        let i = *row as usize;
        photos.taken[i] != NO_DATE && photos.device[i] != NO_DEVICE && light(*row).is_some()
    };
    let mut rows: Vec<u32> = close.iter().copied().filter(known).collect();
    // Files that came together have numbers in the order of their names, which tells apart
    // what was taken in the same second.
    rows.sort_unstable_by_key(|&row| (camera(row), taken(row), row));
    let near = |a: &u32, b: &u32| {
        let open = photos.shot[*a as usize].time.div_ceil(1_000_000) as i64;
        camera(*a) == camera(*b) && taken(*b) - taken(*a) <= GAP + 2 * open
    };
    let mut out = Brackets::new();
    let mut hidden = HashSet::new();
    for group in rows.chunk_by(near).filter(|group| group.len() >= FEWEST) {
        for series in split(photos, group) {
            let mut series = series.to_vec();
            let steps = |row: u32| light(row).unwrap_or_default();
            series.sort_by(|a, b| steps(*a).total_cmp(&steps(*b)));
            let id = |row: u32| photos.id[row as usize];
            let value = |(i, row): &(usize, u32)| {
                let mark = marks.get(&id(*row)).copied().unwrap_or_default();
                let flag = mark.picked.map_or(1, |picked| 2 * picked as u8);
                // The one that has the merged picture.
                let flag = flag + 3 * photos.edit(id(*row)).merged as u8;
                (flag, mark.stars, Reverse(i.abs_diff(series.len() / 2)))
            };
            let all = series.iter().copied().enumerate();
            let Some((_, best)) = all.max_by_key(value) else {
                continue;
            };
            hidden.extend(series.iter().copied().filter(|&row| row != best));
            out.insert(id(best), series.iter().map(|&row| id(row)).collect());
        }
    }
    hide(shown, &hidden);
    (out, hidden)
}

/// The series among photos that were taken one after the other. A new one begins with an
/// exposure that the last one has already, or when the camera begins or ends to vary it.
fn split<'a>(photos: &Columns, group: &'a [u32]) -> Vec<&'a [u32]> {
    let shot = |row: u32| photos.shot[row as usize];
    let light = |row: u32| shot(row).light().unwrap_or_default();
    let mut out = Vec::new();
    let mut start = 0;
    for end in 1..=group.len() {
        let series = &group[start..end];
        let goes_on = group.get(end).is_some_and(|&next| {
            let new = |&row: &u32| (light(row) - light(next)).abs() > SAME;
            series.len() < MOST
                && shot(next).bracket == shot(series[0]).bracket
                && series.iter().all(new)
        });
        if goes_on {
            continue;
        }
        start = end;
        let mut biases: Vec<i16> = series.iter().map(|&row| shot(row).bias).collect();
        biases.sort_unstable();
        biases.dedup();
        let lights = series.iter().map(|&row| light(row));
        let range = lights.clone().fold(f32::MIN, f32::max) - lights.fold(f32::MAX, f32::min);
        // Light that changes while the camera keeps the brightness is no series.
        let told = shot(series[0]).bracket;
        let looks = biases.len() == series.len() && range >= RANGE;
        if series.len() >= FEWEST && (told || looks) {
            out.push(series);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_core::{FolderId, Shot};

    /// Photos of one camera: second, microseconds, bias, and whether the camera says that it
    /// varies the exposure.
    fn library(shots: &[(i64, u32, i16, bool)]) -> Columns {
        let count = shots.len();
        let kind = memories_catalog::Kind::of("a.jpg");
        Columns {
            created: Default::default(),
            directory: Default::default(),
            directories: Default::default(),
            id: (1..=count as u64).map(PhotoId).collect(),
            folder: vec![FolderId(1); count].into(),
            taken: shots.iter().map(|shot| shot.0).collect(),
            device: vec![1; count].into(),
            width: vec![6000; count].into(),
            height: vec![4000; count].into(),
            kinds: vec![[kind, Default::default()]; count].into(),
            shot: shots
                .iter()
                .map(|&(_, time, bias, bracket)| Shot {
                    time,
                    bias,
                    bracket,
                    aperture: 800,
                    iso: 100,
                    focal: 240,
                })
                .collect(),
            ..Default::default()
        }
    }

    fn found(shots: &[(i64, u32, i16, bool)]) -> Vec<(u64, Vec<u64>)> {
        let photos = library(shots);
        let mut shown: Vec<u32> = (0..shots.len() as u32).collect();
        let close = close_ones(&photos, &shown, 1);
        let (series, hidden) = without_brackets(&photos, &mut shown, &close, &HashMap::new());
        assert_eq!(shown.len() + hidden.len(), shots.len());
        let numbers = |all: Vec<PhotoId>| all.iter().map(|id| id.0).collect();
        let mut out: Vec<_> = series
            .into_iter()
            .map(|(id, all)| (id.0, numbers(all)))
            .collect();
        out.sort();
        out
    }

    #[test]
    fn five_exposures_are_one_picture() {
        // As a Sony takes them: the middle one first, then darker and brighter ones.
        let five = |start: i64, told| {
            [
                (0, 4000, 0),
                (0, 2000, -100),
                (1, 8000, 100),
                (1, 1000, -200),
                (1, 16_000, 200),
            ]
            .map(|(second, time, bias)| (start + second, time, bias, told))
        };
        for told in [true, false] {
            assert_eq!(found(&five(100, told)), [(1, vec![4, 2, 1, 3, 5])]);
        }
        // Two series without a pause, and a single photo.
        let two = [
            &five(100, true)[..],
            &five(102, true),
            &[(103, 4000, 0, false)],
        ]
        .concat();
        let expected = [(1, vec![4, 2, 1, 3, 5]), (6, vec![9, 7, 6, 8, 10])];
        assert_eq!(found(&two), expected);
        // In manual mode there is no bias, but the camera says what it does.
        let manual = five(100, true).map(|(taken, time, _, told)| (taken, time, 0, told));
        assert_eq!(found(&manual).len(), 1);
    }

    #[test]
    fn long_exposures_need_their_time() {
        let shots = [
            (0, 8_000_000, 0, true),
            (18, 2_000_000, -200, true),
            (24, 30_000_000, 200, true),
        ];
        assert_eq!(found(&shots), [(1, vec![2, 1, 3])]);
        let pause = shots.map(|(taken, time, bias, told)| (taken * 2, time, bias, told));
        assert_eq!(found(&pause), []);
    }

    #[test]
    fn other_photos_stay() {
        // A burst, and light that changes while the camera follows it.
        let burst = [(0, 4000, 0, false); 6];
        assert_eq!(found(&burst), []);
        assert_eq!(found(&[(0, 4000, 0, true); 6]), []);
        let clouds = [
            (0, 1000, 0, false),
            (1, 2000, 0, false),
            (2, 4000, 0, false),
        ];
        assert_eq!(found(&clouds), []);
        assert_eq!(found(&[(0, 4000, 0, true), (0, 2000, -100, true)]), []);
        // Without any numbers.
        assert_eq!(found(&[(0, 0, 0, true); 5]), []);
    }

    #[test]
    fn a_picked_one_stands_for_all() {
        let shots = [
            (0, 4000, 0, true),
            (0, 1000, -200, true),
            (0, 16_000, 200, true),
        ];
        let photos = library(&shots);
        let mut marks = HashMap::new();
        let picked = Mark {
            picked: Some(true),
            ..Default::default()
        };
        marks.insert(PhotoId(3), picked);
        let mut shown = vec![0, 1, 2];
        let close = close_ones(&photos, &shown, 1);
        without_brackets(&photos, &mut shown, &close, &marks);
        assert_eq!(shown, [2]);
        assert!(exposed_differently(&photos, 0, 1) && !exposed_differently(&photos, 1, 1));
    }
}
