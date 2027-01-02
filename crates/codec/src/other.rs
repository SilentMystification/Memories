//! TIFF, WebP, GIF and rarer files. Cameras rarely make them, but scanners, editors and the web
//! do.

mod avif;
mod drawn;
mod modern;
pub mod moving;
mod psd;

pub(crate) use avif::{is_avif, wide as avif_colors};

use crate::image::{message, over_white, Error, Image};
use ::image::{DynamicImage, ImageFormat, ImageReader};
use memories_faults::attempt;
use std::io::{BufRead, Cursor, Read, Seek, SeekFrom};
use tiff::decoder::{Decoder, DecodingResult, Limits};
use tiff::tags::Tag;
use tiff::ColorType;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Tiff,
    WebP,
    Gif,
    Avif,
    JpegXl,
    Jpeg2000,
    Photoshop,
    Svg,
    /// Its first page.
    Pdf,
    /// Old or rare, such as BMP.
    Rare(ImageFormat),
}

/// From this size on, the first picture of a TIFF file with others inside is no preview.
const WHOLE: u32 = 1000;

/// `None` for all other files, also for RAW files that are based on TIFF. The whole file has
/// to be there, because a TIFF file can have its description at the end.
pub fn kind<T: BufRead + Seek>(file: &mut T) -> Option<Kind> {
    let mut head = [0; 12];
    file.seek(SeekFrom::Start(0)).ok()?;
    file.read_exact(&mut head).ok()?;
    file.seek(SeekFrom::Start(0)).ok()?;
    if head.starts_with(b"RIFF") && head.ends_with(b"WEBP") {
        return Some(Kind::WebP);
    }
    if &head[4..8] == b"ftyp" {
        let mut start = [0; 256];
        let length = file.read(&mut start).ok()?;
        file.seek(SeekFrom::Start(0)).ok()?;
        return avif::is_avif(&start[..length]).then_some(Kind::Avif);
    }
    if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        return Some(Kind::Gif);
    }
    for (is, kind) in [
        (modern::is_jxl(&head), Kind::JpegXl),
        (modern::is_jp2(&head), Kind::Jpeg2000),
        (psd::is_psd(&head), Kind::Photoshop),
    ] {
        if is {
            return Some(kind);
        }
    }
    if drawn::is_pdf(&head) {
        return Some(Kind::Pdf);
    }
    if head[0] == b'<' || head[0] == 0xEF || head[0].is_ascii_whitespace() || head[0] == 0x1F {
        let mut start = Vec::new();
        file.by_ref().take(4096).read_to_end(&mut start).ok()?;
        file.seek(SeekFrom::Start(0)).ok()?;
        return drawn::is_svg(&start).then_some(Kind::Svg);
    }
    if !head.starts_with(b"II*\0") && !head.starts_with(b"MM\0*") {
        return rare(&head, file).map(Kind::Rare);
    }
    let found = is_picture(file).unwrap_or(false);
    file.seek(SeekFrom::Start(0)).ok()?;
    found.then_some(Kind::Tiff)
}

fn rare<T: BufRead + Seek>(head: &[u8; 12], file: &mut T) -> Option<ImageFormat> {
    let starts: [(&[u8], ImageFormat); 7] = [
        (b"BM", ImageFormat::Bmp),
        (b"DDS ", ImageFormat::Dds),
        (b"#?RADIANCE", ImageFormat::Hdr),
        (&[0x76, 0x2F, 0x31, 0x01], ImageFormat::OpenExr),
        (b"qoif", ImageFormat::Qoi),
        (b"farbfeld", ImageFormat::Farbfeld),
        (&[0, 0, 1, 0], ImageFormat::Ico),
    ];
    let known = starts
        .into_iter()
        .find(|(start, _)| head.starts_with(start));
    if let Some((_, format)) = known {
        return Some(format);
    }
    if head[0] == b'P' && matches!(head[1], b'1'..=b'7') && head[2].is_ascii_whitespace() {
        return Some(ImageFormat::Pnm);
    }
    // A TGA file has no mark at its start, so its numbers have to make sense.
    let [_, table, colors, ..] = *head;
    let usual = matches!((table, colors), (1, 1 | 9) | (0, 2 | 3 | 10 | 11));
    if !usual || head[8..12] != [0; 4] {
        return None;
    }
    let mut rest = [0; 6];
    file.seek(SeekFrom::Start(12)).ok()?;
    let read = file.read_exact(&mut rest);
    file.seek(SeekFrom::Start(0)).ok()?;
    let sides = rest[..2] != [0; 2] && rest[2..4] != [0; 2];
    let good = read.is_ok() && sides && matches!(rest[4], 8 | 15 | 16 | 24 | 32) && rest[5] < 64;
    good.then_some(ImageFormat::Tga)
}

