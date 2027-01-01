//! Matroska and WebM: elements with a number and a length, and others in them.

use crate::source::Source;
use crate::{Info, Taken};
use std::io::{Read, Seek};

const SEGMENT: u32 = 0x1853_8067;
const ABOUT: u32 = 0x1549_A966;
const TRACKS: u32 = 0x1654_AE6B;
const PICTURES: u32 = 0x1F43_B675;
/// What is looked through before the pictures, or after them.
const MOST_PARTS: usize = 4096;
/// Seconds from 1970 to 2001.
const START: i64 = 978_307_200;

/// Number, and where its content begins and ends. The end is unknown while a file is written.
fn element(data: &[u8]) -> Option<(u32, usize, Option<u64>)> {
    let first = *data.first()?;
    let count = first.leading_zeros() as usize + 1;
    let id = data.get(..count).filter(|_| count <= 4)?;
    let id = id.iter().fold(0, |n, b| n << 8 | *b as u32);
    let first = *data.get(count)?;
    let more = first.leading_zeros() as usize + 1;
    let size = data.get(count..count + more).filter(|_| more <= 8)?;
    let size = size.iter().fold(0u64, |n, b| n << 8 | *b as u64) & !(1 << (7 * more));
    let unknown = size == (1 << (7 * more)) - 1;
    Some((id, count + more, (!unknown).then_some(size)))
}

/// Calls `found` for each element in there.
fn each<'a>(mut data: &'a [u8], mut found: impl FnMut(u32, &'a [u8])) {
    while let Some((id, start, size)) = element(data) {
        let size = size.and_then(|size| usize::try_from(size).ok());
        let end = size.and_then(|size| start.checked_add(size));
        let Some(content) = end.and_then(|end| data.get(start..end)) else {
            return;
        };
        found(id, content);
        data = &data[start + content.len()..];
    }
}

fn number(data: &[u8]) -> u64 {
    data.iter().take(8).fold(0, |n, b| n << 8 | *b as u64)
}

fn float(data: &[u8]) -> f64 {
    match data.len() {
        4 => f32::from_bits(number(data) as u32).into(),
        8 => f64::from_bits(number(data)),
        _ => 0.0,
    }
}

pub fn is(head: &[u8]) -> bool {
    head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3])
}

pub fn read<R: Read + Seek>(file: &mut Source<R>) -> Option<Info> {
    let (_, start, size) = element(&file.up_to(0, 16))?;
    let mut at = start as u64 + size?;
    let mut out = Info::default();
    let (mut has_about, mut has_tracks) = (false, false);
    for _ in 0..MOST_PARTS {
        let Some((id, start, size)) = element(&file.up_to(at, 16)) else {
            break;
        };
        let start = at.checked_add(start as u64)?;
        match id {
            // All others are in here.
            SEGMENT => {
                at = start;
                continue;
            }
            ABOUT => {
                about(&file.up_to(start, size? as usize), &mut out);
                has_about = true;
            }
            TRACKS => {
                tracks(&file.up_to(start, size? as usize), &mut out);
                has_tracks = true;
            }
            // There is nothing new after them, in nearly all files.
            PICTURES if has_about && has_tracks => break,
            _ => {}
        }
        let Some(size) = size else { break };
        at = start.checked_add(size)?;
    }
    has_tracks.then_some(out)
}

fn about(data: &[u8], out: &mut Info) {
    let (mut scale, mut duration) = (1_000_000, 0.0);
    each(data, |id, data| match id {
        0x2A_D7B1 => scale = number(data),
        0x4489 => duration = float(data),
        0x4461 => {
            let seconds = number(data) as i64 / 1_000_000_000;
            out.taken = Some(Taken::World(seconds + START)).filter(|_| seconds > 0);
        }
        _ => {}
    });
    out.duration = (duration * scale as f64 / 1e6) as u32;
}

fn tracks(data: &[u8], out: &mut Info) {
    each(data, |_, track| {
        let (mut size, mut shown, mut kind) = ([0; 2], [0; 2], 0);
        let (mut unit, mut roll) = (0, 0.0);
        each(track, |id, data| match id {
            0x83 => kind = number(data),
            0xE0 => each(data, |id, data| match id {
                0xB0 => size[0] = number(data),
                0xBA => size[1] = number(data),
                0x54B0 => shown[0] = number(data),
                0x54BA => shown[1] = number(data),
                0x54B2 => unit = number(data),
                0x7670 => each(data, |id, data| {
                    if id == 0x7675 {
                        roll = float(data);
                    }
                }),
                _ => {}
            }),
            _ => {}
        });
        if kind != 1 || out.width > 0 {
            return;
        }
        // Numbers of pixels, or else only a shape.
        if unit == 0 && shown[0] > 0 && shown[1] > 0 {
            size = shown;
        }
        let [width, height] = size.map(|side| side.min(1 << 16) as u32);
        // Against the clock.
        out.rotation = (((-roll / 90.0).round() as i64).rem_euclid(4) * 90) as u16;
        (out.width, out.height) = match out.rotation % 180 {
            0 => (width, height),
            _ => (height, width),
        };
    });
}
