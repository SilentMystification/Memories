//! How long the steps of loading one original take, on one thread.
//!
//! "direct" is what the app does: decoding into the form that the GPU takes,
//! which drawing then turns. The other columns are the steps that this replaced
//! and, for "rgb", still what thumbnails start from.
//!
//! ```text
//! cargo run --release -p memories-codec --example load_speed -- [PHOTO.jpg ...]
//! ```
//!
//! Without files it makes synthetic ones of 24 and 60 megapixels.

use memories_codec::image::{self, Image};
use memories_testkit::photo::{jpeg, JpegSpec};
use std::hint::black_box;
use std::time::Instant;

const RUNS: usize = 5;

/// Milliseconds of the fastest of a few runs, and what the last one made.
fn best<T>(mut run: impl FnMut() -> T) -> (f64, T) {
    let mut fastest = f64::MAX;
    let mut made = None;
    for _ in 0..RUNS {
        let start = Instant::now();
        let result = black_box(run());
        fastest = fastest.min(start.elapsed().as_secs_f64() * 1000.0);
        made = Some(result);
    }
    (fastest, made.expect("at least one run"))
}

fn rgba(image: &Image) -> Vec<u8> {
    let pixels = image.rgb.as_chunks::<3>().0.iter();
    pixels.flat_map(|p| [p[0], p[1], p[2], 255]).collect()
}

fn measure(name: &str, file: &[u8]) {
    let Some((width, height)) = image::dimensions(file) else {
        return println!("{name}: not a picture that can be read");
    };
    println!(
        "{name}: {width}x{height}, {:.1} MB",
        file.len() as f64 / 1e6
    );
    println!("  size      direct     rgb    copy    RGBA  rotate by 6   (ms, best of {RUNS})");
    for (label, divisor) in [("full", 1), ("1/2", 2), ("1/4", 4)] {
        let longest = width.max(height) / divisor;
        let (direct, _) = best(|| image::decode_rgba(file, longest));
        let (decode, decoded) = best(|| image::decode_reduced(file, longest));
        let Ok(decoded) = decoded else {
            return println!("  cannot be decoded");
        };
        let (copy, _) = best(|| decoded.shrunk(decoded.width, decoded.height));
        let (convert, _) = best(|| rgba(&decoded));
        // Without the copy that each run needs.
        let (cloned, _) = best(|| decoded.clone());
        let (rotate, _) = best(|| decoded.clone().oriented(6));
        println!(
            "  {label:<6}{direct:>10.0}{decode:>8.0}{copy:>8.0}{convert:>8.0}{:>13.0}",
            (rotate - cloned).max(0.0)
        );
    }
}

fn main() {
    let files: Vec<_> = std::env::args_os().skip(1).collect();
    for path in &files {
        let name = std::path::Path::new(path).display().to_string();
        match std::fs::read(path) {
            Ok(file) => measure(&name, &file),
            Err(error) => println!("{name}: {error}"),
        }
    }
    if files.is_empty() {
        for (width, height) in [(6000, 4000), (9504, 6336)] {
            let file = jpeg(&JpegSpec {
                width,
                height,
                ..Default::default()
            });
            measure("synthetic", &file);
        }
    }
}
