//! MPG, VOB and MOD: packs of MPEG-1 and MPEG-2, and its pictures alone. And DV.

use crate::source::{at, be32, find, Source};
use crate::{time, Info, Taken};
use std::io::{Read, Seek};

const HEAD: usize = 1 << 20;
const TAIL: usize = 1 << 20;

pub fn is(head: &[u8]) -> bool {
    matches!(head.get(..4), Some([0, 0, 1, 0xBA | 0xB3]))
}

/// As shown, and bits in a second.
pub(crate) fn sequence(data: &[u8]) -> Option<([u32; 2], u32)> {
    let start = find(data, &[0, 0, 1, 0xB3])? + 4;
    let head = be32(data, start)?;
    let [width, height] = [head >> 20, head >> 8 & 0xFFF];
    if width == 0 || height == 0 {
        return None;
    }
    // The newer kind has another number after it, and says the shape of the whole picture.
    let rest = &data[start..data.len().min(start + 300)];
    let extended = find(rest, &[0, 0, 1, 0xB5]).is_some();
    let shape = match head >> 4 & 15 {
        2 if extended => Some((4, 3)),
        3 if extended => Some((16, 9)),
        _ => None,
    };
    // Pixels of old cameras are not square.
    let width = match shape {
        Some((a, b)) if height <= 576 => (height * a + b / 2) / b,
        _ => width,
    };
    let rate = be32(data, start + 4)? >> 14;
    Some(([width, height], rate.saturating_mul(400)))
}

/// Times of packets with pictures, in 90 000 parts of a second.
fn times(data: &[u8]) -> impl Iterator<Item = u64> + '_ {
    let starts = data.windows(4).enumerate();
    let starts = starts.filter(|(_, b)| b[..3] == [0, 0, 1] && (0xE0..=0xEF).contains(&b[3]));
    starts.filter_map(|(start, _)| {
        let mut place = start + 6;
        let mark = *data.get(place)?;
        if mark & 0xC0 == 0x80 {
            // MPEG-2 has flags.
            if data.get(place + 1)? & 0x80 == 0 {
                return None;
            }
            place += 3;
        } else {
            // MPEG-1 has bytes that fill, and perhaps the size of a buffer.
            place += data[place..].iter().take(16).position(|b| *b != 0xFF)?;
            if data.get(place)? & 0xC0 == 0x40 {
                place += 2;
            }
            if data.get(place)? & 0xE0 != 0x20 {
                return None;
            }
        }
        let [a, b, c, d, e] = at(data, place)?.map(u64::from);
        Some((a >> 1 & 7) << 30 | b << 22 | (c >> 1) << 15 | d << 7 | e >> 1)
    })
}

pub fn read<R: Read + Seek>(file: &mut Source<R>) -> Option<Info> {
    let head = file.up_to(0, HEAD);
    let ([width, height], rate) = sequence(&head)?;
    let tail = file.up_to(file.length.saturating_sub(TAIL as u64), TAIL);
    let first = times(&head).next();
    let last = times(&tail).max();
    let length = first.zip(last).map(|(a, b)| b.saturating_sub(a) / 90);
    // Pictures alone have no time. This number of theirs can mean that it is not known.
    let guess = || match rate {
        0 | 0x3FFFF.. if rate == 0 || rate >= 0x3FFFF * 400 => 0,
        rate => file.length * 8000 / rate as u64,
    };
    Some(Info {
        width,
        height,
        duration: length.unwrap_or_else(guess).min(u32::MAX.into()) as u32,
        ..Default::default()
    })
}

/// Blocks of 80 bytes.
pub fn is_dv(head: &[u8]) -> bool {
    matches!(head.get(..4), Some([0x1F, 0x07, 0x00, 0x3F | 0xBF]))
}

pub fn read_dv<R: Read + Seek>(file: &mut Source<R>) -> Option<Info> {
    let head = file.up_to(0, 144_000);
    let is_pal = head.get(3)? & 0x80 != 0;
    let (size, height, rate) = match is_pal {
        true => (144_000, 576, 25_000),
        false => (120_000, 480, 29_970),
    };
    let wide = packs(&head).find(|pack| pack[0] == 0x61);
    let wide = wide.is_some_and(|pack| matches!(pack[2] & 7, 2 | 7));
    let width = if wide {
        height * 16 / 9
    } else {
        height * 4 / 3
    };
    let pictures = file.length / size;
    Some(Info {
        width,
        height,
        duration: (pictures * 1_000_000 / rate).min(u32::MAX.into()) as u32,
        taken: recorded(&head).map(Taken::Local),
        ..Default::default()
    })
}

/// Small notes that come with the pictures.
fn packs(frame: &[u8]) -> impl Iterator<Item = [u8; 5]> + '_ {
    let blocks = frame.as_chunks::<80>().0.iter();
    let blocks = blocks.filter(|block| matches!(block[0] >> 5, 1 | 2));
    blocks.flat_map(|block| {
        let (start, step, count) = match block[0] >> 5 {
            // Each has a number of three bytes before it, or there is only one way to put them.
            1 => (6, 8, 6),
            _ => (3, 5, 15),
        };
        (0..count).filter_map(move |i| at(block, start + i * step))
    })
}

/// When the camera made this picture.
fn recorded(frame: &[u8]) -> Option<i64> {
    let digits = |byte: u8, most: u8| {
        let (tens, ones) = (byte >> 4 & most, byte & 15);
        (ones < 10).then_some(tens as i64 * 10 + ones as i64)
    };
    let date = packs(frame).find(|pack| pack[0] == 0x62 && pack[1..] != [0xFF; 4])?;
    let clock = packs(frame).find(|pack| pack[0] == 0x63 && pack[1..] != [0xFF; 4])?;
    let year = digits(date[4], 15)?;
    // Other years stand for a clock that was never set.
    let year = match year {
        90..=99 => 1900 + year,
        0..50 => 2000 + year,
        _ => return None,
    };
    time::seconds([
        year,
        digits(date[3], 1)?,
        digits(date[2], 3)?,
        digits(clock[4], 3)?,
        digits(clock[3], 7)?,
        digits(clock[2], 7)?,
    ])
}
