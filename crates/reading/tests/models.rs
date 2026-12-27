//! With the model that the program downloads, which is part of the repository.

use memories_reading::{Cards, Paddle, Picture, Reader, MODEL};
use std::path::PathBuf;

fn model() -> PathBuf {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    root.join("../../models").join(MODEL.file)
}

#[test]
fn the_model_is_what_the_program_expects() {
    assert_eq!(std::fs::metadata(model()).unwrap().len(), MODEL.bytes);
    let mut cards = Cards {
        slow_too: true,
        ..Default::default()
    };
    cards.gpus.extend(memories_gpu::Gpu::for_test());
    let reader = Paddle::open(&model(), &cards).unwrap();
    let gray: Vec<u8> = (0..200 * 120)
        .flat_map(|i| [(i % 7) as u8 + 100; 3])
        .collect();
    let picture = Picture::new(200, 120, &gray).unwrap();
    for _ in 0..2 {
        assert_eq!(reader.read(picture).unwrap(), []);
    }
    assert_eq!(reader.helpers(), cards.gpus.len());
}

/// For trying it out: `MEMORIES_TEXT` names files with raw pixels, whose names end with
/// their size, such as `sign-1600x1200.rgb`. With `MEMORIES_CARDS`, graphics cards help.
#[test]
#[ignore = "needs files"]
fn files_are_read() {
    let mut cards = Cards {
        slow_too: true,
        ..Default::default()
    };
    if std::env::var_os("MEMORIES_CARDS").is_some() {
        cards.gpus = memories_gpu::Gpu::all();
    }
    let reader = Paddle::open(&model(), &cards).unwrap();
    for name in std::env::var("MEMORIES_TEXT").unwrap().split(',') {
        let size = name.trim_end_matches(".rgb").rsplit('-').next().unwrap();
        let (w, h) = size.split_once('x').unwrap();
        let pixels = std::fs::read(name).unwrap();
        let picture = Picture::new(w.parse().unwrap(), h.parse().unwrap(), &pixels).unwrap();
        let start = std::time::Instant::now();
        let lines = reader.read(picture).unwrap();
        println!("{name} {:.2} s", start.elapsed().as_secs_f32());
        for line in lines {
            println!("  {:.2} {} {:?}", line.sure, line.text, line.corners[0]);
        }
    }
}
