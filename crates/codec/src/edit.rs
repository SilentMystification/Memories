//! Applies what the user changed about a photo to its pixels. See [`Edit`].

use crate::image::Image;
use crate::jpeg::cpu::Split;
use memories_core::Edit;
use std::sync::Mutex;

/// Rows that are made in one go.
const BAND: usize = 64;

/// What is shown of a photo. `image` is all of it, upright and in sRGB, at any size.
pub fn apply(image: &Image, edit: &Edit, split: Split) -> Image {
    let (width, height) = edit.size((image.width, image.height));
    if width == 0 || height == 0 || edit.is_none() {
        return image.clone();
    }
    let mut out = Image::new(width, height);
    let colors = (!edit.light.is_none()).then(|| Colors::new(edit));
    let places = Places::new(image, edit);
    let row = width as usize * 3;
    let bands: Vec<Mutex<&mut [u8]>> = out.rgb.chunks_mut(row * BAND).map(Mutex::new).collect();
    split(bands.len(), &|i| {
        // Nobody else has this band.
        let Ok(mut band) = bands[i].lock() else {
            return;
        };
        for (y, line) in band.chunks_mut(row).enumerate() {
            places.row(image, i * BAND + y, line);
            if let Some(colors) = &colors {
                colors.change(line);
            }
        }
    });
    drop(bands);
    out
}

/// Where the pixels come from.
enum Places {
    /// Whole pixels: the first one, and the steps to the next one in the row and to the next
    /// row, all as numbers of pixels.
    Exact {
        first: isize,
        across: isize,
        down: isize,
    },
    /// In between: like [`Edit::to_photo`], but from pixels to pixels.
    Between([f32; 6], Option<Glass>),
}

/// What is corrected because of the lens, in tables by the distance from the middle.
struct Glass {
    middle: [f32; 2],
    corner: f32,
    /// How much further the place in the file is, how much brighter it gets, and how much
    /// further red and blue are.
    steps: Vec<[f32; 4]>,
    /// The colors are not at the same place.
    apart: bool,
}

impl Glass {
    const STEPS: usize = 2048;

    fn new(image: &Image, edit: &Edit) -> Option<Self> {
        if edit.lens.is_none() {
            return None;
        }
        let (w, h) = (image.width as f32, image.height as f32);
        let zoom = edit.lens.zoom(w / h);
        let step = |i: usize| {
            let distance = i as f32 / Self::STEPS as f32;
            let scale = edit.lens.scale(zoom, distance);
            let [red, _, blue] = edit.lens.apart(distance * scale);
            [scale, edit.lens.gain(distance * scale), red, blue]
        };
        Some(Self {
            middle: [w / 2.0 - 0.5, h / 2.0 - 0.5],
            corner: w.hypot(h) / 2.0,
            steps: (0..=Self::STEPS + 1).map(step).collect(),
            apart: edit.lens.known.edges != [0; 6],
        })
    }

    /// The place in the file for one in the corrected photo, how much brighter it gets, and
    /// the steps from there to red and to blue.
    fn place(&self, x: f32, y: f32) -> (f32, f32, f32, [[f32; 2]; 2]) {
        let (dx, dy) = (x - self.middle[0], y - self.middle[1]);
        let at = (dx.hypot(dy) / self.corner).min(1.0) * Self::STEPS as f32;
        let (low, part) = (at as usize, at.fract());
        let (a, b) = (self.steps[low], self.steps[low + 1]);
        let [scale, gain, red, blue] = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * part);
        let (dx, dy) = (dx * scale, dy * scale);
        let away = [red, blue].map(|color| [dx * (color - 1.0), dy * (color - 1.0)]);
        (self.middle[0] + dx, self.middle[1] + dy, gain, away)
    }
}

