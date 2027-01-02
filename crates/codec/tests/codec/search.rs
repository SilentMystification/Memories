//! Looks for files that stop the program. See `memories_testkit::damage`.

use memories_codec::image::{check, decode, decode_reduced, decode_rgba, dimensions, Image};
use memories_codec::other::{self, moving::Moving};
use memories_codec::{develop, encode, mpo, raw};
use memories_testkit::damage::search;
use memories_testkit::exif::Exif;
use memories_testkit::photo::{self, jpeg, JpegSpec, Views};
use memories_testkit::raw::{file, sony, Layout, Stored};
use std::io::Cursor;

fn is_right(image: &Image) {
    let pixels = image.width as usize * image.height as usize;
    assert_eq!(image.rgb.len(), pixels * 3);
}

#[test]
fn files_cannot_claim_more_than_they_have() {
    let jp2 = include_bytes!("../data/simple.jp2");
    let start = jp2.windows(2).position(|own| own == [0xFF, 0x51]).unwrap();
    let mut file = jp2.to_vec();
    // 8 million pixels wide, in tiles of 40.
    file[start + 6..start + 10].copy_from_slice(&8_000_000u32.to_be_bytes());
    assert!(decode(jp2).is_ok() && decode(&file).is_err());
    let psd = include_bytes!("../data/simple.psd");
    let mut file = psd.to_vec();
    file[18..22].copy_from_slice(&8_000_000u32.to_be_bytes());
    assert!(decode(psd).is_ok() && decode(&file).is_err());
}

/// All that the program does with a file that it takes for a photo.
fn read(_: &str, bytes: &[u8]) {
    let _ = (dimensions(bytes), encode::quality_of_jpeg(bytes));
    let _ = check(bytes);
    for image in [decode(bytes), decode_reduced(bytes, 100)] {
        image.iter().for_each(is_right);
    }
    if let Ok(image) = decode_rgba(bytes, 500) {
        let pixels = image.width as usize * image.height as usize;
        assert_eq!(image.pixels.len(), pixels * 4);
    }
    if let Some(kind) = other::kind(&mut Cursor::new(bytes)) {
        let _ = other::exif(kind, Cursor::new(bytes));
        let _ = other::size(kind, Cursor::new(bytes));
    }
    if let Some(mut moving) = Moving::open(bytes.to_vec()) {
        for number in [0, 1, 0] {
            let _ = moving.picture(number, || false);
        }
    }
    let _ = (mpo::eyes(bytes), mpo::smaller(bytes, 100));
    let preview = raw::any_preview(bytes);
    if let Some(sensor) = develop::Sensor::read(&mut Cursor::new(bytes)) {
        let preview = preview.as_deref().map(|preview| (preview, None));
        let made = develop::develop(&sensor, bytes, preview, 100, &|| false);
        made.iter().for_each(is_right);
    }
}

#[test]
fn no_damaged_photo_stops_the_program() {
    let small = |progressive, restart_interval| {
        jpeg(&JpegSpec {
            width: 120,
            height: 80,
            progressive,
            restart_interval,
            exif: Some(Exif {
                make: "Test",
                model: "One",
                taken: "2024:06:03 12:30:05",
                orientation: 6,
                gps: Some([52.5, 13.4]),
                shot: None,
            }),
            ..Default::default()
        })
    };
    let (one, two) = (small(false, 0), small(true, 0));
    let mut image = Image::new(50, 30);
    let values = (0..=u8::MAX).cycle();
    values.zip(&mut image.rgb).for_each(|(i, own)| *own = i);
    let light = |x: u32, y: u32| [x as f32 / 128.0, y as f32 / 96.0, 0.3];
    let mut samples = vec![
        ("restarts.jpg", small(false, 3)),
        (
            "list.mpo",
            photo::mpo(&[one.clone(), two.clone()], Views::Listed),
        ),
        (
            "plain.mpo",
            photo::mpo(&[one.clone(), two.clone()], Views::Unlisted),
        ),
        ("new.png", encode::png(&image).unwrap()),
        (
            "blocks.arw",
            sony((128, 96), Stored::Blocks, &one, 1, light),
        ),
        ("plain.arw", sony((128, 96), Stored::Plain, &one, 1, light)),
    ];
    let layouts = ["a.nef", "b.cr2", "c.rw2", "d.raf", "e.cr3"];
    for (name, layout) in layouts.into_iter().zip(Layout::ALL) {
        samples.push((name, file(layout, &two, &one, 1)));
    }
    samples.extend([("one.jpg", one), ("progressive.jpg", two)]);
    macro_rules! files {
        ($($name:literal)*) => {
            samples.extend([$(($name, include_bytes!(concat!("../data/", $name)).to_vec())),*])
        };
    }
    files!["cmyk.tif" "fax.tif" "gray.tif" "jpeg.tif" "rgb.tif" "lossy.jxl" "photo.jxl"
        "moving.gif" "play.gif" "play.webp" "photo.webp" "photo.avif" "simple.avif"
        "simple.bmp" "simple.dds" "simple.hdr" "simple.ico" "simple.jp2" "simple.pdf"
        "simple.ppm" "simple.psb" "simple.psd" "simple.qoi" "simple.svg" "simple.tga"
        "photo.heic" "split.heic" "tiles.heic"];
    search(&samples, 12, read);
}
