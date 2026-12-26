//! Writes pictures for other programs. They are sRGB, and carry nothing about the
//! camera, the time or the place.

use crate::image::Image;
use jpeg_encoder::{ColorType, Encoder, SamplingFactor};

/// `quality` is from 1 to 100.
pub fn jpeg(image: &Image, quality: u8) -> Result<Vec<u8>, String> {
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
    let done = encoder.encode(&image.rgb, width, height, ColorType::Rgb);
    done.map_err(|error| error.to_string())?;
    Ok(out)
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
        let files = [100, 90, 40].map(|quality| jpeg(&image, quality).unwrap());
        assert!(files[0].len() > files[1].len() && files[1].len() > files[2].len());
        let back = decode(&files[0]).unwrap();
        assert_eq!((back.width, back.height), (40, 30));
        let pairs = back.rgb.iter().zip(&image.rgb);
        assert!(pairs.into_iter().all(|(a, b)| a.abs_diff(*b) < 12));
    }

    #[test]
    fn a_picture_too_large_for_jpeg_is_an_error() {
        let image = Image::new(70_000, 1);
        assert!(jpeg(&image, 90).is_err() && png(&image).is_ok());
    }
}
