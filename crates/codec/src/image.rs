//! Decoding on the CPU, orientation and resizing.

use crate::color::Profile;
use crate::jpeg::{self, entropy, Header};
use crate::other;
use std::sync::{LazyLock, Mutex, PoisonError};
use zune_heic::HeifDecoder;
use zune_jpeg::zune_core::{
    bytestream::{ZByteReaderTrait, ZCursor},
    colorspace::ColorSpace,
    options::{DecoderOptions, JpegScale},
};

/// Larger images are refused, so that a small damaged file cannot claim an
/// enormous amount of memory.
pub(crate) const MAX_PIXELS: u64 = 256 << 20;

/// 8-bit sRGB pixels, three bytes each.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

/// 8-bit pixels, four bytes each, the fourth always opaque. As a GPU takes them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Rgba {
    pub fn to_rgb(&self) -> Image {
        let pixels = self.pixels.as_chunks::<4>().0.iter();
        Image {
            width: self.width,
            height: self.height,
            rgb: pixels.flat_map(|p| [p[0], p[1], p[2]]).collect(),
        }
    }

    /// See [`Image::reduced`].
    pub fn reduced(&self, divisor: u32, split: Split) -> Self {
        reduced::<4>(&self.pixels, [self.width, self.height], divisor, split)
    }
}

/// Runs a function for each number below a count, on any threads.
pub type Split<'a> = &'a dyn Fn(usize, &(dyn Fn(usize) + Sync));

fn reduced<const N: usize>(
    pixels: &[u8],
    [across, down]: [u32; 2],
    divisor: u32,
    split: Split,
) -> Rgba {
    /// Rows of the result in one part.
    const ROWS: usize = 16;
    let source = pixels.as_chunks::<N>().0;
    let divisor = divisor.max(1) as usize;
    let [across, down] = [across, down].map(|side| side as usize);
    let [width, height] = [across, down].map(|side| (side / divisor).max(side.min(1)));
    let mut out = vec![0; width * height * 4];
    // The source pixels of one of the result.
    let from = |i: usize, count: usize, all: usize| {
        let end = if i + 1 == count {
            all
        } else {
            (i + 1) * divisor
        };
        i * divisor..end
    };
    let (linear, srgb) = (&*LINEAR, &*SRGB);
    let parts = out.chunks_mut((width * 4 * ROWS).max(1)).map(Mutex::new);
    let parts: Vec<Mutex<&mut [u8]>> = parts.collect();
    split(parts.len(), &|part| {
        let mut out = parts[part].lock().unwrap_or_else(PoisonError::into_inner);
        let mut sums = vec![[0u64; 3]; width];
        for (row, out) in out.chunks_exact_mut(width * 4).enumerate() {
            let out = out.as_chunks_mut::<4>().0.iter_mut();
            let row = part * ROWS + row;
            if divisor == 1 {
                for (out, pixel) in out.zip(&source[row * across..]) {
                    *out = [pixel[0], pixel[1], pixel[2], 255];
                }
                continue;
            }
            sums.fill([0; 3]);
            let rows = from(row, height, down);
            for y in rows.clone() {
                let line = &source[y * across..][..across];
                for (x, sum) in sums.iter_mut().enumerate() {
                    for pixel in &line[from(x, width, across)] {
                        for (sum, value) in sum.iter_mut().zip(pixel) {
                            *sum += linear[*value as usize] as u64;
                        }
                    }
                }
            }
            for (x, (out, sum)) in out.zip(&sums).enumerate() {
                let count = (rows.len() * from(x, width, across).len()) as u64;
                let color = |c: usize| srgb[((sum[c] + count / 2) / count) as usize >> 4];
                *out = [color(0), color(1), color(2), 255];
            }
        }
    });
    drop(parts);
    Rgba {
        width: width as u32,
        height: height as u32,
        pixels: out,
    }
}

