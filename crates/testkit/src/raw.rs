//! Files built like RAW files of cameras, with noise instead of sensor data.

use crate::Rng;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// Nikon, Sony, DNG: the large preview is in a directory of its own kind.
    Tiff,
    /// Canon CR2: the large preview is a strip of the first directory.
    Strip,
    /// Panasonic: the whole preview is the value of one entry.
    Panasonic,
    Fujifilm,
    /// Canon CR3: nothing but a search finds it.
    Cr3,
}

impl Layout {
    pub const ALL: [Self; 5] = [
        Self::Tiff,
        Self::Strip,
        Self::Panasonic,
        Self::Fujifilm,
        Self::Cr3,
    ];
}

/// Tag, type, count, value.
type Entry = (u16, u16, u32, u32);

fn directory(entries: &[Entry], next: u32) -> Vec<u8> {
    let mut out = (entries.len() as u16).to_le_bytes().to_vec();
    for (tag, kind, count, value) in entries {
        out.extend(tag.to_le_bytes());
        out.extend(kind.to_le_bytes());
        out.extend(count.to_le_bytes());
        out.extend(value.to_le_bytes());
    }
    out.extend(next.to_le_bytes());
    out
}

/// A RAW file taken 2024-06-03 12:30:05 with a "Raw One".
pub fn file(layout: Layout, small: &[u8], large: &[u8], orientation: u16) -> Vec<u8> {
    // The pictures follow at fixed places, with noise after them.
    const TEXT: u32 = 600;
    const SMALL: u32 = 1024;
    let large_at = SMALL + small.len() as u32 + 100;
    let noise = |out: &mut Vec<u8>| {
        let mut rng = Rng(small.len() as u64);
        out.extend((0..5000).flat_map(|_| rng.next_u64().to_le_bytes()));
    };
    let place = |out: &mut Vec<u8>| {
        out.resize(SMALL as usize, 0);
        out.extend(small);
        out.resize(large_at as usize, 0);
        out.extend(large);
        noise(out);
    };
    let (short, long) = (3, 4);
    let common = [
        (0x0110, 2, 8, TEXT),
        (0x0112, short, 1, orientation.into()),
        (0x0132, 2, 20, TEXT + 8),
    ];
    let mut out = Vec::new();
    match layout {
        Layout::Fujifilm => {
            out.extend(b"FUJIFILMCCD-RAW 0201");
            out.resize(84, 0);
            out.extend(large_at.to_be_bytes());
            out.extend((large.len() as u32).to_be_bytes());
            place(&mut out);
            return out;
        }
        Layout::Cr3 => {
            out.extend(b"\0\0\0\x18ftypcrx \0\0\0\x01crx isom");
            // A small TIFF file inside a box, at its own offsets.
            let mut inner = b"II*\0\x08\0\0\0".to_vec();
            let text = 8 + 2 + 3 * 12 + 4;
            let entries = common.map(|(tag, kind, count, value)| {
                let moved = if kind == 2 {
                    value - TEXT + text
                } else {
                    value
                };
                (tag, kind, count, moved)
            });
            inner.extend(directory(&entries, 0));
            inner.extend(b"Raw One\x002024:06:03 12:30:05\0");
            out.extend((inner.len() as u32 + 8).to_be_bytes());
            out.extend(b"CMT1");
            out.extend(inner);
            // The location: 52° 30' N, 13° 24' W, which is in the Atlantic.
            let mut gps = b"II*\0\x08\0\0\0".to_vec();
            let numbers = 8 + 2 + 4 * 12 + 4;
            let letter = |letter: u8| u32::from(letter);
            let entries = [
                (1, 2, 2, letter(b'N')),
                (2, 5, 3, numbers),
                (3, 2, 2, letter(b'W')),
                (4, 5, 3, numbers + 24),
            ];
            gps.extend(directory(&entries, 0));
            for (number, of) in [(52u32, 1u32), (30, 1), (0, 1), (13, 1), (24, 1), (0, 1)] {
                gps.extend(number.to_le_bytes());
                gps.extend(of.to_le_bytes());
            }
            out.extend((gps.len() as u32 + 8).to_be_bytes());
            out.extend(b"CMT4");
            out.extend(gps);
            place(&mut out);
            return out;
        }
        Layout::Panasonic => out.extend(b"IIU\0\x08\0\0\0"),
        _ => out.extend(b"II*\0\x08\0\0\0"),
    }
    let size = large.len() as u32;
    let mut entries = common.to_vec();
    match layout {
        Layout::Tiff => entries.push((0x014A, long, 1, 300)),
        Layout::Strip => entries.extend([
            (0x0103, short, 1, 6),
            (0x0111, long, 1, large_at),
            (0x0117, long, 1, size),
        ]),
        _ => entries.push((0x002E, 7, size, large_at)),
    }
    entries.sort_unstable();
    // The second directory lists the small picture.
    out.extend(directory(&entries, 200));
    out.resize(200, 0);
    let thumbnail = [
        (0x0201, long, 1, SMALL),
        (0x0202, long, 1, small.len() as u32),
    ];
    out.extend(directory(&thumbnail, 0));
    out.resize(300, 0);
    out.extend(directory(
        &[(0x0201, long, 1, large_at), (0x0202, long, 1, size)],
        0,
    ));
    out.resize(TEXT as usize, 0);
    out.extend(b"Raw One\x002024:06:03 12:30:05\0");
    place(&mut out);
    out
}

