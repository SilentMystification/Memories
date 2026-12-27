//! The two models of PaddleOCR, and what goes into them.

use crate::lines::{self, side};
use crate::{failed, Cards, Corners, Error, Line, Picture, Reader, MODEL};
use memories_nets::Team;
use rten_tensor::prelude::*;
use std::path::Path;
use std::sync::Arc;

/// Text is looked for in this size, along the longest side. Letters of a 65th of that are found
/// for certain, smaller ones often.
const LONGEST: usize = 960;
/// Height of the picture of one line that is read.
const HEIGHT: usize = 48;
/// Longest line, as many times its height. The rest is not read.
const WIDEST: f32 = 40.0;
/// Whoever is less sure has seen leaves or a fence.
const SURE: f32 = 0.6;
/// Below this, a line may be upside down.
const DOUBT: f32 = 0.85;

/// The parts of the file that is downloaded. See `tools/make_text_model.py`.
pub struct Parts<'a> {
    pub find: &'a [u8],
    pub read: &'a [u8],
    pub letters: &'a str,
}

impl<'a> Parts<'a> {
    pub fn of(file: &'a [u8]) -> Option<Self> {
        let rest = file.strip_prefix(b"READ1")?;
        let (lengths, rest) = rest.split_at_checked(12)?;
        let length = |i: usize| {
            let four = lengths[4 * i..][..4].try_into().unwrap_or_default();
            u32::from_le_bytes(four) as usize
        };
        let (find, rest) = rest.split_at_checked(length(0))?;
        let (read, rest) = rest.split_at_checked(length(1))?;
        let letters = std::str::from_utf8(rest).ok()?;
        (rest.len() == length(2)).then_some(Self {
            find,
            read,
            letters,
        })
    }
}

struct Net {
    model: rten::Model,
    input: rten::NodeId,
    output: rten::NodeId,
    /// Several photos are read at a time instead.
    pool: Arc<rten::ThreadPool>,
}

impl Net {
    fn new(bytes: &[u8]) -> Result<Self, Error> {
        let model = rten::Model::load(bytes.to_vec());
        let model = model.map_err(|e| failed("the model cannot be read", e))?;
        let (&[input], &[output]) = (model.input_ids(), model.output_ids()) else {
            return Err(Error("this is not a model for text".into()));
        };
        let pool = Arc::new(rten::ThreadPool::with_num_threads(1));
        Ok(Self {
            model,
            input,
            output,
            pool,
        })
    }

    /// Returns the numbers and their shape.
    fn run(&self, [h, w]: [usize; 2], values: &[f32]) -> Result<(Vec<f32>, Vec<usize>), Error> {
        let input = rten_tensor::NdTensorView::from_data([1, 3, h, w], values);
        let options = rten::RunOptions::default().with_thread_pool(Some(self.pool.clone()));
        let inputs = vec![(self.input, input.into())];
        let found = self.model.run(inputs, &[self.output], Some(options));
        let mut found = found.map_err(|e| failed("the model stopped", e))?;
        let value: Result<rten_tensor::Tensor<f32>, _> = found.remove(0).try_into();
        let value = value.map_err(|e| failed("unexpected result", e))?;
        Ok((value.to_vec(), value.shape().to_vec()))
    }
}

pub struct Paddle {
    find: Net,
    /// Graphics cards for the first step, which is the longer one.
    team: Team,
    read: Net,
    letters: Vec<String>,
}

impl Paddle {
    pub fn open(path: &Path, cards: &Cards) -> Result<Self, Error> {
        let file = std::fs::read(path).map_err(|e| failed("the model cannot be read", e))?;
        Self::new(&file, cards)
    }

    pub fn new(file: &[u8], cards: &Cards) -> Result<Self, Error> {
        let parts = Parts::of(file).ok_or(Error("this is not a model for text".into()))?;
        let mut letters: Vec<String> = parts.letters.split('\n').map(str::to_owned).collect();
        letters.push(" ".into());
        Ok(Self {
            find: Net::new(parts.find)?,
            team: Team::new(cards, "looking for text", parts.find, &[]),
            read: Net::new(parts.read)?,
            letters,
        })
    }