impl From<&Image> for Rgba {
    fn from(image: &Image) -> Self {
        let mut pixels = vec![255; image.rgb.len() / 3 * 4];
        let from = image.rgb.as_chunks::<3>().0.iter();
        for (out, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().zip(from) {
            out[..3].copy_from_slice(pixel);
        }
        Self {
            width: image.width,
            height: image.height,
            pixels,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    UnknownFormat,
    TooLarge,
    /// Nobody needs it any more.
    Stopped,
    /// Message from the decoder.
    Decode(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownFormat => write!(f, "unknown image format"),
            Self::TooLarge => write!(f, "image is too large"),
            Self::Stopped => write!(f, "it was stopped"),
            Self::Decode(message) => write!(f, "cannot decode image: {message}"),
        }
    }
}

impl std::error::Error for Error {}

pub(crate) fn message(error: impl std::fmt::Display) -> Error {
    Error::Decode(error.to_string())
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
const JPEG: &[u8] = &[0xFF, 0xD8];

/// HEIF files with HEVC pictures, such as those of iPhones.
pub fn is_heic(head: &[u8]) -> bool {
    let brand = head.get(8..12).unwrap_or_default();
    let brands: [&[u8]; 8] = [
        b"heic", b"heix", b"heim", b"heis", b"hevc", b"hevx", b"mif1", b"msf1",
    ];
    head.get(4..8) == Some(b"ftyp") && brands.contains(&brand) && !other::is_avif(head)
}

/// Runs a decoder that is not ours. Some of them panic for a damaged file, and that must not
/// end the work on other photos.
pub(crate) fn foreign<T>(run: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
    let done = memories_faults::catch("a decoder", run);
    done.unwrap_or_else(|fault| Err(Error::Decode(fault.text)))
}

/// Opens a HEIC file and reads its headers. Also works with an open file, of
/// which it then reads only the necessary parts.
pub fn heic_decoder<T: ZByteReaderTrait>(file: T) -> Result<HeifDecoder<T>, Error> {
    // One thread, because the caller works on several photos at once.
    heic_decoder_with(file, 1)
}

fn heic_decoder_with<T: ZByteReaderTrait>(
    file: T,
    threads: usize,
) -> Result<HeifDecoder<T>, Error> {
    let options = DecoderOptions::default()
        .set_max_width(1 << 16)
        .set_max_height(1 << 16)
        .set_num_threads(threads.clamp(1, 255) as u8)
        // On by default on macOS, where it gave a visibly different picture for
        // the file in tests/data. The decoder in Rust was checked with libheif.
        .hvec_set_use_videotoolbox(false)
        .set_hevc_max_mdat_size(1 << 30);
    let mut decoder = HeifDecoder::new_with_options(file, options);
    foreign(|| {
        let result = decoder.decode_headers();
        result.map_err(|error| Error::Decode(format!("{error:?}")))
    })?;
    Ok(decoder)
}

/// Upright size of a HEIC image. Unlike in other formats, the rotation is part
/// of decoding, and the EXIF orientation must be ignored.
pub fn heic_size<T: ZByteReaderTrait>(decoder: &HeifDecoder<T>) -> Option<(u32, u32)> {
    let size = (decoder.width()?, decoder.height()?);
    Some((size.0.try_into().ok()?, size.1.try_into().ok()?))
}
/// Size as stored, before applying orientation. `head` may be just the start of
/// the file; `None` then means that more of it is needed, or that it is damaged.
pub fn dimensions(head: &[u8]) -> Option<(u32, u32)> {
    let size = |b: &[u8]| (!b.is_empty()).then(|| b.iter().fold(0, |n, &b| n << 8 | b as u32));
    if is_heic(head) {
        return heic_size(&heic_decoder(ZCursor::new(head)).ok()?);
    }
    if head.starts_with(PNG) {
        return size(head.get(16..20)?).zip(size(head.get(20..24)?));
    }
    if !head.starts_with(JPEG) {
        let kind = other::kind_of(head)?;
        return other::size(kind, std::io::Cursor::new(head));
    }
    let mut rest = &head[JPEG.len()..];
    loop {
        let marker = *rest.get(1)?;
        if rest[0] != 0xFF {
            return None;
        }
        if marker == 0xFF {
            rest = &rest[1..];
            continue;
        }
        let length = size(rest.get(2..4)?)? as usize;
        // Frame headers, except the three codes in this range that are not.
        if matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
            return size(rest.get(7..9)?).zip(size(rest.get(5..7)?));
        }
        rest = rest.get(2 + length.max(2)..)?;
    }
}

/// What is known about the state of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    Good,
    /// Shows something, but not all of the picture.
    Damaged,
    Unreadable,
}

/// Looks closer than decoding does, which passes over most damage. PNG files
/// have checksums. In a JPEG, changed bytes are noticed in most cases, and in a
/// progressive one only if the end is missing.
pub fn check(file: &[u8]) -> Health {
    if decode_reduced(file, 1).is_err() {
        return Health::Unreadable;
    }
    if !file.starts_with(JPEG) {
        return Health::Good;
    }
    let checked = Header::parse(file)
        .and_then(|header| entropy::check(&header, &entropy::Scan::new(&header, file)?));
    let good = match checked {
        Ok(()) => true,
        Err(jpeg::Error::Malformed(_)) => false,
        // The other decoder is less thorough, but knows every kind.
        Err(_) => {
            let options = jpeg_options(Some(JpegScale::Eighth)).set_strict_mode(true);
            let mut decoder = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(file), options);
            decoder.decode().is_ok()
        }
    };
    if good {
        Health::Good
    } else {
        Health::Damaged
    }
}

