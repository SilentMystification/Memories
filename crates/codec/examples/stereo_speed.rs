//! How long it takes to find out the distances in pictures for 3D, on one thread.
//!
//! ```text
//! cargo run --release -p memories-codec --example stereo_speed -- [--maps FOLDER] PHOTO.MPO ...
//! ```
//!
//! With `--maps`, it also writes what it has found as pictures, in which near is bright.

use memories_codec::{image, mpo, stereo};
use std::path::{Path, PathBuf};
use std::time::Instant;

fn main() {
    let mut files: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
    let mut maps = None;
    if files
        .first()
        .is_some_and(|first| first == Path::new("--maps"))
        && files.len() > 1
    {
        maps = files.drain(..2).nth(1);
    }
    for path in files {
        let name = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let file = std::fs::read(&path).expect("the file can be read");
        let eyes = match mpo::eyes(&file) {
            Ok(eyes) => eyes.map(image::decode),
            Err(error) => {
                println!("{name}: {error}");
                continue;
            }
        };
        let [Ok(left), Ok(right)] = eyes else {
            println!("{name}: damaged");
            continue;
        };
        let mut fastest = f64::MAX;
        let mut found = None;
        for _ in 0..5 {
            let start = Instant::now();
            found = stereo::depth(&left, &right, &|count, run| (0..count).for_each(run));
            fastest = fastest.min(start.elapsed().as_secs_f64() * 1000.0);
        }
        let Some(depth) = found else {
            println!("{name}: too small");
            continue;
        };
        println!(
            "{name}: {}x{}, map {}x{}, {fastest:.0} ms, disparity {:.3} to {:.3}, subject {:.3}, \
             gain {:.2?}, skew {:.4?}",
            left.width,
            left.height,
            depth.width,
            depth.height,
            depth.range[0],
            depth.range[1],
            depth.subject,
            depth.gain,
            depth.skew
        );
        let Some(folder) = &maps else { continue };
        let [low, high] = depth.range;
        let gray = |d: &f32| [((d - low) / (high - low).max(1e-6) * 255.0) as u8; 3];
        for (eye, map) in ["left", "right"].iter().zip(&depth.eyes) {
            let out = std::fs::File::create(folder.join(format!("{name}-{eye}.png")));
            let mut encoder = png::Encoder::new(out.expect("a file"), depth.width, depth.height);
            encoder.set_color(png::ColorType::Rgb);
            let pixels: Vec<u8> = map.iter().flat_map(gray).collect();
            let mut writer = encoder.write_header().expect("a PNG");
            writer.write_image_data(&pixels).expect("a PNG");
        }
    }
}
