use exif::{In, Tag, Value};
use memories_codec::image::{dimensions, heic_decoder, heic_size, is_heic};
use memories_codec::raw;
use memories_codec::zune_core::bytestream::{ZByteReaderTrait, ZCursor};
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

/// Nearly always enough for the headers.
const HEAD: u64 = 128 << 10;
/// Headers with large embedded previews. Nothing beyond this is searched.
const LARGE_HEAD: u64 = 16 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Metadata {
    /// As displayed, after applying the orientation.
    pub width: u32,
    pub height: u32,
    /// EXIF orientation, 1 to 8.
    pub orientation: u16,
    /// Seconds since 1970 in the camera's local time.
    pub taken: Option<i64>,
    pub device: Option<String>,
    /// Marked as Adobe RGB. Cameras often do not embed a profile then.
    pub adobe_rgb: bool,
}

/// Reads the start of a photo file. Fails if it is not a photo we know.
pub fn read_metadata(path: &Path) -> io::Result<Metadata> {
    let mut file = File::open(path)?;
    let mut head = Vec::new();
    file.by_ref().take(HEAD).read_to_end(&mut head)?;
    let unreadable = || io::Error::new(io::ErrorKind::InvalidData, "not a readable photo");
    if is_heic(&head) {
        // The metadata can be anywhere in the file, so let it be searched.
        file.rewind()?;
        return Metadata::of_heic(BufReader::new(file)).ok_or_else(unreadable);
    }
    if raw::is_raw(&head) {
        return Metadata::of_raw(&head, &mut file).ok_or_else(unreadable);
    }
    if dimensions(&head).is_none() && head.len() as u64 == HEAD {
        file.seek(SeekFrom::Start(HEAD))?;
        file.take(LARGE_HEAD - HEAD).read_to_end(&mut head)?;
    }
    Metadata::parse(&head).ok_or_else(unreadable)
}

impl Metadata {
    fn of_heic<T: ZByteReaderTrait>(file: T) -> Option<Self> {
        let decoder = heic_decoder(file).ok()?;
        let size = heic_size(&decoder)?;
        let exif = decoder
            .exif_data()
            .and_then(|data| exif::Reader::new().read_raw(data.clone()).ok());
        let mut out = Self::new(size, exif)?;
        // The size is upright already. The orientation in EXIF repeats what the
        // decoder has done.
        if out.orientation >= 5 {
            (out.width, out.height) = (out.height, out.width);
        }
        out.orientation = 1;
        Some(out)
    }

    /// The size is that of the preview, which is what can be shown.
    fn of_raw<T: Read + Seek>(head: &[u8], file: &mut T) -> Option<Self> {
        let preview = raw::find_preview(file)?;
        file.seek(SeekFrom::Start(preview.start)).ok()?;
        let mut picture = Vec::new();
        let size = LARGE_HEAD.min(preview.end - preview.start);
        file.take(size).read_to_end(&mut picture).ok()?;

        let container = if raw::is_cr3(head) {
            // The box holds a small TIFF file.
            let name = head.windows(4).position(|name| name == b"CMT1")?;
            Some(head[name + 4..].to_vec())
        } else if head.starts_with(b"II") || head.starts_with(b"MM") {
            let mut tiff = head.to_vec();
            // Some makers write another number, for the same structure.
            let normal: [u8; 2] = if tiff[0] == b'I' { [42, 0] } else { [0, 42] };
            tiff[2..4].copy_from_slice(&normal);
            Some(tiff)
        } else {
            None
        };
        // Only the start of the file is there, so parts can be missing.
        let mut reader = exif::Reader::new();
        reader.continue_on_error(true);
        let exif = container.and_then(|data| {
            reader
                .read_raw(data)
                .or_else(|error| error.distill_partial_result(|_| {}))
                .ok()
        });
        match exif {
            Some(exif) => Self::new(dimensions(&picture)?, Some(exif)),
            None => Self::parse(&picture),
        }
    }

