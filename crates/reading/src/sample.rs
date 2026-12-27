//! A reader that needs no file, for tests of what uses it.

use crate::{Error, Line, Picture, Reader};

/// Each square of the height of a picture is a word, by its color: red, green and blue.
pub struct Colors;

/// What [`Colors`] reads.
pub const WORDS: [&str; 3] = ["Grand Hotel 24", "本日のラーメン", "Invoice 1249"];

impl Reader for Colors {
    fn id(&self) -> &'static str {
        "colors"
    }

    fn read(&self, picture: Picture) -> Result<Vec<Line>, Error> {
        let side = picture.height;
        let words = (0..picture.width / side).filter_map(|i| {
            let (x, side) = ((i * side) as f32, side as f32);
            let color = picture.between(x + side / 2.0, side / 2.0);
            let most = (0..3).max_by(|a, b| color[*a].total_cmp(&color[*b]))?;
            // Gray is no text.
            let least = color.iter().copied().fold(f32::MAX, f32::min);
            let at = |u: f32, v: f32| [x + u * side, v * side];
            (color[most] > least + 100.0).then(|| Line {
                corners: [at(0.1, 0.4), at(0.9, 0.4), at(0.9, 0.6), at(0.1, 0.6)],
                text: WORDS[most].into(),
                sure: 0.9,
            })
        });
        Ok(words.collect())
    }
}
