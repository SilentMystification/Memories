//! Makes the pictures that stand for videos: `video_pictures <folder> <file>...` writes
//! them into the folder as `0.ppm`, `1.ppm` and so on.

#![allow(clippy::disallowed_methods)]

use std::path::Path;

fn main() {
    let mut names = std::env::args().skip(1);
    let folder = names.next().expect("a folder");
    for (i, name) in names.enumerate() {
        let started = std::time::Instant::now();
        let picture = memories_video::picture(Path::new(&name), 512, &|| false);
        let took = started.elapsed().as_millis();
        match picture {
            Err(error) => println!("{i}: {error} [{took} ms]"),
            Ok(picture) => {
                println!("{i}: {}x{} [{took} ms]", picture.width, picture.height);
                let mut out = format!("P6 {} {} 255\n", picture.width, picture.height).into_bytes();
                let pixels = picture.rgba.as_chunks::<4>().0.iter();
                out.extend(pixels.flat_map(|&[r, g, b, _]| [r, g, b]));
                std::fs::write(Path::new(&folder).join(format!("{i}.ppm")), out).expect("written");
            }
        }
    }
}