fn jpeg_options(scale: Option<JpegScale>) -> DecoderOptions {
    DecoderOptions::default()
        .jpeg_set_scale(scale)
        .jpeg_set_out_colorspace(ColorSpace::RGB)
        .set_max_width(1 << 16)
        .set_max_height(1 << 16)
}

/// Decodes a JPEG, PNG, HEIC, TIFF, WebP or GIF file, in its own color space. See [`Profile`].
pub fn decode(file: &[u8]) -> Result<Image, Error> {
    decode_reduced(file, u32::MAX)
}

/// Whether [`decode_reduced`] is faster if fewer pixels are wanted.
pub fn reduces(file: &[u8]) -> bool {
    file.starts_with(JPEG)
}

/// Like [`decode`], but a JPEG may come out smaller, which is much faster. Its
/// longest side has at least `longest` pixels, or all there are.
pub fn decode_reduced(file: &[u8], longest: u32) -> Result<Image, Error> {
    let size = checked_size(file)?;
    let image = if file.starts_with(PNG) {
        decode_png(file)?
    } else if is_heic(file) {
        decode_heic(file, 1)?
    } else if let Some(kind) = other::kind_of(file) {
        foreign(|| other::decode(kind, file))?
    } else {
        let (width, height, rgb) = decode_jpeg(file, size, longest, ColorSpace::RGB)?;
        Image { width, height, rgb }
    };
    let expected = image.width as usize * image.height as usize * 3;
    if expected == 0 || image.rgb.len() != expected {
        return Err(message("unexpected amount of pixels"));
    }
    Ok(image)
}

/// The same pixels as [`decode_reduced`], but ready for the GPU. A JPEG is
/// decoded into this form at once, which saves converting it afterwards.
pub fn decode_rgba(file: &[u8], longest: u32) -> Result<Rgba, Error> {
    if file.starts_with(JPEG) {
        let size = checked_size(file)?;
        // Not every kind of JPEG comes out like this; those take the long way.
        if let Ok((width, height, pixels)) = decode_jpeg(file, size, longest, ColorSpace::RGBA) {
            let expected = width as usize * height as usize * 4;
            if expected > 0 && pixels.len() == expected {
                return Ok(Rgba {
                    width,
                    height,
                    pixels,
                });
            }
        }
    }
    Ok(Rgba::from(&decode_reduced(file, longest)?))
}

/// The stored size, unless it claims too much.
fn checked_size(file: &[u8]) -> Result<(u32, u32), Error> {
    let (width, height) = match dimensions(file) {
        Some(size) => size,
        None if file.starts_with(JPEG) || file.starts_with(PNG) || is_heic(file) => {
            return Err(message("damaged header"))
        }
        None => return Err(Error::UnknownFormat),
    };
    if width as u64 * height as u64 > MAX_PIXELS {
        return Err(Error::TooLarge);
    }
    Ok((width, height))
}

