//! Copies made the way people make them, against pictures that only look alike.

use jpeg_encoder::{ColorType, Encoder};
use memories_codec::{bc1, image, image::Image};
use memories_duplicates::{candidates, same_picture, Fingerprint};
use memories_testkit::Rng;

/// A scene of soft shapes in front of a gradient, unlike any other seed.
fn scene(seed: u64, width: u32, height: u32) -> Image {
    let mut rng = Rng(seed);
    let mut number = |low: f32, high: f32| low + (high - low) * rng.below(10_000) as f32 / 1e4;
    let sky: [[f32; 3]; 2] = [0; 2].map(|_| [0; 3].map(|_| number(30.0, 220.0)));
    let shapes: Vec<[f32; 6]> = (0..25)
        .map(|_| {
            let [x, y, r] = [number(0.0, 1.0), number(0.0, 1.0), number(0.03, 0.2)];
            [
                x,
                y,
                r,
                number(0.0, 255.0),
                number(0.0, 255.0),
                number(0.0, 255.0),
            ]
        })
        .collect();
    draw(&sky, &shapes, width, height)
}

fn draw(sky: &[[f32; 3]; 2], shapes: &[[f32; 6]], width: u32, height: u32) -> Image {
    let mut out = Image::new(width, height);
    for (i, pixel) in out.rgb.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let x = (i as u32 % width) as f32 / width as f32;
        let y = (i as u32 / width) as f32 / height as f32;
        let mut color: [f32; 3] = std::array::from_fn(|c| sky[0][c] * (1.0 - y) + sky[1][c] * y);
        for s in shapes {
            let inside = ((s[2] - (x - s[0]).hypot(y - s[1])) * 40.0).clamp(0.0, 1.0);
            for c in 0..3 {
                color[c] += (s[3 + c] - color[c]) * inside;
            }
        }
        // Some texture.
        let grain = ((x * 311.0).sin() * (y * 277.0).sin()) * 8.0;
        for c in 0..3 {
            pixel[c] = (color[c] + grain).clamp(0.0, 255.0) as u8;
        }
    }
    out
}

fn recompressed(image: &Image, quality: u8) -> Image {
    let mut file = Vec::new();
    Encoder::new(&mut file, quality)
        .encode(
            &image.rgb,
            image.width as u16,
            image.height as u16,
            ColorType::Rgb,
        )
        .unwrap();
    image::decode(&file).unwrap()
}

/// What the thumbnail database returns for the longest side `px`.
fn thumb(image: &Image, px: u32) -> Image {
    let longest = image.width.max(image.height);
    let px = px.min(longest);
    let side = |s: u32| ((s * px + longest / 2) / longest).max(1);
    let (w, h) = (side(image.width), side(image.height));
    bc1::decode(&bc1::encode(&image.shrunk(w, h)), w, h)
}

fn is_copy(a: &Image, b: &Image) -> bool {
    let prints = [a, b].map(|i| Fingerprint::new(&thumb(i, 32)));
    !candidates(&prints).is_empty() && same_picture(&thumb(a, 256), &thumb(b, 256))
}

#[test]
fn recognizes_resized_and_recompressed_copies() {
    for_scenes(|seed| {
        let (w, h) = if seed % 2 == 0 {
            (1200, 800)
        } else {
            (750, 1000)
        };
        let original = scene(seed, w, h);
        let copies = [
            ("quality 90", recompressed(&original, 90)),
            ("quality 50", recompressed(&original, 50)),
            ("half", original.shrunk(w / 2, h / 2)),
            (
                "small, quality 70",
                recompressed(&original.shrunk(w / 3, h / 3), 70),
            ),
            (
                "twice",
                recompressed(
                    &recompressed(&original, 80).shrunk(w * 3 / 4, h * 3 / 4),
                    60,
                ),
            ),
        ];
        for (name, copy) in &copies {
            assert!(is_copy(&original, copy), "scene {seed}: {name}");
        }
    });
}

#[test]
fn pictures_that_look_alike_are_not_copies() {
    for_scenes(|seed| {
        let mut rng = Rng(77 + seed * 1000);
        let sky = [[60.0, 90.0, 160.0 + seed as f32], [200.0, 190.0, 150.0]];
        let shapes: Vec<[f32; 6]> = (0..20)
            .map(|_| {
                let mut n = |scale: f32| rng.below(1000) as f32 / 1000.0 * scale;
                [n(1.0), n(1.0), 0.03 + n(0.15), n(255.0), n(255.0), n(255.0)]
            })
            .collect();
        let first = draw(&sky, &shapes, 1200, 800);
        // The next shot of a burst: one subject has moved by 4% of the width.
        let mut moved = shapes.clone();
        let subject = moved.last_mut().unwrap();
        (subject[0], subject[1], subject[2]) = (0.5, 0.5, 0.1);
        let mut later = moved.clone();
        later.last_mut().unwrap()[0] += 0.04;
        // A color clearly unlike its surroundings.
        for list in [&mut moved, &mut later] {
            list.last_mut().unwrap()[3..].copy_from_slice(&[255.0, 20.0, 20.0]);
        }
        let (a, b) = (draw(&sky, &moved, 1200, 800), draw(&sky, &later, 1200, 800));
        assert!(!is_copy(&a, &b), "burst {seed}");
        assert!(!is_copy(&first, &scene(seed + 500, 1200, 800)));
        // The camera itself moved a little.
        let shifted: Vec<[f32; 6]> = shapes
            .iter()
            .map(|s| [s[0] + 0.02, s[1], s[2], s[3], s[4], s[5]])
            .collect();
        assert!(
            !is_copy(&first, &draw(&sky, &shifted, 1200, 800)),
            "pan {seed}"
        );
        // The same picture made brighter is an edit, not a copy.
        let mut brighter = first.clone();
        brighter
            .rgb
            .iter_mut()
            .for_each(|v| *v = v.saturating_add(15));
        assert!(!is_copy(&first, &brighter), "edit {seed}");
    });
}

/// Runs a check for 40 scenes on four threads.
fn for_scenes(check: impl Fn(u64) + Sync) {
    std::thread::scope(|scope| {
        for thread in 0..4 {
            let check = &check;
            scope.spawn(move || (thread..40).step_by(4).for_each(check));
        }
    });
}

/// Run with: cargo test --release -p memories-duplicates -- --ignored --nocapture
#[test]
#[ignore = "measurement"]
fn measure_a_million_fingerprints() {
    let mut rng = Rng(5);
    let mut prints: Vec<Fingerprint> = (0..900_000)
        .map(|_| Fingerprint((rng.next_u64() as u128) << 64 | rng.next_u64() as u128))
        .collect();
    for i in 0..100_000 {
        prints.push(Fingerprint(prints[i].0 ^ 0x1_0000_0001));
    }
    let start = std::time::Instant::now();
    let found = candidates(&prints).len();
    println!("{found} candidate pairs in {:?}", start.elapsed());
    assert!(found >= 100_000);
}
