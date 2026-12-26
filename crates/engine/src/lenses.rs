//! Finds what is known about the lens that a photo was taken with.

use crate::work::Context;
use memories_codec::develop::Sensor;
use memories_core::{KnownLens, PhotoId};
use std::fs::File;

/// Why a lens is not corrected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoLens {
    /// The file does not say which one it was, or nobody has measured it.
    Unknown,
    /// The file has the numbers itself, and they are used already.
    Already,
}

/// All lenses that were measured, in the order of the alphabet.
pub fn names() -> Vec<String> {
    let all = memories_lenses::all().iter();
    let mut names: Vec<String> = all.map(|lens| lens.name.clone()).collect();
    names.sort_by_key(|name| name.to_lowercase());
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names
}

impl Context {
    /// The name of the lens as the file says it, or as it is known, and what it does.
    pub(crate) fn lens(&self, photo: PhotoId) -> (Option<String>, Result<KnownLens, NoLens>) {
        let snapshot = self.catalog.snapshot();
        let photos = &snapshot.photos;
        let Some(row) = photos.position(photo) else {
            return (None, Err(NoLens::Unknown));
        };
        let name = snapshot
            .lenses
            .iter()
            .find(|lens| lens.id == photos.lens[row]);
        let name = name.map(|lens| lens.name.clone());
        let file = self.catalog.photo_path(photo).ok();
        let file = file.and_then(|path| File::open(path).ok());
        let sensor = file.and_then(|mut file| Sensor::read(&mut file));
        if sensor.is_some_and(|sensor| sensor.knows_lens()) {
            return (name, Err(NoLens::Already));
        }
        let Some(name) = name else {
            return (None, Err(NoLens::Unknown));
        };
        let camera = snapshot.device_name(photos.device[row]).unwrap_or_default();
        let shot = photos.shot[row];
        let Some(lens) = memories_lenses::find(&name, camera) else {
            return (Some(name), Err(NoLens::Unknown));
        };
        let focal = match shot.focal {
            0 => lens.focal(),
            tenths => Some(tenths as f32 / 10.0),
        };
        let Some(focal) = focal else {
            return (Some(name), Err(NoLens::Unknown));
        };
        let aperture = (shot.aperture > 0).then(|| shot.aperture as f32 / 100.0);
        let seen = lens.correction(camera, focal, aperture);
        (
            Some(lens.name.clone()),
            Ok(KnownLens::new(seen.bend, seen.dark, seen.edge)),
        )
    }
}
