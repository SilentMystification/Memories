//! How long it takes to decode HEIC photos, with one thread and with more:
//! `cargo run --profile quick -p memories-codec --example heic_speed -- PHOTO.heic...`
//! The files are only read.

use memories_codec::color::Profile;
use memories_codec::image::{decode_heic_with, Rgba};
use std::time::Instant;

fn main() {
    let all = std::thread::available_parallelism().map_or(1, |n| n.get());
    for name in std::env::args().skip(1) {
        let file = std::fs::read(&name).expect("the file can be read");
        let mut before = None;
        for threads in [1, 2, 4, 8, 16].into_iter().filter(|n| *n <= all) {
            // The best of three.
            let times = (0..3).map(|_| {
                let start = Instant::now();
                let image = decode_heic_with(&file, threads).expect("a HEIC photo");
                let time = start.elapsed();
                if let Some(before) = &before {
                    assert!(*before == image, "each number of threads gives the same");
                }
                before = Some(image);
                time
            });
            println!("{name}: {:?} with {threads} threads", times.min().unwrap());
        }
        let mut rgba = Rgba::from(before.as_ref().unwrap());
        println!("  {}x{}", rgba.width, rgba.height);
        if let Some(profile) = Profile::embedded(&file) {
            let start = Instant::now();
            profile.apply_rgba(&mut rgba);
            println!("  colors on one thread {:?}", start.elapsed());
        }
    }
}
