//! With the real model, which is too large to be here. Set `MEMORIES_CLIP` to a folder with
//! its parts and `MEMORIES_PICTURES` to one with photos as PPM files.

use memories_looking::{likeness, open, MODELS};

#[test]
fn words_are_like_the_photos_that_show_them() {
    let (Some(model), Some(pictures)) = (
        std::env::var_os("MEMORIES_CLIP"),
        std::env::var_os("MEMORIES_PICTURES"),
    ) else {
        return;
    };
    let looker = open(&MODELS[0], model.as_ref()).unwrap();
    let any = looker.words("a photo").unwrap();
    let asked = ["a cat", "noodles", "a dog", "a car", "a beach", "mountains"];
    let asked: Vec<_> = asked
        .iter()
        .map(|w| (w, looker.words(w).unwrap()))
        .collect();
    let mut files: Vec<_> = std::fs::read_dir(pictures)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    files.sort();
    for file in files {
        let bytes = std::fs::read(&file).unwrap();
        // "P6\n<width> <height>\n255\n" and the pixels.
        let mut parts = bytes.splitn(4, |b| b.is_ascii_whitespace());
        let mut number = || std::str::from_utf8(parts.next().unwrap()).unwrap().parse();
        let _ = number();
        let (width, height): (usize, usize) = (number().unwrap(), number().unwrap());
        let rgb = &bytes[bytes.len() - width * height * 3..];
        let photo = looker.picture(width, height, rgb).unwrap();
        let base = likeness(&photo, &any);
        let more: Vec<String> = asked
            .iter()
            .map(|(word, numbers)| format!("{word} {:.3}", likeness(&photo, numbers) - base))
            .collect();
        println!("{:?}: {}", file.file_name().unwrap(), more.join(", "));
    }
}
