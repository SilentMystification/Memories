//! Changes to a photo that are only stored, never written to its file: how it is turned, cut
//! out and lit. Everything that shows or exports the photo applies them.
//!
//! In this order: what the lens did to the upright photo is corrected, then it is mirrored, then turned by quarters. The result is the
//! frame. That is straightened around its middle, and the crop is cut out of what is seen
//! then. Colors come last.

/// Sides of the crop count from 0 to this.
pub const WHOLE: u16 = u16::MAX;
/// Largest angle for straightening, in hundredths of a degree.
pub const MOST_ANGLE: i16 = 4500;
/// Of the bytes that [`Edit::to_bytes`] writes. Thumbnails are known by these bytes, so photos
/// without anything newer keep the oldest form.
const VERSION: u8 = 1;
const BYTES: usize = 20;
/// The same, and then the numbers of [`KnownLens`].
const WITH_LENS: u8 = 2;
const MORE_BYTES: usize = BYTES + 12;
/// The same, and then those for colored edges.
const WITH_EDGES: u8 = 3;
const MOST_BYTES: usize = MORE_BYTES + 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Edit {
    /// Mirrored, so that left becomes right.
    pub mirrored: bool,
    /// Quarters clockwise, 0 to 3.
    pub turns: u8,
    /// Hundredths of a degree clockwise.
    pub angle: i16,
    /// Left, top, right and bottom, as parts of the frame.
    pub crop: [u16; 4],
    pub light: Light,
    pub lens: Lens,
    /// The picture is one that was merged from this photo and others with other exposures, and is
    /// kept in the folder of the library. All the rest is done to that one.
    pub merged: bool,
}

/// From -100 to 100 each, and 0 for no change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Light {
    pub brightness: i8,
    pub contrast: i8,
    pub highlights: i8,
    pub shadows: i8,
    pub warmth: i8,
    pub saturation: i8,
    /// Black and white.
    pub gray: bool,
}

/// What a lens did to a photo, and how much of it is taken back. From -100 to 100 each.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Lens {
    /// Lines that bend outwards become straight above 0, and those that bend inwards below.
    pub bend: i8,
    /// The corners become brighter above 0.
    pub corners: i8,
    pub known: KnownLens,
}

/// What a certain lens does, at the focal length and aperture of a photo. Nothing if all
/// numbers are 0. They are stored with the photo, so a newer table of lenses does not change
/// how it looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KnownLens {
    /// In the file, something is further from the middle by the factor
    /// `1 + bend[0] * d + bend[1] * d² + bend[2] * d³`, times [`KnownLens::BEND`].
    pub bend: [i16; 3],
    /// So much light arrives: `1 + corners[0] * d² + corners[1] * d⁴ + corners[2] * d⁶`, times
    /// [`KnownLens::CORNERS`].
    pub corners: [i16; 3],
    /// In the file, red is further from the middle than green by the factor
    /// `1 + edges[0] + edges[1] * d + edges[2] * d²`, times [`KnownLens::EDGES`]. Then the same
    /// for blue.
    pub edges: [i16; 6],
}

impl KnownLens {
    pub const BEND: f32 = 16_384.0;
    pub const CORNERS: f32 = 4096.0;
    pub const EDGES: f32 = 524_288.0;

    pub fn new(bend: [f32; 3], corners: [f32; 3], edges: [f32; 6]) -> Self {
        // Casting keeps it within what fits.
        Self {
            bend: bend.map(|v| (v * Self::BEND).round() as i16),
            corners: corners.map(|v| (v * Self::CORNERS).round() as i16),
            edges: edges.map(|v| (v * Self::EDGES).round() as i16),
        }
    }

    pub fn is_none(&self) -> bool {
        *self == Self::default()
    }

    pub fn bend(&self) -> [f32; 3] {
        self.bend.map(|v| v as f32 / Self::BEND)
    }

    pub fn corners(&self) -> [f32; 3] {
        self.corners.map(|v| v as f32 / Self::CORNERS)
    }

    pub fn edges(&self) -> [f32; 6] {
        self.edges.map(|v| v as f32 / Self::EDGES)
    }
}

