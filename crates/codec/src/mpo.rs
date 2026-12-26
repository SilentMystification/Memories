//! Files for 3D (`.mpo`): one complete JPEG for each eye, one after the other.
//!
//! The first has a segment that says where the others are and what they are for ("Multi-
//! Picture Format", CIPA DC-007). If it is missing or damaged, the next JPEG after the end of
//! the first is taken.

use crate::image::{dimensions, message, Error};

/// The spec allows any number, but no camera has more lenses.
const MOST_PICTURES: usize = 16;

/// What the list says that a picture is for.
const TYPE: u32 = 0xFF_FFFF;
/// The same scene, seen from another place.
const DISPARITY: u32 = 0x02_0002;
const NOT_SAID: u32 = 0;
/// The same picture, but smaller: 640 or 1920 pixels wide, or a bit less.
const SMALLER: std::ops::RangeInclusive<u32> = 0x01_0001..=0x01_0002;

const NUMBER_OF_THIS: u16 = 0xB101;
const ENTRIES: u16 = 0xB002;

/// The pictures for the left and the right eye, as JPEG files. An error if there are not two
/// that belong together. Only headers are read, so either can still be damaged.
pub fn eyes(file: &[u8]) -> Result<[&[u8]; 2], Error> {
    let mut pictures = listed(file).unwrap_or_default();
    if pictures.len() < 2 {
        pictures = following(file).unwrap_or_default();
    }
    let size = dimensions(file).ok_or_else(|| message("damaged header"))?;
    // Smaller ones are previews, or show something else.
    pictures.retain(|picture| dimensions(picture) == Some(size));
    let [first, second, ..] = pictures[..] else {
        return Err(message("no picture for the other eye"));
    };
    // They are counted from the left. Without numbers, the left one is first, as in the
    // files of all cameras that were tried.
    Ok(match (number(first), number(second)) {
        (Some(a), Some(b)) if b < a => [second, first],
        _ => [first, second],
    })
}

/// A smaller version of the photo in the same file, as Sony cameras write it. Its longest
/// side has at least `longest` pixels. `None` unless everything says that it still belongs
/// to the photo: programs that change a photo may leave the list as it was.
pub fn smaller(file: &[u8], longest: u32) -> Option<&[u8]> {
    let index = Index::find(file)?;
    let entries = entries(&index)?;
    let first = entries.first().filter(|first| first.offset == 0)?;
    let ends = |picture: &[u8]| {
        let zeros = picture.iter().rev().take_while(|byte| **byte == 0).count();
        picture[..picture.len() - zeros].ends_with(&[0xFF, 0xD9])
    };
    if !ends(file.get(..first.size)?) {
        return None;
    }
    let (width, height) = dimensions(file)?;
    let fits = |entry: &Entry| {
        let picture = entry.picture(&index, file)?;
        let (w, h) = dimensions(picture)?;
        let [a, b] = [w as u64 * height as u64, h as u64 * width as u64];
        // 1616 x 1080 stands for 3:2, which is off by a quarter of a percent.
        let same_shape = a.abs_diff(b) * 200 <= a;
        let enough = w.max(h) >= longest && w < width;
        (same_shape && enough && picture.starts_with(&[0xFF, 0xD8, 0xFF]) && ends(picture))
            .then_some((w, picture))
    };
    let found = entries.iter().filter(|entry| SMALLER.contains(&entry.kind));
    let found = found.filter_map(fits);
    found.min_by_key(|(width, _)| *width).map(|(_, p)| p)
}

/// The segment with the list, from its TIFF header on, and where that is in the file.
struct Index<'a> {
    data: &'a [u8],
    start: usize,
    little: bool,
}

impl<'a> Index<'a> {
    fn find(file: &'a [u8]) -> Option<Self> {
        let found = segments(file).find(|(marker, start, data)| {
            *marker == 0xE2 && *start < file.len() && data.starts_with(b"MPF\0")
        });
        let (_, start, data) = found?;
        let data = &data[4..];
        let little = match data.get(..4)? {
            b"II*\0" => true,
            b"MM\0*" => false,
            _ => return None,
        };
        Some(Self {
            data,
            start: start + 4,
            little,
        })
    }

