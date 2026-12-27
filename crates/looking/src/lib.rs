//! Says what photos show: a model turns a photo, and words, into numbers that are alike when
//! the photo shows what the words say. Everything happens on this computer. Which model does
//! it is hidden behind [`Looker`], so that others can take its place.

mod clip;
mod words;

pub use clip::Clip;

use std::fmt;
use std::path::Path;

/// A file that a model is made of, as it has to be fetched.
#[derive(Clone, Copy, Debug)]
pub struct Part {
    /// As it is stored.
    pub file: &'static str,
    pub address: &'static str,
    /// SHA-256.
    pub hash: &'static str,
    pub bytes: u64,
}

#[derive(Clone, Copy, Debug)]
pub struct Model {
    /// Numbers of two models cannot be compared, so they are stored with this.
    pub id: &'static str,
    pub name: &'static str,
    pub note: &'static str,
    pub license: &'static str,
    pub source: &'static str,
    /// The model itself, and then its list of words.
    pub parts: [Part; 2],
}

impl Model {
    pub fn bytes(&self) -> u64 {
        self.parts.iter().map(|part| part.bytes).sum()
    }
}

macro_rules! at {
    ($file:literal) => {
        concat!(
            "https://huggingface.co/onnx-community/CLIP-ViT-B-32-laion2B-s34B-b79K-ONNX/resolve/",
            "de693d0c5a5b263ae94ece9bf751e0cda14305d8/",
            $file
        )
    };
}

/// The first one is the usual one. Another of the kind of CLIP needs only a line here.
pub const MODELS: [Model; 1] = [Model {
    id: "clip-vit-b32-laion2b",
    name: "CLIP B/32",
    note: "English words. MIT license",
    license: "MIT",
    source: "https://huggingface.co/laion/CLIP-ViT-B-32-laion2B-s34B-b79K",
    parts: [
        Part {
            file: "clip-b32.onnx",
            address: at!("onnx/model.onnx"),
            hash: "2cf072dd3df318189ec5d0c0e93b7a277279c10cd7838ff5593c6d93485a790e",
            bytes: 605_554_901,
        },
        Part {
            file: "clip-merges.txt",
            address: at!("merges.txt"),
            hash: "9fd691f7c8039210e0fced15865466c65820d09b63988b0174bfe25de299051a",
            bytes: 524_619,
        },
    ],
}];

/// The one with this ID, or else the usual one.
pub fn model(id: &str) -> &'static Model {
    MODELS
        .iter()
        .find(|model| model.id == id)
        .unwrap_or(&MODELS[0])
}

pub trait Looker: Send + Sync {
    fn id(&self) -> &str;
    /// Of an upright photo with three bytes for each pixel.
    fn picture(&self, width: usize, height: usize, rgb: &[u8]) -> Result<Vec<f32>, Error>;
    /// Of what somebody looks for.
    fn words(&self, text: &str) -> Result<Vec<f32>, Error>;
    /// How much more than to any photo at all the words must be like this one, to count.
    fn margin(&self) -> f32;
}

/// Loads the model from the folder that has its parts, which the caller has checked.
pub fn open(model: &Model, folder: &Path) -> Result<Box<dyn Looker>, Error> {
    let [net, words] = model.parts.map(|part| folder.join(part.file));
    Ok(Box::new(Clip::open(model.id, &net, &words)?))
}

/// Makes the length 1, so that the product of two says how alike they are.
pub fn normalized(mut numbers: Vec<f32>) -> Vec<f32> {
    let length = numbers.iter().map(|n| n * n).sum::<f32>().sqrt();
    if length > 0.0 {
        numbers.iter_mut().for_each(|n| *n /= length);
    }
    numbers
}

/// From -1 to 1, and 0 for numbers of two lengths.
pub fn likeness(a: &[f32], b: &[f32]) -> f32 {
    match a.len() == b.len() {
        true => a.iter().zip(b).map(|(a, b)| a * b).sum(),
        false => 0.0,
    }
}

/// Why a model could not be used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

fn failed(what: &str, why: impl fmt::Display) -> Error {
    Error(format!("{what}: {why}"))
}
