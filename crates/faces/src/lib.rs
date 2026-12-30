//! Finds faces in pictures and turns each into numbers, which are alike for the same person.
//! Everything happens on this computer. Which models do it is hidden behind [`Finder`] and
//! [`Describer`], so that others can take their place.

mod align;
pub mod sample;
mod sface;
pub mod who;
mod yunet;

pub use align::upright;
pub use memories_nets::Cards;
pub use sface::Sface;
pub use yunet::YuNet;

use memories_nets::Team;
use std::fmt;

/// Side of the upright picture of a face that [`Describer`] gets.
pub const SIDE: usize = 112;

/// Three bytes for each pixel: red, green and blue.
#[derive(Clone, Copy)]
pub struct Picture<'a> {
    width: usize,
    height: usize,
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

    pub fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    /// Of the nearest pixel that there is.
    pub fn pixel(&self, x: usize, y: usize) -> [u8; 3] {
        self.at(x, y).map(|value| value as u8)
    }

    fn at(&self, x: usize, y: usize) -> [f32; 3] {
        let start = (y.min(self.height - 1) * self.width + x.min(self.width - 1)) * 3;
        [0, 1, 2].map(|i| self.pixels[start + i] as f32)
    }

    /// Between four pixels. Black outside.
    fn between(&self, x: f32, y: f32) -> [f32; 3] {
        let outside = x < -1.0 || y < -1.0 || x > self.width as f32 || y > self.height as f32;
        if outside || !(x.is_finite() && y.is_finite()) {
            return [0.0; 3];
        }
        let (left, top) = (x.floor(), y.floor());
        let (right, below) = (x - left, y - top);
        let mut out = [0.0; 3];
        for (dx, dy, share) in [
            (0, 0, (1.0 - right) * (1.0 - below)),
            (1, 0, right * (1.0 - below)),
            (0, 1, (1.0 - right) * below),
            (1, 1, right * below),
        ] {
            let (x, y) = (left as i64 + dx, top as i64 + dy);
            if x >= 0 && y >= 0 && x < self.width as i64 && y < self.height as i64 {
                let pixel = self.at(x as usize, y as usize);
                (0..3).for_each(|i| out[i] += pixel[i] * share);
            }
        }
        out
    }
}

/// A face in a picture, in pixels of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Face {
    /// Left, top, width and height. Can reach out of the picture.
    pub rect: [f32; 4],
    /// The left and the right eye as one sees them, the tip of the nose, and the left and the
    /// right end of the mouth.
    pub points: [[f32; 2]; 5],
    /// From 0 to 1, how sure the model is.
    pub sure: f32,
}

/// What a model is, for those who choose one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct About {
    /// Stored beside everything that it has found. Never changes.
    pub id: &'static str,
    pub name: &'static str,
    pub license: &'static str,
    pub source: &'static str,
}

/// A model that tells faces apart and is downloaded if the user wants it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Model {
    pub id: &'static str,
    pub name: &'static str,
    /// For those who choose.
    pub note: &'static str,
    pub file: &'static str,
    pub address: &'static str,
    /// SHA-256.
    pub hash: &'static str,
    pub bytes: u64,
    /// How it wants to see a face, and what it says about it.
    pub kind: Kind,
}

/// Models of this kind get the same upright picture, but not the same numbers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Kind {
    /// How many numbers it gives for a face.
    pub numbers: usize,
    /// Colors go from -1 to 1, and not from 0 to 255.
    pub centered: bool,
    /// See [`Describer::same`].
    pub same: f32,
    pub license: &'static str,
    pub source: &'static str,
}

const SFACE: Kind = Kind {
    numbers: 128,
    centered: false,
    same: 0.363,
    license: "Apache 2.0",
    source: "https://github.com/opencv/opencv_zoo",
};

