//! Compares making thumbnails on each GPU with the processor.
//! Pass photo files as arguments, or none to use a synthetic 24 megapixel photo.
//!
//! cargo run --release -p memories-codec --example gpu_speed -- photos/*.jpg

use memories_codec::image;
use memories_codec::jpeg::gpu::Options;
use memories_codec::jpeg::thumbnail::{Photo, Thumbnailer};
use memories_codec::jpeg::{entropy::Scan, Header};
use memories_core::ThumbSize;
use memories_gpu::Gpu;
use memories_testkit::photo::{jpeg, JpegSpec};
use std::time::Instant;

const BATCH: usize = 16;
const ROUNDS: usize = 4;

fn main() {
    let mut files: Vec<Vec<u8>> = std::env::args()
        .skip(1)
        .filter_map(|name| std::fs::read(name).ok())
        .filter(|file| {
            Header::parse(file)
                .and_then(|h| Scan::new(&h, file))
                .is_ok()
        })
        .take(BATCH)
        .collect();
    if files.is_empty() {
        println!("No baseline JPEG files given, so this uses a synthetic one.");
        files.push(jpeg(&JpegSpec {
            width: 6000,
            height: 4000,
            ..Default::default()
        }));
    }
    let max = ThumbSize::DEFAULT_MAX;
    let sizes: Vec<Vec<(u32, u32)>> = files
        .iter()
        .map(|file| {
            let (w, h) = image::dimensions(file).expect("parsed above");
            let longest = w.max(h);
            max.ladder()
                .filter(|s| s.px() <= longest)
                .map(|s| s.fit(w, h))
                .collect()
        })
        .collect();

    let start = Instant::now();
    for (file, sizes) in files.iter().zip(&sizes) {
        let decoded = image::decode(file).expect("a readable photo");
        std::hint::black_box(image::thumbnails(&decoded, sizes, None));
    }
    let core = files.len() as f64 / start.elapsed().as_secs_f64();
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    println!(
        "Processor: {core:.1} photos/s per thread, at most {:.0} with {cores} threads",
        core * cores as f64
    );

    let start = Instant::now();
    let parsed: Vec<(Header, Scan)> = files
        .iter()
        .map(|file| {
            let header = Header::parse(file).expect("parsed above");
            let scan = Scan::new(&header, file).expect("parsed above");
            (header, scan)
        })
        .collect();
    let ms = start.elapsed().as_secs_f64() * 1e3 / files.len() as f64;
    println!("Preparing a photo for a GPU: {ms:.1} ms on one thread");

    let batch: Vec<Photo> = (0..BATCH)
        .map(|i| i % files.len())
        .map(|i| Photo {
            header: &parsed[i].0,
            scan: &parsed[i].1,
            orientation: 1,
            profile: None,
            sizes: &sizes[i],
        })
        .collect();
    for gpu in Gpu::all() {
        let note = if gpu.is_software() {
            " (software, so its speed means nothing)"
        } else {
            ""
        };
        println!("{} ({:?}){note}", gpu.info.name, gpu.info.backend);
        let thumbnailer = Thumbnailer::new(&gpu);
        for bits in [1024, 2048, 4096] {
            let options = Options {
                subsequence_bits: bits,
                ..Default::default()
            };
            let mut failed = 0;
            let mut run = || {
                let start = Instant::now();
                match thumbnailer.submit(&gpu, &batch, options) {
                    Ok(pending) => {
                        let results = pending.wait(&gpu).expect("the GPU still works");
                        failed = results.iter().filter(|r| r.is_err()).count();
                        Some(start.elapsed().as_secs_f64())
                    }
                    Err(_) => None,
                }
            };
            // The first run compiles shaders and is not counted.
            run();
            let Some(seconds) = (0..ROUNDS).map(|_| run()).sum::<Option<f64>>() else {
                println!("  {bits:4} bits: a batch of {BATCH} is too large for this GPU");
                continue;
            };
            let speed = (ROUNDS * BATCH) as f64 / seconds;
            println!(
                "  {bits:4} bits: {speed:.0} photos/s, {failed} of {BATCH} need the processor"
            );
        }
    }
}
