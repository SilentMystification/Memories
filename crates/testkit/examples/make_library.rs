//! Writes synthetic photos with EXIF, for trying the app without real ones.
//!
//! cargo run --release -p memories-testkit --example make_library -- DIR COUNT

use memories_testkit::catalog::synthetic_catalog;
use memories_testkit::exif::Exif;
use memories_testkit::photo::{jpeg, JpegSpec};
use std::path::PathBuf;

const CAMERAS: [(&str, &str); 4] = [
    ("Canon", "EOS R5"),
    ("NIKON CORPORATION", "NIKON D750"),
    ("Apple", "iPhone 15 Pro"),
    ("SONY", "ILCE-7M4"),
];

fn main() {
    let mut arguments = std::env::args().skip(1);
    let (Some(dir), Some(count)) = (arguments.next(), arguments.next()) else {
        eprintln!("usage: make_library DIR COUNT");
        std::process::exit(2);
    };
    let dir = PathBuf::from(dir);
    let count = count.parse().expect("COUNT is a number");
    let photos = synthetic_catalog(count, CAMERAS.len() as u16, 1);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|scope| {
        for chunk in photos.chunks(photos.len().div_ceil(threads).max(1)) {
            let dir = &dir;
            scope.spawn(move || {
                for photo in chunk {
                    let (make, model) = CAMERAS[photo.device as usize];
                    // Dates only need to be plausible, so months have 28 days.
                    let days = photo.taken / 86_400;
                    let (year, month, day) = (1970 + days / 365, days % 12 + 1, days % 28 + 1);
                    let time = photo.taken % 86_400;
                    let (hour, minute) = (time / 3600, time / 60 % 60);
                    let taken = format!(
                        "{year}:{month:02}:{day:02} {hour:02}:{minute:02}:{:02}",
                        time % 60
                    );
                    let landscape = photo.width > photo.height;
                    let file = jpeg(&JpegSpec {
                        width: if landscape { 900 } else { 600 },
                        height: if landscape { 600 } else { 900 },
                        seed: photo.id * 37,
                        exif: Some(Exif {
                            make,
                            model,
                            taken: &taken,
                            orientation: 1,
                            gps: None,
                        }),
                        ..Default::default()
                    });
                    let folder = dir.join(format!("{year}-{month:02}"));
                    std::fs::create_dir_all(&folder).expect("DIR is writable");
                    let path = folder.join(format!("IMG_{:07}.jpg", photo.id));
                    std::fs::write(path, file).expect("DIR is writable");
                }
            });
        }
    });
}