    /// How many graphics cards help.
    pub fn helpers(&self) -> usize {
        self.team.trusted()
    }

    /// Where lines are, in pixels of the picture.
    pub fn places(&self, picture: Picture) -> Result<Vec<Corners>, Error> {
        let ([width, height], values) = for_finding(picture);
        let alone = || Ok(vec![self.find.run([height, width], &values)?.0]);
        let maps = self.team.run([3, height, width], &values, alone)?;
        let map = maps.first().map_or(&[][..], |map| map);
        if map.len() != width * height {
            return Err(Error("the model gave a map of another size".into()));
        }
        let found = lines::find(map, width, height).into_iter();
        let scale = [
            picture.width as f32 / width as f32,
            picture.height as f32 / height as f32,
        ];
        let whole = [picture.width as f32, picture.height as f32];
        let back = |corner: [f32; 2]| [0, 1].map(|c| (corner[c] * scale[c]).clamp(0.0, whole[c]));
        Ok(found.map(|corners| corners.map(back)).collect())
    }

    /// What a line says, and how sure that is.
    fn line(&self, picture: Picture, corners: Corners) -> Result<(String, f32), Error> {
        let (width, values) = for_reading(picture, corners);
        let (numbers, shape) = self.read.run([HEIGHT, width], &values)?;
        let &[_, _, count] = &shape[..] else {
            return Err(Error("the model gave something else than letters".into()));
        };
        if count != self.letters.len() + 1 {
            return Err(Error("the letters do not belong to the model".into()));
        }
        let (mut text, mut sum, mut letters) = (String::new(), 0.0, 0);
        let mut last = 0;
        for step in numbers.chunks_exact(count) {
            let best = (0..count).max_by(|a, b| step[*a].total_cmp(&step[*b]));
            let best = best.unwrap_or(0);
            // 0 is nothing, and the same one twice is one letter.
            if best > 0 && best != last {
                text += &self.letters[best - 1];
                sum += step[best];
                letters += 1;
            }
            last = best;
        }
        Ok((text, sum / letters.max(1) as f32))
    }
}

impl Reader for Paddle {
    fn id(&self) -> &'static str {
        MODEL.id
    }

    fn read(&self, picture: Picture) -> Result<Vec<Line>, Error> {
        let mut out = Vec::new();
        for corners in self.places(picture)? {
            if side(corners, 0).min(side(corners, 1)) < 4.0 {
                continue;
            }
            let (mut text, mut sure) = self.line(picture, corners)?;
            let mut corners = corners;
            if sure < DOUBT {
                let turned = std::array::from_fn(|i| corners[(i + 2) % 4]);
                let other = self.line(picture, turned)?;
                if other.1 > sure + 0.05 {
                    ((text, sure), corners) = (other, turned);
                }
            }
            let text = text.trim();
            if sure >= SURE && text.chars().any(char::is_alphanumeric) {
                out.push(Line {
                    corners,
                    text: text.into(),
                    sure,
                });
            }
        }
        Ok(out)
    }
}

/// As the models had it when they learned: from -1 to 1, blue first.
fn value(pixel: [f32; 3], layer: usize) -> f32 {
    pixel[2 - layer] / 127.5 - 1.0
}

/// The whole picture, not larger than [`LONGEST`], as width and height, and its values.
fn for_finding(picture: Picture) -> ([usize; 2], Vec<f32>) {
    let (w, h) = (picture.width, picture.height);
    let scale = (LONGEST as f32 / w.max(h) as f32).min(1.0);
    let step = |side: usize| ((side as f32 * scale / 32.0).round() as usize).max(1) * 32;
    let (width, height) = (step(w), step(h));
    let mut out = vec![0.0; 3 * width * height];
    let (sx, sy) = (w as f32 / width as f32, h as f32 / height as f32);
    // Several samples for each pixel, or thin letters would get lost.
    let many = |scale: f32| (scale.ceil() as usize).clamp(1, 4);
    let (nx, ny) = (many(sx), many(sy));
    for y in 0..height {
        for x in 0..width {
            let mut sum = [0.0; 3];
            for i in 0..nx * ny {
                let u = (x as f32 + ((i % nx) as f32 + 0.5) / nx as f32) * sx;
                let v = (y as f32 + ((i / nx) as f32 + 0.5) / ny as f32) * sy;
                let pixel = picture.between(u, v);
                (0..3).for_each(|c| sum[c] += pixel[c] / (nx * ny) as f32);
            }
            for layer in 0..3 {
                out[(layer * height + y) * width + x] = value(sum, layer);
            }
        }
    }
    ([width, height], out)
}

