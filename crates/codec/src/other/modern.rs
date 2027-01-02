//! JPEG XL and JPEG 2000.

use crate::image::{message, over_white, Error, Image};
use hayro_jpeg2000::{ColorSpace, DecodeSettings, DecoderContext};
use jxl_oxide::{AuxBoxData, EnumColourEncoding, JxlImage, RenderingIntent};

pub(super) fn is_jxl(head: &[u8]) -> bool {
    head.starts_with(&[0xFF, 0x0A]) || head.starts_with(b"\0\0\0\x0CJXL \r\n\x87\n")
}

pub(super) fn is_jp2(head: &[u8]) -> bool {
    head.starts_with(&[0xFF, 0x4F, 0xFF, 0x51]) || head.starts_with(b"\0\0\0\x0CjP  \r\n\x87\n")
}

fn open_jxl(file: &[u8]) -> Result<JxlImage, Error> {
    JxlImage::read_with_defaults(file).map_err(message)
}

/// As shown, because the decoder turns it.
pub(super) fn size_of_jxl(file: &[u8]) -> Option<(u32, u32)> {
    let image = open_jxl(file).ok()?;
    Some((image.width(), image.height()))
}

pub(super) fn exif_of_jxl(file: &[u8]) -> Option<Vec<u8>> {
    let image = open_jxl(file).ok()?;
    let AuxBoxData::Data(exif) = image.aux_boxes().first_exif().ok()? else {
        return None;
    };
    let start = exif.tiff_header_offset() as usize;
    exif.payload().get(start..).map(<[u8]>::to_vec)
}

/// The profile that the decoded pixels have.
pub(super) fn icc_of_jxl(file: &[u8]) -> Option<Vec<u8>> {
    Some(srgb(open_jxl(file).ok()?).rendered_icc())
}

/// Most files can give their colors as sRGB. Others keep the profile that they have.
fn srgb(mut image: JxlImage) -> JxlImage {
    image.request_color_encoding(EnumColourEncoding::srgb(RenderingIntent::Relative));
    image
}

pub(super) fn decode_jxl(file: &[u8]) -> Result<Image, Error> {
    let image = srgb(open_jxl(file)?);
    let format = image.pixel_format();
    if format.has_black() {
        return Err(message("inks are not supported"));
    }
    let render = image.render_frame(0).map_err(message)?;
    let mut stream = render.stream();
    let (width, height) = (stream.width(), stream.height());
    let channels = stream.channels() as usize;
    let mut pixels = vec![0u8; width as usize * height as usize * channels];
    stream.write_to_buffer(&mut pixels);
    Ok(Image {
        width,
        height,
        rgb: colors(pixels, channels)?,
    })
}

/// From one to four channels beside each other, the last of two or four being opacity.
fn colors(pixels: Vec<u8>, channels: usize) -> Result<Vec<u8>, Error> {
    Ok(match channels {
        1 => pixels.iter().flat_map(|&g| [g; 3]).collect(),
        2 => over_white::<2>(&pixels),
        3 => pixels,
        4 => over_white::<4>(&pixels),
        _ => return Err(message("unexpected colors")),
    })
}

/// How many tiles a JPEG 2000 file says that it has.
fn tiles_of_jp2(file: &[u8]) -> Option<u64> {
    let start = file
        .windows(4)
        .position(|own| own == [0xFF, 0x4F, 0xFF, 0x51])?;
    // The sizes and starts of the picture and of a tile, after a length and the abilities.
    let numbers = file.get(start + 8..start + 40)?.as_chunks::<4>().0;
    let number = |i: usize| u32::from_be_bytes(numbers[i]) as u64;
    let across = |i: usize| {
        let space = number(i).saturating_sub(number(i + 6));
        Some(space.div_ceil(Some(number(i + 4)).filter(|size| *size > 0)?))
    };
    across(0)?.checked_mul(across(1)?)
}

fn open_jp2(file: &[u8]) -> Result<hayro_jpeg2000::Image<'_>, Error> {
    // Each has 14 bytes at least. One with many more would take minutes.
    if tiles_of_jp2(file).is_some_and(|tiles| tiles > file.len() as u64) {
        return Err(message("damaged file"));
    }
    hayro_jpeg2000::Image::new(file, &DecodeSettings::default()).map_err(message)
}

pub(super) fn size_of_jp2(file: &[u8]) -> Option<(u32, u32)> {
    let image = open_jp2(file).ok()?;
    Some((image.width(), image.height()))
}

pub(super) fn icc_of_jp2(file: &[u8]) -> Option<Vec<u8>> {
    match open_jp2(file).ok()?.color_space() {
        ColorSpace::Icc { profile, .. } => Some(profile.clone()),
        _ => None,
    }
}

pub(super) fn decode_jp2(file: &[u8]) -> Result<Image, Error> {
    let image = open_jp2(file)?;
    if matches!(image.color_space(), ColorSpace::CMYK) {
        return Err(message("inks are not supported"));
    }
    let (width, height) = (image.width(), image.height());
    let mut context = DecoderContext::default();
    let decoded = image.decode(&mut context).map_err(message)?;
    let channels = decoded.components().len();
    let pixels = decoded.data_u8().map_err(|_| message("it was stopped"))?;
    Ok(Image {
        width,
        height,
        rgb: colors(pixels, channels)?,
    })
}
