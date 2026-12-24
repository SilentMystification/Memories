//! How many synchronization passes JPEGs need, which decides GPU decoding cost.
//! Pass photo files as arguments, or none to use synthetic images.
//!
//! cargo run --release -p memories-codec --example sync_passes -- photo.jpg

use memories_codec::jpeg::{entropy, Header};
use memories_testkit::photo::{jpeg, JpegSpec, Sampling};

const SIZES: [u32; 5] = [256, 512, 1024, 2048, 4096];

fn main() {
    println!("{:32} {:>9} {SIZES:?} bits", "file", "KB");
    let files: Vec<String> = std::env::args().skip(1).collect();
    for name in &files {
        match std::fs::read(name) {
            Ok(file) => report(name, &file),
            Err(error) => println!("{name:32} {error}"),
        }
    }
    if files.is_empty() {
        for sampling in [
            Sampling::S444,
            Sampling::S422,
            Sampling::S420,
            Sampling::Gray,
        ] {
            for quality in [50, 80, 95] {
                let file = jpeg(&JpegSpec {
                    width: 1500,
                    height: 1000,
                    quality,
                    sampling,
                    ..Default::default()
                });
                report(&format!("synthetic {sampling:?} quality {quality}"), &file);
            }
        }
    }
}

fn report(name: &str, file: &[u8]) {
    let passes = Header::parse(file).and_then(|header| {
        let scan = entropy::Scan::new(&header, file)?;
        SIZES
            .into_iter()
            .map(|bits| Ok(entropy::decode(&header, &scan, bits)?.sync_passes))
            .collect::<Result<Vec<_>, _>>()
    });
    match passes {
        Ok(passes) => println!("{name:32} {:9} {passes:?}", file.len() / 1024),
        Err(error) => println!("{name:32} {:9} {error}", file.len() / 1024),
    }
}
