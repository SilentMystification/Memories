//! Finds the preview pictures that cameras store inside RAW files. For files whose
//! preview is small, `develop` makes a picture of the sensor data.

mod rare;

pub use rare::{said, Said};

use crate::other;
use std::borrow::Cow;
use std::collections::HashSet;
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::ops::Range;

/// Enough to find the size of a JPEG, even behind a large EXIF thumbnail.
const JPEG_HEAD: u64 = 256 << 10;
/// Previews with fewer pixels on their longest side are only used if a search
/// of the whole file finds nothing better.
const LARGE: u32 = 1000;
/// Limits for damaged files.
const MAX_DIRECTORIES: usize = 64;
const MAX_ENTRIES: u16 = 1000;
const MAX_FILE: u64 = 1 << 30;

/// Whether this is the start of a RAW file: based on TIFF, as most are, or from
/// Fujifilm (RAF) or Canon (CR3).
/// Without the whole file, a TIFF file that is a picture itself can be taken for one.
pub fn is_raw(head: &[u8]) -> bool {
    tiff_order(head).is_some() && other::kind_of(head).is_none()
        || is_raf(head)
        || is_cr3(head)
        || rare::is_crw(head)
        || rare::is_mrw(head)
        || rare::is_x3f(head)
}

fn is_raf(head: &[u8]) -> bool {
    head.starts_with(b"FUJIFILMCCD-RAW")
}

pub fn is_cr3(head: &[u8]) -> bool {
    head.get(4..12) == Some(b"ftypcrx ")
}

/// Whether numbers are big-endian. Olympus and Panasonic use the structure of
/// TIFF with another number at the start.
fn tiff_order(head: &[u8]) -> Option<bool> {
    match head.get(..4)? {
        b"II*\0" | b"IIRO" | b"IIRS" | b"IIU\0" => Some(false),
        b"MM\0*" | b"MMOR" => Some(true),
        _ => None,
    }
}

/// The best preview in a RAW file, as a JPEG file of its own.
pub fn preview(file: &[u8]) -> Option<&[u8]> {
    let range = find_preview(&mut Cursor::new(file))?;
    file.get(range.start as usize..range.end as usize)
}

/// The best preview as a file of its own, also if it is stored in another way than as a JPEG.
pub fn any_preview(file: &[u8]) -> Option<Cow<'_, [u8]>> {
    if let Some(preview) = preview(file) {
        return Some(Cow::Borrowed(preview));
    }
    rare::built(file).map(Cow::Owned)
}

/// Where the best preview is. Usually reads only small parts of the file.
pub fn find_preview<T: Read + Seek>(file: &mut T) -> Option<Range<u64>> {
    let length = file.seek(SeekFrom::End(0)).ok()?;
    let head = read_at(file, 0, 128)?;
    let mut candidates = if is_raf(&head) {
        let number = |at: usize| Some(u32::from_be_bytes(head.get(at..at + 4)?.try_into().ok()?));
        vec![(number(84)? as u64, number(88)? as u64)]
    } else {
        directories(file, &head, &mut Vec::new())
    };
    // Cameras list some previews twice.
    candidates.sort_unstable();
    candidates.dedup();
    let listed = best(file, length, candidates);
    if let Some((size, range)) = &listed {
        if *size >= LARGE {
            return Some(range.clone());
        }
    }
    let found = search(file, length).filter(|found| {
        let known = listed.as_ref().map_or(0, |listed| listed.0);
        found.0 > known
    });
    found.or(listed).map(|(_, range)| range)
}

/// The largest usable JPEG with its longest side.
fn best<T: Read + Seek>(
    file: &mut T,
    length: u64,
    candidates: Vec<(u64, u64)>,
) -> Option<(u32, Range<u64>)> {
    let sized = candidates.into_iter().filter_map(|(start, size)| {
        let end = start.checked_add(size)?.min(length);
        let head = read_at(file, start, JPEG_HEAD.min(end.checked_sub(start)?))?;
        Some((jpeg_size(&head)?, start..end))
    });
    sized.max_by_key(|(size, _)| *size)
}

