use crate::{exif::Exif, Rng};
use jpeg_encoder::{ColorType, Encoder, SamplingFactor};

#[derive(Clone, Copy, Debug)]
pub enum Sampling {
    S444,
    S422,
    S420,
    Gray,
}

pub struct JpegSpec<'a> {
    pub width: u16,
    pub height: u16,
    pub seed: u64,
    pub quality: u8,
    pub sampling: Sampling,
    /// MCUs between restart markers. Zero means none.
    pub restart_interval: u16,
    pub progressive: bool,
    pub exif: Option<Exif<'a>>,
}

impl Default for JpegSpec<'_> {
    fn default() -> Self {
        Self {
            width: 640,
            height: 480,
            seed: 1,
            quality: 90,
            sampling: Sampling::S420,
            restart_interval: 0,
            progressive: false,
            exif: None,
        }
    }
}

/// Smooth color, hard edges and noise, so blocks vary in compressed size as
/// they do in real photos.
pub fn rgb_pixels(width: u32, height: u32, seed: u64) -> Vec<u8> {
    let mut rng = Rng(seed);
    let phase = rng.below(256) as u32;
    let mut out = Vec::with_capacity(width as usize * height as usize * 3);
    for y in 0..height {
        for x in 0..width {
            let detail = (x / 64 + y / 64) % 3;
            let noise = (rng.next_u64() % (1 + 24 * detail as u64)) as u32;
            let edge = if (x / 37 + y / 53) % 5 == 0 { 70 } else { 0 };
            let r = (x * 255 / width + phase) % 256;
            let g = y * 255 / height;
            let b = (x + y) * 255 / (width + height);
            out.extend([r, g, b].map(|c| (c + noise + edge).min(255) as u8));
        }
    }
    out
}

pub fn jpeg(spec: &JpegSpec) -> Vec<u8> {
    let rgb = rgb_pixels(spec.width.into(), spec.height.into(), spec.seed);
    let mut out = Vec::new();
    let mut encoder = Encoder::new(&mut out, spec.quality);
    encoder.set_sampling_factor(match spec.sampling {
        Sampling::S444 | Sampling::Gray => SamplingFactor::F_1_1,
        Sampling::S422 => SamplingFactor::F_2_1,
        Sampling::S420 => SamplingFactor::F_2_2,
    });
    if spec.restart_interval > 0 {
        encoder.set_restart_interval(spec.restart_interval);
    }
    encoder.set_progressive(spec.progressive);
    if let Some(exif) = &spec.exif {
        encoder
            .add_app_segment(1, &exif.to_app1())
            .expect("EXIF fits in one segment");
    }
    let result = if matches!(spec.sampling, Sampling::Gray) {
        let gray: Vec<u8> = rgb.as_chunks::<3>().0.iter().map(|p| p[1]).collect();
        encoder.encode(&gray, spec.width, spec.height, ColorType::Luma)
    } else {
        encoder.encode(&rgb, spec.width, spec.height, ColorType::Rgb)
    };
    result.expect("encoding to memory succeeds");
    out
}

/// How the pictures in a file for 3D are found.
#[derive(Clone, Copy, Debug)]
pub enum Views {
    /// A list, and each picture says which one it is, counted from the left.
    Numbered([u32; 2]),
    Listed,
    /// The second is the same picture, but smaller, for previews.
    Smaller,
    /// One simply follows the other.
    Unlisted,
}

/// A file for 3D (`.mpo`) from the JPEG for each eye.
pub fn mpo(pictures: &[Vec<u8>; 2], views: Views) -> Vec<u8> {
    let numbers = match views {
        Views::Unlisted => return pictures.concat(),
        Views::Numbered(numbers) => Some(numbers),
        Views::Listed | Views::Smaller => None,
    };
    let own = |number: u32| {
        let mut out = 1u16.to_be_bytes().to_vec();
        out.extend([0xB1, 0x01, 0, 4, 0, 0, 0, 1]);
        out.extend(number.to_be_bytes());
        out.extend([0; 4]);
        out
    };
    let segment = |tiff: &[u8]| {
        let length = (2 + 4 + tiff.len()) as u16;
        let head = [&[0xFF, 0xE2][..], &length.to_be_bytes(), b"MPF\0"].concat();
        [&head, tiff].concat()
    };
    // Directly after the start of the JPEG.
    let with = |picture: &[u8], segment: &[u8]| [&picture[..2], segment, &picture[2..]].concat();
    let start = b"MM\0*\0\0\0\x08";
    let second = match numbers {
        Some([_, number]) => with(&pictures[1], &segment(&[start, &own(number)[..]].concat())),
        None => pictures[1].clone(),
    };
    // The list has one entry, and its value comes after it.
    let list = start.len() as u32;
    let entries = list + 2 + 12 + 4;
    let next = numbers.map_or(0, |_| entries + 32);
    let tiff = |first: u32, offset: u32| {
        let mut out = start.to_vec();
        out.extend(1u16.to_be_bytes());
        out.extend([0xB0, 0x02, 0, 7, 0, 0, 0, 32]);
        out.extend(entries.to_be_bytes());
        out.extend(next.to_be_bytes());
        let kinds = match views {
            Views::Smaller => [0x03_0000u32, 0x01_0002],
            _ => [0x02_0002; 2],
        };
        let pictures = [(first, 0), (second.len() as u32, offset)];
        for (kind, (size, offset)) in kinds.into_iter().zip(pictures) {
            out.extend(kind.to_be_bytes());
            out.extend(size.to_be_bytes());
            out.extend(offset.to_be_bytes());
            out.extend([0; 4]);
        }
        out.extend(numbers.map_or(Vec::new(), |[number, _]| own(number)));
        out
    };
    let first = (pictures[0].len() + segment(&tiff(0, 0)).len()) as u32;
    // The header of the list is ten bytes into the file.
    let first = with(&pictures[0], &segment(&tiff(first, first - 10)));
    [first, second].concat()
}
