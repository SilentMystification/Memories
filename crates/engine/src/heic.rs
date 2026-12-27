//! Who decodes HEIC photos: our own decoder on all processors, or that of the operating system,
//! which can use the graphics card. The latter is not there on every computer, and on some it
//! is slower or shows other colors. So both decode one photo, once, and the better one stays.

use memories_codec::image::{self, Rgba};
use memories_log::info;
use memories_video::Picture;
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::time::{Duration, Instant};

const UNKNOWN: u8 = 0;
const TRYING: u8 = 1;
const OWN: u8 = 2;
const SYSTEM: u8 = 3;

/// Until the program ends: a codec can be installed at any time.
static BEST: AtomicU8 = AtomicU8::new(UNKNOWN);

/// Whether a trial is worth it. `true` only once.
pub fn wants_trial() -> bool {
    let begin = || BEST.compare_exchange(UNKNOWN, TRYING, Relaxed, Relaxed);
    memories_video::HAS_STILLS && begin().is_ok()
}

/// Decodes a photo on both ways, while nobody waits for it.
pub fn compare(file: &[u8], threads: usize, stop: &dyn Fn() -> bool) {
    let start = Instant::now();
    let Ok(own) = image::decode_heic_with(file, threads) else {
        // Another photo may tell more.
        return BEST.store(UNKNOWN, Relaxed);
    };
    let (own, own_time) = (Rgba::from(&own), start.elapsed());
    // The first time, Windows has to load everything.
    let mut best = Duration::MAX;
    for _ in 0..2 {
        let start = Instant::now();
        let picture = match memories_video::still(file.to_vec(), stop) {
            Ok(picture) => picture,
            Err(why) => {
                info!("HEIC photos are decoded by Memories itself: {why}");
                return BEST.store(OWN, Relaxed);
            }
        };
        best = best.min(start.elapsed());
        if let Err(why) = is_same(&own, &picture) {
            info!("HEIC photos are decoded by Memories itself, because Windows shows {why}");
            return BEST.store(OWN, Relaxed);
        }
    }
    let system = best < own_time;
    let who = ["Memories itself", "Windows"][system as usize];
    info!("HEIC photos are decoded by {who}: {own_time:?} here, {best:?} by Windows");
    BEST.store(if system { SYSTEM } else { OWN }, Relaxed);
}

/// Decodes with the system, if that has won.
pub fn by_system(file: &[u8], stop: &dyn Fn() -> bool) -> Option<Rgba> {
    if BEST.load(Relaxed) != SYSTEM {
        return None;
    }
    match memories_video::still(file.to_vec(), stop) {
        Ok(picture) => Some(Rgba {
            width: picture.width,
            height: picture.height,
            pixels: picture.rgba,
        }),
        Err(memories_video::Failure::Cannot(_)) => None,
        Err(memories_video::Failure::NotNow(why)) => {
            if !stop() {
                info!("HEIC photos are decoded by Memories itself from now on: {why}");
                BEST.store(OWN, Relaxed);
            }
            None
        }
    }
}

/// Decoders round differently, and enlarge the colors in their own way, which nobody sees. But
/// nowhere may an area be darker or have another color.
fn is_same(own: &Rgba, other: &Picture) -> Result<(), &'static str> {
    /// Sides of an area, and how much its mean may differ, of 255.
    const AREA: usize = 32;
    const MOST: u64 = 2;
    if (own.width, own.height) != (other.width, other.height) {
        return Err("another size");
    }
    if own.pixels.len() != other.rgba.len() {
        return Err("another amount of pixels");
    }
    let (width, height) = (own.width as usize, own.height as usize);
    for top in (0..height).step_by(AREA * 2) {
        for left in (0..width).step_by(AREA * 2) {
            let (mut a, mut b, mut count) = ([0u64; 3], [0u64; 3], 0);
            for y in top..(top + AREA).min(height) {
                for x in left..(left + AREA).min(width) {
                    let at = (y * width + x) * 4;
                    for c in 0..3 {
                        a[c] += own.pixels[at + c] as u64;
                        b[c] += other.rgba[at + c] as u64;
                    }
                    count += 1;
                }
            }
            if (0..3).any(|c| a[c].abs_diff(b[c]) > MOST * count) {
                return Err("other colors");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_colors_are_noticed_and_rounding_is_not() {
        let own = Rgba {
            width: 100,
            height: 70,
            pixels: (0..100 * 70 * 4).map(|i| (i % 200) as u8 + 20).collect(),
        };
        let other = |change: &dyn Fn(usize, u8) -> u8| Picture {
            width: 100,
            height: 70,
            rgba: own
                .pixels
                .iter()
                .enumerate()
                .map(|(i, v)| change(i, *v))
                .collect(),
        };
        assert_eq!(is_same(&own, &other(&|i, v| v + (i % 3) as u8)), Ok(()));
        assert!(is_same(&own, &other(&|_, v| v + 4)).is_err(), "lighter");
        let red = other(&|i, v| if i % 4 == 0 { v + 9 } else { v });
        assert!(is_same(&own, &red).is_err());
        // Only one corner.
        let corner = other(&|i, v| {
            if i < 30 * 400 && i % 400 < 128 {
                v / 2
            } else {
                v
            }
        });
        assert!(is_same(&own, &corner).is_err());
        let mut turned = other(&|_, v| v);
        (turned.width, turned.height) = (70, 100);
        assert_eq!(is_same(&own, &turned), Err("another size"));
    }
}