fn decode_jpeg(
    file: &[u8],
    (width, height): (u32, u32),
    longest: u32,
    colors: ColorSpace,
) -> Result<(u32, u32, Vec<u8>), Error> {
    let scales = [
        (8, JpegScale::Eighth),
        (4, JpegScale::Quarter),
        (2, JpegScale::Half),
    ];
    let enough = |(divisor, _): &(u32, _)| width.max(height) / divisor >= longest;
    let scale = scales.into_iter().find(enough).map(|(_, scale)| scale);
    let options = jpeg_options(scale).jpeg_set_out_colorspace(colors);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(file), options);
    let pixels = foreign(|| decoder.decode().map_err(message))?;
    let (width, height) = decoder
        .output_dimensions()
        .ok_or_else(|| message("no size"))?;
    Ok((width as u32, height as u32, pixels))
}

/// Decodes a HEIC file with so many threads, for one that the user waits for. Photos of
/// iPhones consist of tiles, which are decoded beside each other.
pub fn decode_heic_with(file: &[u8], threads: usize) -> Result<Image, Error> {
    checked_size(file)?;
    decode_heic(file, threads)
}

/// For tests: brightness and both colors of each picture that a HEIC file is made of, as they
/// were decoded.
#[doc(hidden)]
pub fn heic_planes(file: &[u8]) -> Result<Vec<Vec<u8>>, Error> {
    let tiles = heic_decoder(ZCursor::new(file))?.decode_tiles_yuv();
    let tiles = tiles.map_err(|e| Error::Decode(format!("{e:?}")))?;
    Ok(tiles.into_iter().map(|tile| tile.yuv).collect())
}

fn decode_heic(file: &[u8], threads: usize) -> Result<Image, Error> {
    let mut decoder = heic_decoder_with(ZCursor::new(file), threads)?;
    let pixels = foreign(|| {
        let pixels = decoder.decode();
        pixels.map_err(|e| Error::Decode(format!("{e:?}")))
    })?;
    let (width, height) = heic_size(&decoder).ok_or_else(|| message("no size"))?;
    let color = decoder.colorspace().ok_or_else(|| message("no color"))?;
    let rgb = match color {
        ColorSpace::RGB => pixels,
        ColorSpace::RGBA => over_white::<4>(&pixels),
        ColorSpace::LumaA => over_white::<2>(&pixels),
        ColorSpace::Luma => pixels.iter().flat_map(|&g| [g; 3]).collect(),
        _ => return Err(message("unexpected colors")),
    };
    Ok(Image { width, height, rgb })
}

/// Transparent areas become white. The last of `N` channels is opacity.
pub(crate) fn over_white<const N: usize>(pixels: &[u8]) -> Vec<u8> {
    let over = |c: u8, a: u8| ((c as u32 * a as u32 + 255 * (255 - a as u32) + 127) / 255) as u8;
    let pixels = pixels.as_chunks::<N>().0.iter();
    pixels
        .flat_map(|p| {
            let color = |c: usize| over(p[c.min(N - 2)], p[N - 1]);
            [color(0), color(1), color(2)]
        })
        .collect()
}

fn decode_png(file: &[u8]) -> Result<Image, Error> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(file));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(message)?;
    let size = reader.output_buffer_size().ok_or(Error::TooLarge)?;
    let mut pixels = vec![0; size];
    let info = reader.next_frame(&mut pixels).map_err(message)?;
    pixels.truncate(info.buffer_size());
    let rgb = match info.color_type {
        png::ColorType::Rgb => pixels,
        png::ColorType::Rgba => over_white::<4>(&pixels),
        png::ColorType::Grayscale => pixels.iter().flat_map(|&g| [g; 3]).collect(),
        png::ColorType::GrayscaleAlpha => over_white::<2>(&pixels),
        png::ColorType::Indexed => return Err(message("palette was not expanded")),
    };
    Ok(Image {
        width: info.width,
        height: info.height,
        rgb,
    })
}

