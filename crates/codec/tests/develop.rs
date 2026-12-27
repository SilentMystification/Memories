//! Developing sensor data, with files made for it.

use memories_codec::develop::{develop, develop_rgba, is_worth, worthy, Sensor};
use memories_codec::encode;
use memories_codec::image::{Error, Image};
use memories_testkit::raw::{sony, Stored, SONY_LENS};
use memories_testkit::Rng;
use std::io::Cursor;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// As the program does it, with more parts at once than processors.
fn four_threads(count: usize, run: &(dyn Fn(usize) + Sync)) {
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while let Some(i) = Some(next.fetch_add(1, Relaxed)).filter(|i| *i < count) {
                    run(i);
                }
            });
        }
    });
}

const SIZE: (u32, u32) = (640, 416);

/// Two gray areas, a red and a blue one, with sharp edges.
fn scene(x: u32, y: u32) -> [f32; 3] {
    match (x < SIZE.0 / 2, y < SIZE.1 / 2) {
        (true, true) => [0.5; 3],
        (false, true) => [0.1; 3],
        (true, false) => [0.5, 0.12, 0.1],
        (false, false) => [0.1, 0.14, 0.5],
    }
}

fn srgb(light: f32) -> u8 {
    let v = match light <= 0.003_130_8 {
        true => light * 12.92,
        false => 1.055 * light.powf(1.0 / 2.4) - 0.055,
    };
    (v * 255.0).round() as u8
}

/// What the camera makes of the scene, four times smaller.
fn preview(brighter: f32) -> Vec<u8> {
    let (width, height) = (SIZE.0 / 4, SIZE.1 / 4);
    let mut out = Image::new(width, height);
    for (i, pixel) in out.rgb.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let (x, y) = (i as u32 % width, i as u32 / width);
        *pixel = scene(x * 4 + 2, y * 4 + 2).map(|light| srgb((light * brighter).min(1.0)));
    }
    encode::jpeg(&out, 95, None).unwrap()
}

fn file(stored: Stored) -> Vec<u8> {
    sony(SIZE, stored, &preview(1.0), 1, scene)
}

fn read(file: &[u8]) -> Sensor {
    Sensor::read(&mut Cursor::new(file)).expect("sensor data")
}

/// Mean color of an area of 40 by 40 pixels, in a picture of any size.
fn area(image: &Image, x: f32, y: f32) -> [f32; 3] {
    let at = |share: f32, side: u32| (share * side as f32) as u32;
    let half = image.width / 32;
    let (x, y) = (at(x, image.width), at(y, image.height));
    let mut sum = [0.0; 3];
    for row in y - half..y + half {
        for column in x - half..x + half {
            let i = (row * image.width + column) as usize * 3;
            (0..3).for_each(|c| sum[c] += image.rgb[i + c] as f32);
        }
    }
    sum.map(|sum| sum / (4 * half * half) as f32)
}

#[test]
fn the_size_is_that_of_the_photo() {
    for stored in [Stored::Blocks, Stored::Plain] {
        let file = file(stored);
        assert_eq!(read(&file).size(), SIZE);
        assert!(worthy(&mut Cursor::new(&file), (160, 104)).is_some());
        assert!(worthy(&mut Cursor::new(&file), (600, 390)).is_none());
    }
    assert!(is_worth((6000, 4000), (1616, 1080)) && !is_worth((6000, 4000), (6000, 4000)));
}

#[test]
fn it_looks_like_the_preview_at_every_size() {
    for stored in [Stored::Blocks, Stored::Plain] {
        for brighter in [1.0, 1.6] {
            let file = sony(SIZE, stored, &preview(brighter), 1, scene);
            let sensor = read(&file);
            let jpeg = preview(brighter);
            for (longest, width) in [(u32::MAX, 640), (320, 320), (200, 320), (100, 160)] {
                let never = || false;
                let made = develop(&sensor, &file, Some((&jpeg, None)), longest, &never);
                let made = made.unwrap();
                assert_eq!((made.width, made.height), (width, width * 416 / 640));
                for (x, y) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                    let light = scene(at(x, SIZE.0), at(y, SIZE.1));
                    let expected = light.map(|v| srgb((v * brighter).min(1.0)) as f32);
                    let found = area(&made, x, y);
                    let far = (0..3).map(|c| (found[c] - expected[c]).abs());
                    let far = far.fold(0.0, f32::max);
                    assert!(
                        far < 12.0,
                        "{stored:?} {longest} at {x} {y}: {found:?}, not {expected:?}"
                    );
                }
            }
        }
    }
}

fn at(share: f32, side: u32) -> u32 {
    (share * side as f32) as u32
}