/// Up to `size` bytes, fewer at the end of the file.
fn read_at<T: Read + Seek>(file: &mut T, at: u64, size: u64) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut out = Vec::new();
    file.take(size).read_to_end(&mut out).ok()?;
    Some(out)
}

/// Longest side of a JPEG that is a picture. RAW data itself can be a lossless
/// JPEG, which has another frame type.
fn jpeg_size(head: &[u8]) -> Option<u32> {
    let mut rest = head.strip_prefix(&[0xFF, 0xD8])?;
    loop {
        let (&[0xFF, marker], tail) = rest.split_first_chunk::<2>()? else {
            return None;
        };
        if marker == 0xFF {
            rest = &rest[1..];
            continue;
        }
        let length = u16::from_be_bytes([*tail.first()?, *tail.get(1)?]) as usize;
        match marker {
            0xC0..=0xC2 => {
                let side =
                    |at: usize| Some(u16::from_be_bytes([*tail.get(at)?, *tail.get(at + 1)?]));
                let eight_bits = *tail.get(2)? == 8;
                let (height, width) = (side(3)?, side(5)?);
                return (eight_bits && width > 0 && height > 0).then_some(width.max(height).into());
            }
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF | 0xD8..=0xDA => return None,
            _ => rest = tail.get(length.max(2)..)?,
        }
    }
}

/// A picture with three colors that is not a JPEG.
struct Plain {
    width: u32,
    height: u32,
    compression: u32,
    at: u64,
}

