//! AVIF: pictures as in AV1 videos, in the same boxes as HEIC.

use crate::image::{message, Error, Image, MAX_PIXELS};
use memories_core::boxes::{boxes, find, kinds, parts, places, properties, references};
use memories_core::boxes::{Grid, Reader};
use re_rav1d::dav1d::{Decoder, PixelLayout, PlanarImageComponent, Settings};
use std::collections::HashMap;
use std::ops::Range;

/// The start of a file is enough.
pub(crate) fn is_avif(head: &[u8]) -> bool {
    let size = head
        .first_chunk()
        .map_or(0, |size| u32::from_be_bytes(*size));
    let brands = head.get(8..(size as usize).min(head.len()).min(256));
    let (brands, _) = brands.unwrap_or_default().as_chunks::<4>();
    head.get(4..8) == Some(b"ftyp")
        && brands
            .iter()
            .any(|brand| brand == b"avif" || brand == b"avis")
}

/// What is done with a picture before it is shown, in this order.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Turn {
    /// Quarters against the clock.
    Quarters(u8),
    /// What is above goes below.
    Over,
    /// What is left goes right.
    Across,
}

#[derive(Default)]
struct About<'a> {
    size: Option<[u32; 2]>,
    /// Numbers for primary colors, curve and matrix, and whether all values are used.
    numbers: Option<([u16; 3], bool)>,
    icc: Option<&'a [u8]>,
    turns: Vec<Turn>,
    is_opacity: bool,
}

struct File<'a> {
    file: &'a [u8],
    ipco: &'a [u8],
    ipma: &'a [u8],
    iref: Option<&'a [u8]>,
    kinds: HashMap<u32, [u8; 4]>,
    places: HashMap<u32, Vec<Range<usize>>>,
    primary: u32,
}

impl<'a> File<'a> {
    fn open(file: &'a [u8]) -> Option<Self> {
        let meta = find(file, b"meta")?;
        // Its own numbers come before what is in it.
        let meta = meta.start + 4..meta.end;
        let inside = file.get(meta.clone())?;
        let part = |kind| find(inside, kind).map(|at| &inside[at]);
        let idat =
            find(inside, b"idat").map_or(0..0, |at| at.start + meta.start..at.end + meta.start);
        let mut pitm = Reader::new(part(b"pitm")?);
        let primary = match pitm.number(4)? >> 24 {
            0 => pitm.short()?,
            _ => pitm.long()?,
        };
        let iprp = part(b"iprp")?;
        Some(Self {
            file,
            ipco: &iprp[find(iprp, b"ipco")?],
            ipma: &iprp[find(iprp, b"ipma")?],
            iref: part(b"iref"),
            kinds: kinds(part(b"iinf")?)?,
            places: places(part(b"iloc")?, &idat, file.len())?,
            primary,
        })
    }

