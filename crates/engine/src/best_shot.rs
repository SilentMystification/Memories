//! Which shot of a burst may be the best: the sharpest one in which no eyes are closed. This is
//! only a suggestion for the user, who decides. Nothing is stored, also not where faces are.

use memories_codec::image::Image;
use memories_core::PhotoId;
use memories_faces::{Face, Finder, Picture};

/// What a look at all shots of a burst has found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BestShot {
    /// As they were asked for.
    pub shots: Vec<PhotoId>,
    /// `None` if fewer than two could be read.
    pub best: Option<PhotoId>,
    /// Faces in it that are large enough to see their eyes.
    pub faces: usize,
    /// Shots in which somebody seems to have closed the eyes.
    pub closed: usize,
    /// Shots that could not be read.
    pub unread: usize,
}

/// The longest side in pixels at which shots are compared.
pub(crate) const LONGEST: u32 = 2400;
/// Pixels between two eyes from which on one can see whether they are open.
const EYES_APART: f32 = 14.0;
/// See [`Gray::openness`]. Eyes above this are open. Tried with 167 pictures of
/// people who do not exist, in six scenes: open ones had 0.35 and more, and closed ones less
/// than that. Only half open ones are between.
const OPEN: f32 = 0.35;
/// Below that, those with less than this share of the same eyes in another shot are closed.
const CLOSED: f32 = 0.72;
/// Shots this close to the sharpest one are as sharp as it.
const AS_SHARP: f32 = 0.97;
/// Pixels on each side of the parts whose sharpness is measured.
const TILE: usize = 32;

/// What one shot shows.
#[derive(Clone, Debug, Default)]
pub(crate) struct Shot {
    sharp: f32,
    /// Where each face is, as shares of the longest side, and how open the eyes are.
    eyes: Vec<([f32; 2], f32)>,
}

/// The brightness of an image, as the eye sees it.
struct Gray {
    width: usize,
    height: usize,
    values: Vec<f32>,
}

impl Gray {
    fn of(image: &Image) -> Self {
        let pixels = image.rgb.as_chunks::<3>().0.iter();
        let gray = |[r, g, b]: &[u8; 3]| 0.299 * *r as f32 + 0.587 * *g as f32 + 0.114 * *b as f32;
        Self {
            width: image.width as usize,
            height: image.height as usize,
            values: pixels.map(gray).collect(),
        }
    }

    fn at(&self, x: f32, y: f32) -> f32 {
        let x = (x.max(0.0) as usize).min(self.width - 1);
        let y = (y.max(0.0) as usize).min(self.height - 1);
        self.values[y * self.width + x]
    }

    /// How strong the finest details are, where they are the strongest: what is sharp on
    /// purpose counts, and not the background behind it.
    fn sharpness(&self, [left, top, right, bottom]: [usize; 4]) -> f32 {
        let mut tiles = Vec::new();
        let (right, bottom) = (
            right.min(self.width.saturating_sub(1)),
            bottom.min(self.height.saturating_sub(1)),
        );
        for y in (top.max(1)..bottom).step_by(TILE) {
            for x in (left.max(1)..right).step_by(TILE) {
                let (mut sum, mut count) = (0.0, 0);
                for y in y..(y + TILE).min(bottom) {
                    for x in x..(x + TILE).min(right) {
                        let i = y * self.width + x;
                        let own = &self.values;
                        let around = own[i - 1] + own[i + 1];
                        let around = around + own[i - self.width] + own[i + self.width];
                        sum += (4.0 * own[i] - around).powi(2);
                        count += 1;
                    }
                }
                // Small rests at the edges say little.
                if count >= TILE * TILE / 4 {
                    tiles.push(sum / count as f32);
                }
            }
        }
        if tiles.is_empty() {
            return 0.0;
        }
        tiles.sort_by(|a, b| b.total_cmp(a));
        let best = tiles.len().div_ceil(10);
        (tiles[..best].iter().sum::<f32>() / best as f32).sqrt()
    }

    /// Between four pixels.
    fn between(&self, x: f32, y: f32) -> f32 {
        let (left, top) = (x.floor(), y.floor());
        let (right, below) = (x - left, y - top);
        let row = |y| self.at(left, y) * (1.0 - right) + self.at(left + 1.0, y) * right;
        row(top) * (1.0 - below) + row(top + 1.0) * below
    }

