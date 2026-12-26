//! Pictures on the GPU that were made before the user changed a photo. They are shown as the
//! photo is now, until new ones arrive: turned, flipped and cut, but with their old colors.

use memories_engine::{Columns, Edit, PhotoId};
use std::collections::HashMap;

/// Edits of one photo that pictures may still show.
const MOST: usize = 24;

#[derive(Default)]
pub struct Versions(HashMap<PhotoId, Known>);

struct Known {
    /// See [`Columns::picture_key`].
    now: u64,
    all: Vec<(u64, Edit)>,
}

/// How to draw a picture: the EXIF orientation, and the part of it that is seen, as left, top,
/// right and bottom. They go beyond 0 to 1 where the picture ends.
pub type Seen = (u32, [f32; 4]);

const WHOLE: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

impl Versions {
    /// Learns what is changed in the latest scene.
    pub fn note(&mut self, photos: &Columns) {
        for (photo, edited) in photos.edited.iter() {
            let Some(row) = photos.position(*photo) else {
                continue;
            };
            let known = self.0.entry(*photo).or_insert_with(|| Known {
                now: 0,
                all: vec![(photos.source_key[row], Edit::default())],
            });
            known.now = photos.picture_key(row);
            if !known.all.iter().any(|(key, _)| *key == known.now) {
                if known.all.len() == MOST {
                    known.all.remove(1);
                }
                known.all.push((known.now, edited.edit));
            }
        }
        self.0.retain(|photo, known| {
            let row = photos.position(*photo);
            if let Some(row) = row {
                known.now = photos.picture_key(row);
            }
            row.is_some()
        });
    }

    /// Whether a picture shows the photo as it is now.
    pub fn is_current(&self, photo: PhotoId, key: u64) -> bool {
        self.0.get(&photo).is_none_or(|known| known.now == key)
    }

    /// `orientation` is that of the stored picture.
    pub fn seen(&self, photo: PhotoId, key: u64, orientation: u32) -> Seen {
        let edits = self.0.get(&photo).filter(|known| known.now != key);
        let edits = edits.and_then(|known| {
            let find = |key: u64| known.all.iter().find(|(other, _)| *other == key);
            Some((find(known.now)?.1, find(key)?.1))
        });
        edits.map_or((orientation, WHOLE), |(new, old)| {
            seen(&new, &old, orientation)
        })
    }

    /// The same for a part of the photo as its file has it, if there is one.
    pub fn part(&self, photo: PhotoId, key: u64, orientation: u32, part: Option<[u16; 4]>) -> Seen {
        let Some(crop) = part else {
            return self.seen(photo, key, orientation);
        };
        let known = self.0.get(&photo).map(|known| &known.all);
        let made = known.and_then(|all| all.iter().find(|(other, _)| *other == key));
        let made = made.map_or(Edit::default(), |(_, edit)| *edit);
        let wanted = Edit {
            crop,
            ..Default::default()
        };
        seen(&wanted, &made, orientation)
    }
}

/// How a picture that was made with one edit is drawn for another one.
pub fn seen(new: &Edit, old: &Edit, orientation: u32) -> Seen {
    // Without straightening, sides stay sides. The difference is small.
    let [new, old] = [new, old].map(|edit| Edit { angle: 0, ..*edit });
    let (to, from) = (new.to_photo((1.0, 1.0)), old.to_photo((1.0, 1.0)));
    let place = |u: f32, v: f32| {
        // In the photo, and from there back to the old picture.
        let x = to[0] * u + to[1] * v + to[2] - from[2];
        let y = to[3] * u + to[4] * v + to[5] - from[5];
        let whole = from[0] * from[4] - from[1] * from[3];
        let at = [
            (from[4] * x - from[1] * y) / whole,
            (from[0] * y - from[3] * x) / whole,
        ];
        stored(at, orientation)
    };
    let (zero, right) = (place(0.0, 0.0), place(1.0, 0.0));
    let all = place(1.0, 1.0);
    // Sideways if going right in the photo goes up or down in the picture.
    let sideways = (right[1] - zero[1]).abs() > (right[0] - zero[0]).abs();
    let turn = match (sideways, all[0] < zero[0], all[1] < zero[1]) {
        (false, false, false) => 1,
        (false, true, false) => 2,
        (false, true, true) => 3,
        (false, false, true) => 4,
        (true, false, false) => 5,
        (true, false, true) => 6,
        (true, true, true) => 7,
        (true, true, false) => 8,
    };
    let side = |c: usize| [zero[c].min(all[c]), zero[c].max(all[c])];
    let ([left, right], [top, bottom]) = (side(0), side(1));
    (turn, [left, top, right, bottom])
}

