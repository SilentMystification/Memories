//! The models of the kind of CLIP: one part for photos of 224 by 224 pixels and one for words.

use crate::words::Words;
use crate::{failed, normalized, Error, Looker};
use rten::{Model, NodeId, ValueOrView};
use rten_tensor::prelude::*;
use rten_tensor::{NdTensor, Tensor};
use std::path::Path;
use std::sync::Arc;

const SIDE: usize = 224;
const MEAN: [f32; 3] = [0.481_454_66, 0.457_827_5, 0.408_210_73];
const SPREAD: [f32; 3] = [0.268_629_54, 0.261_302_6, 0.275_777_1];
/// Words are compared with how alike the photo is to "a photo". With public sample photos,
/// what they show scored 0.02 to 0.07 more, and other things 0.03 less or worse. See
/// `tests/model.rs`.
const MARGIN: f32 = 0.0;

pub struct Clip {
    id: &'static str,
    model: Model,
    words: Words,
    /// One thread, because the scheduler of the program decides how much is done at once.
    pool: Arc<rten::ThreadPool>,
}

impl Clip {
    pub fn open(id: &'static str, net: &Path, words: &Path) -> Result<Self, Error> {
        let list = std::fs::read_to_string(words)
            .map_err(|e| failed("the list of words cannot be read", e))?;
        let words = Words::new(&list).ok_or_else(|| failed("the list of words", "is another"))?;
        let model = Model::load_file(net).map_err(|e| failed("the model cannot be read", e))?;
        Ok(Self {
            id,
            model,
            words,
            pool: Arc::new(rten::ThreadPool::with_num_threads(1)),
        })
    }

    fn node(&self, name: &str) -> Result<NodeId, Error> {
        let id = self.model.find_node(name);
        id.ok_or_else(|| failed("the model has no", name))
    }

    fn run(&self, inputs: Vec<(NodeId, ValueOrView)>, output: &str) -> Result<Vec<f32>, Error> {
        let options = rten::RunOptions::default().with_thread_pool(Some(self.pool.clone()));
        let found = self
            .model
            .run(inputs, &[self.node(output)?], Some(options))
            .map_err(|e| failed("the model stopped", e))?;
        let value = found.into_iter().next();
        let value = value.ok_or_else(|| failed("the model", "said nothing"))?;
        let value: Tensor<f32> = value
            .try_into()
            .map_err(|e| failed("unexpected result", e))?;
        Ok(normalized(value.iter().copied().collect()))
    }
}

/// The middle square of a picture, made 224 by 224, with each new pixel the average of those
/// that it covers, and the colors as the model wants them.
fn square(width: usize, height: usize, rgb: &[u8]) -> Vec<f32> {
    let side = width.min(height);
    let (left, top) = ((width - side) / 2, (height - side) / 2);
    let span = |i: usize| {
        let from = i * side / SIDE;
        from..((i + 1) * side / SIDE).clamp(from + 1, side)
    };
    let mut out = vec![0.0; 3 * SIDE * SIDE];
    for y in 0..SIDE {
        for x in 0..SIDE {
            let mut sum = [0_u64; 3];
            let mut count = 0;
            for row in span(y) {
                for column in span(x) {
                    let at = ((top + row) * width + left + column) * 3;
                    (0..3).for_each(|c| sum[c] += rgb[at + c] as u64);
                    count += 1;
                }
            }
            for c in 0..3 {
                let value = sum[c] as f32 / count as f32 / 255.0;
                out[c * SIDE * SIDE + y * SIDE + x] = (value - MEAN[c]) / SPREAD[c];
            }
        }
    }
    out
}

impl Looker for Clip {
    fn id(&self) -> &str {
        self.id
    }

    fn picture(&self, width: usize, height: usize, rgb: &[u8]) -> Result<Vec<f32>, Error> {
        let size = width.checked_mul(height).and_then(|n| n.checked_mul(3));
        if size != Some(rgb.len()) || rgb.is_empty() {
            return Err(failed("the picture", "has another size"));
        }
        let pixels = square(width, height, rgb);
        let pixels = NdTensor::from_data([1, 3, SIDE, SIDE], pixels);
        let inputs = vec![(self.node("pixel_values")?, pixels.view().into())];
        self.run(inputs, "image_embeds")
    }

    fn words(&self, text: &str) -> Result<Vec<f32>, Error> {
        let ids = self.words.split(text);
        let count = ids.len();
        let ids = NdTensor::from_data([1, count], ids);
        let mask = NdTensor::from_data([1, count], vec![1_i32; count]);
        let mut inputs = vec![(self.node("input_ids")?, ids.view().into())];
        if let Some(node) = self.model.find_node("attention_mask") {
            inputs.push((node, mask.view().into()));
        }
        self.run(inputs, "text_embeds")
    }

    fn margin(&self) -> f32 {
        MARGIN
    }
}
