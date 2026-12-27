//! Steps at the end of a network that only put numbers in another order, or are so small that
//! the graphics card would not help.

use crate::onnx::{Graph, Node};
use crate::{error, Error};
use std::collections::HashMap;

pub struct Array {
    pub shape: Vec<usize>,
    pub values: Vec<f32>,
}

/// Whether this step can be done here.
pub fn knows(op: &str) -> bool {
    [
        "Transpose",
        "Reshape",
        "Flatten",
        "Sigmoid",
        "Gemm",
        "BatchNormalization",
    ]
    .contains(&op)
}

pub fn run(node: &Node, graph: &Graph, all: &HashMap<String, Array>) -> Result<Array, Error> {
    let fail = || error(format!("a step cannot be done: {}", node.op));
    let input = node.inputs.first().and_then(|name| all.get(name));
    let input = input.ok_or_else(fail)?;
    let known = |i: usize| node.inputs.get(i).and_then(|name| graph.known.get(name));
    let reals = |i: usize| known(i).and_then(|tensor| tensor.real()).ok_or_else(fail);
    let (shape, values) = match node.op.as_str() {
        "Transpose" => {
            let ([1, c, h, w], Some([0, 2, 3, 1])) = (&input.shape[..], node.wholes("perm")) else {
                return Err(fail());
            };
            let place = |i: usize| (i % c) * h * w + i / c;
            let values = (0..c * h * w).map(|i| input.values[place(i)]);
            (vec![1, *h, *w, *c], values.collect())
        }
        "Reshape" => {
            let wanted = known(1)
                .and_then(|tensor| tensor.whole())
                .ok_or_else(fail)?;
            let mut shape = Vec::new();
            for (i, side) in wanted.iter().enumerate() {
                shape.push(match side {
                    0 => *input.shape.get(i).ok_or_else(fail)?,
                    -1 => {
                        let others: i64 = wanted.iter().filter(|side| **side > 0).product();
                        input.values.len() / others.max(1) as usize
                    }
                    side => *side as usize,
                });
            }
            (shape, input.values.clone())
        }
        "Flatten" => (vec![1, input.values.len()], input.values.clone()),
        "Sigmoid" => {
            let values = input.values.iter().map(|v| 1.0 / (1.0 + (-v).exp()));
            (input.shape.clone(), values.collect())
        }
        "Gemm" => {
            let weights = known(1).ok_or_else(fail)?;
            let ([rows, columns], 0, 1) = (
                &weights.shape[..],
                node.whole("transA", 0),
                node.whole("transB", 0),
            ) else {
                return Err(fail());
            };
            let (weights, more) = (reals(1)?, reals(2)?);
            if *columns != input.values.len() || more.len() != *rows || *columns == 0 {
                return Err(fail());
            }
            let sum = |row: &[f32]| -> f32 {
                // In eight sums, which a processor does at once.
                let mut sums = [0.0f32; 8];
                let (a, rest_a) = row.as_chunks::<8>();
                let (b, rest_b) = input.values.as_chunks::<8>();
                for (a, b) in a.iter().zip(b) {
                    (0..8).for_each(|i| sums[i] += a[i] * b[i]);
                }
                let rest: f32 = rest_a.iter().zip(rest_b).map(|(a, b)| a * b).sum();
                sums.iter().sum::<f32>() + rest
            };
            let values = weights.chunks_exact(*columns).zip(more);
            (
                vec![1, *rows],
                values.map(|(row, more)| sum(row) + more).collect(),
            )
        }
        "BatchNormalization" => {
            let (scale, more) = normal(node, graph).ok_or_else(fail)?;
            if input.shape.len() != 2 || input.values.len() != scale.len() {
                return Err(fail());
            }
            let values = input.values.iter().zip(scale.iter().zip(&more));
            let values = values.map(|(value, (scale, more))| value * scale + more);
            (input.shape.clone(), values.collect())
        }
        _ => return Err(fail()),
    };
    if shape.iter().product::<usize>() != values.len() {
        return Err(fail());
    }
    Ok(Array { shape, values })
}

/// What a normalization is after training: for each layer, a factor and what is added.
pub fn normal(node: &Node, graph: &Graph) -> Option<(Vec<f32>, Vec<f32>)> {
    let real = |i: usize| graph.known.get(node.inputs.get(i)?)?.real();
    let (scale, more, mean, spread) = (real(1)?, real(2)?, real(3)?, real(4)?);
    let least = node.real("epsilon", 1e-5);
    let all = [more.len(), mean.len(), spread.len()];
    if all.iter().any(|length| *length != scale.len()) {
        return None;
    }
    let factors = scale.iter().zip(spread);
    let factors: Vec<f32> = factors.map(|(s, v)| s / (v + least).sqrt()).collect();
    let more = (0..scale.len()).map(|i| more[i] - mean[i] * factors[i]);
    let more = more.collect();
    Some((factors, more))
}
