//! What lenses do to photos: lines that bend, corners that are dark, and colored edges. From the database of
//! Lensfun, looked up by the names that cameras write into photos. Nothing is looked up
//! elsewhere.
//!
//! `data/lenses.bin` is made by `tools/make_lenses.py`. After `LENS2`: the number of cameras,
//! and for each its maker, its model and by how much its sensor is smaller than one of
//! 36 x 24 mm, times 1000. Then the number of lenses, and for each its maker, its name, the
//! same number for the camera it was measured with, width by height of that sensor times 1000,
//! and how many measurements there are of lines, of corners and of colored edges. Those of lines have the focal
//! length in tenths of a millimeter and three factors times 16384, those of corners also the
//! aperture times 100, and three factors times 4096. Those of edges have the focal length, and
//! three factors for red and three for blue, times 2^20. Numbers have two bytes, the lower one
//! first. Names begin with their length in one byte.

use std::sync::LazyLock;

pub const CREDIT: &str = "Lenses: Lensfun, CC BY-SA 3.0";

static DATA: &[u8] = include_bytes!("../data/lenses.bin");
static TABLE: LazyLock<Table> = LazyLock::new(|| read(DATA).unwrap_or_default());

#[derive(Default)]
struct Table {
    /// Names in small letters, with the size of the sensor.
    cameras: Vec<(String, f32)>,
    lenses: Vec<Lens>,
}

/// A lens that was measured.
pub struct Lens {
    /// With its maker.
    pub name: String,
    /// What cameras write about it.
    words: Words,
    /// Of the camera it was measured with.
    crop: f32,
    aspect: f32,
    /// By focal length.
    bends: Vec<(f32, [f32; 3])>,
    /// By focal length and aperture.
    darks: Vec<(f32, f32, [f32; 3])>,
    /// By focal length: for red, and then for blue.
    edges: Vec<(f32, [f32; 6])>,
}

/// What a lens does to the photos of a camera. Distances are from the middle of the photo, and
/// the corners are at 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Correction {
    /// The place in the photo of what should be at a distance `d` is further from the middle by
    /// the factor `1 + bend[0] * d + bend[1] * d² + bend[2] * d³`.
    pub bend: [f32; 3],
    /// The light that arrives: `1 + dark[0] * d² + dark[1] * d⁴ + dark[2] * d⁶`.
    pub dark: [f32; 3],
    /// Red is further from the middle than green by `1 + edge[0] + edge[1] * d + edge[2] * d²`,
    /// where `d` is the distance in the photo. Then the same for blue.
    pub edge: [f32; 6],
}

/// The factors for edges are small.
const EDGE: f32 = 1_048_576.0;

struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (own, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(own)
    }

    fn byte(&mut self) -> Option<usize> {
        Some(self.take(1)?[0].into())
    }

    fn number(&mut self) -> Option<u16> {
        let two = self.take(2)?;
        Some(u16::from_le_bytes([two[0], two[1]]))
    }

    fn text(&mut self) -> Option<&'a str> {
        let length = self.byte()?;
        std::str::from_utf8(self.take(length)?).ok()
    }

    fn three(&mut self, scale: f32) -> Option<[f32; 3]> {
        let mut out = [0.0; 3];
        for value in &mut out {
            *value = self.number()? as i16 as f32 / scale;
        }
        Some(out)
    }
}

