//! Photoshop files. Only the finished picture is shown, which Photoshop adds for other programs.
//! Layers are not put together here.

use crate::image::{message, Error, Image};
use std::ops::Range;

struct Header {
    /// For large files, with larger numbers in some places.
    large: bool,
    channels: usize,
    width: usize,
    height: usize,
    depth: u16,
    mode: u16,
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (first, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(first)
    }

    fn short(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes(self.take(2)?.try_into().ok()?))
    }

    fn long(&mut self) -> Option<usize> {
        Some(u32::from_be_bytes(self.take(4)?.try_into().ok()?) as usize)
    }

    /// A part with its length before it.
    fn part(&mut self, large: bool) -> Option<&'a [u8]> {
        let upper = if large { self.long()? } else { 0 };
        let length = self.long()?;
        if upper != 0 {
            return None;
        }
        self.take(length)
    }
}

pub(super) fn is_psd(head: &[u8]) -> bool {
    head.starts_with(b"8BPS\0\x01") || head.starts_with(b"8BPS\0\x02")
}

fn header(reader: &mut Reader) -> Option<Header> {
    let start = reader.take(6)?;
    if !is_psd(start) {
        return None;
    }
    reader.take(6)?;
    let channels = reader.short()? as usize;
    let (height, width) = (reader.long()?, reader.long()?);
    Some(Header {
        large: start[5] == 2,
        channels,
        width,
        height,
        depth: reader.short()?,
        mode: reader.short()?,
    })
}

pub(super) fn size(head: &[u8]) -> Option<(u32, u32)> {
    let header = header(&mut Reader(head))?;
    let size = (header.width as u32, header.height as u32);
    (size.0 > 0 && size.1 > 0).then_some(size)
}

/// What is said about the picture under a number: 1039 is the color profile and 1058 the EXIF.
pub(super) fn resource(file: &[u8], wanted: u16) -> Option<&[u8]> {
    let mut reader = Reader(file);
    header(&mut reader)?;
    reader.part(false)?;
    let mut all = Reader(reader.part(false)?);
    loop {
        all.take(4)?;
        let id = all.short()?;
        // A name, which fills an even number of bytes with its length.
        let name = all.take(1)?[0] as usize;
        all.take(name + (name + 1) % 2)?;
        let data = all.part(false)?;
        if id == wanted {
            return Some(data);
        }
        let _ = all.take(data.len() % 2);
    }
}

/// The size was checked before.
pub(super) fn decode(file: &[u8]) -> Result<Image, Error> {
    let damaged = || message("damaged file");
    let mut reader = Reader(file);
    let header = header(&mut reader).ok_or_else(damaged)?;
    let table = reader.part(false).ok_or_else(damaged)?;
    reader.part(false).ok_or_else(damaged)?;
    reader.part(header.large).ok_or_else(damaged)?;
    // Bitmap, gray, colors of a table, RGB, CMYK and duotone. More channels are masks.
    let colors = match header.mode {
        0 | 1 | 2 | 8 => 1,
        3 => 3,
        4 => 4,
        _ => return Err(message("a kind of color that is not supported")),
    };
    let sample = match header.depth {
        1 | 8 => 1,
        16 => 2,
        32 => 4,
        _ => return Err(message("unexpected numbers")),
    };
    if header.channels < colors || (header.mode == 0) != (header.depth == 1) {
        return Err(damaged());
    }
    let line = match header.depth {
        1 => header.width.div_ceil(8),
        _ => header.width * sample,
    };
    // Two packed bytes are 128 at most.
    let all = (line as u64 * colors as u64).saturating_mul(header.height as u64);
    if all > file.len() as u64 * 64 {
        return Err(damaged());
    }
    let lines = lines(&mut reader, &header, line, colors).ok_or_else(damaged)?;
    let mut rgb = vec![0; header.width * header.height * 3];
    let mut planes = vec![vec![0; line]; colors];
    for (y, out) in rgb.chunks_exact_mut(header.width * 3).enumerate() {
        for (c, plane) in planes.iter_mut().enumerate() {
            let (range, packed) = &lines[c * header.height + y];
            let data = &reader.0[range.clone()];
            match packed {
                true => unpack(data, plane),
                false => plane.copy_from_slice(data),
            }
        }
        for (x, out) in out.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let at = |c: usize| value(&planes[c], x, header.depth);
            *out = match header.mode {
                0 => [255 * (planes[0][x / 8] >> (7 - x % 8) & 1 ^ 1); 3],
                2 => {
                    let of = |c: usize| table.get(c * 256 + at(0) as usize).copied();
                    [0, 1, 2].map(|c| of(c).unwrap_or(0))
                }
                3 => [at(0), at(1), at(2)],
                // Inks are stored the other way round: 255 is none.
                4 => [0, 1, 2].map(|c| (at(c) as u32 * at(3) as u32 / 255) as u8),
                _ => [at(0); 3],
            };
        }
    }
    Ok(Image {
        width: header.width as u32,
        height: header.height as u32,
        rgb,
    })
}

fn value(line: &[u8], x: usize, depth: u16) -> u8 {
    match depth {
        32 => {
            let bytes: [u8; 4] = line[x * 4..x * 4 + 4].try_into().unwrap_or_default();
            super::light(f32::from_be_bytes(bytes))
        }
        // The upper half.
        16 => line[x * 2],
        _ => line[x],
    }
}

/// Where each line of each channel is in the rest of the file, and whether it is packed.
fn lines(
    reader: &mut Reader,
    header: &Header,
    line: usize,
    colors: usize,
) -> Option<Vec<(Range<usize>, bool)>> {
    let count = colors * header.height;
    match reader.short()? {
        0 => {
            let all = (0..count).map(|i| (i * line..(i + 1) * line, false));
            (reader.0.len() >= count * line).then(|| all.collect())
        }
        1 => {
            let mut lengths = Vec::with_capacity(count.min(reader.0.len()));
            for i in 0..header.channels * header.height {
                let length = match header.large {
                    true => reader.long()?,
                    false => reader.short()? as usize,
                };
                if i < count {
                    lengths.push(length);
                }
            }
            let mut at = 0usize;
            let ranges = lengths.into_iter().map(|length| {
                let start = at;
                at = at.checked_add(length)?;
                (at <= reader.0.len()).then_some((start..at, true))
            });
            ranges.collect()
        }
        _ => None,
    }
}

/// Repeated bytes, as in many old formats. What is missing stays black.
fn unpack(mut data: &[u8], out: &mut [u8]) {
    out.fill(0);
    let mut at = 0;
    while let [count, rest @ ..] = data {
        let count = *count as i8 as i32;
        let room = out.len() - at;
        if count >= 0 {
            let length = (count as usize + 1).min(rest.len());
            let used = length.min(room);
            out[at..at + used].copy_from_slice(&rest[..used]);
            (at, data) = (at + used, &rest[length..]);
        } else if count > -128 {
            let Some((value, rest)) = rest.split_first() else {
                return;
            };
            let used = (1 - count) as usize;
            out[at..at + used.min(room)].fill(*value);
            (at, data) = (at + used.min(room), rest);
        } else {
            data = rest;
        }
        if at == out.len() {
            return;
        }
    }
}
