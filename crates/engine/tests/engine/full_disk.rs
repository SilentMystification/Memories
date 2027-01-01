//! What happens when the disk is full. Needs a small disk that nothing else uses:
//!
//! ```text
//! mkdir /tmp/small && sudo mount -t tmpfs -o size=12m,mode=777 tmpfs /tmp/small
//! MEMORIES_SMALL_DISK=/tmp/small cargo test -p memories-engine --test engine full_disk
//! ```
//!
//! Without the variable, the tests do nothing.
#![cfg(unix)]

use crate::{AT_REST, HANGS};
use memories_engine::{
    Bring, Brought, Engine, Event, ExportFormat, Exported, GpuImport, LowSpace, PhotoId, Progress,
    Scene, MAIN_VIEW,
};
use memories_testkit::photo::{jpeg, JpegSpec};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// One test at a time has the disk, which is empty before and after.
struct Small {
    path: PathBuf,
    _alone: MutexGuard<'static, ()>,
}

impl Small {
    fn new() -> Option<Self> {
        static ALONE: Mutex<()> = Mutex::new(());
        let path = PathBuf::from(std::env::var_os("MEMORIES_SMALL_DISK")?);
        // Everything in it is deleted, and it is filled up. Never do that to a usual disk.
        let size = std::process::Command::new("df")
            .arg("-Pk")
            .arg(&path)
            .output();
        let size = String::from_utf8(size.unwrap().stdout).unwrap();
        let size = size.lines().last().unwrap().split_whitespace().nth(1);
        let size: u64 = size.unwrap().parse().unwrap();
        assert!(size < 100_000, "{} is no small disk", path.display());
        let alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
        let small = Self {
            path,
            _alone: alone,
        };
        small.clear();
        Some(small)
    }

    fn clear(&self) {
        for entry in fs::read_dir(&self.path).unwrap().flatten() {
            match entry.path().is_dir() {
                true => fs::remove_dir_all(entry.path()).unwrap(),
                false => fs::remove_file(entry.path()).unwrap(),
            }
        }
    }

    /// Leaves only so many bytes free.
    fn fill(&self, free: usize) -> PathBuf {
        let path = self.path.join("filler");
        let mut file = fs::File::create(&path).unwrap();
        let block = vec![7; 4096];
        while std::io::Write::write_all(&mut file, &block).is_ok() {}
        let length = file.metadata().unwrap().len();
        file.set_len(length.saturating_sub(free as u64)).unwrap();
        path
    }
}

impl Drop for Small {
    fn drop(&mut self) {
        self.clear();
    }
}

fn photo(seed: u64) -> Vec<u8> {
    jpeg(&JpegSpec {
        width: 600,
        height: 400,
        seed,
        ..Default::default()
    })
}

fn photos(folder: &Path, count: u64) -> BTreeMap<String, Vec<u8>> {
    fs::create_dir_all(folder).unwrap();
    let all = (0..count).map(|seed| (format!("{seed}.jpg"), photo(seed)));
    let all: BTreeMap<String, Vec<u8>> = all.collect();
    for (name, bytes) in &all {
        fs::write(folder.join(name), bytes).unwrap();
    }
    all
}

fn files(folder: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut pending = vec![folder.to_owned()];
    while let Some(at) = pending.pop() {
        for entry in fs::read_dir(at).into_iter().flatten().flatten() {
            match entry.path().is_dir() {
                true => pending.push(entry.path()),
                false => {
                    let name = entry.file_name().into_string().unwrap();
                    out.insert(name, fs::read(entry.path()).unwrap());
                }
            }
        }
    }
    out
}

struct Ui {
    engine: Engine,
    scene: Arc<Scene>,
    progress: Progress,
    problems: Vec<String>,
    brought: Vec<Brought>,
    exported: Vec<Exported>,
    low: Vec<LowSpace>,
    /// The library waits for space.
    full: bool,
    /// The library could not be opened.
    fatal: bool,
    /// The last question whether everything is done, and the last answer.
    asked: u64,
    done: u64,
}

