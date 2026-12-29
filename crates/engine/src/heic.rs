//! Who decodes HEIC photos: the video decoder of the graphics card, or our own decoder on all
//! processors. The first is not possible with each card and file, and on some it may be slower.
//! So both decode one photo, once, and the better one stays. How H.265 is decoded is laid down
//! exactly, so any other difference than rounding is an error, and then the card is not used.

use memories_codec::image::{self, Rgba};
use memories_log::{info, warn};
use memories_video::heif::Planes;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// By how much to reduce a picture of a size. Doing it together with the last step of decoding
/// saves writing hundreds of megabytes that are read only once.
pub type Divisor<'a> = &'a dyn Fn([u32; 2]) -> u32;

const UNKNOWN: u8 = 0;
const TRYING: u8 = 1;
const OWN: u8 = 2;
const CARD: u8 = 3;

/// Until the program ends: a driver can be renewed at any time.
static BEST: AtomicU8 = AtomicU8::new(UNKNOWN);
/// Photos that were no use for a trial.
static TRIALS: AtomicU8 = AtomicU8::new(0);
const MOST_TRIALS: u8 = 20;

/// The card has shown something else than our decoder, or does not answer.
static WRONG: AtomicBool = AtomicBool::new(false);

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
    // The first time, the driver has to load everything.
    let mut best = Duration::MAX;
    for _ in 0..2 {
        let start = Instant::now();
        let made = memories_video::still(file.to_vec(), stop);
        let other = match made.map(|planes| converted(&planes, 1)) {
            Ok(other) => other,
            // That is about this photo only. Another one may be of a usual kind.
            Err(memories_video::Failure::Cannot(why)) => {
                info!("a HEIC photo is not for the graphics card: {why}");
                let more = TRIALS.fetch_add(1, Relaxed) < MOST_TRIALS;
                return BEST.store(if more { UNKNOWN } else { OWN }, Relaxed);
            }
            Err(why) => {
                info!("HEIC photos are decoded by the processor: {why}");
                WRONG.store(!stop(), Relaxed);
                return BEST.store(OWN, Relaxed);
            }
        };
        best = best.min(start.elapsed());
        if let Err(why) = is_same(&own, other.as_ref()) {
            warn!(
                "HEIC photos are decoded by the processor, because the graphics card shows {why}"
            );
            WRONG.store(true, Relaxed);
            return BEST.store(OWN, Relaxed);
        }
    }
    let card = best < own_time;
    let who = ["the processor", "the graphics card"][card as usize];
    info!("HEIC photos are decoded by {who}: {best:?} on the card, {own_time:?} on the processor");
    BEST.store(if card { CARD } else { OWN }, Relaxed);
}

/// Makes a picture of what the card has decoded, on all processors if they are free.
fn converted(planes: &Planes, divisor: u32) -> Option<Rgba> {
    /// Rows of the result in one part. An even number, because two rows share their colors.
    const ROWS: usize = 32;
    let [width, height] = planes.size();
    if !planes.is_whole() {
        return None;
    }
    let [across, down] = [width, height].map(|side| (side / divisor).max(1));
    let mut pixels = vec![0; across as usize * down as usize * 4];
    let parts: Vec<Mutex<&mut [u8]>> = pixels
        .chunks_mut(across as usize * 4 * ROWS)
        .map(Mutex::new)
        .collect();
    let work = |i: usize| {
        let mut part = parts[i].lock().unwrap_or_else(PoisonError::into_inner);
        if divisor == 1 {
            return planes.rows(i * ROWS, &mut part);
        }
        // Small enough to stay in the cache of the processor.
        let first = i as u32 * ROWS as u32 * divisor;
        let end = match i + 1 == parts.len() {
            true => height,
            false => first + ROWS as u32 * divisor,
        };
        let mut large = Rgba {
            width,
            height: end - first,
            pixels: vec![0; width as usize * (end - first) as usize * 4],
        };
        planes.rows(first as usize, &mut large.pixels);
        let small = large.reduced(divisor, &|count, run| (0..count).for_each(run));
        part.copy_from_slice(&small.pixels);
    };
    match memories_scheduler::Crew::take(2) {
        Some(crew) => crew.split(parts.len(), &work),
        None => (0..parts.len()).for_each(work),
    }
    drop(parts);
    Some(Rgba {
        width: across,
        height: down,
        pixels,
    })
}

/// Decodes with the graphics card, if that has won.
pub fn by_card(file: &[u8], divisor: Divisor, stop: &dyn Fn() -> bool) -> Option<Rgba> {
    if BEST.load(Relaxed) != CARD {
        return None;
    }
    match memories_video::still(file.to_vec(), stop) {
        Ok(planes) => converted(&planes, divisor(planes.size())),
        Err(memories_video::Failure::Cannot(_)) => None,
        Err(memories_video::Failure::NotNow(why)) => {
            if !stop() {
                info!("HEIC photos are decoded by the processor from now on: {why}");
                BEST.store(OWN, Relaxed);
                WRONG.store(true, Relaxed);
            }
            None
        }
    }
}

/// A photo that our decoder does not know, such as those of the encoder of Windows on some
/// cards. Nothing can be compared then, but otherwise it would count as unreadable.
pub fn rescued(file: &[u8], divisor: Divisor, stop: &dyn Fn() -> bool) -> Option<Rgba> {
    if !memories_video::HAS_STILLS || !image::is_heic(file) || WRONG.load(Relaxed) {
        return None;
    }
    let planes = memories_video::still(file.to_vec(), stop).ok()?;
    converted(&planes, divisor(planes.size()))
}

