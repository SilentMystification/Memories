//! How long the large steps for one photo take on the processor, with one thread and with more.
//! Everything is made here, so that it can run anywhere.
//!
//! cargo run --release -p memories-codec --example stages

#![allow(clippy::disallowed_methods)]

use memories_codec::develop::{develop_rgba, Sensor};
use memories_codec::{edit, fuse, image::Image, stereo};
use memories_core::{Edit, KnownLens, Lens, Light};
use memories_scheduler::split;
use memories_testkit::{raw, Rng};
use std::io::Cursor;
use std::time::Instant;

/// Patches of color at many sizes, so that there is something to align and to match.
fn scene(width: u32, height: u32, moved: usize, light: f32) -> Image {
    let mut rng = Rng(11);
    let tables: Vec<Vec<[f32; 3]>> = (0..4)
        .map(|_| {
            (0..4096)
                .map(|_| std::array::from_fn(|_| rng.below(256) as f32))
                .collect()
        })
        .collect();
    let mut image = Image::new(width, height);
    let row = width as usize * 3;
    let rows: Vec<_> = image
        .rgb
        .chunks_mut(row)
        .map(std::sync::Mutex::new)
        .collect();
    split(16, rows.len(), &|y| {
        let mut row = rows[y].lock().unwrap();
        for (x, pixel) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let x = x + moved;
            let cell = |table: usize| {
                let size = 8 << (2 * table);
                tables[table][(x / size * 31 + y / size * 77) % 4096]
            };
            let all: [[f32; 3]; 4] = std::array::from_fn(cell);
            *pixel = std::array::from_fn(|c| {
                (all.iter().map(|own| own[c]).sum::<f32>() / 4.0 * light).min(255.0) as u8
            });
        }
    });
    drop(rows);
    image
}

/// The middle of three, in milliseconds.
fn time(mut run: impl FnMut()) -> f64 {
    let mut times: Vec<f64> = (0..3)
        .map(|_| {
            let begun = Instant::now();
            run();
            begun.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    times.sort_by(f64::total_cmp);
    times[1]
}

fn main() {
    let photo = scene(6000, 4000, 0, 1.0);
    let (w, h) = (6048usize, 4024usize);
    let color = |x: u32, y: u32| {
        let at = ((y * w as u32 + x) * 3) as usize % (photo.rgb.len() - 3);
        std::array::from_fn(|c| photo.rgb[at + c] as f32 / 300.0)
    };
    let file = raw::sony((w as u32, h as u32), raw::Stored::Blocks, &[], 1, color);
    let sensor = Sensor::read(&mut Cursor::new(&file)).expect("a file that can be developed");
    let light = Light {
        brightness: 30,
        contrast: 20,
        ..Default::default()
    };
    let known = KnownLens::new(
        [0.02, -0.01, 0.0],
        [0.2, 0.1, 0.0],
        [0.0, 0.0002, 0.0, 0.0, -0.0002, 0.0],
    );
    let lens = Lens {
        known,
        ..Default::default()
    };
    let edits = [
        (
            "light",
            Edit {
                light,
                ..Default::default()
            },
        ),
        (
            "light and angle",
            Edit {
                light,
                angle: 120,
                ..Default::default()
            },
        ),
        (
            "light, angle and lens",
            Edit {
                light,
                lens,
                angle: 120,
                ..Default::default()
            },
        ),
    ];
    let series = [0.5, 1.0, 1.8].map(|light| scene(6000, 4000, 0, light));
    let eyes = [0, 12].map(|moved| scene(2000, 1500, moved, 1.0));
    for threads in [1, 8, 16] {
        let run = |count: usize, run: &(dyn Fn(usize) + Sync)| split(threads, count, run);
        println!("{threads} threads:");
        for longest in [w as u32, w as u32 / 2] {
            let took = time(|| {
                develop_rgba(&sensor, &file, None, longest, &|| false, &run).unwrap();
            });
            println!("  develop 24 MP, {longest} wide: {took:.0} ms");
        }
        for (name, edit) in &edits {
            println!(
                "  {name}: {:.0} ms",
                time(|| drop(edit::apply(&photo, edit, &run)))
            );
        }
        println!(
            "  merge 3 of 24 MP: {:.0} ms",
            time(|| drop(fuse::fuse(&series, 1, &run).ok()))
        );
        println!(
            "  distances for 3D: {:.0} ms",
            time(|| drop(stereo::depth(&eyes[0], &eyes[1], &run).unwrap()))
        );
    }
}