/// One line, straight and [`HEIGHT`] high, as its width and its values.
fn for_reading(picture: Picture, corners: Corners) -> (usize, Vec<f32>) {
    let (along, across) = (side(corners, 0).max(1.0), side(corners, 1).max(1.0));
    let shape = (along / across).clamp(0.5, WIDEST);
    let used = (HEIGHT as f32 * shape).ceil() as usize;
    // Short ones have nothing behind them, as when the model learned.
    let width = used.max(160);
    let mut out = vec![0.0; 3 * HEIGHT * width];
    let part = (WIDEST * across / along).min(1.0);
    let [a, b, c, d] = corners;
    let small = across / HEIGHT as f32;
    let many = (small.ceil() as usize).clamp(1, 4);
    for y in 0..HEIGHT {
        for x in 0..used {
            let mut sum = [0.0; 3];
            for i in 0..many * many {
                let sub = |i: usize| (i as f32 + 0.5) / many as f32;
                let u = (x as f32 + sub(i % many)) / used as f32 * part;
                let v = (y as f32 + sub(i / many)) / HEIGHT as f32;
                let place = |i: usize| {
                    let above = a[i] + (b[i] - a[i]) * u;
                    let below = d[i] + (c[i] - d[i]) * u;
                    above + (below - above) * v
                };
                let pixel = picture.between(place(0), place(1));
                (0..3).for_each(|c| sum[c] += pixel[c] / (many * many) as f32);
            }
            for layer in 0..3 {
                out[(layer * HEIGHT + y) * width + x] = value(sum, layer);
            }
        }
    }
    (width, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damaged_files_are_refused() {
        let mut good = b"READ1".to_vec();
        for length in [2u32, 1, 3] {
            good.extend(length.to_le_bytes());
        }
        good.extend(b"abcx\ny");
        let parts = Parts::of(&good).unwrap();
        assert_eq!(
            (parts.find, parts.read, parts.letters),
            (&b"ab"[..], &b"c"[..], "x\ny")
        );
        for end in 0..good.len() {
            assert!(Parts::of(&good[..end]).is_none(), "{end}");
        }
        assert!(
            Paddle::new(&good, &Cards::default()).is_err(),
            "no models in it"
        );
        good[5..9].fill(255);
        assert!(Parts::of(&good).is_none());
    }

    #[test]
    fn a_column_is_laid_down_and_a_small_picture_stays_small() {
        // Red at the top, blue at the bottom.
        let pixels: Vec<u8> = (0..20 * 100)
            .flat_map(|i| {
                if i / 20 < 50 {
                    [255, 0, 0]
                } else {
                    [0, 0, 255]
                }
            })
            .collect();
        let picture = Picture::new(20, 100, &pixels).unwrap();
        let column = [[20.0, 0.0], [20.0, 100.0], [0.0, 100.0], [0.0, 0.0]];
        let (width, values) = for_reading(picture, column);
        assert_eq!(width, 240);
        let blue = |x: usize| values[20 * width + x];
        assert!(blue(10) < -0.9 && blue(230) > 0.9);
        let ([w, h], values) = for_finding(picture);
        assert_eq!(([w, h], values.len()), ([32, 96], 3 * 32 * 96));
        let large = vec![128; 3000 * 1000 * 3];
        let ([w, h], _) = for_finding(Picture::new(3000, 1000, &large).unwrap());
        assert_eq!([w, h], [960, 320]);
    }
}