    /// How much an eye looks like an iris with something lighter at its left and right. That is
    /// what closed eyes do not have: their lashes are a line, as dark at the sides.
    fn openness(&self, [x, y]: [f32; 2], between: [f32; 2]) -> f32 {
        /// Steps between both eyes, and how far is looked around one.
        const STEPS: f32 = 40.0;
        const REACH: i32 = 14;
        const WIDTH: usize = 2 * REACH as usize + 1;
        // Along the line through both eyes, because heads are tilted.
        let [right, down] = between.map(|way| way / STEPS);
        let mut near = [[0.0f32; WIDTH]; WIDTH];
        for (row, values) in near.iter_mut().enumerate() {
            for (column, value) in values.iter_mut().enumerate() {
                let [a, b] = [column, row].map(|i| (i as i32 - REACH) as f32);
                let [dx, dy] = [a * right - b * down, a * down + b * right];
                *value = self.between(x + dx, y + dy);
            }
        }
        let mut all: Vec<f32> = near.iter().flatten().copied().collect();
        all.sort_by(f32::total_cmp);
        let skin = all[all.len() * 8 / 10].max(1.0);
        // The average around a point, which is never at the very edge.
        let spot = |x: i32, y: i32, [wide, high]: [f32; 2]| {
            let (mut sum, mut count) = (0.0, 0.0);
            for dy in -2..=2i32 {
                for dx in -2..=2i32 {
                    if (dx as f32 / wide).hypot(dy as f32 / high) <= 1.0 {
                        sum += near[(y + dy + REACH) as usize][(x + dx + REACH) as usize];
                        count += 1.0;
                    }
                }
            }
            sum / count
        };
        let mut best = 0.0f32;
        // The point is not exactly at the eye, and the eye may look to the side.
        for y in -4..=4 {
            for x in -4..=4 {
                let sides = spot(x - 6, y, [1.6, 2.1]) + spot(x + 6, y, [1.6, 2.1]);
                best = best.max((sides / 2.0 - spot(x, y, [2.0, 2.0])) / skin);
            }
        }
        best
    }
}

/// `finder` is only used for this.
pub(crate) fn look(image: &Image, finder: Option<&dyn Finder>) -> Option<Shot> {
    let (width, height) = (image.width as usize, image.height as usize);
    if width < 3 || height < 3 {
        return None;
    }
    let picture = Picture::new(width, height, &image.rgb)?;
    let faces = finder.and_then(|finder| finder.find(picture).ok());
    let gray = Gray::of(image);
    let apart = |face: &Face| {
        let [a, b] = [face.points[0], face.points[1]];
        (a[0] - b[0]).hypot(a[1] - b[1])
    };
    let mut faces = faces.unwrap_or_default();
    faces.retain(|face| apart(face) >= EYES_APART);
    let longest = width.max(height) as f32;
    let eyes = faces.iter().map(|face| {
        let [x, y, w, h] = face.rect;
        let [a, b] = [face.points[0], face.points[1]];
        let between = [b[0] - a[0], b[1] - a[1]];
        let open = [a, b].map(|eye| gray.openness(eye, between));
        let middle = [(x + w / 2.0) / longest, (y + h / 2.0) / longest];
        (middle, (open[0] + open[1]) / 2.0)
    });
    let eyes = eyes.collect();
    // People are what has to be sharp, if there are any.
    let of_faces = faces.iter().map(|face| {
        let [x, y, w, h] = face.rect.map(|value| value.max(0.0) as usize);
        gray.sharpness([x, y, x + w, y + h])
    });
    let sharp = match faces.len() {
        0 => gray.sharpness([0, 0, width, height]),
        count => of_faces.sum::<f32>() / count as f32,
    };
    Some(Shot { sharp, eyes })
}

/// Faces of the same person are at nearly the same place in all shots of a burst.
fn same_face([a, b]: [f32; 2], [x, y]: [f32; 2]) -> bool {
    (a - x).hypot(b - y) < 0.06
}

/// How many people seem to have their eyes closed in each shot, compared with the others.
fn closed(shots: &[Option<Shot>]) -> Vec<usize> {
    let all = || shots.iter().flatten();
    let count = |shot: &Shot| {
        let is_closed = |(place, open): &&([f32; 2], f32)| {
            let known = all().filter_map(|other| {
                let face = other.eyes.iter().find(|(at, _)| same_face(*at, *place));
                face.map(|(_, open)| *open)
            });
            let most = known.fold(0.0, f32::max);
            *open < OPEN && *open < CLOSED * most
        };
        shot.eyes.iter().filter(is_closed).count()
    };
    let counts = shots.iter().map(|shot| shot.as_ref().map_or(0, count));
    counts.collect()
}

