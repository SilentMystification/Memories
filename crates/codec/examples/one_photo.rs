//! How long one photo takes on all processor cores, against one core.
//!
//! ```text
//! cargo run --profile quick -p memories-codec --example one_photo -- PHOTO.jpg ...
//! ```

use memories_codec::{image, jpeg::cpu};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

fn on(threads: usize) -> impl Fn(usize, &(dyn Fn(usize) + Sync)) {
    move |count, run| {
        let next = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..threads.min(count) {
                scope.spawn(|| loop {
                    match next.fetch_add(1, Relaxed) {
                        i if i < count => run(i),
                        _ => return,
                    }
                });
            }
        });
    }
}

fn best<T>(mut run: impl FnMut() -> T) -> (f64, T) {
    let mut times: Vec<(f64, T)> = (0..5)
        .map(|_| {
            let start = Instant::now();
            let out = run();
            (start.elapsed().as_secs_f64() * 1000.0, out)
        })
        .collect();
    times.sort_by(|a, b| a.0.total_cmp(&b.0));
    times.swap_remove(0)
}

fn main() {
    println!("ms, best of 5: today, then the new one on 1, 4, 8, 16 threads; difference");
    for path in std::env::args_os().skip(1) {
        let Ok(file) = std::fs::read(&path) else {
            continue;
        };
        let Some((width, height)) = image::dimensions(&file) else {
            continue;
        };
        for divisor in [1, 2, 4] {
            let longest = width.max(height) / divisor;
            let (old, before) = best(|| image::decode_rgba(&file, longest));
            let mut line = format!("{width}x{height} /{divisor}: {old:6.1} |");
            let mut made = None;
            for threads in [1, 4, 8, 16] {
                let split = on(threads);
                let (new, result) = best(|| cpu::decode(&file, divisor, &split));
                line += &format!(" {new:6.1}");
                made = Some(result);
            }
            line += &match (made, before) {
                (Some(Ok((w, h, new))), Ok(old)) if (w, h) == (old.width, old.height) => {
                    let sum: u64 = new
                        .iter()
                        .zip(&old.pixels)
                        .map(|(a, b)| a.abs_diff(*b) as u64)
                        .sum();
                    let mean =
                        |p: &[u8]| p.iter().map(|v| *v as u64).sum::<u64>() as f64 / p.len() as f64;
                    format!(
                        " | differs by {:.2}, mean {:.2}",
                        sum as f64 / new.len() as f64,
                        mean(&new) - mean(&old.pixels)
                    )
                }
                (Some(Err(error)), _) => format!(" | {error}"),
                (Some(Ok((w, h, _))), Ok(old)) => {
                    format!(" | {w}x{h} and not {}x{}", old.width, old.height)
                }
                _ => " | ?".into(),
            };
            println!("{line}");
        }
    }
}
