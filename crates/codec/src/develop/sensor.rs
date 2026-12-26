//! Reads what a RAW file of a Sony camera says about its sensor data.

use super::lens::Lens;
use std::io::{Cursor, Read, Seek, SeekFrom};

/// Limits for damaged files.
const MAX_ENTRIES: u16 = 1000;
const MAX_NUMBERS: u32 = 64;
const MAX_PRIVATE: i64 = 256 << 10;
/// Of width or height. The largest sensors have less than half of it.
const MAX_SIDE: i64 = 32 << 10;
const MAX_PIXELS: i64 = 256 << 20;

/// What the cameras that were looked at have, for files that do not say it: the steps of
/// the curve, daylight, and colors.
const CURVE: [u16; 4] = [8000, 10_400, 12_900, 14_100];
const DAYLIGHT: [f32; 3] = [2.6, 1.0, 1.7];
const COLORS: [[f32; 3]; 3] = [
    [1.25, -0.19, -0.06],
    [-0.03, 1.24, -0.21],
    [0.04, -0.18, 1.14],
];

/// How pixels are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Form {
    /// Blocks of 16 bytes for 16 pixels of one color ("ARW2").
    Blocks,
    /// Two bytes for each pixel, the lower one first.
    Plain,
}

/// The part of the sensor that belongs to the photo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Crop {
    pub left: u32,
    pub top: u32,
    pub width: u32,
    pub height: u32,
}

/// Sensor data that can be developed.
#[derive(Clone, Debug, PartialEq)]
pub struct Sensor {
    /// All that is stored, with the edges that are not part of the photo.
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) form: Form,
    /// Where the pixels are in the file.
    pub(super) start: u64,
    pub(super) crop: Crop,
    /// Where the steps between stored values become larger.
    pub(super) curve: [u16; 4],
    pub(super) black: f32,
    pub(super) white: f32,
    /// For red, green and blue, so that gray becomes gray.
    pub(super) gains: [f32; 3],
    /// From colors of the sensor, after `gains`, to linear sRGB.
    pub(super) matrix: [[f32; 3]; 3],
    pub(super) lens: Lens,
}

/// Lists numbers of one directory by their tag.
struct Directory(Vec<(u16, Vec<i64>)>);

impl Directory {
    /// `base` is subtracted from positions of values.
    fn read<T: Read + Seek>(file: &mut T, at: u64, base: u64) -> Option<Self> {
        let count = read_at(file, at, 2)?;
        let count = u16::from_le_bytes([count[0], count[1]]).min(MAX_ENTRIES);
        let entries = read_at(file, at + 2, count as usize * 12)?;
        let mut out = Vec::new();
        for entry in entries.as_chunks::<12>().0 {
            let short = |at: usize| u16::from_le_bytes([entry[at], entry[at + 1]]);
            let long = |at: usize| u32::from_le_bytes([0, 1, 2, 3].map(|i| entry[at + i]));
            let items = long(4).min(MAX_NUMBERS) as usize;
            let size = match short(2) {
                1 | 7 => 1,
                3 | 8 => 2,
                4 | 9 | 13 => 4,
                _ => continue,
            };
            let bytes = if long(4) as u64 * size as u64 <= 4 {
                entry[8..].to_vec()
            } else {
                // One that is damaged does not spoil the others.
                let at = (long(8) as u64).checked_sub(base);
                match at.and_then(|at| read_at(file, at, items * size)) {
                    Some(bytes) => bytes,
                    None => continue,
                }
            };
            let numbers = bytes.chunks_exact(size).take(items).map(|b| {
                let value = b.iter().rev().fold(0u32, |n, &b| n << 8 | b as u32);
                match short(2) {
                    8 => value as u16 as i16 as i64,
                    9 => value as i32 as i64,
                    _ => value as i64,
                }
            });
            out.push((short(0), numbers.collect()));
        }
        Some(Self(out))
    }

    fn all(&self, tag: u16) -> Option<&[i64]> {
        let found = self.0.iter().find(|(t, _)| *t == tag)?;
        Some(&found.1)
    }

    fn some<const N: usize>(&self, tag: u16) -> Option<[i64; N]> {
        self.all(tag)?.get(..N)?.try_into().ok()
    }

    fn one(&self, tag: u16) -> Option<i64> {
        self.all(tag)?.first().copied()
    }
}

/// Exactly this many bytes, which the caller limits.
fn read_at<T: Read + Seek>(file: &mut T, at: u64, size: usize) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut out = Vec::new();
    file.take(size as u64).read_to_end(&mut out).ok()?;
    (out.len() == size).then_some(out)
}

/// The directory in the private data of Sony. It is scrambled: every four bytes are
/// combined with the next number of a sequence that follows from a key.
fn private<T: Read + Seek>(file: &mut T, main: &Directory) -> Option<Directory> {
    let number = |bytes: [i64; 4]| bytes.iter().rev().fold(0, |n, b| n << 8 | b);
    let list = Directory::read(file, number(main.some(0xC634)?) as u64, 0)?;
    let at = list.one(0x7200)? as u64;
    let size = list.one(0x7201)?.clamp(0, MAX_PRIVATE) as usize & !3;
    let mut bytes = read_at(file, at, size)?;
    unscramble(&mut bytes, number(list.some(0x7221)?) as u32);
    Directory::read(&mut Cursor::new(bytes), 0, at)
}

