use memories_engine::{
    Criterion, Engine, Event, PhotoId, Preferences, Progress, Scene, Source, ThumbSize, Want,
};
use memories_testkit::exif::Exif;
use memories_testkit::photo::{jpeg, JpegSpec};
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn write_photo(path: &Path, seed: u64, day: u32) {
    let file = jpeg(&JpegSpec {
        width: 300,
        height: 200,
        seed,
        exif: Some(Exif {
            make: "Test",
            model: ["One", "Two"][seed as usize % 2],
            taken: &format!("2024:06:{day:02} 12:00:{:02}", seed % 60),
            orientation: if seed == 0 { 6 } else { 1 },
        }),
        ..Default::default()
    });
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, file).unwrap();
}

/// Collects what a UI would remember.
struct Ui {
    engine: Engine,
    woken: Receiver<()>,
    scene: Arc<Scene>,
    progress: Progress,
    preferences: Option<Preferences>,
    thumbs: HashMap<PhotoId, memories_engine::Thumb>,
    originals: Vec<memories_engine::Original>,
    tiny_lines: usize,
    problems: Vec<String>,
}

impl Ui {
    fn start(data: &Path) -> Self {
        let (sender, woken) = channel();
        let waker = Arc::new(move || {
            let _ = sender.send(());
        });
        Self {
            engine: Engine::start(data.to_owned(), waker),
            woken,
            scene: Default::default(),
            progress: Progress::default(),
            preferences: None,
            thumbs: HashMap::new(),
            originals: Vec::new(),
            tiny_lines: 0,
            problems: Vec::new(),
        }
    }

    fn until(&mut self, what: &str, condition: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        loop {
            while let Some(event) = self.engine.poll() {
                match event {
                    Event::Preferences(p) => self.preferences = Some(p),
                    Event::Scene(scene) => self.scene = scene,
                    Event::Tiny(lines) => self.tiny_lines += lines.bytes.len(),
                    Event::Thumbs(thumbs) => self.thumbs.extend(thumbs),
                    Event::Original(original) => self.originals.push(original),
                    Event::Unreadable(photo) => panic!("{photo:?} is readable"),
                    Event::Progress(progress) => self.progress = progress,
                    Event::Problem(message) | Event::Fatal(message) => self.problems.push(message),
                }
            }
            if condition(self) {
                return;
            }
            let waited = start.elapsed() < Duration::from_secs(30);
            assert!(waited, "timed out: {what}; {:?}", self.progress);
            let _ = self.woken.recv_timeout(Duration::from_millis(50));
        }
    }

    fn until_imported(&mut self, count: usize) {
        self.until("import", |ui| {
            ui.scene.base.len() == count && ui.progress.is_idle()
        });
    }
}

fn want(photo: PhotoId, source: Source) -> Want {
    Want {
        photo,
        source,
        rank: 0,
        near: false,
    }
}

#[test]
fn imports_shows_and_remembers() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    for i in 0..12 {
        write_photo(
            &photos.join(format!("{}/{i:02}.jpg", i % 3)),
            i,
            1 + i as u32 % 4,
        );
    }
    fs::write(photos.join("broken.jpg"), b"\xFF\xD8 not a photo").unwrap();
    let before = listing(&photos);

    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails", |ui| ui.progress.thumbs_done == 12);
    ui.until_imported(12);
    assert_eq!(ui.progress.failed, 1);
    assert!(ui.tiny_lines > 0);
    assert_eq!(ui.scene.labels[0], "All photos");
    assert!(ui.scene.labels.contains(&"2024-06-03".to_owned()));

    // Loads what is wanted, including an original larger than any thumbnail.
    let ids: Vec<PhotoId> = (0..12).map(|i| ui.scene.photo_id(i)).collect();
    let size = ThumbSize::new(64).unwrap();
    let mut wants: Vec<Want> = ids
        .iter()
        .map(|&id| want(id, Source::Thumb(size)))
        .collect();
    let first = ui.scene.snapshot.photos.id[0];
    wants.push(want(first, Source::Original(300)));
    ui.engine.want(wants);
    ui.until("images", |ui| {
        ui.thumbs.len() == 12 && ui.originals.len() == 1
    });
    assert_eq!(ui.thumbs[&first].size, size);
    let original = &ui.originals[0];
    // Photo 0 is stored on its side.
    assert_eq!((original.width, original.height), (200, 300));
    assert!(original.full);

    // Grouping by device gives two groups below the root.
    let mut preferences = ui.preferences.clone().unwrap();
    preferences.criteria = vec![Criterion::Device];
    preferences.theme = "Ember".into();
    ui.engine.set_preferences(preferences.clone());
    ui.until("grouping", |ui| ui.scene.criteria == [Criterion::Device]);
    assert_eq!(ui.scene.labels, ["All photos", "Test One", "Test Two"]);
    let positions = ui.scene.layout.photos.clone();
    assert_eq!(ui.problems, Vec::<String>::new());
    drop(ui);
    assert_eq!(listing(&photos), before, "photo files must not change");

    // A second start shows the same without making anything again.
    let mut ui = Ui::start(&data);
    ui.until("scene", |ui| ui.scene.base.len() == 12);
    assert_eq!(ui.preferences, Some(preferences));
    assert_eq!(ui.scene.layout.photos, positions);
    ui.until_imported(12);
    assert_eq!(ui.progress.thumbs_done, 0);
}

fn listing(dir: &Path) -> Vec<(std::path::PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(listing(&path));
        } else {
            out.push((path.clone(), fs::read(&path).unwrap()));
        }
    }
    out.sort();
    out
}

#[test]
fn follows_changes_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    for i in 0..3 {
        write_photo(&photos.join(format!("{i}.jpg")), i, 1);
    }
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until_imported(3);
    let id = ui.scene.snapshot.photos.id[1];

    fs::remove_file(photos.join("0.jpg")).unwrap();
    write_photo(&photos.join("new.jpg"), 9, 2);
    ui.engine.rescan();
    ui.until("changes", |ui| {
        let photos = &ui.scene.snapshot.photos;
        ui.scene.base.len() == 3 && photos.len() == 4 && ui.progress.is_idle()
    });

    let folder = ui.scene.snapshot.folders[0].id;
    ui.engine.set_folder_enabled(folder, false);
    ui.until("hidden", |ui| ui.scene.base.is_empty());
    ui.engine.set_folder_enabled(folder, true);
    ui.until("shown", |ui| ui.scene.base.len() == 3);
    assert!(ui.scene.snapshot.photos.position(id).is_some());

    // The drive disappears: photos stay, marked offline.
    fs::rename(&photos, dir.path().join("elsewhere")).unwrap();
    ui.engine.rescan();
    ui.until("offline", |ui| ui.scene.snapshot.folders[0].offline);
    assert_eq!(ui.scene.base.len(), 3);

    let epoch = ui.scene.epoch;
    ui.engine.remove_folder(folder);
    ui.until("removed", |ui| ui.scene.snapshot.folders.is_empty());
    assert!(ui.scene.base.is_empty() && ui.scene.epoch > epoch);
}

#[test]
fn a_second_instance_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut first = Ui::start(dir.path());
    first.until("start", |ui| ui.preferences.is_some());
    let mut second = Ui::start(dir.path());
    second.until("refusal", |ui| !ui.problems.is_empty());
    assert!(second.problems[0].contains("another process"));
}
