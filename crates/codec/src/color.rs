//! Color profiles. Everything the app draws is sRGB, so photos in other color
//! spaces are converted, or they would look dull.

use crate::image::{heic_decoder, is_heic, Image, Rgba};
use crate::other;
use zune_jpeg::zune_core::bytestream::ZCursor;

/// Larger profiles are not for cameras or screens.
const MAX_PROFILE: usize = 4 << 20;

/// XYZ relative to D50, as in profiles, to linear sRGB.
const TO_SRGB: [[f32; 3]; 3] = [
    [3.133_856, -1.6168667, -0.4906146],
    [-0.9787684, 1.9161415, 0.0334540],
    [0.0719453, -0.2289914, 1.4052427],
];

/// How to convert a color space to sRGB.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    /// Linear light for each 8-bit value of red, green and blue.
    pub curves: Box<[[f32; 256]; 3]>,
    /// From linear light in the color space to linear sRGB, by rows.
    pub matrix: [[f32; 3]; 3],
}

fn srgb_curve(x: f32) -> f32 {
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

fn u32_at(data: &[u8], at: usize) -> Option<usize> {
    let bytes = data.get(at..at.checked_add(4)?)?;
    Some(u32::from_be_bytes(bytes.try_into().ok()?) as usize)
}

/// A signed number with 16 binary places.
fn fixed_at(data: &[u8], at: usize) -> Option<f32> {
    Some(u32_at(data, at)? as u32 as i32 as f32 / 65_536.0)
}

impl Profile {
    /// Cameras can store Adobe RGB without a profile, marked only in EXIF.
    pub fn adobe_rgb() -> Option<Self> {
        let gamma = |x: f32| x.powf(563.0 / 256.0);
        let columns = [
            [0.60974, 0.31111, 0.01947],
            [0.20528, 0.62567, 0.06087],
            [0.14919, 0.06322, 0.74457],
        ];
        Self::new([&gamma, &gamma, &gamma], columns)
    }
    /// From the numbers that the standards have for primary colors and curves. Light that is
    /// brighter than white paper is clipped.
    fn standard([primaries, curve]: [u16; 2]) -> Option<Self> {
        let columns = match primaries {
            9 => [
                [0.67348, 0.27904, -0.00194],
                [0.16566, 0.67534, 0.02998],
                [0.12505, 0.04561, 0.79686],
            ],
            11 | 12 => [
                [0.51512, 0.24120, -0.00105],
                [0.29198, 0.69225, 0.04189],
                [0.15710, 0.06657, 0.78407],
            ],
            _ => [
                [0.43607, 0.22249, 0.01392],
                [0.38515, 0.71687, 0.09708],
                [0.14307, 0.06061, 0.71410],
            ],
        };
        let curve = match curve {
            // White paper has 203 of 10 000 candelas.
            16 => |x: f32| {
                let x = x.powf(1.0 / 78.84375);
                let part = (x - 0.8359375).max(0.0) / (18.851_563 - 18.6875 * x);
                part.powf(1.0 / 0.15930176) * 10_000.0 / 203.0
            },
            // White paper is at three quarters.
            18 => |x: f32| {
                let light = |x: f32| match x <= 0.5 {
                    true => x * x / 3.0,
                    false => (((x - 0.559_910_7) / 0.178_832_77).exp() + 0.284_668_92) / 12.0,
                };
                light(x) / light(0.75)
            },
            4 => |x: f32| x.powf(2.2),
            8 => |x: f32| x,
            _ => srgb_curve,
        };
        Self::new([&curve, &curve, &curve], columns)
    }

    /// The profile embedded in a JPEG, PNG or HEIC file. `None` if there is none, if
    /// it is sRGB anyway, or if it is of a kind that photos do not use.
    pub fn embedded(file: &[u8]) -> Option<Self> {
        if is_heic(file) {
            let decoder = heic_decoder(ZCursor::new(file)).ok()?;
            return Self::parse(decoder.icc_data()?);
        }
        if let Some(colors) = other::avif_colors(file) {
            return Self::standard(colors);
        }
        let icc = icc_of_jpeg(file).or_else(|| icc_of_png(file));
        Self::parse(&icc.or_else(|| other::icc(file))?)
    }

    fn new(curves: [&dyn Fn(f32) -> f32; 3], columns: [[f32; 3]; 3]) -> Option<Self> {
        let curves = Box::new(
            curves.map(|curve| std::array::from_fn(|i| curve(i as f32 / 255.0).clamp(0.0, 1.0))),
        );
        let matrix: [[f32; 3]; 3] = std::array::from_fn(|row| {
            std::array::from_fn(|column| (0..3).map(|i| TO_SRGB[row][i] * columns[column][i]).sum())
        });
        let mut numbers = matrix.iter().flatten().chain(curves.iter().flatten());
        if !numbers.all(|n| n.is_finite()) {
            return None;
        }
        // Converting sRGB to itself would only cost time and precision.
        let same_primaries = (0..9).all(|i| {
            let unit = (i / 3 == i % 3) as u32 as f32;
            (matrix[i / 3][i % 3] - unit).abs() < 0.02
        });
        let same_curve = curves.iter().all(|curve| {
            let mut values = curve.iter().enumerate();
            values.all(|(i, v)| (v - srgb_curve(i as f32 / 255.0)).abs() < 0.01)
        });
        (!same_primaries || !same_curve).then_some(Self { curves, matrix })
    }

    /// Reads an ICC profile made of three curves and a matrix, which is what
    /// cameras, phones and editors embed.
    fn parse(icc: &[u8]) -> Option<Self> {
        if icc.get(36..40)? != b"acsp" || icc.get(16..24)? != b"RGB XYZ " {
            return None;
        }
        let count = u32_at(icc, 128)?.min(100);
        let tag = |name: &[u8; 4]| {
            let entry = (0..count)
                .map(|i| 132 + i * 12)
                .find(|&at| icc.get(at..at + 4) == Some(name))?;
            let start = u32_at(icc, entry + 4)?;
            icc.get(start..start.checked_add(u32_at(icc, entry + 8)?)?)
        };
        let column = |name| {
            let data = tag(name).filter(|data| data.starts_with(b"XYZ "))?;
            Some([fixed_at(data, 8)?, fixed_at(data, 12)?, fixed_at(data, 16)?])
        };
        let curve = |name| curve(tag(name)?);
        let (r, g, b) = (curve(b"rTRC")?, curve(b"gTRC")?, curve(b"bTRC")?);
        Self::new(
            [&*r, &*g, &*b],
            [column(b"rXYZ")?, column(b"gXYZ")?, column(b"bXYZ")?],
        )
    }

    /// Converts pixels to sRGB. Colors that sRGB does not have are clipped.
    pub fn apply(&self, image: &mut Image) {
        self.convert::<3>(&mut image.rgb);
    }

    /// The same for [`Rgba`] pixels.
    pub fn apply_rgba(&self, image: &mut Rgba) {
        self.convert::<4>(&mut image.pixels);
    }

    /// A part of an image with four bytes for each pixel. So that several threads can share one.
    pub fn apply_part(&self, pixels: &mut [u8]) {
        self.convert::<4>(pixels);
    }

    /// Converts the first three of every `N` bytes.
    fn convert<const N: usize>(&self, bytes: &mut [u8]) {
        for pixel in bytes.as_chunks_mut::<N>().0 {
            let linear: [f32; 3] = std::array::from_fn(|c| self.curves[c][pixel[c] as usize]);
            for (out, row) in pixel.iter_mut().zip(&self.matrix) {
                let value = row[0] * linear[0] + row[1] * linear[1] + row[2] * linear[2];
                *out = crate::image::to_srgb((value.clamp(0.0, 1.0) * 65_535.0) as u16);
            }
        }
    }
}

type Curve = Box<dyn Fn(f32) -> f32>;

/// A `curv` or `para` tag: from stored values to linear light, both 0 to 1.
fn curve(data: &[u8]) -> Option<Curve> {
    if data.starts_with(b"curv") {
        let count = u32_at(data, 8)?;
        let at = |i: usize| {
            let bytes = data.get(12 + i * 2..14 + i * 2)?;
            Some(u16::from_be_bytes([bytes[0], bytes[1]]))
        };
        return Some(match count {
            0 => Box::new(|x| x),
            1 => {
                let gamma = at(0)? as f32 / 256.0;
                Box::new(move |x: f32| x.powf(gamma))
            }
            2..=65_536 => {
                let table: Vec<f32> = (0..count)
                    .map(|i| Some(at(i)? as f32 / 65_535.0))
                    .collect::<Option<_>>()?;
                Box::new(move |x: f32| {
                    let place = x * (table.len() - 1) as f32;
                    let low = (place as usize).min(table.len() - 2);
                    table[low] + (table[low + 1] - table[low]) * (place - low as f32)
                })
            }
            _ => return None,
        });
    }
    if !data.starts_with(b"para") {
        return None;
    }
    let kind = u16::from_be_bytes([*data.get(8)?, *data.get(9)?]);
    let needed = [1, 3, 4, 5, 7].get(kind as usize)?;
    let p: Vec<f32> = (0..*needed)
        .map(|i| fixed_at(data, 12 + i * 4))
        .collect::<Option<_>>()?;
    let get = move |i: usize| p.get(i).copied().unwrap_or(0.0);
    // All kinds are (a x + b)^g + e above d, and c x + f below it.
    let (g, a, b) = (get(0), if kind == 0 { 1.0 } else { get(1) }, get(2));
    let (c, d, e, f) = match kind {
        0 => (0.0, f32::MIN, 0.0, 0.0),
        1 => (0.0, -b / a, 0.0, 0.0),
        2 => (0.0, -b / a, get(3), get(3)),
        3 => (get(3), get(4), 0.0, 0.0),
        _ => (get(3), get(4), get(5), get(6)),
    };
    Some(Box::new(move |x: f32| {
        if x >= d {
            (a * x + b).max(0.0).powf(g) + e
        } else {
            c * x + f
        }
    }))
}

/// Joins the parts of a profile, which can span several segments.
fn icc_of_jpeg(file: &[u8]) -> Option<Vec<u8>> {
    const NAME: &[u8] = b"ICC_PROFILE\0";
    let mut rest = file.strip_prefix(&[0xFF, 0xD8])?;
    let mut parts: Vec<(u8, &[u8])> = Vec::new();
    while let [0xFF, marker, tail @ ..] = rest {
        if *marker == 0xFF {
            rest = &rest[1..];
            continue;
        }
        // The compressed image begins, and no profile follows it.
        if *marker == 0xDA {
            break;
        }
        let [a, b, ..] = tail else { break };
        let length = u16::from_be_bytes([*a, *b]) as usize;
        let Some(body) = tail.get(2..length) else {
            break;
        };
        if let (0xE2, Some([number, _, data @ ..])) = (*marker, body.strip_prefix(NAME)) {
            parts.push((*number, data));
        }
        rest = &tail[length..];
    }
    parts.sort_by_key(|part| part.0);
    let size: usize = parts.iter().map(|part| part.1.len()).sum();
    let found = (1..=MAX_PROFILE).contains(&size);
    found.then(|| parts.iter().flat_map(|part| part.1).copied().collect())
}

fn icc_of_png(file: &[u8]) -> Option<Vec<u8>> {
    let limits = png::Limits { bytes: 64 << 20 };
    let decoder = png::Decoder::new_with_limits(std::io::Cursor::new(file), limits);
    let reader = decoder.read_info().ok()?;
    let profile = reader.info().icc_profile.as_ref()?;
    (profile.len() <= MAX_PROFILE).then(|| profile.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_known_by_number() {
        assert_eq!(Profile::standard([1, 13]), None);
        for (primaries, curve, white) in [(12, 13, 255), (9, 16, 148), (9, 18, 191)] {
            let profile = Profile::standard([primaries, curve]).unwrap();
            let sum = |row: [f32; 3]| row.iter().sum::<f32>();
            assert!(profile
                .matrix
                .iter()
                .all(|row| (sum(*row) - 1.0).abs() < 0.01));
            // Paper stays white.
            assert!((profile.curves[1][white] - 1.0).abs() < 0.03, "{curve}");
            assert!(profile.curves[1][white / 2] < 0.3);
        }
    }
    use memories_testkit::photo::{jpeg, JpegSpec};
    use memories_testkit::Rng;

    fn fixed(value: f32) -> [u8; 4] {
        ((value * 65_536.0).round() as i32).to_be_bytes()
    }

    /// A minimal profile: matrix columns and one curve for all colors.
    fn icc(columns: [[f32; 3]; 3], curve: &[u8]) -> Vec<u8> {
        let mut data = vec![0; 128];
        data[16..24].copy_from_slice(b"RGB XYZ ");
        data[36..40].copy_from_slice(b"acsp");
        data.extend(6u32.to_be_bytes());
        let mut body = Vec::new();
        let start = 132 + 6 * 12;
        for (name, column) in [b"rXYZ", b"gXYZ", b"bXYZ"].into_iter().zip(columns) {
            data.extend(name);
            data.extend((start as u32 + body.len() as u32).to_be_bytes());
            data.extend(20u32.to_be_bytes());
            body.extend(b"XYZ \0\0\0\0");
            column.iter().for_each(|v| body.extend(fixed(*v)));
        }
        for name in [b"rTRC", b"gTRC", b"bTRC"] {
            data.extend(name);
            data.extend((start as u32 + body.len() as u32).to_be_bytes());
            data.extend((curve.len() as u32).to_be_bytes());
        }
        data.extend(body);
        data.extend(curve);
        data
    }

    const P3: [[f32; 3]; 3] = [
        [0.51512, 0.24120, -0.00105],
        [0.29198, 0.69225, 0.04189],
        [0.15710, 0.06657, 0.78407],
    ];
    const SRGB: [[f32; 3]; 3] = [
        [0.43607, 0.22249, 0.01392],
        [0.38515, 0.71687, 0.09708],
        [0.14307, 0.06061, 0.71410],
    ];

    /// The sRGB curve as a parametric tag.
    fn srgb_tag() -> Vec<u8> {
        let mut tag = b"para\0\0\0\0\0\x03\0\0".to_vec();
        let numbers = [2.4, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045];
        numbers.iter().for_each(|v| tag.extend(fixed(*v)));
        tag
    }

    fn convert(profile: &Profile, color: [u8; 3]) -> [u8; 3] {
        let mut image = Image::new(1, 1);
        image.rgb.copy_from_slice(&color);
        profile.apply(&mut image);
        [image.rgb[0], image.rgb[1], image.rgb[2]]
    }

    fn assert_close(actual: [u8; 3], expected: [u8; 3]) {
        let close = actual.iter().zip(expected).all(|(a, b)| a.abs_diff(b) <= 2);
        assert!(close, "{actual:?} instead of {expected:?}");
    }

    #[test]
    fn converts_known_colors() {
        let p3 = Profile::parse(&icc(P3, &srgb_tag())).unwrap();
        // Expected value computed from the chromaticities of both color spaces.
        assert_close(convert(&p3, [128, 128, 128]), [128, 128, 128]);
        assert_close(convert(&p3, [200, 100, 50]), [215, 93, 31]);
        assert_close(convert(&p3, [255, 0, 0]), [255, 0, 0]);
        let adobe = Profile::adobe_rgb().unwrap();
        assert_close(convert(&adobe, [255, 255, 255]), [255, 255, 255]);
        // Gray has the same brightness although the curves differ.
        let [r, g, b] = convert(&adobe, [128, 128, 128]);
        assert!(r == g && g == b && r.abs_diff(127) <= 2, "{r} {g} {b}");
        // The same number means a stronger red in Adobe RGB.
        let [r, g, b] = convert(&adobe, [180, 80, 80]);
        assert!(r > 195 && g < 82 && b < 82, "{r} {g} {b}");
    }

    #[test]
    fn leaves_srgb_alone() {
        assert_eq!(Profile::parse(&icc(SRGB, &srgb_tag())), None);
        let gamma = b"curv\0\0\0\0\0\0\0\x01\x01\0";
        assert!(Profile::parse(&icc(SRGB, gamma)).is_some(), "linear light");
        assert_eq!(Profile::embedded(&jpeg(&JpegSpec::default())), None);
    }

    #[test]
    fn reads_tables_and_profiles_in_parts() {
        let mut table = b"curv\0\0\0\0\0\0\x04\0".to_vec();
        for i in 0..1024 {
            let value = srgb_curve(i as f32 / 1023.0) * 65_535.0;
            table.extend((value as u16).to_be_bytes());
        }
        let whole = icc(P3, &table);
        let expected = Profile::parse(&whole).unwrap();
        assert_close(convert(&expected, [200, 100, 50]), [215, 93, 31]);

        let mut file = vec![0xFF, 0xD8];
        let (first, second) = whole.split_at(700);
        // Stored in the wrong order, which is allowed.
        for (number, part) in [(2u8, second), (1, first)] {
            file.extend([0xFF, 0xE2]);
            file.extend((part.len() as u16 + 16).to_be_bytes());
            file.extend(b"ICC_PROFILE\0");
            file.extend([number, 2]);
            file.extend(part);
        }
        file.extend(&jpeg(&JpegSpec::default())[2..]);
        assert_eq!(Profile::embedded(&file), Some(expected));
    }

    #[test]
    fn damaged_profiles_never_panic() {
        let original = icc(P3, &srgb_tag());
        let mut rng = Rng(8);
        for _ in 0..20_000 {
            let mut data = original.clone();
            for _ in 0..1 + rng.below(4) {
                let i = rng.below(data.len() as u64) as usize;
                data[i] = rng.next_u64() as u8;
            }
            data.truncate(1 + rng.below(data.len() as u64 * 2) as usize);
            if let Some(profile) = Profile::parse(&data) {
                convert(&profile, [10, 200, 100]);
            }
        }
    }
}
