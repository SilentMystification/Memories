//! What the user could do without: blurred photos, screenshots and very large videos. This only
//! makes lists. Nothing is stored, rejected or removed.

use crate::duplicates::{unpack, BATCH};
use memories_catalog::{Columns, Kind, NO_DEVICE};
use memories_codec::image::Image;
use memories_core::{PhotoId, ThumbSize};
use memories_thumbdb::Reader;
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

/// How [`crate::Engine::clean_up`] goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cleanup {
    /// Photos that were looked at, and all.
    Looking([usize; 2]),
    Found(Spare),
    /// The user has stopped it.
    Stopped,
}

/// Photos with the bytes of their files.
pub type Lot = (Vec<PhotoId>, u64);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spare {
    pub blurred: Lot,
    pub screenshots: Lot,
    /// The largest one first.
    pub videos: Lot,
    /// Photos that could not be looked at, because they have no thumbnail yet.
    pub unseen: usize,
}

/// Videos from this many bytes on are very large.
pub const LARGE_VIDEO: u64 = 500_000_000;
/// The longest side of the thumbnails that are looked at.
pub(crate) const SIDE: u32 = 256;
/// Photos below this are blurred. Of 42 real photos, all had 0.72 and more. With a blur as wide
/// as 0.8% of the photo, nearly all had less than this.
const BLURRED: f32 = 0.6;
/// Differences between dark and bright that make a strong edge.
const STRONG: f32 = 40.0;
/// Pixels at both sides that belong to an edge.
const AROUND: usize = 5;
/// Fewer edges say nothing.
const FEWEST: usize = 30;

/// Whether photos are blurred, with the keys of their files.
pub(crate) type Known = HashMap<PhotoId, (u64, bool)>;

/// How much of the way from dark to bright an edge makes within two pixels, for the sharpest
/// tenth of all strong edges. `None` if there are hardly any, as in photos of fog, the sky or
/// the dark. Only few have to be sharp: a blurred background is often on purpose.
///
/// Thumbnails are compressed, and that adds fine noise. So weak edges do not count, and three
/// rows next to each other are taken together.
pub(crate) fn sharpness(image: &Image) -> Option<f32> {
    let (width, height) = (image.width as usize, image.height as usize);
    if width.min(height) < 2 * AROUND + 2 {
        return None;
    }
    let pixels = image.rgb.as_chunks::<3>().0.iter();
    let gray = |[r, g, b]: &[u8; 3]| 0.299 * *r as f32 + 0.587 * *g as f32 + 0.114 * *b as f32;
    let gray: Vec<f32> = pixels.map(gray).collect();
    let mut edges = Vec::new();
    let mut line = Vec::new();
    // Along rows, then along columns.
    for (step, across, length, lines) in [(1, width, width, height), (width, 1, height, width)] {
        for i in 1..lines - 1 {
            let at = |line: usize, along: usize| gray[line * across + along * step];
            let three = |along| at(i - 1, along) + at(i, along) + at(i + 1, along);
            line.clear();
            line.extend((0..length).map(|along| three(along) / 3.0));
            let slope = |at: usize| (line[at + 1] - line[at - 1]).abs();
            for at in AROUND..length - AROUND {
                let steepest = slope(at);
                // Most pixels are at no edge at all.
                if steepest < STRONG / 6.0 || (at - 2..=at + 2).any(|i| slope(i) > steepest) {
                    continue;
                }
                let near = &line[at - AROUND..=at + AROUND];
                let brightest = near.iter().copied().fold(f32::MIN, f32::max);
                let darkest = near.iter().copied().fold(f32::MAX, f32::min);
                if brightest - darkest > STRONG {
                    edges.push(steepest / (brightest - darkest));
                }
            }
        }
    }
    if edges.len() < FEWEST {
        return None;
    }
    edges.sort_by(f32::total_cmp);
    Some(edges[edges.len() * 9 / 10])
}

/// Whether the name of a file, or the folder that it is in, says that it shows a screen.
fn is_screenshot(path: &str, is_png: bool, has_camera: bool) -> bool {
    // As phones and systems name them, in some languages.
    const WORDS: [&str; 12] = [
        "screenshot",
        "screen shot",
        "screen_shot",
        "screencap",
        "screen recording",
        "screenrecord",
        "screen_recording",
        "bildschirmfoto",
        "capture d\u{2019}\u{e9}cran",
        "capture d'\u{e9}cran",
        "captura de pantalla",
        "schermafbeelding",
    ];
    let path = path.to_lowercase().replace('\\', "/");
    let mut parts = path.rsplit('/');
    let name = parts.next().unwrap_or_default();
    let folder = parts.next().unwrap_or_default();
    // An iPhone gives them the name of a photo, but takes photos in other formats.
    let of_iphone = is_png && !has_camera && name.starts_with("img_");
    of_iphone
        || WORDS
            .iter()
            .any(|word| name.contains(word) || folder.contains(word))
}

