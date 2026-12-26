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
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

const BATCH: usize = 16;
const ROUNDS: usize = 4;
/// For each measurement with all threads.
const LONG: Duration = Duration::from_secs(5);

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
        // As the app does it: no larger than the largest thumbnail needs.
        let decoded = image::decode_reduced(file, max.px()).expect("a readable photo");
        std::hint::black_box(image::thumbnails(&decoded, sizes, None));
    }
    let core = files.len() as f64 / start.elapsed().as_secs_f64();
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    // Threads share the memory and the units of a core, so they are not `cores` times as
    // fast as one.
    let one = |i: usize| {
        let i = i % files.len();
        let decoded = image::decode_reduced(&files[i], max.px()).expect("a readable photo");
        std::hint::black_box(image::thumbnails(&decoded, &sizes[i], None));
    };
    // Photos per second of these threads, while something else runs beside them.
    let together = |threads: usize, beside: &mut dyn FnMut(&AtomicBool)| {
        let (stop, done) = (AtomicBool::new(false), AtomicUsize::new(0));
        let start = Instant::now();
        std::thread::scope(|scope| {
            for thread in 0..threads {
                let (stop, done) = (&stop, &done);
                scope.spawn(move || {
                    for i in thread.. {
                        if stop.load(Relaxed) {
                            break;
                        }
                        one(i);
                        done.fetch_add(1, Relaxed);
                    }
                });
            }
            beside(&stop);
            stop.store(true, Relaxed);
        });
        done.load(Relaxed) as f64 / start.elapsed().as_secs_f64()
    };
    let all = together(cores, &mut |_| std::thread::sleep(LONG));
    println!("Processor: {core:.1} photos/s with one thread, {all:.0} with {cores}");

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
    let gpus = Gpu::all();
    let gpus_are_software = gpus.iter().all(Gpu::is_software);
    for gpu in gpus {
        let note = if gpu.is_software() {
            " (software, so its speed means nothing)"
        } else {
            ""
        };
        println!("{} ({:?}){note}", gpu.info.name, gpu.info.backend);
        // Takes all processor cores for a long time, for a number that means nothing.
        if gpu.is_software() && !gpus_are_software {
            continue;
        }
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
        // Two threads prepare batches for it and wait.
        let made = AtomicUsize::new(0);
        let start = Instant::now();
        let processor = together(cores.saturating_sub(2).max(1), &mut |_| {
            std::thread::scope(|scope| {
                for _ in 0..2 {
                    scope.spawn(|| {
                        while start.elapsed() < LONG {
                            let options = Options::default();
                            let again: Vec<(Header, Scan)> = (0..BATCH)
                                .map(|i| {
                                    let file = &files[i % files.len()];
                                    let header = Header::parse(file).expect("parsed above");
                                    let scan = Scan::new(&header, file).expect("parsed above");
                                    (header, scan)
                                })
                                .collect();
                            let batch: Vec<Photo> = again
                                .iter()
                                .zip(&batch)
                                .map(|((header, scan), photo)| Photo {
                                    header,
                                    scan,
                                    ..*photo
                                })
                                .collect();
                            let Ok(pending) = thumbnailer.submit(&gpu, &batch, options) else {
                                return;
                            };
                            let results = pending.wait(&gpu).expect("the GPU still works");
                            made.fetch_add(results.iter().filter(|r| r.is_ok()).count(), Relaxed);
                        }
                    });
                }
            });
        });
        let gpu = made.load(Relaxed) as f64 / start.elapsed().as_secs_f64();
        println!(
            "  Together: {:.0} photos/s, {gpu:.0} of them by the GPU",
            processor + gpu
        );
    }
}
