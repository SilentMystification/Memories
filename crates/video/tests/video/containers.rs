use memories_testkit::video::{avi, boxed, mp4, mts, Maker, Mp4};
use memories_testkit::Rng;
use memories_video::{jpeg_frame, read, Info, Taken};
use std::io::{Cursor, Read, Seek, SeekFrom};

const TAKEN: i64 = 19_877 * 86_400 + 12 * 3600 + 30 * 60 + 5;

fn info(file: &[u8]) -> Option<Info> {
    read(Cursor::new(file))
}

#[test]
fn every_maker_says_it_differently() {
    for maker in Maker::ALL {
        for headers_last in [false, true] {
            let info = info(&mp4(&Mp4 {
                maker,
                headers_last,
                ..Default::default()
            }))
            .unwrap();
            assert_eq!((info.width, info.height, info.duration), (640, 360, 12_500));
            let (make, model) = (info.make.as_deref(), info.model.as_deref());
            let (taken, device) = match maker {
                Maker::Android => (Taken::World(TAKEN - 7200), (None, None)),
                Maker::Samsung => (
                    Taken::World(TAKEN - 7200),
                    (Some("samsung"), Some("SM-G986U")),
                ),
                Maker::Apple => (Taken::Local(TAKEN), (Some("Apple"), Some("iPhone 13"))),
                Maker::Sony => (Taken::Local(TAKEN), (Some("SONY"), Some("ILCE-7M4"))),
                Maker::GoPro => (Taken::Local(TAKEN), (Some("GoPro"), Some("HERO9 Black"))),
                Maker::Nikon => (
                    Taken::Local(TAKEN),
                    (Some("NIKON CORPORATION"), Some("NIKON D3200")),
                ),
            };
            assert_eq!(
                (info.taken, (make, model)),
                (Some(taken), device),
                "{maker:?}"
            );
            let has_place = matches!(maker, Maker::Android | Maker::Samsung | Maker::Apple);
            let place = has_place.then_some([52_500_000, 13_400_000]);
            assert_eq!(info.location, place, "{maker:?}");
        }
    }
}

#[test]
fn turned_videos_have_their_size_as_displayed() {
    for (rotation, size) in [
        (0, (640, 360)),
        (90, (360, 640)),
        (180, (640, 360)),
        (270, (360, 640)),
    ] {
        let info = info(&mp4(&Mp4 {
            rotation,
            ..Default::default()
        }))
        .unwrap();
        assert_eq!((info.width, info.height), size);
        assert_eq!(info.rotation, rotation);
    }
}

/// Counts what is read.
struct Counting<T>(T, usize);

impl<T: Read> Read for Counting<T> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let count = self.0.read(buffer)?;
        self.1 += count;
        Ok(count)
    }
}

impl<T: Seek> Seek for Counting<T> {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.0.seek(to)
    }
}

#[test]
fn little_of_a_large_file_is_read() {
    let file = mp4(&Mp4 {
        pictures: 50 << 20,
        ..Default::default()
    });
    let mut file = Counting(Cursor::new(file), 0);
    assert!(read(&mut file).is_some());
    assert!(file.1 < 100_000, "{}", file.1);
}

#[test]
fn avi_files_give_their_pictures() {
    let picture = |n: u8| vec![0xFF, 0xD8, n, n, 0xFF, 0xD9, n];
    let file = avi(&[0, 1, 2, 3].map(picture), [480, 240], 50);
    let info = info(&file).unwrap();
    assert_eq!((info.width, info.height, info.duration), (480, 240, 200));
    assert_eq!(info.first_frame, Some(picture(0)));
    let at = |ms| jpeg_frame(Cursor::new(&file), ms).unwrap()[2];
    assert_eq!([0, 49, 50, 149, 5000].map(at), [0, 0, 1, 2, 3]);
}

#[test]
fn mts_files_say_what_the_camera_noted() {
    let info = info(&mts(7)).unwrap();
    assert_eq!((info.width, info.height, info.duration), (1920, 1080, 7000));
    assert_eq!(info.taken, Some(Taken::Local(TAKEN)));
    assert_eq!(info.make.as_deref(), Some("SONY"));
    assert_eq!(info.model.as_deref(), Some("DSC-WX220"));
}

#[test]
fn others_are_no_videos() {
    for file in [
        &b""[..],
        b"RIFF",
        b"RIFF\0\0\0\0AVI ",
        b"RIFF\0\0\0\0WEBPVP8 ",
        &[0x47; 2000],
        &boxed(b"ftyp", b"mp42"),
        &boxed(b"moov", b""),
        &[0; 5000],
    ] {
        assert_eq!(info(file), None);
    }
}

