//! Ends a real process at random moments of imports, moves, changes and backups, as the system
//! or a crash does. Whatever the moment was: each photo is still there, each file is whole,
//! the library opens, and what the user said is in it. `MEMORIES_CHAOS=50` tries more.

use super::*;
use memories_catalog::backup;
use memories_engine::Telling;
use memories_testkit::Rng;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};

/// Tells the program of a process that ends like that where its files are.
const PLACE: &str = "MEMORIES_KILLED";
/// Shown from the beginning.
const SHOWN: u64 = 6;
/// On the card that is moved, and on the one of a camera.
const MOVED: u64 = 30;
const COPIED: u64 = 30;
/// So often does the user say something while all this goes on.
const SAID: usize = 60;

fn say(text: &str) {
    let mut out = std::io::stdout().lock();
    writeln!(out, "\nsays {text}").unwrap();
    out.flush().unwrap();
}

/// Not a test, but what the process does that is ended. Nothing if it is started with the others.
#[test]
fn the_process_itself() {
    let Some(dir) = std::env::var_os(PLACE).map(PathBuf::from) else {
        return;
    };
    let at = |name: &str| dir.join(name);
    say("begun");
    let mut ui = Ui::start(&at("data"));
    ui.engine.add_folder(at("photos"));
    ui.until_imported(SHOWN as usize);
    let shown = ui.scene.snapshot.photos.id.to_vec();
    shown.iter().for_each(|photo| ui.engine.locate(*photo));
    ui.until("the paths", |ui| ui.located.len() == SHOWN as usize);
    say("ready");

    let telling = Telling::Taken(Some(1_600_000_000));
    ui.engine.tell(shown[..3].to_vec(), telling);
    ui.engine.write_times(shown[..3].to_vec());
    ui.engine
        .bring(vec![at("card")], Bring::Move, at("library"));
    ui.engine
        .bring(vec![at("camera")], Bring::Camera, at("library"));
    for number in 0..SAID {
        let photo = shown[number % shown.len()];
        let name = format!("said {number}");
        ui.engine.assign(vec![photo], "Group", &name);
        ui.during("what was said", |ui| {
            let mut all = ui.scene.snapshot.fields.values.iter();
            all.any(|value| value.name == name && value.photos.contains(&photo))
        });
        let file = ui.located[&photo].file_name().unwrap();
        say(&format!("{number} {}", file.to_str().unwrap()));
        match number {
            5 | 25 | 45 => ui.engine.back_up(),
            15 => ui.engine.consolidate(at("library"), false),
            _ => {}
        }
    }
    ui.settle();
    say("over");
}

/// Ends the process also if the test fails.
struct Ended(Child);

