use crate::{About, Cards, Error, Face, Finder, Net, Picture};

/// The model sees a picture of this size. Its steps must be parts of it.
const INPUT: usize = 640;
const STEPS: [usize; 3] = [8, 16, 32];
/// Less certain ones are often no faces.
const SURE: f32 = 0.7;
/// Two that share more than this part are the same face.
const SHARED: f32 = 0.3;

/// Finds faces from about 10 to 300 pixels, in a picture of at most 640. By Wei Wu, Hanyang
/// Peng and Shiqi Yu.
pub struct YuNet {
    net: Net,
}

impl YuNet {
    /// The one that is part of the program.
    pub fn new(cards: &Cards) -> Result<Self, Error> {
        let model = include_bytes!("../models/yunet.onnx");
        // For each step: whether it is a face, whether there is anything, its place, its
        // points.
        let names = STEPS
            .iter()
            .flat_map(|step| ["cls", "obj", "bbox", "kps"].map(|what| format!("{what}_{step}")));
        let names: Vec<String> = names.collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let net = Net::new("looking for faces", model.to_vec(), &names, cards)?;
        Ok(Self { net })
    }

    /// How many graphics cards help.
    pub fn helpers(&self) -> usize {
        self.net.team.trusted()
    }
}

impl Finder for YuNet {
    fn about(&self) -> About {
        About {
            id: "yunet-2023mar",
            name: "YuNet",
            license: "MIT",
            source: "https://github.com/opencv/opencv_zoo",
        }
    }

    fn find(&self, picture: Picture) -> Result<Vec<Face>, Error> {
        let longest = picture.width.max(picture.height) as f32;
        // Small pictures are not enlarged. The rest stays black.
        let scale = (longest / INPUT as f32).max(1.0);
        let (w, h) = (picture.width as f32 / scale, picture.height as f32 / scale);
        let steps = (scale.ceil() as usize).min(8);
        let mut values = vec![0.0; 3 * INPUT * INPUT];
        for y in 0..(h.ceil() as usize).min(INPUT) {
            for x in 0..(w.ceil() as usize).min(INPUT) {
                let mut sum = [0.0; 3];
                for i in 0..steps * steps {
                    let inside = |i: usize| (i as f32 + 0.5) / steps as f32;
                    let u = (x as f32 + inside(i % steps)) * scale;
                    let v = (y as f32 + inside(i / steps)) * scale;
                    let pixel = picture.at(u as usize, v as usize);
                    (0..3).for_each(|i| sum[i] += pixel[i]);
                }
                // Blue comes first.
                for (layer, sum) in [sum[2], sum[1], sum[0]].into_iter().enumerate() {
                    values[(layer * INPUT + y) * INPUT + x] = sum / (steps * steps) as f32;
                }
            }
        }
        let found = self.net.run(INPUT, &values)?;
        let mut faces = Vec::new();
        for (step, parts) in STEPS.iter().zip(found.as_chunks::<4>().0) {
            decode(*step, parts, scale, &mut faces)?;
        }
        Ok(distinct(faces))
    }
}

/// Faces around each place of a grid.
fn decode(step: usize, parts: &[Vec<f32>], scale: f32, faces: &mut Vec<Face>) -> Result<(), Error> {
    let columns = INPUT / step;
    let count = columns * columns;
    let sizes = [1, 1, 4, 10];
    let fits = |(part, size): (&Vec<f32>, usize)| part.len() == count * size;
    if !parts.iter().zip(sizes).all(fits) {
        return Err(Error("the model gave another number of results".into()));
    }
    let size = step as f32 * scale;
    for i in 0..count {
        let sure = parts[0][i].clamp(0.0, 1.0) * parts[1][i].clamp(0.0, 1.0);
        let sure = sure.sqrt();
        if !sure.is_finite() || sure < SURE {
            continue;
        }
        let at = [(i % columns) as f32, (i / columns) as f32];
        let place = &parts[2][i * 4..][..4];
        let center = [0, 1].map(|axis| (at[axis] + place[axis]) * size);
        let [w, h] = [place[2], place[3]].map(|side| side.exp() * size);
        let points = &parts[3][i * 10..][..10];
        let face = Face {
            rect: [center[0] - w / 2.0, center[1] - h / 2.0, w, h],
            points: std::array::from_fn(|n| {
                [0, 1].map(|axis| (points[n * 2 + axis] + at[axis]) * size)
            }),
            sure,
        };
        if face.rect.iter().all(|value| value.is_finite()) {
            faces.push(face);
        }
    }
    Ok(())
}

/// Each face once, the most certain first.
fn distinct(mut faces: Vec<Face>) -> Vec<Face> {
    faces.sort_by(|a, b| b.sure.total_cmp(&a.sure));
    let mut out: Vec<Face> = Vec::new();
    for face in faces {
        if out
            .iter()
            .all(|other| shared(&face.rect, &other.rect) <= SHARED)
        {
            out.push(face);
        }
    }
    out
}

/// The part of both areas together that is in both.
fn shared(a: &[f32; 4], b: &[f32; 4]) -> f32 {
    let side = |axis: usize| {
        let end = (a[axis] + a[axis + 2]).min(b[axis] + b[axis + 2]);
        (end - a[axis].max(b[axis])).max(0.0)
    };
    let both = side(0) * side(1);
    both / (a[2] * a[3] + b[2] * b[3] - both).max(1e-6)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_face_that_is_found_twice_counts_once() {
        let face = |x: f32, sure| Face {
            rect: [x, 0.0, 10.0, 10.0],
            points: [[0.0; 2]; 5],
            sure,
        };
        let found = distinct(vec![face(0.0, 0.8), face(1.0, 0.9), face(30.0, 0.7)]);
        assert_eq!(found, [face(1.0, 0.9), face(30.0, 0.7)]);
    }

    #[test]
    fn places_of_the_grid_become_pixels() {
        let count = (INPUT / 32) * (INPUT / 32);
        let mut parts = [1, 1, 4, 10].map(|size| vec![0.0; count * size]).to_vec();
        // The second row and third column.
        let i = INPUT / 32 + 2;
        (parts[0][i], parts[1][i]) = (1.0, 0.81);
        parts[2][i * 4] = 0.5;
        parts[3][i * 10 + 9] = 1.0;
        let mut faces = Vec::new();
        decode(32, &parts, 2.0, &mut faces).unwrap();
        assert_eq!(faces.len(), 1);
        assert_eq!(faces[0].rect, [128.0, 32.0, 64.0, 64.0]);
        assert_eq!(faces[0].points[4], [128.0, 128.0]);
        assert!((faces[0].sure - 0.9).abs() < 1e-6);
        parts[3].pop();
        assert!(decode(32, &parts, 2.0, &mut faces).is_err());
    }
}
