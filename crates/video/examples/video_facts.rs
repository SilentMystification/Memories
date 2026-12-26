//! Says what the files say about videos: `video_facts <file>...`, or names from the
//! standard input. Only whether there is a location, never which.

use std::io::BufRead;

fn main() {
    let mut paths: Vec<String> = std::env::args().skip(1).collect();
    if paths.is_empty() {
        paths = std::io::stdin()
            .lock()
            .lines()
            .map_while(Result::ok)
            .collect();
    }
    for path in paths {
        let started = std::time::Instant::now();
        let info = std::fs::File::open(&path)
            .ok()
            .and_then(memories_video::read);
        let took = started.elapsed().as_millis();
        let name = path.rsplit(['/', '\\']).next().unwrap_or_default();
        match info {
            None => println!("{name}\tunreadable"),
            Some(info) => println!(
                "{name}\t{}x{} r{}\t{} ms\t{:?}\t{:?} {:?}\tplace {}\tframe {}\t[{took} ms]",
                info.width,
                info.height,
                info.rotation,
                info.duration,
                info.taken,
                info.make,
                info.model,
                info.location.is_some(),
                info.first_frame.map_or(0, |frame| frame.len()),
            ),
        }
    }
}
