//! Pictures for 3D: both eyes, and how far away everything in them is.

use crate::disk::read_cached;
use memories_codec::color::Profile;
use memories_codec::image::{self, Rgba};
use memories_codec::mpo;
use memories_codec::stereo::{depth, Depth};
use memories_ingest::Metadata;
use memories_profile::scope;
use std::path::Path;

/// Longest side of what is shown. More than cameras with two lenses have.
const LARGEST: u32 = 4096;

/// Answer to [`crate::Engine::stereo`].
#[derive(Clone, Debug)]
pub struct Stereo {
    /// For the left and the right eye, equally large, in sRGB and as stored.
    pub eyes: [Rgba; 2],
    /// EXIF orientation, 1 to 8, by which both have to be turned to be upright.
    pub orientation: u16,
    pub depth: Depth,
}

/// `None` if the file has no two pictures that can be shown and belong together. Not larger
/// than `most` on any side.
pub(crate) fn read(path: &Path, most: u32) -> Option<Stereo> {
    let file = read_cached(path).ok()?;
    let _scope = scope("read a picture for 3D");
    let metadata = Metadata::parse(&file)?;
    let marked = || metadata.adobe_rgb.then(Profile::adobe_rgb).flatten();
    let most = most.min(LARGEST);
    let eye = |jpeg: &[u8]| {
        let mut picture = image::decode(jpeg).ok()?;
        let long = picture.width.max(picture.height);
        if long > most {
            let side = |side: u32| (side as u64 * most as u64 / long as u64).max(1) as u32;
            picture = picture.shrunk(side(picture.width), side(picture.height));
        }
        if let Some(profile) = Profile::embedded(jpeg).or_else(marked) {
            profile.apply(&mut picture);
        }
        Some(picture)
    };
    let [left, right] = mpo::eyes(&file).ok()?;
    let [left, right] = [eye(left)?, eye(right)?];
    Some(Stereo {
        depth: {
            let crew = memories_scheduler::Crew::take(2);
            let split = |count: usize, run: &(dyn Fn(usize) + Sync)| match &crew {
                Some(crew) => crew.split(count, run),
                None => (0..count).for_each(run),
            };
            depth(&left, &right, &split)?
        },
        orientation: metadata.orientation.clamp(1, 8),
        eyes: [&left, &right].map(Rgba::from),
    })
}