    /// From the start of a file, or all of it. HEIC and RAW files have to be
    /// complete.
    pub fn parse(head: &[u8]) -> Option<Self> {
        if is_heic(head) {
            return Self::of_heic(ZCursor::new(head));
        }
        if raw::is_raw(head) {
            let start = &head[..head.len().min(HEAD as usize)];
            return Self::of_raw(start, &mut io::Cursor::new(head));
        }
        let mut container = io::Cursor::new(head);
        let exif = exif::Reader::new().read_from_container(&mut container);
        Self::new(dimensions(head)?, exif.ok())
    }

    /// `size` is as stored.
    fn new((width, height): (u32, u32), exif: Option<exif::Exif>) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        let mut out = Self {
            width,
            height,
            orientation: 1,
            taken: None,
            device: None,
            adobe_rgb: false,
        };
        // Missing or damaged EXIF is common and leaves these fields unknown.
        let Some(exif) = exif else {
            return Some(out);
        };
        let field = |tag| exif.get_field(tag, In::PRIMARY).map(|field| &field.value);
        if let Some(n @ 1..=8) = field(Tag::Orientation).and_then(|value| value.get_uint(0)) {
            out.orientation = n as u16;
            if n >= 5 {
                (out.width, out.height) = (height, width);
            }
        }
        out.taken = [Tag::DateTimeOriginal, Tag::DateTimeDigitized, Tag::DateTime]
            .into_iter()
            .find_map(|tag| seconds(ascii(field(tag)?)?));
        out.device = device_name(field(Tag::Make), field(Tag::Model));
        let index = field(Tag::InteroperabilityIndex).and_then(ascii);
        out.adobe_rgb = index.is_some_and(|name| name.starts_with(b"R03"));
        Some(out)
    }
}

fn ascii(value: &Value) -> Option<&[u8]> {
    match value {
        Value::Ascii(parts) => parts.first().map(Vec::as_slice),
        _ => None,
    }
}

/// Make and model, without the make repeated: `NIKON CORPORATION` and
/// `NIKON D750` give `NIKON D750`.
fn device_name(make: Option<&Value>, model: Option<&Value>) -> Option<String> {
    let text = |value: Option<&Value>| {
        let text = String::from_utf8_lossy(ascii(value?)?);
        let text: String = text.chars().filter(|c| !c.is_control()).take(64).collect();
        let text = text.trim().to_owned();
        (!text.is_empty()).then_some(text)
    };
    match (text(make), text(model)) {
        (Some(make), Some(model)) => {
            let brand = make.split_whitespace().next().unwrap_or(&make);
            let repeated = model.to_lowercase().starts_with(&brand.to_lowercase());
            Some(if repeated {
                model
            } else {
                format!("{brand} {model}")
            })
        }
        (make, model) => model.or(make),
    }
}

