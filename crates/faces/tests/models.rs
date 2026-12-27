use memories_faces::{
    likeness, model, upright, Cards, Describer, Finder, Picture, Sface, YuNet, MODELS, SIDE,
};

/// Colored waves, which are no face.
fn waves(width: usize, height: usize, turn: f32) -> Vec<u8> {
    let mut out = Vec::new();
    for i in 0..width * height {
        let (x, y) = ((i % width) as f32, (i / width) as f32);
        for color in 0..3 {
            let wave = (x * 0.07 + y * 0.05 * turn + color as f32).sin();
            out.push((127.0 + 120.0 * wave) as u8);
        }
    }
    out
}

#[test]
fn a_picture_without_faces_has_none() {
    let finder = YuNet::new(&Cards::default()).unwrap();
    for (w, h) in [(900, 600), (50, 300), (1, 1)] {
        let pixels = waves(w, h, 1.0);
        let picture = Picture::new(w, h, &pixels).unwrap();
        assert_eq!(finder.find(picture).unwrap(), []);
    }
}

#[test]
fn sizes_that_do_not_fit_are_refused() {
    assert!(Picture::new(2, 2, &[0; 11]).is_none());
    assert!(Picture::new(0, 2, &[]).is_none());
    assert!(Picture::new(usize::MAX, 2, &[0; 3]).is_none());
    let nothing = std::path::Path::new("/nothing/here.onnx");
    assert!(Sface::open(nothing, "a", "b", &Cards::default()).is_err());
}

fn file(name: &str) -> std::path::PathBuf {
    std::env::var(name).unwrap().into()
}

/// The usual model, which is part of the repository.
fn small(cards: &Cards) -> Sface {
    let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../models");
    let own = MODELS[0];
    let path = std::path::Path::new(folder).join(own.file);
    Sface::open(&path, own.id, own.name, cards).unwrap()
}

#[test]
fn the_same_picture_has_the_same_numbers() {
    let model = small(&Cards::default());
    let numbers = |turn| {
        let pixels = waves(SIDE, SIDE, turn);
        let picture = Picture::new(SIDE, SIDE, &pixels).unwrap();
        model.describe(picture).unwrap()
    };
    let (one, again, other) = (numbers(1.0), numbers(1.0), numbers(-3.0));
    assert_eq!(one.len(), 128);
    assert!((likeness(&one, &again) - 1.0).abs() < 1e-4);
    assert!(likeness(&one, &other) < 0.95);
    assert_eq!(likeness(&one, &other[1..]), 0.0);
    let small = Picture::new(1, 1, &[0; 3]).unwrap();
    assert!(model.describe(small).is_err());
}

/// With photos that are not part of this repository: `MEMORIES_FACE` is a file with raw
/// pixels, 640 by 640, and `MEMORIES_SFACE` is the large model that the program downloads.
#[test]
#[ignore = "needs files"]
fn a_real_face_is_found_and_described() {
    let pixels = std::fs::read(file("MEMORIES_FACE")).unwrap();
    let picture = Picture::new(640, 640, &pixels).unwrap();
    let start = std::time::Instant::now();
    let finder = YuNet::new(&Cards::default()).unwrap();
    let small = small(&Cards::default());
    println!("loading {:?}", start.elapsed());
    let own = model("sface-2021dec");
    let full = file("MEMORIES_SFACE");
    let full = Sface::open(&full, own.id, own.name, &Cards::default()).unwrap();
    let start = std::time::Instant::now();
    let faces = finder.find(picture).unwrap();
    println!("{:?} {faces:?}", start.elapsed());
    assert_eq!(faces.len(), 1);
    let face = upright(picture, &faces[0]).unwrap();
    let face = Picture::new(SIDE, SIDE, &face).unwrap();
    let start = std::time::Instant::now();
    let (a, b) = (small.describe(face).unwrap(), full.describe(face).unwrap());
    println!("{:?} likeness {}", start.elapsed(), likeness(&a, &b));
    assert!(likeness(&a, &b) > 0.99);
    let length = b.iter().map(|n| n * n).sum::<f32>();
    println!("{length} {:?}", &b[..4]);
}

#[test]
fn graphics_cards_say_the_same() {
    let Some(gpu) = memories_gpu::Gpu::for_test() else {
        return;
    };
    let cards = Cards {
        gpus: vec![gpu],
        slow_too: true,
    };
    let (alone, helped) = (small(&Cards::default()), small(&cards));
    for turn in [1.0, -3.0, 0.5] {
        let pixels = waves(SIDE, SIDE, turn);
        let picture = Picture::new(SIDE, SIDE, &pixels).unwrap();
        let [a, b] = [&alone, &helped].map(|model| model.describe(picture).unwrap());
        assert!(likeness(&a, &b) > 0.9999);
    }
    assert_eq!((alone.helpers(), helped.helpers()), (0, 1));
    let finder = YuNet::new(&cards).unwrap();
    for _ in 0..2 {
        let pixels = waves(640, 400, 1.0);
        let picture = Picture::new(640, 400, &pixels).unwrap();
        assert_eq!(finder.find(picture).unwrap(), []);
    }
    assert_eq!(finder.helpers(), 1);
}
