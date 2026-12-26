//! What there is, in numbers.

use crate::Mark;
use memories_catalog::{Columns, NO_DATE, NO_DEVICE};
use memories_core::PhotoId;
use std::collections::HashMap;

/// Of the photos in a [`crate::Scene`]: the whole library, or what was found in it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Numbers {
    /// Different pictures.
    pub photos: u64,
    /// Files that show the same as another one.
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

impl Numbers {
    /// `once` has a row for each picture, and `versions` all rows of those that have
    /// several, the best first.
    pub(crate) fn count(
        photos: &Columns,
        once: &[u32],
        versions: &HashMap<u32, Vec<u32>>,
        marks: &HashMap<PhotoId, Mark>,
    ) -> Self {
        let mut out = Self::default();
        let (mut devices, mut taken) = (Vec::new(), Vec::new());
        for &best in once {
            let row = best as usize;
            let size = |row: usize| photos.file_size[row] + photos.raw_size[row];
            let copies = versions.get(&best).map_or(&[][..], |rows| &rows[1..]);
            let copies_size: u64 = copies.iter().map(|&row| size(row as usize)).sum();
            out.photos += 1;
            out.copies += copies.len() as u64;
            out.size += size(row) + copies_size;
            out.copies_size += copies_size;
            let mark = marks.get(&photos.id[row]);
            out.rated += mark.is_some_and(|mark| mark.stars > 0) as u64;
            devices.extend(Some(photos.device[row]).filter(|device| *device != NO_DEVICE));
            taken.extend(Some(photos.taken[row]).filter(|taken| *taken != NO_DATE));
        }
        devices.sort_unstable();
        devices.dedup();
        out.devices = devices.len() as u32;
        taken.sort_unstable();
        let odd = taken.len() / ODD;
        let ends = taken.get(odd).zip(taken.iter().nth_back(odd));
        out.years = ends.map(|(first, last)| [first, last].map(|at| memories_cluster::year(*at)));
        taken.iter_mut().for_each(|at| *at = at.div_euclid(86_400));
        taken.dedup();
        out.days = taken.len() as u32;
        out
    }
}