/// Parses `YYYY:MM:DD HH:MM:SS`. Cameras without a set clock write zeros.
fn seconds(text: &[u8]) -> Option<i64> {
    let date = exif::DateTime::from_ascii(text).ok()?;
    let in_range = date.year >= 1
        && (1..=12).contains(&date.month)
        && (1..=31).contains(&date.day)
        && date.hour < 24
        && date.minute < 60
        && date.second <= 60;
    if !in_range {
        return None;
    }
    // Days since 1970 in the Gregorian calendar, counting years from March.
    let (month, day) = (date.month as i64, date.day as i64);
    let year = date.year as i64 - (month <= 2) as i64;
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = year * 365 + year / 4 - year / 100 + year / 400 + day_of_year - 719_468;
    Some(days * 86_400 + date.hour as i64 * 3600 + date.minute as i64 * 60 + date.second as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_testkit::exif::Exif;
    use memories_testkit::photo::{jpeg, JpegSpec};
    use memories_testkit::raw::{file as raw_file, Layout};

    fn photo(make: &str, model: &str, taken: &str, orientation: u16) -> Vec<u8> {
        jpeg(&JpegSpec {
            width: 60,
            height: 40,
            exif: Some(Exif {
                make,
                model,
                taken,
                orientation,
            }),
            ..Default::default()
        })
    }

    #[test]
    fn reads_exif() {
        let file = photo("NIKON CORPORATION", "NIKON D750", "2024:06:03 12:30:05", 6);
        let expected = Metadata {
            width: 40,
            height: 60,
            orientation: 6,
            taken: Some(19_877 * 86_400 + 12 * 3600 + 30 * 60 + 5),
            device: Some("NIKON D750".into()),
            adobe_rgb: false,
        };
        assert_eq!(Metadata::parse(&file), Some(expected));
        let file = photo("Canon", "EOS R5", "0000:00:00 00:00:00", 1);
        let result = Metadata::parse(&file).unwrap();
        assert_eq!(result.device.as_deref(), Some("Canon EOS R5"));
        assert_eq!(result.taken, None);
    }

    /// Three directories, each pointing to the next, as cameras write them.
    #[test]
    fn recognizes_adobe_rgb_without_a_profile() {
        for (name, expected) in [(b"R03\0", true), (b"R98\0", false)] {
            let mut exif = b"Exif\0\0II*\0\x08\0\0\0".to_vec();
            // Position, tag, type, count and value of the only entry of each.
            let pointer = |to: u32| to.to_le_bytes();
            for (tag, kind, count, value) in [
                (0x8769u16, 4u16, 1u32, pointer(26)),
                (0xA005, 4, 1, pointer(44)),
                (0x0001, 2, 4, *name),
            ] {
                exif.extend(1u16.to_le_bytes());
                exif.extend(tag.to_le_bytes());
                exif.extend(kind.to_le_bytes());
                exif.extend(count.to_le_bytes());
                exif.extend(value);
                exif.extend(0u32.to_le_bytes());
            }
            let mut file = vec![0xFF, 0xD8, 0xFF, 0xE1];
            file.extend((exif.len() as u16 + 2).to_be_bytes());
            file.extend(exif);
            file.extend(&jpeg(&JpegSpec::default())[2..]);
            assert_eq!(Metadata::parse(&file).unwrap().adobe_rgb, expected);
        }
    }

    #[test]
    fn works_without_exif() {
        let result = Metadata::parse(&jpeg(&JpegSpec::default())).unwrap();
        assert_eq!((result.width, result.height), (640, 480));
        assert_eq!((result.taken, result.device), (None, None));
        assert_eq!(Metadata::parse(b"not a photo"), None);
    }

    #[test]
    fn reads_heic() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../codec/tests/data/photo.heic"
        );
        let expected = Metadata {
            width: 240,
            height: 320,
            // Turning is part of decoding.
            orientation: 1,
            taken: Some(19_877 * 86_400 + 12 * 3600 + 30 * 60 + 5),
            device: Some("Apple iPhone 15 Pro".into()),
            adobe_rgb: false,
        };
        assert_eq!(read_metadata(Path::new(path)).unwrap(), expected);
        let file = std::fs::read(path).unwrap();
        assert_eq!(Metadata::parse(&file), Some(expected));
    }

    #[test]
    fn reads_raw_files() {
        let large = jpeg(&JpegSpec {
            width: 1200,
            height: 800,
            ..Default::default()
        });
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("photo.raw");
        for layout in Layout::ALL {
            let file = raw_file(layout, &[], &large, 8);
            std::fs::write(&path, &file).unwrap();
            let result = read_metadata(&path).unwrap();
            assert_eq!(Metadata::parse(&file), Some(result.clone()), "{layout:?}");
            // Fujifilm keeps all of this inside the preview, which has none here.
            let known = layout != Layout::Fujifilm;
            let size = if known { (800, 1200) } else { (1200, 800) };
            assert_eq!((result.width, result.height), size, "{layout:?}");
            assert_eq!(result.device.is_some(), known, "{layout:?}");
            assert_eq!(result.taken.is_some(), known, "{layout:?}");
        }
    }

    #[test]
    fn known_dates() {
        assert_eq!(seconds(b"1970:01:01 00:00:00"), Some(0));
        assert_eq!(seconds(b"2000:02:29 00:00:01"), Some(951_782_401));
        assert_eq!(seconds(b"2024:13:01 00:00:00"), None);
        assert_eq!(seconds(b"garbage"), None);
    }
}