/// Of these rows, each picture once. `known` keeps what was measured, for the next time.
pub(crate) fn look(
    photos: &Columns,
    rows: &[u32],
    paths: &HashMap<PhotoId, String>,
    reader: &Reader,
    known: &Mutex<Known>,
    stop: &dyn Fn() -> bool,
    on: &dyn Fn([usize; 2]),
) -> Spare {
    let side = ThumbSize::new(SIDE).expect("a valid size");
    let id = |row: u32| photos.id[row as usize];
    let lot = |rows: &[u32]| -> Lot {
        let sizes = rows.iter().map(|row| photos.file_size[*row as usize]);
        (rows.iter().map(|row| id(*row)).collect(), sizes.sum())
    };
    let png = Kind::of("a.png");
    let is_screen = |row: &u32| {
        let i = *row as usize;
        let is_png = photos.kinds[i][0] == png;
        let path = paths.get(&photos.id[i]);
        path.is_some_and(|path| is_screenshot(path, is_png, photos.device[i] != NO_DEVICE))
    };
    let (screens, others): (Vec<u32>, Vec<u32>) = rows.iter().partition(|row| is_screen(row));
    let (mut videos, others): (Vec<u32>, Vec<u32>) = others
        .iter()
        .partition(|row| photos.is_video(**row as usize));
    videos.retain(|row| photos.file_size[*row as usize] >= LARGE_VIDEO);
    videos.sort_by_key(|row| std::cmp::Reverse(photos.file_size[*row as usize]));
    let key = |row: u32| photos.source_key[row as usize];
    let measured = |row: u32| {
        let known = known.lock().unwrap_or_else(PoisonError::into_inner);
        known
            .get(&id(row))
            .filter(|own| own.0 == key(row))
            .map(|own| own.1)
    };
    let mut blurred = Vec::new();
    let mut unseen = 0;
    for (n, batch) in others.chunks(BATCH).enumerate() {
        if stop() {
            break;
        }
        memories_scheduler::alive();
        on([n * BATCH, others.len()]);
        let new: Vec<u32> = batch
            .iter()
            .copied()
            .filter(|row| measured(*row).is_none())
            .collect();
        let wanted: Vec<_> = new.iter().map(|row| (id(*row), side)).collect();
        let thumbs = reader.read_many(&wanted);
        let measure = |i: usize| {
            if let Ok(Some(thumb)) = &thumbs[i] {
                let found = is_blurred(sharpness(&unpack(thumb)));
                let mut known = known.lock().unwrap_or_else(PoisonError::into_inner);
                known.insert(id(new[i]), (key(new[i]), found));
            }
        };
        match memories_scheduler::Crew::take(2) {
            Some(crew) => crew.split(new.len(), &measure),
            None => (0..new.len()).for_each(measure),
        }
        for row in batch {
            match measured(*row) {
                Some(true) => blurred.push(*row),
                Some(false) => {}
                None => unseen += 1,
            }
        }
    }
    Spare {
        blurred: lot(&blurred),
        screenshots: lot(&screens),
        videos: lot(&videos),
        unseen,
    }
}

fn is_blurred(sharpness: Option<f32>) -> bool {
    sharpness.is_some_and(|value| value < BLURRED)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Squares of different sizes, smoothed this many times.
    fn squares(blur: usize) -> Image {
        let (width, height) = (256usize, 170usize);
        let bright = |i: usize| (i % width / 23 + i / width / 19).is_multiple_of(2);
        let values = (0..width * height).map(|i| if bright(i) { 200.0 } else { 60.0 });
        let mut values: Vec<f32> = values.collect();
        for _ in 0..blur {
            let old = values.clone();
            for i in width..values.len() - width {
                let sides = old[i - 1] + old[i + 1] + old[i - width] + old[i + width];
                values[i] = (old[i] * 2.0 + sides) / 6.0;
            }
        }
        let mut image = Image::new(width as u32, height as u32);
        for (pixel, value) in image.rgb.as_chunks_mut::<3>().0.iter_mut().zip(values) {
            pixel.fill(value as u8);
        }
        image
    }

    #[test]
    fn blurred_pictures_are_told_from_sharp_ones() {
        let compressed = |image: Image| {
            let size = (image.width, image.height);
            let bytes = memories_codec::image::thumbnails(&image, &[size], None);
            memories_codec::bc1::decode(&bytes[0], size.0, size.1)
        };
        for (blur, expected) in [(0, false), (1, false), (15, true), (30, true)] {
            let value = sharpness(&compressed(squares(blur)));
            assert_eq!(is_blurred(value), expected, "{blur}: {value:?}");
        }
        // Nothing can be said about these.
        assert_eq!(sharpness(&Image::new(256, 170)), None);
        assert_eq!(sharpness(&Image::new(3, 200)), None);
    }

    #[test]
    fn screenshots_are_known_by_their_names() {
        for path in [
            "Pictures/Screenshots/a.jpg",
            "Screenshot_20240101-120000.png",
            "x\\Bildschirmfoto 2024-01-01 um 12.00.00.png",
            "DCIM/IMG_0001.PNG",
        ] {
            assert!(is_screenshot(path, path.ends_with("PNG"), false), "{path}");
        }
        assert!(!is_screenshot("DCIM/IMG_0001.PNG", true, true));
        assert!(!is_screenshot("DCIM/IMG_0001.JPG", false, false));
        assert!(!is_screenshot("Screenshots/2024/beach.jpg", false, false));
    }
}
