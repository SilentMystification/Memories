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