/// sRGB to linear light, scaled to 16 bits.
static LINEAR: LazyLock<[u16; 256]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        let c = i as f64 / 255.0;
        let linear = if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        };
        (linear * 65_535.0 + 0.5) as u16
    })
});

/// Linear light back to sRGB, indexed by the upper 12 of 16 bits.
static SRGB: LazyLock<Vec<u8>> = LazyLock::new(|| {
    (0..4096)
        .map(|i| {
            // Middle of the interval this entry stands for.
            let linear = (i as f64 * 16.0 + 7.5) / 65_535.0;
            let c = if linear <= 0.003_130_8 {
                linear * 12.92
            } else {
                1.055 * linear.powf(1.0 / 2.4) - 0.055
            };
            (c * 255.0 + 0.5) as u8
        })
        .collect()
});

/// From linear light of 16 bits to an sRGB value.
pub(crate) fn to_srgb(linear: u16) -> u8 {
    SRGB[linear as usize >> 4]
}

impl Image {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            rgb: vec![0; width as usize * height as usize * 3],
        }
    }

    /// Rotates and mirrors as told by the EXIF orientation tag (1 to 8).
    pub fn oriented(self, orientation: u16) -> Self {
        if !(2..=8).contains(&orientation) {
            return self;
        }
        let (w, h) = (self.width as usize, self.height as usize);
        let (width, height) = if orientation >= 5 { (h, w) } else { (w, h) };
        let mut rgb = Vec::with_capacity(self.rgb.len());
        for y in 0..height {
            for x in 0..width {
                let (sx, sy) = match orientation {
                    2 => (w - 1 - x, y),
                    3 => (w - 1 - x, h - 1 - y),
                    4 => (x, h - 1 - y),
                    5 => (y, x),
                    6 => (y, h - 1 - x),
                    7 => (w - 1 - y, h - 1 - x),
                    _ => (w - 1 - y, x),
                };
                let at = (sy * w + sx) * 3;
                rgb.extend(&self.rgb[at..at + 3]);
            }
        }
        Self {
            width: width as u32,
            height: height as u32,
            rgb,
        }
    }

    /// Makes one pixel of each square with this many on a side, by averaging in linear light.
    /// What is left over at the right and at the bottom goes into the last ones.
    pub fn reduced(&self, divisor: u32, split: Split) -> Rgba {
        reduced::<3>(&self.rgb, [self.width, self.height], divisor, split)
    }

    /// Shrinks by averaging in linear light. The size must not grow.
    pub fn shrunk(&self, width: u32, height: u32) -> Self {
        assert!((1..=self.width).contains(&width) && (1..=self.height).contains(&height));
        if (width, height) == (self.width, self.height) {
            return self.clone();
        }
        let linear = &*LINEAR;
        let rows = self.width as usize * 3;
        let across = spans(self.width, width);
        // Sum source rows, already shrunk horizontally, into each output row.
        let shrink_row = |y: usize, out: &mut [f32]| {
            let row = &self.rgb[y * rows..][..rows];
            for (span, out) in across.iter().zip(out.as_chunks_mut::<3>().0.iter_mut()) {
                let mut sum = [0f32; 3];
                // Inner pixels count fully, so add them as integers.
                let inner = &row[(span.first + 1) * 3..span.last.max(span.first + 1) * 3];
                let mut whole = [0u32; 3];
                for p in inner.as_chunks::<3>().0.iter() {
                    for c in 0..3 {
                        whole[c] += linear[p[c] as usize] as u32;
                    }
                }
                for c in 0..3 {
                    sum[c] = whole[c] as f32
                        + linear[row[span.first * 3 + c] as usize] as f32 * span.first_weight;
                    if span.last > span.first {
                        sum[c] += linear[row[span.last * 3 + c] as usize] as f32 * span.last_weight;
                    }
                    out[c] = sum[c] * span.scale;
                }
            }
        };
        let srgb = &*SRGB;
        let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
        let mut current = vec![0f32; width as usize * 3];
        let mut loaded = usize::MAX;
        for span in spans(self.height, height) {
            let mut sum = vec![0f32; width as usize * 3];
            for y in span.first..=span.last {
                // Neighboring output rows can share a source row.
                if y != loaded {
                    shrink_row(y, &mut current);
                    loaded = y;
                }
                let weight = if y == span.first {
                    span.first_weight
                } else if y == span.last {
                    span.last_weight
                } else {
                    1.0
                };
                for (sum, value) in sum.iter_mut().zip(&current) {
                    *sum += value * weight;
                }
            }
            rgb.extend(sum.iter().map(|v| {
                let value = (v * span.scale + 0.5).clamp(0.0, 65_535.0) as usize;
                srgb[value >> 4]
            }));
        }
        Self { width, height, rgb }
    }
}