#[test]
fn edges_are_sharp_and_at_their_place() {
    let file = file(Stored::Plain);
    let made = develop(&read(&file), &file, None, u32::MAX, &|| false).unwrap();
    let green = |x: u32| made.rgb[((100 * made.width + x) * 3 + 1) as usize] as i32;
    let (bright, dark) = (green(200), green(440));
    assert!(bright > dark + 40, "{bright} and {dark}");
    let middle = (bright + dark) / 2;
    let edge = (200..440).find(|x| green(*x) < middle).unwrap();
    assert!(edge.abs_diff(320) <= 1, "the edge is at {edge}");
    let soft =
        (300..340).filter(|x| (green(*x) - bright).abs() > 6 && (green(*x) - dark).abs() > 6);
    assert!(soft.count() <= 4);
    // Gray stays gray, also at the edge.
    for x in 280..360 {
        let i = ((100 * made.width + x) * 3) as usize;
        let [r, g, b] = [0, 1, 2].map(|c| made.rgb[i + c] as i32);
        assert!((r - g).abs() < 30 && (b - g).abs() < 30, "{x}: {r} {g} {b}");
    }
}

/// The lens has moved what is far from the middle, which is undone.
#[test]
fn what_the_lens_has_bent_is_straightened() {
    let plain = file(Stored::Plain);
    let made = |file: &[u8]| develop(&read(file), file, None, u32::MAX, &|| false).unwrap();
    let before = made(&plain);
    let mut bent = plain.clone();
    for i in 0..16i16 {
        let value = -i * 60;
        bent[SONY_LENS + i as usize * 2..][..2].copy_from_slice(&value.to_le_bytes());
    }
    let after = made(&bent);
    assert_eq!((after.width, after.height), SIZE);
    // The line through the middle stays, whatever the lens does.
    let edge = |image: &Image, y: u32| {
        let red = |x: u32| image.rgb[((y * image.width + x) * 3) as usize] as i32;
        let middle = (red(200) + red(440)) / 2;
        (200..440).find(|x| red(*x) < middle).unwrap()
    };
    for y in [60, 100, 350] {
        assert!(edge(&after, y).abs_diff(edge(&before, y)) <= 1, "{y}");
    }
}

#[test]
fn both_kinds_of_pixels_are_the_same() {
    let file = file(Stored::Blocks);
    let sensor = read(&file);
    let three = develop(&sensor, &file, None, 320, &|| false).unwrap();
    let four = develop_rgba(&sensor, &file, None, 320, &|| false, &four_threads).unwrap();
    assert_eq!((three.width, three.height), (four.width, four.height));
    let same = three.rgb.chunks(3).zip(four.pixels.chunks(4));
    assert!(same.into_iter().all(|(a, b)| a == &b[..3] && b[3] == 255));
}

#[test]
fn it_ends_soon_when_it_is_not_needed_any_more() {
    let file = file(Stored::Blocks);
    let sensor = read(&file);
    for after in [0, 1, 3] {
        let asked = AtomicUsize::new(0);
        let stop = || asked.fetch_add(1, Relaxed) >= after;
        let made = develop(&sensor, &file, None, u32::MAX, &stop);
        assert!(matches!(made, Err(Error::Stopped)));
        // Each of the others is only asked.
        assert!(asked.load(Relaxed) <= after + 40);
    }
}

/// Whatever is in the file: an error or a picture of the size it says, but no panic, and
/// not more memory than a photo of that size needs.
#[test]
fn damaged_files_do_no_harm() {
    let mut rng = Rng(5);
    let jpeg = preview(1.0);
    let whole = [Stored::Blocks, Stored::Plain].map(file);
    let mut developed = 0;
    for round in 0..400 {
        let mut file = whole[round % 2].clone();
        // Most of it is in the directories, where it can change the size and the lens.
        for _ in 0..1 + rng.below(4) {
            let end = if round % 4 < 3 {
                840
            } else {
                file.len() as u64
            };
            let at = rng.below(end) as usize;
            file[at] = rng.next_u64() as u8;
        }
        if round % 10 == 0 {
            file.truncate(rng.below(file.len() as u64) as usize);
        }
        let Some(sensor) = Sensor::read(&mut Cursor::new(&file)) else {
            continue;
        };
        let (width, height) = sensor.size();
        assert!(width as u64 * height as u64 <= 256 << 20);
        for longest in [100, u32::MAX] {
            let made = develop(&sensor, &file, Some((&jpeg, None)), longest, &|| false);
            if let Ok(made) = made {
                assert_eq!(made.rgb.len(), (made.width * made.height * 3) as usize);
                developed += 1;
            }
        }
    }
    assert!(developed > 100, "{developed}");
}
