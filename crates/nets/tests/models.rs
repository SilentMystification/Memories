//! The graphics card has to find the same as the processor.

use memories_gpu::Gpu;
use memories_nets::Net;
use rten_tensor::prelude::*;
use std::time::Instant;

/// Something with edges and slopes, from 0 to `most`.
fn picture([c, h, w]: [usize; 3], most: f32) -> Vec<f32> {
    let mut values = Vec::new();
    for i in 0..c * h * w {
        let (layer, y, x) = (i / (h * w), i / w % h, i % w);
        let wave = ((x * (layer + 1)) as f32 / 17.0).sin() * (y as f32 / 23.0).cos();
        let square = ((x / 40 + y / 24) % 2) as f32;
        values.push((wave * 0.25 + 0.25 + square * 0.5) * most);
    }
    values
}

/// Both answers, and the largest difference in parts of the largest number.
fn compare(model: &[u8], outputs: &[&str], shape: [usize; 3], values: Vec<f32>) {
    let Some(gpu) = Gpu::for_test() else { return };
    let net = Net::new(gpu, model, outputs).unwrap();
    let start = Instant::now();
    net.run(shape, &values).unwrap();
    let first = start.elapsed();
    let start = Instant::now();
    let found = net.run(shape, &values).unwrap();
    let second = start.elapsed();

    let model = rten::Model::load(model.to_vec()).unwrap();
    let ids = match outputs {
        [] => model.output_ids().to_vec(),
        _ => outputs
            .iter()
            .map(|n| model.find_node(n).unwrap())
            .collect(),
    };
    let [c, h, w] = shape;
    let input = rten_tensor::NdTensor::from_data([1, c, h, w], values);
    let input = vec![(model.input_ids()[0], input.view().into())];
    let start = Instant::now();
    let wanted = model.run(input, &ids, None).unwrap();
    eprintln!(
        "first {first:?}, then {second:?}, processor {:?}",
        start.elapsed()
    );
    assert_eq!(wanted.len(), found.len());
    for (wanted, found) in wanted.into_iter().zip(found) {
        let wanted: rten_tensor::Tensor<f32> = wanted.try_into().unwrap();
        let wanted: Vec<f32> = wanted.iter().copied().collect();
        assert_eq!(wanted.len(), found.len());
        let most = wanted.iter().fold(0.0f32, |most, v| most.max(v.abs()));
        let pairs = wanted.iter().zip(&found);
        let off = pairs.fold(0.0f32, |off, (a, b)| off.max((a - b).abs()));
        assert!(off <= most.max(1e-3) * 2e-3, "wrong by {off} of {most}");
    }
}

#[test]
fn the_model_that_finds_text() {
    let model = std::fs::read("../../models/text-small.bin").unwrap();
    // After "READ1" and three lengths.
    let length = u32::from_le_bytes(*model[5..].first_chunk().unwrap()) as usize;
    let shape = [3, 352, 480];
    compare(&model[17..][..length], &[], shape, picture(shape, 1.0));
}

#[test]
fn the_model_that_finds_faces() {
    let model = include_bytes!("../../faces/models/yunet.onnx");
    let shape = [3, 640, 640];
    compare(model, &[], shape, picture(shape, 255.0));
}

#[test]
fn the_model_that_describes_faces() {
    let model = std::fs::read("../../models/sface-small.onnx").unwrap();
    let shape = [3, 112, 112];
    compare(&model, &[], shape, picture(shape, 255.0));
}
