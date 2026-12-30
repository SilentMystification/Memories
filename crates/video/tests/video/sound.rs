//! The sound of MTS videos, decoded by our own decoder.

use memories_video::Wav;
use std::io::{Cursor, Read, Seek, SeekFrom};

/// Made with ffmpeg: H.264 and Dolby Digital in packets of 192 bytes.
const CAMERA: &[u8] = include_bytes!("../data/camera.mts");

fn samples(wav: &[u8]) -> Vec<i16> {
    let data = wav[44..].as_chunks::<2>().0.iter();
    data.map(|&pair| i16::from_le_bytes(pair)).collect()
}

#[test]
fn the_sound_of_a_camera_is_a_wav_file() {
    let mut wav = Wav::new(Cursor::new(CAMERA)).unwrap();
    let mut all = Vec::new();
    wav.read_to_end(&mut all).unwrap();
    assert_eq!(all.len() as u64, wav.length());
    assert_eq!((&all[..4], &all[8..16]), (&b"RIFF"[..], &b"WAVEfmt "[..]));
    assert_eq!(u32::from_le_bytes(all[24..28].try_into().unwrap()), 48_000);
    let loudest = samples(&all).iter().map(|s| s.unsigned_abs()).max();
    assert!(loudest.unwrap() > 1000, "it is not silent: {loudest:?}");
    // In small pieces and from anywhere, the same comes out. Where noise stands in for what was
    // not sent, only nearly the same.
    for at in [0, 1, 43, 46, all.len() / 2 + 1, all.len() - 9, 5000] {
        wav.seek(SeekFrom::Start(at as u64)).unwrap();
        let mut part = vec![0; 4000.min(all.len() - at)];
        wav.read_exact(&mut part).unwrap();
        if at < 44 {
            assert_eq!(part[..44 - at], all[at..44]);
        } else {
            let even = at.next_multiple_of(2);
            let part = &part[even - at..];
            let pairs = part.as_chunks::<2>().0.iter();
            let apart = pairs
                .zip(all[even..].as_chunks::<2>().0)
                .map(|(&a, &b)| {
                    i32::from(i16::from_le_bytes(a)).abs_diff(i16::from_le_bytes(b).into())
                })
                .max();
            assert!(apart.unwrap_or(0) < 700, "at {at}: {apart:?}");
        }
    }
}

#[test]
fn damaged_files_do_no_harm() {
    assert!(Wav::new(Cursor::new(&[0u8; 5000][..])).is_none());
    let mut random = 9u32;
    let mut next = |most: usize| {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (random >> 8) as usize % most
    };
    for _ in 0..30 {
        let mut file = CAMERA[..CAMERA.len() - next(5000)].to_vec();
        for _ in 0..40 {
            let at = 2000 + next(file.len() - 2000);
            file[at] = next(256) as u8;
        }
        if let Some(mut wav) = Wav::new(Cursor::new(file)) {
            let mut part = [0; 3000];
            let at = next(wav.length() as usize);
            wav.seek(SeekFrom::Start(at as u64)).unwrap();
            let _ = wav.read(&mut part).unwrap();
        }
    }
}