/// Whether the first picture is the photo itself, and not the preview of a RAW file.
fn is_picture<T: BufRead + Seek>(file: &mut T) -> Option<bool> {
    let mut decoder = Decoder::new(file).ok()?;
    let mut has = |tag| matches!(decoder.find_tag(tag), Ok(Some(_)));
    // The version of DNG, and what Canon and Sony say about their sensor data.
    let raw = [50706, 50752, 50740, 33421]
        .into_iter()
        .any(|tag| has(Tag::Unknown(tag)));
    let more = has(Tag::SubIfd);
    // Previews of RAW files are JPEG files of the old way, which is number 6.
    let old: Option<u16> = decoder.find_tag_unsigned(Tag::Compression).ok()?;
    let (width, height) = decoder.dimensions().ok()?;
    let known = decoder.colortype().is_ok() || is_palette(&mut decoder);
    Some(known && !raw && old != Some(6) && (!more || width.max(height) >= WHOLE))
}

fn is_palette<T: BufRead + Seek>(decoder: &mut Decoder<T>) -> bool {
    matches!(
        decoder.find_tag_unsigned(Tag::PhotometricInterpretation),
        Ok(Some(3u16))
    )
}

/// Of a file in memory, unless it cannot be one of these.
pub(crate) fn kind_of(file: &[u8]) -> Option<Kind> {
    kind(&mut Cursor::new(file))
}

/// All of a file, up to a size that no picture has.
fn whole<T: BufRead + Seek>(mut file: T) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    file.by_ref().take(4 << 30).read_to_end(&mut out).ok()?;
    Some(out)
}

/// The EXIF of files in which other programs do not find it.
pub fn exif<T: BufRead + Seek>(kind: Kind, file: T) -> Option<Vec<u8>> {
    attempt("the EXIF of a photo", || match kind {
        Kind::JpegXl => modern::exif_of_jxl(&whole(file)?),
        Kind::Photoshop => psd::resource(&whole(file)?, 1058).map(<[u8]>::to_vec),
        _ => None,
    })
}

/// Whether its pixels are decoded the right way up, whatever is said about it.
pub fn is_turned(kind: Kind) -> bool {
    matches!(kind, Kind::JpegXl | Kind::Avif)
}

/// As stored, before it is turned. See [`is_turned`].
pub fn size<T: BufRead + Seek>(kind: Kind, file: T) -> Option<(u32, u32)> {
    attempt("the size of a photo", || size_of(kind, file))
}

fn size_of<T: BufRead + Seek>(kind: Kind, mut file: T) -> Option<(u32, u32)> {
    match kind {
        Kind::Tiff => Decoder::new(file).ok()?.dimensions().ok(),
        Kind::WebP => Some(image_webp::WebPDecoder::new(file).ok()?.dimensions()),
        Kind::Gif => {
            let decoder = gif::DecodeOptions::new().read_info(file).ok()?;
            Some((decoder.width().into(), decoder.height().into()))
        }
        Kind::Avif => avif::size(&whole(file)?),
        Kind::Svg => drawn::size_of_svg(&whole(file)?),
        Kind::Pdf => drawn::size_of_pdf(&whole(file)?),
        Kind::JpegXl => modern::size_of_jxl(&whole(file)?),
        Kind::Jpeg2000 => modern::size_of_jp2(&whole(file)?),
        Kind::Photoshop => {
            let mut head = [0; 26];
            file.read_exact(&mut head).ok()?;
            psd::size(&head)
        }
        Kind::Rare(format) => ImageReader::with_format(file, format)
            .into_dimensions()
            .ok(),
    }
}