    fn short(&self, at: usize) -> Option<u16> {
        let bytes = self.data.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if self.little {
            u16::from_le_bytes(bytes)
        } else {
            u16::from_be_bytes(bytes)
        })
    }

    fn long(&self, at: usize) -> Option<u32> {
        let bytes = self.data.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if self.little {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        })
    }

    /// Count and value of a tag in the list at `at`, and where the next list is.
    fn tag(&self, at: usize, tag: u16) -> (Option<(u32, u32)>, Option<usize>) {
        let count = self.short(at).unwrap_or(0) as usize;
        let mut entries = (0..count).map(|i| at + 2 + 12 * i);
        let entry = entries.find(|entry| self.short(*entry) == Some(tag));
        let value = entry.and_then(|entry| Some((self.long(entry + 4)?, self.long(entry + 8)?)));
        let next = self.long(at + 2 + 12 * count).filter(|next| *next > 0);
        (value, next.map(|next| next as usize))
    }
}

/// What the list says about a picture.
struct Entry {
    kind: u32,
    size: usize,
    /// Counted from the header of the list, except for the first picture.
    offset: usize,
}

impl Entry {
    /// As much of it as there is.
    fn picture<'a>(&self, index: &Index, file: &'a [u8]) -> Option<&'a [u8]> {
        let start = match self.offset {
            0 => 0,
            offset => index.start.checked_add(offset)?,
        };
        let end = start.checked_add(self.size)?.min(file.len());
        file.get(start..end)
    }
}

fn entries(index: &Index) -> Option<Vec<Entry>> {
    let list = index.long(4)? as usize;
    let (bytes, entries) = index.tag(list, ENTRIES).0?;
    let count = (bytes as usize / 16).min(MOST_PICTURES);
    let entry = |i: usize| {
        let entry = (entries as usize).checked_add(16 * i)?;
        Some(Entry {
            kind: index.long(entry)? & TYPE,
            size: index.long(entry + 4)? as usize,
            offset: index.long(entry + 8)? as usize,
        })
    };
    (0..count).map(entry).collect()
}

/// The pictures in the list of the first one that show the same from another place.
fn listed(file: &[u8]) -> Option<Vec<&[u8]>> {
    let index = Index::find(file)?;
    let entries = entries(&index)?.into_iter();
    let views = entries.filter(|entry| entry.kind == DISPARITY || entry.kind == NOT_SAID);
    let pictures = views.filter_map(|entry| entry.picture(&index, file));
    Some(
        pictures
            .filter(|p| p.starts_with(&[0xFF, 0xD8, 0xFF]))
            .collect(),
    )
}

/// The number of a picture among all views, counted from the left. Each says its own.
fn number(picture: &[u8]) -> Option<u32> {
    let index = Index::find(picture)?;
    // Only the first picture has a list of all before it.
    let mut list = index.long(4)? as usize;
    for _ in 0..2 {
        let (value, next) = index.tag(list, NUMBER_OF_THIS);
        if let Some((_, number)) = value {
            // All bits set means that it is not known.
            return Some(number).filter(|number| (1..u32::MAX).contains(number));
        }
        list = next?;
    }
    None
}

/// JPEGs directly behind each other, without a list.
fn following(file: &[u8]) -> Option<Vec<&[u8]>> {
    let end = end(file)?;
    let rest = &file[end..];
    let next = rest.windows(3).position(|w| w == [0xFF, 0xD8, 0xFF])?;
    Some(vec![&file[..end], &rest[next..]])
}

/// Where a JPEG ends.
fn end(file: &[u8]) -> Option<usize> {
    let mut at = segments(file)
        .last()
        .map(|(_, start, data)| start + data.len())?;
    // From here on, in the compressed data, two bytes that are a marker are one.
    loop {
        at += file.get(at..)?.iter().position(|byte| *byte == 0xFF)?;
        match *file.get(at + 1)? {
            0xD9 => return Some(at + 2),
            0xFF => at += 1,
            0x00 | 0xD0..=0xD7 => at += 2,
            // A progressive JPEG has more segments between its scans.
            _ => {
                let length = file.get(at + 2..at + 4)?;
                at += 2 + u16::from_be_bytes([length[0], length[1]]).max(2) as usize;
            }
        }
    }
}

