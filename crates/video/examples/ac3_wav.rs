//! Decodes a file of Dolby Digital frames into raw pairs of 16 bit samples, to compare them with
//! those of another decoder: `ac3_wav <in.ac3> <out.raw>`.

#![allow(clippy::disallowed_methods)]

use memories_video::ac3::{head, Decoder};

fn main() -> std::io::Result<()> {
    let mut arguments = std::env::args_os().skip(1);
    let (Some(from), Some(to)) = (arguments.next(), arguments.next()) else {
        return Ok(());
    };
    let data = std::fs::read(from)?;
    let (mut decoder, mut samples, mut at) = (Decoder::default(), Vec::new(), 0);
    while let Some(head) = data.get(at..).and_then(head) {
        decoder.decode(&data[at..], &mut samples);
        at += head.size;
    }
    let bytes: Vec<u8> = samples
        .iter()
        .flatten()
        .flat_map(|sample: &i16| sample.to_le_bytes())
        .collect();
    std::fs::write(to, bytes)
}
