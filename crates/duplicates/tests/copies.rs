//! Copies made the way people make them, against pictures that only look alike.

use jpeg_encoder::{ColorType, Encoder};
use memories_codec::{bc1, image, image::Image};
use memories_duplicates::{
    candidates, compare, confidence, near, nearly_same_shape, same_parts, same_picture, Changes,
    Evidence, Fingerprint, Index, OnCard, Small, Sums,
};
use memories_testkit::Rng;
use std::collections::BTreeMap;
use std::sync::Mutex;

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

/// By the colors of the smallest thumbnails, and a closer look.
fn is_copy_by_colors(a: &Image, b: &Image) -> bool {
    let small = [a, b].map(|i| Small::new(&thumb(i, 8)));
    let shapes = nearly_same_shape((a.width, a.height), (b.width, b.height));
    let found = near(&small, &[None, Some(5)], |_, _| shapes, &|| false).unwrap();
    let (a, b) = (thumb(a, 256), thumb(b, 256));
    !found.is_empty() && same_picture(&a, &b) && same_parts(&a, &b)
}

/// A hazy sky with some noise and one dark bird.
fn sky(seed: u64, bird: f32) -> Image {
    let mut rng = Rng(seed + 1000);
    let mut out = Image::new(900, 600);
    for (i, pixel) in out.rgb.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let (x, y) = ((i % 900) as f32 / 900.0, (i / 900) as f32 / 600.0);
        let noise = rng.below(5) as f32 - 2.0;
        let sky = [100.0 + y * 20.0, 150.0 + y * 14.0, 220.0].map(|v| (v + noise) as u8);
        *pixel = match (x - bird).hypot(y - 0.4) < 0.02 {
            true => [60; 3],
            false => sky,
        };
    }
    out
}

/// White, with lines of words.
fn page(seed: u64) -> Image {
    let mut rng = Rng(seed + 1);
    let mut out = Image::new(800, 1000);
    out.rgb.fill(250);
    for line in 3..46 {
        let mut x = 60;
        let end = 400 + rng.below(340) as usize;
        while x < end {
            let word = 12 + rng.below(50) as usize;
            for y in line * 20..line * 20 + 10 {
                out.rgb[(y * 800 + x) * 3..(y * 800 + x + word) * 3].fill(90);
            }
            x += word + 10;
        }
    }
    out
}

#[test]
fn recognizes_copies_of_pictures_with_large_empty_areas() {
    let sizes = [(1.0, 1), (0.7, 16), (0.4, 1)];
    for seed in 0..3 {
        for original in [sky(seed, 0.3), page(seed)] {
            let (w, h) = (original.width, original.height);
            for (scale, step) in sizes {
                let side = |side: u32| (side as f32 * scale) as u32 / step * step;
                let copy = recompressed(&original.shrunk(side(w), side(h)), 45);
                assert!(is_copy_by_colors(&original, &copy), "{seed} {w} {scale}");
            }
        }
        let moved = recompressed(&sky(seed + 50, 0.33), 90);
        assert!(!is_copy_by_colors(&sky(seed, 0.3), &moved), "bird {seed}");
        let other = recompressed(&page(seed + 50), 90);
        assert!(!is_copy_by_colors(&page(seed), &other), "page {seed}");
        // Nothing to see, so nothing says that they are the same.
        let empty = Image::new(900, 600);
        assert!(!is_copy_by_colors(&empty, &empty.shrunk(450, 300)));
    }
}

#[test]
fn small_pictures_are_compared_if_the_times_allow_it() {
    let small = [Small::new(&thumb(&scene(1, 300, 200), 8)); 4];
    let times = [Some(1), Some(2), Some(1), None];
    let pairs = |can_be: fn(u32, u32) -> bool| near(&small, &times, can_be, &|| false);
    let expected = [(0, 2), (0, 3), (1, 3), (2, 3)];
    assert_eq!(pairs(|_, _| true).unwrap(), expected);
    assert_eq!(pairs(|a, b| a + b == 4).unwrap(), [(1, 3)]);
    assert_eq!(near(&small, &times, |_, _| true, &|| true), None);
}

