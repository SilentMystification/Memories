//! BC1 texture compression: 4x4 pixels in 8 bytes, drawn by GPUs directly.

use crate::image::Image;

/// Compresses an image. Edge pixels fill up partial blocks.
pub fn encode(image: &Image) -> Vec<u8> {
    let (width, height) = (image.width as usize, image.height as usize);
    let mut out = Vec::with_capacity(width.div_ceil(4) * height.div_ceil(4) * 8);
    for top in (0..height).step_by(4) {
        for left in (0..width).step_by(4) {
            let pixels = std::array::from_fn(|i| {
                let x = (left + i % 4).min(width - 1);
                let y = (top + i / 4).min(height - 1);
                let at = (y * width + x) * 3;
                [0, 1, 2].map(|c| image.rgb[at + c] as f32)
            });
            out.extend(encode_block(&pixels));
        }
    }
    out
}

type Color = [f32; 3];

fn dot(a: Color, b: Color) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sub(a: Color, b: Color) -> Color {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn to_565(color: Color) -> u16 {
    let channel = |value: f32, max: f32| (value.clamp(0.0, 255.0) * max / 255.0 + 0.5) as u16;
    channel(color[0], 31.0) << 11 | channel(color[1], 63.0) << 5 | channel(color[2], 31.0)
}

fn from_565(color: u16) -> Color {
    let (r, g, b) = (color >> 11, color >> 5 & 63, color & 31);
    // Bit replication, as GPUs do.
    [r << 3 | r >> 2, g << 2 | g >> 4, b << 3 | b >> 2].map(f32::from)
}

fn palette(c0: u16, c1: u16) -> [Color; 4] {
    let (a, b) = (from_565(c0), from_565(c1));
    let mix = |t: f32| std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t);
    if c0 > c1 {
        [a, b, mix(1.0 / 3.0), mix(2.0 / 3.0)]
    } else {
        [a, b, mix(0.5), [0.0; 3]]
    }
}

/// Endpoints in four-color order with the best index per pixel, and the error.
fn fit(pixels: &[Color; 16], a: Color, b: Color) -> (f32, u16, u16, u32) {
    let (a, b) = (to_565(a), to_565(b));
    let (c0, c1) = (a.max(b), a.min(b));
    let colors = palette(c0, c1);
    // With equal endpoints only the first entry is meaningful.
    let usable = if c0 > c1 { 4 } else { 1 };
    let (mut error, mut indices) = (0.0, 0);
    for (i, &pixel) in pixels.iter().enumerate() {
        let mut best = (f32::MAX, 0);
        for (index, &color) in colors[..usable].iter().enumerate() {
            let d = sub(pixel, color);
            let distance = dot(d, d);
            if distance < best.0 {
                best = (distance, index as u32);
            }
        }
        error += best.0;
        indices |= best.1 << (2 * i);
    }
    (error, c0, c1, indices)
}

