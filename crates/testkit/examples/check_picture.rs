//! Fails if a picture of a screen shows nothing.
//!
//! cargo run -p memories-testkit --example check_picture -- FILE.png...

use std::collections::HashSet;
use std::io::BufReader;

/// Different colors in the middle of a picture, apart from tiny differences.
fn colors(file: &str) -> Result<usize, Box<dyn std::error::Error>> {
    let mut decoder = png::Decoder::new(BufReader::new(std::fs::File::open(file)?));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info()?;
    let mut pixels = vec![0; reader.output_buffer_size().ok_or("too large")?];
    let info = reader.next_frame(&mut pixels)?;
    let samples = info.color_type.samples();
    // Bars of the system are at the top and bottom.
    let lines = pixels.chunks_exact(info.line_size);
    let inner = info.height as usize * 15 / 100..info.height as usize * 85 / 100;
    let inside = lines.skip(inner.start).take(inner.len());
    let found: HashSet<Vec<u8>> = inside
        .flat_map(|line| line.chunks_exact(samples))
        .map(|pixel| pixel.iter().take(3).map(|v| v >> 4).collect())
        .collect();
    Ok(found.len())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut blank = false;
    for file in std::env::args().skip(1) {
        let found = colors(&file)?;
        println!("{file}: {found} colors");
        // The background alone has about ten, photos have hundreds.
        blank |= found < 60;
    }
    if blank {
        return Err("a picture shows no photos".into());
    }
    Ok(())
}