/// Which way a photo is flipped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flip {
    /// Left and right change places.
    Sideways,
    /// Top and bottom change places.
    Over,
}

impl Default for Edit {
    fn default() -> Self {
        Self {
            mirrored: false,
            turns: 0,
            angle: 0,
            crop: [0, 0, WHOLE, WHOLE],
            light: Light::default(),
            lens: Lens::default(),
            merged: false,
        }
    }
}

impl Edit {
    /// Whether the photo is shown as it is in its file.
    pub fn is_none(&self) -> bool {
        *self == Self::default()
    }

    /// Whether only its colors are changed, if anything.
    pub fn keeps_shape(&self) -> bool {
        let light = Light::default();
        let merged = false;
        Self {
            light,
            merged,
            ..*self
        }
        .is_none()
    }

    /// As it is seen now, turned by a quarter.
    pub fn turned(mut self, clockwise: bool) -> Self {
        let [l, t, r, b] = self.crop;
        let not = |side: u16| WHOLE - side;
        self.crop = match clockwise {
            true => [not(b), l, not(t), r],
            false => [t, not(r), b, not(l)],
        };
        self.turns = (self.turns + if clockwise { 1 } else { 3 }) % 4;
        self
    }

    /// As it is seen now, flipped.
    pub fn flipped(mut self, flip: Flip) -> Self {
        let [l, t, r, b] = self.crop;
        let not = |side: u16| WHOLE - side;
        self.crop = match flip {
            Flip::Sideways => [not(r), t, not(l), b],
            Flip::Over => [l, not(b), r, not(t)],
        };
        let half = match flip {
            Flip::Sideways => 0,
            Flip::Over => 2,
        };
        // Mirroring comes before turning, so the turn goes the other way.
        self.turns = (4 - self.turns + half) % 4;
        self.mirrored = !self.mirrored;
        self.angle = -self.angle;
        self
    }

    /// Size of the frame, which the crop is a part of.
    pub fn frame<T>(&self, (width, height): (T, T)) -> (T, T) {
        match self.turns % 2 {
            0 => (width, height),
            _ => (height, width),
        }
    }

    /// Size of what is shown of a photo of this size.
    pub fn size(&self, whole: (u32, u32)) -> (u32, u32) {
        let frame = self.frame(whole);
        let [l, t, r, b] = self.crop;
        let side = |all: u32, from: u16, to: u16| {
            let part = to.saturating_sub(from) as u64;
            // Never nothing, unless the size of the photo is not known.
            let side = (all as u64 * part + WHOLE as u64 / 2) / WHOLE as u64;
            (side as u32).max(all.min(1))
        };
        (side(frame.0, l, r), side(frame.1, t, b))
    }

    /// From a place in what is shown to the place in the upright photo, both from 0 to 1:
    /// `x = m[0] * u + m[1] * v + m[2]`, and `y` from the other three. `whole` is the size of the
    /// photo, of which only the shape counts.
    pub fn to_photo(&self, whole: (f32, f32)) -> [f32; 6] {
        let (w, h) = self.frame(whole);
        let (w, h) = (w.max(1.0), h.max(1.0));
        let [l, t, r, b] = self.crop.map(|side| side as f32 / WHOLE as f32);
        let (sin, cos) = (self.angle as f32 / 100.0).to_radians().sin_cos();
        // From the middle of the frame, in pixels, turned back, and to parts of the frame.
        let place = |u: f32, v: f32| {
            let x = (l + u * (r - l) - 0.5) * w;
            let y = (t + v * (b - t) - 0.5) * h;
            let at = [(cos * x + sin * y) / w + 0.5, (cos * y - sin * x) / h + 0.5];
            let [x, y] = match self.turns % 4 {
                0 => at,
                1 => [at[1], 1.0 - at[0]],
                2 => [1.0 - at[0], 1.0 - at[1]],
                _ => [1.0 - at[1], at[0]],
            };
            [if self.mirrored { 1.0 - x } else { x }, y]
        };
        let (zero, right, down) = (place(0.0, 0.0), place(1.0, 0.0), place(0.0, 1.0));
        let row = |c: usize| [right[c] - zero[c], down[c] - zero[c], zero[c]];
        let ([a, b, c], [d, e, f]) = (row(0), row(1));
        [a, b, c, d, e, f]
    }

