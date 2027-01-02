//! How long the search for altered copies takes for each photo of a library, with one thread and
//! with as many as the program uses. Also how long it takes to lay one picture on another one.
//!
//! cargo run --release -p memories-duplicates --example altered_speed -- [PHOTOS]

#![allow(clippy::disallowed_methods)]

use memories_codec::image::Image;
use memories_duplicates::{compare, Changes, Fingerprint, Index, OnCard, Sums, AT_ONCE};
use memories_scheduler::{each, half};
use memories_testkit::Rng;
use std::time::Instant;

fn image(rng: &mut Rng, side: u32) -> Image {
    let mut image = Image::new(side, side * 2 / 3);
    let colors: Vec<u8> = (0..16 * 3).map(|_| rng.below(256) as u8).collect();
    let (width, height) = (image.width as usize, image.height as usize);
    for (i, pixel) in image.rgb.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let cell = i % width * 4 / width + i / width * 4 / height * 4;
        *pixel = std::array::from_fn(|c| colors[cell * 3 + c]);
    }
    image
}

fn main() {
    let photos = std::env::args().nth(1).and_then(|n| n.parse().ok());
    let photos: usize = photos.unwrap_or(1_000_000);
    let mut rng = Rng(5);
    let mut print = || Fingerprint((rng.next_u64() as u128) << 64 | rng.next_u64() as u128);
    let prints: Vec<_> = (0..photos).map(|_| print()).collect();
    let begun = Instant::now();
    let index = Index::new(&prints);
    println!("index of {photos}: {:?}", begun.elapsed());
    let images: Vec<_> = (0..2000).map(|_| image(&mut rng, 64)).collect();
    let changes = Changes::default();
    let pairs: Vec<_> = (0..500)
        .map(|_| [(); 2].map(|()| image(&mut rng, 256)))
        .collect();
    for threads in [1, half(), 1, half()] {
        let begun = Instant::now();
        let found = each(threads, &images, |image| {
            let mut near = Vec::new();
            let prints = changes.prints(&Sums::new(image)).into_iter();
            prints.for_each(|print| index.near(print, &mut near));
            near.len()
        });
        let search = begun.elapsed() / images.len() as u32;
        let begun = Instant::now();
        each(threads, &images, |image| {
            changes.prints(&Sums::new(image)).len()
        });
        println!(
            "only the fingerprints: {:?}",
            begun.elapsed() / images.len() as u32
        );
        let begun = Instant::now();
        each(threads, &pairs, |[a, b]| compare(a, b).mean);
        let pair = begun.elapsed() / pairs.len() as u32;
        let found: usize = found.iter().sum();
        println!("{threads} threads: {search:?} for a photo, {pair:?} for a pair ({found})");
    }
    let begun = Instant::now();
    let cards = memories_gpu::Gpu::all_that(|card| !card.software);
    println!("{} cards opened after {:?}", cards.len(), begun.elapsed());
    for gpu in cards {
        let begun = Instant::now();
        let Some(mut card) = OnCard::new(&gpu, &index) else {
            println!("{} cannot", gpu.info.name);
            continue;
        };
        let name = format!("{} ({:?})", gpu.info.name, gpu.info.backend);
        println!("{name}: ready after {:?}", begun.elapsed());
        let sums = images[..AT_ONCE].iter().map(|image| Some(Sums::new(image)));
        let sums: Vec<_> = sums.collect();
        for _ in 0..3 {
            let begun = Instant::now();
            let pending = card.begin(&changes, &sums).expect("the card works");
            let handed = begun.elapsed();
            card.wait(pending).expect("the card works");
            println!(
                "{name}: {AT_ONCE} photos in {:?}, {handed:?} until it began",
                begun.elapsed()
            );
        }
        for _ in 0..3 {
            let mut before = None;
            let (begun, mut count) = (Instant::now(), 0);
            let batches = images.chunks(AT_ONCE).cycle().take(20);
            for batch in batches.map(Some).chain([None]) {
                let next = batch.and_then(|batch| {
                    count += batch.len() as u32;
                    let sums = each(half(), batch, |image| Some(Sums::new(image)));
                    card.begin(&changes, &sums)
                });
                let before = std::mem::replace(&mut before, next);
                before.map(|before| card.wait(before).expect("the card works"));
            }
            println!("{name}: {:?} for a photo", begun.elapsed() / count);
        }
    }
}