/// Run with: cargo test --release -p memories-duplicates -- --ignored --nocapture
#[test]
#[ignore = "measurement"]
fn measure_a_million_small_pictures() {
    let mut rng = Rng(5);
    let real: Vec<Image> = (0..2000)
        .map(|seed| thumb(&scene(seed, 24, 16), 8))
        .collect();
    // Without a time, which is the slowest.
    let small: Vec<Small> = (0..1_000_000)
        .map(|_| {
            let mut image = real[rng.below(2000) as usize].clone();
            let by = rng.below(60) as u8;
            image.rgb.iter_mut().for_each(|v| *v = v.saturating_add(by));
            Small::new(&image)
        })
        .collect();
    let start = std::time::Instant::now();
    let found = near(&small, &vec![None; small.len()], |_, _| true, &|| false);
    println!("{} pairs in {:?}", found.unwrap().len(), start.elapsed());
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

/// Without `x`, `y` on one side and the rest up to `w`, `h` on the other.
fn cut(image: &Image, [x, y, w, h]: [f32; 4]) -> Image {
    let pixels = |share: f32, side: u32| (share * side as f32) as u32;
    let (x, y) = (pixels(x, image.width), pixels(y, image.height));
    let (w, h) = (pixels(w, image.width), pixels(h, image.height));
    let mut out = Image::new(w, h);
    for (row, to) in out.rgb.chunks_mut(w as usize * 3).enumerate() {
        let from = ((y as usize + row) * image.width as usize + x as usize) * 3;
        to.copy_from_slice(&image.rgb[from..from + w as usize * 3]);
    }
    out
}

fn adjusted(image: &Image, change: impl Fn(f32) -> f32) -> Image {
    let mut out = image.clone();
    let change = |v: &mut u8| *v = change(*v as f32).clamp(0.0, 255.0) as u8;
    out.rgb.iter_mut().for_each(change);
    out
}

/// Whether the search would look at two pictures, in either direction.
fn is_found(a: &Image, b: &Image) -> bool {
    let near = |from: &Image, to: &Image| {
        let prints = [Fingerprint::new(&thumb(to, 32))];
        let index = Index::new(&prints);
        let mut found = Vec::new();
        index.near(Fingerprint::new(&thumb(from, 32)), &mut found);
        Changes::default()
            .prints(&Sums::new(&thumb(from, 64)))
            .iter()
            .for_each(|print| index.near(*print, &mut found));
        !found.is_empty()
    };
    near(a, b) || near(b, a)
}

#[test]
fn the_graphics_card_finds_the_same() {
    let Some(gpu) = memories_gpu::Gpu::for_test() else {
        return;
    };
    let scenes = (0..40).map(|seed| match seed % 3 {
        0 => scene(seed, 600, 400),
        1 => scene(seed, 450, 600),
        _ => scene(seed, 640, 360),
    });
    // Each is in the library as it is and mirrored, among others that are nothing like it.
    let scenes: Vec<Image> = scenes.collect();
    let mut rng = Rng(3);
    let mut prints: Vec<Fingerprint> = (0..50_000)
        .map(|_| Fingerprint((rng.next_u64() as u128) << 64 | rng.next_u64() as u128))
        .collect();
    for scene in &scenes {
        let small = thumb(scene, 32);
        prints.push(Fingerprint::new(&small));
        prints.push(Fingerprint::new(&small.oriented(2)));
    }
    let index = Index::new(&prints);
    let changes = Changes::default();
    let mut photos: Vec<_> = scenes
        .iter()
        .map(|scene| Some(Sums::new(&thumb(scene, 64))))
        .collect();
    // One that has no thumbnail.
    photos.insert(7, None);
    let expected: Vec<(usize, u32)> = photos
        .iter()
        .enumerate()
        .flat_map(|(at, sums)| {
            let mut near = Vec::new();
            for print in sums.iter().flat_map(|sums| changes.prints(sums)) {
                index.near(print, &mut near);
            }
            near.sort_unstable();
            near.dedup();
            near.into_iter().map(move |other| (at, other))
        })
        .collect();
    let mut card = OnCard::new(&gpu, &index).expect("the library is small");
    // The second time, the card knows the sizes already.
    for _ in 0..2 {
        let pending = card.begin(&changes, &photos).expect("the card takes them");
        let found = card.wait(pending).expect("the card finds them");
        let found = found.into_iter().enumerate();
        let found: Vec<_> = found
            .flat_map(|(at, near)| near.into_iter().map(move |other| (at, other)))
            .collect();
        // It rounds in its own way, so that one at the limit can be in or out.
        let missed = expected.iter().filter(|pair| !found.contains(pair)).count();
        let more = found.iter().filter(|pair| !expected.contains(pair)).count();
        assert!(expected.len() >= 40, "only {} to find", expected.len());
        assert!(
            missed + more <= expected.len() / 20,
            "{missed} missed, {more} more"
        );
    }
}

#[test]
fn changed_copies_are_likely_the_same() {
    let missed = Mutex::new(BTreeMap::<&str, usize>::new());
    for_scenes(|seed| {
        let (w, h) = if seed % 2 == 0 {
            (600, 400)
        } else {
            (450, 600)
        };
        let original = scene(seed, w, h);
        let mut rng = Rng(seed + 9);
        let mut share = |most: f32| rng.below(1000) as f32 / 1000.0 * most;
        let side = 0.88 + share(0.1);
        let trimmed = [share(1.0 - side), share(1.0 - side), side, side];
        let (sw, sh) = (w.min(h) as f32 / w as f32, w.min(h) as f32 / h as f32);
        let square = [(1.0 - sw) / 2.0, (1.0 - sh) / 2.0, sw, sh];
        let gamma = |v: f32| (v / 255.0).powf(0.8) * 255.0;
        let copies = [
            ("copy", original.shrunk(w * 3 / 4, h * 3 / 4)),
            ("brighter", adjusted(&original, |v| v * 1.1 + 12.0)),
            ("gamma", adjusted(&original, gamma)),
            ("turned", original.clone().oriented(6)),
            ("mirrored", original.clone().oriented(2)),
            ("trimmed", cut(&original, trimmed)),
            ("square", cut(&original, square)),
        ];
        for (name, copy) in &copies {
            let copy = recompressed(copy, 80);
            let (a, b) = (thumb(&original, 256), thumb(&copy, 256));
            // It does not matter which of them is looked at first.
            for (a, b, orientation) in [(&a, &b, [6, 2]), (&b, &a, [8, 2])] {
                let seen = compare(a, b);
                let likely = confidence(&seen, Evidence::default());
                assert!(likely > 75, "scene {seed}, {name}: {likely} {seen:?}");
                let expected = match (*name, seen.swapped) {
                    ("turned", false) => orientation[0],
                    ("turned", true) => 14 - orientation[0],
                    ("mirrored", _) => orientation[1],
                    _ => 1,
                };
                assert_eq!(seen.orientation, expected, "scene {seed}, {name}");
                assert_eq!(seen.is_adjusted(), ["brighter", "gamma"].contains(name));
                let cropped = ["trimmed", "square"].contains(name);
                assert!(!seen.is_cropped() || cropped, "scene {seed}, {name}");
                let negative = seen.negative(a, b);
                let light = negative.rgb.iter().map(|v| *v as u64).sum::<u64>();
                assert!(light / negative.rgb.len() as u64 > 225, "{name}");
            }
            let missing = !is_found(&original, &copy);
            *missed.lock().unwrap().entry(name).or_default() += missing as usize;
        }
        let other = compare(
            &thumb(&original, 256),
            &thumb(&scene(seed + 500, w, h), 256),
        );
        assert!(confidence(&other, Evidence::default()) < 5);
    });
    for (name, count) in missed.into_inner().unwrap() {
        // Cut anywhere: some are only found by what their files say.
        let most = if name == "trimmed" { 4 } else { 1 };
        assert!(count <= most, "{name}: {count} of 16 were overlooked");
    }
}

/// Runs a check for 16 scenes on four threads.
fn for_scenes(check: impl Fn(u64) + Sync) {
    std::thread::scope(|scope| {
        for thread in 0..4 {
            let check = &check;
            scope.spawn(move || (thread..16).step_by(4).for_each(check));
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

/// Run with: cargo test --release -p memories-duplicates -- --ignored --nocapture
#[test]
#[ignore = "measurement"]
fn measure_looking_for_changed_copies() {
    let mut rng = Rng(5);
    // Like photos, which have more in common than random numbers: halves of real ones.
    let real: Vec<u128> = (0..400)
        .map(|seed| Fingerprint::new(&thumb(&scene(seed, 96, 64), 32)).0)
        .collect();
    let mut some = || real[rng.below(400) as usize];
    let prints: Vec<Fingerprint> = (0..1_000_000)
        .map(|_| Fingerprint(some() & (u128::MAX >> 64) | some() & !(u128::MAX >> 64)))
        .collect();
    let mut noise = Rng(9);
    let prints: Vec<Fingerprint> = prints
        .iter()
        .map(|print| Fingerprint(print.0 ^ 1 << noise.below(128) ^ 1 << noise.below(128)))
        .collect();
    let start = std::time::Instant::now();
    let index = Index::new(&prints);
    println!("index of a million: {:?}", start.elapsed());
    let photos: Vec<Image> = (0..200)
        .map(|seed| thumb(&scene(seed, 192, 128), 64))
        .collect();
    let start = std::time::Instant::now();
    let changes = Changes::default();
    let changed: Vec<Vec<Fingerprint>> = photos
        .iter()
        .map(|image| changes.prints(&Sums::new(image)))
        .collect();
    println!("fingerprints: {:?} for each photo", start.elapsed() / 200);
    let start = std::time::Instant::now();
    let mut found = Vec::new();
    for print in changed.iter().flatten() {
        index.near(*print, &mut found);
    }
    println!("looking them up: {:?} for each", start.elapsed() / 200);
    let start = std::time::Instant::now();
    for pair in photos.chunks(2).take(50) {
        compare(&pair[0], &pair[1]);
    }
    println!("comparing two: {:?}", start.elapsed() / 50);
}
