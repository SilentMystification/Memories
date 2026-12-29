//! What HEIC files consist of, and how long the graphics card needs for them. The first time,
//! its driver has to load everything:
//! `cargo run --profile quick -p memories-video --example heif_facts -- PHOTO.heic...`
//! On the first card of the system, or `MEMORIES_CARD=10de:25a2` for one with these numbers of
//! its maker and its model.

use memories_video::{draw_with, heif::Heif, still, Card};
use std::time::Instant;

fn main() {
    let card = std::env::var("MEMORIES_CARD").ok().and_then(|card| {
        let (vendor, device) = card.split_once(':')?;
        let number = |text| u32::from_str_radix(text, 16).ok();
        Some(Card {
            vendor: number(vendor)?,
            device: number(device)?,
        })
    });
    draw_with(card);
    for name in std::env::args().skip(1) {
        let file = std::fs::read(&name).expect("the file can be read");
        let Some(heif) = Heif::read(&file) else {
            println!("{name}: only for the decoder on the processor");
            continue;
        };
        println!(
            "{name}: {}x{} of {} pictures with {:?}, {} turns, {:?}\n{:?}",
            heif.width,
            heif.height,
            heif.tiles.len(),
            heif.tile,
            heif.turns,
            heif.colors,
            heif.settings
        );
        for _ in 0..4 {
            let start = Instant::now();
            match still(file.clone(), &|| false) {
                Ok(_) => println!("on the graphics card in {:?}", start.elapsed()),
                Err(why) => println!("not on the graphics card: {why}"),
            }
        }
    }
}