    /// Whether the crop has only what is in the photo, for a photo of this size.
    pub fn is_inside(&self, whole: (u32, u32)) -> bool {
        self.reaches(whole) <= 1.0
    }

    /// How far the crop goes from the middle of the frame, where 1 is up to the edge of the
    /// straightened photo.
    fn reaches(&self, whole: (u32, u32)) -> f32 {
        let (w, h) = self.frame(whole);
        let (w, h) = (w.max(1) as f32, h.max(1) as f32);
        let [l, t, r, b] = self.crop.map(|side| side as f32 / WHOLE as f32 - 0.5);
        let (sin, cos) = (self.angle as f32 / 100.0).to_radians().sin_cos();
        let corners = [(l, t), (r, t), (l, b), (r, b)];
        let most = corners.into_iter().map(|(x, y)| {
            let (x, y) = (x * w, y * h);
            let side = (cos * x + sin * y).abs() / w;
            side.max((cos * y - sin * x).abs() / h)
        });
        // Less than a tenth of a pixel is only how the numbers are stored.
        let slack = 0.1 / w.max(h);
        (most.fold(0.0, f32::max) - slack) * 2.0
    }

    /// The same with a crop that has no empty corners. It keeps its shape and its middle, if
    /// that is possible.
    pub fn fitted(mut self, whole: (u32, u32)) -> Self {
        if self.is_inside(whole) {
            return self;
        }
        let [l, t, r, b] = self.crop.map(|side| side as f32);
        let (middle, half) = (WHOLE as f32 / 2.0, [(r - l) / 2.0, (b - t) / 2.0]);
        let center = [(l + r) / 2.0, (t + b) / 2.0];
        let at = |toward: f32, scale: f32| {
            let c = center.map(|c| middle + (c - middle) * toward);
            let [x, y] = half.map(|half| half * scale);
            // Inwards, so that rounding never leaves the photo.
            let low = |v: f32| v.clamp(0.0, WHOLE as f32).ceil() as u16;
            let high = |v: f32| v.clamp(0.0, WHOLE as f32).floor() as u16;
            [low(c[0] - x), low(c[1] - y), high(c[0] + x), high(c[1] + y)]
        };
        // First smaller in its place, but not below half, and then towards the middle.
        for (toward, least) in [(1.0, 0.5), (0.5, 0.5), (0.0, 0.0)] {
            let (mut low, mut high) = (least, 1.0);
            self.crop = at(toward, low);
            if !self.is_inside(whole) {
                continue;
            }
            for _ in 0..16 {
                let scale = (low + high) / 2.0;
                self.crop = at(toward, scale);
                match self.is_inside(whole) {
                    true => low = scale,
                    false => high = scale,
                }
            }
            self.crop = at(toward, low);
            return self;
        }
        self
    }

    /// The largest crop of this shape around the middle: `ratio` is width by height as shown.
    pub fn with_shape(mut self, whole: (u32, u32), ratio: f32) -> Self {
        let (w, h) = self.frame(whole);
        let (w, h) = (w.max(1) as f32, h.max(1) as f32);
        let ratio = ratio.clamp(0.01, 100.0);
        let (sin, cos) = (self.angle as f32 / 100.0).to_radians().sin_cos();
        let (sin, cos) = (sin.abs(), cos.abs());
        let height = (w / (ratio * cos + sin)).min(h / (ratio * sin + cos));
        let half = |part: f32| (part.min(1.0) / 2.0 * WHOLE as f32).floor();
        let (x, y) = (half(height * ratio / w), half(height / h));
        let middle = WHOLE as f32 / 2.0;
        let low = |half: f32| (middle - half).max(0.0).ceil() as u16;
        let high = |half: f32| (middle + half).min(WHOLE as f32).floor() as u16;
        self.crop = [low(x), low(y), high(x), high(y)];
        if x * 2.0 >= WHOLE as f32 - 1.0 {
            (self.crop[0], self.crop[2]) = (0, WHOLE);
        }
        if y * 2.0 >= WHOLE as f32 - 1.0 {
            (self.crop[1], self.crop[3]) = (0, WHOLE);
        }
        self
    }

