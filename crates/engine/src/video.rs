//! Pictures that stand for videos, and playing them.

use memories_codec::image::{self, Image};
use memories_video::{Ask, Failure, Frames, Next, Picture, Player, Stage};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// How a video can be watched.
#[derive(Debug)]
pub enum Opened {
    /// It ends when this is dropped.
    Here(Player),
    /// The operating system has programs for it.
    Elsewhere(PathBuf),
    Failed(String),
}

/// Opens a video, which does not begin to play yet. `wake` is called for all that is new.
pub(crate) fn open(path: &Path, wake: impl Fn() + Send + Sync + 'static) -> Opened {
    let file = match memories_ingest::open(path) {
        Ok(file) => file,
        Err(error) => return Opened::Failed(error.to_string()),
    };
    let own = path.to_owned();
    // Old cameras make videos of JPEGs, which we decode ourselves on every system. If there
    // is sound, a system that can play it does.
    let frames = memories_video::frames(&file);
    let frames = frames.filter(|frames| !frames.has_sound || !memories_video::CAN_PLAY);
    let player = match frames {
        Some(frames) => Player::start(wake, move |stage| play_pictures(file, &frames, stage)),
        None if memories_video::CAN_PLAY => {
            Player::start(wake, move |stage| memories_video::play(&own, stage))
        }
        None => return Opened::Elsewhere(own),
    };
    player.map_or_else(Opened::Failed, Opened::Here)
}

/// Pictures that are decoded beside each other, before it is time for them. One of 4K takes as
/// long as it is shown.
const AHEAD: usize = 2;

/// Decodes the next pictures while the one before is shown.
#[derive(Default)]
struct Ahead {
    /// By their number, for this many pixels on the longest side.
    ready: Vec<(usize, Option<Picture>)>,
    longest: u32,
}

impl Ahead {
    /// This picture, now. `None` within if it is damaged.
    fn take(&mut self, file: &mut File, places: &[(u64, u32)], number: usize) -> Option<Picture> {
        self.ready.retain(|(own, _)| *own >= number);
        if let Some(at) = self.ready.iter().position(|(own, _)| *own == number) {
            return self.ready.remove(at).1;
        }
        self.ready.clear();
        read(file, *places.get(number)?).and_then(|jpeg| decode(jpeg, self.longest))
    }

    /// Gets those from `first` on ready, if none is.
    fn prepare(&mut self, file: &mut File, places: &[(u64, u32)], first: usize) {
        if !self.ready.is_empty() {
            return;
        }
        let some = places.iter().enumerate().skip(first).take(AHEAD);
        let jpegs = some.map(|(number, place)| (number, read(file, *place)));
        type Slot = Mutex<(usize, Option<Vec<u8>>, Option<Picture>)>;
        let slots: Vec<Slot> = jpegs
            .map(|(number, jpeg)| Mutex::new((number, jpeg, None)))
            .collect();
        memories_scheduler::split(AHEAD, slots.len(), &|i| {
            let mut slot = slots[i].lock().unwrap_or_else(PoisonError::into_inner);
            slot.2 = slot.1.take().and_then(|jpeg| decode(jpeg, self.longest));
        });
        let done = slots.into_iter().map(|slot| {
            let (number, _, picture) = slot.into_inner().unwrap_or_else(PoisonError::into_inner);
            (number, picture)
        });
        self.ready = done.collect();
    }
}