impl Ui {
    fn start(data: &Path) -> Self {
        Engine::hurry();
        Self {
            engine: Engine::undisturbed(data.to_owned(), GpuImport::Off, None, Arc::new(|| {})),
            scene: Default::default(),
            progress: Default::default(),
            problems: Vec::new(),
            brought: Vec::new(),
            exported: Vec::new(),
            low: Vec::new(),
            full: false,
            fatal: false,
            asked: 0,
            done: 0,
        }
    }

    fn poll(&mut self) {
        while let Some(event) = self.engine.poll() {
            match event.without_photos() {
                Event::Scene(MAIN_VIEW, scene) => self.scene = scene,
                Event::Progress(progress) => self.progress = progress,
                Event::Problem(text) | Event::Warning(text) => self.problems.push(text),
                Event::Fatal(text) => {
                    self.fatal = true;
                    self.problems.push(text);
                }
                Event::Done(number) => self.done = number,
                Event::Brought(_, result) => self.brought.push(result),
                Event::Exported(_, result) => self.exported.push(result),
                Event::LowSpace(disk) => self.low.push(disk),
                Event::NoRoom(disk) => self.full = disk.is_some(),
                _ => {}
            }
        }
    }

    /// Until all work is done and this is so. What is so for a moment only, while work goes on,
    /// is not enough: how long that lasts differs between computers. See [`Ui::during`].
    fn until(&mut self, what: &str, condition: impl Fn(&Self) -> bool) {
        let mut rested: Option<Instant> = None;
        loop {
            self.asked += 1;
            self.engine.tell_when_done(self.asked);
            self.during(what, |t| t.fatal || t.done == t.asked);
            if condition(self) {
                return;
            }
            // Nothing is left to do, so only what comes by itself could change it.
            let since = rested.get_or_insert_with(Instant::now);
            assert!(
                since.elapsed() < AT_REST,
                "it is not so: {what}; {:?} {:?}",
                self.progress,
                self.problems
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Until this is so, also in the middle of the work.
    fn during(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        loop {
            self.poll();
            if done(self) {
                return;
            }
            let waited = start.elapsed() < HANGS;
            let (shown, problems) = (self.scene.base.len(), &self.problems);
            assert!(waited, "{what}: {shown} {:?} {problems:?}", self.progress);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Until all that was asked for is done, or nothing can be.
    fn finish(&mut self) {
        self.until("everything is done", |_| true);
    }

    /// Pictures that look alike are shown as one, so files are counted.
    fn files(&self) -> usize {
        self.scene.snapshot.photos.len()
    }

    /// Whether so many photos or more have this value. All files of a picture get it.
    fn has(&self, name: &str, count: usize) -> bool {
        let mut groups = self.groups().into_iter();
        groups.any(|(other, photos)| other == name && photos >= count)
    }

    fn groups(&self) -> Vec<(String, usize)> {
        let values = self.scene.snapshot.fields.values.iter();
        let used = values.filter(|value| !value.photos.is_empty());
        used.map(|value| (value.name.clone(), value.photos.len()))
            .collect()
    }
}

/// The catalog and the thumbnails are on the full disk: what was there before stays, the user
/// is told, and all goes on once there is space again.
#[test]
fn the_library_survives_a_full_disk() {
    let Some(small) = Small::new() else { return };
    let dir = tempfile::tempdir().unwrap();
    let (data, first) = (small.path.join("data"), dir.path().join("first"));
    let originals = photos(&first, 10);
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(first.clone());
    ui.until("the import", |ui| {
        ui.progress.thumbs_done == 10 && ui.scene.base.len() == 10
    });
    let ids: Vec<PhotoId> = ui.scene.snapshot.photos.id.to_vec();
    ui.engine.assign(ids[..5].to_vec(), "Group", "Before");
    ui.until("the group", |ui| ui.has("Before", 5));

    // More than fits.
    let filler = small.fill(200_000);
    let second = dir.path().join("second");
    photos(&second, 60);
    ui.engine.add_folder(second.clone());
    ui.until("the news", |ui| ui.full);
    for i in 0..20 {
        ui.engine.assign(ids.clone(), "Group", &format!("{i}"));
    }
    ui.finish();
    // What is shown is what is stored.
    assert!(ui.has("Before", 5), "{:?}", ui.groups());
    drop(ui);

    // It opens while the disk is still full, and harms nothing.
    let mut ui = Ui::start(&data);
    ui.finish();
    assert!(!ui.fatal, "{:?}", ui.problems);
    ui.engine.add_folder(second.clone());
    ui.until("the news again", |ui| ui.full);

    // It goes on by itself.
    fs::remove_file(filler).unwrap();
    ui.until("all of them", |ui| {
        ui.files() == 70 && ui.progress.is_idle() && !ui.full
    });
    ui.until("the group", |ui| ui.has("Before", 5));
    ui.engine.assign(ids[..3].to_vec(), "Group", "After");
    ui.until("another group", |ui| ui.has("After", 3));
    assert_eq!(files(&first), originals, "photos are never touched");
    drop(ui);
    let ui = &mut Ui::start(&data);
    ui.until("the same", |ui| {
        ui.files() == 70 && ui.has("After", 3) && ui.has("Before", 5)
    });
    assert_eq!(ui.problems, Vec::<String>::new());
}

/// Photos move onto a disk that is too small. Each one is in one of both places, whole.
#[test]
fn moving_onto_a_full_disk_loses_nothing() {
    let Some(small) = Small::new() else { return };
    let dir = tempfile::tempdir().unwrap();
    let from = dir.path().join("card");
    let originals = photos(&from, 40);
    let size: usize = originals.values().map(Vec::len).sum();
    small.fill((size / 2).min(1_000_000));
    let into = small.path.join("library");
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.watch_space(into.clone());
    // The disk of this computer can be nearly full as well.
    ui.until("the warning", |ui| {
        ui.low.iter().any(|low| low.folder == into)
    });
    ui.engine
        .bring(vec![from.clone()], Bring::Move, into.clone());
    ui.until("the move", |ui| !ui.brought.is_empty());
    let result = &ui.brought[0];
    assert!(result.photos > 5 && result.failed > 5, "{result:?}");
    assert_eq!(result.photos + result.failed, 40);
    assert!(result.error.is_some());
    let (left, moved) = (files(&from), files(&into));
    assert_eq!(left.len(), result.failed);
    // No part of a photo stays anywhere.
    assert_eq!(moved.len(), result.photos, "{:?}", moved.keys());
    let mut all = left;
    all.extend(moved);
    assert_eq!(all, originals);
}

/// Consolidating asks for enough space, and does not even begin without it.
#[test]
fn consolidating_onto_a_small_disk_does_not_begin() {
    let Some(small) = Small::new() else { return };
    let dir = tempfile::tempdir().unwrap();
    let from = dir.path().join("card");
    let originals = photos(&from, 40);
    let into = small.path.join("library");
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(from.clone());
    ui.until("the import", |ui| ui.files() == 40 && ui.progress.is_idle());
    ui.engine.consolidate(into.clone(), false);
    ui.until("the reason", |ui| !ui.problems.is_empty());
    assert!(ui.problems[0].contains("free space"), "{:?}", ui.problems);
    assert_eq!(files(&from), originals);
    assert!(files(&into).is_empty());
}

#[test]
fn an_export_onto_a_full_disk_leaves_no_parts() {
    let Some(small) = Small::new() else { return };
    let dir = tempfile::tempdir().unwrap();
    let from = dir.path().join("card");
    photos(&from, 30);
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(from);
    ui.until("the import", |ui| ui.files() == 30 && ui.progress.is_idle());
    let filler = small.fill(1_500_000);
    let out = small.path.join("out");
    fs::create_dir(&out).unwrap();
    let ids: Vec<PhotoId> = ui.scene.snapshot.photos.id.to_vec();
    ui.engine.export(ids, ExportFormat::Png, out.clone());
    ui.until("the export", |ui| !ui.exported.is_empty());
    let result = &ui.exported[0];
    assert!(result.done > 0 && result.failed > 0, "{result:?}");
    fs::remove_file(filler).unwrap();
    let made = files(&out);
    assert_eq!(made.len(), result.done, "{:?}", made.keys());
    for (name, bytes) in made {
        let size = memories_ingest::read_metadata(&out.join(&name)).unwrap();
        assert_eq!((size.width, size.height), (600, 400), "{name}");
        assert!(bytes.ends_with(b"IEND\xAE\x42\x60\x82"), "{name} is whole");
    }
}
