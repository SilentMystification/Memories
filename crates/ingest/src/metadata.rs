use crate::caption;
use crate::scan::is_video;
use exif::{Context, In, Tag, Value};
use memories_codec::develop;
use memories_codec::image::{dimensions, heic_decoder, heic_size, is_heic};
use memories_codec::other;
use memories_codec::raw;
use memories_codec::zune_core::bytestream::{ZByteReaderTrait, ZCursor};
use memories_core::Shot;
use memories_video::{time, Info, Taken};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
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
    /// The serial number of the body of the camera.
    pub serial: Option<String>,
    /// Latitude and longitude in millionths of a degree.
    pub location: Option<[i32; 2]>,
    pub shot: Shot,
    pub lens: Option<String>,
    /// What other programs have written about it.
    pub caption: Option<String>,
    /// Marked as Adobe RGB. Cameras often do not embed a profile then.
    pub adobe_rgb: bool,
    /// Milliseconds that a video lasts, or 0.
    pub duration: u32,
}

/// Reads the start of a photo file, or the headers of a video. Fails if it is neither
/// that we know.
pub fn read_metadata(path: &Path) -> io::Result<Metadata> {
    let mut file = crate::open(path)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if is_video(&name) {
        let info = memories_video::read(file);
        let info = info.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no video"))?;
        return Ok(Metadata::of_video(info, &name, time::here));
    }
    let mut head = Vec::new();
    file.by_ref().take(HEAD).read_to_end(&mut head)?;
    let unreadable = || io::Error::new(io::ErrorKind::InvalidData, "not a readable photo");
    if is_heic(&head) {
        // The metadata can be anywhere in the file, so let it be searched.
        file.rewind()?;
        return Metadata::of_heic(BufReader::new(file)).ok_or_else(unreadable);
    }
    let mut whole = BufReader::new(&mut file);
    if let Some(kind) = other::kind(&mut whole) {
        return Metadata::of_other(kind, &mut whole).ok_or_else(unreadable);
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
    /// `here` gives the time on clocks here for a time in the world, for videos that do
    /// not say where they were taken.
    fn of_video(video: Info, name: &str, here: impl Fn(i64) -> i64) -> Self {
        // Cameras that write a JPEG for each picture say everything in the first one.
        let first = video.first_frame.as_deref().and_then(Self::parse);
        let (taken, device, location) = match first {
            Some(first) => (first.taken, first.device, first.location),
            None => (None, None, None),
        };
        let written = match video.taken {
            Some(Taken::Local(time)) => Some(time),
            Some(Taken::World(time)) => {
                let named = time::by_name(time, name, video.duration);
                Some(named.unwrap_or_else(|| here(time)))
            }
            None => None,
        };
        Self {
            width: video.width,
            height: video.height,
            // Turning is part of decoding.
            orientation: 1,
            taken: taken.or(written).or_else(|| time::in_name(name)),
            device: device.or_else(|| joined(video.make, video.model)),
            location: location.or(video.location),
            shot: Shot::default(),
            lens: None,
            serial: None,
            caption: None,
            adobe_rgb: false,
            duration: video.duration,
        }
    }

    fn of_heic<T: ZByteReaderTrait>(file: T) -> Option<Self> {
        let decoder = heic_decoder(file).ok()?;
        let size = heic_size(&decoder)?;
        let exif = decoder
            .exif_data()
            .and_then(|data| exif::Reader::new().read_raw(data.clone()).ok());
        let mut out = Self::new(size, exif, &[])?;
        // The size is upright already. The orientation in EXIF repeats what the
        // decoder has done.
        if out.orientation >= 5 {
            (out.width, out.height) = (out.height, out.width);
        }
        out.orientation = 1;
        Some(out)
    }

    /// What is said about them can be at the end of the file, so all of it is needed.
    fn of_other<T: BufRead + Seek>(kind: other::Kind, file: &mut T) -> Option<Self> {
        let size = other::size(kind, &mut *file)?;
        file.rewind().ok()?;
        let mut head = Vec::new();
        file.by_ref().take(HEAD).read_to_end(&mut head).ok()?;
        file.rewind().ok()?;
        let exif = match other::exif(kind, &mut *file) {
            Some(exif) => exif::Reader::new().read_raw(exif),
            None => {
                file.rewind().ok()?;
                exif::Reader::new().read_from_container(file)
            }
        };
        let mut out = Self::new(size, exif.ok(), &head)?;
        if other::is_turned(kind) {
            (out.width, out.height, out.orientation) = (size.0, size.1, 1);
        }
        Some(out)
    }

    /// The size is that of what can be shown: the preview, or the sensor data if we develop it.
    fn of_raw<T: Read + Seek>(head: &[u8], file: &mut T) -> Option<Self> {
        let mut picture = Vec::new();
        if let Some(preview) = raw::find_preview(file) {
            file.seek(SeekFrom::Start(preview.start)).ok()?;
            let size = LARGE_HEAD.min(preview.end - preview.start);
            file.take(size).read_to_end(&mut picture).ok()?;
        } else {
            let mut whole = Vec::new();
            file.rewind().ok()?;
            file.read_to_end(&mut whole).ok()?;
            picture = raw::any_preview(&whole)?.into_owned();
        }

        let said = raw::said(file);
        let container = if raw::is_cr3(head) {
            // The box holds a small TIFF file.
            let name = head.windows(4).position(|name| name == b"CMT1")?;
            Some(head[name + 4..].to_vec())
        } else if let Some(at) = minolta_exif(head) {
            Some(head[at..].to_vec())
        } else if said.is_none() && (head.starts_with(b"II") || head.starts_with(b"MM")) {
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
        let Some(exif) = exif else {
            let mut out = Self::parse(&picture)?;
            if let Some(said) = said {
                out.add(said);
            }
            return Some(out);
        };
        let preview = dimensions(&picture)?;
        let sensor = develop::worthy(file, preview);
        let size = sensor.map_or(preview, |sensor| sensor.size());
        let mut out = Self::new(size, Some(exif), head)?;
        if out.location.is_none() && raw::is_cr3(head) {
            out.location = cr3_location(head);
        }
        if out.location.is_none() {
            out.location = Self::parse(&picture).and_then(|preview| preview.location);
        }
        Some(out)
    }
    /// What old RAW files say in their own way.
    fn add(&mut self, said: raw::Said) {
        if said.orientation >= 5 && self.orientation == 1 {
            (self.width, self.height) = (self.height, self.width);
        }
        if self.orientation == 1 {
            self.orientation = said.orientation.max(1);
        }
        self.taken = self.taken.or(said.taken);
        if self.device.is_none() {
            self.device = joined(Some(said.make), Some(said.model));
        }
        let number = |value: f32, factor: f32| (value * factor).round().max(0.0);
        if self.shot == Shot::default() {
            self.shot = Shot {
                time: number(said.exposure, 1e6) as u32,
                aperture: number(said.aperture, 100.0) as u16,
                iso: number(said.iso, 1.0) as u32,
                focal: number(said.focal, 10.0) as u16,
                ..Default::default()
            };
        }
    }

    /// From the start of a file, or all of it. HEIC and RAW files have to be
    /// complete.
    pub fn parse(head: &[u8]) -> Option<Self> {
        if is_heic(head) {
            return Self::of_heic(ZCursor::new(head));
        }
        let mut whole = io::Cursor::new(head);
        if let Some(kind) = other::kind(&mut whole) {
            return Self::of_other(kind, &mut whole);
        }
        if raw::is_raw(head) {
            let start = &head[..head.len().min(HEAD as usize)];
            return Self::of_raw(start, &mut io::Cursor::new(head));
        }
        let mut container = io::Cursor::new(head);
        let exif = exif::Reader::new().read_from_container(&mut container);
        Self::new(dimensions(head)?, exif.ok(), head)
    }

    /// `size` is as stored.
    /// `head` is the beginning of the file, for captions.
    fn new((width, height): (u32, u32), exif: Option<exif::Exif>, head: &[u8]) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        let mut out = Self {
            width,
            height,
            orientation: 1,
            taken: None,
            device: None,
            serial: None,
            location: None,
            shot: Shot::default(),
            lens: None,
            caption: None,
            adobe_rgb: false,
            duration: 0,
        };
        out.caption = caption::find(exif.as_ref(), head);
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
        out.shot = shot(&field);
        out.lens = field(Tag::LensModel).and_then(|value| name(Some(value)));
        out.serial = field(Tag::BodySerialNumber).and_then(|value| name(Some(value)));
        let gps = [
            Tag::GPSLatitudeRef,
            Tag::GPSLatitude,
            Tag::GPSLongitudeRef,
            Tag::GPSLongitude,
        ];
        out.location = location(gps.map(field));
        let index = field(Tag::InteroperabilityIndex).and_then(ascii);
        out.adobe_rgb = index.is_some_and(|name| name.starts_with(b"R03"));
        Some(out)
    }
}

/// Files of Minolta have a TIFF file with the description in them.
fn minolta_exif(head: &[u8]) -> Option<usize> {
    if !head.starts_with(b"\0MRM") {
        return None;
    }
    let number = |at: usize| Some(u32::from_be_bytes(head.get(at..at + 4)?.try_into().ok()?));
    let mut at = 8usize;
    while head.get(at..at + 4)? != b"\0TTW" {
        at = at.checked_add(8 + number(at + 4)? as usize)?;
    }
    (at + 8 < head.len()).then_some(at + 8)
}

/// Numbers that make no sense are the same as none.
fn shot<'a>(field: &dyn Fn(Tag) -> Option<&'a Value>) -> Shot {
    let number = |tag, factor: f64, most: f64| {
        let number = match field(tag)? {
            Value::Rational(parts) => parts.first().filter(|v| v.denom != 0)?.to_f64(),
            Value::SRational(parts) => parts.first().filter(|v| v.denom != 0)?.to_f64(),
            value => value.get_uint(0)? as f64,
        };
        let number = (number * factor).round();
        (number.abs() <= most).then_some(number)
    };
    let iso = number(Tag::PhotographicSensitivity, 1.0, 1e7).unwrap_or(0.0);
    // There is no room for more in the usual place.
    let more = || number(Tag::RecommendedExposureIndex, 1.0, 1e7);
    let iso = if iso == 65_535.0 {
        more().unwrap_or(iso)
    } else {
        iso
    };
    let exact = |tag, factor, most: u32| number(tag, factor, most as f64).unwrap_or(0.0).max(0.0);
    Shot {
        time: exact(Tag::ExposureTime, 1e6, u32::MAX) as u32,
        aperture: exact(Tag::FNumber, 100.0, u16::MAX.into()) as u16,
        iso: iso as u32,
        bias: number(Tag::ExposureBiasValue, 100.0, 3000.0).unwrap_or(0.0) as i16,
        focal: exact(Tag::FocalLength, 10.0, u16::MAX.into()) as u16,
        bracket: number(Tag::ExposureMode, 1.0, 2.0) == Some(2.0),
    }
}