/// Shows one JPEG after the other, at the right time. Leaves out those it is too late for.
fn play_pictures(mut file: File, frames: &Frames, stage: &mut Stage) -> Result<(), String> {
    let duration = frames.time(frames.places.len());
    stage.tell(|state| {
        state.duration = duration;
        state.decoder = "our own decoder";
    });
    let mut ahead = Ahead {
        longest: frames.width.max(frames.height),
        ..Default::default()
    };
    // The time in the video at a moment on the clock, while it plays.
    let mut since: Option<(Instant, u32)> = None;
    let mut position = 0;
    let mut shown = None;
    loop {
        if let Some((start, from)) = since {
            position = from.saturating_add(start.elapsed().as_millis().min(1 << 31) as u32);
            if position >= duration {
                (position, since) = (duration, None);
                stage.tell(|state| (state.playing, state.ended) = (false, true));
            }
        }
        let number = frames.at(position);
        if shown != Some((number, ahead.longest)) {
            // One that is damaged is left out, as long as there are others.
            if let Some(picture) = ahead.take(&mut file, &frames.places, number) {
                stage.show(picture);
            } else if shown.is_none() && frames.places.len() == 1 {
                return Err("there are no pictures in it".into());
            }
            shown = Some((number, ahead.longest));
        }
        stage.tell(|state| state.position = position);
        if since.is_some() {
            ahead.prepare(&mut file, &frames.places, number + 1);
        }
        let wait = match since {
            None => Duration::from_secs(3600),
            Some((start, from)) => {
                let next = frames.time(number + 1).min(duration).saturating_sub(from);
                let next = Duration::from_millis(next as u64);
                next.saturating_sub(start.elapsed())
                    .max(Duration::from_millis(1))
            }
        };
        match stage.next(wait) {
            Next::End => return Ok(()),
            Next::Time => {}
            Next::Ask(Ask::Play(on)) => {
                since = on.then(|| (Instant::now(), position));
                stage.tell(|state| {
                    state.playing = on;
                    state.ended &= !on;
                });
            }
            Next::Ask(Ask::Seek(at)) => {
                position = at.min(duration);
                since = since.map(|_| (Instant::now(), position));
                stage.tell(|state| state.ended = false);
            }
            Next::Ask(Ask::Longest(new)) => {
                ahead = Ahead {
                    longest: new.max(16),
                    ..Default::default()
                };
            }
            Next::Ask(Ask::Volume(_) | Ask::Pixels) => {}
        }
    }
}

fn read(file: &mut File, (at, length): (u64, u32)) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut jpeg = Vec::new();
    file.take(length.into()).read_to_end(&mut jpeg).ok()?;
    Some(jpeg)
}

fn decode(jpeg: Vec<u8>, longest: u32) -> Option<Picture> {
    // A little fewer pixels cannot be seen, and take a quarter of the time where the next
    // size is twice as large.
    let enough = longest - longest / 20;
    let image = image::decode_rgba(&with_tables(jpeg), enough).ok()?;
    Some(Picture {
        width: image.width,
        height: image.height,
        rgba: image.pixels,
    })
}

/// A picture out of a video, upright. Its longest side has about `longest` pixels, or as
/// many as there are. The error says why there is none.
/// See [`memories_video::picture`] for `stop`.
pub(crate) fn poster(path: &Path, longest: u32, stop: &dyn Fn() -> bool) -> Result<Image, Failure> {
    let file = memories_ingest::open(path).map_err(|error| error.to_string())?;
    let jpeg = |after| {
        let jpeg = memories_video::jpeg_frame(&file, after)?;
        // Cameras may leave out what all of their pictures have in common.
        let image = image::decode_reduced(&with_tables(jpeg), longest);
        Some(image.map_err(|error| Failure::Cannot(error.to_string())))
    };
    if let Some(first) = jpeg(0) {
        let dark = |image: &Image| memories_video::is_dark(image.rgb.as_chunks::<3>().0);
        if !first.as_ref().map_or(true, dark) {
            return first;
        }
        let later = jpeg(memories_video::LATER).and_then(Result::ok);
        return later.filter(|image| !dark(image)).map_or(first, Ok);
    }
    let picture = memories_video::picture(path, longest, stop)?;
    let pixels = picture.rgba.as_chunks::<4>().0.iter();
    let mut image = Image::new(picture.width, picture.height);
    image.rgb = pixels.flat_map(|&[r, g, b, _]| [r, g, b]).collect();
    Ok(image)
}