    /// Differs for each change, and is 0 for none. Thumbnails are known by it.
    pub fn key(&self) -> u64 {
        if self.is_none() {
            return 0;
        }
        // FNV-1a. It is stored, so it must stay the same.
        let bytes = self.to_bytes().into_iter();
        let hash = bytes.fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ byte as u64).wrapping_mul(0x0100_0000_01b3)
        });
        hash.max(1)
    }

    pub fn to_bytes(self) -> Vec<u8> {
        let light = self.light;
        let mut out = vec![0; BYTES];
        out[0] = VERSION;
        out[1] = self.turns
            | (self.mirrored as u8) << 2
            | (light.gray as u8) << 3
            | (self.merged as u8) << 4;
        out[2..4].copy_from_slice(&self.angle.to_le_bytes());
        for (i, side) in self.crop.into_iter().enumerate() {
            out[4 + 2 * i..][..2].copy_from_slice(&side.to_le_bytes());
        }
        let numbers = [
            light.brightness,
            light.contrast,
            light.highlights,
            light.shadows,
            light.warmth,
            light.saturation,
        ];
        for (to, number) in out[12..].iter_mut().zip(numbers) {
            *to = number as u8;
        }
        // Older versions wrote 0 here.
        out[18] = self.lens.bend as u8;
        out[19] = self.lens.corners as u8;
        let known = self.lens.known;
        if !known.is_none() {
            out[0] = WITH_LENS;
            let numbers = known.bend.into_iter().chain(known.corners);
            out.extend(numbers.flat_map(i16::to_le_bytes));
            if known.edges != [0; 6] {
                out[0] = WITH_EDGES;
                out.extend(known.edges.into_iter().flat_map(i16::to_le_bytes));
            }
        }
        out
    }

    /// `None` if this was not written by [`Edit::to_bytes`], or by a newer version.
    pub fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let length = match *bytes.first()? {
            VERSION => BYTES,
            WITH_LENS => MORE_BYTES,
            WITH_EDGES => MOST_BYTES,
            _ => return None,
        };
        if bytes.len() != length {
            return None;
        }
        let two = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
        let number = |at: usize| (bytes[12 + at] as i8).clamp(-100, 100);
        let crop = [two(4), two(6), two(8), two(10)];
        let angle = two(2) as i16;
        let valid =
            crop[0] < crop[2] && crop[1] < crop[3] && (-MOST_ANGLE..=MOST_ANGLE).contains(&angle);
        valid.then_some(Self {
            turns: bytes[1] & 3,
            mirrored: bytes[1] & 4 != 0,
            merged: bytes[1] & 16 != 0,
            angle,
            crop,
            light: Light {
                brightness: number(0),
                contrast: number(1),
                highlights: number(2),
                shadows: number(3),
                warmth: number(4),
                saturation: number(5),
                gray: bytes[1] & 8 != 0,
            },
            lens: Lens {
                bend: number(6),
                corners: number(7),
                known: match bytes[0] {
                    WITH_LENS | WITH_EDGES => KnownLens {
                        bend: [20, 22, 24].map(|at| two(at) as i16),
                        corners: [26, 28, 30].map(|at| two(at) as i16),
                        edges: match bytes[0] {
                            WITH_EDGES => std::array::from_fn(|i| two(32 + 2 * i) as i16),
                            _ => [0; 6],
                        },
                    },
                    _ => KnownLens::default(),
                },
            },
        })
    }
}

impl Lens {
    pub fn is_none(&self) -> bool {
        *self == Self::default()
    }

