//! Live Photos: a phone writes a photo, and a video of the seconds around it with the same name.
//! The photo stands for both.

use memories_catalog::{Columns, NO_DATE};
use memories_core::{FolderId, PhotoId};
use std::collections::{HashMap, HashSet};

/// Milliseconds. Those of phones last up to three seconds, and a little.
const LONGEST: u32 = 6_000;
/// Seconds between what the two files say.
const NEAR: i64 = 10;
/// Seconds. A video without a time zone can be off by as many of these as fit in `FARTHEST`.
const ZONE: i64 = 15 * 60;
const FARTHEST: i64 = 14 * 3600;

/// The video by its photo.
pub(crate) type Live = HashMap<PhotoId, PhotoId>;

fn is_near(photo: i64, video: i64) -> bool {
    let apart = photo.abs_diff(video) as i64;
    let rest = apart % ZONE;
    apart <= FARTHEST + NEAR && rest.min(ZONE - rest) <= NEAR
}

/// Takes videos out of `once` that belong to a photo in it. `versions` are all files of those
/// that have several. Returns what was joined, and the rows of the videos.
pub(crate) fn join(
    photos: &Columns,
    once: &mut Vec<u32>,
    versions: &HashMap<u32, Vec<u32>>,
) -> (Live, Vec<u32>) {
    let files = |row: u32| versions.get(&row).cloned().unwrap_or(vec![row]);
    let place = |row: u32| (photos.folder[row as usize], photos.name[row as usize]);
    let taken = |row: u32| photos.taken[row as usize];
    let short = |row: &u32| {
        let i = *row as usize;
        photos.is_video(i) && (1..=LONGEST).contains(&photos.duration[i]) && taken(*row) != NO_DATE
    };
    let videos: Vec<u32> = once.iter().copied().filter(short).collect();
    if videos.is_empty() {
        return Default::default();
    }
    let wanted = videos.iter().flat_map(|video| files(*video));
    let wanted: HashSet<(FolderId, u32)> = wanted.map(place).collect();
    // The same name can be in several folders inside of one.
    let mut known: HashMap<(FolderId, u32), Vec<u32>> = HashMap::new();
    for &row in once.iter() {
        if photos.is_video(row as usize) || taken(row) == NO_DATE {
            continue;
        }
        for place in files(row).into_iter().map(place) {
            if wanted.contains(&place) {
                known.entry(place).or_default().push(row);
            }
        }
    }
    let (mut live, mut hidden) = (Live::new(), Vec::new());
    for video in videos {
        let all = files(video)
            .into_iter()
            .filter_map(|row| known.get(&place(row)));
        let near = all.flatten().copied().filter(|photo| {
            is_near(taken(*photo), taken(video)) && !live.contains_key(&photos.id[*photo as usize])
        });
        let nearest = near.min_by_key(|photo| (taken(*photo).abs_diff(taken(video)), *photo));
        if let Some(photo) = nearest {
            live.insert(photos.id[photo as usize], photos.id[video as usize]);
            hidden.push(video);
        }
    }
    hidden.sort_unstable();
    once.retain(|row| hidden.binary_search(row).is_err());
    (live, hidden)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_can_be_off_by_a_time_zone() {
        assert!(is_near(1000, 1003) && is_near(1003, 1000));
        assert!(is_near(0, 2 * 3600 + 2) && is_near(5 * 3600 + 1800, 1));
        assert!(!is_near(0, 60) && !is_near(0, 20 * 3600));
    }
}