/// Whatever is in a file, reading it ends, and without a panic.
#[test]
fn damaged_files_do_no_harm() {
    let picture = vec![0xFF, 0xD8, 1, 2, 3, 4];
    let mut files: Vec<Vec<u8>> = Maker::ALL
        .map(|maker| {
            mp4(&Mp4 {
                maker,
                pictures: 10,
                ..Default::default()
            })
        })
        .into();
    files.push(avi(&vec![picture; 5], [64, 64], 40));
    files.push(mts(2));
    let mut rng = Rng(7);
    for file in &files {
        for end in (0..file.len()).step_by(7) {
            info(&file[..end]);
            jpeg_frame(Cursor::new(&file[..end]), 100);
        }
        for _ in 0..3000 {
            let mut file = file.clone();
            for _ in 0..1 + rng.below(4) {
                let at = rng.below(file.len() as u64) as usize;
                file[at] = [0, 1, 0x7F, 0x80, 0xFF, rng.next_u64() as u8][rng.below(6) as usize];
            }
            info(&file);
            jpeg_frame(Cursor::new(&file), 1000);
        }
    }
    // Boxes in boxes, and more of them than anyone needs.
    let mut deep = Vec::new();
    for _ in 0..2000 {
        deep = boxed(b"ilst", &deep);
    }
    info(&boxed(b"moov", &boxed(b"meta", &deep)));
    info(&boxed(b"moov", &boxed(b"trak", b"").repeat(200_000)));
}

/// Made with ffmpeg, each from one color.
#[test]
fn videos_of_other_kinds_say_how_large_and_long_they_are() {
    const MADE: Taken = Taken::World(1_588_748_889);
    let all: [(&str, &[u8], _, _, _); 8] = [
        (
            "mkv",
            include_bytes!("../data/small.mkv"),
            (64, 48),
            1500,
            Some(MADE),
        ),
        (
            "webm",
            include_bytes!("../data/small.webm"),
            (64, 48),
            1500,
            Some(MADE),
        ),
        (
            "wmv",
            include_bytes!("../data/small.wmv"),
            (64, 48),
            1500,
            Some(MADE),
        ),
        (
            "flv",
            include_bytes!("../data/small.flv"),
            (64, 48),
            1500,
            Some(MADE),
        ),
        (
            "ogv",
            include_bytes!("../data/small.ogv"),
            (64, 48),
            1300,
            // Pictures at the end that are the same are left out.
            None,
        ),
        (
            "mpg",
            include_bytes!("../data/small.mpg"),
            (64, 48),
            0,
            None,
        ),
        // Their pixels are not square.
        (
            "vob",
            include_bytes!("../data/small.vob"),
            (1024, 576),
            1480,
            None,
        ),
        (
            "tod",
            include_bytes!("../data/small.tod"),
            (768, 576),
            1560,
            None,
        ),
    ];
    let mut rng = Rng(5);
    for (kind, file, size, duration, taken) in all {
        let found = info(file).unwrap_or_else(|| panic!("{kind}"));
        assert_eq!((found.width, found.height), size, "{kind}");
        assert_eq!((found.duration, found.taken), (duration, taken), "{kind}");
        for _ in 0..300 {
            let mut damaged = file.to_vec();
            for _ in 0..1 + rng.below(5) {
                let end = [damaged.len() as u64, 400][rng.below(2) as usize];
                let at = rng.below(end.min(damaged.len() as u64)) as usize;
                damaged[at] = rng.next_u64() as u8;
            }
            damaged.truncate(1 + rng.below(damaged.len() as u64 * 2) as usize);
            let _ = info(&damaged);
        }
    }
}

#[test]
fn tapes_say_when_they_were_recorded() {
    let mut file = vec![0; 120_000 * 30];
    file[..4].copy_from_slice(&[0x1F, 0x07, 0x00, 0x3F]);
    // A block of notes: a wide picture, the date and the time.
    file[80] = 0x56;
    for (i, pack) in [
        [0x61, 0x00, 0xC2, 0xFF, 0xFF],
        [0x62, 0xFF, 0xD7, 0xE8, 0x04],
        [0x63, 0xFF, 0x89, 0xB0, 0xD4],
    ]
    .into_iter()
    .enumerate()
    {
        file[83 + i * 5..][..5].copy_from_slice(&pack);
    }
    let found = info(&file).unwrap();
    assert_eq!(
        (found.width, found.height, found.duration),
        (853, 480, 1001)
    );
    // 2004-08-17 14:30:09
    assert_eq!(found.taken, Some(Taken::Local(1_092_753_009)));
}