    /// How far from the middle something is in the file, before the photo is fitted into its
    /// frame. The corners are at 1. The slider comes on top of what is known about the lens.
    fn bent(&self, distance: f32) -> f32 {
        const MOST: f32 = 0.18;
        let strength = -(self.bend as f32) / 100.0 * MOST;
        let distance = distance * (1.0 + strength * distance * distance);
        let [a, b, c] = self.known.bend();
        distance * (1.0 + distance * (a + distance * (b + distance * c)))
    }

    /// By how much the corrected photo is enlarged, so that it is as large as possible without
    /// empty edges. `shape` is width by height.
    pub fn zoom(&self, shape: f32) -> f32 {
        // The middle of a long side is the nearest edge, and a corner is the farthest one.
        let short = shape.min(1.0 / shape);
        let nearest = short / (1.0 + short * short).sqrt();
        let edges = (0..=16).map(|i| nearest + (1.0 - nearest) * i as f32 / 16.0);
        let mut zoom = 1.0;
        for _ in 0..8 {
            let farthest = edges.clone().map(|at| self.bent(at / zoom) / at);
            zoom *= farthest.fold(0.5, f32::max).min(2.0);
        }
        zoom
    }

    /// For a place in the corrected photo, at this distance from the middle, how much further
    /// from it the place in the file is, as a factor. `zoom` is from [`Lens::zoom`]. The shader
    /// of the editor has the same formulas.
    pub fn scale(&self, zoom: f32, distance: f32) -> f32 {
        let distance = distance.max(1e-4);
        (self.bent(distance / zoom) / distance).clamp(0.3, 3.0)
    }

    /// How much further from the middle red, green and blue are than they should be, at a
    /// distance from the middle in the file. The shader of the editor has the same.
    pub fn apart(&self, distance: f32) -> [f32; 3] {
        let [a, b, c, d, e, f] = self.known.edges();
        [
            1.0 + a + distance * (b + distance * c),
            1.0,
            1.0 + d + distance * (e + distance * f),
        ]
    }

    /// How much brighter a pixel gets at a distance from the middle in the file, as a factor
    /// for the numbers in the file.
    pub fn gain(&self, distance: f32) -> f32 {
        let part = self.corners as f32 / 100.0;
        let strength = if part > 0.0 { 2.0 } else { 0.8 };
        let square = distance * distance;
        let [a, b, c] = self.known.corners();
        let left = 1.0 + square * (a + square * (b + square * c));
        // Lenses lose light, and the numbers in files are not light but about its root. More
        // than a few steps would only show noise.
        ((1.0 + part * strength * square) / left.max(0.1)).powf(1.0 / 2.2)
    }
}

impl Light {
    pub fn is_none(&self) -> bool {
        *self == Self::default()
    }

    /// How one of the three colors becomes another by warmth, brightness and contrast. The
    /// shader of the editor has the same formulas.
    pub fn curve(&self, color: usize, value: f32) -> f32 {
        let part = |number: i8| number as f32 / 100.0;
        let warmth = part(self.warmth) * 0.18;
        let gain = 1.0 + [warmth, 0.0, -warmth][color];
        let value = (value * gain).clamp(0.0, 1.0);
        let value = value.powf((-part(self.brightness)).exp2());
        let contrast = part(self.contrast);
        match contrast > 0.0 {
            true => value + contrast * (value * value * (3.0 - 2.0 * value) - value),
            false => 0.5 + (value - 0.5) * (1.0 + 0.6 * contrast),
        }
    }

    /// By how much a pixel of this brightness gets lighter, from its shadows and highlights.
    pub fn gain(&self, bright: f32) -> f32 {
        let part = |number: i8| number as f32 / 100.0;
        let shadows = part(self.shadows);
        let strength = if shadows > 0.0 { 1.5 } else { 0.9 };
        let (dark, light) = ((1.0 - bright).powi(4), bright.powi(4));
        1.0 + shadows * strength * dark + part(self.highlights) * 0.2 * light
    }