/// The color profile in the file.
pub(crate) fn icc(file: &[u8]) -> Option<Vec<u8>> {
    attempt("the colors of a photo", || profile(file))
}

fn profile(file: &[u8]) -> Option<Vec<u8>> {
    let mut data = Cursor::new(file);
    match kind(&mut data)? {
        Kind::Tiff => {
            let mut decoder = Decoder::new(data).ok()?;
            decoder.get_tag_u8_vec(Tag::IccProfile).ok()
        }
        Kind::WebP => {
            let mut decoder = image_webp::WebPDecoder::new(data).ok()?;
            decoder.icc_profile().ok()?
        }
        Kind::Avif => avif::icc(file),
        Kind::JpegXl => modern::icc_of_jxl(file),
        Kind::Jpeg2000 => modern::icc_of_jp2(file),
        Kind::Photoshop => psd::resource(file, 1039).map(<[u8]>::to_vec),
        Kind::Gif | Kind::Svg | Kind::Pdf | Kind::Rare(_) => None,
    }
}

/// The first picture of the file. Its size was checked before.
pub(crate) fn decode(kind: Kind, file: &[u8]) -> Result<Image, Error> {
    match kind {
        Kind::Tiff => decode_tiff(file),
        Kind::WebP => {
            let mut decoder = image_webp::WebPDecoder::new(Cursor::new(file)).map_err(message)?;
            let (width, height) = decoder.dimensions();
            let mut pixels = vec![0; decoder.output_buffer_size().ok_or(Error::TooLarge)?];
            decoder.read_image(&mut pixels).map_err(message)?;
            let rgb = match decoder.has_alpha() {
                true => over_white::<4>(&pixels),
                false => pixels,
            };
            Ok(Image { width, height, rgb })
        }
        Kind::Gif => decode_gif(file),
        Kind::Avif => avif::decode(file),
        Kind::Svg => drawn::decode_svg(file),
        Kind::Pdf => drawn::decode_pdf(file),
        Kind::JpegXl => modern::decode_jxl(file),
        Kind::Jpeg2000 => modern::decode_jp2(file),
        Kind::Photoshop => psd::decode(file),
        Kind::Rare(format) => decode_rare(format, file),
    }
}

fn decode_rare(format: ImageFormat, file: &[u8]) -> Result<Image, Error> {
    let icon = format == ImageFormat::Ico;
    if let Some(png) = icon.then(|| png_of_ico(file)).flatten() {
        // The library refuses some kinds of PNG.
        return crate::image::decode(png);
    }
    let mut reader = ImageReader::with_format(Cursor::new(file), format);
    let mut limits = ::image::Limits::default();
    limits.max_alloc = Some(4 << 30);
    reader.limits(limits);
    let picture = reader.decode().map_err(message)?;
    let (width, height) = (picture.width(), picture.height());
    let rgb = match picture {
        // Linear light, which can be brighter than white.
        DynamicImage::ImageRgb32F(_) | DynamicImage::ImageRgba32F(_) => {
            picture.to_rgb32f().iter().map(|v| light(*v)).collect()
        }
        picture if picture.color().has_alpha() => over_white::<4>(&picture.into_rgba8()),
        picture => picture.into_rgb8().into_raw(),
    };
    Ok(Image { width, height, rgb })
}

/// The largest picture of an icon, if it is a PNG file of its own.
fn png_of_ico(file: &[u8]) -> Option<&[u8]> {
    let count = u16::from_le_bytes(file.get(4..6)?.try_into().ok()?) as usize;
    let entries = file.get(6..)?.as_chunks::<16>().0.iter().take(count);
    // 0 means 256.
    let side = |value: u8| value.wrapping_sub(1) as u32;
    let largest = entries.max_by_key(|entry| (side(entry[0]) + 1) * (side(entry[1]) + 1))?;
    let number = |at: usize| {
        let bytes: [u8; 4] = largest[at..at + 4].try_into().unwrap_or_default();
        u32::from_le_bytes(bytes) as usize
    };
    let picture = file.get(number(12)..number(12).checked_add(number(8))?)?;
    picture.starts_with(b"\x89PNG").then_some(picture)
}