/// The first one is the usual one. With 600 pairs of the benchmark LFW no other was better.
pub const MODELS: [Model; 3] = [
    Model {
        id: "sface-2021dec",
        name: "SFace",
        note: "Recommended. The original, from its makers",
        file: "sface-full.onnx",
        address: "https://media.githubusercontent.com/media/opencv/opencv_zoo/main/models/face_recognition_sface/face_recognition_sface_2021dec.onnx",
        hash: "0ba9fbfa01b5270c96627c4ef784da859931e02f04419c829e83484087c34e79",
        bytes: 38_696_353,
        kind: SFACE,
    },
    Model {
        id: "sface-2021dec-w8",
        name: "SFace, small",
        note: "A lighterweight model for lower end computers",
        file: "sface-small.onnx",
        address: "https://raw.githubusercontent.com/SilentMystification/Memories/main/models/sface-small.onnx",
        hash: "be61b4b78fd3afc0c9045d21ae2fb674012e08b096a32f6628256ebd0ac28552",
        bytes: 9_936_172,
        kind: SFACE,
    },
    Model {
        id: "auraface-v1",
        name: "AuraFace",
        note: "Much larger and slower. Try it if people are mixed up",
        file: "auraface-v1.onnx",
        address: "https://huggingface.co/fal/AuraFace-v1/resolve/af6d057c9b0ec4071d4c49c80e3539258798b609/glintr100.onnx",
        hash: "a7933ea5330113b01c9b60351d8f4c33003f145d8470ac5f0e52ee2effe25c60",
        bytes: 260_694_151,
        kind: Kind {
            numbers: 512,
            centered: true,
            // Measured with 600 pairs of LFW: 98.3 % of the same people, and nobody else. Its
            // makers do not say a limit. SFace had 99.3 % there with its own.
            same: 0.30,
            license: "Apache 2.0",
            source: "https://huggingface.co/fal/AuraFace-v1",
        },
    },
];

/// The one with this ID, or else the usual one.
pub fn model(id: &str) -> &'static Model {
    MODELS
        .iter()
        .find(|model| model.id == id)
        .unwrap_or(&MODELS[0])
}

/// The usual one before there was a choice.
pub const FIRST_MODEL: &str = "sface-2021dec-w8";

/// The numbers of one face have length 1, so the likeness of two is their product.
pub type Numbers = Vec<f32>;

pub trait Finder: Send + Sync {
    fn about(&self) -> About;
    /// The most certain ones first.
    fn find(&self, picture: Picture) -> Result<Vec<Face>, Error>;
}

pub trait Describer: Send + Sync {
    fn about(&self) -> About;
    /// From this likeness on, two faces are of the same person, according to the makers.
    fn same(&self) -> f32;
    /// Of an upright face, as [`upright`] makes it.
    fn describe(&self, face: Picture) -> Result<Numbers, Error>;
}

/// From -1 to 1. Numbers of two models cannot be compared, and those of another length give 0.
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

/// A model with one picture as its input.
struct Net {
    model: rten::Model,
    input: rten::NodeId,
    outputs: Vec<rten::NodeId>,
    /// One thread, because the scheduler of the program decides how much is done at once.
    pool: std::sync::Arc<rten::ThreadPool>,
    team: Team,
}

impl Net {
    /// `name` is for messages, and `outputs` are the names of what [`Net::run`] gives.
    fn new(
        name: &'static str,
        file: Vec<u8>,
        outputs: &[&str],
        cards: &Cards,
    ) -> Result<Self, Error> {
        let team = Team::new(cards, name, &file, outputs);
        let model = rten::Model::load(file).map_err(|e| failed("the model cannot be read", e))?;
        let &[input] = model.input_ids() else {
            return Err(Error("this is not a model for pictures".into()));
        };
        let find = |name: &&str| {
            let id = model.find_node(name);
            id.ok_or_else(|| Error(format!("the model has no output {name}")))
        };
        // Without names, all of them.
        let outputs = match outputs {
            [] => model.output_ids().to_vec(),
            some => some.iter().map(find).collect::<Result<_, _>>()?,
        };
        Ok(Self {
            outputs,
            model,
            input,
            pool: std::sync::Arc::new(rten::ThreadPool::with_num_threads(1)),
            team,
        })
    }

    /// `values` has three layers of `side` by `side`.
    fn run(&self, side: usize, values: &[f32]) -> Result<Vec<Vec<f32>>, Error> {
        let alone = || self.run_alone(side, values);
        self.team.run([3, side, side], values, alone)
    }

    /// The same on the processor.
    fn run_alone(&self, side: usize, values: &[f32]) -> Result<Vec<Vec<f32>>, Error> {
        use rten_tensor::prelude::*;
        let input = rten_tensor::NdTensorView::from_data([1, 3, side, side], values);
        let options = rten::RunOptions::default().with_thread_pool(Some(self.pool.clone()));
        let inputs = vec![(self.input, input.into())];
        let found = self.model.run(inputs, &self.outputs, Some(options));
        let found = found.map_err(|e| failed("the model stopped", e))?;
        let numbers = found.into_iter().map(|value| {
            let value: Result<rten_tensor::Tensor<f32>, _> = value.try_into();
            let value = value.map_err(|e| failed("unexpected result", e))?;
            Ok(value.iter().copied().collect())
        });
        numbers.collect()
    }
}
