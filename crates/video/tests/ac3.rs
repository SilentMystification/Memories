//! Damaged frames of Dolby Digital must not stop the program.

use memories_video::ac3::{head, Decoder, SAMPLES};
use memories_video::Wav;
use std::io::{Cursor, Read};

#[test]
fn any_frame_gives_the_same_count_of_samples() {
    assert!(Wav::new(Cursor::new(&b"not a video"[..])).is_none());
    let mut wav = Wav::new(Cursor::new(&include_bytes!("data/camera.mts")[..])).unwrap();
    wav.read_to_end(&mut Vec::new()).unwrap();
    let mut random = 5u32;
    let mut next = || {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (random >> 24) as u8
    };
    let mut decoder = Decoder::default();
    // A frame whose checksum fits, so that what follows it is read.
    let sum = |data: &[u8]| {
        data.iter().fold(0u16, |sum, byte| {
            (0..8).fold(sum ^ u16::from(*byte) << 8, |sum, _| {
                sum << 1 ^ if sum >> 15 == 1 { 0x8005 } else { 0 }
            })
        })
    };
    for round in 0..3000 {
        let mut frame: Vec<u8> = (0..768).map(|_| next()).collect();
        // 48 kHz at 192 kbit/s, version 8.
        frame[..6].copy_from_slice(&[0x0B, 0x77, 0, 0, 0x14, 0x40]);
        if round % 2 == 0 {
            // Fewer channels and no coupling get further.
            frame[6] = 0x40 | (frame[6] & 0x1F);
        }
        let end = sum(&frame[2..766]).to_be_bytes();
        frame[766..].copy_from_slice(&end);
        assert_eq!(head(&frame).unwrap().size, 768);
        let mut out = Vec::new();
        decoder.decode(&frame, &mut out);
        assert_eq!(out.len(), SAMPLES);
    }
}