impl Drop for Ended {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Without the dates in it, which the program may write.
fn undated(mut file: Vec<u8>) -> Vec<u8> {
    let is_date = |text: &[u8]| {
        let form = b"0000:00:00 00:00:00";
        let fits = |(own, form): (&u8, &u8)| match form {
            b'0' => own.is_ascii_digit(),
            _ => own == form,
        };
        text.iter().zip(form).all(fits)
    };
    for at in 0..file.len().min(1000).saturating_sub(19) {
        if is_date(&file[at..at + 19]) {
            file[at..at + 19].fill(0);
        }
    }
    file
}

/// All files in the folders with photos.
fn files(dir: &Path) -> impl Iterator<Item = (PathBuf, Vec<u8>)> {
    let all = ["photos", "card", "camera", "library"].map(|name| dir.join(name));
    let all = all.into_iter().filter(|folder| folder.exists());
    all.flat_map(|folder| listing(&folder))
}

fn has_end(path: &Path, end: &str) -> bool {
    path.extension().is_some_and(|own| own == end)
}

/// The photos among them, without dates.
fn photos(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    files(dir)
        .filter(|(path, _)| has_end(path, "jpg"))
        .map(|(path, file)| (path, undated(file)))
        .collect()
}

/// Each photo is somewhere, and nothing that is there is broken.
fn all_are_there(dir: &Path, before: &[(PathBuf, Vec<u8>)], what: &str) {
    let now = photos(dir);
    for (path, file) in before {
        let found = now.iter().any(|(_, own)| own == file);
        assert!(found, "{} is lost, {what}", path.display());
    }
    for (path, file) in &now {
        let known = before.iter().any(|(_, own)| own == file);
        assert!(known, "{} is not whole, {what}", path.display());
    }
    let camera = |all: &[(PathBuf, Vec<u8>)]| {
        let own = all
            .iter()
            .filter(|(path, _)| path.starts_with(dir.join("camera")));
        own.count()
    };
    assert_eq!(camera(&now), camera(before), "{what}");
}

fn run(seed: u64) {
    let what = format!("seed {seed}");
    let mut random = Rng(seed);
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let mut number = 0;
    for (folder, count) in [("photos", SHOWN), ("card/DCIM", MOVED), ("camera", COPIED)] {
        for _ in 0..count {
            write_tiny_photo(&dir.join(folder).join(format!("{number}.jpg")), number);
            number += 1;
        }
    }
    fs::create_dir(dir.join("library")).unwrap();
    let before = photos(dir);

    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args(["--exact", "killed::the_process_itself", "--nocapture"]);
    command.env(PLACE, dir).stdout(Stdio::piped());
    let mut process = Ended(command.stderr(Stdio::null()).spawn().unwrap());
    let (sender, said) = channel();
    let out = process.0.stdout.take().unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            let _ = sender.send(line.strip_prefix("says ").map(str::to_owned));
        }
    });
    // Mostly in the middle of the work, and sometimes while the library opens.
    let steps = match seed % 5 {
        0 => 1,
        _ => 2 + random.below(SAID as u64),
    };
    let mut kept: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut heard = 0;
    let mut hear = |line: Option<String>| {
        let Some(line) = line else {
            return 0;
        };
        if let Some((number, file)) = line.split_once(' ') {
            let all = kept.entry(file.to_owned()).or_default();
            all.push(format!("said {number}"));
        }
        1
    };
    while heard < steps {
        let line = said.recv_timeout(HANGS);
        heard += hear(line.unwrap_or_else(|_| panic!("the process says no more, {what}")));
    }
    std::thread::sleep(Duration::from_micros(random.below(20_000)));
    drop(process);
    // What it has said up to its end was so too.
    while let Ok(line) = said.recv_timeout(HANGS) {
        hear(line);
    }

    all_are_there(dir, &before, &what);
    let mut ui = Ui::start(&dir.join("data"));
    ui.settle();
    // Tasks that remove or change files of the user ask first.
    for paused in std::mem::take(&mut ui.paused) {
        ui.engine.go_on(paused.id);
    }
    ui.settle();
    assert_eq!(ui.critical, [""; 0], "{what}");
    assert!(ui.ways_back.is_empty(), "{what}");
    // Except that the dates are written now.
    let bad = ui
        .problems
        .iter()
        .find(|text| !text.ends_with("Not written: 0."));
    assert_eq!(bad, None, "{what}");
    assert!(ui.paused.is_empty(), "{:?}, {what}", ui.paused);
    all_are_there(dir, &before, &what);
    let left = files(dir).find(|(path, _)| has_end(path, "part"));
    assert_eq!(left.map(|(path, _)| path), None, "{what}");
    for photo in ui.scene.snapshot.photos.id.iter() {
        ui.engine.locate(*photo);
    }
    ui.settle();
    for (file, names) in &kept {
        let now = said_of(&ui, file);
        let lost: Vec<_> = names.iter().filter(|name| !now.contains(name)).collect();
        assert!(lost.is_empty(), "{lost:?} of {file} are lost, {what}");
    }
    ui.engine.back_up();
    ui.until("a backup", |ui| !ui.backups.is_empty());
    for own in &ui.backups {
        backup::check(&own.path).unwrap_or_else(|error| panic!("{error}, {what}"));
    }
}

/// What was said about the photo in the file of this name, wherever it is now.
fn said_of(ui: &Ui, file: &str) -> Vec<String> {
    let is = |path: &Path| path.file_name().is_some_and(|name| name == file);
    let photo = ui.located.iter().find(|(_, path)| is(path)).unwrap().0;
    let values = ui.scene.snapshot.fields.values.iter();
    let own = values.filter(|value| value.photos.contains(photo));
    own.map(|value| value.name.clone()).collect()
}

#[test]
fn a_process_can_end_at_any_moment() {
    let times = std::env::var("MEMORIES_CHAOS").ok();
    let times: u64 = times.and_then(|times| times.parse().ok()).unwrap_or(1);
    let first: u64 = match std::env::var("MEMORIES_SEED") {
        Ok(seed) => seed.parse().unwrap(),
        Err(_) => 1,
    };
    std::thread::scope(|scope| {
        for lane in 0..3 {
            scope.spawn(move || (0..2 * times).for_each(|i| run(first + lane + 3 * i)));
        }
    });
}