    fn about(&self, item: u32) -> Option<About<'a>> {
        let all: Vec<_> = boxes(self.ipco).collect();
        let mut out = About::default();
        for number in properties(self.ipma, item)?.into_iter().filter(|n| *n > 0) {
            let (kind, at) = all.get(number - 1)?;
            let content = &self.ipco[at.clone()];
            let mut data = Reader::new(content);
            match kind {
                b"ispe" => {
                    data.long()?;
                    out.size = Some([data.long()?, data.long()?]);
                }
                b"colr" if content.starts_with(b"nclx") => {
                    data.take(4)?;
                    let mut number = || Some(data.short()? as u16);
                    let numbers = [number()?, number()?, number()?];
                    out.numbers = Some((numbers, data.number(1)? >> 7 == 1));
                }
                b"colr" => out.icc = content.get(4..),
                b"irot" => out.turns.push(Turn::Quarters(data.number(1)? as u8 & 3)),
                b"imir" => out.turns.push(match data.number(1)? & 1 {
                    0 => Turn::Over,
                    _ => Turn::Across,
                }),
                b"auxC" => out.is_opacity = content.windows(5).any(|name| name == b"alpha"),
                _ => {}
            }
        }
        Some(out)
    }

    fn data(&self, item: u32) -> Option<Vec<u8>> {
        let places = self.places.get(&item)?;
        Some(
            places
                .iter()
                .flat_map(|at| &self.file[at.clone()])
                .copied()
                .collect(),
        )
    }

    /// A picture as stored, which can consist of others beside each other.
    fn decode(&self, item: u32) -> Result<Image, Error> {
        let damaged = || message("damaged file");
        let about = self.about(item).ok_or_else(damaged)?;
        let data = self.data(item).ok_or_else(damaged)?;
        match self.kinds.get(&item) {
            Some(b"av01") => decode_av1(data, about.numbers),
            Some(b"grid") => {
                let grid = Grid::read(&data).ok_or_else(damaged)?;
                let [width, height] = grid.size;
                let tiles = self.iref.and_then(|iref| parts(iref, item));
                let tiles = tiles.ok_or_else(damaged)?;
                let many = width as u64 * height as u64 > MAX_PIXELS;
                if many || tiles.len() != (grid.columns * grid.rows) as usize {
                    return Err(damaged());
                }
                let mut rgb = vec![0; width as usize * height as usize * 3];
                for (i, tile) in tiles.into_iter().enumerate() {
                    if self.kinds.get(&tile) != Some(b"av01") {
                        return Err(damaged());
                    }
                    let own = self.about(tile).ok_or_else(damaged)?;
                    let numbers = about.numbers.or(own.numbers);
                    let tile = decode_av1(self.data(tile).ok_or_else(damaged)?, numbers)?;
                    let left = (i as u32 % grid.columns) as u64 * tile.width as u64;
                    let top = (i as u32 / grid.columns) as u64 * tile.height as u64;
                    if left >= width as u64 || top >= height as u64 {
                        continue;
                    }
                    let count = (width as usize - left as usize).min(tile.width as usize) * 3;
                    let from = tile.rgb.chunks_exact(tile.width as usize * 3);
                    let to = rgb.chunks_exact_mut(width as usize * 3).skip(top as usize);
                    for (from, to) in from.zip(to) {
                        to[left as usize * 3..][..count].copy_from_slice(&from[..count]);
                    }
                }
                Ok(Image { width, height, rgb })
            }
            _ => Err(damaged()),
        }
    }

    /// How opaque each pixel is, in all three colors.
    fn opacity(&self) -> Option<Image> {
        let all = references(self.iref?)?.into_iter();
        let mut about = all.filter(|(kind, _, to)| kind == b"auxl" && to.contains(&self.primary));
        let (_, item, _) =
            about.find(|(_, item, _)| self.about(*item).is_some_and(|about| about.is_opacity))?;
        self.decode(item).ok()
    }
}

/// As shown.
pub(super) fn size(file: &[u8]) -> Option<(u32, u32)> {
    let file = File::open(file)?;
    let about = file.about(file.primary)?;
    let [width, height] = about
        .size
        .filter(|size| size.iter().all(|side| *side > 0))?;
    let quarters = |turn: &&Turn| matches!(turn, Turn::Quarters(n) if n % 2 == 1);
    match about.turns.iter().filter(quarters).count() % 2 {
        0 => Some((width, height)),
        _ => Some((height, width)),
    }
}

pub(super) fn icc(file: &[u8]) -> Option<Vec<u8>> {
    let file = File::open(file)?;
    Some(file.about(file.primary)?.icc?.to_vec())
}

/// Numbers for the primary colors and the curve, if there is no profile.
pub(crate) fn wide(file: &[u8]) -> Option<[u16; 2]> {
    if !is_avif(file) {
        return None;
    }
    let file = File::open(file)?;
    let about = file.about(file.primary)?;
    let ([primaries, curve, _], _) = about.numbers.filter(|_| about.icc.is_none())?;
    Some([primaries, curve])
}