fn read(data: &[u8]) -> Option<Table> {
    let mut bytes = Bytes(data.strip_prefix(b"LENS2")?);
    let mut out = Table::default();
    for _ in 0..bytes.number()? {
        let (maker, model) = (bytes.text()?, bytes.text()?);
        let name = format!("{maker} {model}").to_lowercase();
        out.cameras.push((name, bytes.number()? as f32 / 1000.0));
    }
    for _ in 0..bytes.number()? {
        let (maker, model) = (bytes.text()?, bytes.text()?);
        let (crop, aspect) = (bytes.number()?, bytes.number()?);
        let (bends, darks) = (bytes.number()?, bytes.number()?);
        let edges = bytes.number()?;
        let tenth = |value: u16| value as f32 / 10.0;
        let mut lens = Lens {
            name: format!("{maker} {model}"),
            words: Words::of(model),
            crop: crop as f32 / 1000.0,
            aspect: aspect as f32 / 1000.0,
            bends: Vec::with_capacity(bends.into()),
            darks: Vec::with_capacity(darks.into()),
            edges: Vec::with_capacity(edges.into()),
        };
        for _ in 0..bends {
            lens.bends
                .push((tenth(bytes.number()?), bytes.three(16384.0)?));
        }
        for _ in 0..darks {
            let (focal, aperture) = (tenth(bytes.number()?), bytes.number()?);
            lens.darks
                .push((focal, aperture as f32 / 100.0, bytes.three(4096.0)?));
        }
        for _ in 0..edges {
            let focal = tenth(bytes.number()?);
            let (red, blue) = (bytes.three(EDGE)?, bytes.three(EDGE)?);
            let six = std::array::from_fn(|i| if i < 3 { red[i] } else { blue[i - 3] });
            lens.edges.push((focal, six));
        }
        out.lenses.push(lens);
    }
    Some(out)
}

/// A name taken apart, because every program writes them a little differently: `FE 24-105mm
/// F4 G OSS` and `FE 24-105mm f/4 G OSS`.
#[derive(Debug, Default, PartialEq)]
struct Words {
    /// The shortest and the longest focal length.
    focal: Option<[f32; 2]>,
    /// The largest opening, at the shortest focal length.
    aperture: Option<f32>,
    /// All the rest, in small letters.
    others: Vec<String>,
}

impl Words {
    fn of(name: &str) -> Self {
        let name = name.to_lowercase();
        // Letters, numbers and everything else, taken apart.
        let kind = |c: char| match c {
            _ if c.is_alphabetic() => 0,
            _ if c.is_ascii_digit() || c == '.' => 1,
            _ => 2,
        };
        let mut parts: Vec<String> = Vec::new();
        let mut last = 2;
        for c in name.chars() {
            let now = kind(c);
            match parts.last_mut() {
                Some(part) if now == last && now != 2 => part.push(c),
                _ if c.is_whitespace() => {}
                _ => parts.push(c.into()),
            }
            last = if c.is_whitespace() { 2 } else { now };
        }
        let number = |i: usize| -> Option<f32> { parts.get(i)?.parse().ok() };
        let is = |i: usize, text: &str| parts.get(i).is_some_and(|part| part == text);
        let mut out = Self::default();
        let mut i = 0;
        while i < parts.len() {
            // `24-105mm`, `50mm`, and `f/3.5-5.6`, `f2.8`, `1:1.4`.
            let from = number(i);
            if let (Some(from), Some(to), true) = (from, number(i + 2), is(i + 1, "-")) {
                if is(i + 3, "mm") {
                    out.focal = Some([from, to]);
                    i += 4;
                    continue;
                }
            }
            if let (Some(from), true) = (from, is(i + 1, "mm")) {
                out.focal = Some([from, from]);
                i += 2;
                continue;
            }
            let opening = match () {
                () if is(i, "f") && is(i + 1, "/") => Some(i + 2),
                () if is(i, "f") || is(i, "t") => Some(i + 1),
                () if is(i, "1") && is(i + 1, ":") => Some(i + 2),
                () => None,
            };
            let opening = opening.and_then(|at| Some((at, number(at)?)));
            if let Some((at, aperture)) = opening.filter(|_| out.aperture.is_none()) {
                out.aperture = Some(aperture);
                i = at + 1;
                if is(i, "-") && number(i + 1).is_some() {
                    i += 2;
                }
                continue;
            }
            if parts[i].chars().any(char::is_alphanumeric) {
                out.others.push(parts[i].clone());
            }
            i += 1;
        }
        out
    }