/// The box with the location holds a TIFF file of its own, whose first directory has
/// what is in a directory for GPS elsewhere.
fn cr3_location(head: &[u8]) -> Option<[i32; 2]> {
    let name = head.windows(4).position(|name| name == b"CMT4")?;
    let mut reader = exif::Reader::new();
    reader.continue_on_error(true);
    let exif = reader
        .read_raw(head[name + 4..].to_vec())
        .or_else(|error| error.distill_partial_result(|_| {}))
        .ok()?;
    let field = |number| exif.get_field(Tag(Context::Tiff, number), In::PRIMARY);
    location([1, 2, 3, 4].map(|number| field(number).map(|field| &field.value)))
}

/// From the directions and degrees of latitude and longitude, in this order.
/// Devices that did not know it write zeros, or a fraction of zero.
fn location([south, latitude, west, longitude]: [Option<&Value>; 4]) -> Option<[i32; 2]> {
    let degrees = |value: Option<&Value>, most: f64| {
        let Value::Rational(parts) = value? else {
            return None;
        };
        let mut sum = 0.0;
        for (part, unit) in parts.iter().zip([1.0, 60.0, 3600.0]) {
            if part.denom == 0 {
                return None;
            }
            sum += part.to_f64() / unit;
        }
        (!parts.is_empty() && sum <= most).then_some(sum)
    };
    let sign = |value: Option<&Value>, plus: u8, minus: u8| {
        let first = ascii(value?)?.first()?.to_ascii_uppercase();
        (first == plus || first == minus).then_some(if first == minus { -1.0 } else { 1.0 })
    };
    let latitude = degrees(latitude, 90.0)? * sign(south, b'N', b'S')?;
    let longitude = degrees(longitude, 180.0)? * sign(west, b'E', b'W')?;
    let at = [latitude, longitude].map(|v| (v * 1e6).round() as i32);
    (at != [0, 0]).then_some(at)
}

