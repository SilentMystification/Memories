//! Pictures as decoders give them out: brightness, and color for each four pixels.

use crate::Picture;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// Both colors in planes of their own.
    Planar,
    /// Both colors in turn.
    Pairs,
    /// The same with two bytes for each value, the upper one last.
    Wide,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standard {
    Bt601,
    Bt709,
    Bt2020,
}

/// Where everything is. It comes from a driver, so nothing of it is trusted.
#[derive(Clone, Copy, Debug)]
pub struct Shape {
    pub width: usize,
    pub height: usize,
    /// Bytes from one row to the next.
    pub stride: usize,
    /// Rows from the brightness to the colors.
    pub rows: usize,
    pub layout: Layout,
    pub standard: Standard,
    /// All values are used, not only 16 to 235.
    pub full: bool,
    /// Degrees by which it has to be turned clockwise.
    pub rotation: u16,
}

/// The picture upright, its longest side with `longest` pixels or as many as there are.
/// `None` if the data does not have all of it.
pub fn upright(data: &[u8], shape: &Shape, longest: u32) -> Option<Picture> {
    let Shape { width, height, .. } = *shape;
    let most = width.max(height);
    if most == 0 || most > 16_384 {
        return None;
    }
    let longest = (longest.max(1) as usize).min(most);
    let scaled = |side: usize| ((side * longest + most / 2) / most).max(1);
    let (w, h) = (scaled(width), scaled(height));

    let bytes = if shape.layout == Layout::Wide { 2 } else { 1 };
    let (half_w, half_h) = (width.div_ceil(2), height.div_ceil(2));
    let (color_stride, color_row) = match shape.layout {
        Layout::Planar => (shape.stride.div_ceil(2), half_w),
        _ => (shape.stride, 2 * half_w * bytes),
    };
    let first = shape.stride.checked_mul(shape.rows)?;
    let second = color_stride.checked_mul(shape.rows.div_ceil(2))?;
    let second = first.checked_add(second)?;
    let start = if shape.layout == Layout::Planar {
        second
    } else {
        first
    };
    let end = color_stride
        .checked_mul(half_h - 1)?
        .checked_add(color_row)?;
    let fits = shape.stride >= width * bytes && color_stride >= color_row && shape.rows >= height;
    if !fits || start.checked_add(end)? > data.len() {
        return None;
    }

    // In 65536ths.
    let [vr, ug, vg, ub] = match shape.standard {
        Standard::Bt601 => [104_597, -25_675, -53_279, 132_201],
        Standard::Bt709 => [117_489, -13_975, -34_925, 138_438],
        Standard::Bt2020 => [110_013, -12_277, -42_626, 140_363],
    };
    let (dark, light, color) = match shape.full {
        true => (0, 65_536, 224),
        false => (16, 76_309, 255),
    };
    let [vr, ug, vg, ub] = [vr, ug, vg, ub].map(|part: i32| part / 255 * color);

    let turned = matches!(shape.rotation, 90 | 270);
    let (wide, high) = if turned { (h, w) } else { (w, h) };
    let mut rgba = vec![255; wide * high * 4];
    let (pixels, _) = rgba.as_chunks_mut::<4>();
    // Where the first pixel of a row goes, and how far apart the others are.
    let place = |row: usize| -> (usize, isize) {
        match shape.rotation {
            90 => (h - 1 - row, wide as isize),
            180 => ((h - 1 - row) * wide + w - 1, -1),
            270 => ((w - 1) * wide + row, -(wide as isize)),
            _ => (row * wide, 1),
        }
    };
    let columns: Vec<usize> = (0..w).map(|x| (2 * x + 1) * width / (2 * w)).collect();
    for row in 0..h {
        let y = (2 * row + 1) * height / (2 * h);
        let light_row = &data[y * shape.stride..][..width * bytes];
        let colors = &data[first + y / 2 * color_stride..][..color_row];
        let others = match shape.layout {
            Layout::Planar => &data[second + y / 2 * color_stride..][..color_row],
            _ => colors,
        };
        let (mut to, step) = place(row);
        for &x in &columns {
            let (y, u, v) = match shape.layout {
                Layout::Planar => (light_row[x], colors[x / 2], others[x / 2]),
                Layout::Pairs => (light_row[x], colors[x / 2 * 2], colors[x / 2 * 2 + 1]),
                Layout::Wide => {
                    let at = x / 2 * 4;
                    (light_row[2 * x + 1], colors[at + 1], colors[at + 3])
                }
            };
            let y = (y as i32 - dark) * light + 32_768;
            let (u, v) = (u as i32 - 128, v as i32 - 128);
            let out = [y + vr * v, y + ug * u + vg * v, y + ub * u];
            let [r, g, b] = out.map(|value| (value >> 16).clamp(0, 255) as u8);
            pixels[to] = [r, g, b, 255];
            to = to.wrapping_add_signed(step);
        }
    }
    Some(Picture {
        width: wide as u32,
        height: high as u32,
        rgba,
    })
}

