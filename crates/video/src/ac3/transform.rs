//! From 256 values of the frequencies back to sound, section 7.9 of the standard.

use std::f64::consts::PI;
use std::sync::LazyLock;

struct Tables {
    /// Cosines of one long transform: a row for each of the 512 samples.
    long: Vec<f32>,
    /// Of the two short ones: a row for each sample, of each one for 128 values.
    short: Vec<f32>,
    /// Rises from 0 to 1. The other half is the same, backwards.
    window: [f32; 256],
}

static TABLES: LazyLock<Tables> = LazyLock::new(|| {
    let cosines = |length: usize, turn: f64| {
        let row = move |n: usize| {
            (0..length / 2).map(move |k| {
                let (n, k) = ((2 * n + 1) as f64, (2 * k + 1) as f64);
                let angle = PI / (2.0 * length as f64) * n * k + PI / 4.0 * k * turn;
                -angle.cos() as f32
            })
        };
        (0..length).flat_map(row).collect::<Vec<f32>>()
    };
    let mut short = cosines(256, 0.0);
    short.extend(cosines(256, 2.0));
    // A window of Kaiser and Bessel with alpha 5.
    let bessel = |x: f64| {
        let (mut sum, mut term) = (1.0, 1.0);
        for k in 1..60 {
            term *= (x / (2.0 * k as f64)).powi(2);
            sum += term;
        }
        sum
    };
    let kaiser: Vec<f64> = (0..=256)
        .map(|n| bessel(5.0 * PI * (1.0 - (n as f64 / 128.0 - 1.0).powi(2)).sqrt()))
        .collect();
    let all: f64 = kaiser.iter().sum();
    let mut sum = 0.0;
    let window = std::array::from_fn(|n| {
        sum += kaiser[n];
        (sum / all).sqrt() as f32
    });
    Tables {
        long: cosines(512, 1.0),
        short,
        window,
    }
});

/// One block of one channel. `rest` is what the block before left, and takes what this one
/// leaves. `short` is for two transforms of half the length, for sudden sounds.
pub(super) fn transform(
    values: &[f32; 256],
    short: bool,
    rest: &mut [f32; 256],
    out: &mut [f32; 256],
) {
    let tables = &*TABLES;
    let mut samples = [0f32; 512];
    let dot = |row: &[f32], step: usize, from: usize| -> f32 {
        let values = values[from..].iter().step_by(step);
        row.iter().zip(values).map(|(a, b)| a * b).sum()
    };
    if short {
        // Each takes every second value.
        for (n, row) in tables.short.as_chunks::<128>().0.iter().enumerate() {
            samples[n] = dot(row, 2, n / 256);
        }
    } else {
        for (sample, row) in samples.iter_mut().zip(tables.long.as_chunks::<256>().0) {
            *sample = dot(row, 1, 0);
        }
    }
    for n in 0..256 {
        out[n] = 2.0 * (samples[n] * tables.window[n] + rest[n]);
        rest[n] = samples[256 + n] * tables.window[255 - n];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The way there, as the standard says it for encoders.
    fn there(samples: &[f32], turn: f64) -> Vec<f32> {
        let length = samples.len();
        (0..length / 2)
            .map(|k| {
                let k = (2 * k + 1) as f64;
                let sum: f64 = samples
                    .iter()
                    .enumerate()
                    .map(|(n, &x)| {
                        let angle = PI / (2.0 * length as f64) * (2 * n + 1) as f64 * k;
                        f64::from(x) * (angle + PI / 4.0 * k * turn).cos()
                    })
                    .sum();
                (-2.0 * sum / length as f64) as f32
            })
            .collect()
    }

    #[test]
    fn long_and_short_blocks_give_back_the_sound() {
        let sound: Vec<f32> = (0..256 * 6)
            .map(|n| (n as f32 * 0.37).sin() * 0.4 + (n as f32 * 1.9).sin() * 0.2)
            .collect();
        let (mut rest, mut out) = ([0.0; 256], [0.0; 256]);
        // Long ones and short ones one after the other, as at a sudden sound.
        for (block, short) in [false, false, true, true, false].into_iter().enumerate() {
            let window = &TABLES.window;
            let windowed: Vec<f32> = (0..512)
                .map(|n| sound[block * 256 + n] * window[n.min(511 - n)])
                .collect();
            let values: [f32; 256] = if short {
                let (first, second) = windowed.split_at(256);
                let (first, second) = (there(first, 0.0), there(second, 2.0));
                std::array::from_fn(|k| [&first, &second][k % 2][k / 2])
            } else {
                there(&windowed, 1.0).try_into().unwrap()
            };
            transform(&values, short, &mut rest, &mut out);
            if block > 0 {
                for n in 0..256 {
                    let apart = out[n] - sound[block * 256 + n];
                    assert!(apart.abs() < 1e-3, "block {block}, sample {n}: {apart}");
                }
            }
        }
    }
}
