//! Writes pictures for other programs. They are sRGB, and carry nothing about the
//! camera or the place.

use crate::image::Image;
use jpeg_encoder::{ColorType, Encoder, SamplingFactor};

/// EXIF data with nothing but the time a photo was taken, `YYYY:MM:DD HH:MM:SS`.
fn exif(taken: &str) -> Vec<u8> {
    let mut out = b"Exif\0\0II*\0".to_vec();
    let mut entry = |before: &[u8], tag: u16, kind: u16, count: u32, value: u32| {
        out.extend(before);
        // One entry, and no directory after this one.
        out.extend(1u16.to_le_bytes());
        out.extend(tag.to_le_bytes());
        out.extend(kind.to_le_bytes());
        out.extend(count.to_le_bytes());
        out.extend(value.to_le_bytes());
        out.extend([0; 4]);
    };
    // The place of the first directory, which only tells the place of the next one.
    entry(&8u32.to_le_bytes(), 0x8769, 4, 1, 26);
    // The time as text, right after it.
    entry(&[], 0x9003, 2, 20, 44);
    out.extend(taken.as_bytes());
    out.push(0);
    out
}

/// `quality` is from 1 to 100. `taken` is `YYYY:MM:DD HH:MM:SS`.
pub fn jpeg(image: &Image, quality: u8, taken: Option<&str>) -> Result<Vec<u8>, String> {
    let side = |pixels: u32| {
        u16::try_from(pixels).map_err(|_| "it is too large for a JPEG, which PNG is not".to_owned())
    };
    let (width, height) = (side(image.width)?, side(image.height)?);
    let quality = quality.clamp(1, 100);
    let mut out = Vec::new();
    let mut encoder = Encoder::new(&mut out, quality);
    // Fine colored edges would get soft, which nobody wants who asks for the best.
    encoder.set_sampling_factor(if quality >= 90 {
        SamplingFactor::F_1_1
    } else {
        SamplingFactor::F_2_2
    });
    if let Some(taken) = taken.filter(|taken| taken.len() == 19) {
        let added = encoder.add_app_segment(1, &exif(taken));
        added.map_err(|error| error.to_string())?;
    }
    let done = encoder.encode(&image.rgb, width, height, ColorType::Rgb);
    done.map_err(|error| error.to_string())?;
    Ok(out)
}

/// The table for brightness that the JPEG standard suggests, which the quality scales.
const BRIGHTNESS: [u32; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69, 56,
    14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104, 113,
    92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
];

/// With how much quality a JPEG was compressed, from 1 to 100, going by how coarse its
/// brightness is stored. Cameras have their own tables, so it is about that.
pub fn quality_of_jpeg(file: &[u8]) -> Option<u8> {
    let mut rest = file.strip_prefix(&[0xFF, 0xD8])?;
    let stored = 'found: loop {
        rest = rest.strip_prefix(&[0xFF])?;
        let (&marker, after) = rest.split_first()?;
        if marker == 0xFF {
            continue;
        }
        // Tables come before the picture.
        if marker == 0xDA || marker == 0xD9 {
            return None;
        }
        let length = u16::from_be_bytes([*after.first()?, *after.get(1)?]) as usize;
        let mut body = after.get(2..length)?;
        rest = &after[length..];
        while marker == 0xDB && !body.is_empty() {
            let wide = body[0] >> 4 != 0;
            let (table, more) = body[1..].split_at_checked(if wide { 128 } else { 64 })?;
            if body[0] & 15 == 0 {
                let sum: u32 = match wide {
                    true => table
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|&v| u16::from_be_bytes(v) as u32)
                        .sum(),
                    false => table.iter().map(|&v| v as u32).sum(),
                };
                break 'found sum;
            }
            body = more;
        }
    };
    (1..=100u32)
        .min_by_key(|&quality| {
            let scale = if quality < 50 {
                5000 / quality
            } else {
                200 - 2 * quality
            };
            let scaled = BRIGHTNESS.iter();
            let scaled = scaled.map(|&v| ((v * scale + 50) / 100).clamp(1, 255));
            scaled.sum::<u32>().abs_diff(stored)
        })
        .map(|quality| quality as u8)
}

pub fn png(image: &Image) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, image.width, image.height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
    let written = encoder
        .write_header()
        .and_then(|mut writer| writer.write_image_data(&image.rgb));
    written.map_err(|error| error.to_string())?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::decode;

    fn picture() -> Image {
        let mut image = Image::new(40, 30);
        for (i, value) in image.rgb.iter_mut().enumerate() {
            // Soft, as in a photo.
            *value = (i / 3 % 40 * 5 + i % 3 * 10) as u8;
        }
        image
    }

    #[test]
    fn png_keeps_every_pixel() {
        let image = picture();
        assert_eq!(decode(&png(&image).unwrap()).unwrap(), image);
    }

    #[test]
    fn jpeg_is_close_and_smaller_with_less_quality() {
        let image = picture();
        let files = [100, 90, 40].map(|quality| jpeg(&image, quality, None).unwrap());
        assert!(files[0].len() > files[1].len() && files[1].len() > files[2].len());
        let back = decode(&files[0]).unwrap();
        assert_eq!((back.width, back.height), (40, 30));
        let pairs = back.rgb.iter().zip(&image.rgb);
        assert!(pairs.into_iter().all(|(a, b)| a.abs_diff(*b) < 12));
    }

    #[test]
    fn the_quality_of_a_jpeg_is_told_from_its_tables() {
        for quality in [70, 80, 85, 90, 95, 100] {
            let file = jpeg(&picture(), quality, None).unwrap();
            assert_eq!(quality_of_jpeg(&file), Some(quality));
            // Cut off anywhere it is unknown or the same, and nothing panics.
            for length in 0..200 {
                assert!(quality_of_jpeg(&file[..length]).is_none_or(|q| q == quality));
            }
        }
        assert_eq!(quality_of_jpeg(&png(&picture()).unwrap()), None);
    }

    #[test]
    fn a_picture_too_large_for_jpeg_is_an_error() {
        let image = Image::new(70_000, 1);
        assert!(jpeg(&image, 90, None).is_err() && png(&image).is_ok());
    }
}
