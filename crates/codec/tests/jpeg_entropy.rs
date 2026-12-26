use memories_codec::jpeg::{entropy, Error, Header};
use memories_testkit::exif::Exif;
use memories_testkit::photo::{jpeg, JpegSpec, Sampling};
use memories_testkit::Rng;

fn decode(file: &[u8], bits: u32) -> Result<entropy::Decoded, Error> {
    let header = Header::parse(file)?;
    let scan = entropy::Scan::new(&header, file)?;
    entropy::decode(&header, &scan, bits)
}

#[test]
fn parallel_matches_sequential() {
    for sampling in [
        Sampling::S444,
        Sampling::S422,
        Sampling::S420,
        Sampling::Gray,
    ] {
        for restart_interval in [0, 1, 7] {
            for (width, height) in [(1, 1), (17, 33), (320, 200)] {
                let spec = JpegSpec {
                    width,
                    height,
                    sampling,
                    restart_interval,
                    ..Default::default()
                };
                let file = jpeg(&spec);
                let expected = decode(&file, u32::MAX).unwrap();
                for bits in [32, 128, 1024] {
                    let actual = decode(&file, bits).unwrap();
                    assert!(
                        actual.blocks == expected.blocks,
                        "{sampling:?} {width}x{height} restart {restart_interval} bits {bits}"
                    );
                }
            }
        }
    }
}

#[test]
fn reads_past_exif() {
    let file = jpeg(&JpegSpec {
        exif: Some(Exif {
            make: "Test",
            model: "Camera One",
            taken: "2024:06:03 12:30:00",
            orientation: 6,
            gps: None,
            shot: None,
        }),
        ..Default::default()
    });
    let header = Header::parse(&file).unwrap();
    assert_eq!((header.width, header.height), (640, 480));
}

#[test]
fn progressive_goes_to_the_cpu_decoder() {
    let file = jpeg(&JpegSpec {
        progressive: true,
        ..Default::default()
    });
    assert!(matches!(Header::parse(&file), Err(Error::Unsupported(_))));
}

#[test]
fn damaged_files_never_panic() {
    let original = jpeg(&JpegSpec {
        width: 160,
        height: 120,
        restart_interval: 5,
        ..Default::default()
    });
    for length in (0..original.len()).step_by(7) {
        let _ = decode(&original[..length], 128);
    }
    let mut rng = Rng(99);
    for _ in 0..2000 {
        let mut file = original.clone();
        for _ in 0..1 + rng.below(4) {
            let i = rng.below(file.len() as u64) as usize;
            file[i] = rng.next_u64() as u8;
        }
        let _ = decode(&file, 128);
    }
}

#[test]
fn rgb_component_names_go_to_the_cpu_decoder() {
    let mut file = jpeg(&JpegSpec::default());
    let frame = file.windows(2).position(|w| w == [0xFF, 0xC0]).unwrap();
    let scan = file.windows(2).position(|w| w == [0xFF, 0xDA]).unwrap();
    for (i, name) in b"RGB".iter().enumerate() {
        file[frame + 10 + i * 3] = *name;
        file[scan + 5 + i * 2] = *name;
    }
    let error = Header::parse(&file).unwrap_err();
    assert_eq!(error, Error::Unsupported("RGB color"));
}