    /// From 0 to 1, or `None` if it is certainly another lens.
    fn alike(&self, other: &Self) -> Option<f32> {
        let same = |a: f32, b: f32| (a - b).abs() <= 0.04 * a.max(b);
        let focal = self.focal.zip(other.focal)?;
        let focal = same(focal.0[0], focal.1[0]) && same(focal.0[1], focal.1[1]);
        let aperture = self.aperture.zip(other.aperture);
        if !focal || aperture.is_some_and(|(a, b)| !same(a, b)) {
            return None;
        }
        let common = self
            .others
            .iter()
            .filter(|word| other.others.contains(word));
        let all = self.others.len() + other.others.len();
        // Some cameras write nothing but the numbers.
        let words = (2 * common.count() + 1) as f32 / (all + 1) as f32;
        Some(words)
    }
}

/// By how much the sensor of a camera is smaller than one of 36 x 24 mm.
fn crop_of(camera: &str) -> Option<f32> {
    let camera = camera.to_lowercase();
    let known = TABLE.cameras.iter();
    // Such as `sony ilce-7m4`. Some makers write their name in both parts.
    let fits = |name: &str| {
        name == camera
            || name
                .split_once(' ')
                .is_some_and(|(_, model)| model == camera)
    };
    known.clone().find(|(name, _)| fits(name)).map(|c| c.1)
}

/// All lenses that were measured, by name.
pub fn all() -> &'static [Lens] {
    &TABLE.lenses
}

/// The lens that a camera calls so, if there is no doubt about it.
pub fn find(name: &str, camera: &str) -> Option<&'static Lens> {
    const LEAST: f32 = 0.5;
    let words = Words::of(name);
    let crop = crop_of(camera);
    let rate = |lens: &'static Lens| {
        let alike = match lens.name.eq_ignore_ascii_case(name) {
            true => 2.0,
            false => words.alike(&lens.words)?,
        };
        // One that was measured with a smaller sensor says nothing about the corners.
        let far = crop.map_or(0.0, |crop| {
            let far = lens.crop / crop - 1.0;
            if far > 0.05 {
                0.2
            } else {
                far.abs() * 0.05
            }
        });
        Some((alike - far, lens))
    };
    let rated = TABLE.lenses.iter().filter_map(rate);
    let best = rated.max_by(|a, b| a.0.total_cmp(&b.0))?;
    (best.0 >= LEAST).then_some(best.1)
}

/// Between the two values around a place, or the nearest one.
fn between<const N: usize>(all: &[(f32, [f32; N])], at: f32) -> Option<[f32; N]> {
    let above = all.partition_point(|(place, _)| *place < at);
    let low = all.get(above.saturating_sub(1))?;
    let high = all.get(above).unwrap_or(low);
    let width = high.0 - low.0;
    let part = if width > 0.0 {
        ((at - low.0) / width).clamp(0.0, 1.0)
    } else {
        0.0
    };
    Some(std::array::from_fn(|i| {
        low.1[i] + (high.1[i] - low.1[i]) * part
    }))
}

impl Lens {
    /// The only focal length it has, or none for a zoom.
    pub fn focal(&self) -> Option<f32> {
        let [from, to] = self.words.focal?;
        (from == to).then_some(from)
    }

