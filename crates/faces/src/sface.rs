use crate::{failed, About, Cards, Describer, Error, Kind, Model, Net, Numbers, Picture, SIDE};
use std::path::Path;

/// Tells faces apart: SFace by Yaoyao Zhong, Weihong Deng and others, and AuraFace by fal, which
/// is ArcFace by Jiankang Deng and others, learned from other faces.
pub struct Sface {
    net: Net,
    about: About,
    kind: Kind,
}

impl Sface {
    /// Any of [`crate::MODELS`], from this file.
    pub fn open(path: &Path, model: &Model, cards: &Cards) -> Result<Self, Error> {
        let file = std::fs::read(path).map_err(|e| failed("the model cannot be read", e))?;
        let net = Net::new("telling faces apart", file, &[], cards)?;
        let about = About {
            id: model.id,
            name: model.name,
            license: model.kind.license,
            source: model.kind.source,
        };
        let kind = model.kind;
        Ok(Self { net, about, kind })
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
        self.kind.same
    }

    fn describe(&self, face: Picture) -> Result<Numbers, Error> {
        if (face.width, face.height) != (SIDE, SIDE) {
            return Err(Error("the face has another size".into()));
        }
        let layers = (0..3).flat_map(|layer| face.pixels.iter().skip(layer).step_by(3));
        let values: Vec<f32> = layers
            .map(|value| match self.kind.centered {
                true => *value as f32 / 127.5 - 1.0,
                false => *value as f32,
            })
            .collect();
        let found = self.net.run(SIDE, &values)?;
        let mut numbers = found.into_iter().next().unwrap_or_default();
        let length = numbers.iter().map(|n| n * n).sum::<f32>().sqrt();
        if numbers.len() != self.kind.numbers || !length.is_finite() || length < 1e-6 {
            return Err(Error("the model gave no numbers".into()));
        }
        numbers.iter_mut().for_each(|n| *n /= length);
        Ok(numbers)
    }
}
