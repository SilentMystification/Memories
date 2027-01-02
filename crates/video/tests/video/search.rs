//! Looks for files that stop the program. See `memories_testkit::damage`.

use memories_testkit::damage::search;
use memories_testkit::photo::{jpeg, JpegSpec};
use memories_testkit::video::{avi, mp4, mts, Maker, Mp4};
use memories_video::{frames, heif, jpeg_frame, read, Wav};
use std::io::{Cursor, Read};

#[test]
fn no_damaged_video_stops_the_program() {
    let picture = jpeg(&JpegSpec {
        width: 64,
        height: 48,
        ..Default::default()
    });
    let mut samples = vec![
        ("small.avi", avi(&vec![picture; 4], [64, 48], 40)),
        ("made.mts", mts(3)),
    ];
    let names = ["a.mp4", "b.mp4", "c.mp4", "d.mp4", "e.mp4", "f.mp4"];
    for (name, maker) in names.into_iter().zip(Maker::ALL) {
        let spec = Mp4 {
            maker,
            pictures: 100,
            headers_last: name < "d",
            ..Default::default()
        };
        samples.push((name, mp4(&spec)));
    }
    macro_rules! files {
        ($folder:literal $($name:literal)*) => {
            samples.extend([$(($name, include_bytes!(concat!($folder, $name)).to_vec())),*])
        };
    }
    files!["../data/" "camera.mts" "small.flv" "small.mkv" "small.mpg" "small.ogv" "small.tod"
        "small.vob" "small.webm" "small.wmv"];
    files!["../../../codec/tests/data/" "photo.heic" "split.heic" "tiles.heic"];
    search(&samples, 60, |_, file| {
        let file = || Cursor::new(file);
        let _ = (read(file()), frames(file()));
        let _ = (jpeg_frame(file(), 0), jpeg_frame(file(), 100));
        let _ = heif::Heif::read(file().into_inner());
        if let Some(sound) = Wav::new(file()) {
            let _ = sound.take(200_000).read_to_end(&mut Vec::new());
        }
    });
}