/// How [`sony`] stores the sensor data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stored {
    /// Blocks of 16 pixels, which lose a little.
    Blocks,
    Plain,
}

/// Where a file of [`sony`] has 16 numbers with a sign that say how much the lens bends
/// lines, from the middle to the corners, in 1/16384. They are 0.
pub const SONY_LENS: usize = 802;

/// A RAW file like those of Sony cameras, with sensor data for a photo of this size.
/// `color` is the light at each pixel, from 0 to 1, and `preview` a JPEG.
pub fn sony(
    (width, height): (u32, u32),
    stored: Stored,
    preview: &[u8],
    orientation: u16,
    color: impl Fn(u32, u32) -> [f32; 3],
) -> Vec<u8> {
    const TEXT: u32 = 600;
    const PREVIEW: u32 = 1024;
    const BLACK: f32 = 512.0;
    const WHITE: f32 = 16_383.0;
    const GAINS: [u32; 4] = [2560, 1024, 1024, 1792];
    const PLACES: [u32; 4] = [8000, 10_400, 12_900, 14_100];
    // A few pixels around the photo.
    let (left, top) = (12, 8);
    let whole = [(width + 24).next_multiple_of(32), (height + 16) & !1];
    let start = (PREVIEW + preview.len() as u32).next_multiple_of(16);
    let pixels = whole[0] * whole[1];
    let (form, size) = match stored {
        Stored::Blocks => (32_767, pixels),
        Stored::Plain => (1, pixels * 2),
    };
    let (byte, short, long) = (1, 3, 4);
    let mut out = b"II*\0\x08\0\0\0".to_vec();
    out.extend(directory(
        &[
            (0x0110, 2, 8, TEXT),
            (0x0112, short, 1, orientation.into()),
            (0x0132, 2, 20, TEXT + 8),
            (0x014A, long, 1, 200),
            (0x0201, long, 1, PREVIEW),
            (0x0202, long, 1, preview.len() as u32),
        ],
        0,
    ));
    out.resize(200, 0);
    // What takes more than four bytes is further back.
    let own = [
        (0x0100, long, 1, whole[0]),
        (0x0101, long, 1, whole[1]),
        (0x0103, short, 1, form),
        (0x0106, short, 1, 32_803),
        (0x0111, long, 1, start),
        (0x0117, long, 1, size),
        (0x7010, short, 4, 700),
        (0x7034, short, 1, 1),
        (0x7035, 8, 17, 760),
        (0x7036, short, 1, 1),
        (0x7037, 8, 17, SONY_LENS as u32 - 2),
        (0x7310, short, 4, 708),
        (0x7313, 8, 4, 716),
        (0x828E, byte, 4, u32::from_le_bytes([0, 1, 1, 2])),
        (0xC61D, short, 1, WHITE as u32),
        (0xC61F, long, 2, 724),
        (0xC620, long, 2, 732),
    ];
    out.extend(directory(&own, 0));
    out.resize(TEXT as usize, 0);
    out.extend(b"Raw One\x002024:06:03 12:30:05\0");
    out.resize(700, 0);
    let mut shorts = |values: [u32; 4]| {
        let values = values.into_iter();
        out.extend(values.flat_map(|v| (v as u16).to_le_bytes()));
    };
    shorts(PLACES);
    shorts([BLACK as u32; 4]);
    shorts(GAINS);
    for value in [left, top, width, height] {
        out.extend(u32::to_le_bytes(value));
    }
    // The lens is perfect, but there are lists that say so.
    for (at, count) in [(760, 16u16), (SONY_LENS - 2, 16)] {
        out.resize(at, 0);
        out.extend(count.to_le_bytes());
    }
    out.resize(PREVIEW as usize, 0);
    out.extend(preview);
    out.resize(start as usize, 0);

    let value = |x: u32, y: u32| {
        let kind = (x % 2 + y % 2) as usize;
        let at = |v: u32, before: u32, size: u32| v.saturating_sub(before).min(size - 1);
        let light = color(at(x, left, width), at(y, top, height))[kind];
        let gain = [GAINS[0], GAINS[1], GAINS[3]][kind] as f32 / GAINS[1] as f32;
        (BLACK + light.clamp(0.0, 1.0) * (WHITE - BLACK) / gain) as u16
    };
    // What each number in a block stands for.
    let mut meaning = vec![0u16];
    for i in 1..4096 {
        let step = PLACES.iter().filter(|place| i > **place >> 2).count();
        let last = meaning[meaning.len() - 1];
        meaning.push(last.saturating_add(1 << step));
    }
    let meaning: Vec<u16> = meaning.into_iter().step_by(2).collect();
    for y in 0..whole[1] {
        let row: Vec<u16> = (0..whole[0]).map(|x| value(x, y)).collect();
        match stored {
            Stored::Plain => out.extend(row.iter().flat_map(|v| v.to_le_bytes())),
            Stored::Blocks => {
                for part in row.chunks(32) {
                    for first in [0, 1] {
                        let block = std::array::from_fn(|i| {
                            let value = part[i * 2 + first];
                            meaning.partition_point(|m| *m < value).min(2047) as u16
                        });
                        out.extend(block_of(block));
                    }
                }
            }
        }
    }
    out
}

/// The largest and the smallest value, where they are, and how far the others are above
/// the smallest.
fn block_of(values: [u16; 16]) -> [u8; 16] {
    let find = |best: u16| values.iter().position(|v| *v == best).unwrap_or(0);
    let (max, min) = (
        values.iter().copied().fold(0, u16::max),
        values.iter().copied().fold(u16::MAX, u16::min),
    );
    let at_max = find(max);
    let at_min = if max == min {
        (at_max + 1) % 16
    } else {
        find(min)
    };
    let step = (0..4).take_while(|step| 0x80 << step <= max - min).count();
    let mut bits = max as u128 | (min as u128) << 11;
    bits |= (at_max as u128) << 22 | (at_min as u128) << 26;
    let others = (0..16).filter(|i| *i != at_max && *i != at_min);
    for (n, i) in others.enumerate() {
        let above = ((values[i] - min) >> step).min(0x7F);
        bits |= (above as u128) << (30 + 7 * n);
    }
    bits.to_le_bytes()
}