fn encode_block(pixels: &[Color; 16]) -> [u8; 8] {
    let mut mean = [0.0; 3];
    for p in pixels {
        for c in 0..3 {
            mean[c] += p[c] / 16.0;
        }
    }
    // Main direction of the colors, by power iteration on their covariance.
    let mut axis = [0.9, 1.0, 0.7];
    for _ in 0..4 {
        let mut next = [0.0; 3];
        for &p in pixels {
            let d = sub(p, mean);
            let weight = dot(d, axis);
            for c in 0..3 {
                next[c] += d[c] * weight;
            }
        }
        let length = dot(next, next).sqrt();
        if length < 1e-6 {
            break;
        }
        axis = next.map(|v| v / length);
    }
    let along = dot(axis, axis).max(1e-6);
    let (mut low, mut high) = (f32::MAX, f32::MIN);
    for &p in pixels {
        let t = dot(sub(p, mean), axis) / along;
        (low, high) = (low.min(t), high.max(t));
    }
    let at = |t: f32| std::array::from_fn(|c| mean[c] + axis[c] * t);
    let mut best = fit(pixels, at(high), at(low));

    // Improve the endpoints for the chosen indices by least squares.
    if best.1 > best.2 {
        let (mut aa, mut ab, mut bb) = (0.0f32, 0.0, 0.0);
        let (mut ax, mut bx) = ([0.0f32; 3], [0.0f32; 3]);
        for (i, p) in pixels.iter().enumerate() {
            let a = [1.0, 0.0, 2.0 / 3.0, 1.0 / 3.0][(best.3 >> (2 * i) & 3) as usize];
            let b = 1.0 - a;
            aa += a * a;
            ab += a * b;
            bb += b * b;
            for c in 0..3 {
                ax[c] += a * p[c];
                bx[c] += b * p[c];
            }
        }
        let determinant = aa * bb - ab * ab;
        if determinant > 1e-3 {
            let a = std::array::from_fn(|c| (ax[c] * bb - bx[c] * ab) / determinant);
            let b = std::array::from_fn(|c| (bx[c] * aa - ax[c] * ab) / determinant);
            let refined = fit(pixels, a, b);
            if refined.0 < best.0 {
                best = refined;
            }
        }
    }
    let ([a, b], [c, d]) = (best.1.to_le_bytes(), best.2.to_le_bytes());
    let [e, f, g, h] = best.3.to_le_bytes();
    [a, b, c, d, e, f, g, h]
}

/// For GPUs without BC1 support, and for tests. Missing data decodes as black.
pub fn decode(bytes: &[u8], width: u32, height: u32) -> Image {
    let mut image = Image::new(width, height);
    let blocks_x = width.div_ceil(4) as usize;
    for y in 0..height as usize {
        for x in 0..width as usize {
            let start = (y / 4 * blocks_x + x / 4) * 8;
            let Some(b) = bytes.get(start..start + 8) else {
                continue;
            };
            let colors = palette(
                u16::from_le_bytes([b[0], b[1]]),
                u16::from_le_bytes([b[2], b[3]]),
            );
            let index = b[4 + y % 4] >> (2 * (x % 4)) & 3;
            let at = (y * width as usize + x) * 3;
            let color = colors[index as usize].map(|c| (c + 0.5) as u8);
            image.rgb[at..at + 3].copy_from_slice(&color);
        }
    }
    image
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_testkit::photo::rgb_pixels;

    fn psnr(a: &Image, b: &Image) -> f64 {
        let squares = a.rgb.iter().zip(&b.rgb);
        let sum: f64 = squares.map(|(&a, &b)| (a as f64 - b as f64).powi(2)).sum();
        10.0 * (255.0f64.powi(2) / (sum / a.rgb.len() as f64).max(1e-9)).log10()
    }

    #[test]
    fn keeps_flat_colors_and_gradients() {
        for color in [[0, 0, 0], [255, 255, 255], [255, 0, 0], [12, 200, 99]] {
            let mut image = Image::new(8, 5);
            for p in image.rgb.as_chunks_mut::<3>().0.iter_mut() {
                p.copy_from_slice(&color);
            }
            let result = decode(&encode(&image), 8, 5);
            for (a, b) in image.rgb.iter().zip(&result.rgb) {
                assert!(a.abs_diff(*b) <= 4, "{color:?}: {a} became {b}");
            }
        }
    }

    #[test]
    fn photo_like_images_stay_close() {
        for (width, height) in [(64, 64), (61, 35), (1, 1), (3, 9)] {
            // A corner of a larger image: a whole gradient across three pixels
            // is not something photos contain or BC1 can represent.
            let whole = rgb_pixels(64, 64, 2);
            let rows = whole
                .as_chunks::<{ 64 * 3 }>()
                .0
                .iter()
                .take(height as usize);
            let image = Image {
                width,
                height,
                rgb: rows
                    .flat_map(|row| &row[..width as usize * 3])
                    .copied()
                    .collect(),
            };
            let bytes = encode(&image);
            assert_eq!(
                bytes.len() as u64,
                memories_core::thumb::bc1_bytes(width, height)
            );
            let quality = psnr(&image, &decode(&bytes, width, height));
            assert!(quality > 30.0, "{width}x{height}: {quality} dB");
        }
    }
}
