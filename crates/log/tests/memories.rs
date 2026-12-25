//! One test, because there is one log for the whole process. The file is named so that
//! its lines count as those of the app.

use memories_log::{
    debug, error, flush, info, init, levels, set_levels, trace, LevelFilter, Levels,
};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

static MADE: AtomicUsize = AtomicUsize::new(0);

/// Counts how often it was turned into text.
struct Costly;

impl std::fmt::Display for Costly {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        MADE.fetch_add(1, Relaxed);
        write!(f, "costly")
    }
}

#[test]
fn writes_what_is_wanted_and_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("log.txt");
    let files = || std::fs::read_dir(dir.path()).unwrap().count();
    let read = || std::fs::read_to_string(&path).unwrap();
    init(Some(path.clone()));
    memories_log::fact("Version 7".into());

    // Off: no text, and no file.
    assert_eq!(levels(), Levels::OFF);
    error!("{Costly}");
    flush();
    assert_eq!((MADE.load(Relaxed), files()), (0, 0));

    // Each has its own level.
    let file = LevelFilter::Debug;
    let console = LevelFilter::Error;
    set_levels(Levels { console, file });
    debug!("{Costly} one");
    trace!("{Costly} two");
    // What the GPU library says about itself counts less.
    log::info!(target: "wgpu_core", "three");
    log::debug!(target: "wgpu_core", "four");
    flush();
    let text = read();
    assert!(text.starts_with("Version 7\n"), "{text}");
    assert!(
        text.contains("DEBUG [") && text.contains("costly one"),
        "{text}"
    );
    assert!(text.contains("wgpu_core: three"), "{text}");
    assert!(!text.contains("two") && !text.contains("four"), "{text}");
    assert_eq!(MADE.load(Relaxed), 1);
    let level = LevelFilter::Error;
    set_levels(Levels {
        console: level,
        file: LevelFilter::Off,
    });
    error!("only for the console");
    flush();
    assert_eq!(read(), text);

    // Many threads, and far more than there is room for. Nobody waits for the disk.
    set_levels(Levels {
        console: LevelFilter::Off,
        file,
    });
    let start = Instant::now();
    std::thread::scope(|scope| {
        for thread in 0..4 {
            scope.spawn(move || (0..50_000).for_each(|i| info!("line {thread}/{i}")));
        }
    });
    let took = start.elapsed();
    flush();
    info!("the end");
    flush();
    let text = read();
    let lines = text.lines().filter(|line| line.contains(" line ")).count();
    let lost = text
        .lines()
        .filter_map(|line| line.split_once(" lines are missing"));
    let lost: usize = lost.map(|(count, _)| count.parse::<usize>().unwrap()).sum();
    assert_eq!(lines + lost, 200_000, "every line is there or counted");
    assert!(lost > 0, "in {took:?}");
    assert!(text.ends_with("the end\n"));
    assert!(took < Duration::from_secs(10), "{took:?}");

    // The reason for a crash is written without a log, too.
    set_levels(Levels::OFF);
    let worker = std::thread::Builder::new().name("work-1".into());
    let worker = worker.spawn(|| panic!("a bad photo")).unwrap();
    assert!(worker.join().is_err());
    flush();
    let text = read();
    let crash = text.split("the end\n").nth(1).unwrap();
    assert!(crash.contains("ERROR [work-1] crash:"), "{crash}");
    assert!(crash.contains("a bad photo"), "{crash}");
}

/// Run with: cargo test --release -p memories-log -- --ignored --nocapture
#[test]
#[ignore = "measurement"]
fn measure_a_line() {
    const LINES: u32 = 10_000;
    let dir = tempfile::tempdir().unwrap();
    init(Some(dir.path().join("log.txt")));
    let measure = |name: &str, lines: u32| {
        let start = Instant::now();
        for i in 0..lines {
            debug!("photo {} of {}", std::hint::black_box(i), LINES);
        }
        let each = start.elapsed().as_secs_f64() * 1e9 / lines as f64;
        println!("{name}: {each:.2} ns for a line");
    };
    measure("off", 100_000_000);
    let file = LevelFilter::Info;
    set_levels(Levels {
        console: LevelFilter::Off,
        file,
    });
    measure("on, but not at this level", 100_000_000);
    let file = LevelFilter::Debug;
    set_levels(Levels {
        console: LevelFilter::Off,
        file,
    });
    measure("the first ones", 100);
    measure("written", LINES);
    flush();
}