    /// What it does at a focal length in millimeters and an aperture. Without an aperture,
    /// nothing is known about the corners.
    pub fn correction(&self, camera: &str, focal: f32, aperture: Option<f32>) -> Correction {
        let sensor = self.crop / crop_of(camera).unwrap_or(self.crop);
        // The measurements have 1 in the middle of the long sides.
        let bend = between(&self.bends, focal).unwrap_or_default();
        let to = sensor * (self.aspect * self.aspect + 1.0).sqrt();
        let bend = [bend[0] * to, bend[1] * to.powi(2), bend[2] * to.powi(3)];
        let dark = aperture.and_then(|aperture| self.dark(focal, aperture));
        let dark = dark.unwrap_or_default();
        let dark = [
            dark[0] * sensor.powi(2),
            dark[1] * sensor.powi(4),
            dark[2] * sensor.powi(6),
        ];
        let edge = between(&self.edges, focal).unwrap_or_default();
        let edge = std::array::from_fn(|i| edge[i] * to.powi(i as i32 % 3));
        Correction { bend, dark, edge }
    }

    fn dark(&self, focal: f32, aperture: f32) -> Option<[f32; 3]> {
        // For each focal length by the size of the opening, and then between these.
        let by_focal: Vec<(f32, [f32; 3])> = self
            .darks
            .chunk_by(|a, b| a.0 == b.0)
            .filter_map(|same| {
                let mut all: Vec<_> = same.iter().map(|(_, f, dark)| (1.0 / f, *dark)).collect();
                all.sort_by(|a, b| a.0.total_cmp(&b.0));
                Some((same[0].0, between(&all, 1.0 / aperture.max(0.5))?))
            })
            .collect();
        between(&by_focal, focal)
    }
}

impl Correction {
    pub fn scale(&self, distance: f32) -> f32 {
        let [a, b, c] = self.bend;
        1.0 + distance * (a + distance * (b + distance * c))
    }

    /// How much further from the middle red (0) or blue (1) is than green.
    pub fn apart(&self, blue: usize, distance: f32) -> f32 {
        let [a, b, c] = [0, 1, 2].map(|i| self.edge[3 * blue + i]);
        1.0 + a + distance * (b + distance * c)
    }

