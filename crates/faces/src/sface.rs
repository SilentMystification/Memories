use crate::{failed, About, Cards, Describer, Error, Net, Numbers, Picture, SIDE};
use std::path::Path;

/// Tells faces apart with 128 numbers. By Yaoyao Zhong, Weihong Deng and others.
pub struct Sface {
    net: Net,
    about: About,
}

impl Sface {
    /// Any of [`crate::MODELS`].
    pub fn open(
        path: &Path,
        id: &'static str,
        name: &'static str,
        cards: &Cards,
    ) -> Result<Self, Error> {
        let file = std::fs::read(path).map_err(|e| failed("the model cannot be read", e))?;
        let net = Net::new("telling faces apart", file, &["fc1"], cards)?;
        let about = About {
            id,
            name,
            license: "Apache 2.0",
            source: "https://github.com/opencv/opencv_zoo",
        };
        Ok(Self { net, about })
    }

    /// How many graphics cards help.
    pub fn helpers(&self) -> usize {
        self.net.team.trusted()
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
        let values: Vec<f32> = layers.map(|value| *value as f32).collect();
        let found = self.net.run(SIDE, &values)?;
        let mut numbers = found.into_iter().next().unwrap_or_default();
        let length = numbers.iter().map(|n| n * n).sum::<f32>().sqrt();
        if numbers.len() != 128 || !length.is_finite() || length < 1e-6 {
            return Err(Error("the model gave no numbers".into()));
        }
        numbers.iter_mut().for_each(|n| *n /= length);
        Ok(numbers)
    }
}