/// Left and right of what a decoder gives out for so many channels, in the usual order: left,
/// right, middle, deep, and then those behind. The deep one is left out, as players do.
pub fn in_stereo(samples: &[i16], channels: usize) -> Vec<i16> {
    match channels {
        0 => Vec::new(),
        1 => samples.iter().flat_map(|one| [*one; 2]).collect(),
        2 => samples.to_vec(),
        _ => {
            let frames = samples.chunks_exact(channels);
            let mixed = frames.flat_map(|frame| {
                let at = |i: usize| frame.get(i).map_or(0, |one| *one as i32);
                let side = |i: usize| (at(i) + (at(2) + at(4 + i)) * 7 / 10) / 2;
                [side(0), side(1)].map(|one| one.clamp(-32_768, 32_767) as i16)
            });
            mixed.collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(layout: Layout, rotation: u16) -> Shape {
        Shape {
            width: 4,
            height: 2,
            stride: 6 * if layout == Layout::Wide { 2 } else { 1 },
            rows: 2,
            layout,
            standard: Standard::Bt709,
            full: false,
            rotation,
        }
    }

    /// Red on the left and white on the right, as each kind of decoder tells it.
    fn picture(layout: Layout) -> Vec<u8> {
        let light = [63, 63, 235, 235, 0, 0];
        let mut data: Vec<u8> = [light, light].concat();
        match layout {
            Layout::Planar => data.extend([102, 128, 0, 240, 128, 0]),
            _ => data.extend([102, 240, 128, 128, 0, 0]),
        }
        if layout == Layout::Wide {
            data = data.iter().flat_map(|value| [0, *value]).collect();
        }
        data
    }

    #[test]
    fn colors_and_directions_are_right_in_every_layout() {
        for layout in [Layout::Planar, Layout::Pairs, Layout::Wide] {
            let data = picture(layout);
            for rotation in [0, 90, 180, 270] {
                let made = upright(&data, &shape(layout, rotation), 99).unwrap();
                let turned = rotation % 180 != 0;
                let size = if turned { (2, 4) } else { (4, 2) };
                assert_eq!((made.width, made.height), size);
                let first = &made.rgba[..4];
                let last = &made.rgba[made.rgba.len() - 4..];
                let red = |p: &[u8]| p[0] > 245 && p[1] < 10 && p[2] < 10;
                let white = |p: &[u8]| p.iter().all(|value| *value > 250);
                let begins_red = matches!(rotation, 0 | 90);
                let (reds, whites) = if begins_red {
                    (first, last)
                } else {
                    (last, first)
                };
                assert!(
                    red(reds) && white(whites),
                    "{layout:?} {rotation}: {first:?} {last:?}"
                );
            }
            let small = upright(&data, &shape(layout, 0), 2).unwrap();
            assert_eq!((small.width, small.height, small.rgba.len()), (2, 1, 8));
            // A driver that tells of more than it gives.
            let short = &data[..data.len() - 5 * if layout == Layout::Wide { 2 } else { 1 }];
            assert!(upright(short, &shape(layout, 0), 99).is_none());
            let far = Shape {
                rows: usize::MAX / 2,
                ..shape(layout, 0)
            };
            assert!(upright(&data, &far, 99).is_none());
        }
    }

    #[test]
    fn red_is_red_in_every_standard() {
        let reds = [
            (Standard::Bt601, [81, 90, 240]),
            (Standard::Bt709, [63, 102, 240]),
            (Standard::Bt2020, [74, 97, 240]),
        ];
        for (standard, [y, u, v]) in reds {
            let shape = Shape {
                standard,
                ..shape(Layout::Pairs, 0)
            };
            let data = [[y; 6], [y; 6], [u, v, u, v, 0, 0]].concat();
            let made = upright(&data, &shape, 9).unwrap();
            let [r, g, b, _] = made.rgba[..4] else {
                unreachable!()
            };
            assert!(r > 250 && g < 5 && b < 5, "{standard:?}: {r} {g} {b}");
        }
    }

    #[test]
    fn all_channels_are_heard_on_two() {
        assert_eq!(in_stereo(&[1, 2], 1), [1, 1, 2, 2]);
        assert_eq!(in_stereo(&[1, 2], 2), [1, 2]);
        assert_eq!(in_stereo(&[100, 0, 100, 9999, 0, 100], 6), [85, 70]);
        assert_eq!(in_stereo(&[1, 2, 3], 0), []);
    }
}