    /// How much of the difference between the colors stays.
    pub fn colorful(&self) -> f32 {
        if self.gray {
            0.0
        } else {
            1.0 + self.saturation as f32 / 100.0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (u32, u32) = (6000, 4000);

    fn some() -> Vec<Edit> {
        let mut out = Vec::new();
        for i in 0..64u16 {
            let edit = Edit {
                mirrored: i & 1 > 0,
                turns: (i >> 1 & 3) as u8,
                angle: (i as i16 * 137) % 900 - 450,
                crop: [9000 + i * 100, 12_000, 50_000 - i * 200, 40_000 + i * 90],
                light: Light {
                    warmth: i as i8,
                    ..Default::default()
                },
                lens: Lens {
                    bend: i as i8 - 30,
                    corners: 2 * i as i8 - 60,
                    known: KnownLens {
                        bend: [i as i16 % 3 * 500, -300, 40],
                        corners: [-(i as i16) % 2 * 900, 0, 0],
                        edges: [i as i16 / 32 * 70, 0, 3, 0, -9 * (i as i16 / 32), 0],
                    },
                },
                merged: i % 5 == 0,
            };
            out.push(edit);
        }
        out
    }

    /// The place in the photo that is shown at a place, of a photo of 6000 x 4000.
    fn seen(edit: &Edit, u: f32, v: f32) -> [f32; 2] {
        let m = edit.to_photo((6000.0, 4000.0));
        [m[0] * u + m[1] * v + m[2], m[3] * u + m[4] * v + m[5]]
    }

    #[test]
    fn a_corrected_lens_leaves_no_empty_edges() {
        for bend in [-100, -40, 0, 1, 60, 100] {
            for known in [[0; 3], [900, -2000, 500], [-600, 1500, 0]] {
                let known = KnownLens {
                    bend: known,
                    corners: [0; 3],
                    edges: [0; 6],
                };
                let lens = Lens {
                    bend,
                    corners: 0,
                    known,
                };
                for (w, h) in [(3.0, 2.0), (2.0, 3.0), (1.0, 1.0), (16.0, 5.0)] as [(f32, f32); 4] {
                    let corner = w.hypot(h);
                    let zoom = lens.zoom(w / h);
                    let mut touching = false;
                    for i in 0..=100 {
                        let along = i as f32 / 100.0;
                        for (x, y) in [(w * along, h), (w, h * along)] {
                            let scale = lens.scale(zoom, x.hypot(y) / corner);
                            assert!(scale < 1.0005, "{bend} {w} {h}: {scale}");
                            touching |= scale > 0.999;
                        }
                    }
                    assert!(touching, "it is as large as possible");
                }
            }
            let lens = Lens {
                bend,
                ..Default::default()
            };
            // What bent outwards gets further from the middle, the more the further it is.
            let by = |distance| lens.scale(1.0, distance) - 1.0;
            assert_eq!(by(1.0) < 0.0, bend > 0, "{bend}");
        }
        let lens = |corners| Lens {
            corners,
            ..Default::default()
        };
        // Half of the light is missing in the corners.
        let known = KnownLens::new([0.0; 3], [-0.5, 0.0, 0.0], [0.0; 6]);
        let dark = Lens {
            known,
            ..Default::default()
        };
        assert!((dark.gain(1.0) - 2f32.powf(1.0 / 2.2)).abs() < 0.01);
        assert_eq!(lens(80).gain(0.0), 1.0);
        assert!(lens(80).gain(1.0) > lens(80).gain(0.5) && lens(80).gain(0.5) > 1.0);
        assert!((0.3..1.0).contains(&lens(-100).gain(1.0)));
    }

    #[test]
    fn turning_and_flipping_change_what_is_seen_now() {
        for edit in some() {
            for (u, v) in [(0.1, 0.2), (0.9, 0.4), (0.5, 0.5)] {
                let near = |changed: Edit, from: (f32, f32)| {
                    let (a, b) = (seen(&changed, u, v), seen(&edit, from.0, from.1));
                    let far = (a[0] - b[0]).abs().max((a[1] - b[1]).abs());
                    assert!(far < 1e-4, "{edit:?} {a:?} {b:?}");
                };
                // What is at the top right after a turn was at the top left before.
                near(edit.turned(true), (v, 1.0 - u));
                near(edit.turned(false), (1.0 - v, u));
                near(edit.flipped(Flip::Sideways), (1.0 - u, v));
                near(edit.flipped(Flip::Over), (u, 1.0 - v));
            }
            let four = (0..4).fold(edit, |edit, _| edit.turned(true));
            assert_eq!(four, edit);
            assert_eq!(edit.turned(true).turned(false), edit);
            for flip in [Flip::Sideways, Flip::Over] {
                assert_eq!(edit.flipped(flip).flipped(flip), edit);
            }
            let both = edit.flipped(Flip::Sideways).flipped(Flip::Over);
            assert_eq!(both, edit.turned(true).turned(true));
            let (w, h) = edit.size(SIZE);
            assert_eq!(edit.turned(true).size(SIZE), (h, w));
        }
    }

    #[test]
    fn a_crop_never_has_empty_corners() {
        for edit in some() {
            let fitted = edit.fitted(SIZE);
            assert!(fitted.is_inside(SIZE), "{fitted:?}");
            if edit.is_inside(SIZE) {
                assert_eq!(fitted, edit);
            }
            for ratio in [1.0, 1.5, 0.5, 16.0 / 9.0] {
                let shaped = edit.with_shape(SIZE, ratio);
                assert!(shaped.is_inside(SIZE), "{shaped:?}");
                let (w, h) = shaped.size(SIZE);
                assert!((w as f32 / h as f32 / ratio - 1.0).abs() < 0.002);
                for (u, v) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
                    let at = seen(&shaped, u, v);
                    assert!(at.iter().all(|x| (-1e-3..1.001).contains(x)), "{at:?}");
                }
            }
        }
        // Up to the edge of the photo, so that nothing is lost.
        let straight = Edit::default().with_shape(SIZE, 1.5);
        assert!(straight.is_none());
        let square = Edit::default().with_shape(SIZE, 1.0);
        assert_eq!(square.size(SIZE), (4000, 4000));
        // Straightened by little, most of it stays.
        let edit = Edit {
            angle: 100,
            ..Default::default()
        };
        assert!(!edit.is_inside(SIZE));
        let (w, h) = edit.fitted(SIZE).size(SIZE);
        assert!(w > 5800 && h > 3860, "{w} x {h}");
        assert!((w as f32 / h as f32 - 1.5).abs() < 0.01);
    }

    #[test]
    fn it_is_stored_and_read_again() {
        for edit in some() {
            assert_eq!(Edit::from_bytes(&edit.to_bytes()), Some(edit));
        }
        let keys: std::collections::HashSet<u64> = some().iter().map(Edit::key).collect();
        assert_eq!(keys.len(), 64);
        assert_eq!(Edit::default().key(), 0);
        // It is stored with each thumbnail.
        assert_eq!(some()[5].key(), some()[5].key());
        let good = some()[3].to_bytes();
        assert_eq!(Edit::from_bytes(&good[1..]), None);
        for (at, byte) in [(0, 9), (3, 0x7F), (9, 0)] {
            let mut bad = good.clone();
            bad[at] = byte;
            assert_eq!(Edit::from_bytes(&bad), None);
        }
    }

    #[test]
    fn colors_change_smoothly_and_never_turn_around() {
        let all = [-100, -50, 0, 50, 100];
        for number in all {
            let lights = [
                Light {
                    brightness: number,
                    ..Default::default()
                },
                Light {
                    contrast: number,
                    ..Default::default()
                },
                Light {
                    warmth: number,
                    ..Default::default()
                },
                Light {
                    shadows: number,
                    highlights: -number,
                    ..Default::default()
                },
            ];
            for light in lights {
                for color in 0..3 {
                    let mut last = -1.0;
                    for i in 0..=255 {
                        let value = light.curve(color, i as f32 / 255.0);
                        let value = value * light.gain(value);
                        assert!(value >= last - 1e-5, "{light:?}");
                        assert!((0.0..=1.3).contains(&value));
                        if light.is_none() {
                            assert!((value - i as f32 / 255.0).abs() < 1e-6);
                        }
                        last = value;
                    }
                }
            }
        }
    }
}