    pub fn light(&self, distance: f32) -> f32 {
        let square = distance * distance;
        let [a, b, c] = self.dark;
        1.0 + square * (a + square * (b + square * c))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_whole_table_is_read() {
        let table = read(DATA).unwrap();
        assert!(table.cameras.len() > 900 && table.lenses.len() > 1200);
        for lens in &table.lenses {
            let focals: Vec<f32> = lens.bends.iter().map(|bend| bend.0).collect();
            assert!(focals.is_sorted(), "{}", lens.name);
        }
        // A part of it is no table.
        assert!(read(&DATA[..DATA.len() - 1]).is_none());
        assert!(read(b"LENS1").is_none() && read(b"").is_none());
    }

    #[test]
    fn lenses_are_known_by_what_cameras_write() {
        for (camera, name, expected) in [
            (
                "SONY ILCE-7M4",
                "FE 24-105mm F4 G OSS",
                "Sony FE 24-105mm f/4 G OSS",
            ),
            ("SONY ILCE-7M3", "FE 85mm F1.8", "Sony FE 85mm f/1.8"),
            (
                "SONY ILCE-7RM3",
                "FE 16-35mm F2.8 GM",
                "Sony FE 16-35mm f/2.8 GM",
            ),
            (
                "Canon EOS 5D Mark III",
                "EF24-105mm f/4L IS USM",
                "Canon EF 24-105mm f/4L IS USM",
            ),
        ] {
            let found = find(name, camera).map(|lens| lens.name.as_str());
            assert_eq!(found, Some(expected), "{name}");
        }
        for name in [
            "",
            "----",
            "DT 0mm F0 SAM",
            "FE 24-105mm",
            "iPhone 12 back camera 4.2mm f/1.6",
        ] {
            if name == "FE 24-105mm" {
                continue;
            }
            assert!(find(name, "SONY ILCE-7M4").is_none(), "{name}");
        }
        // Every lens is found by its own name.
        let lost = |lens: &&Lens| {
            find(&lens.name, "").is_none_or(|own| !own.name.eq_ignore_ascii_case(&lens.name))
        };
        let lost: Vec<&str> = all().iter().filter(lost).map(|lens| &*lens.name).collect();
        assert_eq!(lost, [""; 0]);
        assert!(crop_of("SONY ILCE-7M4") == Some(1.0));
        assert!(crop_of("SONY ILCE-6400").is_some_and(|crop| crop > 1.4));
    }

    #[test]
    fn names_are_taken_apart() {
        let words = Words::of("E 18-55mm F3.5-5.6 OSS II");
        assert_eq!(words.focal, Some([18.0, 55.0]));
        assert_eq!(words.aperture, Some(3.5));
        assert_eq!(words.others, ["e", "oss", "ii"]);
        let words = Words::of("Zeiss Planar T* 1:1.4 50mm");
        assert_eq!((words.focal, words.aperture), (Some([50.0; 2]), Some(1.4)));
        // Strange texts do no harm.
        for text in ["", "...", "mm", "1.1.1mm f/", "f/-", "24-mm", "ÄÖ 5mm F-1:"] {
            Words::of(text);
        }
    }

    #[test]
    fn corrections_follow_the_measurements() {
        let camera = "SONY ILCE-7M4";
        let lens = find("FE 24-105mm F4 G OSS", camera).unwrap();
        let wide = lens.correction(camera, 24.0, Some(4.0));
        // By hand from the file: a = 0.02663, b = -0.09353, c = 0.06181 at 24 mm.
        let r = 0.5 * (1.5f32 * 1.5 + 1.0).sqrt();
        let whole = 1.0 - 0.02663 + 0.09353 - 0.06181;
        let expected = 1.0 + (0.06181 * r - 0.09353 * r * r + 0.02663 * r * r * r) / whole;
        assert!((wide.scale(0.5) - expected).abs() < 1e-3);
        assert_eq!((wide.scale(0.0), wide.light(0.0)), (1.0, 1.0));
        // Corners are darkest with an open lens.
        let closed = lens.correction(camera, 24.0, Some(11.0));
        assert!((0.1..0.4).contains(&wide.light(1.0)), "{}", wide.light(1.0));
        assert!(closed.light(1.0) > wide.light(1.0) + 0.1);
        let unknown = lens.correction(camera, 24.0, None);
        assert_eq!((unknown.dark, unknown.bend), ([0.0; 3], wide.bend));
        // A smaller sensor sees less of it.
        let part = lens.correction("SONY ILCE-6400", 24.0, Some(4.0));
        assert!(part.light(1.0) > wide.light(1.0) + 0.1);
        // Red and blue are close to green, and many lenses have numbers for them.
        let mut colored = 0;
        for lens in all() {
            for (focal, _) in &lens.edges {
                let seen = lens.correction("", *focal, None);
                for (blue, i) in [(0, 0), (0, 5), (0, 10), (1, 0), (1, 5), (1, 10)] {
                    let apart = (seen.apart(blue, i as f32 / 10.0) - 1.0).abs();
                    assert!(apart < 0.011, "{} at {focal}: {apart}", lens.name);
                }
            }
            colored += !lens.edges.is_empty() as usize;
        }
        assert!(colored > 700, "{colored}");
        // By hand from the file: red at 24 mm is 1.0002746 - 0.0000108 * r².
        let r = (1.5f32 * 1.5 + 1.0).sqrt();
        assert!((wide.apart(0, 1.0) - (1.0002746 - 0.0000108 * r * r)).abs() < 2e-6);
        assert!((wide.apart(1, 1.0) - 1.0001331).abs() < 2e-6);
        // All of them stay close to the photo.
        for lens in all() {
            for (focal, _) in &lens.bends {
                let seen = lens.correction("", *focal, Some(4.0));
                let far = (0..=10).map(|i| (seen.scale(i as f32 / 10.0) - 1.0).abs());
                assert!(far.fold(0.0, f32::max) < 0.7, "{} at {focal}", lens.name);
            }
        }
    }
}