/// Shown for a video of which there is no picture: a sign on gray.
pub(crate) fn placeholder((width, height): (u32, u32), longest: u32) -> Image {
    const GROUND: [f32; 3] = [44.0, 47.0, 54.0];
    const SIGN: [f32; 3] = [150.0, 155.0, 165.0];
    let (w, h) = (width.max(1), height.max(1));
    let most = w.max(h);
    let by = longest.min(most) as f64 / most as f64;
    let fit = |side: u32| ((side as f64 * by).round() as u32).max(1);
    let mut out = Image::new(fit(w), fit(h));
    let (w, h) = (out.width as f32, out.height as f32);
    // A triangle that points to the right, around the middle.
    let size = w.min(h) * 0.17;
    let pixels = out.rgb.as_chunks_mut::<3>().0.iter_mut();
    for (i, pixel) in pixels.enumerate() {
        let x = (i as u32 % out.width) as f32 + 0.5 - w / 2.0;
        let y = (i as u32 / out.width) as f32 + 0.5 - h / 2.0;
        // Distance to the two edges that lie at an angle, and to the upright one.
        let slanted = (x + 2.0 * (y.abs()) * 0.866 - 1.3 * size) / 2.0;
        let away = slanted.max(-x - 0.8 * size);
        let inside = (0.5 - away).clamp(0.0, 1.0);
        *pixel = std::array::from_fn(|c| (GROUND[c] + (SIGN[c] - GROUND[c]) * inside) as u8);
    }
    out
}

/// The Huffman tables that a JPEG in an AVI file may leave out, because they are the usual
/// ones of the standard.
fn with_tables(jpeg: Vec<u8>) -> Vec<u8> {
    let mut at = 2;
    let start = loop {
        match jpeg.get(at..at + 4) {
            Some([0xFF, 0xC4, ..]) | None => return jpeg,
            Some([0xFF, 0xDA, ..]) => break at,
            Some(&[0xFF, _, high, low]) => at += 2 + u16::from_be_bytes([high, low]) as usize,
            _ => return jpeg,
        }
    };
    [&jpeg[..start], &usual_tables(), &jpeg[start..]].concat()
}

