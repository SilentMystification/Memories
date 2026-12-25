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
