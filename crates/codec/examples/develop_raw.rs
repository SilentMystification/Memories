//! Develops RAW files and says how long it takes and how close the result is to the
//! preview of the camera. With `MEMORIES_OUT`, writes both as PNG files into that folder:
//! `cargo run --profile quick -p memories-codec --example develop_raw -- photo.arw`

#![allow(clippy::disallowed_methods)]

use memories_codec::develop::{develop, develop_rgba, Sensor};
use memories_codec::image::{decode, Image};
use memories_codec::{encode, raw};
use std::io::Cursor;
use std::path::Path;
use std::time::Instant;

fn part(image: &Image, x: u32, y: u32, width: u32, height: u32) -> Image {
    let mut out = Image::new(width, height);
    for (row, to) in out.rgb.chunks_exact_mut(width as usize * 3).enumerate() {
        let start = ((y as usize + row) * image.width as usize + x as usize) * 3;
        to.copy_from_slice(&image.rgb[start..][..width as usize * 3]);
    }
    out
}

fn all_threads(count: usize, run: &(dyn Fn(usize) + Sync)) {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let next = || next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some(i) = Some(next()).filter(|i| *i < count) {
                    run(i);
                }
            });
        }
    });
}

fn main() {
    let folder = std::env::var_os("MEMORIES_OUT");
    for path in std::env::args().skip(1) {
        let file = std::fs::read(&path).unwrap();
        let name = Path::new(&path)
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let Some(sensor) = Sensor::read(&mut Cursor::new(&file)) else {
            println!("{name}: cannot be developed");
            continue;
        };
        let preview = raw::preview(&file);
        let given = preview.map(|preview| (preview, None));
        let size = sensor.size();
        let mut times = Vec::new();
        for longest in [size.0, size.0 / 2, size.0 / 4] {
            let start = Instant::now();
            develop_rgba(&sensor, &file, given, longest, &|| false, &all_threads).unwrap();
            times.push(start.elapsed().as_millis());
        }
        let whole = develop(&sensor, &file, given, size.0, &|| false).unwrap();
        println!("{name}: {size:?}, {times:?} ms for all, half and quarter");
        let Some(preview) = preview else { continue };
        let shown = decode(preview).unwrap();
        let small = whole.shrunk(shown.width, shown.height);
        let (a, b) = (small.shrunk(400, 268), shown.shrunk(400, 268));
        let mut mean = [0f64; 3];
        let mut apart = 0f64;
        for (a, b) in a
            .rgb
            .as_chunks::<3>()
            .0
            .iter()
            .zip(b.rgb.as_chunks::<3>().0)
        {
            for c in 0..3 {
                let d = a[c] as f64 - b[c] as f64;
                mean[c] += d;
                apart += d.abs();
            }
        }
        let count = a.rgb.len() as f64 / 3.0;
        println!(
            "{name}: shift {:.1?}, apart {:.1}",
            mean.map(|v| v / count),
            apart / count / 3.0
        );
        let Some(folder) = &folder else { continue };
        let save = |image: &Image, kind: &str| {
            let to = Path::new(folder).join(format!("{name}-{kind}.png"));
            std::fs::write(to, encode::png(image).unwrap()).unwrap();
        };
        let mut both = Image::new(1000, 334 * 2);
        both.rgb.clear();
        both.rgb.extend(shown.shrunk(1000, 668).rgb);
        both.rgb.extend(small.shrunk(1000, 668).rgb);
        both.height = 668 * 2;
        save(&both, "both");
        save(&part(&whole, size.0 / 2, size.1 / 2, 900, 700), "middle");
        save(&part(&whole, 0, 0, 900, 700), "corner");
        // The same places in the preview, for the geometry.
        let (w, h) = (shown.width / 5, shown.height / 5);
        let mut corners = Image::new(w * 2, h);
        let sides = [part(&shown, 0, 0, w, h), part(&small, 0, 0, w, h)];
        for (y, row) in corners.rgb.chunks_exact_mut(w as usize * 6).enumerate() {
            let half = w as usize * 3;
            row[..half].copy_from_slice(&sides[0].rgb[y * half..][..half]);
            row[half..].copy_from_slice(&sides[1].rgb[y * half..][..half]);
        }
        save(&corners, "corners");
    }
}
