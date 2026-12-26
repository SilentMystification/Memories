use crate::{Face, Picture, SIDE};

/// Where the points of a face are in an upright picture of it. All models for faces that are
/// known here were trained with these places.
const PLACES: [[f32; 2]; 5] = [
    [38.2946, 51.6963],
    [73.5318, 51.5014],
    [56.0252, 71.7366],
    [41.5493, 92.3655],
    [70.7299, 92.2041],
];

/// Turns, scales and moves a face so that its eyes, nose and mouth are where models expect
/// them. Three bytes for each of [`SIDE`] by [`SIDE`] pixels. `None` if all its points are at
/// the same place.
pub fn upright(picture: Picture, face: &Face) -> Option<Vec<u8>> {
    let [a, b, x, y] = placing(&face.points)?;
    let mut out = Vec::with_capacity(SIDE * SIDE * 3);
    for row in 0..SIDE {
        for column in 0..SIDE {
            let (u, v) = (column as f32, row as f32);
            // A large face needs the mean of several pixels.
            let scale = (a * a + b * b).sqrt();
            let steps = (scale.ceil() as usize).clamp(1, 8);
            let mut sum = [0.0f32; 3];
            for i in 0..steps * steps {
                let inside = |i: usize| (i as f32 + 0.5) / steps as f32 - 0.5;
                let (u, v) = (u + inside(i % steps), v + inside(i / steps));
                let pixel = picture.between(a * u - b * v + x, b * u + a * v + y);
                (0..3).for_each(|i| sum[i] += pixel[i]);
            }
            let count = (steps * steps) as f32;
            out.extend(sum.map(|sum| (sum / count).round() as u8));
        }
    }
    Some(out)
}

/// The best way from the upright picture back to the photo, without mirroring: `a` and `b`
/// turn and scale, then `x` and `y` move.
fn placing(points: &[[f32; 2]; 5]) -> Option<[f32; 4]> {
    let mean = |all: &[[f32; 2]; 5]| {
        [0, 1].map(|axis| all.iter().map(|point| point[axis]).sum::<f32>() / all.len() as f32)
    };
    let (from, to) = (mean(&PLACES), mean(points));
    let (mut along, mut across, mut size) = (0.0, 0.0, 0.0);
    for (place, point) in PLACES.iter().zip(points) {
        let [u, v] = [place[0] - from[0], place[1] - from[1]];
        let [x, y] = [point[0] - to[0], point[1] - to[1]];
        along += u * x + v * y;
        across += u * y - v * x;
        size += u * u + v * v;
    }
    let (a, b) = (along / size, across / size);
    let scale = a * a + b * b;
    if !scale.is_finite() || scale < 1e-6 {
        return None;
    }
    let x = to[0] - a * from[0] + b * from[1];
    let y = to[1] - b * from[0] - a * from[1];
    Some([a, b, x, y])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(points: [[f32; 2]; 5]) -> Face {
        Face {
            rect: [0.0; 4],
            points,
            sure: 1.0,
        }
    }

    #[test]
    fn a_turned_and_larger_face_gets_upright() {
        // Twice as large, turned by a quarter, and somewhere else.
        let to = |[u, v]: [f32; 2]| [300.0 - 2.0 * v, 40.0 + 2.0 * u];
        let [a, b, x, y] = placing(&PLACES.map(to)).unwrap();
        assert!(a.abs() < 1e-3 && (b - 2.0).abs() < 1e-3, "{a} {b}");
        assert!((x - 300.0).abs() < 0.1 && (y - 40.0).abs() < 0.1);
        // The left eye is red in the photo.
        let mut pixels = vec![0; 320 * 280 * 3];
        let [ex, ey] = to(PLACES[0]);
        for dy in 0..9 {
            for dx in 0..9 {
                let at = (ey as usize + dy - 4) * 320 + ex as usize + dx - 4;
                pixels[at * 3] = 255;
            }
        }
        let picture = Picture::new(320, 280, &pixels).unwrap();
        let out = upright(picture, &face(PLACES.map(to))).unwrap();
        assert_eq!(out.len(), SIDE * SIDE * 3);
        assert!(out[(52 * SIDE + 38) * 3] > 200);
        assert_eq!(out[(52 * SIDE + 74) * 3], 0);
    }

    #[test]
    fn nonsense_is_no_face() {
        let pixels = [9; 12];
        let picture = Picture::new(2, 2, &pixels).unwrap();
        assert!(upright(picture, &face([[1.0; 2]; 5])).is_none());
        assert!(upright(picture, &face([[f32::NAN; 2]; 5])).is_none());
        // Far outside of the picture it is black.
        let far = PLACES.map(|[x, y]| [x + 1e6, y]);
        let out = upright(picture, &face(far)).unwrap();
        assert!(out.iter().all(|value| *value == 0));
    }
}
