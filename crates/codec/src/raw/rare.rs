//! RAW files of cameras that are no longer made, each with a structure of its own: CRW of Canon,
//! MRW of Minolta and X3F of Sigma. And previews that are not stored as JPEG files. Those are
//! made into a file of the simplest kind, which the decoder knows.

use super::{directories, jpeg_size, read_at, tiff_order, Plain};
use std::io::{Cursor, Read, Seek, SeekFrom};

/// Larger ones do not exist without being a JPEG.
const MOST_PIXELS: u64 = 32 << 20;

pub fn is_crw(head: &[u8]) -> bool {
    head.starts_with(b"II") && head.get(6..14) == Some(b"HEAPCCDR")
}

pub fn is_mrw(head: &[u8]) -> bool {
    head.starts_with(b"\0MRM")
}

pub fn is_x3f(head: &[u8]) -> bool {
    head.starts_with(b"FOVb")
}

/// What these files say about a photo. Numbers are 0 if they are not known.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Said {
    /// Seconds since 1970, on the clock of the camera.
    pub taken: Option<i64>,
    pub make: String,
    pub model: String,
    /// As in EXIF.
    pub orientation: u16,
    /// Seconds.
    pub exposure: f32,
    pub aperture: f32,
    pub iso: f32,
    /// Millimeters.
    pub focal: f32,
}

