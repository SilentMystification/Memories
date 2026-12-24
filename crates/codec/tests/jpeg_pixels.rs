//! Checks our coefficients against zune-jpeg, an unrelated decoder, by turning
//! them into pixels with a textbook inverse DCT.

use memories_codec::jpeg::{entropy, Header};
use memories_testkit::photo::{jpeg, JpegSpec, Sampling};
use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
use zune_jpeg::JpegDecoder;

/// Row-major position of each zigzag index, derived rather than copied.
fn zigzag() -> [usize; 64] {
    let mut order: Vec<usize> = (0..64).collect();
    order.sort_by_key(|&i| {
        let (x, y) = (i % 8, i / 8);
        // Even diagonals run up and to the right, odd ones down and to the left.
        (x + y, if (x + y) % 2 == 0 { x } else { y })
    });
    order.try_into().unwrap()
}

fn idct(coefficients: &[f32; 64], cosines: &[[f32; 8]; 8]) -> [f32; 64] {
    let mut rows = [0.0; 64];
    for v in 0..8 {
        for x in 0..8 {
            rows[v * 8 + x] = (0..8)
                .map(|u| coefficients[v * 8 + u] * cosines[x][u])
                .sum::<f32>();
        }
    }
    std::array::from_fn(|i| {
        (0..8)
            .map(|v| rows[v * 8 + i % 8] * cosines[i / 8][v])
            .sum::<f32>()
            + 128.0
    })
}

struct Plane {
    stride: usize,
    pixels: Vec<f32>,
    /// Image pixels per sample.
    scale: (usize, usize),
}

fn planes(file: &[u8]) -> (Header, Vec<Plane>) {
    let header = Header::parse(file).unwrap();
    let scan = entropy::Scan::new(&header, file).unwrap();
    let blocks = entropy::decode(&header, &scan, 256).unwrap().blocks;
    let order = zigzag();
    let cosines: [[f32; 8]; 8] = std::array::from_fn(|x| {
        std::array::from_fn(|u| {
            let c = if u == 0 { 0.5f32.sqrt() } else { 1.0 };
            let angle = (2 * x + 1) as f32 * u as f32 * std::f32::consts::PI / 16.0;
            0.5 * c * angle.cos()
        })
    });
    let (mcus_x, mcus_y) = header.mcus();
    let (mcus_x, mcus_y) = (mcus_x as usize, mcus_y as usize);
    let max_h = header.components.iter().map(|c| c.h).max().unwrap() as usize;
    let max_v = header.components.iter().map(|c| c.v).max().unwrap() as usize;
    let per_mcu = header.blocks_per_mcu() as usize;

    let mut first = 0;
    let mut out = Vec::new();
    for c in &header.components {
        let (h, v) = (c.h as usize, c.v as usize);
        let quant = header.quant[c.quant as usize].unwrap();
        let stride = mcus_x * h * 8;
        let mut pixels = vec![0.0; stride * mcus_y * v * 8];
        for mcu in 0..mcus_x * mcus_y {
            for b in 0..h * v {
                let block = &blocks[mcu * per_mcu + first + b];
                let mut coefficients = [0.0; 64];
                for (i, &position) in order.iter().enumerate() {
                    coefficients[position] = block[i] as f32 * quant[i] as f32;
                }
                let left = (mcu % mcus_x * h + b % h) * 8;
                let top = (mcu / mcus_x * v + b / h) * 8;
                for (i, value) in idct(&coefficients, &cosines).into_iter().enumerate() {
                    pixels[(top + i / 8) * stride + left + i % 8] = value.clamp(0.0, 255.0);
                }
            }
        }
        first += h * v;
        out.push(Plane {
            stride,
            pixels,
            scale: (max_h / h, max_v / v),
        });
    }
    (header, out)
}

/// Largest and mean difference per component, after averaging the reference
/// over the area of each of our samples.
fn compare(spec: &JpegSpec) -> Vec<(f32, f32)> {
    let file = jpeg(spec);
    let (header, planes) = planes(&file);
    let count = planes.len();
    let space = if count == 1 {
        ColorSpace::Luma
    } else {
        ColorSpace::YCbCr
    };
    let options = DecoderOptions::default().jpeg_set_out_colorspace(space);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(&file), options);
    let reference = decoder.decode().unwrap();
    let (width, height) = (header.width as usize, header.height as usize);
    assert_eq!(reference.len(), width * height * count);

    planes
        .iter()
        .enumerate()
        .map(|(c, plane)| {
            let (sx, sy) = plane.scale;
            let (mut largest, mut total, mut samples) = (0f32, 0.0, 0);
            // Whole samples only: decoders differ in how they pad the edges.
            for y in 0..height / sy {
                for x in 0..width / sx {
                    let mut sum = 0.0;
                    for dy in 0..sy {
                        for dx in 0..sx {
                            let i = (y * sy + dy) * width + x * sx + dx;
                            sum += reference[i * count + c] as f32;
                        }
                    }
                    let ours = plane.pixels[y * plane.stride + x];
                    let error = (sum / (sx * sy) as f32 - ours).abs();
                    largest = largest.max(error);
                    total += error;
                    samples += 1;
                }
            }
            (largest, total / samples as f32)
        })
        .collect()
}

#[test]
fn pixels_match_an_independent_decoder() {
    for sampling in [
        Sampling::S444,
        Sampling::S422,
        Sampling::S420,
        Sampling::Gray,
    ] {
        for (width, height) in [(64, 64), (201, 133), (640, 480)] {
            for quality in [35, 90, 100] {
                for restart_interval in [0, 7] {
                    let errors = compare(&JpegSpec {
                        width,
                        height,
                        quality,
                        sampling,
                        restart_interval,
                        ..Default::default()
                    });
                    let name = format!(
                        "{sampling:?} {width}x{height} q{quality} r{restart_interval}: {errors:?}"
                    );
                    let subsampled = matches!(sampling, Sampling::S422 | Sampling::S420);
                    for (c, (largest, mean)) in errors.into_iter().enumerate() {
                        if c > 0 && subsampled {
                            // The reference smooths chroma while enlarging it.
                            assert!(mean < 2.0, "{name}");
                        } else {
                            // Rounding in an integer inverse DCT.
                            assert!(largest <= 2.0 && mean < 0.6, "{name}");
                        }
                    }
                }
            }
        }
    }
}

/// Run with: cargo test --release -p memories-codec --test jpeg_pixels -- --ignored --nocapture
#[test]
#[ignore = "measurement"]
fn measure_thumbnails_of_a_24_megapixel_photo() {
    let file = jpeg(&JpegSpec {
        width: 6000,
        height: 4000,
        ..Default::default()
    });
    println!("file: {} MB", file.len() >> 20);
    let max = memories_core::ThumbSize::DEFAULT_MAX;
    let sizes: Vec<_> = max.ladder().map(|s| s.fit(6000, 4000)).collect();
    for _ in 0..3 {
        let start = std::time::Instant::now();
        let image = memories_codec::image::decode(&file).unwrap();
        let decoded = start.elapsed();
        let thumbs = memories_codec::image::thumbnails(&image, &sizes, None);
        println!(
            "decode {decoded:?}, resize and compress {:?}",
            start.elapsed() - decoded
        );
        assert_eq!(thumbs.len(), 7);
    }
}
