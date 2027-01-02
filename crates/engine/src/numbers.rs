//! What there is, in numbers.

use crate::Mark;
use memories_catalog::{Columns, Role, NO_DATE, NO_DEVICE};
use memories_core::PhotoId;
use memories_scheduler::{each, Crew};
use std::collections::HashMap;

/// Of the photos in a [`crate::Scene`]: the whole library, or what was found in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Numbers {
    /// Different pictures.
    pub photos: u64,
    /// Different videos. Their files count in all of the following too.
    pub videos: u64,
    /// Files that show the same as another one and are for the same: not the RAW file or
    /// the one for 3D of a shot.
    pub copies: u64,
    /// Bytes of all files, with the RAW files that belong to them.
    pub size: u64,
    /// Bytes of the copies.
    pub copies_size: u64,
    /// Cameras and phones that took the photos.
    pub devices: u32,
    /// Days on which at least one photo was taken.
    pub days: u32,
    /// The first and the last year. Leaves out a few photos at both ends: hardly any
    /// large library is without a camera whose clock was wrong.
    pub years: Option<[i64; 2]>,
    /// Pictures with stars.
    pub rated: u64,
}

/// One of this many photos may be left out at each end of the years.
const ODD: usize = 100;

/// Of some photos. Most that are the same as the one before are left out.
#[derive(Default)]
struct Seen {
    devices: Vec<u32>,
    taken: Vec<i64>,
    days: Vec<i64>,
}

impl Numbers {
    /// `once` has a row for each picture, and `versions` all rows of those that have
    /// several, the best first.
    pub(crate) fn count(
        photos: &Columns,
        once: &[u32],
        versions: &HashMap<u32, Vec<u32>>,
        marks: &HashMap<PhotoId, Mark>,
    ) -> Self {
        /// Pictures that one thread counts at a time.
        const AT_ONCE: usize = 1 << 15;
        let parts: Vec<&[u32]> = once.chunks(AT_ONCE).collect();
        let crew = Crew::take(2).filter(|_| parts.len() > 2);
        let threads = crew.as_ref().map_or(1, Crew::threads);
        let parts = each(threads, &parts, |once| {
            Self::count_part(photos, once, versions, marks)
        });
        let mut out = Self::default();
        let (mut devices, mut taken, mut days) = (Vec::new(), Vec::new(), Vec::new());
        for (part, mut own) in parts {
            out.photos += part.photos;
            out.videos += part.videos;
            out.copies += part.copies;
            out.size += part.size;
            out.copies_size += part.copies_size;
            out.rated += part.rated;
            devices.append(&mut own.devices);
            taken.append(&mut own.taken);
            days.append(&mut own.days);
        }
        devices.sort_unstable();
        devices.dedup();
        out.devices = devices.len() as u32;
        if !taken.is_empty() {
            let odd = taken.len() / ODD;
            let ends = [odd, taken.len() - 1 - odd];
            out.years = Some(ends.map(|at| {
                let (_, at, _) = taken.select_nth_unstable(at);
                memories_cluster::year(*at)
            }));
        }
        days.sort_unstable();
        days.dedup();
        out.days = days.len() as u32;
        out
    }

    /// What can be added up for some of them, and the rest.
    fn count_part(
        photos: &Columns,
        once: &[u32],
        versions: &HashMap<u32, Vec<u32>>,
        marks: &HashMap<PhotoId, Mark>,
    ) -> (Self, Seen) {
        let mut out = Self::default();
        let mut seen_in = Seen::default();
        let Seen {
            devices,
            taken,
            days,
        } = &mut seen_in;
        for &best in once {
            let row = best as usize;
            let rows = versions
                .get(&best)
                .map_or(std::slice::from_ref(&best), |rows| rows);
            let rows = || rows.iter().map(|&row| row as usize);
            match photos.is_video(row) {
                true => out.videos += 1,
                false => out.photos += 1,
            }
            out.copies += photos.duplicates(rows()) as u64 - 1;
            // The first of each role, which is the best, is no duplicate.
            let mut seen = [false; Role::COUNT];
            let mut add = |role: Role, size: u64| {
                out.size += size;
                if std::mem::replace(&mut seen[role as usize], true) {
                    out.copies_size += size;
                }
            };
            for row in rows() {
                add(photos.kinds[row][0].role(), photos.file_size[row]);
                if photos.raw_size[row] > 0 {
                    add(Role::Raw, photos.raw_size[row]);
                }
            }
            let mark = marks.get(&photos.id[row]);
            out.rated += mark.is_some_and(|mark| mark.stars > 0) as u64;
            // Most are the same as the one before.
            let device = photos.device[row];
            if device != NO_DEVICE && devices.last() != Some(&device) {
                devices.push(device);
            }
            let at = photos.taken[row];
            if at != NO_DATE {
                taken.push(at);
                let day = at.div_euclid(86_400);
                if days.last() != Some(&day) {
                    days.push(day);
                }
            }
        }
        (out, seen_in)
    }
}