fn light(value: f32) -> u8 {
    crate::image::to_srgb((value.clamp(0.0, 1.0) * 65_535.0 + 0.5) as u16)
}

fn decode_gif(file: &[u8]) -> Result<Image, Error> {
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    let mut decoder = options.read_info(Cursor::new(file)).map_err(message)?;
    let (width, height) = (decoder.width() as usize, decoder.height() as usize);
    let frame = decoder.read_next_frame().map_err(message)?;
    let frame = frame.ok_or_else(|| message("no picture"))?;
    let colors = over_white::<4>(&frame.buffer);
    let mut rgb = vec![255; width * height * 3];
    let (left, across) = (frame.left as usize, frame.width as usize);
    let shown = across.min(width.saturating_sub(left)) * 3;
    // The picture can fill only a part, or go beyond the edge.
    for (y, line) in colors.chunks_exact((across * 3).max(1)).enumerate() {
        let at = ((frame.top as usize + y) * width + left) * 3;
        if let Some(to) = rgb.get_mut(at..at + shown).filter(|to| !to.is_empty()) {
            to.copy_from_slice(&line[..shown]);
        }
    }
    let (width, height) = (width as u32, height as u32);
    Ok(Image { width, height, rgb })
}

fn decode_tiff(file: &[u8]) -> Result<Image, Error> {
    // The number of pixels was checked. Each has five values at the most, of up to 8 bytes.
    let mut limits = Limits::default();
    limits.decoding_buffer_size = 2 << 30;
    limits.intermediate_buffer_size = 1 << 30;
    limits.ifd_value_size = 64 << 20;
    let decoder = Decoder::new(Cursor::new(file)).map_err(message)?;
    let mut decoder = decoder.with_limits(limits);
    let (width, height) = decoder.dimensions().map_err(message)?;
    let planes: Option<u16> = decoder
        .find_tag_unsigned(Tag::PlanarConfiguration)
        .map_err(message)?;
    if is_palette(&mut decoder) {
        return Err(message("a color table is not supported"));
    }
    let color = decoder.colortype().map_err(message)?;
    let samples = color.num_samples() as usize;
    if planes == Some(2) && samples > 1 {
        return Err(message("separate colors are not supported"));
    }
    let bits = color.bit_depth();
    let values = eight_bits(decoder.read_image().map_err(message)?)?;
    let values = match bits {
        1 | 2 | 4 => unpacked(&values, width as usize * samples, bits),
        _ => values,
    };
    let rgb = match color {
        ColorType::RGB(_) => values,
        ColorType::RGBA(_) => over_white::<4>(&values),
        ColorType::Gray(_) => values.iter().flat_map(|&g| [g; 3]).collect(),
        ColorType::GrayA(_) => over_white::<2>(&values),
        ColorType::CMYK(_) => printed(values.as_chunks::<4>().0),
        ColorType::YCbCr(_) => from_ycc(values.as_chunks::<3>().0),
        _ => return Err(message("unexpected colors")),
    };
    Ok(Image { width, height, rgb })
}

/// The upper bits of each value. Parts of one are linear light.
fn eight_bits(values: DecodingResult) -> Result<Vec<u8>, Error> {
    Ok(match values {
        DecodingResult::U8(values) => values,
        DecodingResult::U16(values) => values
            .iter()
            .map(|v| ((*v as u32 * 255 + 32_767) / 65_535) as u8)
            .collect(),
        DecodingResult::U32(values) => values.iter().map(|v| (v >> 24) as u8).collect(),
        DecodingResult::F16(values) => values.iter().map(|v| light(v.to_f32())).collect(),
        DecodingResult::F32(values) => values.iter().map(|v| light(*v)).collect(),
        DecodingResult::F64(values) => values.iter().map(|v| light(*v as f32)).collect(),
        _ => return Err(message("unexpected numbers")),
    })
}