impl Places {
    fn new(image: &Image, edit: &Edit) -> Self {
        let (w, h) = (image.width as usize, image.height as usize);
        let size = edit.size((image.width, image.height));
        let glass = Glass::new(image, edit);
        if edit.angle != 0 || glass.is_some() {
            let [a, b, c, d, e, f] = edit.to_photo((w as f32, h as f32));
            let (u, v) = (1.0 / size.0 as f32, 1.0 / size.1 as f32);
            let (w, h) = (w as f32, h as f32);
            // From the middle of a pixel to the middle of a pixel.
            let start =
                |x: f32, y: f32, z: f32, side: f32| (x * u + y * v) * side / 2.0 + z * side - 0.5;
            let way = [
                a * u * w,
                b * v * w,
                start(a, b, c, w),
                d * u * h,
                e * v * h,
                start(d, e, f, h),
            ];
            return Self::Between(way, glass);
        }
        let frame = edit.frame((image.width, image.height));
        let side = |all: u32, from: u16, size: u32| {
            let from = all as f64 * from as f64 / memories_core::WHOLE as f64;
            (from.round() as u32).min(all - size) as isize
        };
        let (x, y) = (
            side(frame.0, edit.crop[0], size.0),
            side(frame.1, edit.crop[1], size.1),
        );
        let (w, h) = (w as isize, h as isize);
        // Where the pixel at the top left of the frame is, and the steps from there.
        let at = |x: isize, y: isize| y * w + if edit.mirrored { w - 1 - x } else { x };
        let (first, right, below) = match edit.turns % 4 {
            0 => (at(0, 0), at(1, 0), at(0, 1)),
            1 => (at(0, h - 1), at(0, h - 2), at(1, h - 1)),
            2 => (at(w - 1, h - 1), at(w - 2, h - 1), at(w - 1, h - 2)),
            _ => (at(w - 1, 0), at(w - 1, 1), at(w - 2, 0)),
        };
        let (across, down) = (right - first, below - first);
        Self::Exact {
            first: first + x * across + y * down,
            across,
            down,
        }
    }

    fn row(&self, image: &Image, y: usize, out: &mut [u8]) {
        let pixels = image.rgb.as_chunks::<3>().0;
        let out = out.as_chunks_mut::<3>().0;
        match self {
            Self::Exact {
                first,
                across,
                down,
            } => {
                let start = first + y as isize * down;
                if *across == 1 {
                    out.copy_from_slice(&pixels[start as usize..][..out.len()]);
                    return;
                }
                for (x, out) in out.iter_mut().enumerate() {
                    *out = pixels[(start + x as isize * across) as usize];
                }
            }
            Self::Between([a, b, c, d, e, f], glass) => {
                let (w, h) = (image.width as usize, image.height as usize);
                let (from_x, from_y) = (b * y as f32 + c, e * y as f32 + f);
                for (x, out) in out.iter_mut().enumerate() {
                    let (sx, sy) = (a * x as f32 + from_x, d * x as f32 + from_y);
                    let Some(glass) = glass else {
                        *out = mixed(pixels, (w, h), sx, sy).map(|value| (value + 0.5) as u8);
                        continue;
                    };
                    let (sx, sy, gain, away) = glass.place(sx, sy);
                    let mut color = mixed(pixels, (w, h), sx, sy);
                    if glass.apart {
                        for (c, [dx, dy]) in [0, 2].into_iter().zip(away) {
                            color[c] = mixed(pixels, (w, h), sx + dx, sy + dy)[c];
                        }
                    }
                    *out = color.map(|value| (value * gain + 0.5) as u8);
                }
            }
        }
    }
}