pub(crate) fn choose(photos: &[PhotoId], shots: &[Option<Shot>]) -> BestShot {
    let closed = closed(shots);
    let mut out = BestShot {
        shots: photos.to_vec(),
        closed: closed.iter().filter(|count| **count > 0).count(),
        unread: shots.iter().filter(|shot| shot.is_none()).count(),
        ..Default::default()
    };
    if shots.len() < out.unread + 2 {
        return out;
    }
    let known = shots
        .iter()
        .enumerate()
        .filter_map(|(i, shot)| Some((i, shot.as_ref()?)));
    let known: Vec<(usize, &Shot)> = known.collect();
    // A face that was not found in one shot has turned away.
    let most = known.iter().map(|(_, shot)| shot.eyes.len()).max();
    let bad = |i: usize, shot: &Shot| closed[i] + most.unwrap_or(0) - shot.eyes.len();
    let fewest = known.iter().map(|(i, shot)| bad(*i, shot)).min();
    let good = known
        .iter()
        .filter(|(i, shot)| Some(bad(*i, shot)) == fewest);
    let sharpest = good.clone().map(|(_, shot)| shot.sharp);
    let sharpest = sharpest.fold(0.0, f32::max);
    let middle = (shots.len() - 1) / 2;
    let best = good
        .filter(|(_, shot)| shot.sharp >= AS_SHARP * sharpest)
        .min_by_key(|(i, _)| (i.abs_diff(middle), *i));
    if let Some((i, shot)) = best {
        (out.best, out.faces) = (Some(photos[*i]), shot.eyes.len());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A face with eyes that are open, or only a line, and details that are more or less sharp.
    fn drawn(open: bool, blur: usize, light: f32) -> Image {
        let (width, height) = (400usize, 300usize);
        let mut values = vec![0.0f32; width * height];
        for y in 0..height {
            for x in 0..width {
                let mut value = 190.0;
                // Hair, for the sharpness.
                if y < 110 && (x / 3) % 2 == 0 {
                    value = 90.0;
                }
                for eye in [160.0f32, 240.0] {
                    let (dx, dy) = ((x as f32 - eye).abs(), (y as f32 - 150.0).abs());
                    if open && dx.hypot(dy) < 8.0 {
                        value = 40.0;
                    } else if !open && dx < 14.0 && dy < 2.0 {
                        value = 70.0;
                    }
                }
                values[y * width + x] = value * light;
            }
        }
        for _ in 0..blur {
            let old = values.clone();
            for i in width + 1..values.len() - width - 1 {
                values[i] = (old[i - 1] + old[i + 1] + old[i - width] + old[i + width]) / 4.0;
            }
        }
        let mut image = Image::new(width as u32, height as u32);
        for (pixel, value) in image.rgb.as_chunks_mut::<3>().0.iter_mut().zip(values) {
            pixel.fill(value as u8);
        }
        image
    }

    /// Knows where the face of [`drawn`] is.
    struct Known;

    impl Finder for Known {
        fn about(&self) -> memories_faces::About {
            unreachable!()
        }

        fn find(&self, _: Picture) -> Result<Vec<Face>, memories_faces::Error> {
            Ok(vec![Face {
                rect: [120.0, 80.0, 160.0, 170.0],
                points: [
                    [160.0, 150.0],
                    [240.0, 150.0],
                    [200.0, 190.0],
                    [170.0, 220.0],
                    [230.0, 220.0],
                ],
                sure: 0.9,
            }])
        }
    }

    fn best_of(shots: &[(bool, usize, f32)], finder: Option<&dyn Finder>) -> BestShot {
        let photos: Vec<PhotoId> = (1..=shots.len() as u64).map(PhotoId).collect();
        let look = |(open, blur, light): &(bool, usize, f32)| {
            super::look(&drawn(*open, *blur, *light), finder)
        };
        let looked: Vec<Option<Shot>> = shots.iter().map(look).collect();
        choose(&photos, &looked)
    }

    #[test]
    fn the_sharpest_shot_with_open_eyes_is_the_best() {
        // The sharpest one has closed eyes, and the light changes.
        let shots = [
            (true, 4, 1.0),
            (false, 0, 1.0),
            (true, 1, 0.8),
            (true, 3, 1.1),
        ];
        let found = best_of(&shots, Some(&Known));
        assert_eq!(found.best, Some(PhotoId(3)), "{found:?}");
        assert_eq!((found.closed, found.faces, found.unread), (1, 1, 0));
        // Without faces, only sharpness counts.
        assert_eq!(best_of(&shots, None).best, Some(PhotoId(2)));
        // If all are the same, nobody has closed the eyes, and it is the one in the middle.
        let found = best_of(&[(false, 0, 1.0); 5], Some(&Known));
        assert_eq!((found.best, found.closed), (Some(PhotoId(3)), 0));
    }

    #[test]
    fn shots_that_cannot_be_read_are_left_out() {
        let photos = [1, 2, 3].map(PhotoId);
        let shot = || look(&drawn(true, 0, 1.0), None);
        let found = choose(&photos, &[None, shot(), shot()]);
        assert_eq!((found.best, found.unread), (Some(PhotoId(2)), 1));
        assert_eq!(choose(&photos, &[None, shot(), None]).best, None);
        assert!(look(&Image::new(2, 1), None).is_none());
    }
}