/// Marker, place and contents of the segments of a JPEG, up to the first compressed data.
fn segments(file: &[u8]) -> impl Iterator<Item = (u8, usize, &[u8])> {
    let mut at = file.starts_with(&[0xFF, 0xD8]).then_some(2);
    std::iter::from_fn(move || {
        let mut from = at?;
        while file.get(from..from + 2)? == [0xFF, 0xFF] {
            from += 1;
        }
        let head = file.get(from..from + 4).filter(|head| head[0] == 0xFF)?;
        let length = u16::from_be_bytes([head[2], head[3]]) as usize;
        let data = file.get(from + 4..from + 2 + length.max(2))?;
        at = (head[1] != 0xDA).then_some(from + 2 + length.max(2));
        Some((head[1], from + 4, data))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::decode;
    use memories_testkit::photo::{jpeg, mpo, JpegSpec, Views};
    use memories_testkit::Rng;

    fn picture(seed: u64, width: u16) -> Vec<u8> {
        jpeg(&JpegSpec {
            width,
            height: 48,
            seed,
            progressive: seed == 2,
            ..Default::default()
        })
    }

    #[test]
    fn finds_both_eyes() {
        let pictures = [picture(1, 64), picture(2, 64)];
        let shown = pictures.each_ref().map(|picture| decode(picture).unwrap());
        for (views, swapped) in [
            (Views::Numbered([1, 2]), false),
            (Views::Numbered([2, 1]), true),
            (Views::Listed, false),
            (Views::Unlisted, false),
        ] {
            let file = mpo(&pictures, views);
            let eyes = eyes(&file).unwrap().map(|eye| decode(eye).unwrap());
            let expected = if swapped {
                [shown[1].clone(), shown[0].clone()]
            } else {
                shown.clone()
            };
            assert!(eyes == expected, "{views:?}");
        }
    }

    #[test]
    fn a_smaller_version_is_only_taken_if_it_belongs_to_the_photo() {
        let sized = |seed, width, height| {
            jpeg(&JpegSpec {
                width,
                height,
                seed,
                ..Default::default()
            })
        };
        let (photo, small) = (sized(1, 600, 400), sized(1, 162, 108));
        let file = mpo(&[photo.clone(), small.clone()], Views::Smaller);
        assert!(smaller(&file, 100) == Some(&small[..]));
        assert!(smaller(&file, 162) == Some(&small[..]));
        assert_eq!(smaller(&file, 163), None);
        // Nor is it the other eye.
        assert!(eyes(&file).is_err());

        // Another shape, as after a crop.
        let other = mpo(&[photo.clone(), sized(1, 160, 90)], Views::Smaller);
        assert_eq!(smaller(&other, 100), None);
        // The other eye is not a smaller version.
        let eye = mpo(&[photo.clone(), small.clone()], Views::Listed);
        assert_eq!(smaller(&eye, 100), None);
        assert_eq!(smaller(&photo, 100), None);
        // Cut off, and changed by a program that kept the list.
        assert_eq!(smaller(&file[..file.len() - 20], 100), None);
        let mut changed = file.clone();
        changed.splice(300..300, [0; 7]);
        assert_eq!(smaller(&changed, 100), None);
    }

    #[test]
    fn one_picture_is_not_enough() {
        let one = picture(1, 64);
        assert!(eyes(&one).is_err());
        assert!(eyes(b"hello").is_err());
        assert!(eyes(&[]).is_err());
        // A preview is not the other eye.
        for views in [Views::Listed, Views::Unlisted] {
            assert!(eyes(&mpo(&[one.clone(), picture(2, 32)], views)).is_err());
        }
        // The second one is cut off right at its start.
        let file = mpo(&[one.clone(), picture(2, 64)], Views::Unlisted);
        assert!(eyes(&file[..one.len() + 20]).is_err());
    }

    #[test]
    fn damaged_files_do_no_harm() {
        let mut rng = Rng(5);
        for views in [Views::Numbered([1, 2]), Views::Unlisted, Views::Smaller] {
            let original = mpo(&[picture(1, 64), picture(2, 64)], views);
            for _ in 0..3000 {
                let mut file = original.clone();
                for _ in 0..1 + rng.below(4) {
                    // Mostly where the headers are.
                    let most = if rng.below(2) == 0 { 300 } else { file.len() };
                    let at = rng.below(most as u64) as usize;
                    file[at] = rng.next_u64() as u8;
                }
                if rng.below(3) == 0 {
                    file.truncate(rng.below(file.len() as u64) as usize);
                }
                if let Ok([a, b]) = eyes(&file) {
                    assert!(a.len() <= file.len() && b.len() <= file.len());
                }
                let _ = smaller(&file, 1);
            }
        }
    }
}
