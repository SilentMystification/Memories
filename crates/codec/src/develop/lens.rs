//! What the camera corrects in its own pictures because of the lens: bent lines and
//! colored edges. Without it, a photo would jump when it takes the place of its
//! preview. Files also have a list for dark corners, but the previews of the cameras that
//! were looked at are not brighter there than the sensor data.

use super::sensor::Sensor;
use std::array::from_fn;

/// The first number of each list is how many follow.
const MAX_KNOTS: usize = 16;

/// Values from the middle of the photo to its corners.
#[derive(Clone, Debug, Default, PartialEq)]
struct Knots(Vec<f32>);

impl Knots {
    /// `at` is the distance from the middle, 1 in the corners.
    fn value(&self, at: f32) -> f32 {
        let Some(last) = self.0.len().checked_sub(1) else {
            return 0.0;
        };
        // The first knot is half a step away from the middle.
        let place = (at * last as f32 - 0.5).clamp(0.0, last as f32);
        let low = (place as usize).min(last.saturating_sub(1));
        let high = (low + 1).min(last);
        self.0[low] + (self.0[high] - self.0[low]) * (place - low as f32)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Lens {
    bend: Knots,
    red: Knots,
    blue: Knots,
}

impl Lens {
    pub fn read<'a>(find: impl Fn(u16) -> Option<&'a [i64]>) -> Self {
        let list = |switch: u16, tag: u16| {
            // 0, 255, 256 and 511 are different ways to say no.
            let on = find(switch).and_then(|v| v.first().copied());
            if !matches!(on, Some(1 | 16 | 17 | 257 | 272 | 273)) {
                return None;
            }
            let (&count, rest) = find(tag)?.split_first()?;
            let count = usize::try_from(count).ok()?;
            let usable = (2..=MAX_KNOTS * 2).contains(&count);
            let values = rest.get(..count).filter(|_| usable)?;
            Some(values.iter().map(|&v| v as f32).collect::<Vec<_>>())
        };
        let knots = |values: Option<Vec<f32>>| Knots(values.unwrap_or_default());
        let mut red = list(0x7034, 0x7035).unwrap_or_default();
        let blue = red.split_off(red.len() / 2);
        Self {
            bend: knots(list(0x7036, 0x7037)),
            red: Knots(red),
            blue: Knots(blue),
        }
    }

    /// How much further from the middle each color is found, as factors.
    fn scales(&self, at: f32) -> [f32; 3] {
        let bend = 1.0 + self.bend.value(at) / 16_384.0;
        let shift = |knots: &Knots| bend * (1.0 + knots.value(at) / 2_097_152.0);
        // Whatever a damaged file says, stay close to the photo.
        [shift(&self.red), bend, shift(&self.blue)].map(|scale| scale.clamp(0.5, 1.5))
    }
}

/// Where the lens has put each part of the photo, with the numbers looked up in a table.
pub(super) struct Field {
    /// The middle of the photo among all sensor pixels, and how far the corners are.
    middle: [f32; 2],
    corner: f32,
    /// By the distance in the corrected photo: how much further each color is on the
    /// sensor.
    scales: Vec<[f32; 3]>,
    /// By the distance on the sensor: how much further green is than red, and than blue,
    /// beyond 1.
    apart: Option<Vec<[f32; 2]>>,
}

const PARTS: usize = 1024;

impl Field {
    pub fn new(sensor: &Sensor) -> Self {
        let lens = &sensor.lens;
        let crop = sensor.crop;
        let half = [crop.width as f32 / 2.0, crop.height as f32 / 2.0];
        let corner = half[0].hypot(half[1]);
        // As in the camera, the photo is made as large as possible without empty edges.
        let side = half[0].min(half[1]) / corner;
        let edge = (0..=64).map(|i| side + (1.0 - side) * i as f32 / 64.0);
        let widest = edge.map(|at| lens.scales(at)[1]).fold(0.5, f32::max);
        let parts = || (0..=PARTS).map(|i| i as f32 / PARTS as f32);
        let scales = parts().map(|at| lens.scales(at).map(|scale| scale / widest));
        let apart = parts().map(|on_sensor| {
            let mut at = on_sensor;
            for _ in 0..4 {
                at = on_sensor * widest / lens.scales(at)[1];
            }
            let [red, green, blue] = lens.scales(at);
            [green / red - 1.0, green / blue - 1.0]
        });
        Self {
            middle: [crop.left as f32 + half[0], crop.top as f32 + half[1]],
            corner,
            scales: scales.collect(),
            apart: (!lens.red.0.is_empty()).then(|| apart.collect()),
        }
    }

    pub fn is_flat(&self) -> bool {
        let mut scales = self.scales.iter();
        self.apart.is_none() && scales.all(|scales| *scales == [1.0; 3])
    }

    /// Where the colors of a place are among all sensor pixels. The place is given from the middle, in pixels.
    pub fn place(&self, from_middle: [f32; 2]) -> [[f32; 2]; 3] {
        let distance = length(from_middle) / self.corner;
        let scales = look_up(&self.scales, distance);
        // Places are those of the middles of pixels.
        let place =
            |color: usize| from_fn(|i| self.middle[i] + from_middle[i] * scales[color] - 0.5);
        from_fn(place)
    }

    /// How far green is from red (0) or blue (1) of the same light at this place of the
    /// sensor.
    pub fn apart(&self, at: [f32; 2], color: usize) -> [f32; 2] {
        let Some(apart) = &self.apart else {
            return [0.0; 2];
        };
        let from_middle: [f32; 2] = from_fn(|i| at[i] + 0.5 - self.middle[i]);
        let distance = length(from_middle) / self.corner;
        let scale = look_up(apart, distance)[color];
        from_middle.map(|v| v * scale)
    }
}

/// Unlike `hypot`, not made for extreme numbers, but much faster.
fn length([x, y]: [f32; 2]) -> f32 {
    (x * x + y * y).sqrt()
}

fn look_up<const N: usize>(table: &[[f32; N]], at: f32) -> [f32; N] {
    let place = (at * PARTS as f32).clamp(0.0, PARTS as f32);
    let low = (place as usize).min(PARTS - 1);
    let part = place - low as f32;
    from_fn(|i| table[low][i] + (table[low + 1][i] - table[low][i]) * part)
}