/// Annex K.3 of the standard, as one segment.
fn usual_tables() -> Vec<u8> {
    const COUNTS: [(u8, [u8; 16]); 4] = [
        (0x00, [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0]),
        (0x01, [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0]),
        (0x10, [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7D]),
        (0x11, [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77]),
    ];
    /// The first ones in their order. The others follow by their value.
    const LIGHT: [u8; 38] = [
        0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61,
        0x07, 0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xA1, 0x08, 0x23, 0x42, 0xB1, 0xC1, 0x15, 0x52,
        0xD1, 0xF0, 0x24, 0x33, 0x62, 0x72, 0x82, 0x09,
    ];
    const COLOR: [u8; 43] = [
        0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61,
        0x71, 0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xA1, 0xB1, 0xC1, 0x09, 0x23, 0x33,
        0x52, 0xF0, 0x15, 0x62, 0x72, 0xD1, 0x0A, 0x16, 0x24, 0x34, 0xE1, 0x25, 0xF1,
    ];
    let mut out = Vec::new();
    for (table, counts) in COUNTS {
        out.push(table);
        out.extend(counts);
        let first: &[u8] = match table {
            0x10 => &LIGHT,
            0x11 => &COLOR,
            _ => {
                out.extend(0..12);
                continue;
            }
        };
        out.extend(first);
        let rest = (0..=0xFA).filter(|value| (1..=10).contains(&(value & 15)));
        out.extend(rest.filter(|value| !first.contains(value)));
    }
    let length = (out.len() as u16 + 2).to_be_bytes();
    [&[0xFF, 0xC4], &length[..], &out].concat()
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_testkit::photo::{jpeg, JpegSpec};
    use memories_testkit::video::avi;
    use memories_video::Frame;

    /// Leaves out the segments with this name.
    fn without(jpeg: &[u8], name: u8) -> Vec<u8> {
        let mut out = jpeg[..2].to_vec();
        let mut at = 2;
        while jpeg[at + 1] != 0xDA {
            let length = u16::from_be_bytes([jpeg[at + 2], jpeg[at + 3]]) as usize + 2;
            if jpeg[at + 1] != name {
                out.extend(&jpeg[at..at + length]);
            }
            at += length;
        }
        out.extend(&jpeg[at..]);
        out
    }

    #[test]
    fn pictures_without_tables_look_the_same() {
        let whole = jpeg(&JpegSpec {
            width: 160,
            height: 120,
            ..Default::default()
        });
        let expected = image::decode(&whole).unwrap();
        let short = without(&whole, 0xC4);
        assert!(short.len() + 400 < whole.len());
        assert_eq!(image::decode(&with_tables(short)).unwrap(), expected);
        assert_eq!(with_tables(whole.clone()), whole);
        with_tables(vec![0xFF, 0xD8, 0xFF]);
    }

    #[test]
    fn the_first_picture_stands_for_a_video_unless_it_is_black() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.avi");
        let picture = |seed| {
            jpeg(&JpegSpec {
                width: 160,
                height: 120,
                seed,
                ..Default::default()
            })
        };
        let pictures = [1, 2, 3, 4].map(picture);
        std::fs::write(&path, avi(&pictures, [160, 120], 500)).unwrap();
        let poster_is = |jpeg: &[u8]| {
            let expected = image::decode(jpeg).unwrap();
            assert_eq!(poster(&path, 160, &|| false).unwrap(), expected);
        };
        poster_is(&pictures[0]);
        // Half a second each, so the one after a second is the third.
        let black = memories_codec::encode::jpeg(&Image::new(160, 120), 90, None).unwrap();
        let begins_black = [&black, &black, &pictures[2], &pictures[3]].map(Vec::clone);
        std::fs::write(&path, avi(&begins_black, [160, 120], 500)).unwrap();
        poster_is(&pictures[2]);
        let all_black = [&black; 4].map(Vec::clone);
        std::fs::write(&path, avi(&all_black, [160, 120], 500)).unwrap();
        poster_is(&black);
        assert!(poster(&dir.path().join("none.avi"), 160, &|| false).is_err());
    }

    #[test]
    fn a_sign_stands_for_what_cannot_be_shown() {
        let image = placeholder((1920, 1080), 512);
        assert_eq!((image.width, image.height), (512, 288));
        let at = |x: u32, y: u32| image.rgb[((y * 512 + x) * 3) as usize];
        assert_eq!((at(0, 0), at(256, 144), at(511, 144)), (44, 150, 44));
        for size in [(0, 0), (1, 1), (1, 9000)] {
            assert!(placeholder(size, 512).width > 0);
        }
    }

    #[test]
    fn a_video_of_jpegs_plays_in_time() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.avi");
        let pictures = [1, 2, 3, 4].map(|seed| {
            jpeg(&JpegSpec {
                width: 160,
                height: 120,
                seed,
                ..Default::default()
            })
        });
        std::fs::write(&path, avi(&pictures, [160, 120], 100)).unwrap();
        let before = std::fs::read(&path).unwrap();
        let Opened::Here(player) = open(&path, || {}) else {
            panic!("it can be played everywhere");
        };
        let until = |what: &str, done: &dyn Fn(&memories_video::State) -> bool| {
            let start = Instant::now();
            while !player.state().is_some_and(|state| done(&state)) {
                let state = player.state();
                assert!(
                    start.elapsed() < Duration::from_secs(20),
                    "{what}: {state:?}"
                );
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        // Windows decodes a little differently.
        let shows = |i: usize, longest: u32| {
            let expected = image::decode_rgba(&pictures[i], longest).unwrap();
            let start = Instant::now();
            loop {
                let picture = player.picture();
                let same = picture.is_some_and(|picture| {
                    let Frame::Pixels(picture) = picture else {
                        panic!("nobody has asked for that");
                    };
                    let pairs = picture.rgba.iter().zip(&expected.pixels);
                    let apart: u64 = pairs.map(|(a, b)| a.abs_diff(*b) as u64).sum();
                    picture.width == longest && apart < 3 * expected.pixels.len() as u64
                });
                if same {
                    return;
                }
                assert!(start.elapsed() < Duration::from_secs(20), "picture {i}");
                std::thread::sleep(Duration::from_millis(1));
            }
        };
        until("the length", &|state| state.duration == 400);
        shows(0, 160);
        player.ask(Ask::Seek(250));
        shows(2, 160);
        player.ask(Ask::Longest(80));
        shows(2, 80);
        player.ask(Ask::Longest(160));
        player.ask(Ask::Seek(0));
        shows(0, 160);
        let start = Instant::now();
        player.ask(Ask::Play(true));
        until("the end", &|state| state.ended && !state.playing);
        assert!(start.elapsed() >= Duration::from_millis(390));
        until("the end", &|state| state.position >= 400);
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}