/// For CRW and X3F files. The others have EXIF.
pub fn said<T: Read + Seek>(file: &mut T) -> Option<Said> {
    let head = read_at(file, 0, 128)?;
    let length = file.seek(SeekFrom::End(0)).ok()?;
    if is_crw(&head) {
        let mut out = Said::default();
        crw(file, u32_at(&head, 2)?.into(), length, 0, &mut out)?;
        Some(out)
    } else if is_x3f(&head) {
        x3f(file, length)
    } else {
        None
    }
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

/// A heap has its list of contents at its end, and can have others in it.
fn crw<T: Read + Seek>(
    file: &mut T,
    start: u64,
    end: u64,
    depth: u8,
    out: &mut Said,
) -> Option<()> {
    let list = u32_at(&read_at(file, end.checked_sub(4)?, 4)?, 0)?;
    let list = read_at(file, start + list as u64, 2 + 10 * 500)?;
    let count = u16_at(&list, 0)? as usize;
    for entry in list[2..].as_chunks::<10>().0.iter().take(count) {
        let kind = u16_at(entry, 0)?;
        let (size, at) = (u32_at(entry, 2)? as u64, u32_at(entry, 6)? as u64);
        let at = start + at;
        let inside = kind & 0xC000 == 0x4000;
        if !inside && matches!(kind >> 8 & 0x38, 0x28 | 0x30) {
            // A damaged one does not harm the others.
            if depth < 8 && at > start && at + size <= end {
                let _ = crw(file, at, at + size, depth + 1, out);
            }
            continue;
        }
        if !matches!(
            kind & 0x3FFF,
            0x080A | 0x180E | 0x1810 | 0x1818 | 0x1029 | 0x102A
        ) {
            continue;
        }
        let data = match inside {
            true => entry[2..].to_vec(),
            false => read_at(file, at, size.min(256))?,
        };
        let short = |i: usize| u16_at(&data, i * 2).unwrap_or(0) as i16 as f32;
        match kind & 0x3FFF {
            0x080A => {
                let mut names = data.split(|b| *b == 0).map(String::from_utf8_lossy);
                out.make = names.next().unwrap_or_default().into_owned();
                out.model = names.next().unwrap_or_default().into_owned();
            }
            0x180E => out.taken = u32_at(&data, 0).filter(|t| *t > 0).map(Into::into),
            0x1810 => {
                out.orientation = match u32_at(&data, 12)? {
                    90 => 6,
                    180 => 3,
                    270 => 8,
                    _ => 1,
                }
            }
            0x1029 => out.focal = short(1),
            0x102A => {
                // Steps of light, in parts of 32.
                out.iso = 2f32.powf(short(2) / 32.0) * 100.0 / 32.0;
                out.aperture = 2f32.powf(short(4) / 64.0);
                out.exposure = 2f32.powf(-short(5) / 32.0);
            }
            // Older cameras say it in this way.
            0x1818 if out.exposure == 0.0 => {
                let light = |at| u32_at(&data, at).map_or(0.0, f32::from_bits);
                out.exposure = 2f32.powf(-light(4));
                out.aperture = 2f32.powf(light(8) / 2.0);
            }
            _ => {}
        }
    }
    Some(())
}

/// The parts of an X3F file with this name: where they are and how long.
fn parts<T: Read + Seek>(file: &mut T, length: u64, names: [&[u8]; 2]) -> Option<Vec<(u64, u64)>> {
    let list = u32_at(&read_at(file, length.checked_sub(4)?, 4)?, 0)?;
    let list = read_at(file, list.into(), 12 + 12 * 100)?;
    if !list.starts_with(b"SECd") {
        return None;
    }
    let count = u32_at(&list, 8)? as usize;
    let all = list[12..].as_chunks::<12>().0.iter().take(count);
    let all = all.filter(|entry| names.contains(&&entry[8..]));
    let all = all.map(|entry| Some((u32_at(entry, 0)?.into(), u32_at(entry, 4)?.into())));
    all.collect()
}

/// A list of names with their values. Newer files have EXIF in the preview instead.
fn x3f<T: Read + Seek>(file: &mut T, length: u64) -> Option<Said> {
    let (at, size) = *parts(file, length, [b"PROP", b"PROP"])?.first()?;
    let data = read_at(file, at, size.min(1 << 20))?;
    let count = u32_at(&data, 8)?.min(1000) as usize;
    let words = data.get(24 + count * 8..)?;
    let text = |number: u32| {
        let start = (number as usize).checked_mul(2)?;
        let all = words.get(start..)?.as_chunks::<2>().0.iter();
        let all = all.map(|b| u16::from_le_bytes(*b)).take_while(|c| *c != 0);
        Some(String::from_utf16_lossy(&all.collect::<Vec<_>>()))
    };
    let mut out = Said {
        // It is not in a list of names, but at a fixed place, since version 2.
        orientation: match u32_at(&read_at(file, 36, 4)?, 0)? {
            90 => 6,
            180 => 3,
            270 => 8,
            _ => 1,
        },
        ..Default::default()
    };
    for i in 0..count {
        let (name, value) = (u32_at(&data, 24 + i * 8)?, u32_at(&data, 28 + i * 8)?);
        let (Some(name), Some(value)) = (text(name), text(value)) else {
            continue;
        };
        let number = value.parse().unwrap_or(0.0);
        match &name[..] {
            "CAMMANUF" => out.make = value,
            "CAMMODEL" => out.model = value,
            "TIME" => out.taken = value.parse().ok().filter(|time| *time > 0),
            "SHUTTER" => out.exposure = number,
            "APERTURE" => out.aperture = number,
            "ISO" => out.iso = number,
            "FLENGTH" => out.focal = number,
            _ => {}
        }
    }
    Some(out)
}

/// The preview of a file that has no JPEG, as a picture file of its own.
pub fn built(file: &[u8]) -> Option<Vec<u8>> {
    if is_mrw(file) {
        return minolta(file);
    }
    if is_x3f(file) {
        return sigma(file);
    }
    tiff_order(file)?;
    let mut all = Vec::new();
    directories(&mut Cursor::new(file), file, &mut all);
    all.sort_by_key(|plain| std::cmp::Reverse(plain.width as u64 * plain.height as u64));
    let mut built = all.iter().filter_map(|plain| match plain.compression {
        1 => unpacked(file, plain),
        KODAK => kodak(file, plain),
        _ => None,
    });
    built.next()
}

fn ppm(width: usize, height: usize, rgb: &[u8]) -> Vec<u8> {
    [format!("P6\n{width} {height}\n255\n").as_bytes(), rgb].concat()
}

/// The first byte is missing in files of Minolta. Without it, other programs cannot take the
/// preview for a picture.
fn minolta(file: &[u8]) -> Option<Vec<u8>> {
    let starts = file.windows(4).enumerate().filter(|(_, bytes)| {
        bytes[1..3] == [0xD8, 0xFF] && matches!(bytes[3], 0xC4 | 0xDB | 0xE0 | 0xE1)
    });
    let pictures = starts.map(|(at, _)| [&[0xFF][..], &file[at + 1..]].concat());
    pictures
        .filter(|file| jpeg_size(file).is_some())
        .max_by_key(|file| jpeg_size(file))
}

fn unpacked(file: &[u8], plain: &Plain) -> Option<Vec<u8>> {
    let (width, height) = (plain.width as usize, plain.height as usize);
    let rgb = file.get(plain.at as usize..)?.get(..width * height * 3)?;
    Some(ppm(width, height, rgb))
}

/// The number that Kodak gave to its own way to pack pictures.
pub(super) const KODAK: u32 = 65_000;

/// Differences of brightness and color in blocks of 128 pixels, for two rows at once.
fn kodak(file: &[u8], plain: &Plain) -> Option<Vec<u8>> {
    let (width, height) = (plain.width as usize, plain.height as usize);
    let big = tiff_order(file)?;
    let mut data = file.get(plain.at as usize..)?;
    let mut rgb = vec![0; width * height * 3];
    for row in (0..height).step_by(2) {
        for column in (0..width).step_by(128) {
            let count = (width - column).min(128);
            let parts = kodak_block(&mut data, count.div_ceil(2) * 6, big)?;
            let (mut cb, mut cr, mut light) = (0, 0, [[0i32; 2]; 2]);
            for (i, part) in parts.as_chunks::<6>().0.iter().enumerate() {
                cb += part[4];
                cr += part[5];
                let green = -((cb + cr + 2) >> 2);
                let colors = [green + cr, green, green + cb];
                for (j, light) in light.iter_mut().enumerate() {
                    for k in 0..2 {
                        light[k] = light[k ^ 1].wrapping_add(part[j * 2 + k]);
                        let (x, y) = (column + i * 2 + k, row + j);
                        if x < width && y < height {
                            let at = (y * width + x) * 3;
                            // 12 bits of linear light.
                            let pixel = colors.map(|c| {
                                let linear = (light[k] + c).clamp(0, 4095) as u16;
                                crate::image::to_srgb(linear << 4)
                            });
                            rgb[at..at + 3].copy_from_slice(&pixel);
                        }
                    }
                }
            }
        }
    }
    Some(ppm(width, height, &rgb))
}

fn kodak_block(data: &mut &[u8], count: usize, big: bool) -> Option<Vec<i32>> {
    let count = count.next_multiple_of(4);
    let lengths = data.get(..count / 2)?;
    let lengths: Vec<u32> = lengths
        .iter()
        .flat_map(|b| [b & 15, b >> 4])
        .map(Into::into)
        .collect();
    let mut out = vec![0; count.next_multiple_of(6)];
    if lengths.iter().any(|length| *length > 12) {
        // Not packed: eight values in six numbers.
        for out in out[..count].chunks_mut(8) {
            let (bytes, rest) = data.split_first_chunk::<12>()?;
            *data = rest;
            let raw: [i32; 6] = std::array::from_fn(|i| {
                let pair = [bytes[i * 2], bytes[i * 2 + 1]];
                let number = if big {
                    u16::from_be_bytes(pair)
                } else {
                    u16::from_le_bytes(pair)
                };
                number.into()
            });
            let upper = |i: usize| raw[i] >> 12 << 8 | raw[i + 2] >> 12 << 4 | raw[i + 4] >> 12;
            let all = [upper(0), upper(1)]
                .into_iter()
                .chain(raw.map(|raw| raw & 0xFFF));
            for (out, value) in out.iter_mut().zip(all) {
                *out = value;
            }
        }
        return Some(out);
    }
    *data = &data[count / 2..];
    let (mut buffer, mut bits) = (0u64, 0);
    if count % 8 == 4 {
        let (pair, rest) = data.split_first_chunk::<2>()?;
        *data = rest;
        (buffer, bits) = (u16::from_be_bytes(*pair).into(), 16);
    }
    for (out, length) in out.iter_mut().zip(lengths) {
        if bits < length {
            // The last block can end early.
            let (bytes, rest) = data.split_first_chunk::<4>()?;
            *data = rest;
            let [a, b, c, d] = bytes.map(u64::from);
            buffer |= (a << 8 | b | c << 24 | d << 16) << bits;
            bits += 32;
        }
        if length == 0 {
            continue;
        }
        let value = (buffer & ((1 << length) - 1)) as i32;
        buffer >>= length;
        bits -= length;
        *out = match value >> (length - 1) {
            0 => value - (1 << length) + 1,
            _ => value,
        };
    }
    Some(out)
}

/// The largest preview that is not a JPEG.
fn sigma(file: &[u8]) -> Option<Vec<u8>> {
    let all = parts(
        &mut Cursor::new(file),
        file.len() as u64,
        [b"IMA2", b"IMAG"],
    )?;
    let mut all: Vec<_> = all
        .into_iter()
        .filter_map(|(at, size)| {
            let data = file.get(at as usize..)?.get(..size as usize)?;
            let number = |i: usize| u32_at(data, 4 + i * 4);
            let (width, height) = (number(3)? as u64, number(4)? as u64);
            let fits = width * height > 0 && width.checked_mul(height)? <= MOST_PIXELS;
            let size = (width as usize, height as usize);
            let preview = number(1)? == 2 && matches!(number(2)?, 3 | 11) && fits;
            preview.then_some((size, number(2)?, number(5)? as usize, &data[28..]))
        })
        .collect();
    all.sort_by_key(|((width, height), ..)| std::cmp::Reverse(width * height));
    all.into_iter()
        .find_map(|((width, height), kind, stride, data)| {
            let rgb = match kind {
                3 => {
                    let rows = data.chunks(stride.max(width * 3)).take(height);
                    let rows = rows.map(|row| row.get(..width * 3));
                    let rows = rows.collect::<Option<Vec<_>>>()?;
                    (rows.len() == height).then(|| rows.concat())?
                }
                _ => sigma_packed(width, height, data)?,
            };
            Some(ppm(width, height, &rgb))
        })
}

/// Differences from pixel to pixel, as codes of a table that is before them.
fn sigma_packed(width: usize, height: usize, data: &[u8]) -> Option<Vec<u8>> {
    let (table, data) = data.split_at_checked(256 * 4)?;
    // Each code begins with its length, in five bits.
    let mut codes = std::collections::HashMap::new();
    for (i, code) in table.as_chunks::<4>().0.iter().enumerate() {
        let code = u32::from_le_bytes(*code);
        if code != 0 {
            codes.insert((code >> 27, code & 0x7FF_FFFF), i as u8);
        }
    }
    // Each row begins at a place that the list at the end gives.
    let list = data.len().checked_sub(height * 4)?;
    let starts = data[list..].as_chunks::<4>().0;
    let mut rgb = Vec::with_capacity(width * height * 3);
    for start in starts {
        let row = data.get(u32::from_le_bytes(*start) as usize..list)?;
        let mut bits = row.as_chunks::<4>().0.iter().flat_map(|bytes| {
            let word = u32::from_be_bytes(*bytes);
            (0..32).rev().map(move |bit| word >> bit & 1)
        });
        let mut last = [0u8; 3];
        for _ in 0..width {
            for last in &mut last {
                let (mut length, mut code) = (0, 0);
                let found = loop {
                    code = code << 1 | bits.next()?;
                    length += 1;
                    if let Some(found) = codes.get(&(length, code)) {
                        break *found;
                    }
                    if length > 26 {
                        return None;
                    }
                };
                *last = last.wrapping_add(found);
            }
            rgb.extend(last);
        }
    }
    Some(rgb)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::raw::{any_preview, is_raw};
    use memories_testkit::photo::{jpeg, JpegSpec};
    use memories_testkit::Rng;

    const COLORS: [u8; 3] = [200, 30, 90];

    fn words(numbers: &[u32]) -> Vec<u8> {
        numbers.iter().flat_map(|n| n.to_le_bytes()).collect()
    }

    fn camera_jpeg() -> Vec<u8> {
        jpeg(&JpegSpec {
            width: 640,
            height: 480,
            ..Default::default()
        })
    }

    /// A heap: what is in it, the list of that, and where the list is.
    fn heap(entries: &[(u16, Vec<u8>)]) -> Vec<u8> {
        let (mut data, mut list) = (Vec::new(), (entries.len() as u16).to_le_bytes().to_vec());
        for (kind, content) in entries {
            list.extend(kind.to_le_bytes());
            if kind & 0xC000 == 0x4000 {
                list.extend(content);
            } else {
                list.extend(words(&[content.len() as u32, data.len() as u32]));
                data.extend(content);
            }
        }
        let at = data.len() as u32;
        [data, list, words(&[at])].concat()
    }

    fn canon(picture: &[u8]) -> Vec<u8> {
        let shorts = |all: [i16; 6]| {
            all.iter()
                .flat_map(|n| n.to_le_bytes())
                .collect::<Vec<u8>>()
        };
        let about = heap(&[
            (0x080A, b"Canon\0Canon EOS 10D\0".to_vec()),
            (0x5029, vec![0, 0, 50, 0, 0, 0, 0, 0]),
            (0x102A, shorts([12, 0, 160, 0, 192, 256])),
        ]);
        let more = heap(&[
            (0x180E, words(&[1_058_190_376, 0, 0])),
            (0x1810, words(&[3072, 2048, 0, 270])),
            (0x2807, about),
        ]);
        // So that nothing in a heap is at its start, which is how a loop would look.
        let root = heap(&[
            (0x2005, vec![0; 16]),
            (0x300A, more),
            (0x2007, picture.to_vec()),
        ]);
        [b"II\x1A\0\0\0HEAPCCDR\x02\0\x01\0", &[0; 8][..], &root].concat()
    }

    fn sigma_file() -> Vec<u8> {
        let mut file = [b"FOVb\x02\0\x02\0", &[0; 28][..], &words(&[90])].concat();
        let mut list = Vec::new();
        let mut add = |name: &[u8], data: Vec<u8>| {
            list.extend(words(&[file.len() as u32, data.len() as u32]));
            list.extend(name);
            file.extend(data);
        };
        let plain = COLORS.repeat(4 * 2);
        add(
            b"IMAG",
            [b"SECi".to_vec(), words(&[0, 2, 3, 4, 2, 12]), plain].concat(),
        );
        // The same with more pixels. Code 0 stands for no difference and 1 to 3 for the colors.
        let mut codes = vec![0; 256];
        codes[0] = 1 << 27;
        for (i, color) in COLORS.iter().enumerate() {
            codes[*color as usize] = 3 << 27 | (4 + i as u32);
        }
        let row = [0b1001_0111_0000_0000, 0]
            .map(|half: u32| half << 16)
            .map(u32::to_be_bytes);
        let rows = [row.concat(), row.concat(), words(&[0, 8])].concat();
        let picture = [
            b"SECi".to_vec(),
            words(&[0, 2, 11, 6, 2, 0]),
            words(&codes),
            rows,
        ];
        add(b"IMA2", picture.concat());
        let names = [
            "CAMMANUF",
            "SIGMA",
            "CAMMODEL",
            "SIGMA SD10",
            "TIME",
            "1160592724",
        ];
        let names = names
            .into_iter()
            .chain(["SHUTTER", "0.004", "FLENGTH", "18"]);
        let (mut at, mut places, mut text) = (0, Vec::new(), Vec::new());
        for name in names {
            places.push(at);
            at += name.len() as u32 + 1;
            text.extend(name.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        }
        let head = words(&[0, 5, 0, 0, at]);
        add(
            b"PROP",
            [b"SECp".to_vec(), head, words(&places), text].concat(),
        );
        let at = file.len() as u32;
        [file, b"SECd".to_vec(), words(&[0, 3]), list, words(&[at])].concat()
    }

    /// A preview that is no JPEG.
    fn tiff(compression: u32, color: u32, size: [u32; 2], data: &[u8]) -> Vec<u8> {
        let entries = [
            // A small version of something.
            (0x00FE, 1),
            (0x0100, size[0]),
            (0x0101, size[1]),
            (0x0103, compression),
            (0x0106, color),
            (0x0111, 8 + 2 + 9 * 12 + 4),
            (0x0115, 3),
            (0x0117, data.len() as u32),
            // Something about the sensor.
            (0x828D, 2),
        ];
        let mut out = [b"II*\0\x08\0\0\0", &9u16.to_le_bytes()[..]].concat();
        for (tag, value) in entries {
            out.extend(u16::to_le_bytes(tag));
            out.extend(4u16.to_le_bytes());
            out.extend(words(&[1, value]));
        }
        [out, vec![0; 4], data.to_vec()].concat()
    }

    fn minolta_file() -> Vec<u8> {
        let mut picture = camera_jpeg();
        picture[0] = 2;
        [b"\0MRM\0\0\0\0".to_vec(), vec![7; 50], picture].concat()
    }

    fn decoded(file: &[u8]) -> crate::image::Image {
        assert!(is_raw(file));
        crate::image::decode(&any_preview(file).unwrap()).unwrap()
    }

    #[test]
    fn files_of_old_cameras_have_previews() {
        for file in [canon(&camera_jpeg()), minolta_file()] {
            let image = decoded(&file);
            assert_eq!((image.width, image.height), (640, 480));
        }
        let image = decoded(&sigma_file());
        assert_eq!((image.width, image.height), (6, 2));
        assert_eq!(image.rgb, COLORS.repeat(12));
        let image = decoded(&tiff(1, 2, [8, 4], &COLORS.repeat(32)));
        assert_eq!((image.width, image.rgb), (8, COLORS.repeat(32)));
    }

    #[test]
    fn previews_of_kodak_are_unpacked() {
        // Three pixels wide, so 12 values: two blocks of four for light, two for each color.
        // Only the first pixel differs from the one before: by 1023, in ten bits.
        let row = [[0x0A, 0, 0, 0, 0, 0].as_slice(), &[3, 0xFF, 0, 0]].concat();
        // The pair comes first if the number of values is not a multiple of eight.
        let image = decoded(&tiff(KODAK, 6, [3, 2], &[row, vec![0; 8]].concat()));
        let gray = crate::image::to_srgb(1023 << 4);
        assert_eq!(image.rgb[..9], [gray; 9]);
        assert_eq!(image.rgb[9..], [0; 9]);
    }

    #[test]
    fn old_files_say_when_and_with_what() {
        let read = |file: Vec<u8>| said(&mut Cursor::new(file)).unwrap();
        let canon = read(canon(&camera_jpeg()));
        assert_eq!(
            (&canon.make[..], &canon.model[..]),
            ("Canon", "Canon EOS 10D")
        );
        assert_eq!((canon.taken, canon.orientation), (Some(1_058_190_376), 8));
        assert_eq!((canon.iso, canon.aperture), (100.0, 8.0));
        assert_eq!((canon.exposure, canon.focal), (1.0 / 256.0, 50.0));
        let sigma = read(sigma_file());
        assert_eq!(
            (&sigma.model[..], sigma.taken),
            ("SIGMA SD10", Some(1_160_592_724))
        );
        assert_eq!(
            (sigma.exposure, sigma.focal, sigma.orientation),
            (0.004, 18.0, 6)
        );
    }

    #[test]
    fn damaged_files_never_panic() {
        let mut rng = Rng(7);
        let kodak = tiff(KODAK, 6, [300, 8], &[0x31; 2000]);
        let plain = tiff(1, 2, [8, 4], &[9; 96]);
        for original in [canon(&[1; 40]), sigma_file(), kodak, plain, minolta_file()] {
            for _ in 0..400 {
                let mut file = original.clone();
                for _ in 0..1 + rng.below(5) {
                    let at = match rng.below(2) {
                        0 => rng.below(file.len() as u64),
                        // The lists are at the end.
                        _ => file.len() as u64 - 1 - rng.below(200.min(file.len() as u64 - 1)),
                    };
                    file[at as usize] = rng.next_u64() as u8;
                }
                let _ = said(&mut Cursor::new(&file));
                let _ = any_preview(&file).map(|picture| crate::image::decode(&picture));
            }
        }
    }
}