/// Several values are in one byte, and each line begins with a new one.
fn unpacked(packed: &[u8], per_line: usize, bits: u8) -> Vec<u8> {
    let in_byte = 8 / bits as usize;
    let most = (1u32 << bits) - 1;
    let lines = packed.chunks(per_line.div_ceil(in_byte).max(1));
    lines
        .flat_map(|line| {
            (0..per_line).map(move |i| {
                let byte = line.get(i / in_byte).copied().unwrap_or(0) as u32;
                let shift = 8 - bits as usize * (i % in_byte + 1);
                ((byte >> shift & most) * 255 / most) as u8
            })
        })
        .collect()
}

/// Inks to light, without the profile of the printer.
fn printed(pixels: &[[u8; 4]]) -> Vec<u8> {
    let light = |ink: u8, black: u8| ((255 - ink as u32) * (255 - black as u32) / 255) as u8;
    let all = pixels.iter();
    all.flat_map(|[c, m, y, k]| [light(*c, *k), light(*m, *k), light(*y, *k)])
        .collect()
}

fn from_ycc(pixels: &[[u8; 3]]) -> Vec<u8> {
    let all = pixels.iter();
    all.flat_map(|&[y, b, r]| {
        let (y, b, r) = (y as f32, b as f32 - 128.0, r as f32 - 128.0);
        [
            y + 1.402 * r,
            y - 0.344_136 * b - 0.714_136 * r,
            y + 1.772 * b,
        ]
        .map(|v| (v + 0.5).clamp(0.0, 255.0) as u8)
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::{self, dimensions};
    use crate::raw::is_raw;

    const RGB: &[u8] = include_bytes!("../tests/data/rgb.tif");
    const WEBP: &[u8] = include_bytes!("../tests/data/photo.webp");
    const GIF: &[u8] = include_bytes!("../tests/data/moving.gif");

    /// The middle of each quarter: red, green, blue and white.
    fn is_the_picture(file: &[u8], colors: [[u8; 3]; 4], off: u8) {
        assert_eq!(dimensions(file), Some((40, 24)));
        let picture = image::decode(file).unwrap();
        assert_eq!((picture.width, picture.height), (40, 24));
        for (i, color) in colors.into_iter().enumerate() {
            let at = ((6 + i / 2 * 12) * 40 + 10 + i % 2 * 20) * 3;
            let found = &picture.rgb[at..at + 3];
            let near = found.iter().zip(color).all(|(a, b)| a.abs_diff(b) <= off);
            assert!(near, "{i}: {found:?} instead of {color:?}");
        }
    }

    const COLORS: [[u8; 3]; 4] = [[200, 30, 30], [30, 180, 40], [40, 50, 210], [240, 240, 240]];

    #[test]
    fn pictures_are_decoded() {
        is_the_picture(RGB, COLORS, 0);
        is_the_picture(WEBP, COLORS, 0);
        // The first of its pictures, and the colors of a table.
        is_the_picture(GIF, COLORS, 1);
        is_the_picture(include_bytes!("../tests/data/jpeg.tif"), COLORS, 6);
        is_the_picture(include_bytes!("../tests/data/cmyk.tif"), COLORS, 1);
        let gray = [[81; 3], [119; 3], [65; 3], [240; 3]];
        is_the_picture(include_bytes!("../tests/data/gray.tif"), gray, 1);
    }

    #[test]
    fn rare_files_are_decoded() {
        is_the_picture(include_bytes!("../tests/data/simple.bmp"), COLORS, 0);
        is_the_picture(include_bytes!("../tests/data/simple.tga"), COLORS, 0);
        is_the_picture(include_bytes!("../tests/data/simple.ppm"), COLORS, 0);
        is_the_picture(include_bytes!("../tests/data/simple.qoi"), COLORS, 0);
        is_the_picture(include_bytes!("../tests/data/simple.ico"), COLORS, 0);
        is_the_picture(include_bytes!("../tests/data/simple.dds"), COLORS, 8);
        is_the_picture(include_bytes!("../tests/data/simple.hdr"), COLORS, 6);
        // One for EXR is made here.
        let bright = ::image::Rgb32FImage::from_pixel(40, 24, ::image::Rgb([1.0, 0.0, 4.0]));
        let mut file = Cursor::new(Vec::new());
        let written = DynamicImage::from(bright).write_to(&mut file, ImageFormat::OpenExr);
        written.unwrap();
        let picture = image::decode(file.get_ref()).unwrap();
        assert_eq!(picture.rgb[..3], [255, 0, 255]);
    }

    #[test]
    fn newer_files_and_those_of_photoshop_are_decoded() {
        is_the_picture(include_bytes!("../tests/data/lossy.jxl"), COLORS, 3);
        is_the_picture(include_bytes!("../tests/data/simple.avif"), COLORS, 6);
        is_the_picture(include_bytes!("../tests/data/photo.jxl"), COLORS, 0);
        is_the_picture(include_bytes!("../tests/data/simple.jp2"), COLORS, 1);
        is_the_picture(include_bytes!("../tests/data/simple.psd"), COLORS, 0);
        is_the_picture(include_bytes!("../tests/data/simple.psb"), COLORS, 0);
    }

    /// Both have the picture of the other files. The one in SVG also names a file, which is
    /// not opened.
    #[test]
    fn drawings_are_as_large_as_a_screen() {
        let svg = include_bytes!("../tests/data/simple.svg");
        let pdf = include_bytes!("../tests/data/simple.pdf");
        for file in [&svg[..], pdf] {
            assert_eq!(dimensions(file), Some((3000, 1800)));
            let image = image::decode(file).unwrap();
            assert_eq!((image.width, image.height), (3000, 1800));
            for (i, color) in COLORS.into_iter().enumerate() {
                let at = ((450 + i / 2 * 900) * 3000 + 750 + i % 2 * 1500) * 3;
                let found = &image.rgb[at..at + 3];
                let near = found.iter().zip(color).all(|(a, b)| a.abs_diff(b) <= 1);
                assert!(near, "{i}: {found:?}");
            }
            for end in (0..file.len()).step_by(7) {
                let _ = image::decode(&file[..end]);
            }
        }
    }

    #[test]
    fn a_page_of_a_fax_has_black_and_white() {
        let page = image::decode(include_bytes!("../tests/data/fax.tif")).unwrap();
        assert!(page.rgb.iter().all(|value| [0, 255].contains(value)));
        // The last quarter is nearly white, and the third one dark.
        let mean = |x: usize| {
            let rows = (14..22).flat_map(|y| (x..x + 16).map(move |x| (y * 40 + x) * 3));
            let values: Vec<u32> = rows.map(|at| page.rgb[at] as u32).collect();
            values.iter().sum::<u32>() / values.len() as u32
        };
        assert!(mean(22) > 200 && mean(2) < 120, "{} {}", mean(22), mean(2));
    }

    #[test]
    fn raw_files_and_tiff_files_are_told_apart() {
        assert!(!is_raw(RGB) && kind_of(RGB) == Some(Kind::Tiff));
        for file in [WEBP, GIF] {
            assert!(!is_raw(file));
        }
    }

    #[test]
    fn damaged_files_never_panic() {
        let bmp = include_bytes!("../tests/data/simple.dds");
        let ico = include_bytes!("../tests/data/simple.ico");
        let jxl = include_bytes!("../tests/data/photo.jxl");
        let jp2 = include_bytes!("../tests/data/simple.jp2");
        let psd = include_bytes!("../tests/data/simple.psd");
        let avif = include_bytes!("../tests/data/photo.avif");
        for file in [RGB, WEBP, GIF, bmp, ico, jxl, jp2, psd, avif] {
            for end in 0..file.len() {
                let _ = image::decode(&file[..end]);
            }
            for at in 0..file.len() {
                let mut file = file.to_vec();
                file[at] ^= 0xFF;
                let _ = image::decode(&file);
            }
        }
    }
}