/// The same as in photos.wgsl.
fn stored([x, y]: [f32; 2], turn: u32) -> [f32; 2] {
    match turn {
        2 => [1.0 - x, y],
        3 => [1.0 - x, 1.0 - y],
        4 => [x, 1.0 - y],
        5 => [y, x],
        6 => [y, 1.0 - x],
        7 => [1.0 - y, 1.0 - x],
        8 => [1.0 - y, x],
        _ => [x, y],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_engine::Flip;

    #[test]
    fn an_old_picture_is_drawn_as_the_photo_is_now() {
        let half = 32_768;
        let mut edits = vec![Edit::default()];
        for i in 0..4 {
            let mut edit = edits[i].turned(true);
            edit.crop[i % 2] = 9000 + i as u16 * 999;
            edits.push(edit);
            edits.push(edit.flipped(Flip::Sideways));
        }
        edits.push(Edit {
            crop: [half, 0, u16::MAX, half],
            ..Default::default()
        });
        for old in &edits {
            for new in &edits {
                for orientation in 1..=8 {
                    let (turn, [l, t, r, b]) = seen(new, old, orientation);
                    for (u, v) in [(0.2, 0.3), (0.9, 0.1), (0.5, 1.0)] {
                        // As the shader does it.
                        let [x, y] = stored([u, v], turn);
                        let drawn = [l + x * (r - l), t + y * (b - t)];
                        // The same place of the photo, by way of the old picture.
                        let at = |edit: &Edit, u: f32, v: f32| {
                            let m = edit.to_photo((1.0, 1.0));
                            [m[0] * u + m[1] * v + m[2], m[3] * u + m[4] * v + m[5]]
                        };
                        let back = match orientation {
                            6 => 8,
                            8 => 6,
                            other => other,
                        };
                        let [x, y] = stored(drawn, back);
                        let (a, b) = (at(new, u, v), at(old, x, y));
                        let far = (a[0] - b[0]).abs().max((a[1] - b[1]).abs());
                        assert!(far < 1e-3, "{new:?} {old:?} {orientation} {a:?} {b:?}");
                    }
                }
            }
        }
        assert_eq!(seen(&edits[2], &edits[2], 6), (6, WHOLE));
    }

    #[test]
    fn a_part_of_the_file_is_the_same_whatever_was_changed() {
        let part = [9000, 20_000, 30_000, 40_000];
        let photo = PhotoId(1);
        let mut edit = Edit::default().turned(true).flipped(Flip::Sideways);
        edit.crop = [5000, 6000, 50_000, 60_000];
        let mut versions = Versions::default();
        let whole = versions.part(photo, 7, 1, Some(part));
        let known = Known {
            now: 8,
            all: vec![(7, Edit::default()), (8, edit)],
        };
        versions.0.insert(photo, known);
        assert_eq!(versions.part(photo, 7, 1, Some(part)), whole);
        // The same place, drawn from the picture with the changes.
        let (turn, [l, t, r, b]) = versions.part(photo, 8, 1, Some(part));
        let m = edit.to_photo((1.0, 1.0));
        for (u, v) in [(0.0, 0.0), (1.0, 0.0), (0.3, 0.9)] {
            let [x, y] = stored([u, v], turn);
            let (x, y) = (l + x * (r - l), t + y * (b - t));
            let at = [m[0] * x + m[1] * y + m[2], m[3] * x + m[4] * y + m[5]];
            let side = |from: usize, share: f32| {
                let [a, b] = [part[from], part[from + 2]].map(|n| n as f32 / 65_535.0);
                a + share * (b - a)
            };
            assert!((at[0] - side(0, u)).abs() < 1e-3 && (at[1] - side(1, v)).abs() < 1e-3);
        }
        assert_eq!(versions.part(photo, 8, 6, None), versions.seen(photo, 8, 6));
    }
}