fn unscramble(bytes: &mut [u8], key: u32) {
    let mut noise = [0u32; 128];
    let mut last = key;
    for value in &mut noise[..4] {
        last = last.wrapping_mul(48_828_125).wrapping_add(1);
        *value = last;
    }
    noise[3] = noise[3] << 1 | (noise[0] ^ noise[2]) >> 31;
    for i in 4..127 {
        noise[i] = (noise[i - 4] ^ noise[i - 2]) << 1 | (noise[i - 3] ^ noise[i - 1]) >> 31;
    }
    for (i, word) in bytes.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let next = noise[i & 127] ^ noise[(i + 64) & 127];
        noise[(i + 127) & 127] = next;
        *word = (u32::from_be_bytes(*word) ^ next).to_be_bytes();
    }
}

impl Sensor {
    /// `None` if this is not a file of a Sony camera, or of a kind that cannot be
    /// developed. Reads only small parts of the file.
    pub fn read<T: Read + Seek>(file: &mut T) -> Option<Self> {
        let head = read_at(file, 0, 8)?;
        let first = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
        if &head[..4] != b"II*\0" {
            return None;
        }
        let main = Directory::read(file, first.into(), 0)?;
        let own = Directory::read(file, main.one(0x014A)? as u64, 0)?;
        let (width, height) = (own.one(0x0100)?, own.one(0x0101)?);
        let sides = 64..=MAX_SIDE;
        // Red and green, then green and blue.
        let known = own.all(0x828E) == Some(&[0, 1, 1, 2]) && own.one(0x0106) == Some(32_803);
        if !known || !sides.contains(&width) || !sides.contains(&height) {
            return None;
        }
        let pixels = width * height;
        let (start, stored) = (own.some::<1>(0x0111)?[0], own.some::<1>(0x0117)?[0]);
        let form = match own.one(0x0103)? {
            32_767 if stored == pixels && width % 32 == 0 => Form::Blocks,
            1 if stored == pixels * 2 && width % 2 == 0 => Form::Plain,
            _ => return None,
        };
        let length = file.seek(SeekFrom::End(0)).ok()?;
        if pixels > MAX_PIXELS || (start + stored) as u64 > length {
            return None;
        }

        // Older cameras have the rest only in the private data.
        let needed = [0x7310, 0x7313, 0xC620];
        let complete = needed.iter().all(|&tag| own.all(tag).is_some());
        let private = private(file, &main).unwrap_or(Directory(Vec::new()));
        let exif = main.one(0x8769).filter(|_| !complete);
        let exif = exif.and_then(|at| Directory::read(file, at as u64, 0));
        let find = |tag: u16| own.all(tag).or_else(|| private.all(tag));

        let crop = own.some(0xC61F).zip(own.some(0xC620)).or_else(|| {
            let [left, top, right, bottom] = private.some(0x74C3)?;
            Some(([left, top], [right - left, bottom - top]))
        });
        // In the middle, if nothing says where it is.
        let crop = crop.or_else(|| {
            let exif = exif.as_ref()?;
            let (w, h) = (exif.one(0xA002)?, exif.one(0xA003)?);
            Some(([(width - w) / 4 * 2, (height - h) / 4 * 2], [w, h]))
        });
        let ([left, top], [w, h]) = crop.unwrap_or(([0, 0], [width, height]));
        let fits = |at: i64, size: i64, all: i64| at >= 0 && size >= 32 && at + size <= all;
        if !fits(left, w, width) || !fits(top, h, height) {
            return None;
        }

        let black = find(0x7310).and_then(|black| black.first());
        let black = black.map_or(512, |&black| black).clamp(0, 4096);
        let white = own.one(0xC61D).unwrap_or(16_383).clamp(8192, 65_535);
        let gains = find(0x7313).and_then(|gains| match gains {
            &[red, green, _, blue, ..] if green > 0 => {
                Some([red, green, blue].map(|gain| gain as f32 / green as f32))
            }
            _ => None,
        });
        let usable = |gains: &[f32; 3]| gains.iter().all(|gain| (0.2..=16.0).contains(gain));
        let matrix = private.some::<9>(0x7800).and_then(|numbers| {
            let rows = [0, 3, 6].map(|at| [0, 1, 2].map(|i| numbers[at + i] as f32));
            let keeps_gray = |row: &[f32; 3]| (512.0..=2048.0).contains(&row.iter().sum::<f32>());
            rows.iter().all(keeps_gray).then(|| {
                rows.map(|row| {
                    let sum: f32 = row.iter().sum();
                    row.map(|value| value / sum)
                })
            })
        });
        Some(Self {
            width: width as u32,
            height: height as u32,
            form,
            start: start as u64,
            crop: Crop {
                left: left as u32,
                top: top as u32,
                width: w as u32,
                height: h as u32,
            },
            curve: own
                .some(0x7010)
                .map_or(CURVE, |curve| curve.map(|v| v.clamp(0, 65_535) as u16)),
            black: black as f32,
            white: white as f32,
            gains: gains.filter(usable).unwrap_or(DAYLIGHT),
            matrix: matrix.unwrap_or(COLORS),
            lens: Lens::read(|tag| own.all(tag)),
        })
    }

    /// Of the photo, before applying the orientation.
    /// The file says what the lens does, and it is corrected when the photo is developed.
    pub fn knows_lens(&self) -> bool {
        self.lens != Lens::default()
    }

    pub fn size(&self) -> (u32, u32) {
        (self.crop.width, self.crop.height)
    }
}