fn ascii(value: &Value) -> Option<&[u8]> {
    match value {
        Value::Ascii(parts) => parts.first().map(Vec::as_slice),
        _ => None,
    }
}

fn name(value: Option<&Value>) -> Option<String> {
    let text = String::from_utf8_lossy(ascii(value?)?);
    let text: String = text.chars().filter(|c| !c.is_control()).take(64).collect();
    let text = text.trim().to_owned();
    // Of a lens without electronics, cameras write dashes.
    let known = text.chars().any(char::is_alphanumeric);
    known.then_some(text)
}

fn device_name(make: Option<&Value>, model: Option<&Value>) -> Option<String> {
    joined(name(make), name(model))
}

/// Make and model, without the make repeated: `NIKON CORPORATION` and
/// `NIKON D750` give `NIKON D750`.
fn joined(make: Option<String>, model: Option<String>) -> Option<String> {
    match (make, model) {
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
    let day = [date.year.into(), date.month.into(), date.day.into()];
    let clock = [date.hour.into(), date.minute.into(), date.second.into()];
    let ([year, month, day], [hour, minute, second]) = (day, clock);
    time::seconds([year, month, day, hour, minute, second])
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_testkit::exif::Exif;
    use memories_testkit::photo::{jpeg, JpegSpec};
    use memories_testkit::raw::{file as raw_file, Layout};
    use memories_testkit::video::{avi, mp4, mts, Maker, Mp4};

    fn photo(make: &str, model: &str, taken: &str, orientation: u16) -> Vec<u8> {
        jpeg(&JpegSpec {
            width: 60,
            height: 40,
            exif: Some(Exif {
                make,
                model,
                taken,
                orientation,
                gps: None,
                shot: None,
            }),
            ..Default::default()
        })
    }

    #[test]
    fn reads_the_exposure() {
        let shot = memories_testkit::exif::Shot {
            time: [1, 250],
            aperture: [56, 10],
            iso: 400,
            bias: [-7, 10],
            focal: 24,
            bracket: true,
            lens: "FE 24-105mm F4 G OSS",
        };
        let read = |shot| {
            let file = jpeg(&JpegSpec {
                width: 60,
                height: 40,
                exif: Some(Exif {
                    make: "SONY",
                    model: "ILCE-7M4",
                    taken: "2024:06:03 12:30:05",
                    orientation: 1,
                    gps: Some([48.0, 11.0]),
                    shot: Some(shot),
                }),
                ..Default::default()
            });
            Metadata::parse(&file).unwrap()
        };
        let found = read(shot);
        let expected = Shot {
            time: 4000,
            aperture: 560,
            iso: 400,
            bias: -70,
            focal: 240,
            bracket: true,
        };
        assert_eq!(found.shot, expected);
        assert_eq!(found.lens.as_deref(), Some("FE 24-105mm F4 G OSS"));
        assert!(found.taken.is_some() && found.location.is_some());
        // A lens without electronics, and numbers without sense.
        let found = read(memories_testkit::exif::Shot {
            time: [1, 0],
            aperture: [0, 0],
            bias: [i32::MIN, 1],
            focal: u32::MAX,
            bracket: false,
            lens: "----",
            ..shot
        });
        let iso = 400;
        assert_eq!(
            found.shot,
            Shot {
                iso,
                ..Default::default()
            }
        );
        assert_eq!(found.lens, None);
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
            location: None,
            shot: Shot::default(),
            lens: None,
            serial: None,
            caption: None,
            adobe_rgb: false,
            duration: 0,
        };
        assert_eq!(Metadata::parse(&file), Some(expected));
        let file = photo("Canon", "EOS R5", "0000:00:00 00:00:00", 1);
        let result = Metadata::parse(&file).unwrap();
        assert_eq!(result.device.as_deref(), Some("Canon EOS R5"));
        assert_eq!(result.taken, None);
    }

    #[test]
    fn reads_the_location() {
        for (at, expected) in [
            ([52.4997, 13.4034], Some([52_499_700, 13_403_400])),
            ([-33.8568, -70.5], Some([-33_856_800, -70_500_000])),
            ([0.0, 0.0], None),
            ([95.0, 10.0], None),
            ([5.0, 181.0], None),
        ] {
            let file = jpeg(&JpegSpec {
                exif: Some(Exif {
                    make: "Test",
                    model: "One",
                    taken: "2024:06:03 12:30:05",
                    orientation: 1,
                    gps: Some(at),
                    shot: None,
                }),
                ..Default::default()
            });
            let result = Metadata::parse(&file).unwrap();
            assert_eq!(result.location, expected, "{at:?}");
            assert!(result.taken.is_some(), "the rest is still read");
        }
    }

    #[test]
    fn damaged_locations_are_none() {
        let part = |num, denom| exif::Rational { num, denom };
        let number = |parts: &[(u32, u32)]| {
            Value::Rational(parts.iter().map(|&(a, b)| part(a, b)).collect())
        };
        let text = |text: &[u8]| Value::Ascii(vec![text.to_vec()]);
        let (north, east) = (text(b"N"), text(b"E"));
        let good = number(&[(12, 1), (30, 1), (0, 1)]);
        let read = |a: &Value, b: &Value, c: &Value, d: &Value| {
            location([Some(a), Some(b), Some(c), Some(d)])
        };
        let expected = Some([12_500_000, 12_500_000]);
        assert_eq!(read(&north, &good, &east, &good), expected);
        // Only degrees with a fraction, as some phones write.
        let decimal = number(&[(125_000, 10_000)]);
        assert_eq!(read(&north, &decimal, &east, &good), expected);
        for bad in [
            number(&[]),
            number(&[(0, 0), (0, 0), (0, 0)]),
            number(&[(u32::MAX, 1), (u32::MAX, 1), (u32::MAX, 1)]),
            text(b"12"),
        ] {
            assert_eq!(read(&north, &bad, &east, &good), None);
        }
        assert_eq!(read(&text(b""), &good, &east, &good), None);
        assert_eq!(read(&text(b"X"), &good, &east, &good), None);
        assert_eq!(
            location([None, Some(&good), Some(&east), Some(&good)]),
            None
        );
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
            location: None,
            shot: Shot::default(),
            lens: None,
            serial: None,
            caption: None,
            adobe_rgb: false,
            duration: 0,
        };
        assert_eq!(read_metadata(Path::new(path)).unwrap(), expected);
        let file = std::fs::read(path).unwrap();
        assert_eq!(Metadata::parse(&file), Some(expected));
    }

    #[test]
    fn reads_tiff_and_webp() {
        let files: [&[u8]; 2] = [
            include_bytes!("../../codec/tests/data/rgb.tif"),
            include_bytes!("../../codec/tests/data/photo.webp"),
        ];
        for file in files {
            let read = Metadata::parse(file).unwrap();
            // Turned by its orientation.
            assert_eq!((read.width, read.height), (24, 40));
            assert_eq!(read.orientation, 6);
            assert_eq!(read.device.as_deref(), Some("Maker Model"));
            assert!(read.taken.is_some());
        }
        for (file, size, device) in [
            (
                &include_bytes!("../../codec/tests/data/photo.avif")[..],
                (24, 40),
                Some("Maker Model"),
            ),
            (
                &include_bytes!("../../codec/tests/data/lossy.jxl")[..],
                (40, 24),
                None,
            ),
            (
                &include_bytes!("../../codec/tests/data/photo.jxl")[..],
                (40, 24),
                Some("Maker Model"),
            ),
            (
                &include_bytes!("../../codec/tests/data/simple.psd")[..],
                (40, 24),
                Some("Maker Model"),
            ),
            (
                &include_bytes!("../../codec/tests/data/simple.jp2")[..],
                (40, 24),
                None,
            ),
        ] {
            let read = Metadata::parse(file).unwrap();
            assert_eq!(((read.width, read.height), read.orientation), (size, 1));
            assert_eq!(read.device.as_deref(), device);
        }
        let gif = include_bytes!("../../codec/tests/data/moving.gif");
        assert_eq!(Metadata::parse(gif).unwrap().width, 40);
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
            let place = (layout == Layout::Cr3).then_some([52_500_000, -13_400_000]);
            assert_eq!(result.location, place, "{layout:?}");
        }
    }

    #[test]
    fn reads_videos() {
        let dir = tempfile::tempdir().unwrap();
        let taken = 19_877 * 86_400 + 12 * 3600 + 30 * 60 + 5;
        let read = |name: &str, file: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, file).unwrap();
            read_metadata(&path)
        };
        for maker in Maker::ALL {
            let file = mp4(&Mp4 {
                maker,
                rotation: 90,
                ..Default::default()
            });
            // The name tells the time zone if the file does not.
            let video = read("VID_20240603_123005.mp4", &file).unwrap();
            assert_eq!((video.width, video.height), (360, 640));
            assert_eq!((video.taken, video.duration), (Some(taken), 12_500));
            let device = match maker {
                Maker::Android => None,
                Maker::Samsung => Some("samsung SM-G986U"),
                Maker::Apple => Some("Apple iPhone 13"),
                Maker::Sony => Some("SONY ILCE-7M4"),
                Maker::GoPro => Some("GoPro HERO9 Black"),
                Maker::Nikon => Some("NIKON D3200"),
            };
            assert_eq!(video.device.as_deref(), device);
        }
        let file = photo("Nintendo", "Nintendo 3DS", "2024:06:03 12:30:05", 1);
        let video = read("HNI_0001.AVI", &avi(&[file.clone(), file], [60, 40], 50)).unwrap();
        assert_eq!((video.taken, video.duration), (Some(taken), 100));
        assert_eq!(video.device.as_deref(), Some("Nintendo 3DS"));
        assert_eq!(read("00001.MTS", &mts(3)).unwrap().taken, Some(taken));
        assert!(read("a.mov", b"not a video").is_err());
        assert!(read("b.mp4", &photo("A", "B", "", 1)).is_err());
    }

    #[test]
    fn a_video_without_a_time_zone_was_taken_here() {
        let info = |file: &[u8]| memories_video::read(io::Cursor::new(file)).unwrap();
        let video = info(&mp4(&Mp4::default()));
        let taken = Metadata::of_video(video, "clip.mp4", |world| world + 3600).taken;
        assert_eq!(taken, Some(19_877 * 86_400 + 11 * 3600 + 30 * 60 + 5));
    }

    #[test]
    fn known_dates() {
        assert_eq!(seconds(b"1970:01:01 00:00:00"), Some(0));
        assert_eq!(seconds(b"2000:02:29 00:00:01"), Some(951_782_401));
        assert_eq!(seconds(b"2024:13:01 00:00:00"), None);
        assert_eq!(seconds(b"garbage"), None);
    }
}
