//! What HEIC files consist of, and how long the graphics card needs for them. The first time,
//! its driver has to load everything:
//! `cargo run --profile quick -p memories-video --example heif_facts -- PHOTO.heic...`

use memories_video::{heif::Heif, still};
use std::time::Instant;

fn main() {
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
