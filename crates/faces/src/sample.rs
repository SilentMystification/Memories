//! Models that need no file, for tests of what uses them.

use crate::{About, Describer, Error, Face, Finder, Picture};

/// Models for tests. A picture has a face in each square of its height, from left to right.
/// Red, green and blue are three people.
pub struct Colors;

impl Finder for Colors {
    fn about(&self) -> About {
        About {
            id: "colors",
            name: "Colors",
            license: "",
            source: "",
        }
    }

    fn find(&self, picture: Picture) -> Result<Vec<Face>, Error> {
        let (width, height) = picture.size();
        let face = |i: usize| {
            let x = (i * height) as f32;
            // Eyes, nose and mouth in the middle.
            let at = |[a, b]: [f32; 2]| [x + 40.0 + a, 40.0 + b];
            let points = [
                [38.0, 52.0],
                [74.0, 52.0],
                [56.0, 72.0],
                [42.0, 92.0],
                [71.0, 92.0],
            ];
            Face {
                rect: [x + 20.0, 20.0, 160.0, 160.0],
                points: points.map(at),
                sure: 0.9,
            }
        };
        Ok((0..width / height).map(face).collect())
    }
}

impl Describer for Colors {
    fn about(&self) -> About {
        Finder::about(self)
    }

    fn same(&self) -> f32 {
        0.363
    }

    fn describe(&self, face: Picture) -> Result<Vec<f32>, Error> {
        let color = face.pixel(56, 56);
        let who = (0..3).max_by_key(|i| color[*i]).unwrap();
        let mut numbers = vec![0.0; 64];
        numbers[who] = 0.8;
        numbers[3 + color[who] as usize % 60] = 0.6;
        Ok(numbers)
    }
}