pub(super) fn decode(file: &[u8]) -> Result<Image, Error> {
    let file = File::open(file).ok_or_else(|| message("damaged file"))?;
    let mut image = file.decode(file.primary)?;
    if let Some(opacity) = file.opacity().filter(|o| o.rgb.len() == image.rgb.len()) {
        for (color, opacity) in image.rgb.iter_mut().zip(opacity.rgb) {
            let opacity = opacity as u32;
            *color = ((*color as u32 * opacity + 255 * (255 - opacity) + 127) / 255) as u8;
        }
    }
    let about = file.about(file.primary).unwrap_or_default();
    Ok(about.turns.into_iter().fold(image, turned))
}

fn turned(image: Image, turn: Turn) -> Image {
    let (width, height) = (image.width as usize, image.height as usize);
    let (w, h) = match turn {
        Turn::Quarters(1 | 3) => (height, width),
        _ => (width, height),
    };
    let from = image.rgb.as_chunks::<3>().0;
    let mut rgb = Vec::with_capacity(image.rgb.len());
    for y in 0..h {
        rgb.extend((0..w).flat_map(|x| {
            let (x, y) = match turn {
                Turn::Quarters(1) => (width - 1 - y, x),
                Turn::Quarters(2) => (width - 1 - x, height - 1 - y),
                Turn::Quarters(3) => (y, height - 1 - x),
                Turn::Quarters(_) => (x, y),
                Turn::Over => (x, height - 1 - y),
                Turn::Across => (width - 1 - x, y),
            };
            from[y * width + x]
        }));
    }
    Image {
        width: w as u32,
        height: h as u32,
        rgb,
    }
}