/// Colors can be rounded in another way, and nothing else.
fn is_same(own: &Rgba, other: Option<&Rgba>) -> Result<(), &'static str> {
    const MOST: u8 = 2;
    let other = other.ok_or("only a part of it")?;
    if (own.width, own.height) != (other.width, other.height) {
        return Err("another size");
    }
    let same = own.pixels.len() == other.pixels.len();
    let mut all = own.pixels.iter().zip(&other.pixels);
    match same && all.all(|(a, b)| a.abs_diff(*b) <= MOST) {
        true => Ok(()),
        false => Err("something else"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_video::heif::Heif;

    const TILES: &[u8] = include_bytes!("../../codec/tests/data/tiles.heic");

    /// What the card would give for a file, made by our own decoder.
    fn planes(file: &[u8]) -> Planes {
        let heif = Heif::read(file).unwrap();
        let tiles = image::heic_planes(file).unwrap();
        assert_eq!(tiles.len(), heif.tiles.len());
        let [w, h] = heif.tile.map(|side| side as usize);
        let (stride, lines) = (heif.columns as usize * w, heif.rows as usize * h);
        let mut data = vec![0; stride * lines * 3 / 2];
        for (i, tile) in tiles.iter().enumerate() {
            let (left, top) = (i % heif.columns as usize * w, i / heif.columns as usize * h);
            let (light, both) = tile.split_at(w * h);
            let (blue, red) = both.split_at(w * h / 4);
            for y in 0..h {
                data[(top + y) * stride + left..][..w].copy_from_slice(&light[y * w..][..w]);
            }
            for y in 0..h / 2 {
                let out = &mut data[(lines + top / 2 + y) * stride + left..][..w];
                for x in 0..w / 2 {
                    out[x * 2] = blue[y * w / 2 + x];
                    out[x * 2 + 1] = red[y * w / 2 + x];
                }
            }
        }
        Planes {
            width: heif.width,
            height: heif.height,
            stride,
            lines,
            data,
            colors: heif.colors,
            turns: heif.turns,
        }
    }

    /// How the file is taken apart, cut, turned and colored is the same as in our decoder,
    /// which was compared with the library that most programs use.
    #[test]
    fn a_photo_of_tiles_is_put_together_in_the_same_way() {
        let turn = TILES.windows(4).position(|name| name == b"irot").unwrap() + 4;
        for turns in 0..4 {
            let mut file = TILES.to_vec();
            file[turn] = turns;
            let own = Rgba::from(&image::decode(&file).unwrap());
            let other = converted(&planes(&file), 1).unwrap();
            assert_eq!((own.width, own.height), (other.width, other.height));
            assert!(own.pixels == other.pixels, "{turns} turns");
        }
    }

    /// Both halves are decoded beside each other, and end up where they belong.
    #[test]
    fn a_card_shows_the_same_as_our_decoder() {
        let own = Rgba::from(&image::decode(TILES).unwrap());
        for card in [None, memories_gpu::Gpu::for_test().map(|gpu| card(&gpu))] {
            memories_video::draw_with(card);
            match memories_video::still(TILES.to_vec(), &|| false) {
                Ok(planes) => assert_eq!(is_same(&own, converted(&planes, 1).as_ref()), Ok(())),
                // Many know no pictures as small as these.
                Err(why) => eprintln!("SKIPPED on {card:?}: {why}"),
            }
        }
        memories_video::draw_with(None);
    }

    /// Our decoder knows no pictures that consist of several parts themselves.
    #[test]
    fn the_card_helps_with_what_our_decoder_does_not_know() {
        const SPLIT: &[u8] = include_bytes!("../../codec/tests/data/split.heic");
        assert!(image::decode(SPLIT).is_err(), "it needs no help any more");
        let Some(half) = rescued(SPLIT, &|_| 2, &|| false) else {
            return eprintln!("SKIPPED: no card that knows H.265");
        };
        assert_eq!([half.width, half.height], [320, 240]);
        // Squares of 64 pixels in turn are dark and bright red.
        let red = |x: usize, y: usize| half.pixels[(y * 320 + x) * 4];
        assert!((40..80).contains(&red(16, 16)), "{}", red(16, 16));
        assert!((160..200).contains(&red(48, 16)), "{}", red(48, 16));
        assert!((160..200).contains(&red(16, 176)), "{}", red(16, 176));
        assert!(rescued(b"no photo", &|_| 1, &|| false).is_none());
    }

    fn card(gpu: &memories_gpu::Gpu) -> memories_video::Card {
        memories_video::Card {
            vendor: gpu.info.vendor,
            device: gpu.info.device,
        }
    }

    /// Reducing it part by part, as it is converted, changes nothing.
    #[test]
    fn it_is_reduced_while_it_is_converted() {
        let planes = planes(TILES);
        let whole = converted(&planes, 1).unwrap();
        for divisor in [2, 3, 4, 64, 1000] {
            let own = whole.reduced(divisor, &|count, run| (0..count).for_each(run));
            assert_eq!(converted(&planes, divisor).unwrap(), own, "by {divisor}");
        }
    }

    #[test]
    fn errors_are_noticed_and_rounding_is_not() {
        let own = converted(&planes(TILES), 1).unwrap();
        let mut other = own.clone();
        other.pixels.iter_mut().step_by(7).for_each(|v| *v ^= 1);
        assert_eq!(is_same(&own, Some(&other)), Ok(()));
        other.pixels[4001] = other.pixels[4001].wrapping_add(90);
        assert!(is_same(&own, Some(&other)).is_err());
        assert!(is_same(&own, None).is_err());
        other = own.clone();
        (other.width, other.height) = (own.height, own.width);
        assert_eq!(is_same(&own, Some(&other)), Err("another size"));
    }
}