/// The source pixels that one output pixel covers along one axis.
struct Span {
    first: usize,
    last: usize,
    first_weight: f32,
    last_weight: f32,
    /// One over the covered length.
    scale: f32,
}

fn spans(from: u32, to: u32) -> Vec<Span> {
    let ratio = from as f64 / to as f64;
    (0..to)
        .map(|i| {
            let start = i as f64 * ratio;
            let end = ((i + 1) as f64 * ratio).min(from as f64);
            let first = (start as usize).min(from as usize - 1);
            let last = (end.ceil() as usize - 1).clamp(first, from as usize - 1);
            let first_weight = end.min(first as f64 + 1.0) - start;
            Span {
                first,
                last,
                first_weight: first_weight as f32,
                last_weight: (end - last as f64) as f32,
                scale: (1.0 / ratio) as f32,
            }
        })
        .collect()
}

/// BC1 thumbnails for each of `sizes`, which must be ordered smallest first.
/// `profile` is the color space of the image, unless that is sRGB.
pub fn thumbnails(image: &Image, sizes: &[(u32, u32)], profile: Option<&Profile>) -> Vec<Vec<u8>> {
    let mut source = None;
    let mut out: Vec<Vec<u8>> = sizes
        .iter()
        .rev()
        .map(|&(width, height)| {
            // Each size is made from the next larger one.
            let mut next = source.as_ref().unwrap_or(image).shrunk(width, height);
            // Once, on the first and largest one: it has far fewer pixels.
            if let Some(profile) = profile.filter(|_| source.is_none()) {
                profile.apply(&mut next);
            }
            let bytes = crate::bc1::encode(&next);
            source = Some(next);
            bytes
        })
        .collect();
    out.reverse();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_testkit::photo::{jpeg, rgb_pixels, JpegSpec};
    use memories_testkit::Rng;

    fn numbered(width: u32, height: u32) -> Image {
        let pixels = (0..width * height).flat_map(|i| [i as u8; 3]);
        Image {
            width,
            height,
            rgb: pixels.collect(),
        }
    }

    fn values(image: &Image) -> Vec<u8> {
        image.rgb.iter().step_by(3).copied().collect()
    }

    #[test]
    fn a_reduced_picture_is_the_average_of_each_square() {
        let mut random = Rng(3);
        for (width, height, divisor) in [(64, 40, 2), (65, 43, 2), (130, 71, 4), (3, 90, 8)] {
            let image = Image {
                width,
                height,
                rgb: (0..width * height * 3)
                    .map(|_| random.next_u64() as u8)
                    .collect(),
            };
            let backwards = |count: usize, run: &(dyn Fn(usize) + Sync)| {
                (0..count).rev().for_each(run);
            };
            let small = Rgba::from(&image).reduced(divisor, &backwards);
            let size = [width, height].map(|side| (side / divisor).max(1));
            assert_eq!([small.width, small.height], size);
            assert_eq!(small, image.reduced(divisor, &backwards));
            assert!(small.pixels.iter().skip(3).step_by(4).all(|a| *a == 255));
            if width % divisor == 0 && height % divisor == 0 {
                let other = image.shrunk(size[0], size[1]);
                let small = small.to_rgb();
                let mut both = other.rgb.iter().zip(&small.rgb);
                assert!(both.all(|(a, b)| a.abs_diff(*b) <= 1));
            }
        }
        let same = numbered(20, 40);
        assert_eq!(
            same.reduced(1, &|n, run| (0..n).for_each(run)),
            Rgba::from(&same)
        );
        // Nothing at the edge is lost, and light is what is averaged.
        let mut black = Rgba::from(&Image::new(3, 1));
        black.pixels[8..11].fill(255);
        let alone = |count: usize, run: &(dyn Fn(usize) + Sync)| (0..count).for_each(run);
        assert_eq!(black.reduced(2, &alone).pixels, [156, 156, 156, 255]);
    }

    #[test]
    fn applies_every_orientation() {
        // 0 1 2
        // 3 4 5
        let expected: [(u16, u32, [u8; 6]); 8] = [
            (1, 3, [0, 1, 2, 3, 4, 5]),
            (2, 3, [2, 1, 0, 5, 4, 3]),
            (3, 3, [5, 4, 3, 2, 1, 0]),
            (4, 3, [3, 4, 5, 0, 1, 2]),
            (5, 2, [0, 3, 1, 4, 2, 5]),
            (6, 2, [3, 0, 4, 1, 5, 2]),
            (7, 2, [5, 2, 4, 1, 3, 0]),
            (8, 2, [2, 5, 1, 4, 0, 3]),
        ];
        for (orientation, width, pixels) in expected {
            let result = numbered(3, 2).oriented(orientation);
            assert_eq!(result.width, width);
            assert_eq!(values(&result), pixels, "orientation {orientation}");
        }
    }

    #[test]
    fn shrinking_keeps_brightness() {
        for gray in [0, 1, 7, 90, 200, 255] {
            let mut image = Image::new(97, 41);
            image.rgb.fill(gray);
            for (w, h) in [(96, 40), (13, 5), (1, 1), (97, 3)] {
                let result = image.shrunk(w, h);
                assert_eq!(result.rgb.len(), (w * h * 3) as usize);
                let wrong = result.rgb.iter().find(|v| v.abs_diff(gray) > 1);
                assert_eq!(wrong, None, "{gray} at {w}x{h}");
            }
        }
        // Half black, half white is 50% light, which is 188 in sRGB.
        let mut image = Image::new(2, 1);
        image.rgb[3..].fill(255);
        assert!(image.shrunk(1, 1).rgb[0].abs_diff(188) <= 1);
    }

    #[test]
    fn reads_sizes_and_pixels() {
        for progressive in [false, true] {
            let file = jpeg(&JpegSpec {
                width: 123,
                height: 77,
                progressive,
                quality: 95,
                ..Default::default()
            });
            assert_eq!(dimensions(&file), Some((123, 77)));
            assert_eq!(dimensions(&file[..20]), None);
            let image = decode(&file).unwrap();
            assert_eq!((image.width, image.height), (123, 77));
            let original = rgb_pixels(123, 77, 1);
            let difference = image.rgb.iter().zip(&original);
            let total: u32 = difference.map(|(a, b)| a.abs_diff(*b) as u32).sum();
            assert!(total / (original.len() as u32) < 12);
        }
        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, 2, 1);
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&[10, 20, 30, 255, 0, 0, 0, 0])
            .unwrap();
        writer.finish().unwrap();
        assert_eq!(dimensions(&file), Some((2, 1)));
        assert_eq!(decode(&file).unwrap().rgb, [10, 20, 30, 255, 255, 255]);
    }

    #[test]
    fn decodes_heic() {
        let file = include_bytes!("../tests/data/photo.heic");
        // Stored on its side; the file says how to turn it.
        assert_eq!(dimensions(file), Some((240, 320)));
        let image = decode(file).unwrap();
        let original = Image {
            width: 320,
            height: 240,
            rgb: rgb_pixels(320, 240, 5),
        }
        .oriented(6);
        assert_eq!((image.width, image.height), (240, 320));
        let difference = image.rgb.iter().zip(&original.rgb);
        let total: u32 = difference.map(|(a, b)| a.abs_diff(*b) as u32).sum();
        let mean = total / image.rgb.len() as u32;
        assert!(mean < 8, "differs by {mean}");

        let mut rng = Rng(23);
        for _ in 0..150 {
            let mut damaged = file.to_vec();
            damaged.truncate(1 + rng.below(file.len() as u64) as usize);
            for _ in 0..rng.below(4) {
                let i = rng.below(damaged.len() as u64) as usize;
                damaged[i] = rng.next_u64() as u8;
            }
            let _ = decode(&damaged);
        }
    }

    #[test]
    fn reduced_decoding_is_the_same_picture() {
        let file = jpeg(&JpegSpec {
            width: 1603,
            height: 1101,
            ..Default::default()
        });
        let full = decode(&file).unwrap();
        for (longest, width) in [(100, 201), (300, 401), (801, 802), (1000, 1603)] {
            let image = decode_reduced(&file, longest).unwrap();
            assert_eq!(image.width, width, "for {longest}");
            let [a, b] = [&image, &full].map(|i| i.shrunk(100, 69));
            let differences = a.rgb.iter().zip(&b.rgb);
            let differences = differences.map(|(a, b)| *a as i32 - *b as i32);
            let count = a.rgb.len() as f32;
            // This picture has much harder edges than photos do.
            let mean = differences.clone().map(i32::abs).sum::<i32>() as f32 / count;
            assert!(mean < 4.0, "{mean} for {longest}");
            // Neither brighter nor darker.
            let shift = differences.sum::<i32>() as f32 / count;
            assert!(shift.abs() < 0.6, "{shift} for {longest}");
        }
    }

    #[test]
    fn rgba_has_the_same_pixels() {
        use memories_testkit::photo::Sampling;
        let kinds = [
            Sampling::S420,
            Sampling::S422,
            Sampling::S444,
            Sampling::Gray,
        ];
        for (sampling, progressive) in kinds.iter().flat_map(|&s| [(s, false), (s, true)]) {
            let file = jpeg(&JpegSpec {
                width: 203,
                height: 131,
                sampling,
                progressive,
                ..Default::default()
            });
            for longest in [20, 50, 100, u32::MAX] {
                let rgb = decode_reduced(&file, longest).unwrap();
                let rgba = decode_rgba(&file, longest).unwrap();
                assert_eq!(
                    rgba,
                    Rgba::from(&rgb),
                    "{sampling:?} {progressive} {longest}"
                );
                assert_eq!(rgba.to_rgb(), rgb);
            }
        }
        let heic = include_bytes!("../tests/data/photo.heic");
        let rgba = decode_rgba(heic, u32::MAX).unwrap();
        assert_eq!(rgba.to_rgb(), decode(heic).unwrap());
        assert_eq!(decode_rgba(b"hello", 10), Err(Error::UnknownFormat));
    }

    #[test]
    fn damaged_files_return_errors() {
        assert_eq!(decode(b"hello"), Err(Error::UnknownFormat));
        assert!(decode(&[0xFF, 0xD8]).is_err());
        let original = jpeg(&JpegSpec {
            width: 100,
            height: 80,
            ..Default::default()
        });
        let mut rng = Rng(17);
        for _ in 0..500 {
            let mut file = original.clone();
            file.truncate(1 + rng.below(file.len() as u64) as usize);
            let i = rng.below(file.len() as u64) as usize;
            file[i] = rng.next_u64() as u8;
            assert_eq!(decode_rgba(&file, u32::MAX).is_ok(), decode(&file).is_ok());
        }
    }

    #[test]
    fn makes_one_thumbnail_per_size() {
        let image = Image {
            width: 300,
            height: 200,
            rgb: rgb_pixels(300, 200, 3),
        };
        let thumbs = thumbnails(&image, &[(8, 5), (16, 11), (64, 43)], None);
        let lengths: Vec<_> = thumbs.iter().map(Vec::len).collect();
        assert_eq!(lengths, [2 * 2 * 8, 4 * 3 * 8, 16 * 11 * 8]);
    }
}
