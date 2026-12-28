//! Merges photos with different exposures into one picture. It is kept in the folder of the
//! library, because no file of the user is ever changed.

use crate::disk::{read_cached, read_once, FileBytes};
use crate::work::{decode, Context};
use memories_codec::fuse::{fuse, Trouble};
use memories_codec::{encode, image::Image};
use memories_core::PhotoId;
use memories_log::info;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

/// Inside the folder of the library.
const FOLDER: &str = "merged";
const QUALITY: u8 = 95;
/// Of all photos of a series together, because all of them are in memory. Larger ones are
/// merged with fewer pixels.
const MOST_PIXELS: u64 = 250_000_000;

/// `None` if the file has changed since, whose number is `key` then.
fn name(photo: PhotoId, key: u64) -> String {
    format!("{}-{key:016x}.jpg", photo.0)
}

impl Context {
    fn merged_path(&self, photo: PhotoId) -> Option<PathBuf> {
        let photos = self.catalog.snapshot().photos;
        let key = photos.source_key[photos.position(photo)?];
        Some(self.library.join(FOLDER).join(name(photo, key)))
    }

    /// The merged picture that is shown instead of a photo. It is upright.
    pub(crate) fn merged(&self, photo: PhotoId) -> Option<FileBytes> {
        read_cached(&self.merged_path(photo)?).ok()
    }

    /// `series` is from the darkest to the brightest.
    pub(crate) fn merge(
        &self,
        photo: PhotoId,
        series: &[PhotoId],
        cancelled: &dyn Fn() -> bool,
    ) -> Result<(), String> {
        let started = Instant::now();
        let to = self.merged_path(photo).ok_or("the photo is gone")?;
        let photos = self.catalog.snapshot().photos;
        let whole = |photo: &PhotoId| photos.position(*photo).map_or((0, 0), |i| photos.whole(i));
        let (w, h) = whole(&photo);
        let pixels = w as u64 * h as u64 * series.len() as u64;
        let share = (MOST_PIXELS as f64 / pixels.max(1) as f64).sqrt().min(1.0);
        let longest = (w.max(h) as f64 * share) as u32;
        let mut images: Vec<Image> = Vec::with_capacity(series.len());
        for photo in series {
            if cancelled() {
                return Err("it was stopped".into());
            }
            let path = self.catalog.photo_path(*photo).map_err(|e| e.to_string())?;
            let named = || path.file_name().unwrap_or_default().to_string_lossy();
            let file = read_once(&path).ok_or_else(|| format!("{} cannot be opened", named()))?;
            let decoded = decode(&file, longest);
            let mut decoded = decoded.ok_or_else(|| format!("{} cannot be read", named()))?;
            if let Some(profile) = &decoded.profile {
                profile.apply(&mut decoded.image);
            }
            let (width, height) = (decoded.image.width, decoded.image.height);
            let most = width.max(height).max(1);
            let side = |side: u32| (side as u64 * longest as u64 / most as u64).max(1) as u32;
            images.push(match most > longest {
                true => decoded.image.shrunk(side(width), side(height)),
                false => decoded.image,
            });
        }
        let crew = memories_scheduler::Crew::take(2);
        let merged = fuse(&images, series.len() / 2, &|count, run| match &crew {
            Some(crew) => crew.split(count, run),
            None => (0..count).for_each(run),
        });
        drop((images, crew));
        let merged = merged.map_err(|trouble| match trouble {
            Trouble::Sizes => "the photos have different sizes".to_owned(),
            Trouble::OtherScene => "they do not show the same, or the camera moved too much".into(),
        })?;
        let file = encode::jpeg(&merged, QUALITY, None)?;
        let folder = self.library.join(FOLDER);
        // Another one can make the same at the same time.
        static NUMBER: AtomicU64 = AtomicU64::new(0);
        let part = to.with_extension(format!("{}.part", NUMBER.fetch_add(1, Relaxed)));
        let written = fs::create_dir_all(&folder)
            .and_then(|()| fs::write(&part, file))
            .and_then(|()| fs::rename(&part, &to));
        written.map_err(|error| {
            let _ = fs::remove_file(&part);
            format!("nothing could be written to {}: {error}", folder.display())
        })?;
        info!(
            "{} exposures merged in {:.1?}",
            series.len(),
            started.elapsed()
        );
        Ok(())
    }
}