/// Between the four pixels around a place, or at the nearest edge.
#[inline]
fn mixed(pixels: &[[u8; 3]], (w, h): (usize, usize), x: f32, y: f32) -> [f32; 3] {
    let (x, y) = (x.clamp(0.0, (w - 1) as f32), y.clamp(0.0, (h - 1) as f32));
    let (left, top) = (x as usize, y as usize);
    let (right, low) = ((left + 1).min(w - 1), (top + 1).min(h - 1));
    let (u, v) = (x - left as f32, y - top as f32);
    let four = [
        (pixels[top * w + left], (1.0 - u) * (1.0 - v)),
        (pixels[top * w + right], u * (1.0 - v)),
        (pixels[low * w + left], (1.0 - u) * v),
        (pixels[low * w + right], u * v),
    ];
    std::array::from_fn(|c| four.iter().map(|(p, part)| p[c] as f32 * part).sum())
}

/// Everything about the light in tables.
struct Colors {
    curves: [[f32; 256]; 3],
    /// For steps of brightness.
    gains: Vec<f32>,
    colorful: f32,
}

const STEPS: usize = 1024;

/// How bright each of the three colors is.
const BRIGHT: [f32; 3] = [0.299, 0.587, 0.114];

impl Colors {
    fn new(edit: &Edit) -> Self {
        let light = edit.light;
        let curve = |color| std::array::from_fn(|i| light.curve(color, i as f32 / 255.0));
        let gain = |i| light.gain(i as f32 / STEPS as f32) * 255.0;
        Self {
            curves: std::array::from_fn(curve),
            gains: (0..=STEPS).map(gain).collect(),
            colorful: light.colorful(),
        }
    }