fn decode_av1(data: Vec<u8>, numbers: Option<([u16; 3], bool)>) -> Result<Image, Error> {
    let mut settings = Settings::new();
    // One thread, because the caller works on several photos at once.
    settings.set_n_threads(1);
    settings.set_max_frame_delay(1);
    settings.set_frame_size_limit(MAX_PIXELS as u32);
    let mut decoder = Decoder::with_settings(&settings).map_err(message)?;
    decoder.send_data(data, None, None, None).map_err(message)?;
    // Some files have rough pictures before the whole one.
    let mut last = None;
    while let Ok(picture) = decoder.get_picture() {
        last = Some(picture);
        let _ = decoder.send_pending_data();
    }
    let picture = last.ok_or_else(|| message("no picture"))?;

    let (width, height) = (picture.width() as usize, picture.height() as usize);
    let (matrix, full) = match numbers {
        Some(([_, _, matrix], full)) => (matrix, full),
        None => (
            picture.matrix_coefficients() as u16,
            picture.color_range() == re_rav1d::dav1d::pixel::YUVRange::Full,
        ),
    };
    let [kr, kb]: [f32; 2] = match matrix {
        1 => [0.2126, 0.0722],
        4 => [0.30, 0.11],
        7 => [0.212, 0.087],
        9 | 10 => [0.2627, 0.0593],
        _ => [0.299, 0.114],
    };
    let kg = 1.0 - kr - kb;
    let layout = picture.pixel_layout();
    let (wide, tall) = match layout {
        PixelLayout::I420 => (2, 2),
        PixelLayout::I422 => (2, 1),
        _ => (1, 1),
    };
    let bits = picture.bits_per_component().map_or(8, |bits| bits.0);
    let unit = (1 << (bits - 8)) as f32;
    let most = ((1 << bits) - 1) as f32;
    let [black, light, color] = match full {
        true => [0.0, most, most],
        false => [16.0 * unit, 219.0 * unit, 224.0 * unit],
    };
    let row = |component, y: usize, out: &mut [f32]| {
        // In bytes, whatever the library says.
        let stride = picture.stride(component) as usize;
        let plane = picture.plane(component);
        let line = &plane[y * stride..];
        if bits == 8 {
            for (out, value) in out.iter_mut().zip(line) {
                *out = *value as f32;
            }
        } else {
            for (out, value) in out.iter_mut().zip(line.as_chunks::<2>().0) {
                *out = u16::from_ne_bytes(*value) as f32;
            }
        }
    };
    // The colors of a row, of which there can be fewer. Between two, both count.
    let few = [width.div_ceil(wide), height.div_ceil(tall)];
    let mut lines = [vec![0.0; few[0]], vec![0.0; few[0]]];
    let mut colors = |component, y: usize, out: &mut [f32]| {
        let [near, far] = &mut lines;
        let at = y / tall;
        row(component, at, near);
        if tall == 2 {
            let other = if y.is_multiple_of(2) {
                at.saturating_sub(1)
            } else {
                at + 1
            };
            row(component, other.min(few[1] - 1), far);
            for (near, far) in near.iter_mut().zip(far) {
                *near = (*near * 3.0 + *far) / 4.0;
            }
        }
        if wide == 1 {
            return out.copy_from_slice(near);
        }
        for (x, out) in out.iter_mut().enumerate() {
            let at = x / 2;
            let other = if x.is_multiple_of(2) {
                at.saturating_sub(1)
            } else {
                at + 1
            };
            *out = (near[at] * 3.0 + near[other.min(few[0] - 1)]) / 4.0;
        }
    };
    let byte = |value: f32| (value * 255.0 + 0.5) as u8;
    let middle = (1 << (bits - 1)) as f32;
    let mut rgb = vec![0; width * height * 3];
    let (mut ys, mut us, mut vs) = (vec![0.0; width], vec![0.0; width], vec![0.0; width]);
    for (y, out) in rgb.chunks_exact_mut(width * 3).enumerate() {
        row(PlanarImageComponent::Y, y, &mut ys);
        let pixels = out.as_chunks_mut::<3>().0.iter_mut();
        if layout == PixelLayout::I400 {
            for (out, y) in pixels.zip(&ys) {
                *out = [byte((y - black) / light); 3];
            }
            continue;
        }
        colors(PlanarImageComponent::U, y, &mut us);
        colors(PlanarImageComponent::V, y, &mut vs);
        for (out, ((y, u), v)) in pixels.zip(ys.iter().zip(&us).zip(&vs)) {
            let level = (y - black) / light;
            *out = if matrix == 0 {
                [(v - black) / light, level, (u - black) / light].map(byte)
            } else {
                let (u, v) = ((u - middle) / color, (v - middle) / color);
                let red = level + 2.0 * (1.0 - kr) * v;
                let blue = level + 2.0 * (1.0 - kb) * u;
                [red, (level - kr * red - kb * blue) / kg, blue].map(byte)
            };
        }
    }
    Ok(Image {
        width: width as u32,
        height: height as u32,
        rgb,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TURNED: &[u8] = include_bytes!("../../tests/data/photo.avif");

    #[test]
    fn photos_are_turned_as_they_say() {
        assert_eq!(size(TURNED), Some((24, 40)));
        let image = decode(TURNED).unwrap();
        assert_eq!((image.width, image.height), (24, 40));
        // The colors of the other test files, a quarter with the clock.
        let wanted = [[40, 50, 210], [200, 30, 30], [240, 240, 240], [30, 180, 40]];
        for (i, wanted) in wanted.into_iter().enumerate() {
            let at = ((10 + i / 2 * 20) * 24 + 6 + i % 2 * 12) * 3;
            let found = &image.rgb[at..at + 3];
            assert!(
                found.iter().zip(wanted).all(|(a, b)| a.abs_diff(b) < 6),
                "{i}: {found:?}"
            );
        }
    }

    #[test]
    fn pictures_are_mirrored() {
        let image = || Image {
            width: 2,
            height: 1,
            rgb: vec![1, 2, 3, 4, 5, 6],
        };
        assert_eq!(turned(image(), Turn::Across).rgb, [4, 5, 6, 1, 2, 3]);
        assert_eq!(turned(image(), Turn::Over).rgb, [1, 2, 3, 4, 5, 6]);
    }
}
