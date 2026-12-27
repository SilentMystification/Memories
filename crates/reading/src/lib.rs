//! Reads the text in pictures: documents as well as signs and labels. Everything happens on
//! this computer. One model finds lines of text ([`lines`] makes places of what it says), and
//! another one reads each of them.

pub mod lines;
mod paddle;
pub mod sample;

pub use paddle::{Paddle, Parts};

use std::fmt;

/// Three bytes for each pixel: red, green and blue.
#[derive(Clone, Copy)]
pub struct Picture<'a> {
    pub width: usize,
    pub height: usize,
    pixels: &'a [u8],
}

impl<'a> Picture<'a> {
    /// `None` if there are not as many bytes as it needs, or none at all.
    pub fn new(width: usize, height: usize, pixels: &'a [u8]) -> Option<Self> {
        let size = width.checked_mul(height)?.checked_mul(3)?;
        (size > 0 && pixels.len() == size).then_some(Self {
            width,
            height,
            pixels,
        })
    }

    /// Of the nearest pixel that there is.
    fn at(&self, x: i64, y: i64) -> [f32; 3] {
        let x = x.clamp(0, self.width as i64 - 1) as usize;
        let y = y.clamp(0, self.height as i64 - 1) as usize;
        let start = (y * self.width + x) * 3;
        [0, 1, 2].map(|i| self.pixels[start + i] as f32)
    }

    /// Between four pixels, whose middles are at halves.
    pub(crate) fn between(&self, x: f32, y: f32) -> [f32; 3] {
        let (x, y) = (x - 0.5, y - 0.5);
        let (left, top) = (x.floor(), y.floor());
        let (right, below) = (x - left, y - top);
        let (left, top) = (left as i64, top as i64);
        let four = [
            (self.at(left, top), (1.0 - right) * (1.0 - below)),
            (self.at(left + 1, top), right * (1.0 - below)),
            (self.at(left, top + 1), (1.0 - right) * below),
            (self.at(left + 1, top + 1), right * below),
        ];
        std::array::from_fn(|c| four.iter().map(|(pixel, share)| pixel[c] * share).sum())
    }
}

/// Four corners in pixels, clockwise as one reads it: the first is where the text begins.
pub type Corners = [[f32; 2]; 4];

/// A line of text, or a column.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub corners: Corners,
    pub text: String,
    /// From 0 to 1, how sure the model is.
    pub sure: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

pub(crate) fn failed(what: &str, error: impl fmt::Display) -> Error {
    Error(format!("{what}: {error}"))
}

/// Says where text is, as [`lines`] needs it.
pub trait Finder: Send + Sync {
    /// `values` has three layers of `height` by `width`, which can be divided by 32. Returns
    /// one layer of that size, from 0 to 1, how likely there is text.
    fn find(&self, size: [usize; 2], values: &[f32]) -> Result<Vec<f32>, Error>;
}

/// Reads whole pictures.
pub trait Reader: Send + Sync {
    /// Stored beside everything that it has read. Never changes.
    fn id(&self) -> &'static str;
    /// The lines from top to bottom.
    fn read(&self, picture: Picture) -> Result<Vec<Line>, Error>;
}

/// What is downloaded if the user wants it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Model {
    pub id: &'static str,
    pub name: &'static str,
    pub file: &'static str,
    pub address: &'static str,
    /// SHA-256.
    pub hash: &'static str,
    pub bytes: u64,
}

/// PP-OCRv6 small, by the authors of PaddleOCR. Apache License 2.0. Reads English, Japanese,
/// Chinese and 46 other languages with Latin letters.
pub const MODEL: Model = Model {
    id: "ppocr-v6-small-w8",
    name: "PP-OCRv6, small",
    file: "text-small.bin",
    address:
        "https://raw.githubusercontent.com/SilentMystification/Memories/main/models/text-small.bin",
    hash: "24e3064fab093283ec8accef03bce6bb1e96dd26c2440fe70dc2d9e5e4cfacf7",
    bytes: 8_359_547,
};