    fn change(&self, line: &mut [u8]) {
        for pixel in line.as_chunks_mut::<3>().0 {
            let [r, g, b] = std::array::from_fn(|c| self.curves[c][pixel[c] as usize]);
            let bright = r * BRIGHT[0] + g * BRIGHT[1] + b * BRIGHT[2];
            let gain = self.gains[((bright * STEPS as f32 + 0.5) as usize).min(STEPS)];
            // Casting keeps it from 0 to 255.
            *pixel = [r, g, b]
                .map(|value| ((bright + (value - bright) * self.colorful) * gain + 0.5) as u8);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_core::{Flip, Light, WHOLE};
    use memories_testkit::photo::rgb_pixels;

    fn alone(count: usize, run: &(dyn Fn(usize) + Sync)) {
        (0..count).for_each(run);
    }

    fn picture(width: u32, height: u32) -> Image {
        Image {
            width,
            height,
            rgb: rgb_pixels(width, height, 7),
        }
    }

    #[test]
    fn turning_and_flipping_keep_every_pixel() {
        let image = picture(70, 130);
        let none = Edit::default();
        assert_eq!(apply(&image, &none, &alone), image);
        // The same as the EXIF orientation of that name.
        let cases = [
            (none.flipped(Flip::Sideways), 2),
            (none.turned(true).turned(true), 3),
            (none.flipped(Flip::Over), 4),
            (none.turned(true).flipped(Flip::Sideways), 5),
            (none.turned(true), 6),
            (none.turned(false).flipped(Flip::Sideways), 7),
            (none.turned(false), 8),
        ];
        for (edit, orientation) in cases {
            let expected = image.clone().oriented(orientation);
            assert_eq!(apply(&image, &edit, &alone), expected, "{orientation}");
        }
    }

    #[test]
    fn a_crop_is_a_part_of_what_was_there() {
        let image = picture(200, 100);
        let half = WHOLE / 2;
        let edit = Edit {
            crop: [half, 0, WHOLE, half],
            ..Default::default()
        };
        let cut = apply(&image, &edit, &alone);
        assert_eq!((cut.width, cut.height), (100, 50));
        let at = |image: &Image, x: usize, y: usize| {
            let at = (y * image.width as usize + x) * 3;
            image.rgb[at..at + 3].to_vec()
        };
        assert_eq!(at(&cut, 3, 5), at(&image, 103, 5));
        // Turning the result is the same as a crop of the turned photo.
        let turned = apply(&image, &edit.turned(true), &alone);
        assert_eq!(turned, cut.oriented(6));
        // All crops of all sizes, also where numbers are rounded.
        let image = picture(7, 5);
        for i in 0..2000u32 {
            let side = |n: u32| (n.wrapping_mul(2_654_435_761) >> 16) as u16;
            let (a, b, c, d) = (side(i), side(i + 9999), side(i * 7 + 1), side(i * 13 + 5));
            if a == b || c == d {
                continue;
            }
            let edit = Edit {
                crop: [a.min(b), c.min(d), a.max(b), c.max(d)],
                turns: (i % 4) as u8,
                mirrored: i % 3 == 0,
                angle: if i % 5 == 0 { i as i16 } else { 0 },
                ..Default::default()
            };
            let out = apply(&image, &edit, &alone);
            assert_eq!((out.width, out.height), edit.size((7, 5)));
        }
    }

    #[test]
    fn straightening_turns_around_the_middle() {
        // Dark above a line that falls to the right by 5 degrees, and light below.
        let (width, height) = (300, 200);
        let mut image = Image::new(width, height);
        let slope = 5f32.to_radians().tan();
        for (i, pixel) in image.rgb.chunks_mut(3).enumerate() {
            let (x, y) = (i as u32 % width, i as u32 / width);
            let line = 100.0 + (x as f32 - 150.0) * slope;
            pixel.fill(if y as f32 > line { 220 } else { 30 });
        }
        let edit = Edit {
            angle: -500,
            ..Default::default()
        };
        let edit = edit.fitted((width, height));
        let out = apply(&image, &edit, &alone);
        let middle = out.height / 2;
        for x in (0..out.width).step_by(20) {
            let at = |y: u32| out.rgb[((y * out.width + x) * 3) as usize];
            assert_eq!((at(middle - 3), at(middle + 3)), (30, 220), "{x}");
        }
        // Nothing but photo in the corners, and the same with several threads.
        assert!(out.rgb.iter().all(|value| (30..=220).contains(value)));
        let threads = |count: usize, run: &(dyn Fn(usize) + Sync)| {
            std::thread::scope(|scope| {
                (0..count).for_each(|i| {
                    scope.spawn(move || run(i));
                })
            });
        };
        assert_eq!(apply(&image, &edit, &threads), out);
    }

    #[test]
    fn bent_lines_become_straight_and_corners_bright() {
        use memories_core::Lens;
        // As a lens would show straight lines and an even wall: with the opposite numbers.
        let (width, height) = (900, 600);
        let mut wall = Image::new(width, height);
        for (i, pixel) in wall.rgb.chunks_mut(3).enumerate() {
            let y = i as u32 / width;
            pixel.fill(if (y as i32 - 120).abs() < 5 { 20 } else { 150 });
        }
        let with = |image: &Image, bend, corners| {
            let edit = Edit {
                lens: Lens {
                    bend,
                    corners,
                    ..Default::default()
                },
                ..Default::default()
            };
            apply(image, &edit, &alone)
        };
        let line = |image: &Image, x: u32| {
            let at = |y: u32| image.rgb[((y * width + x) * 3) as usize];
            (0..270).min_by_key(|y| at(*y)).unwrap() as i32
        };
        // The line hangs down in the middle, as it does with a wide lens.
        let bent = with(&wall, -40, 0);
        let sag = |image: &Image| line(image, 450) - line(image, 36);
        let (before, after) = (sag(&bent), sag(&with(&bent, 40, 0)));
        assert!(before.abs() >= 7, "{before}");
        assert!(after.abs() * 3 <= before.abs(), "{before} {after}");
        let dark = with(&wall, 0, -60);
        let corner = |image: &Image| image.rgb[((599 * width) * 3) as usize];
        let middle = |image: &Image| image.rgb[((300 * width + 450) * 3) as usize];
        assert_eq!((middle(&dark), middle(&with(&dark, 0, 100))), (150, 150));
        assert!(corner(&dark) < 130 && corner(&with(&dark, 0, 50)) > corner(&dark) + 15);
        // All of it is photo.
        assert!(with(&wall, 100, 0).rgb.iter().all(|v| *v >= 20));
        assert!(with(&wall, -100, 0).rgb.iter().all(|v| *v >= 20));
    }

    #[test]
    fn colors_change_as_they_are_called() {
        let image = picture(64, 64);
        let mean = |image: &Image| -> [f32; 3] {
            std::array::from_fn(|c| {
                let sum: u32 = image.rgb.iter().skip(c).step_by(3).map(|v| *v as u32).sum();
                sum as f32 / 4096.0
            })
        };
        let with = |light: Light| {
            let edit = Edit {
                light,
                ..Default::default()
            };
            mean(&apply(&image, &edit, &alone))
        };
        let none = Light::default();
        let before = mean(&image);
        let sum = |mean: [f32; 3]| mean.iter().sum::<f32>();
        #[rustfmt::skip]
        let changes = [
            sum(with(Light { brightness: 50, ..none })) > sum(before) + 30.0,
            sum(with(Light { brightness: -50, ..none })) < sum(before) - 30.0,
            sum(with(Light { shadows: 80, ..none })) > sum(before) + 5.0,
            sum(with(Light { highlights: -80, ..none })) < sum(before) - 5.0,
            with(Light { warmth: 60, ..none })[0] > before[0] + 3.0,
            with(Light { warmth: 60, ..none })[2] < before[2] - 3.0,
        ];
        assert_eq!(changes, [true; 6]);
        let gray = Edit {
            light: Light { gray: true, ..none },
            ..Default::default()
        };
        let gray = apply(&image, &gray, &alone);
        assert!(gray
            .rgb
            .as_chunks::<3>()
            .0
            .iter()
            .all(|[r, g, b]| r == g && g == b));
        // Black and white stay what they are.
        let ends = Image {
            width: 2,
            height: 1,
            rgb: vec![0, 0, 0, 255, 255, 255],
        };
        for light in [
            Light {
                contrast: 100,
                ..none
            },
            Light {
                brightness: 70,
                ..none
            },
            Light {
                saturation: 100,
                ..none
            },
        ] {
            let edit = Edit {
                light,
                ..Default::default()
            };
            assert_eq!(apply(&ends, &edit, &alone), ends);
        }
    }

    /// A lens that shows red a little larger than green, and blue a little smaller.
    #[test]
    fn colored_edges_go() {
        let (width, height) = (600u32, 400u32);
        let known = memories_core::KnownLens::new(
            [0.0; 3],
            [0.0; 3],
            [0.004, 0.0, 0.002, -0.003, 0.0, 0.0],
        );
        let lens = memories_core::Lens {
            known,
            ..Default::default()
        };
        let corner = (width as f32).hypot(height as f32) / 2.0;
        // Rings around the middle, which are sharp enough to show a difference.
        let light = |d: f32| 127.5 + 100.0 * (d / 7.0).sin();
        let mut image = Image::new(width, height);
        for (i, pixel) in image.rgb.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let x = (i as u32 % width) as f32 - width as f32 / 2.0 + 0.5;
            let y = (i as u32 / width) as f32 - height as f32 / 2.0 + 0.5;
            let far = x.hypot(y);
            // The place in the file is given, so what was there is nearer by the factor.
            let apart = lens.apart(far / corner);
            *pixel = std::array::from_fn(|c| light(far / apart[c]) as u8);
        }
        let colored = |image: &Image| {
            let pixels = image.rgb.as_chunks::<3>().0.iter();
            let apart = pixels.map(|p| p[0].abs_diff(p[1]).max(p[2].abs_diff(p[1])) as u64);
            apart.sum::<u64>() as f32 / (width * height) as f32
        };
        let edit = Edit {
            lens,
            ..Default::default()
        };
        let (before, after) = (colored(&image), colored(&apply(&image, &edit, &alone)));
        assert!(before > 8.0 && after < 1.5, "{before} {after}");
    }
}