/// Position and size of every JPEG that the TIFF directories list. Adds other pictures to
/// `plain`.
fn directories<T: Read + Seek>(
    file: &mut T,
    head: &[u8],
    plain: &mut Vec<Plain>,
) -> Vec<(u64, u64)> {
    let Some(big) = tiff_order(head) else {
        return Vec::new();
    };
    let short = |b: &[u8]| {
        let b = [b[0], b[1]];
        if big {
            u16::from_be_bytes(b)
        } else {
            u16::from_le_bytes(b)
        }
    };
    let long = |b: &[u8]| {
        let b = [b[0], b[1], b[2], b[3]];
        if big {
            u32::from_be_bytes(b)
        } else {
            u32::from_le_bytes(b)
        }
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut pending = vec![head.get(4..8).map_or(0, long)];
    while let Some(at) = pending.pop() {
        if at == 0 || !seen.insert(at) || seen.len() > MAX_DIRECTORIES {
            continue;
        }
        let Some(count) = read_at(file, at.into(), 2).filter(|b| b.len() == 2) else {
            continue;
        };
        let count = short(&count).min(MAX_ENTRIES) as usize;
        let size = count as u64 * 12 + 4;
        let Some(entries) = read_at(file, at as u64 + 2, size) else {
            continue;
        };
        let (mut offset, mut length) = (None, None);
        let (mut strip, mut strip_length, mut compression) = (None, None, 0);
        let (mut size, mut strips, mut colors) = ([0, 0], None, [0, 0]);
        for entry in entries.as_chunks::<12>().0 {
            let (kind, items) = (short(&entry[2..]), long(&entry[4..]));
            let value = if kind == 3 {
                short(&entry[8..]).into()
            } else {
                long(&entry[8..])
            };
            match short(entry) {
                0x0100 => size[0] = value,
                0x0101 => size[1] = value,
                0x0106 => colors[0] = value,
                0x0115 => colors[1] = value,
                0x0111 if items > 1 && kind == 4 => strips = Some(value),
                0x0103 => compression = value,
                0x0111 if items == 1 => strip = Some(value),
                0x0117 if items == 1 => strip_length = Some(value),
                0x0201 => offset = Some(value),
                0x0202 => length = Some(value),
                // Panasonic stores the whole JPEG as the value of one entry.
                0x002E if items > 4 => out.push((value.into(), items.into())),
                // Directories inside this one: RAW variants, and EXIF.
                0x014A if items == 1 => pending.push(value),
                0x014A => {
                    let size = items.min(16) as u64 * 4;
                    let list = read_at(file, value.into(), size).unwrap_or_default();
                    pending.extend(list.as_chunks::<4>().0.iter().map(|b| long(b)));
                }
                0x8769 => pending.push(value),
                _ => {}
            }
        }
        if let Some(next) = entries.get(count * 12..count * 12 + 4) {
            pending.push(long(next));
        }
        out.extend(offset.zip(length).map(|(a, b)| (a.into(), b.into())));
        // Usually all parts are one after the other.
        let first = strips.and_then(|at| read_at(file, at.into(), 4));
        let first = first.filter(|first| first.len() == 4);
        let at = strip.or(first.map(|first| long(&first)));
        let pixels = size[0] as u64 * size[1] as u64;
        // Red, green and blue, or brightness and two colors.
        let known = matches!((compression, colors), (1, [2, 3]) | (rare::KODAK, [6, 3]));
        if let Some(at) = at.filter(|_| known && (1..1 << 28).contains(&pixels)) {
            let (at, [width, height]) = (at.into(), size);
            plain.push(Plain {
                width,
                height,
                compression,
                at,
            });
        }
        if matches!(compression, 6 | 7) {
            let strip = strip.zip(strip_length);
            out.extend(strip.map(|(a, b)| (a.into(), b.into())));
        }
    }
    out
}

/// Looks for JPEGs anywhere in the file. For formats without a list, and for
/// previews hidden in the private data of a camera maker.
fn search<T: Read + Seek>(file: &mut T, length: u64) -> Option<(u32, Range<u64>)> {
    if length > MAX_FILE {
        return None;
    }
    let bytes = read_at(file, 0, length)?;
    let mut found: Option<(u32, Range<u64>)> = None;
    let mut at = 0;
    while let Some(next) = bytes[at..].iter().position(|&b| b == 0xFF) {
        at += next;
        if bytes[at..].starts_with(&[0xFF, 0xD8, 0xFF]) {
            let end = bytes.len().min(at + JPEG_HEAD as usize);
            let size = jpeg_size(&bytes[at..end]).unwrap_or(0);
            if size > found.as_ref().map_or(0, |found| found.0) {
                // The decoder stops where the picture ends.
                found = Some((size, at as u64..length));
            }
        }
        at += 1;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_testkit::photo::{jpeg, JpegSpec};
    use memories_testkit::raw::{self, Layout};
    use memories_testkit::Rng;

    fn picture(width: u16) -> Vec<u8> {
        jpeg(&JpegSpec {
            width,
            height: width / 2,
            ..Default::default()
        })
    }

    #[test]
    fn finds_the_largest_preview() {
        let (small, large) = (picture(160), picture(1200));
        for layout in Layout::ALL {
            let file = raw::file(layout, &small, &large, 6);
            assert!(is_raw(&file), "{layout:?}");
            let found = preview(&file).unwrap_or_else(|| panic!("nothing in {layout:?}"));
            assert!(found.starts_with(&large), "{layout:?}");
        }
        assert!(!is_raw(&large));
        assert_eq!(preview(&raw::file(Layout::Tiff, &[], &[], 1)), None);
    }

    #[test]
    fn damaged_files_never_panic() {
        let (small, large) = (picture(64), picture(320));
        let mut rng = Rng(31);
        for layout in Layout::ALL {
            let original = raw::file(layout, &small, &large, 1);
            for _ in 0..200 {
                let mut file = original.clone();
                for _ in 0..1 + rng.below(6) {
                    // Mostly in the directories at the start.
                    let end = [200, file.len() as u64][rng.below(2) as usize];
                    file[rng.below(end) as usize] = rng.next_u64() as u8;
                }
                file.truncate(1 + rng.below(file.len() as u64 * 2) as usize);
                if let Some(found) = preview(&file) {
                    let _ = crate::image::decode(found);
                }
            }
        }
    }
}
