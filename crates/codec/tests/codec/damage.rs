//! Finding damaged files, and not taking good ones for damaged.

use memories_codec::image::{check, Health};
use memories_testkit::photo::{jpeg, JpegSpec, Sampling};
use memories_testkit::Rng;

fn specs() -> impl Iterator<Item = JpegSpec<'static>> {
    let samplings = [
        Sampling::S444,
        Sampling::S422,
        Sampling::S420,
        Sampling::Gray,
    ];
    samplings.into_iter().flat_map(|sampling| {
        [(0, 60), (0, 95), (5, 90)].map(move |(restart_interval, quality)| JpegSpec {
            width: 403,
            height: 302,
            seed: quality as u64,
            sampling,
            restart_interval,
            quality,
            ..Default::default()
        })
    })
}

#[test]
fn good_files_pass() {
    for spec in specs() {
        for progressive in [false, true] {
            let mut file = jpeg(&JpegSpec {
                progressive,
                exif: None,
                ..spec
            });
            assert_eq!(check(&file), Health::Good);
            // Cameras append other data.
            file.extend([0; 500]);
            assert_eq!(check(&file), Health::Good);
        }
    }
    let heic = include_bytes!("../data/photo.heic");
    assert_eq!(check(heic), Health::Good);
}

#[test]
fn incomplete_files_are_found() {
    for spec in specs() {
        for progressive in [false, true] {
            let file = jpeg(&JpegSpec {
                progressive,
                exif: None,
                ..spec
            });
            for percent in [30, 60, 95] {
                let part = &file[..file.len() * percent / 100];
                assert_ne!(check(part), Health::Good, "{percent}%");
            }
        }
    }
    assert_eq!(check(b"not a picture"), Health::Unreadable);
    assert_eq!(check(&[]), Health::Unreadable);
}

#[test]
fn most_changed_bytes_are_found() {
    let mut rng = Rng(3);
    let (mut found, mut all) = (0, 0);
    for spec in specs() {
        let file = jpeg(&spec);
        for _ in 0..40 {
            let mut damaged = file.clone();
            // As when a sector of a disk is lost.
            let start = file.len() / 5 + rng.below(file.len() as u64 * 3 / 5 - 512) as usize;
            for byte in &mut damaged[start..start + 512] {
                *byte = rng.next_u64() as u8;
            }
            found += (check(&damaged) != Health::Good) as u32;
            all += 1;
        }
    }
    println!("{found} of {all} found");
    assert!(found * 100 >= all * 95, "{found} of {all}");
}
