use crate::{About, Describer, Error, Net, Numbers, Picture, SIDE};
use std::path::Path;

/// Tells faces apart with 128 numbers. By Yaoyao Zhong, Weihong Deng and others.
pub struct Sface {
    net: Net,
    output: rten::NodeId,
    about: About,
}

impl Sface {
    /// The smaller one, whose weights have 8 bits, from a file. See `models/README.md`.
    pub fn small(path: &Path) -> Result<Self, Error> {
        Self::open(path, "sface-2021dec-w8", "SFace, small")
    }

    /// The original, from a file.
    pub fn full(path: &Path) -> Result<Self, Error> {
        Self::open(path, "sface-2021dec", "SFace")
    }

    /// Any of [`crate::MODELS`].
    pub fn open(path: &Path, id: &'static str, name: &'static str) -> Result<Self, Error> {
        let net = Net::new(|| rten::Model::load_file(path))?;
        let output = net.output("fc1")?;
        let about = About {
            id,
            name,
            license: "Apache 2.0",
            source: "https://github.com/opencv/opencv_zoo",
        };
        Ok(Self { net, output, about })
    }
}

impl Describer for Sface {
    fn about(&self) -> About {
        self.about
    }

    fn same(&self) -> f32 {
        0.363
    }

    fn describe(&self, face: Picture) -> Result<Numbers, Error> {
        if (face.width, face.height) != (SIDE, SIDE) {
            return Err(Error("the face has another size".into()));
        }
        let layers = (0..3).flat_map(|layer| face.pixels.iter().skip(layer).step_by(3));
        let values = layers.map(|value| *value as f32).collect();
        let found = self.net.run(SIDE, values, &[self.output])?;
        let mut numbers = found.into_iter().next().unwrap_or_default();
        let length = numbers.iter().map(|n| n * n).sum::<f32>().sqrt();
        if numbers.len() != 128 || !length.is_finite() || length < 1e-6 {
            return Err(Error("the model gave no numbers".into()));
        }
        numbers.iter_mut().for_each(|n| *n /= length);
        Ok(numbers)
    }
}
