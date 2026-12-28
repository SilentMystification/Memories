use memories_codec::image::Image;
use memories_engine::{
    fields, Album, AlbumPhoto, Bring, Brought, Criterion, Engine, Event, GpuImport, Level,
    Lightroom, ListVolumes, PhotoId, Preferences, Progress, Scene, Source, ThumbSize, Trouble,
    View, Volume, Want, MAIN_VIEW,
};
use memories_engine::{restore_backup, Backup, Memory, Reason, Shortage};
use memories_lightroom::sample::Sample;
use memories_testkit::exif::Exif;
use memories_testkit::photo::{jpeg, JpegSpec};
use memories_testkit::raw;
use memories_testkit::video::{avi, mp4, Mp4};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn write_photo(path: &Path, seed: u64, day: u32) {
    write_photo_at(path, seed, day, None);
}

fn write_photo_at(path: &Path, seed: u64, day: u32, gps: Option<[f64; 2]>) {
    let file = jpeg(&JpegSpec {
        width: 300,
        height: 200,
        seed,
        exif: Some(Exif {
            make: "Test",
            model: ["One", "Two"][seed as usize % 2],
            // Never the same time twice, or many of them would be a burst.
            taken: &format!(
                "2024:06:{day:02} {:02}:00:{:02}",
                12 + seed / 60 % 12,
                seed % 60
            ),
            orientation: if seed == 0 { 6 } else { 1 },
            gps,
            shot: None,
        }),
        ..Default::default()
    });
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, file).unwrap();
}

/// Renames a folder as soon as no scan is reading it. Windows refuses before.
/// If the engine kept folders open for longer, this would fail.
fn rename(from: &Path, to: &Path) {
    let start = Instant::now();
    while let Err(error) = fs::rename(from, to) {
        assert!(start.elapsed() < Duration::from_secs(10), "{error}");
        std::thread::sleep(Duration::from_millis(20));
    }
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
    stats: Vec<memories_engine::Stats>,
    unreadable: Vec<PhotoId>,
    views: HashMap<u32, Arc<Scene>>,
    tiny_lines: usize,
    with_raw: Vec<PhotoId>,
    located: HashMap<PhotoId, std::path::PathBuf>,
    problems: Vec<String>,
    critical: Vec<String>,
    damaged: Vec<usize>,
    duplicates_found: Vec<usize>,
    brought: Vec<(Bring, Brought)>,
    exported: Vec<memories_engine::Exported>,
    resumed: Vec<[usize; 2]>,
    importer: Vec<String>,
    history: [Option<String>; 2],
    steps: Vec<String>,
    lightroom: Vec<Lightroom>,
    linked: Vec<(u32, std::path::PathBuf)>,
    backups: Vec<Backup>,
    shortage: Shortage,
    on_this_day: Vec<usize>,
    plain: Vec<Option<Box<memories_engine::Original>>>,
    cameras: Vec<(memories_engine::Camera, usize)>,
    compared: Vec<Arc<memories_engine::Compared>>,
    lenses: Vec<[usize; 3]>,
    searched: Vec<memories_engine::OriginalSearch>,
    files: Vec<Vec<(PathBuf, u64)>>,
    face_model: Vec<memories_engine::FaceModelNews>,
    people: Option<Arc<memories_engine::PeopleGuess>>,
    text_model: Vec<memories_engine::FaceModelNews>,
    look_model: Vec<memories_engine::FaceModelNews>,
    examples: Vec<std::sync::Arc<Vec<memories_engine::Example>>>,
    old_dates: [usize; 2],
}

impl Ui {
    fn start(data: &Path) -> Self {
        Self::with_gpus(data, GpuImport::Off)
    }

    fn with_gpus(data: &Path, gpus: GpuImport) -> Self {
        let (sender, woken) = channel();
        let waker = Arc::new(move || {
            let _ = sender.send(());
        });
        Self::with_engine(Engine::start(data.to_owned(), gpus, waker), woken)
    }

    fn with_engine(engine: Engine, woken: Receiver<()>) -> Self {
        Self {
            engine,
            woken,
            scene: Default::default(),
            progress: Progress::default(),
            preferences: None,
            thumbs: HashMap::new(),
            originals: Vec::new(),
            stats: Vec::new(),
            unreadable: Vec::new(),
            views: HashMap::new(),
            tiny_lines: 0,
            with_raw: Vec::new(),
            located: HashMap::new(),
            problems: Vec::new(),
            critical: Vec::new(),
            damaged: Vec::new(),
            duplicates_found: Vec::new(),
            brought: Vec::new(),
            exported: Vec::new(),
            plain: Vec::new(),
            cameras: Vec::new(),
            compared: Vec::new(),
            lenses: Vec::new(),
            searched: Vec::new(),
            files: Vec::new(),
            face_model: Vec::new(),
            people: None,
            text_model: Vec::new(),
            look_model: Vec::new(),
            examples: Vec::new(),
            resumed: Vec::new(),
            importer: Vec::new(),
            history: Default::default(),
            steps: Vec::new(),
            lightroom: Vec::new(),
            linked: Vec::new(),
            shortage: Shortage::None,
            backups: Vec::new(),
            on_this_day: Vec::new(),
            old_dates: [0; 2],
        }
    }

    fn until(&mut self, what: &str, condition: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        loop {
            while let Some(event) = self.engine.poll() {
                match event {
                    Event::Compared(compared) => self.compared.push(compared),
                    Event::World(_) | Event::Pins(..) => {}
                    Event::Lens(..) => {}
                    Event::Files(_, files) => self.files.push(files),
                    Event::OriginalSearched(found) => self.searched.push(found),
                    Event::Examples(found) => self.examples.push(found),
                    Event::MergesRefused(why) => self.problems.push(why),
                    Event::Update(_) => {}
                    Event::OldDates { jpeg, beside } => self.old_dates = [jpeg, beside],
                    Event::FaceModel(news) => self.face_model.push(news),
                    Event::TextModel(news) => self.text_model.push(news),
                    Event::LookModel(news) => self.look_model.push(news),
                    Event::People(people) => self.people = Some(people),
                    Event::LensesCorrected {
                        corrected,
                        unknown,
                        already,
                    } => self.lenses.push([corrected, unknown, already]),
                    Event::Camera(camera, count) => self.cameras.push((camera, count)),
                    Event::CameraGone(id) => self.cameras.retain(|(c, _)| c.id != id),
                    Event::Preferences(p) => self.preferences = Some(*p),
                    Event::Scene(MAIN_VIEW, scene) => self.scene = scene,
                    Event::Scene(id, scene) => drop(self.views.insert(id, scene)),
                    Event::Tiny(lines) => self.tiny_lines += lines.bytes.len(),
                    Event::Thumbs(thumbs) => self.thumbs.extend(thumbs),
                    Event::Original(original) => self.originals.push(original),
                    Event::Plain(_, original) => self.plain.push(original),
                    Event::Stereo(..) => {}
                    Event::Stats(stats) => self.stats.push(*stats),
                    Event::Unreadable(photo) => self.unreadable.push(photo),
                    Event::Located(photo, path, has_raw) => {
                        self.located.insert(photo, path);
                        self.with_raw.extend(has_raw.then_some(photo));
                    }
                    Event::Exported(_, result) => self.exported.push(result),
                    Event::Resumed { added, exported } => self.resumed.push([added, exported]),
                    Event::Brought(how, result) => self.brought.push((how, result)),
                    Event::DuplicatesFound(count, _) => self.duplicates_found.push(count),
                    Event::History { undo, redo, done } => {
                        self.history = [undo, redo];
                        self.steps.extend(done);
                    }
                    Event::Importer(text) => self.importer.push(text),
                    Event::Lightroom(news) => self.lightroom.push(news),
                    Event::Linked(all) => self.linked = all,
                    Event::Spread(_) | Event::Video(..) | Event::LowSpace(_) | Event::Cards(_) => {}
                    Event::OnThisDay(count) => self.on_this_day.push(count),
                    Event::Shortage(level) => self.shortage = level,
                    Event::Backups(all, _) => self.backups = all,
                    Event::Profiled(result) => assert!(result.is_ok(), "{result:?}"),
                    Event::Progress(progress) => self.progress = progress,
                    Event::Problem(message) | Event::Warning(message) | Event::Fatal(message) => {
                        self.problems.push(message)
                    }
                    Event::Critical(message) => self.critical.push(message),
                    Event::Damaged(count) => self.damaged.push(count),
                    // See `prune.rs`.
                    Event::Review(_) | Event::Removed(_) | Event::KeptNotices(_) => {}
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
    // Photo 0 is stored on its side, and turned when it is drawn.
    assert_eq!((original.width, original.height), (300, 200));
    assert_eq!(original.orientation, 6);
    assert!(original.full);

    // A list that was sent before the original was received still names it,
    // which must not decode it again.
    let again = vec![want(first, Source::Original(300))];
    ui.engine.want(again.clone());
    ui.engine.want(again.clone());
    std::thread::sleep(Duration::from_millis(300));
    ui.until("nothing", |_| true);
    assert_eq!(ui.originals.len(), 1);
    // Once it was left out, it can be asked for again.
    ui.engine.want(Vec::new());
    ui.engine.want(again);
    ui.until("the original again", |ui| ui.originals.len() == 2);

    // Grouping by device gives two groups below the root.
    let mut preferences = ui.preferences.clone().unwrap();
    preferences.criteria = vec![Criterion::Device];
    preferences.theme = "Ember".into();
    preferences.system_notices = true;
    preferences.ask_cameras = false;
    preferences.cameras = vec![memories_engine::CameraRule {
        id: "exFAT:12AB".into(),
        name: "SONY".into(),
        always: true,
    }];
    preferences.slides = memories_engine::Slides {
        seconds: 15,
        shuffled: true,
        places: [(None, "DP 1 at 0, 0"), (Some(12), "TV at -1920, 0")]
            .map(|(group, screen)| memories_engine::SlidesPlace {
                group,
                screen: screen.into(),
            })
            .to_vec(),
    };
    preferences.silenced = vec!["import".into(), "The disk is full".into()];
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
fn single_files_and_folders_are_shown_where_they_are() {
    let dir = tempfile::tempdir().unwrap();
    let (some, trip) = (dir.path().join("some"), dir.path().join("trip"));
    for i in 0..4 {
        write_photo(&some.join(format!("{i}.jpg")), i, 1);
    }
    write_photo(&some.join("inside/5.jpg"), 5, 1);
    write_photo(&trip.join("6.jpg"), 6, 1);
    let before = listing(dir.path());
    let mut ui = Ui::start(&dir.path().join("data"));
    let into = dir.path().join("library");
    let dropped = vec![some.join("1.jpg"), trip, some.join("2.jpg")];
    ui.engine.bring(dropped, Bring::Reference, into.clone());
    ui.until_imported(3);
    assert!(!into.exists() && ui.brought.is_empty());
    let photos = [some.clone(), dir.path().join("trip")].map(|path| listing(&path));
    assert_eq!(photos.concat(), before);
    // The others beside them are not taken, only what is new in the folder.
    write_photo(&dir.path().join("trip/7.jpg"), 7, 1);
    ui.engine.rescan();
    ui.until_imported(4);
    // Until the whole folder is added.
    ui.engine.add_folder(some.clone());
    ui.until_imported(7);
    // One inside is part of it.
    ui.engine.add_folder(some.join("inside"));
    write_photo(&dir.path().join("trip/8.jpg"), 8, 1);
    ui.engine.rescan();
    ui.until_imported(8);
    assert_eq!(ui.scene.snapshot.folders.len(), 2);
    assert_eq!(ui.scene.snapshot.photos.len(), 8);

    let nothing = vec![dir.path().join("data/catalog.db")];
    ui.engine.bring(nothing, Bring::Reference, into);
    ui.until("the answer", |ui| !ui.problems.is_empty());
}

#[test]
fn photos_are_copied_and_moved_into_the_library() {
    let dir = tempfile::tempdir().unwrap();
    let (from, into) = (dir.path().join("card"), dir.path().join("library"));
    for i in 0..30 {
        write_photo(&from.join(format!("{i}.jpg")), i, 1);
    }
    let before = listing(&from);
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine
        .bring(vec![from.clone()], Bring::Copy, into.clone());
    ui.until("copying", |ui| ui.brought.len() == 1);
    ui.until_imported(30);
    assert_eq!(ui.brought[0].0, Bring::Copy);
    assert_eq!(ui.brought[0].1.photos, 30);
    assert_eq!(listing(&from), before);
    // Where they came from is remembered.
    let origins = &ui.scene.snapshot.photos.origins;
    let from_card = from.to_string_lossy().replace('\\', "/");
    assert_eq!(origins.len(), 30);
    assert!(origins.values().all(|origin| **origin == *from_card));
    let bytes = |files: Vec<(std::path::PathBuf, Vec<u8>)>| -> Vec<Vec<u8>> {
        files.into_iter().map(|(_, bytes)| bytes).collect()
    };
    assert_eq!(bytes(listing(&into.join("card"))), bytes(before));

    // Photos that are shown already are the same ones after they have moved.
    let desk = dir.path().join("desk");
    write_photo(&desk.join("a.jpg"), 40, 2);
    write_photo(&desk.join("b.jpg"), 41, 2);
    ui.engine.add_folder(desk.clone());
    // A photo is only recognized after a move once its thumbnails are made, and
    // the last report of progress may be older than these two.
    ui.until("their thumbnails", |ui| ui.progress.thumbs_done == 32);
    ui.until_imported(32);
    let scene = ui.scene.clone();
    let photos = &scene.snapshot.photos;
    let id = *photos.id.iter().max().unwrap();
    ui.engine.assign(vec![id], "Group", "Desk");
    let marked = |ui: &Ui| {
        let values = &ui.scene.snapshot.fields.values;
        values.iter().any(|v| v.name == "Desk")
    };
    ui.until("the group", marked);
    let files = vec![desk.join("a.jpg"), desk.join("b.jpg")];
    // One request follows the other, and the second finds nothing left.
    ui.engine.bring(files, Bring::Move, into.clone());
    ui.engine
        .bring(vec![desk.clone()], Bring::Move, into.clone());
    ui.until("moving", |ui| ui.brought.len() == 3);
    assert_eq!((ui.brought[1].1.photos, ui.brought[2].1.photos), (2, 0));
    assert!(listing(&desk).is_empty());
    let inside = |ui: &Ui| {
        ui.engine.locate(id);
        let path = ui.located.get(&id);
        path.is_some_and(|path| path.starts_with(dir.path().join("library")))
    };
    ui.until("the new place", inside);
    ui.until_imported(32);
    assert!(marked(&ui));
    assert!(ui.problems.is_empty(), "{:?}", ui.problems);
}

#[test]
fn everything_works_with_little_memory() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    (0..12).for_each(|i| write_photo(&photos.join(format!("{i}.jpg")), i, 1));
    let mut ui = Ui::start(&dir.path().join("data"));
    let memory = |available: u64| Memory {
        total: 16 << 30,
        available: available << 20,
        app: 0,
    };
    ui.engine.pretend_memory(memory(100));
    ui.until("a shortage", |ui| ui.shortage == Shortage::Severe);
    ui.engine.add_folder(photos);
    ui.until_imported(12);
    let id = ui.scene.snapshot.photos.id[0];
    ui.engine.assign(vec![id], "Rating", "★");
    ui.until("undo is there", |ui| ui.history[0].is_some());
    ui.engine.undo();
    ui.until("it works", |ui| ui.history[0].is_none());
    ui.engine.pretend_memory(memory(9000));
    ui.until("enough", |ui| ui.shortage == Shortage::None);
    assert!(ui.problems.is_empty(), "{:?}", ui.problems);
}

/// What cannot move a photo does not arrange them again.
#[test]
fn photos_are_arranged_again_only_if_they_could_move() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    (0..6).for_each(|i| write_photo(&photos.join(format!("{i}.jpg")), i, 1 + i as u32 % 2));
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until_imported(6);
    group_by(&mut ui, &[Criterion::Day]);
    let first = ui.scene.clone();
    let has = |name: &'static str| {
        move |ui: &Ui| {
            let values = &ui.scene.snapshot.fields.values;
            values
                .iter()
                .any(|v| v.name == name && !v.photos.is_empty())
        }
    };
    let ids = first.snapshot.photos.id.iter().copied();
    ui.engine.assign(ids.take(2).collect(), "Keyword", "Dog");
    ui.until("a keyword", has("Dog"));
    assert!(std::sync::Arc::ptr_eq(&first.layout, &ui.scene.layout));

    // Grouped by it, everything has another place, and one more photo changes that.
    let field = ui.scene.snapshot.fields.keywords().unwrap();
    group_by(&mut ui, &[Criterion::Field(field)]);
    assert_eq!(sizes(&ui.scene, 1), [("Dog", 2), ("No keyword", 4)]);
    let id = ui.scene.snapshot.photos.id[3];
    ui.engine.assign(vec![id], "Keyword", "Dog");
    ui.until("three", |ui| {
        sizes(&ui.scene, 1) == [("Dog", 3), ("No keyword", 3)]
    });
    // A photo that comes or goes counts, too.
    group_by(&mut ui, &[Criterion::Day]);
    write_photo(&photos.join("new.jpg"), 50, 1);
    ui.engine.rescan();
    ui.until("the new one", |ui| ui.scene.base.len() == 7);
    fs::remove_file(photos.join("0.jpg")).unwrap();
    ui.engine.rescan();
    ui.until("one less", |ui| ui.scene.base.len() == 6);
}

/// A layout lists the photos without thumbnails. Some get theirs before it is ready.
#[test]
fn every_thumbnail_is_made_once() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    for i in 0..200 {
        write_photo(&photos.join(format!("{i}.jpg")), i, 1 + i as u32 % 28);
    }
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.until("start", |ui| ui.preferences.is_some());
    let mut preferences = ui.preferences.clone().unwrap();
    ui.engine.add_folder(photos);
    // Arranges them all the time.
    let mut spacing = 100;
    let start = Instant::now();
    while ui.scene.base.len() < 200 || !ui.progress.is_idle() {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "{:?}",
            ui.progress
        );
        spacing = if spacing == 100 { 110 } else { 100 };
        preferences.spacing = spacing;
        ui.engine.set_preferences(preferences.clone());
        let step = Instant::now();
        ui.until("a moment", |_| step.elapsed().as_millis() >= 5);
    }
    // The last report may be older than the last thumbnail.
    ui.until("all", |ui| ui.progress.thumbs_done >= 200);
    ui.until_imported(200);
    assert_eq!(ui.progress.thumbs_done, 200);
}

/// The names of the values that a photo has, by its number in the order of the names.
fn said(ui: &Ui, path: &str) -> Vec<String> {
    let fields = &ui.scene.snapshot.fields;
    let photo = ui.located.iter().find(|(_, at)| at.ends_with(path));
    let photo = photo.unwrap().0;
    let has = |v: &&memories_engine::Value| v.photos.contains(photo);
    let mut names: Vec<String> = fields
        .values
        .iter()
        .filter(has)
        .map(|v| v.name.clone())
        .collect();
    names.sort();
    names
}

/// A catalog with three photos: `a` with everything, `b` with a flag, and one that is on
/// another computer.
fn lightroom(dir: &Path) -> (std::path::PathBuf, Sample) {
    let pictures = dir.join("Pictures");
    write_photo(&pictures.join("2024/a.jpg"), 1, 1);
    write_photo(&pictures.join("b.jpg"), 2, 1);
    write_photo(&pictures.join("c.jpg"), 3, 1);
    let path = dir.join("Lightroom Catalog.lrcat");
    let sample = Sample::new(&path);
    sample.root(1, &format!("{}/", pictures.display()), None);
    sample.root(2, "/no/such/disk/", None);
    let all = "rating = 4, colorLabels = 'Blue', pick = 1";
    sample.photo(10, 1, "2024/", "a", "jpg", all);
    sample.photo(11, 1, "", "b", "jpg", "pick = -1");
    sample.photo(12, 2, "", "x", "jpg", "rating = 5");
    sample.keyword(1, Some("Dog"), None);
    sample.has_keyword(10, 1);
    sample.collection(1, "Italy", None, "collection");
    sample.has_photo(1, 10);
    (path, sample)
}

fn find_all(ui: &mut Ui) {
    for photo in ui.scene.snapshot.photos.id.to_vec() {
        ui.engine.locate(photo);
    }
    let count = ui.scene.snapshot.photos.id.len();
    ui.until("their files", |ui| ui.located.len() == count);
}

#[test]
fn a_lightroom_catalog_is_imported_once() {
    let dir = tempfile::tempdir().unwrap();
    let (path, sample) = lightroom(dir.path());
    drop(sample);
    let before = listing(dir.path());
    let data = tempfile::tempdir().unwrap();
    let mut ui = Ui::start(data.path());
    ui.engine.import_lightroom(path.clone(), false);
    ui.until("Lightroom", |ui| !ui.lightroom.is_empty());
    let done = Lightroom::Done {
        first: true,
        photos: 2,
        changed: 2,
        unknown: 1,
        absent: vec!["/no/such/disk".into()],
    };
    assert_eq!(ui.lightroom, [done]);
    ui.until("the layout", |ui| {
        ui.scene.base.len() == 3
            && ui
                .scene
                .snapshot
                .fields
                .values
                .iter()
                .any(|v| v.name == "Dog")
    });
    find_all(&mut ui);
    assert_eq!(
        said(&ui, "a.jpg"),
        ["Blue", "Dog", "Italy", "Picked", "★★★★"]
    );
    assert_eq!(said(&ui, "b.jpg"), ["Rejected"]);
    assert!(said(&ui, "c.jpg").is_empty());
    assert_eq!(
        listing(dir.path()),
        before,
        "nothing of the user is touched"
    );
    assert!(ui.linked.is_empty());

    // It is one action, and can be undone.
    assert_eq!(ui.history[0].as_deref(), Some("2 photos from Lightroom"));
    ui.engine.undo();
    ui.until("no keyword", |ui| {
        ui.scene
            .snapshot
            .fields
            .values
            .iter()
            .all(|v| v.name != "Dog")
    });
    assert!(said(&ui, "a.jpg").is_empty());
    assert!(ui.problems.is_empty(), "{:?}", ui.problems);
}

#[test]
fn a_linked_lightroom_catalog_is_followed() {
    let dir = tempfile::tempdir().unwrap();
    let (path, sample) = lightroom(dir.path());
    drop(sample);
    let data = tempfile::tempdir().unwrap();
    let lock = dir.path().join("Lightroom Catalog.lrcat.lock");
    fs::write(&lock, "").unwrap();
    let mut ui = Ui::start(data.path());
    ui.engine.import_lightroom(path.clone(), true);
    ui.until("the question", |ui| ui.lightroom == [Lightroom::Waiting]);
    assert!(ui.scene.snapshot.photos.id.is_empty());
    fs::remove_file(&lock).unwrap();
    // The next look would be in half a minute, or after a start.
    drop(ui);
    let mut ui = Ui::start(data.path());
    ui.until("Lightroom", |ui| !ui.lightroom.is_empty());
    ui.until("the link", |ui| {
        ui.linked.len() == 1 && ui.linked[0].1 == path
    });
    ui.until_imported(3);
    find_all(&mut ui);
    assert_eq!(said(&ui, "a.jpg").len(), 5);
    // Here the user is right.
    let id = *ui
        .located
        .iter()
        .find(|(_, at)| at.ends_with("b.jpg"))
        .unwrap()
        .0;
    ui.engine.assign(vec![id], "Rating", "★");
    ui.until("a star", |ui| said(ui, "b.jpg") == ["Rejected", "★"]);
    drop(ui);

    // Things change there, and a photo is new.
    write_photo(&dir.path().join("Pictures/d.jpg"), 4, 1);
    let sample = Sample::new(&path);
    sample.set(10, "rating = 2, pick = 0");
    sample.set(11, "rating = 3");
    sample.loses_keyword(10, 1);
    sample.photo(13, 1, "", "d", "jpg", "rating = 5");
    drop(sample);
    let mut ui = Ui::start(data.path());
    ui.until("the changes", |ui| !ui.lightroom.is_empty());
    let Lightroom::Done {
        first: false,
        photos: 3,
        changed: 2,
        ..
    } = ui.lightroom[0]
    else {
        panic!("{:?}", ui.lightroom)
    };
    ui.until_imported(4);
    find_all(&mut ui);
    ui.until("the stars", |ui| said(ui, "d.jpg") == ["★★★★★"]);
    assert_eq!(said(&ui, "a.jpg"), ["Blue", "Italy", "★★"]);
    assert_eq!(said(&ui, "b.jpg"), ["Rejected", "★"]);

    // A photo that Lightroom knew before it was here.
    ui.engine.unlink(ui.linked[0].0);
    ui.until("no link", |ui| ui.linked.is_empty());
    assert_eq!(said(&ui, "a.jpg"), ["Blue", "Italy", "★★"]);
    assert!(ui.problems.is_empty(), "{:?}", ui.problems);
}

#[test]
fn something_else_than_a_lightroom_catalog_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("no.lrcat");
    fs::write(&path, "nothing that anybody could read as a database").unwrap();
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.import_lightroom(path, true);
    ui.until("a problem", |ui| ui.problems.len() == 1);
    assert!(
        ui.problems[0].contains("not a catalog of Lightroom"),
        "{:?}",
        ui.problems
    );
    ui.engine
        .import_lightroom(dir.path().join("none.lrcat"), false);
    ui.until("another", |ui| {
        ui.problems.len() == 2 && ui.linked.is_empty()
    });
}

#[test]
fn there_is_a_backup_each_day_and_one_can_go_back() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    (0..3).for_each(|i| write_photo(&photos.join(format!("{i}.jpg")), i, 1));
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until_imported(3);
    ui.until("the first one", |ui| ui.backups.len() == 1);
    drop(ui);

    // Not at each start.
    let second = dir.path().join("other disk/backups");
    let mut ui = Ui::start(&data);
    ui.until_imported(3);
    let ids = ui.scene.snapshot.photos.id.to_vec();
    ui.engine.assign(ids, "Group", "Rome");
    let rome = |ui: &Ui| {
        ui.scene
            .snapshot
            .fields
            .values
            .iter()
            .any(|v| v.name == "Rome")
    };
    ui.until("a group", rome);
    assert_eq!(ui.backups.len(), 1);
    // Their names have seconds.
    std::thread::sleep(Duration::from_millis(1100));
    let mut preferences = ui.preferences.clone().unwrap();
    preferences.backup = Some(second.clone());
    ui.engine.set_preferences(preferences);
    ui.engine.back_up();
    ui.until("another one", |ui| ui.backups.len() == 2);
    let [with, without] = &ui.backups[..] else {
        panic!()
    };
    let (with, without) = (with.path.clone(), without.path.clone());
    let copy = second.join(with.file_name().unwrap());
    assert_eq!(fs::read(&copy).unwrap(), fs::read(&with).unwrap());
    // Not while the library is open.
    assert!(restore_backup(&data, &without).is_err());
    drop(ui);

    restore_backup(&data, &without).unwrap();
    let mut ui = Ui::start(&data);
    ui.until_imported(3);
    assert!(!rome(&ui));
    assert_eq!(ui.progress.thumbs_done, 0, "thumbnails are still good");
    let reasons: Vec<Reason> = ui.backups.iter().map(|b| b.reason).collect();
    assert_eq!(reasons, [Reason::Restore, Reason::Usual, Reason::Usual]);
    drop(ui);
    restore_backup(&data, &copy).unwrap();
    let mut ui = Ui::start(&data);
    ui.until("the group again", rome);
    assert!(ui.problems.is_empty(), "{:?}", ui.problems);

    // A second place for backups that cannot be written to is told of so that it is seen.
    assert!(ui.critical.is_empty(), "{:?}", ui.critical);
    ui.until("the preferences", |ui| ui.preferences.is_some());
    let mut preferences = ui.preferences.clone().unwrap();
    preferences.backup = Some(copy.clone());
    ui.engine.set_preferences(preferences);
    ui.engine.back_up();
    ui.until("the failure", |ui| {
        ui.critical
            .iter()
            .any(|text| text.contains("backup has failed"))
    });
}

#[test]
fn a_view_shows_its_photos_and_follows_changes() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    for i in 0..6 {
        write_photo(&photos.join(format!("{i}.jpg")), i, 1 + i as u32 % 2);
    }
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until_imported(6);
    let ids = ui.scene.snapshot.photos.id.to_vec();
    let view = View {
        title: "Chosen".into(),
        photos: vec![ids[4], ids[1], ids[2]],
        value: None,
        criteria: vec![Criterion::Day],
    };
    ui.engine.open_view(7, view);
    ui.until("the view", |ui| ui.views.contains_key(&7));
    let scene = ui.views[&7].clone();
    let mut shown: Vec<PhotoId> = (0..3).map(|i| scene.photo_id(i)).collect();
    shown.sort_unstable();
    assert_eq!(shown, [ids[1], ids[2], ids[4]]);
    assert_eq!(scene.labels, ["Chosen", "2024-06-01", "2024-06-02"]);
    assert_eq!(ui.scene.base.len(), 6, "the main view is not affected");

    fs::remove_file(photos.join("2.jpg")).unwrap();
    ui.engine.rescan();
    ui.until("the change", |ui| ui.views[&7].base.len() == 2);
    ui.engine.close_view(7);
    ui.until("the main view", |ui| ui.scene.base.len() == 5);
    ui.views.clear();
    fs::remove_file(photos.join("4.jpg")).unwrap();
    ui.engine.rescan();
    ui.until("another change", |ui| ui.scene.base.len() == 4);
    assert!(ui.views.is_empty());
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
    rename(&photos, &dir.path().join("elsewhere"));
    ui.engine.rescan();
    ui.until("offline", |ui| ui.scene.snapshot.folders[0].offline);
    assert_eq!(ui.scene.base.len(), 3);

    let epoch = ui.scene.epoch;
    ui.engine.remove_folder(folder);
    ui.until("removed", |ui| ui.scene.snapshot.folders.is_empty());
    assert!(ui.scene.base.is_empty() && ui.scene.epoch > epoch);
}

/// Photos are recognized by their contents wherever they turn up.
#[test]
fn finds_photos_again_after_everything_moved() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    for i in 0..8 {
        write_photo(
            &photos.join(format!("old/{}/{i}.jpg", i % 2)),
            i,
            1 + i as u32 % 2,
        );
    }
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails", |ui| ui.progress.thumbs_done == 8);
    ui.until_imported(8);
    let before = ui.scene.clone();

    // Another structure and other names. One is also copied.
    for i in 0..8 {
        let from = photos.join(format!("old/{}/{i}.jpg", i % 2));
        let to = photos.join(format!("sorted/{}/deep/holiday {i}.JPG", i / 3));
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::rename(from, to).unwrap();
    }
    fs::copy(
        photos.join("sorted/0/deep/holiday 1.JPG"),
        photos.join("sorted/copy.jpg"),
    )
    .unwrap();
    ui.engine.rescan();
    ui.until("the move", |ui| {
        ui.scene.base.len() == 8
            && ui.scene.copies.iter().sum::<u32>() == 9
            && ui.progress.is_idle()
            && ui.progress.thumbs_done == 9
    });
    let known = &ui.scene.snapshot.photos;
    assert_eq!(known.len(), 9, "eight moved photos and one real copy");
    assert_eq!(known.id.to_vec()[..8], before.snapshot.photos.id.to_vec());
    assert!(known.missing.iter().all(|missing| !missing));

    // The root gets a new name, and the user says where it is.
    let elsewhere = dir.path().join("elsewhere");
    rename(&photos, &elsewhere);
    let folder = ui.scene.snapshot.folders[0].id;
    ui.engine.move_folder(folder, elsewhere.clone());
    let photos = elsewhere;
    ui.until("the remapped folder", |ui| {
        ui.scene.snapshot.folders[0].path == photos && ui.progress.is_idle()
    });
    assert_eq!(ui.scene.base.len(), 8);

    // It gets another name and is simply added again.
    let renamed = dir.path().join("renamed");
    rename(&photos, &renamed);
    ui.engine.add_folder(renamed);
    ui.until("the new root", |ui| {
        let snapshot = &ui.scene.snapshot;
        let new = snapshot.folders.get(1).map(|f| f.id);
        ui.progress.is_idle() && snapshot.photos.folder.iter().all(|f| Some(*f) == new)
    });
    assert_eq!(ui.scene.snapshot.photos.len(), 9);
    assert_eq!(ui.progress.thumbs_done, 9, "no thumbnail was made again");
    // Originals open from the new place.
    let photo = ui.scene.snapshot.photos.id[3];
    ui.engine.want(vec![want(photo, Source::Original(300))]);
    ui.until("original", |ui| !ui.originals.is_empty());
    assert_eq!(ui.problems, Vec::<String>::new());
}

/// What was looked at, left and looked at again at once was sometimes never shown.
#[test]
fn an_original_comes_each_time_it_is_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    write_photo(&photos.join("a.jpg"), 1, 1);
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos);
    ui.until_imported(1);
    let photo = ui.scene.snapshot.photos.id[0];
    for _ in 0..1000 {
        ui.engine.want(vec![want(photo, Source::Original(300))]);
        ui.until("original", |ui| !ui.originals.is_empty());
        ui.originals.clear();
        ui.engine.want(Vec::new());
    }
}

#[test]
fn finds_identical_and_converted_copies() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    for i in 0..6 {
        write_photo(&photos.join(format!("{i}.jpg")), i * 31 + 1, 1 + i as u32);
    }
    fs::create_dir(photos.join("copies")).unwrap();
    fs::copy(photos.join("1.jpg"), photos.join("copies/same.jpg")).unwrap();
    // The third photo, saved again as a smaller PNG without its metadata.
    let original = memories_codec::image::decode(&fs::read(photos.join("3.jpg")).unwrap());
    let small = original.unwrap().shrunk(200, 133);
    let mut encoder = png::Encoder::new(
        fs::File::create(photos.join("copies/other.png")).unwrap(),
        200,
        133,
    );
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&small.rgb).unwrap();
    writer.finish().unwrap();

    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails", |ui| ui.progress.thumbs_done == 8);
    ui.until("the import", |ui| {
        ui.scene.base.len() == 6 && ui.progress.is_idle()
    });
    ui.engine.find_duplicates();
    ui.until("duplicates", |ui| ui.scene.duplicates);
    assert_eq!(ui.duplicates_found, [2]);
    let mut labels = ui.scene.labels.clone();
    labels.sort();
    assert_eq!(labels, ["Converted", "Duplicates", "Identical"]);
    let shown: Vec<PhotoId> = (0..ui.scene.base.len())
        .map(|i| ui.scene.photo_id(i))
        .collect();
    shown.iter().for_each(|&photo| ui.engine.locate(photo));
    ui.until("paths", |ui| ui.located.len() == 4);
    let mut paths: Vec<_> = ui.located.values().cloned().collect();
    paths.sort();
    let expected = ["1.jpg", "3.jpg", "copies/other.png", "copies/same.jpg"];
    assert_eq!(paths, expected.map(|path| photos.join(path)));

    ui.engine.show_all_photos();
    ui.until("all photos", |ui| !ui.scene.duplicates);
    assert_eq!(ui.scene.base.len(), 6, "every picture is shown once");

    // Finding none is a result as well, not a problem.
    ui.engine.remove_folder(ui.scene.snapshot.folders[0].id);
    ui.engine.find_duplicates();
    ui.until("no duplicates", |ui| ui.duplicates_found == [2, 0]);
    assert_eq!(ui.problems, Vec::<String>::new());
}

#[test]
fn exposures_of_the_same_scene_are_one_picture() {
    use memories_testkit::exif::Shot;
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    fs::create_dir(&photos).unwrap();
    write_photo(&photos.join("0.jpg"), 3, 1);
    // From the middle to both sides, as cameras do it.
    let shots = [(250, 0), (500, -1), (125, 1), (1000, -2), (60, 2)];
    for (i, (time, bias)) in shots.into_iter().enumerate() {
        let file = jpeg(&JpegSpec {
            width: 300,
            height: 200,
            seed: 7,
            exif: Some(Exif {
                make: "SONY",
                model: "ILCE-7M4",
                taken: &format!("2024:07:01 12:00:0{}", i / 3),
                orientation: 1,
                gps: None,
                shot: Some(Shot {
                    time: [1, time],
                    aperture: [8, 1],
                    iso: 100,
                    bias: [bias, 1],
                    focal: 24,
                    bracket: true,
                    lens: "FE 24-105mm F4 G OSS",
                }),
            }),
            ..Default::default()
        });
        fs::write(photos.join(format!("DSC0100{i}.jpg")), file).unwrap();
    }
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until("one picture for all five", |ui| {
        ui.scene.snapshot.photos.len() == 6 && ui.scene.base.len() == 2 && ui.progress.is_idle()
    });
    assert_eq!(ui.scene.brackets.len(), 1);
    assert!(ui.scene.bursts.is_empty());
    let (shown, all) = ui.scene.brackets.iter().next().unwrap();
    let (shown, all) = (*shown, all.clone());
    let columns = &ui.scene.snapshot.photos;
    let biases: Vec<i16> = all
        .iter()
        .map(|photo| columns.shot[columns.position(*photo).unwrap()].bias)
        .collect();
    assert_eq!(biases, [-200, -100, 0, 100, 200]);
    assert_eq!(shown, all[2]);
    let lens = columns.lens[columns.position(shown).unwrap()];
    let lenses = &ui.scene.snapshot.lenses;
    assert!(lenses
        .iter()
        .any(|known| known.id == lens && known.name.starts_with("FE 24")));

    // They look the same here, and still nobody is asked whether they are.
    ui.until("thumbnails on the disk", |ui| {
        let prints = &ui.scene.snapshot.photos.fingerprint;
        prints.iter().all(|print| *print != 0)
    });
    ui.engine.find_duplicates();
    ui.until("the search", |ui| ui.duplicates_found == [0]);
    assert!(ui.scene.snapshot.photos.pairs.is_empty());
    // The user picks another one.
    ui.engine.assign(vec![all[4]], "Flag", "Picked");
    ui.until("the picked one", |ui| {
        ui.scene.brackets.contains_key(&all[4])
    });
    assert_eq!(ui.scene.base.len(), 2);
}

#[test]
fn merged_exposures_are_shown_instead_of_the_photo() {
    use memories_codec::{encode, image::decode, image::Image};
    use memories_engine::{EditChange, Rgba};
    use memories_testkit::exif::Shot;
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    fs::create_dir(&photos).unwrap();
    let rgb = memories_testkit::photo::rgb_pixels(600, 400, 5);
    for (i, steps) in [0, -2, 2].into_iter().enumerate() {
        let mut image = Image::new(600, 400);
        for (to, from) in image.rgb.iter_mut().zip(&rgb) {
            let light = (*from as f32 / 255.0).powf(2.2) * 2f32.powi(steps);
            *to = (light.min(1.0).powf(1.0 / 2.2) * 255.0) as u8;
        }
        let exif = Exif {
            make: "SONY",
            model: "ILCE-7M4",
            taken: "2024:07:01 12:00:00",
            orientation: 1,
            gps: None,
            shot: Some(Shot {
                time: [1, 1000 >> (steps + 2)],
                aperture: [8, 1],
                iso: 100,
                bias: [steps, 1],
                focal: 24,
                bracket: true,
                lens: "FE 24-105mm F4 G OSS",
            }),
        };
        let exif = exif.to_app1();
        let file = encode::jpeg(&image, 92, None).unwrap();
        let length = (exif.len() as u16 + 2).to_be_bytes();
        let parts = [&[0xFF, 0xD8, 0xFF, 0xE1], &length[..], &exif, &file[2..]];
        fs::write(photos.join(format!("DSC0100{i}.jpg")), parts.concat()).unwrap();
    }
    let files = || -> Vec<Vec<u8>> {
        let read = |i| fs::read(photos.join(format!("DSC0100{i}.jpg"))).unwrap();
        (0..3).map(read).collect()
    };
    let before = files();

    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until("the series", |ui| {
        ui.scene.brackets.len() == 1 && ui.progress.thumbs_done == 3 && ui.progress.is_idle()
    });
    let shown = *ui.scene.brackets.keys().next().unwrap();
    let look = |ui: &mut Ui| {
        ui.originals.clear();
        ui.engine.want(vec![want(shown, Source::Original(600))]);
        ui.until("original", |ui| !ui.originals.is_empty());
        ui.engine.want(Vec::new());
        ui.originals.pop().unwrap().rgba.clone()
    };
    // How much of it is white or black.
    let lost = |rgba: &[u8]| {
        let pixels = rgba.as_chunks::<4>().0;
        let ends = pixels.iter().filter(|[r, g, b, _]| {
            [r, g, b].iter().all(|v| **v >= 250) || [r, g, b].iter().all(|v| **v < 12)
        });
        ends.count() * 1000 / pixels.len()
    };
    let plain = look(&mut ui);
    ui.engine.merge(vec![shown]);
    let merged = |ui: &Ui| ui.scene.snapshot.photos.edit(shown).merged;
    ui.until("the merged picture", |ui| {
        merged(ui) && ui.progress.is_idle()
    });
    assert_eq!(ui.problems, Vec::<String>::new());
    assert_eq!(ui.scene.base.len(), 1, "still one picture");
    let first = look(&mut ui);
    assert!(first != plain && first.len() == plain.len());
    assert!(
        lost(&first) <= lost(&plain),
        "{} {}",
        lost(&first),
        lost(&plain)
    );
    assert_eq!(fs::read_dir(data.join("merged")).unwrap().count(), 1);

    // It can be changed like any photo, and exported.
    ui.engine.edit(vec![shown], EditChange::Turn(true));
    ui.until("it is turned", |ui| {
        ui.scene.snapshot.photos.edit(shown).turns == 1
    });
    assert!(merged(&ui));
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    let format = memories_engine::ExportFormat::Jpeg;
    ui.engine.export(vec![shown], format, out.clone());
    ui.until("the export", |ui| !ui.exported.is_empty());
    let file = fs::read_dir(&out).unwrap().next().unwrap().unwrap().path();
    let exported = decode(&fs::read(file).unwrap()).unwrap();
    assert_eq!((exported.width, exported.height), (400, 600));
    let back = Rgba::from(&exported.oriented(8));
    let far = |other: &[u8]| {
        let all = back.pixels.iter().zip(other);
        all.map(|(a, b)| a.abs_diff(*b) as u64).sum::<u64>() / other.len() as u64
    };
    assert!(
        far(&first) < 6 && far(&first) < far(&plain),
        "{} {}",
        far(&first),
        far(&plain)
    );

    // Undone and done again, and still there after the next start.
    ui.engine.undo();
    ui.engine.undo();
    ui.until("the photo itself", |ui| !merged(ui));
    assert_eq!(look(&mut ui), plain);
    ui.engine.edit(vec![shown], EditChange::Merged(true));
    ui.until("merged again", merged);
    drop(ui);
    let mut ui = Ui::start(&data);
    ui.until("the next start", |ui| ui.scene.base.len() == 1);
    assert!(merged(&ui));
    assert_eq!(look(&mut ui), first);
    assert!(files() == before, "no file was changed");
}

fn write_png(path: &Path, image: &memories_codec::image::Image) {
    let file = fs::File::create(path).unwrap();
    let mut encoder = png::Encoder::new(file, image.width, image.height);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&image.rgb).unwrap();
    writer.finish().unwrap();
}

#[test]
fn the_user_decides_about_what_may_be_the_same_picture() {
    use memories_codec::image::{decode, Image};
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    let path = |name: &str| photos.join(name);
    for i in 0..5 {
        write_photo(&path(&format!("IMG_000{i}.jpg")), i * 31 + 1, 1 + i as u32);
    }
    let original = |i: u32| decode(&fs::read(path(&format!("IMG_000{i}.jpg"))).unwrap()).unwrap();
    // A part of the second one, and the fourth one turned. Neither says anything about itself.
    let whole = original(1);
    let mut part = Image::new(270, 180);
    for (y, row) in part.rgb.chunks_mut(270 * 3).enumerate() {
        let from = ((y + 12) * 300 + 20) * 3;
        row.copy_from_slice(&whole.rgb[from..from + 270 * 3]);
    }
    write_png(&path("IMG_0001-edited.png"), &part);
    write_png(&path("turned.png"), &original(3).oriented(6));

    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails on the disk", |ui| {
        let prints = &ui.scene.snapshot.photos.fingerprint;
        prints.len() == 7 && prints.iter().all(|print| *print != 0)
    });
    ui.engine.find_duplicates();
    ui.until("the search", |ui| {
        ui.duplicates_found == [0] && !ui.scene.snapshot.photos.pairs.is_empty()
    });
    let pairs = ui.scene.snapshot.photos.pairs.clone();
    for photo in ui.scene.snapshot.photos.id.iter() {
        ui.engine.locate(*photo);
    }
    ui.until("paths", |ui| ui.located.len() == 7);
    let id = |ui: &Ui, name: &str| {
        let mut all = ui.located.iter();
        *all.find(|(_, own)| **own == path(name)).unwrap().0
    };
    let ordered = |a: PhotoId, b: PhotoId| (a.min(b), a.max(b));
    let cropped = ordered(id(&ui, "IMG_0001.jpg"), id(&ui, "IMG_0001-edited.png"));
    let turned = ordered(id(&ui, "IMG_0003.jpg"), id(&ui, "turned.png"));
    let mut expected = [cropped, turned];
    expected.sort();
    assert_eq!(pairs.keys().copied().collect::<Vec<_>>(), expected);
    assert!(pairs.values().all(|pair| pair.likely > 80), "{pairs:?}");
    // Nothing was joined by itself.
    assert_eq!(ui.scene.base.len(), 7);

    for (a, b) in [cropped, turned, (cropped.0, turned.1)] {
        ui.engine.compare([a, b]);
    }
    ui.until("the differences", |ui| ui.compared.len() == 3);
    let find = |(a, b)| ui.compared.iter().find(|c| c.photos == [a, b]).unwrap();
    let light = |pair| {
        let image = find(pair).negative.clone().unwrap();
        let sum: u64 = image.pixels.iter().map(|v| *v as u64).sum();
        sum / image.pixels.len() as u64
    };
    let what = |pair| {
        let seen = find(pair);
        (seen.turned, seen.mirrored, seen.cropped)
    };
    assert_eq!(
        (what(cropped), what(turned)),
        ((false, false, true), (true, false, false))
    );
    let all = [cropped, turned, (cropped.0, turned.1)].map(light);
    assert!(all[0] > 240 && all[1] > 240 && all[2] < 225, "{all:?}");

    ui.engine.tell_same([turned.0, turned.1], Some(false));
    ui.engine.tell_same([cropped.0, cropped.1], Some(true));
    ui.until("they are copies", |ui| ui.scene.base.len() == 6);
    let photos = &ui.scene.snapshot.photos;
    let picture = |photo| photos.picture[photos.position(photo).unwrap()];
    assert!(picture(cropped.0) != 0 && picture(cropped.0) == picture(cropped.1));
    assert_eq!((picture(turned.0), picture(turned.1)), (0, 0));
    // Another search asks nothing again.
    ui.engine.find_duplicates();
    ui.until("the second search", |ui| ui.duplicates_found == [0, 1]);
    let told = |ui: &Ui| {
        let pairs = ui.scene.snapshot.photos.pairs.clone();
        pairs.values().map(|pair| pair.same).collect::<Vec<_>>()
    };
    assert_eq!(told(&ui).len(), 2);
    assert!(told(&ui).iter().all(Option::is_some));
    ui.engine.show_all_photos();
    // It can be taken back.
    ui.engine.tell_same([cropped.0, cropped.1], None);
    ui.until("they are apart", |ui| {
        !ui.scene.duplicates && ui.scene.base.len() == 7
    });
    assert_eq!(ui.problems, Vec::<String>::new());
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

/// The same library, imported with and without a GPU.
#[test]
fn a_gpu_makes_the_same_thumbnails() {
    if memories_gpu::Gpu::for_test().is_none() {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    for i in 0..40 {
        write_photo(&photos.join(format!("{i:02}.jpg")), i, 1);
    }
    // Progressive files are beyond the GPU decoder, damaged ones beyond any.
    let progressive = jpeg(&JpegSpec {
        progressive: true,
        ..Default::default()
    });
    fs::write(photos.join("90.jpg"), progressive).unwrap();
    let mut damaged = fs::read(photos.join("05.jpg")).unwrap();
    let middle = damaged.len() / 2;
    damaged[middle..middle + 30].fill(0x55);
    fs::write(photos.join("91.jpg"), damaged).unwrap();

    let mut results = Vec::new();
    for gpus in [GpuImport::Off, GpuImport::Any] {
        let mut ui = Ui::with_gpus(&dir.path().join(format!("{gpus:?}")), gpus);
        ui.engine.add_folder(photos.clone());
        ui.until("thumbnails", |ui| {
            ui.progress.thumbs_done >= 41 && ui.progress.is_idle()
        });
        // The damaged file is recognized as a copy soon after the import.
        ui.until("scene", |ui| {
            ui.scene.snapshot.photos.len() == 42 && ui.scene.base.len() == 41
        });
        // Each GPU that imports says so, and there can be more than one.
        assert_eq!(
            ui.importer.is_empty(),
            gpus == GpuImport::Off,
            "{:?}",
            ui.importer
        );
        let ids = ui.scene.snapshot.photos.id.to_vec();
        let size = ThumbSize::new(256).unwrap();
        let wants = ids[..41].iter().map(|&id| want(id, Source::Thumb(size)));
        ui.engine.want(wants.collect());
        ui.until("images", |ui| ui.thumbs.len() == 41);
        let thumbs = ids[..41].iter().map(|id| ui.thumbs[id].clone());
        results.push(thumbs.collect::<Vec<_>>());
    }
    for (i, (cpu, gpu)) in results[0].iter().zip(&results[1]).enumerate() {
        assert_eq!((cpu.width, cpu.height), (gpu.width, gpu.height));
        let decode =
            |t: &memories_engine::Thumb| memories_codec::bc1::decode(&t.bc1, t.width, t.height);
        let (mean, _) = memories_duplicates::difference(&decode(cpu), &decode(gpu));
        assert!(mean < 3.0, "photo {i} differs by {mean}");
    }
}

/// How fast a new folder appears, before any thumbnail is made.
///
/// Run with: cargo test --release -p memories-engine -- --ignored --nocapture
#[test]
#[ignore = "measurement"]
fn measure_reading_headers() {
    const PHOTOS: usize = 16_000;
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    write_photo(&photos.join("0.jpg"), 1, 1);
    let mut file = fs::read(photos.join("0.jpg")).unwrap();
    // Data after the image is ignored, but makes the header read full size.
    file.resize(200 << 10, 0);
    for i in 0..PHOTOS {
        let path = photos.join(format!("{}/{i}.jpg", i % 40));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        // Different sizes, or each would look like a moved copy of the others.
        file.push(0);
        fs::write(path, &file).unwrap();
    }
    let _ = std::process::Command::new("sync").status();
    let cold = fs::write("/proc/sys/vm/drop_caches", "3").is_ok();
    let mut ui = Ui::start(&data);
    let start = Instant::now();
    ui.engine.add_folder(photos);
    ui.until("the scan", |ui| ui.progress.files_left > 0);
    let scan = start.elapsed();
    // Reported ten times per second, while layouts come twice per second.
    ui.until("headers", |ui| ui.progress.files_left == 0);
    let speed = PHOTOS as f64 / (start.elapsed() - scan).as_secs_f64();
    println!("headers: scan {scan:?}, then {speed:.0} photos/s, cold cache: {cold}");
}

#[test]
#[ignore = "measurement"]
fn measure_importing_24_megapixel_photos() {
    const PHOTOS: u64 = 80;
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    fs::create_dir(&photos).unwrap();
    let mut file = jpeg(&JpegSpec {
        width: 6000,
        height: 4000,
        ..Default::default()
    });
    for i in 0..PHOTOS {
        file.push(0);
        fs::write(photos.join(format!("{i}.jpg")), &file).unwrap();
    }
    let _ = std::process::Command::new("sync").status();
    let cold = fs::write("/proc/sys/vm/drop_caches", "3").is_ok();
    let mut ui = Ui::start(&data);
    let start = Instant::now();
    ui.engine.add_folder(photos);
    ui.until("import", |ui| ui.progress.thumbs_done == PHOTOS as usize);
    let speed = PHOTOS as f64 / start.elapsed().as_secs_f64();
    println!("import: {speed:.1} photos/s, cold cache: {cold}");
}

/// Such a file has a JPEG for each eye. A camera often writes the first one as a file of
/// its own as well.
#[test]
fn photos_in_3d_are_shown_like_others() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    let eye = |seed, width| {
        jpeg(&JpegSpec {
            width,
            height: 480,
            seed,
            ..Default::default()
        })
    };
    fs::create_dir(&photos).unwrap();
    // The other eye is not what is shown, however large it is.
    let both = [eye(1, 640), eye(2, 900)].concat();
    fs::write(photos.join("HNI_0001.MPO"), both).unwrap();
    fs::write(photos.join("HNI_0001.JPG"), eye(1, 640)).unwrap();
    fs::write(
        photos.join("HNI_0002.MPO"),
        [eye(3, 640), eye(4, 640)].concat(),
    )
    .unwrap();
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos);
    ui.until("thumbnails", |ui| ui.progress.thumbs_done == 3);
    ui.until("the copy", |ui| ui.scene.base.len() == 2);
    assert_eq!(ui.scene.snapshot.photos.width.to_vec(), [640; 3]);
    assert!(ui.scene.troubles.is_empty());
    assert_eq!((ui.scene.numbers.photos, ui.scene.numbers.copies), (2, 0));
    let mut kinds: Vec<_> = (0..2).map(|index| ui.scene.kinds(index)).collect();
    kinds.iter_mut().for_each(|kinds| kinds.sort_unstable());
    kinds.sort_unstable();
    assert_eq!(kinds, [vec!["JPG", "MPO"], vec!["MPO"]]);
}

#[test]
fn raw_files_are_shown_and_found_again() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    write_photo(&photos.join("both.jpg"), 3, 1);
    let preview = jpeg(&JpegSpec {
        width: 1200,
        height: 800,
        ..Default::default()
    });
    let small = &preview[..0];
    let paired = raw::file(raw::Layout::Strip, small, &preview, 1);
    fs::write(photos.join("both.cr2"), &paired).unwrap();
    let alone = raw::file(raw::Layout::Cr3, small, &preview, 8);
    fs::write(photos.join("alone.cr3"), &alone).unwrap();

    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails", |ui| ui.progress.thumbs_done == 2);
    ui.until_imported(2);
    let known = ui.scene.snapshot.photos.clone();
    let row = (0..2)
        .find(|&row| known.width[row] == 800)
        .expect("the upright one");
    assert_eq!(known.height[row], 1200);
    let (single, both) = (known.id[row], known.id[1 - row]);
    ui.engine.want(vec![want(single, Source::Original(1200))]);
    ui.until("the preview", |ui| !ui.originals.is_empty());
    // As stored, with the turn that drawing applies.
    let preview = &ui.originals[0];
    assert_eq!((preview.width, preview.height), (1200, 800));
    assert!(preview.orientation == 8 && preview.full);

    // The RAW file of a pair is sorted into another folder. Give the engine a
    // moment, because it hashes such files only when it has nothing else to do.
    let mut found = false;
    for attempt in 0..50 {
        std::thread::sleep(Duration::from_millis(100));
        let catalog = memories_catalog::Catalog::open(&data.join("catalog.db")).unwrap();
        found = !catalog
            .same_raw_size(paired.len() as u64)
            .unwrap()
            .is_empty();
        if found {
            break;
        }
        assert!(attempt < 49, "the RAW file was never hashed");
    }
    assert!(found);
    fs::create_dir(photos.join("raw")).unwrap();
    fs::rename(photos.join("both.cr2"), photos.join("raw/renamed.cr2")).unwrap();
    fs::rename(photos.join("alone.cr3"), photos.join("raw/alone.cr3")).unwrap();
    for _ in 0..2 {
        ui.engine.rescan();
        ui.until("the scan", |ui| ui.progress.is_idle());
        std::thread::sleep(Duration::from_millis(300));
        ui.until("the end", |ui| ui.progress.is_idle());
    }
    let after = &ui.scene.snapshot.photos;
    assert_eq!(after.id, known.id, "no new photo appeared");
    assert_eq!(after.missing, [false, false]);
    ui.engine.locate(both);
    ui.until("the path", |ui| ui.located.contains_key(&both));
    assert_eq!(ui.with_raw, [both]);
}

#[test]
fn identical_files_are_shown_once() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    for i in 0..4 {
        write_photo(&photos.join(format!("{i}.jpg")), i, 1);
    }
    for name in ["x.jpg", "y.jpg"] {
        fs::copy(photos.join("2.jpg"), photos.join(name)).unwrap();
    }
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails", |ui| ui.progress.thumbs_done == 6);
    ui.until("one of each", |ui| {
        ui.scene.base.len() == 4 && ui.scene.copies.contains(&3) && ui.progress.is_idle()
    });
    let index = (0..4)
        .find(|&i| ui.scene.copies[i] == 3)
        .expect("one with copies");
    assert_eq!(ui.scene.copies.iter().sum::<u32>(), 6);
    let copies = ui.scene.copies_of(index);
    assert_eq!(copies.len(), 3);
    assert_eq!(ui.scene.photo_id(index), copies[0]);

    // All of them can be seen in a view, and one takes the place of another.
    let view = View {
        title: "Copies".into(),
        photos: copies.clone(),
        value: None,
        criteria: Vec::new(),
    };
    ui.engine.open_view(1, view);
    ui.until("the copies", |ui| {
        ui.views.get(&1).is_some_and(|v| v.base.len() == 3)
    });
    ui.engine.locate(copies[0]);
    ui.until("the path", |ui| ui.located.contains_key(&copies[0]));
    fs::remove_file(&ui.located[&copies[0]]).unwrap();
    ui.engine.rescan();
    ui.until("the next copy", |ui| {
        ui.scene.copies.iter().sum::<u32>() == 5 && ui.scene.base.len() == 4
    });
}

#[test]
fn videos_are_shown_among_photos() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    write_photo(&photos.join("1.jpg"), 1, 3);
    // They belong to other files of the same name neither as RAW nor as copies.
    let phone = Mp4 {
        rotation: 90,
        ..Default::default()
    };
    fs::write(photos.join("1.mp4"), mp4(&phone)).unwrap();
    fs::write(photos.join("again.mp4"), mp4(&phone)).unwrap();
    let pictures = [2, 3, 4].map(|seed| {
        let spec = JpegSpec {
            width: 300,
            height: 200,
            seed,
            ..Default::default()
        };
        jpeg(&spec)
    });
    fs::write(photos.join("2.AVI"), avi(&pictures, [300, 200], 500)).unwrap();
    fs::write(photos.join("broken.mov"), b"\0\0\0\x08moov").unwrap();
    let before = listing(&photos);

    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails", |ui| ui.progress.thumbs_done == 4);
    ui.until_imported(3);
    assert_eq!(ui.progress.failed, 1);
    let numbers = &ui.scene.numbers;
    assert_eq!((numbers.photos, numbers.videos, numbers.copies), (1, 2, 1));
    let size: usize = before.iter().map(|(_, file)| file.len()).sum();
    assert_eq!(numbers.size, size as u64 - 8);

    let find = |ui: &Ui, kind| (0..3).find(|&i| ui.scene.kinds(i) == [kind]).unwrap();
    let (film, old) = (find(&ui, "MP4"), find(&ui, "AVI"));
    let scene = ui.scene.clone();
    assert!(scene.is_video(film) && !scene.is_video(find(&ui, "JPG")));
    assert_eq!((scene.duration(film), scene.duration(old)), (12_500, 1500));
    assert_eq!(scene.copies[film], 2);
    let row = |index| {
        let photos = &scene.snapshot.photos;
        let row = photos.position(scene.photo_id(index)).unwrap();
        [photos.width[row], photos.height[row]]
    };
    assert_eq!((row(film), row(old)), ([360, 640], [300, 200]));

    // The one with pictures shows the first of them, and the other a sign.
    let small = Source::Thumb(ThumbSize::new(64).unwrap());
    let [film, old] = [film, old].map(|index| scene.photo_id(index));
    let wants = vec![
        want(film, small),
        want(old, small),
        want(old, Source::Original(300)),
    ];
    ui.engine.want(wants);
    ui.until("pictures", |ui| {
        ui.thumbs.len() == 2 && ui.originals.len() == 1
    });
    let original = &ui.originals[0];
    assert_eq!(
        (original.photo, original.width, original.height),
        (old, 300, 200)
    );
    let expected = memories_codec::image::decode(&pictures[0]).unwrap();
    assert_eq!(
        original.rgba.as_chunks::<4>().0[777][..3],
        expected.rgb[777 * 3..][..3]
    );

    // Nothing is exported of them, and the photo still is.
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    let all = (0..3).map(|i| scene.photo_id(i)).collect();
    ui.engine
        .export(all, memories_engine::ExportFormat::Png, out.clone());
    ui.until("the export", |ui| !ui.exported.is_empty());
    assert_eq!((ui.exported[0].done, ui.exported[0].failed), (1, 0));
    assert_eq!(listing(&out).len(), 1);
    assert_eq!(ui.problems, Vec::<String>::new());
    drop(ui);
    assert_eq!(listing(&photos), before, "videos must not change");
}

#[test]
fn the_best_version_of_a_picture_is_shown() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    for i in 0..4 {
        write_photo(&photos.join(format!("{i}.jpg")), 40 + i, 1 + i as u32);
    }
    let decode = |name: &str| {
        let file = fs::read(photos.join(name)).unwrap();
        memories_codec::image::decode(&file).unwrap()
    };
    // Photo 1 as a larger picture that lost its date, as after editing, and
    // photo 2 as a smaller one.
    let small = decode("1.jpg");
    let mut large = memories_codec::image::Image::new(small.width * 2, small.height * 2);
    for (i, pixel) in large.rgb.chunks_mut(3).enumerate() {
        let (x, y) = (
            i as u32 % (small.width * 2) / 2,
            i as u32 / (small.width * 2) / 2,
        );
        let at = ((y * small.width + x) * 3) as usize;
        pixel.copy_from_slice(&small.rgb[at..at + 3]);
    }
    let save = |name: &str, image: &memories_codec::image::Image| {
        let file = fs::File::create(photos.join(name)).unwrap();
        let mut encoder = png::Encoder::new(file, image.width, image.height);
        encoder.set_color(png::ColorType::Rgb);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&image.rgb).unwrap();
        writer.finish().unwrap();
    };
    save("large.png", &large);
    save("small.png", &decode("2.jpg").shrunk(150, 100));

    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails", |ui| ui.progress.thumbs_done == 6);
    // Without being asked.
    ui.until("one of each", |ui| ui.scene.base.len() == 4);
    let mut shown = Vec::new();
    for index in 0..4 {
        let copies = ui.scene.copies_of(index);
        assert_eq!(copies.len() as u32, ui.scene.copies[index]);
        assert_eq!(copies[0], ui.scene.photo_id(index));
        if copies.len() == 2 {
            assert!(!ui.scene.is_identical(index));
            shown.push(ui.scene.photo_size(index));
            ui.engine.locate(copies[0]);
        }
    }
    shown.sort_unstable();
    assert_eq!(shown, [(300, 200), (600, 400)]);
    ui.until("the paths", |ui| ui.located.len() == 2);
    let mut names: Vec<_> = ui
        .located
        .values()
        .map(|p| p.file_name().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["2.jpg", "large.png"]);
    // The large one took the date of its copy, so no group is without one.
    assert!(!ui
        .scene
        .labels
        .iter()
        .any(|label| label.contains("Unknown")));

    // Without the best version the other one is back.
    fs::remove_file(photos.join("large.png")).unwrap();
    ui.engine.rescan();
    ui.until("the smaller one", |ui| {
        ui.scene.base.len() == 4 && ui.scene.copies.iter().sum::<u32>() == 5
    });
    assert!((0..4).all(|index| ui.scene.photo_size(index) == (300, 200)));
    assert_eq!(ui.problems, Vec::<String>::new());
}

/// Changes the contents, but not what a scan can see.
fn damage(path: &Path, change: impl Fn(&mut Vec<u8>)) {
    let modified = fs::metadata(path).unwrap().modified().unwrap();
    let mut file = fs::read(path).unwrap();
    change(&mut file);
    fs::write(path, file).unwrap();
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(modified).unwrap();
}

/// Pictures of 600 x 400 as PNG, 450 x 300 as JPEG and 300 x 200 as PNG, all of
/// the same.
fn three_versions(photos: &Path) {
    fs::create_dir_all(photos).unwrap();
    let file = jpeg(&JpegSpec {
        width: 600,
        height: 400,
        seed: 77,
        quality: 95,
        ..Default::default()
    });
    let large = memories_codec::image::decode(&file).unwrap();
    let save = |name: &str, width, height| {
        let image = large.shrunk(width, height);
        let file = fs::File::create(photos.join(name)).unwrap();
        let mut encoder = png::Encoder::new(file, width, height);
        encoder.set_color(png::ColorType::Rgb);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&image.rgb).unwrap();
        writer.finish().unwrap();
    };
    save("large.png", 600, 400);
    save("middle.png", 450, 300);
    save("small.png", 300, 200);
}

fn trouble(ui: &Ui) -> Option<Trouble> {
    ui.scene.troubles.get(&ui.scene.photo_id(0)).copied()
}

#[test]
fn damaged_files_give_way_to_the_next_best() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    three_versions(&photos);
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until("one picture", |ui| {
        ui.scene.base.len() == 1 && ui.scene.copies[0] == 3
    });
    assert_eq!(ui.scene.photo_size(0), (600, 400));
    assert_eq!(trouble(&ui), None);

    // Nobody knows about the damage until the photo is opened. The next best
    // file is shown at once, and takes its place.
    let break_png = |file: &mut Vec<u8>| {
        let middle = file.len() / 2;
        file[middle..middle + 40].fill(0x55);
    };
    let best = ui.scene.photo_id(0);
    damage(&photos.join("large.png"), break_png);
    ui.engine.want(vec![want(best, Source::Original(600))]);
    ui.until("the substitute", |ui| !ui.originals.is_empty());
    let shown = &ui.originals[0];
    assert_eq!((shown.photo, shown.substitute), (best, true));
    assert_eq!((shown.width, shown.height), (450, 300));
    ui.until("the middle one", |ui| ui.scene.photo_size(0) == (450, 300));
    assert_eq!(trouble(&ui), Some(Trouble::OtherDamaged));
    assert_eq!(ui.scene.copies, [3], "all are still known");

    // Damage that a scan notices. The file is still known as the same picture.
    let middle = photos.join("middle.png");
    let mut file = fs::read(&middle).unwrap();
    break_png(&mut file);
    file.push(0);
    fs::write(&middle, file).unwrap();
    ui.engine.rescan();
    ui.until("the small one", |ui| ui.scene.photo_size(0) == (300, 200));
    assert_eq!(ui.scene.copies, [3]);

    // Not even its header is left, which nobody has to open to find out.
    fs::write(&middle, b"broken").unwrap();
    ui.engine.rescan();
    ui.until("the scan", |ui| ui.progress.failed > 0);
    assert_eq!(ui.scene.photo_size(0), (300, 200));

    // The last one is gone too. What was seen before stays visible.
    let last = ui.scene.photo_id(0);
    fs::remove_file(photos.join("small.png")).unwrap();
    ui.originals.clear();
    ui.engine.want(vec![want(last, Source::Original(300))]);
    ui.until("nothing left", |ui| ui.unreadable.contains(&last));
    ui.until("a damaged one", |ui| ui.scene.photo_size(0) == (600, 400));
    assert_eq!(trouble(&ui), Some(Trouble::Damaged));
    assert!(ui.originals.is_empty());
    let shown = ui.scene.photo_id(0);
    let thumb = want(shown, Source::Thumb(ThumbSize::new(256).unwrap()));
    ui.engine.want(vec![thumb]);
    ui.until("a thumbnail", |ui| ui.thumbs.contains_key(&shown));
    assert_eq!(ui.problems, Vec::<String>::new(), "no messages about it");
}

#[test]
fn a_repaired_file_is_the_best_again() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    three_versions(&photos);
    let large = photos.join("large.png");
    let good = fs::read(&large).unwrap();
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until("one picture", |ui| {
        ui.scene.base.len() == 1 && ui.scene.copies[0] == 3
    });
    let best = ui.scene.photo_id(0);
    damage(&large, |file| file.truncate(file.len() / 2));
    ui.engine.want(vec![want(best, Source::Original(600))]);
    ui.until("the middle one", |ui| ui.scene.photo_size(0) == (450, 300));
    // Restored from a backup, with the date it had.
    damage(&large, |file| file.clone_from(&good));
    ui.engine.rescan();
    ui.until("the large one", |ui| ui.scene.photo_size(0) == (600, 400));
    assert_eq!(trouble(&ui), None);

    // A file without a readable header is noticed by the scan.
    fs::write(&large, b"broken").unwrap();
    ui.engine.rescan();
    ui.until("the middle one", |ui| ui.scene.photo_size(0) == (450, 300));
    assert_eq!(trouble(&ui), Some(Trouble::OtherDamaged));
    fs::write(&large, &good).unwrap();
    ui.engine.rescan();
    ui.until("the large one", |ui| ui.scene.photo_size(0) == (600, 400));

    // Missing files are noticed when they are opened, too.
    fs::remove_file(&large).unwrap();
    ui.engine.want(Vec::new());
    ui.engine.want(vec![want(best, Source::Original(600))]);
    ui.until("the middle one", |ui| ui.scene.photo_size(0) == (450, 300));
    assert_eq!(trouble(&ui), Some(Trouble::LargerMissing));
    // Another search does not forget what it was.
    ui.engine.find_duplicates();
    ui.until("the search", |ui| ui.scene.duplicates);
    assert_eq!(ui.scene.base.len(), 2, "only files that exist");
    ui.engine.show_all_photos();
    ui.until("all photos", |ui| !ui.scene.duplicates);
    assert_eq!(trouble(&ui), Some(Trouble::LargerMissing));
}

#[test]
fn damage_that_decoders_ignore_is_found_among_copies() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    write_photo(&photos.join("a.jpg"), 5, 1);
    let mut file = fs::read(photos.join("a.jpg")).unwrap();
    // Only the lowest rows. With more, it would hardly be the same picture.
    let start = file.len() * 97 / 100;
    file[start..start + 60].fill(0);
    // The damaged one is older in the catalog, and otherwise just as good.
    fs::rename(photos.join("a.jpg"), photos.join("b.jpg")).unwrap();
    fs::write(photos.join("a.jpg"), file).unwrap();
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until("the good one", |ui| {
        ui.scene.base.len() == 1 && trouble(ui) == Some(Trouble::OtherDamaged) && ui.damaged == [1]
    });
    let shown = ui.scene.photo_id(0);
    ui.engine.locate(shown);
    ui.until("the path", |ui| ui.located.contains_key(&shown));
    assert_eq!(ui.located[&shown], photos.join("b.jpg"));
}

#[test]
fn a_copy_that_gets_damaged_is_still_known_as_one() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    write_photo(&photos.join("a.jpg"), 5, 1);
    fs::copy(photos.join("a.jpg"), photos.join("b.jpg")).unwrap();
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until("the import", |ui| {
        ui.scene.base.len() == 1 && ui.scene.snapshot.photos.picture.iter().all(|p| *p != 0)
    });
    let shown = ui.scene.photo_id(0);
    ui.engine.locate(shown);
    ui.until("the path", |ui| ui.located.contains_key(&shown));
    // Half of the picture is lost, so by its looks it is another one now.
    let path = &ui.located[&shown];
    let file = fs::read(path).unwrap();
    fs::write(path, &file[..file.len() / 2]).unwrap();
    ui.engine.rescan();
    ui.until("the other one", |ui| {
        ui.scene.photo_id(0) != shown && trouble(ui) == Some(Trouble::OtherDamaged)
    });
    assert_eq!((ui.scene.base.len(), ui.scene.copies[0]), (1, 2));
}

#[test]
fn a_disconnected_drive_is_replaced_for_a_while() {
    let dir = tempfile::tempdir().unwrap();
    let (drive, home) = (dir.path().join("drive"), dir.path().join("home"));
    three_versions(&drive);
    fs::create_dir(&home).unwrap();
    fs::rename(drive.join("small.png"), home.join("small.png")).unwrap();
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(drive.clone());
    ui.engine.add_folder(home);
    ui.until("one picture", |ui| {
        ui.scene.base.len() == 1 && ui.scene.copies[0] == 3
    });
    let best = ui.scene.photo_id(0);
    let away = dir.path().join("away");
    // Windows refuses while the folder is being read.
    let start = Instant::now();
    while let Err(error) = fs::rename(&drive, &away) {
        assert!(start.elapsed() < Duration::from_secs(20), "{error}");
        std::thread::sleep(Duration::from_millis(50));
    }
    ui.engine.want(vec![want(best, Source::Original(600))]);
    ui.until("the substitute", |ui| !ui.originals.is_empty());
    assert_eq!(ui.originals[0].width, 300);
    // Opening it is enough to notice.
    ui.until("the reason", |ui| {
        trouble(ui) == Some(Trouble::NotConnected)
    });
    assert_eq!(
        ui.scene.photo_id(0),
        best,
        "its thumbnail is still the best"
    );
}

#[test]
fn groups_of_the_user_work_like_all_others() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    for i in 0..6 {
        write_photo(&photos.join(format!("{i}.jpg")), 60 + i, 1 + i as u32 % 2);
    }
    fs::copy(photos.join("2.jpg"), photos.join("copy.jpg")).unwrap();
    let data = dir.path().join("data");
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until("the import", |ui| {
        ui.scene.base.len() == 6 && ui.scene.copies.contains(&2) && ui.progress.is_idle()
    });
    let copied = ui.scene.copies.iter().position(|n| *n == 2).unwrap();
    let copied = ui.scene.photo_id(copied);
    let other = |ui: &Ui, n: usize| {
        let ids = (0..ui.scene.base.len()).map(|i| ui.scene.photo_id(i));
        ids.filter(|id| *id != copied).nth(n).unwrap()
    };
    let (a, b) = (other(&ui, 0), other(&ui, 1));
    ui.engine.assign(vec![copied, a], "Group", "Rome");
    ui.engine.assign(vec![a, b], "Group", "Best of");
    ui.engine.assign(vec![copied], "Person", "Anna");
    ui.engine.assign(vec![copied], "Rating", "★★★★");
    ui.until("the values", |ui| {
        ui.scene
            .marks
            .get(&copied)
            .is_some_and(|mark| mark.stars == 4)
    });
    let fields = ui.scene.snapshot.fields.clone();
    let person = fields
        .fields
        .iter()
        .find(|f| f.name == "Person")
        .unwrap()
        .id;
    let mut preferences = ui.preferences.clone().unwrap();
    preferences.criteria = vec![Criterion::Field(fields::GROUP), Criterion::Field(person)];
    ui.engine.set_preferences(preferences.clone());
    let sizes = |ui: &Ui, depth: u8| -> Vec<(String, u32)> {
        let groups = ui.scene.layout.groups.iter().zip(&ui.scene.labels);
        groups
            .filter(|(group, _)| group.depth == depth)
            .map(|(group, label)| (label.clone(), group.count))
            .collect()
    };
    ui.until("groups", |ui| ui.scene.criteria == preferences.criteria);
    let expected = [("Best of", 2), ("Rome", 2), ("No group", 3)];
    let expected = expected.map(|(name, count)| (name.to_owned(), count));
    assert_eq!(sizes(&ui, 1), expected);
    assert_eq!(ui.scene.layout.groups[0].count, 6, "each photo counts once");
    assert_eq!(ui.scene.base.len(), 7, "one is in two groups");
    let inside: Vec<String> = sizes(&ui, 2).into_iter().map(|(name, _)| name).collect();
    assert_eq!(inside, ["No person", "Anna", "No person", "No person"]);

    // The copy takes over when the file that was shown is gone.
    ui.engine.locate(copied);
    ui.until("the path", |ui| ui.located.contains_key(&copied));
    fs::remove_file(&ui.located[&copied]).unwrap();
    ui.engine.rescan();
    ui.until("the copy", |ui| ui.scene.copies.iter().all(|n| *n == 1));
    assert_eq!(sizes(&ui, 1), expected);
    let index = (0..7).find(|&i| ui.scene.values(i).len() == 3).unwrap();
    assert_ne!(ui.scene.photo_id(index), copied);

    // Everything is still there after a restart.
    drop(ui);
    let mut ui = Ui::start(&data);
    ui.until("the start", |ui| ui.scene.base.len() == 7);
    assert_eq!(sizes(&ui, 1), expected);
    // Without its last value, a field is no longer there to group by.
    let anna = fields.values.iter().find(|v| v.name == "Anna").unwrap().id;
    ui.engine.remove_value(anna);
    ui.until("one criterion", |ui| ui.scene.criteria.len() == 1);
    assert_eq!(ui.problems, Vec::<String>::new());
}

/// Names and sizes of the groups at a depth.
fn sizes(scene: &Scene, depth: u8) -> Vec<(&str, u32)> {
    let groups = scene.layout.groups.iter().zip(&scene.labels);
    let groups = groups.filter(|(group, _)| group.depth == depth);
    let mut sizes: Vec<_> = groups.map(|(g, name)| (name.as_str(), g.count)).collect();
    sizes.sort_unstable();
    sizes
}

fn group_by(ui: &mut Ui, criteria: &[Criterion]) {
    let mut new = ui.preferences.clone().unwrap();
    new.criteria = criteria.to_vec();
    ui.engine.set_preferences(new.clone());
    ui.preferences = Some(new);
    ui.until("the grouping", |ui| ui.scene.criteria == criteria);
}

const KREUZBERG: [f64; 2] = [52.4990, 13.4030];
const PARIS: [f64; 2] = [48.8566, 2.3522];
const SYDNEY: [f64; 2] = [-33.8688, 151.2093];

fn photos_of_a_journey(photos: &Path) {
    let places = [
        Some(KREUZBERG),
        Some(KREUZBERG),
        Some(PARIS),
        Some(SYDNEY),
        None,
    ];
    for (i, at) in places.into_iter().enumerate() {
        let path = photos.join(format!("{i}.jpg"));
        write_photo_at(&path, i as u64, 1 + i as u32, at);
    }
}

#[test]
fn photos_are_grouped_by_where_they_were_taken() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    photos_of_a_journey(&photos);
    let before = listing(&photos);
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until_imported(5);
    let city = [Criterion::Location(Level::City)];
    group_by(&mut ui, &city);
    let expected = [
        ("Berlin", 2),
        ("Paris", 1),
        ("Sydney", 1),
        ("Unknown place", 1),
    ];
    assert_eq!(sizes(&ui.scene, 1), expected);
    // One level inside another.
    let nested = [Level::Continent, Level::Country].map(Criterion::Location);
    group_by(&mut ui, &nested);
    let expected = [("Europe", 3), ("Oceania", 1), ("Unknown place", 1)];
    assert_eq!(sizes(&ui.scene, 1), expected);
    let countries = [
        ("Australia", 1),
        ("France", 1),
        ("Germany", 2),
        ("Unknown place", 1),
    ];
    assert_eq!(sizes(&ui.scene, 2), countries);
    // The same in a view of only some photos.
    let view = View {
        title: "Some".into(),
        photos: ui.scene.snapshot.photos.id.to_vec()[1..3].to_vec(),
        value: None,
        criteria: vec![Criterion::Location(Level::Country)],
    };
    ui.engine.open_view(3, view);
    ui.until("the view", |ui| ui.views.contains_key(&3));
    assert_eq!(sizes(&ui.views[&3], 1), [("France", 1), ("Germany", 1)]);

    drop(ui);
    let mut ui = Ui::start(&data);
    ui.until("the start", |ui| ui.scene.base.len() == 5);
    assert_eq!(ui.scene.criteria, nested);
    assert_eq!(sizes(&ui.scene, 2), countries);
    assert_eq!(listing(&photos), before);
}

/// Libraries from before have no locations. They are read when nothing else is to be
/// done, without changing anything else.
#[test]
fn an_older_library_learns_where_its_photos_were_taken() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    photos_of_a_journey(&photos);
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails", |ui| ui.progress.thumbs_done == 5);
    ui.until_imported(5);
    group_by(&mut ui, &[Criterion::Location(Level::Country)]);
    let known = ui.scene.snapshot.photos.clone();
    drop(ui);

    let db = rusqlite::Connection::open(data.join("catalog.db")).unwrap();
    db.pragma_update(None, "foreign_keys", false).unwrap();
    db.execute_batch(memories_testkit::old::TO_FORMAT_12)
        .unwrap();
    db.pragma_update(None, "foreign_keys", true).unwrap();
    db.execute_batch(
        "ALTER TABLE photo DROP COLUMN latitude;
         ALTER TABLE photo DROP COLUMN longitude;
         ALTER TABLE photo DROP COLUMN located;
         DROP TABLE given_photo;
         DROP TABLE given;
         DROP TABLE source;
         DROP TABLE tagged;
         DELETE FROM field WHERE name = 'Keyword';
         PRAGMA user_version = 9;",
    )
    .unwrap();
    drop(db);
    let before = listing(&photos);
    let mut ui = Ui::start(&data);
    ui.until("the locations", |ui| sizes(&ui.scene, 1).len() == 4);
    let expected = [
        ("Australia", 1),
        ("France", 1),
        ("Germany", 2),
        ("Unknown place", 1),
    ];
    assert_eq!(sizes(&ui.scene, 1), expected);
    // Nobody noted then with which import they came.
    let mut known = memories_catalog::Columns::clone(&known);
    known.import = vec![0; known.len()].into();
    assert_eq!(*ui.scene.snapshot.photos, known);
    assert_eq!(ui.progress.thumbs_done, 0, "nothing is made again");
    assert!(ui.backups.iter().any(|b| b.reason == Reason::Upgrade));
    assert_eq!(listing(&photos), before);
    assert!(ui.problems.is_empty(), "{:?}", ui.problems);
}

#[test]
fn everything_can_have_keywords() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    photos_of_a_journey(&photos);
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until_imported(5);
    let country = Criterion::Location(Level::Country);
    group_by(&mut ui, &[country, Criterion::Day]);
    let find = |ui: &Ui, name: &str| {
        let group = ui.scene.labels.iter().position(|label| label == name);
        group
            .map(|group| ui.scene.thing(group as u32).unwrap())
            .unwrap()
    };
    assert_eq!(ui.scene.thing(0), None, "not everything together");
    // A country, a day in a country, and a photo.
    let (germany, day) = (find(&ui, "Germany"), find(&ui, "2024-06-03"));
    ui.engine.tag(germany.clone(), "Home");
    ui.engine.tag(day, "Holiday");
    let last = *ui.scene.snapshot.photos.id.last().unwrap();
    ui.engine.assign(vec![last], fields::KEYWORD, "holiday");
    let words = |ui: &Ui| -> Vec<(u64, String)> {
        let photos = 0..ui.scene.base.len();
        let mut words: Vec<_> = photos
            .flat_map(|i| {
                let id = ui.scene.photo_id(i).0;
                let words = ui.scene.keywords(i).into_iter();
                words.map(move |value| (id, value.name.clone()))
            })
            .collect();
        words.sort();
        words
    };
    ui.until("the keywords", |ui| words(ui).len() == 4);
    let holidays: Vec<_> = words(&ui)
        .into_iter()
        .filter(|w| w.1 == "Holiday")
        .collect();
    assert_eq!(holidays.len(), 2);
    let group = ui
        .scene
        .labels
        .iter()
        .position(|label| label == "Germany")
        .unwrap();
    assert_eq!(ui.scene.keywords_of(group as u32)[0].name, "Home");

    // They are a grouping like others, and what groups stand for does not depend on
    // the grouping of the moment.
    let field = ui.scene.snapshot.fields.keywords().unwrap();
    group_by(&mut ui, &[Criterion::Field(field)]);
    let expected = [("Holiday", 2), ("Home", 2), ("No keyword", 1)];
    assert_eq!(sizes(&ui.scene, 1), expected);

    // All that have one, also those that come later.
    let values = ui.scene.snapshot.fields.values_of(field);
    let home = values.iter().find(|v| v.name == "Home").unwrap().id;
    let view = View {
        title: "Home".into(),
        photos: Vec::new(),
        value: Some(home),
        criteria: Vec::new(),
    };
    ui.engine.open_view(4, view);
    ui.until("the view", |ui| ui.views.contains_key(&4));
    assert_eq!(ui.views[&4].base.len(), 2);
    write_photo_at(&photos.join("new.jpg"), 50, 20, Some(KREUZBERG));
    ui.engine.rescan();
    ui.until("the new photo", |ui| ui.views[&4].base.len() == 3);
    assert_eq!(sizes(&ui.scene, 1)[1], ("Home", 3));

    // Groups of keywords can have keywords, even in a circle.
    let (home_group, holiday) = (find(&ui, "Home"), find(&ui, "Holiday"));
    ui.engine.tag(home_group, "Holiday");
    ui.engine.tag(holiday.clone(), "Home");
    // One of them can be shown before the other.
    let circle = [("Holiday", 5), ("Home", 5)];
    ui.until("the circle", |ui| sizes(&ui.scene, 1)[..2] == circle);
    ui.engine.untag(holiday, home);
    ui.until("no circle", |ui| sizes(&ui.scene, 1)[1] == ("Home", 3));
    ui.engine.untag(germany, home);
    ui.until("no home", |ui| {
        sizes(&ui.scene, 1).iter().all(|s| s.0 != "Home")
    });
    assert!(ui.problems.is_empty(), "{:?}", ui.problems);
}

#[test]
fn bursts_are_shown_as_one_photo() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    // The same camera: four within seconds, then two alone. Seconds are twice the number.
    for seed in [2, 3, 4, 5, 6, 20, 40] {
        let file = jpeg(&JpegSpec {
            width: 300,
            height: 200,
            seed,
            exif: Some(Exif {
                make: "Test",
                model: "One",
                taken: &format!("2024:06:03 12:00:{seed:02}"),
                orientation: 1,
                gps: None,
                shot: None,
            }),
            ..Default::default()
        });
        fs::create_dir_all(&photos).unwrap();
        fs::write(photos.join(format!("{seed:02}.jpg")), file).unwrap();
    }
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.until("preferences", |ui| ui.preferences.is_some());
    let mut new = ui.preferences.clone().unwrap();
    assert!(new.bursts, "without asking for it");
    new.bursts = false;
    ui.engine.set_preferences(new.clone());
    ui.engine.add_folder(photos.clone());
    ui.until_imported(7);
    assert!(ui.scene.bursts.is_empty());
    let whole = ui.scene.layout.groups[0].radius;
    new.bursts = true;
    ui.engine.set_preferences(new.clone());
    ui.until("bursts", |ui| ui.scene.base.len() == 3);
    let radius = ui.scene.layout.groups[0].radius;
    assert!(radius < whole * 0.85, "a hole is left: {radius} of {whole}");
    let ids = ui.scene.snapshot.photos.id.to_vec();
    let shots: Vec<_> = ui.scene.bursts.values().cloned().collect();
    assert_eq!(shots, [ids[..5].to_vec()]);
    assert!(
        ui.scene.bursts.contains_key(&ids[2]),
        "the middle one, not the largest"
    );
    // The one the user likes is on top, whatever its size.
    ui.engine.assign(vec![ids[3]], fields::FLAG, fields::PICKED);
    ui.until("the picked one", |ui| ui.scene.bursts.contains_key(&ids[3]));
    ui.engine
        .assign(vec![ids[3]], fields::FLAG, fields::REJECTED);
    ui.until("the middle", |ui| ui.scene.bursts.contains_key(&ids[2]));
    // Without the middle one, one beside it.
    ui.engine
        .assign(vec![ids[2]], fields::FLAG, fields::REJECTED);
    ui.until("the next", |ui| ui.scene.bursts.contains_key(&ids[1]));
    assert_eq!(ui.scene.marks[&ids[3]].picked, Some(false), "one flag only");
    new.bursts = false;
    ui.engine.set_preferences(new);
    ui.until("all", |ui| ui.scene.base.len() == 7);
}

#[test]
fn trips_are_groups_and_can_have_keywords() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    for day in 1..=9 {
        let at = match day {
            6 => Some(PARIS),
            7 => None,
            8 => Some(PARIS),
            _ => Some(KREUZBERG),
        };
        write_photo_at(&photos.join(format!("{day}.jpg")), day as u64, day, at);
    }
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until_imported(9);
    group_by(&mut ui, &[Criterion::Trip]);
    let expected = [("Not on a trip", 6), ("Paris, June 2024", 3)];
    assert_eq!(sizes(&ui.scene, 1), expected);
    let trip = ui.scene.labels.iter().position(|l| l.starts_with("Paris"));
    let thing = ui.scene.thing(trip.unwrap() as u32).unwrap();
    ui.engine.tag(thing, "Honeymoon");
    group_by(&mut ui, &[Criterion::Day]);
    ui.engine.search("honeymoon");
    ui.until("the trip", |ui| ui.scene.base.len() == 3);
    assert_eq!(ui.scene.criteria, [Criterion::Day], "grouped as before");
}

#[test]
fn searching_leaves_all_places_as_they_were() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    photos_of_a_journey(&photos);
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails", |ui| ui.progress.thumbs_done == 5);
    ui.until_imported(5);
    let before = ui.scene.clone();
    ui.engine.search("berlin or france");
    ui.until("three", |ui| ui.scene.base.len() == 3);
    assert_eq!(ui.scene.search, "berlin or france");
    // By the name of a file, which only the catalog on the disk knows.
    ui.engine.search("file:3.jpg");
    ui.until("one", |ui| ui.scene.base.len() == 1);
    ui.engine.save_search("country:germany", "At home");
    ui.engine.search("\"at home\"");
    ui.until("the group", |ui| ui.scene.base.len() == 2);
    ui.engine.search("");
    ui.until("all", |ui| ui.scene.base.len() == 5);
    assert_eq!(ui.scene.layout.groups, before.layout.groups);
    assert_eq!(ui.scene.layout.photos, before.layout.photos);
    // Not the search, but the group is there after a restart.
    drop(ui);
    let mut ui = Ui::start(&data);
    ui.until("the start", |ui| ui.scene.base.len() == 5);
    group_by(&mut ui, &[Criterion::Field(fields::GROUP)]);
    assert_eq!(sizes(&ui.scene, 1), [("At home", 2), ("No group", 3)]);
}

#[test]
fn everything_the_user_does_can_be_undone() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    photos_of_a_journey(&photos);
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails", |ui| ui.progress.thumbs_done == 5);
    ui.until_imported(5);
    assert_eq!(ui.history, [None, None], "an import is no action");
    let ids = ui.scene.snapshot.photos.id.to_vec();
    let group = [Criterion::Field(fields::GROUP)];
    group_by(&mut ui, &group);
    ui.engine.assign(ids[..2].to_vec(), "Group", "Rome");
    ui.engine.assign(ids[2..4].to_vec(), "Group", "Italy");
    ui.engine.save_search("country:germany", "Home");
    ui.until("the groups", |ui| sizes(&ui.scene, 1).len() == 4);
    let all = [("Home", 2), ("Italy", 2), ("No group", 1), ("Rome", 2)];
    assert_eq!(sizes(&ui.scene, 1), all);
    let find = |ui: &Ui, name: &str| {
        let known = &ui.scene.snapshot.fields;
        known.with_name(fields::GROUP, name).unwrap().id
    };
    let (rome, home) = (find(&ui, "Rome"), find(&ui, "Home"));
    ui.engine.rename_value(rome, "Italy", true);
    ui.engine.remove_value(home);
    ui.until("one group", |ui| {
        sizes(&ui.scene, 1) == [("Italy", 4), ("No group", 1)]
    });
    let folder = ui.scene.snapshot.folders[0].id;
    ui.engine.set_folder_enabled(folder, false);
    ui.until("nothing", |ui| ui.scene.base.is_empty());

    // Back, one after the other.
    ui.engine.undo();
    ui.until("the folder", |ui| ui.scene.base.len() == 5);
    ui.engine.undo();
    ui.until("the deleted group", |ui| sizes(&ui.scene, 1).len() == 3);
    ui.engine.undo();
    ui.until("the merged one", |ui| sizes(&ui.scene, 1) == all);
    assert_eq!(find(&ui, "Rome"), rome, "it is the same one");
    for _ in 0..3 {
        ui.engine.undo();
    }
    ui.until("no groups", |ui| sizes(&ui.scene, 1) == [("No group", 5)]);
    ui.engine.undo();
    ui.until("the grouping", |ui| ui.scene.criteria != group);
    let criteria = &ui.preferences.as_ref().unwrap().criteria;
    assert_eq!(*criteria, Preferences::default().criteria, "the UI knows");
    ui.until("the news", |ui| ui.history[0].is_none());
    // Nothing is left to undo.
    ui.engine.undo();

    for _ in 0..4 {
        ui.engine.redo();
    }
    ui.until("the groups again", |ui| sizes(&ui.scene, 1) == all);
    assert!(ui.history[1]
        .as_deref()
        .unwrap()
        .contains("renamed to Italy"));
    assert_eq!(ui.steps.last().unwrap(), "Done again: Search saved as Home");
    // Something new takes the place of what was undone.
    ui.engine.assign(vec![ids[4]], "Group", "Other");
    ui.until("the new one", |ui| ui.history[1].is_none());
    assert!(ui.problems.is_empty(), "{:?}", ui.problems);
}

/// Photos that exist only as pixels.
#[derive(Default)]
struct FakeAlbum {
    allowed: AtomicBool,
    photos: Mutex<Vec<AlbumPhoto>>,
    /// Longest sides asked for as originals.
    originals: Mutex<Vec<u32>>,
}

impl Album for FakeAlbum {
    fn root(&self) -> &Path {
        Path::new("Photos library")
    }

    fn list(&self) -> Option<Vec<AlbumPhoto>> {
        let allowed = self.allowed.load(Relaxed);
        allowed.then(|| self.photos.lock().unwrap().clone())
    }

    fn image(&self, id: &str, longest: u32, original: bool) -> Option<Image> {
        let photos = self.photos.lock().unwrap();
        let photo = photos.iter().find(|photo| photo.id == id)?;
        if original {
            self.originals.lock().unwrap().push(longest);
        }
        // Of the second, only a tiny version is on the device.
        let longest = if id.starts_with("b") && !original {
            100
        } else {
            longest
        };
        let scale = longest as f32 / photo.width.max(photo.height) as f32;
        let side = |side: u32| ((side as f32 * scale) as u32).max(1);
        let mut image = Image::new(side(photo.width), side(photo.height));
        image.rgb.fill(id.as_bytes()[0]);
        Some(image)
    }
}

#[test]
fn an_album_without_files_works_like_a_folder() {
    let dir = tempfile::tempdir().unwrap();
    let photo = |id: &str, day: i64| AlbumPhoto {
        id: id.into(),
        modified: 1,
        taken: Some(day * 86_400),
        // Rome, for one of them.
        location: (day == 1).then_some([41_902_800, 12_496_400]),
        width: 4000,
        height: 3000,
    };
    let album = Arc::new(FakeAlbum::default());
    *album.photos.lock().unwrap() = vec![photo("a/L0/001", 1), photo("b/L0/001", 2)];
    let (sender, woken) = channel();
    let waker = Arc::new(move || {
        let _ = sender.send(());
    });
    let engine = Engine::with_album(
        dir.path().join("data"),
        GpuImport::Off,
        Some(album.clone()),
        waker,
    );
    let mut ui = Ui::with_engine(engine, woken);
    ui.engine.add_folder(album.root().to_owned());
    ui.until("the folder", |ui| ui.scene.snapshot.folders.len() == 1);
    assert_eq!(ui.scene.base.len(), 0, "not allowed yet");
    album.allowed.store(true, Relaxed);
    ui.engine.rescan();
    ui.until("both photos", |ui| {
        ui.scene.base.len() == 2 && ui.progress.thumbs_done == 2 && ui.progress.is_idle()
    });
    let known = ui.scene.snapshot.photos.location.iter();
    let located = known.filter(|at| **at != memories_catalog::NO_LOCATION);
    assert_eq!(located.count(), 1, "the album knows where it was");
    let ids = ui.scene.snapshot.photos.id.to_vec();
    let size = ThumbSize::new(256).unwrap();
    let small = ThumbSize::new(64).unwrap();
    ui.engine.want(vec![
        want(ids[0], Source::Thumb(size)),
        want(ids[1], Source::Thumb(small)),
    ]);
    ui.until("thumbnails", |ui| ui.thumbs.len() == 2);
    assert_eq!(
        (ui.thumbs[&ids[0]].width, ui.thumbs[&ids[0]].height),
        (256, 192)
    );
    ui.engine.want(vec![want(ids[1], Source::Original(1000))]);
    ui.until("the original", |ui| !ui.originals.is_empty());
    let original = &ui.originals[0];
    assert_eq!(
        (original.width, original.height, original.full),
        (1000, 750, false)
    );
    assert_eq!(*album.originals.lock().unwrap(), [1000], "only when opened");

    // Edited, deleted and new ones. Nothing else is made again.
    let made = ui.progress.thumbs_done;
    {
        let mut photos = album.photos.lock().unwrap();
        photos[0].modified = 2;
        photos[1] = photo("c/L0/001", 3);
    }
    ui.engine.rescan();
    ui.until("the changes", |ui| {
        let photos = &ui.scene.snapshot.photos;
        photos.missing == [false, true, false] && ui.progress.thumbs_done == made + 2
    });
    ui.engine.rescan();
    ui.until("quiet", |ui| ui.progress.is_idle());

    // Without permission, photos stay as those of a disconnected drive do.
    album.allowed.store(false, Relaxed);
    ui.engine.rescan();
    ui.until("no access", |ui| ui.scene.snapshot.folders[0].offline);
    assert_eq!(ui.scene.base.len(), 2);
    assert_eq!(ui.progress.thumbs_done, made + 2);
    assert_eq!(ui.problems, Vec::<String>::new());
}

#[test]
fn groups_stay_where_the_user_remembers_them() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    // Every second day.
    for i in 0..12 {
        write_photo(&photos.join(format!("{i}.jpg")), 200 + i, 1 + 2 * i as u32);
    }
    let places = |ui: &Ui| -> HashMap<PhotoId, (f32, f32)> {
        let scene = &ui.scene;
        let photos = scene.layout.photos.iter().enumerate();
        photos
            .map(|(i, p)| (scene.photo_id(i), (p.x, p.y)))
            .collect()
    };
    let moved = |old: &HashMap<PhotoId, (f32, f32)>, new: &HashMap<PhotoId, (f32, f32)>| {
        let distance = old
            .iter()
            .map(|(id, (x, y))| (new[id].0 - x).hypot(new[id].1 - y));
        distance.fold(0.0, f32::max)
    };
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until_imported(12);
    let before = places(&ui);
    drop(ui);
    // A photo from between the others, found after a restart.
    write_photo(&photos.join("new.jpg"), 300, 2);
    let mut ui = Ui::start(&data);
    ui.until("the start", |ui| ui.scene.base.len() >= 12);
    ui.until_imported(13);
    let after = places(&ui);
    let radius = ui.scene.layout.groups[0].radius as f32;
    assert!(
        moved(&before, &after) < 0.25 * radius,
        "{before:?} {after:?}"
    );

    // Hiding a folder and showing it again brings everything back.
    let folder = ui.scene.snapshot.folders[0].id;
    ui.engine.set_folder_enabled(folder, false);
    ui.until("nothing", |ui| ui.scene.base.is_empty());
    ui.engine.set_folder_enabled(folder, true);
    ui.until("all", |ui| ui.scene.base.len() == 13);
    assert!(moved(&after, &places(&ui)) < 0.01 * radius);
}

#[test]
fn another_spacing_keeps_the_arrangement_and_can_be_undone() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    for i in 0..24 {
        write_photo(&photos.join(format!("{i}.jpg")), 200 + i, 1 + i as u32 / 3);
    }
    let places = |ui: &Ui| -> HashMap<PhotoId, (f32, f32)> {
        let photos = ui.scene.layout.photos.iter().enumerate();
        photos
            .map(|(i, p)| (ui.scene.photo_id(i), (p.x, p.y)))
            .collect()
    };
    let set = |ui: &mut Ui, spacing: u8| {
        let new = Preferences {
            spacing,
            ..Default::default()
        };
        ui.engine.set_preferences(new);
        ui.until("the spacing", |ui| ui.scene.spacing == spacing);
        (places(ui), ui.scene.layout.groups[0].radius as f32)
    };
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until_imported(24);
    let (usual, wide) = set(&mut ui, 100);
    let (close, narrow) = set(&mut ui, 65);
    assert!(narrow < wide, "{narrow} {wide}");
    // Groups are where they were, seen as a whole.
    for (id, (x, y)) in &usual {
        let away = (close[id].0 / narrow - x / wide).hypot(close[id].1 / narrow - y / wide);
        assert!(away < 0.4, "{away}");
    }
    set(&mut ui, 80);
    assert_eq!(set(&mut ui, 100).0, usual);
    assert_eq!(set(&mut ui, 65).0, close);
    drop(ui);
    // It is remembered, with all places.
    let mut ui = Ui::start(&data);
    ui.until("the start", |ui| ui.scene.base.len() == 24);
    assert_eq!(ui.scene.spacing, 65);
    assert_eq!(places(&ui), close);
}

#[test]
fn measures_only_while_watched() {
    let dir = tempfile::tempdir().unwrap();
    let mut ui = Ui::start(&dir.path().join("data"));
    let wait = |ui: &mut Ui| {
        std::thread::sleep(Duration::from_millis(1500));
        ui.until("nothing", |_| true);
    };
    wait(&mut ui);
    assert!(ui.stats.is_empty(), "not asked for");
    ui.engine.watch_stats(true);
    ui.until("two measurements", |ui| ui.stats.len() >= 2);
    let last = &ui.stats[1];
    assert!(last.jobs_waiting == 0 && last.last_original.is_none());
    if cfg!(any(windows, target_os = "linux")) {
        assert!(last.threads.unwrap() > 1);
        assert!(last.memory.unwrap().app > 0);
    }
    ui.engine.watch_stats(false);
    wait(&mut ui);
    let after = ui.stats.len();
    wait(&mut ui);
    assert_eq!(ui.stats.len(), after, "still measuring");
}

/// Folders that stand for places of disks, such as `E:` and `F:`.
struct Disks {
    dir: std::path::PathBuf,
    connected: Arc<Mutex<Vec<Volume>>>,
}

impl Disks {
    fn start(dir: &Path) -> (Self, Ui) {
        let disks = Self {
            dir: dir.to_owned(),
            connected: Default::default(),
        };
        let connected = disks.connected.clone();
        let volumes: ListVolumes = Arc::new(move || connected.lock().unwrap().clone());
        let (sender, woken) = channel();
        let waker = Arc::new(move || {
            let _ = sender.send(());
        });
        let data = dir.join("data");
        let engine = Engine::with_volumes(data, GpuImport::Off, None, volumes, waker);
        (disks, Ui::with_engine(engine, woken))
    }

    fn at(&self, letter: &str) -> std::path::PathBuf {
        self.dir.join(letter)
    }

    /// From where the disk is now. Disks that are not connected are in "drawer".
    fn plug(&self, id: &str, from: &str, to: &str) {
        let mut connected = self.connected.lock().unwrap();
        connected.retain(|volume| volume.id.as_deref() != Some(id));
        rename(&self.at(from), &self.at(to));
        if !to.starts_with("drawer") {
            connected.push(Volume {
                id: Some(id.into()),
                root: self.at(to),
                name: format!("Disk {id}"),
                removable: true,
            });
        }
    }
}

#[test]
fn folders_are_found_when_their_disk_gets_another_letter() {
    let dir = tempfile::tempdir().unwrap();
    let (disks, mut ui) = Disks::start(dir.path());
    for i in 0..3 {
        write_photo(&disks.at(&format!("drawer1/DCIM/{i}.jpg")), i, 1);
    }
    // Another stick with the same folder, but other photos.
    for i in 5..7 {
        write_photo(&disks.at(&format!("drawer2/DCIM/{i}.jpg")), i, 2);
    }
    disks.plug("one", "drawer1", "E");
    ui.engine.add_folder(disks.at("E/DCIM"));
    ui.until_imported(3);
    let mut preferences = ui.preferences.clone().unwrap();
    preferences.library = Some(disks.at("E/DCIM/new"));
    ui.engine.set_preferences(preferences);
    let ids = ui.scene.snapshot.photos.id.to_vec();
    let path = |ui: &Ui, i: usize| ui.scene.snapshot.folders[i].path.clone();

    // The letter now belongs to the other stick, whose photos are not taken for
    // those of the first one.
    disks.plug("one", "E", "drawer1");
    disks.plug("two", "drawer2", "E");
    ui.engine.rescan();
    ui.until("offline", |ui| ui.scene.snapshot.folders[0].offline);
    ui.until("rest", |ui| ui.progress.is_idle());
    assert_eq!(ui.scene.snapshot.photos.id, ids);
    assert!(ui.scene.snapshot.photos.missing.iter().all(|gone| !gone));

    // The first one is found under its new letter, with everything it had.
    disks.plug("one", "drawer1", "F");
    ui.engine.rescan();
    let moved = disks.at("F/DCIM");
    ui.until("the new letter", |ui| {
        let folder = &ui.scene.snapshot.folders[0];
        folder.path == moved && !folder.offline && ui.progress.is_idle()
    });
    assert_eq!(ui.scene.snapshot.photos.id, ids);
    let library = disks.at("F/DCIM/new");
    ui.until("the library", |ui| {
        ui.preferences.as_ref().unwrap().library.as_ref() == Some(&library)
    });
    ui.engine.locate(ids[0]);
    ui.until("the file", |ui| ui.located.contains_key(&ids[0]));
    assert!(ui.located[&ids[0]].starts_with(&moved));

    // The user can add the other one as well. Then they swap their letters.
    ui.engine.add_folder(disks.at("E/DCIM"));
    ui.until_imported(5);
    let all = ui.scene.snapshot.photos.id.to_vec();
    disks.plug("one", "F", "drawer1");
    disks.plug("two", "E", "F");
    disks.plug("one", "drawer1", "E");
    ui.engine.rescan();
    ui.until("swapped letters", |ui| {
        let connected = !ui.scene.snapshot.folders.iter().any(|f| f.offline);
        path(ui, 0) == disks.at("E/DCIM")
            && path(ui, 1) == disks.at("F/DCIM")
            && connected
            && ui.progress.is_idle()
    });
    ui.engine.rescan();
    std::thread::sleep(Duration::from_millis(300));
    ui.until("rest", |ui| ui.progress.is_idle());
    assert_eq!(ui.scene.snapshot.photos.id, all);
    assert!(ui.scene.snapshot.photos.missing.iter().all(|gone| !gone));
    assert_eq!(ui.problems, [""; 0]);
}

#[test]
fn a_drive_that_returns_is_noticed_without_being_asked_for() {
    let dir = tempfile::tempdir().unwrap();
    let (disks, mut ui) = Disks::start(dir.path());
    for i in 0..3 {
        write_photo(&disks.at(&format!("drawer/DCIM/{i}.jpg")), i, 1 + i as u32);
    }
    disks.plug("card", "drawer", "E");
    ui.engine.add_folder(disks.at("E/DCIM"));
    ui.until_imported(3);
    let photo = ui.scene.photo_id(0);
    ui.engine.assign(vec![photo], "Group", "Best");
    let offline = |ui: &Ui| ui.scene.snapshot.folders[0].offline;
    // At the same place, and then with another letter.
    for place in ["E", "F"] {
        disks.plug("card", "E", "drawer");
        ui.engine.rescan();
        ui.until("it is away", |ui| offline(ui) && ui.progress.is_idle());
        assert!((0..3).all(|i| ui.scene.is_absent(i)));
        disks.plug("card", "drawer", place);
        // Nobody asks for a scan.
        ui.until("it is back", |ui| !offline(ui) && ui.progress.is_idle());
        assert!((0..3).all(|i| !ui.scene.is_absent(i)));
        let path = disks.at(&format!("{place}/DCIM"));
        assert_eq!(ui.scene.snapshot.folders[0].path, path);
    }
    let fields = &ui.scene.snapshot.fields;
    let best = fields.values.iter().find(|value| value.name == "Best");
    assert_eq!(best.unwrap().photos[..], [photo]);
}

#[test]
fn nothing_is_copied_into_a_library_whose_drive_is_away() {
    let dir = tempfile::tempdir().unwrap();
    let (disks, mut ui) = Disks::start(dir.path());
    write_photo(&disks.at("drawer/Library/1.jpg"), 1, 1);
    write_photo(&dir.path().join("desk/2.jpg"), 2, 1);
    disks.plug("card", "drawer", "E");
    ui.engine.add_folder(disks.at("E/Library"));
    ui.until_imported(1);
    disks.plug("card", "E", "drawer");
    let desk = vec![dir.path().join("desk")];
    ui.engine.bring(desk, Bring::Move, disks.at("E/Library"));
    ui.until("the answer", |ui| !ui.problems.is_empty());
    assert!(!disks.at("E").exists(), "it was made anew");
    assert!(dir.path().join("desk/2.jpg").exists());
}

#[test]
fn a_thumbnail_that_failed_while_its_drive_was_away_is_made_when_it_returns() {
    let dir = tempfile::tempdir().unwrap();
    let (disks, mut ui) = Disks::start(dir.path());
    write_photo(&disks.at("drawer/DCIM/1.jpg"), 1, 1);
    disks.plug("card", "drawer", "E");
    ui.engine.add_folder(disks.at("E/DCIM"));
    ui.until_imported(1);
    let photo = ui.scene.photo_id(0);
    // Pulled out, and the program has not seen it yet when the photo is turned.
    disks.plug("card", "E", "drawer");
    ui.engine
        .edit(vec![photo], memories_engine::EditChange::Turn(true));
    ui.until("it cannot be made", |ui| ui.progress.failed == 1);
    // Looking at it finds that the file is gone. A rescan would give all another chance.
    ui.engine.want(vec![want(photo, Source::Original(100))]);
    let offline = |ui: &Ui| ui.scene.snapshot.folders[0].offline;
    ui.until("it is away", |ui| offline(ui) && ui.progress.is_idle());
    let done = ui.progress.thumbs_done;
    disks.plug("card", "drawer", "E");
    ui.until("it is made", |ui| {
        !offline(ui) && ui.progress.thumbs_done > done && ui.progress.is_idle()
    });
    assert_eq!(ui.progress.failed, 0);
}

#[test]
fn a_missing_original_is_looked_for_in_moved_folders() {
    use memories_engine::OriginalSearch;
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().join("Pictures/Holiday");
    for i in 0..4 {
        write_photo(&old.join(format!("{i}.jpg")), i, 1 + i as u32);
    }
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(old.clone());
    ui.until_imported(4);
    let photo = ui.scene.photo_id(0);
    ui.engine.note(vec![photo], "The best one".into());
    let new = dir.path().join("Pictures/Archive/2024/Holiday");
    fs::create_dir_all(new.parent().unwrap()).unwrap();
    rename(&old, &new);
    ui.engine.rescan();
    ui.until("it is away", |ui| ui.scene.snapshot.folders[0].offline);
    ui.engine.find_original(photo);
    ui.until("the search", |ui| ui.searched == [OriginalSearch::Moved(1)]);
    ui.until("its new place", |ui| {
        let folder = &ui.scene.snapshot.folders[0];
        !folder.offline && folder.path == new && ui.progress.is_idle()
    });
    // They are the same photos as before.
    assert_eq!(
        (ui.scene.base.len(), ui.scene.snapshot.photos.len()),
        (4, 4)
    );
    let note = ui.scene.snapshot.photos.notes.get(&photo);
    assert_eq!(note.map(|note| &**note), Some("The best one"));

    let gone = tempfile::tempdir().unwrap();
    rename(&new, &gone.path().join("Something else"));
    ui.engine.rescan();
    ui.until("away again", |ui| ui.scene.snapshot.folders[0].offline);
    ui.engine.find_original(photo);
    let folder = ui.scene.snapshot.folders[0].id;
    let nowhere = OriginalSearch::Nowhere(folder, new);
    ui.until("no result", |ui| ui.searched.last() == Some(&nowhere));
    assert_eq!(ui.scene.base.len(), 4, "they stay visible");
}

#[test]
fn a_copy_of_a_disk_takes_its_place() {
    let dir = tempfile::tempdir().unwrap();
    let (disks, mut ui) = Disks::start(dir.path());
    for disk in ["drawer1", "drawer2"] {
        write_photo(&disks.at(&format!("{disk}/DCIM/1.jpg")), 1, 1);
    }
    write_photo(&disks.at("drawer2/DCIM/2.jpg"), 2, 1);
    disks.plug("old", "drawer1", "E");
    ui.engine.add_folder(disks.at("E/DCIM"));
    ui.until_imported(1);
    disks.plug("old", "E", "drawer1");
    disks.plug("new", "drawer2", "E");
    ui.engine.rescan();
    ui.until_imported(2);
    // The path works, so it does not matter that the old one is there as well.
    disks.plug("old", "drawer1", "G");
    ui.engine.rescan();
    std::thread::sleep(Duration::from_millis(300));
    ui.until("rest", |ui| ui.progress.is_idle());
    assert_eq!(ui.scene.snapshot.folders[0].path, disks.at("E/DCIM"));
    // From now on, the new one is followed.
    disks.plug("new", "E", "F");
    ui.engine.rescan();
    let moved = disks.at("F/DCIM");
    ui.until("the new letter", |ui| {
        ui.scene.snapshot.folders[0].path == moved && ui.progress.is_idle()
    });
    assert_eq!(ui.scene.base.len(), 2);
}

#[test]
fn a_library_without_photos_and_one_that_becomes_empty() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    fs::create_dir_all(photos.join("empty/deeper")).unwrap();
    fs::write(photos.join("notes.txt"), "no photo").unwrap();
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.until("the first scene", |ui| ui.scene.epoch > 0);
    // Nothing there to look for, group, undo or compare.
    ui.engine.rescan();
    ui.engine.find_duplicates();
    ui.engine.show_all_photos();
    ui.engine
        .want(vec![want(PhotoId(7), Source::Original(100))]);
    ui.until("no duplicates", |ui| ui.duplicates_found == [0]);

    ui.engine.add_folder(photos.clone());
    ui.until("the folder", |ui| ui.scene.snapshot.folders.len() == 1);
    ui.until_imported(0);
    assert!(!ui.scene.snapshot.folders[0].offline);
    // Twice is the same as once.
    ui.engine.add_folder(photos.clone());
    write_photo(&photos.join("empty/deeper/1.jpg"), 1, 1);
    ui.engine.rescan();
    ui.until_imported(1);
    assert_eq!(ui.scene.snapshot.folders.len(), 1);

    // One of two is deleted, and then the other.
    write_photo(&photos.join("2.jpg"), 2, 1);
    ui.engine.rescan();
    ui.until_imported(2);
    fs::remove_file(photos.join("2.jpg")).unwrap();
    ui.engine.rescan();
    ui.until_imported(1);
    ui.engine.remove_folder(ui.scene.snapshot.folders[0].id);
    ui.until("nothing", |ui| ui.scene.snapshot.folders.is_empty());
    ui.until_imported(0);
    assert_eq!(ui.problems, [""; 0]);
}

#[test]
fn files_of_every_kind_do_no_harm() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    let sized = |name: &str, width, height| {
        let file = jpeg(&JpegSpec {
            width,
            height,
            seed: width as u64 + height as u64,
            ..Default::default()
        });
        fs::create_dir_all(photos.join(name).parent().unwrap()).unwrap();
        fs::write(photos.join(name), &file).unwrap();
        file
    };
    sized("one pixel.jpg", 1, 1);
    sized("line.jpg", 4000, 2);
    sized("tower.jpg", 3, 3000);
    sized("Ünï © 写真 🙂.JPG", 40, 30);
    sized(&format!("{}.jpeg", "n".repeat(200)), 41, 30);
    sized("a/b/c/d/e/f/g/h/i/j/k/l/m/deep.jpg", 42, 30);
    sized("no.extension.but.dots.jpg", 43, 30);
    let whole = sized("whole.jpg", 300, 200);
    let good = 8;
    // Not photos, in spite of their names.
    fs::write(photos.join("empty.jpg"), []).unwrap();
    fs::write(photos.join("text.jpg"), "not a photo at all").unwrap();
    fs::write(photos.join("start.jpg"), &whole[..20]).unwrap();
    fs::write(photos.join("zeros.png"), vec![0; 5000]).unwrap();
    fs::write(photos.join("empty.heic"), []).unwrap();
    fs::write(photos.join("empty.cr2"), []).unwrap();
    fs::write(photos.join("text.nef"), "II*\0\u{8}\0\0\0").unwrap();
    fs::write(photos.join(".hidden.jpg"), &whole).unwrap();
    fs::create_dir(photos.join("folder.jpg")).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&photos, photos.join("loop")).unwrap();
        std::os::unix::fs::symlink("nowhere", photos.join("broken.jpg")).unwrap();
    }
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails", |ui| {
        ui.progress.thumbs_done >= good && ui.progress.is_idle()
    });
    ui.until("rest", |ui| ui.progress.is_idle());
    std::thread::sleep(Duration::from_millis(700));
    ui.until("rest", |ui| ui.progress.is_idle());
    assert_eq!(ui.scene.base.len(), good, "{:?}", ui.progress);
    assert!(ui.progress.failed >= 4, "{:?}", ui.progress);
    for photo in ui.scene.base.iter() {
        let size = [photo.x, photo.y, photo.width, photo.height];
        assert!(size.iter().all(|v| v.is_finite()) && photo.width > 0.0 && photo.height > 0.0);
    }
    // Every one opens.
    let wants = |ui: &Ui| -> Vec<Want> {
        let photos = (0..ui.scene.base.len()).map(|i| ui.scene.photo_id(i));
        photos.map(|id| want(id, Source::Original(8192))).collect()
    };
    ui.engine.want(wants(&ui));
    ui.until("originals", |ui| ui.originals.len() == good);
    assert_eq!(ui.problems, [""; 0]);
}

#[test]
fn folders_inside_each_other_and_changes_during_an_import() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    for i in 0..40 {
        write_photo(&photos.join(format!("{}/{i}.jpg", i % 4)), i, 1);
    }
    let mut ui = Ui::start(&dir.path().join("data"));
    // The inner one first, then what is around it.
    ui.engine.add_folder(photos.join("1"));
    ui.until_imported(10);
    let mut inner = ui.scene.snapshot.photos.id.to_vec();
    ui.engine.assign(inner.clone(), "Group", "Inner");
    ui.engine.add_folder(photos.clone());
    ui.until_imported(40);
    // They are still the same photos, with all that is known about them.
    assert_eq!(ui.scene.snapshot.folders.len(), 1);
    let fields = &ui.scene.snapshot.fields;
    let group = fields.values.iter().find(|v| v.name == "Inner").unwrap();
    let mut members = group.photos.to_vec();
    members.sort_unstable();
    inner.sort_unstable();
    assert_eq!(members, inner);
    assert_eq!(
        ui.scene.copies.iter().max(),
        Some(&1),
        "one file was taken for two"
    );
    // Removed and added again before anything can finish.
    for _ in 0..3 {
        for folder in ui.scene.snapshot.folders.iter() {
            ui.engine.remove_folder(folder.id);
        }
        ui.engine.add_folder(photos.clone());
        ui.engine.rescan();
        ui.until("something", |ui| !ui.scene.snapshot.folders.is_empty());
    }
    fs::remove_dir_all(photos.join("3")).unwrap();
    ui.engine.rescan();
    ui.until_imported(30);
    assert_eq!(ui.problems, [""; 0]);
}

#[test]
fn imports_of_nothing_of_the_same_twice_and_of_everything() {
    let dir = tempfile::tempdir().unwrap();
    let [card, into] = ["card", "library"].map(|name| dir.path().join(name));
    let mut ui = Ui::start(&dir.path().join("data"));
    let run = |ui: &mut Ui, paths: Vec<std::path::PathBuf>, how| {
        let before = ui.brought.len();
        ui.engine.bring(paths, how, into.clone());
        ui.until("the import", |ui| ui.brought.len() == before + 1);
        ui.brought.last().unwrap().1.clone()
    };
    for how in [Bring::Copy, Bring::Move] {
        assert_eq!(run(&mut ui, Vec::new(), how), Brought::default());
        fs::create_dir_all(card.join("empty")).unwrap();
        fs::write(card.join("notes.txt"), "hello").unwrap();
        let result = run(&mut ui, vec![card.clone()], how);
        assert_eq!((result.photos, result.failed, result.others), (0, 0, 1));
        // Gone in the meantime, for example with its card.
        let result = run(&mut ui, vec![dir.path().join("gone.jpg")], how);
        assert_eq!((result.photos, result.failed), (0, 1), "{result:?}");
        assert!(result.error.is_some());
    }
    // A folder, one inside it, a file in both, and all of it again.
    for i in 0..6 {
        write_photo(&card.join(format!("{}/{i}.jpg", i % 2)), i, 1);
    }
    let all = vec![
        card.clone(),
        card.join("1"),
        card.join("1/1.jpg"),
        card.clone(),
    ];
    let result = run(&mut ui, all.clone(), Bring::Copy);
    assert_eq!((result.photos, result.failed), (6, 0), "{result:?}");
    assert_eq!(listing(&into).len(), 6, "{:?}", listing(&into).len());
    let result = run(&mut ui, all, Bring::Move);
    assert_eq!((result.photos, result.known, result.failed), (0, 6, 0));
    assert_eq!(listing(&into).len(), 6);
    assert!(card.join("notes.txt").exists() && !card.join("1/1.jpg").exists());
    ui.until_imported(6);
    // The library into itself, and a folder that the library is in.
    let result = run(&mut ui, vec![into.clone()], Bring::Move);
    assert_eq!((result.photos, result.failed), (0, 0));
    write_photo(&dir.path().join("outside.jpg"), 9, 1);
    let result = run(&mut ui, vec![dir.path().to_owned()], Bring::Copy);
    assert_eq!((result.photos, result.failed), (1, 0), "{result:?}");
    ui.until_imported(7);
    assert_eq!(ui.problems, [""; 0]);
}

/// Whatever the user does, one photo is there once: on the disk and on the screen.
#[test]
fn no_way_leads_to_duplicates() {
    let dir = tempfile::tempdir().unwrap();
    let [card, renamed, into] = ["card", "card of June", "library"].map(|n| dir.path().join(n));
    for i in 0..5 {
        write_photo(&card.join(format!("{i}.jpg")), i, 1);
    }
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine
        .bring(vec![card.clone()], Bring::Copy, into.clone());
    // At once again from a folder with another name, before anything is known about
    // the first ones. And once more later.
    ui.until("the first import", |ui| ui.brought.len() == 1);
    rename(&card, &renamed);
    for (i, photo) in fs::read_dir(&renamed).unwrap().flatten().enumerate() {
        fs::rename(photo.path(), renamed.join(format!("other {i}.jpg"))).unwrap();
    }
    write_photo(&renamed.join("new.jpg"), 7, 1);
    ui.until_imported(5);
    ui.engine
        .bring(vec![renamed.clone()], Bring::Copy, into.clone());
    ui.until("the second import", |ui| ui.brought.len() == 2);
    ui.until_imported(6);
    ui.engine
        .bring(vec![renamed.clone()], Bring::Move, into.clone());
    ui.until("the third import", |ui| ui.brought.len() == 3);
    let counts: Vec<_> = ui
        .brought
        .iter()
        .map(|(_, b)| (b.photos, b.known))
        .collect();
    assert_eq!(counts, [(5, 0), (1, 5), (0, 6)]);
    assert!(listing(&renamed).is_empty());
    assert_eq!(listing(&into).len(), 6);

    // The same folder in other words.
    ui.engine.add_folder(into.join("card/../card"));
    ui.engine.add_folder(into.join("card"));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&into, dir.path().join("link")).unwrap();
        ui.engine.add_folder(dir.path().join("link"));
    }
    #[cfg(windows)]
    ui.engine
        .add_folder(into.to_string_lossy().to_uppercase().into());
    ui.engine.rescan();
    std::thread::sleep(Duration::from_millis(500));
    ui.until_imported(6);
    assert_eq!(
        ui.scene.snapshot.folders.len(),
        1,
        "{:?}",
        ui.scene.snapshot.folders
    );
    assert_eq!(ui.scene.snapshot.photos.len(), 6);
    assert_eq!(ui.scene.copies, [1; 6]);
    assert_eq!(ui.problems, [""; 0]);
}

#[test]
fn photos_are_exported_outside_the_library_only() {
    use memories_engine::{ExportFormat, Exported};
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    // The first one has to be turned.
    for seed in 0..3 {
        write_photo(&photos.join(format!("{seed}.jpg")), seed, 1);
    }
    fs::write(photos.join("broken.jpg"), b"\xff\xd8\xff nothing").unwrap();
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    fs::write(out.join("1.jpg"), "mine").unwrap();
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until_imported(3);
    let listing = |folder: &Path| {
        let entries = fs::read_dir(folder).unwrap().flatten();
        let mut names: Vec<_> = entries
            .map(|e| e.file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    };
    let before = listing(&photos);
    let rows = ui.scene.snapshot.photos.clone();
    let good: Vec<PhotoId> = (0..rows.len())
        .filter(|&row| rows.width[row] > 0 && rows.width[row] <= 300)
        .map(|row| rows.id[row])
        .take(3)
        .collect();
    let mut preferences = ui.preferences.clone().unwrap();
    preferences.export.longest = 1024;
    // No less than the photos have.
    preferences.export.quality = 100;
    ui.engine.set_preferences(preferences.clone());
    let export = |ui: &mut Ui, format, folder: &Path| -> Exported {
        ui.engine.export(good.clone(), format, folder.into());
        let start = Instant::now();
        loop {
            assert!(start.elapsed() < Duration::from_secs(30), "no answer");
            match ui.engine.poll() {
                Some(Event::Exported(_, result)) => return result,
                Some(_) => {}
                None => std::thread::sleep(Duration::from_millis(2)),
            }
        }
    };
    let done = export(&mut ui, ExportFormat::Jpeg, &out);
    assert_eq!((done.done, done.failed), (3, 0), "{:?}", done.error);
    let done = export(&mut ui, ExportFormat::Png, &out);
    assert_eq!((done.done, done.failed), (3, 0), "{:?}", done.error);
    let expected = [
        "0.jpg",
        "0.png",
        "1 (2).jpg",
        "1.jpg",
        "1.png",
        "2.jpg",
        "2.png",
    ];
    assert_eq!(listing(&out), expected);
    assert_eq!(fs::read(out.join("1.jpg")).unwrap(), b"mine");
    // A JPEG that nothing was changed about is given as it is.
    let original = fs::read(photos.join("2.jpg")).unwrap();
    assert_eq!(fs::read(out.join("2.jpg")).unwrap(), original);
    // Less quality than it has compresses it again.
    let small = dir.path().join("small");
    fs::create_dir(&small).unwrap();
    preferences.export.quality = 70;
    ui.engine.set_preferences(preferences);
    let done = export(&mut ui, ExportFormat::Jpeg, &small);
    assert_eq!((done.done, done.failed), (3, 0), "{:?}", done.error);
    assert!(fs::metadata(small.join("2.jpg")).unwrap().len() < original.len() as u64);
    // What has to be made from the pixels is upright, with nothing about the camera.
    let file = fs::read(out.join("0.png")).unwrap();
    let decoder = png::Decoder::new(std::io::Cursor::new(&file));
    let reader = decoder.read_info().unwrap();
    assert_eq!((reader.info().width, reader.info().height), (200, 300));
    // Copies among the photos would be taken for new ones.
    let refused = export(&mut ui, ExportFormat::Png, &photos);
    assert_eq!((refused.done, refused.failed), (0, 3));
    assert!(refused.error.unwrap().contains("library"));
    assert_eq!(listing(&photos), before);
}

/// What a process would have left that has ended in the middle of its work.
fn leave_unfinished(data: &Path, text: &str) {
    fs::create_dir_all(data).unwrap();
    let head = "memories: unfinished work, version 1";
    fs::write(data.join("unfinished.txt"), format!("{head}\n{text}end\n")).unwrap();
}

#[test]
fn moving_goes_on_after_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let (data, card, into) = (
        dir.path().join("data"),
        dir.path().join("card"),
        dir.path().join("photos"),
    );
    for seed in 0..12 {
        write_photo(&card.join(format!("{seed}.jpg")), seed, 1);
    }
    let gone = dir.path().join("single.jpg");
    let process = std::process::id() + 1;
    // Three are there, one of them still under both names, and one is half there.
    fs::create_dir_all(into.join("card")).unwrap();
    for seed in 0..3 {
        let name = format!("{seed}.jpg");
        fs::copy(card.join(&name), into.join("card").join(&name)).unwrap();
        if seed > 0 {
            fs::remove_file(card.join(&name)).unwrap();
        }
    }
    let half = into
        .join("card")
        .join(format!(".memories-{process}-5.part"));
    fs::write(&half, b"half of it").unwrap();
    let text = format!(
        "move {process}\ninto {}\nfrom {}\nfrom {}\n",
        into.display(),
        card.display(),
        gone.display()
    );
    leave_unfinished(&data, &text);
    let mut ui = Ui::start(&data);
    ui.until("the rest", |ui| !ui.brought.is_empty());
    assert_eq!(ui.resumed, [[1, 0]]);
    let (how, result) = &ui.brought[0];
    assert_eq!((*how, result.photos, result.known), (Bring::Move, 9, 1));
    assert_eq!(result.failed, 0, "{:?}", result.error);
    ui.until_imported(12);
    assert!(!half.exists());
    assert_eq!(fs::read_dir(into.join("card")).unwrap().count(), 12);
    assert_eq!(fs::read_dir(&card).unwrap().count(), 0);
    drop(ui);
    // Done, so the next start does nothing.
    assert!(!data.join("unfinished.txt").exists());
    let mut ui = Ui::start(&data);
    ui.until_imported(12);
    assert!(ui.resumed.is_empty() && ui.brought.is_empty());
}

#[test]
fn closing_in_the_middle_loses_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (data, card) = (dir.path().join("data"), dir.path().join("card"));
    for seed in 0..150 {
        write_photo(&card.join(format!("{seed}.jpg")), seed, 1);
    }
    let into = dir.path().join("photos");
    fs::create_dir(&into).unwrap();
    let ui = Ui::start(&data);
    ui.engine
        .bring(vec![card.clone()], Bring::Copy, into.clone());
    // As soon as the first of them are there.
    let start = Instant::now();
    let copied = || fs::read_dir(into.join("card")).map_or(0, |all| all.count());
    while copied() == 0 {
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(1));
    }
    drop(ui);
    let mut ui = Ui::start(&data);
    ui.until_imported(150);
    let names: Vec<String> = fs::read_dir(into.join("card"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names.len(), 150, "no copy of a copy, and no leftovers");
    assert!(names.iter().all(|name| !name.contains('(')));
}

#[test]
fn an_import_without_its_target_does_not_go_on() {
    let dir = tempfile::tempdir().unwrap();
    let (data, card) = (dir.path().join("data"), dir.path().join("card"));
    write_photo(&card.join("a.jpg"), 1, 1);
    // As if its disk was not connected.
    let into = dir.path().join("disk/photos");
    let text = format!("move 1\ninto {}\nfrom {}\n", into.display(), card.display());
    leave_unfinished(&data, &text);
    let mut ui = Ui::start(&data);
    ui.until("the reason", |ui| !ui.problems.is_empty());
    assert!(ui.problems[0].contains("interrupted"), "{:?}", ui.problems);
    assert!(card.join("a.jpg").exists() && !into.exists());
}

#[test]
fn exporting_goes_on_after_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let (data, photos) = (dir.path().join("data"), dir.path().join("photos"));
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    for seed in 0..3 {
        write_photo(&photos.join(format!("{seed}.jpg")), seed, 1);
    }
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until_imported(3);
    let ids: Vec<PhotoId> = ui.scene.snapshot.photos.id.iter().copied().collect();
    let format = memories_engine::ExportFormat::Jpeg;
    ui.engine.export(vec![ids[0]], format, out.clone());
    ui.until("the first", |ui| ui.exported.len() == 1);
    drop(ui);
    let process = std::process::id() + 1;
    fs::write(out.join(format!(".memories-export-{process}-0.part")), b"x").unwrap();
    // The first one was written, but that was not noted any more.
    let mut text = format!("jpeg {process} 90 0\ninto {}\n", out.display());
    ids.iter()
        .for_each(|id| text += &format!("photo {}\n", id.0));
    leave_unfinished(&data, &text);
    let mut ui = Ui::start(&data);
    ui.until("the rest", |ui| ui.exported.len() == 1);
    assert_eq!(ui.resumed, [[0, 1]]);
    assert_eq!((ui.exported[0].done, ui.exported[0].failed), (3, 0));
    let mut names: Vec<String> = fs::read_dir(&out)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["0.jpg", "1.jpg", "2.jpg"]);
}

#[test]
fn what_the_user_looks_at_is_made_first() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    const COUNT: u64 = 500;
    for seed in 0..COUNT {
        write_photo(&photos.join(format!("{seed:03}.jpg")), seed, 1);
    }
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos);
    ui.until("all photos", |ui| ui.scene.base.len() == COUNT as usize);
    let left = |ui: &Ui| ui.progress.thumbs_left;
    ui.until("the start", |ui| {
        left(ui) > 0 || ui.progress.thumbs_done > 0
    });
    // The whole library, in any order, and then some of it. The last ones that are
    // asked for come first.
    let want = |photo: PhotoId, rank| Want {
        photo,
        source: Source::Thumb(ThumbSize::MIN),
        rank,
        near: false,
    };
    let ids: Vec<PhotoId> = ui.scene.snapshot.photos.id.iter().copied().collect();
    let all = ids.iter().map(|&photo| want(photo, 5)).collect();
    ui.engine.want(all);
    let some: Vec<PhotoId> = ids.iter().rev().take(20).copied().collect();
    ui.engine
        .want(some.iter().map(|&photo| want(photo, 1)).collect());
    ui.until("those", |ui| {
        some.iter().all(|photo| ui.thumbs.contains_key(photo))
    });
    let done = ui.progress.thumbs_done;
    assert!(done < COUNT as usize * 3 / 4, "{done} were made before");
    ui.until("the rest", |ui| ui.progress.thumbs_done >= COUNT as usize);
    ui.until("the end", |ui| ui.progress.is_idle());
    assert_eq!(ui.progress.thumbs_done, COUNT as usize, "none twice");
}

#[test]
fn photos_of_this_day_are_mentioned_once_a_day() {
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    fs::create_dir(&photos).unwrap();
    // Leap days move them by a day or so, which still counts for so few photos.
    let today = memories_catalog::backup::today().unwrap();
    for years in 1..=4 {
        let day = Criterion::Day.date_label(today - years * 365).unwrap();
        let file = jpeg(&JpegSpec {
            width: 300,
            height: 200,
            seed: years as u64,
            exif: Some(Exif {
                make: "Test",
                model: "One",
                taken: &format!("{} 12:00:00", day.replace('-', ":")),
                orientation: 1,
                gps: None,
                shot: None,
            }),
            ..Default::default()
        });
        fs::write(photos.join(format!("{years}.jpg")), file).unwrap();
    }
    write_photo(&photos.join("other.jpg"), 9, 1);
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos);
    ui.until_imported(5);
    ui.until("the news", |ui| !ui.on_this_day.is_empty());
    assert!((3..=5).contains(&ui.on_this_day[0]), "{:?}", ui.on_this_day);
    ui.engine.search("is:onthisday");
    ui.until("what was found", |ui| {
        ui.scene.base.len() == ui.on_this_day[0]
    });
    drop(ui);

    let mut ui = Ui::start(&data);
    ui.until_imported(5);
    ui.engine.search("on this day");
    ui.until("the same", |ui| (3..=5).contains(&ui.scene.base.len()));
    assert!(ui.on_this_day.is_empty(), "not again on the same day");
}

#[test]
fn a_wrong_clock_is_corrected_undone_and_exported() {
    use memories_engine::{parse_time, time_text, ExportFormat};
    let dir = tempfile::tempdir().unwrap();
    let (photos, out) = (dir.path().join("photos"), dir.path().join("out"));
    fs::create_dir(&out).unwrap();
    // Two of the camera "Two" on one day and one on the next, and one of "One".
    for (seed, day) in [(1, 3), (3, 3), (5, 4), (2, 3)] {
        write_photo(&photos.join(format!("{seed}.jpg")), seed, day);
    }
    let before = listing(&photos);
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until_imported(4);
    let times = |ui: &Ui| -> Vec<String> {
        let photos = &ui.scene.snapshot.photos;
        let mut all: Vec<String> = photos.taken.iter().map(|t| time_text(*t)).collect();
        all.sort();
        all
    };
    let as_shot = [
        "2024-06-03 12:00",
        "2024-06-03 12:00",
        "2024-06-03 12:00",
        "2024-06-04 12:00",
    ];
    assert_eq!(times(&ui), as_shot);
    let index = |ui: &Ui, seconds: i64| {
        let taken = &ui.scene.snapshot.photos.taken;
        taken
            .iter()
            .position(|t| t.rem_euclid(60) == seconds)
            .unwrap()
    };
    let row = index(&ui, 1);
    let (photo, now) = {
        let photos = &ui.scene.snapshot.photos;
        (photos.id[row], photos.taken[row])
    };

    // All of the camera, which was a day and two hours behind.
    let right = parse_time("2024-06-04 14:00", now).unwrap();
    ui.engine.correct_clock(photo, right, false);
    let all = [
        "2024-06-03 12:00",
        "2024-06-04 14:00",
        "2024-06-04 14:00",
        "2024-06-05 14:00",
    ];
    ui.until("the right time", |ui| times(ui) == all);
    // Only that day. What was corrected before does not count twice.
    let right = parse_time("2024-06-03 13:00", now).unwrap();
    ui.engine.correct_clock(photo, right, true);
    let day = [
        "2024-06-03 12:00",
        "2024-06-03 13:00",
        "2024-06-03 13:00",
        "2024-06-05 14:00",
    ];
    ui.until("only one day", |ui| times(ui) == day);

    // Turned, so that the copy has to be made and is not the file as it is.
    ui.engine
        .edit(vec![photo], memories_engine::EditChange::Turn(true));
    ui.until("turned", |ui| {
        !ui.scene.snapshot.photos.edit(photo).is_none()
    });
    ui.engine
        .export(vec![photo], ExportFormat::Jpeg, out.clone());
    ui.until("the export", |ui| !ui.exported.is_empty());
    ui.engine.undo();
    ui.until("not turned", |ui| {
        ui.scene.snapshot.photos.edit(photo).is_none()
    });
    let copy = memories_ingest::read_metadata(&out.join("1.jpg")).unwrap();
    let taken = copy
        .taken
        .expect("an exported photo knows when it was taken");
    assert_eq!(taken, right);
    assert_eq!(
        (copy.device, copy.location),
        (None, None),
        "and nothing else"
    );

    ui.engine.undo();
    ui.until("undone", |ui| times(ui) == all);
    ui.engine.undo();
    ui.until("undone", |ui| times(ui) == as_shot);
    ui.engine.redo();
    ui.until("done again", |ui| times(ui) == all);
    let device = ui.scene.snapshot.photos.device[row];
    ui.engine.reset_clock(device);
    ui.until("as the camera had it", |ui| times(ui) == as_shot);
    assert_eq!(listing(&photos), before, "the files stay as they were");
}

/// An ARW file whose preview is much smaller than the photo.
fn sony_photo(path: &Path, stored: raw::Stored, orientation: u16) -> Vec<u8> {
    let light = |x: u32, y: u32| match (x / 60 + y / 60) % 2 {
        0 => [0.4; 3],
        _ => [0.1; 3],
    };
    let mut small = Image::new(300, 200);
    for (i, pixel) in small.rgb.as_chunks_mut::<3>().0.iter_mut().enumerate() {
        let (x, y) = (i as u32 % 300, i as u32 / 300);
        let bright = light(x * 4 + 2, y * 4 + 2)[0] > 0.2;
        pixel.fill(if bright { 170 } else { 89 });
    }
    let preview = memories_codec::encode::jpeg(&small, 95, None).unwrap();
    let file = raw::sony((1200, 800), stored, &preview, orientation, light);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, &file).unwrap();
    file
}

#[test]
fn lenses_are_corrected_once_and_only_if_they_are_known() {
    use memories_engine::{Edit, EditChange};
    use memories_testkit::exif::Shot;
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    fs::create_dir(&photos).unwrap();
    for (i, lens) in ["FE 24-105mm F4 G OSS", "----"].into_iter().enumerate() {
        let file = jpeg(&JpegSpec {
            width: 300,
            height: 200,
            seed: 7 + i as u64,
            exif: Some(Exif {
                make: "SONY",
                model: "ILCE-7M4",
                taken: &format!("2024:07:0{} 12:00:00", i + 1),
                orientation: 1,
                gps: None,
                shot: Some(Shot {
                    time: [1, 250],
                    aperture: [4, 1],
                    iso: 100,
                    bias: [0, 1],
                    focal: 24,
                    bracket: false,
                    lens,
                }),
            }),
            ..Default::default()
        });
        fs::write(photos.join(format!("{i}.jpg")), file).unwrap();
    }
    // It has its own numbers.
    sony_photo(&photos.join("2.arw"), raw::Stored::Plain, 1);
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until_imported(3);
    let all: Vec<PhotoId> = ui.scene.snapshot.photos.id.iter().copied().collect();
    ui.engine.correct_lenses(all.clone());
    ui.until("the lenses", |ui| ui.lenses == [[1, 1, 1]]);
    let edits = |ui: &Ui| -> Vec<Edit> {
        let photos = &ui.scene.snapshot.photos;
        all.iter().map(|photo| photos.edit(*photo)).collect()
    };
    let corrected = |ui: &Ui| {
        let edits = edits(ui).into_iter();
        edits.filter(|edit| !edit.lens.known.is_none()).count()
    };
    ui.until("one that is corrected", |ui| corrected(ui) == 1);
    let known = edits(&ui).into_iter().find(|edit| !edit.is_none()).unwrap();
    // Pasting its changes to others leaves out what only fits this photo.
    let mut colors = known;
    colors.light.brightness = 20;
    ui.engine.edit(all.clone(), EditChange::Set(colors));
    ui.until("all are brighter", |ui| {
        edits(ui).iter().all(|edit| edit.light.brightness == 20)
    });
    assert_eq!(corrected(&ui), 1);
    drop(ui);
    let mut ui = Ui::start(&data);
    ui.until("the next start", |ui| ui.scene.base.len() == 3);
    assert!(edits(&ui).iter().any(|edit| edit.lens == known.lens));
    assert_eq!(ui.problems, Vec::<String>::new());
}

#[test]
fn notes_captions_status_and_the_lens_are_found_again() {
    use memories_engine::Telling;
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    for i in 0..4 {
        write_photo(&photos.join(format!("{i}.jpg")), i * 31 + 1, 1 + i as u32);
    }
    // Another program has written a title into the first one.
    let path = photos.join("0.jpg");
    let file = fs::read(&path).unwrap();
    let xmp = b"http://ns.adobe.com/xap/1.0/\0<x:xmpmeta><rdf:RDF><rdf:Description>\
        <dc:title><rdf:Alt><rdf:li>Lighthouse at dusk</rdf:li></rdf:Alt></dc:title>\
        </rdf:Description></rdf:RDF></x:xmpmeta>";
    let length = (xmp.len() as u16 + 2).to_be_bytes();
    let parts = [&file[..2], &[0xFF, 0xE1], &length, xmp, &file[2..]];
    fs::write(&path, parts.concat()).unwrap();
    let before = listing(&photos);

    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until_imported(4);
    let all: Vec<PhotoId> = ui.scene.snapshot.photos.id.iter().copied().collect();
    let captions = ui.scene.snapshot.photos.captions.clone();
    let (captioned, text) = captions.iter().next().unwrap();
    assert_eq!((captions.len(), &**text), (1, "Lighthouse at dusk"));
    let free: Vec<PhotoId> = all.iter().copied().filter(|p| p != captioned).collect();

    ui.engine
        .note(vec![free[0]], "  Give this one to Grandma ".into());
    ui.engine.assign(vec![free[1]], "Status", "To edit");
    let names = memories_engine::lens_names();
    let lens = names
        .iter()
        .find(|name| name.starts_with("Canon EF 50mm"))
        .unwrap();
    assert!(memories_engine::lens_names()
        .iter()
        .any(|name| name == lens));
    ui.engine
        .tell(vec![free[2]], Telling::Lens(Some(lens.clone())));
    // It is corrected at once, at the only focal length that it has.
    ui.until("the lens", |ui| {
        let photos = &ui.scene.snapshot.photos;
        ui.lenses == [[1, 0, 0]] && !photos.edit(free[2]).lens.known.is_none()
    });
    let shown = |ui: &Ui| -> Vec<PhotoId> {
        let mut all: Vec<_> = (0..ui.scene.base.len())
            .map(|i| ui.scene.photo_id(i))
            .collect();
        all.sort();
        all
    };
    for (search, expected) in [
        ("grandma", free[0]),
        ("note:give", free[0]),
        ("is:noted", free[0]),
        ("lighthouse", *captioned),
        ("caption:dusk", *captioned),
        ("status:edit", free[1]),
        ("lens:canon", free[2]),
    ] {
        ui.engine.search(search);
        ui.until(search, |ui| {
            ui.scene.search == search && shown(ui) == [expected]
        });
    }
    ui.engine.search("");
    ui.until("all", |ui| ui.scene.base.len() == 4);
    // An empty note is none, and that can be undone.
    let note = |ui: &Ui| ui.scene.snapshot.photos.notes.get(&free[0]).cloned();
    ui.engine.note(vec![free[0]], " ".into());
    ui.until("no note", |ui| note(ui).is_none());
    ui.engine.undo();
    ui.until("the note", |ui| note(ui).is_some());
    drop(ui);
    let mut ui = Ui::start(&data);
    ui.until("the next start", |ui| ui.scene.base.len() == 4);
    assert_eq!(note(&ui).as_deref(), Some("Give this one to Grandma"));
    assert_eq!(listing(&photos), before, "nothing is written into files");
    assert_eq!(ui.problems, Vec::<String>::new());
}

#[test]
fn raw_files_of_sony_are_developed() {
    use memories_engine::ExportFormat;
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    let out = dir.path().join("out");
    fs::create_dir(&out).unwrap();
    sony_photo(&photos.join("a.arw"), raw::Stored::Blocks, 1);
    let upright = sony_photo(&photos.join("b.arw"), raw::Stored::Plain, 8);
    // The sensor data ends too early.
    fs::write(photos.join("c.arw"), &upright[..upright.len() / 2]).unwrap();
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails", |ui| ui.progress.thumbs_done == 3);
    ui.until_imported(3);
    let known = ui.scene.snapshot.photos.clone();
    let find = |width: u32| (0..3).find(|&row| known.width[row] == width);
    let (a, b) = (find(1200).expect("a"), find(800).expect("b"));
    assert_eq!((known.height[a], known.height[b]), (800, 1200));
    let c = 3 - a - b;
    assert_eq!(known.width[c].max(known.height[c]), 300, "its preview");

    let original = |ui: &mut Ui, row: usize, px: u32| {
        let before = ui.originals.len();
        ui.engine
            .want(vec![want(known.id[row], Source::Original(px))]);
        ui.until("the photo", |ui| ui.originals.len() > before);
        let last = ui.originals.pop().unwrap();
        assert_eq!(last.photo, known.id[row]);
        last
    };
    // The preview is enough as long as it is small on the screen.
    let small = original(&mut ui, a, 300);
    assert_eq!((small.width, small.height, small.full), (300, 200, false));
    let large = original(&mut ui, a, 1200);
    assert_eq!((large.width, large.height, large.full), (1200, 800, true));
    let green = |x: usize, y: usize| large.rgba[(y * 1200 + x) * 4 + 1] as i32;
    let (bright, dark) = (green(30, 30), green(90, 30));
    assert!(
        (bright - 170).abs() < 14 && (dark - 89).abs() < 14,
        "{bright} {dark}"
    );
    // Sharp, which the preview is not.
    assert!((green(56, 30) - green(63, 30)).abs() > 60);
    let turned = original(&mut ui, b, 1200);
    assert_eq!((turned.width, turned.height), (1200, 800));
    assert_eq!(turned.orientation, 8);

    ui.engine
        .export(vec![known.id[b]], ExportFormat::Png, out.clone());
    ui.until("the export", |ui| !ui.exported.is_empty());
    let size = memories_ingest::read_metadata(&out.join("b.png")).unwrap();
    assert_eq!((size.width, size.height), (800, 1200));
}

#[test]
fn a_large_photo_opens_as_it_is_in_its_thumbnail() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    fs::create_dir(&photos).unwrap();
    // Large enough for the decoder that uses all processors, and a damaged one.
    let file = jpeg(&JpegSpec {
        width: 2700,
        height: 1800,
        seed: 3,
        ..Default::default()
    });
    fs::write(photos.join("a.jpg"), &file).unwrap();
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until("the thumbnail", |ui| ui.progress.thumbs_done == 1);
    ui.until_imported(1);
    let photo = ui.scene.snapshot.photos.id[0];
    let expected = memories_codec::image::decode(&file).unwrap();
    let mean = |pixels: &[u8], step: usize| -> [f64; 3] {
        std::array::from_fn(|c| {
            let own = pixels.chunks(step).map(|pixel| pixel[c] as f64);
            own.sum::<f64>() / (pixels.len() / step) as f64
        })
    };
    for (px, size) in [(2700, (2700, 1800)), (1300, (1350, 900)), (600, (675, 450))] {
        ui.originals.clear();
        ui.engine.want(vec![want(photo, Source::Original(px))]);
        ui.until("the photo", |ui| !ui.originals.is_empty());
        let made = &ui.originals[0];
        assert_eq!((made.width, made.height), size);
        // No change of brightness or color is seen when one takes the place of the other.
        let (new, old) = (mean(&made.rgba, 4), mean(&expected.rgb, 3));
        for c in 0..3 {
            assert!((new[c] - old[c]).abs() < 0.6, "{px}: {new:?} and {old:?}");
        }
    }
}

#[test]
fn thumbnails_come_from_the_small_picture_in_the_file() {
    use memories_testkit::photo::{mpo, Views};
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    fs::create_dir(&photos).unwrap();
    let sized = |seed, width, height| {
        jpeg(&JpegSpec {
            width,
            height,
            seed,
            ..Default::default()
        })
    };
    // Another picture, so that the test can tell which was used.
    let (own, other) = (sized(3, 2700, 1800), sized(9, 1620, 1080));
    let cropped = sized(3, 2400, 1600);
    let files = [
        ("a.jpg", mpo(&[own.clone(), other.clone()], Views::Smaller)),
        // As after a crop by a program that kept the list.
        (
            "b.jpg",
            mpo(&[cropped.clone(), sized(9, 1920, 1080)], Views::Smaller),
        ),
    ];
    for (name, file) in &files {
        fs::write(photos.join(name), file).unwrap();
    }
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until("the thumbnails", |ui| ui.progress.thumbs_done == 2);
    ui.until_imported(2);
    let size = ThumbSize::new(256).unwrap();
    let scene = ui.scene.clone();
    let id = |width| {
        let found = (0..2).find(|&index| scene.photo_size(index).0 == width);
        scene.photo_id(found.unwrap())
    };
    let [a, b] = [2700, 2400].map(id);
    ui.engine
        .want([a, b].map(|id| want(id, Source::Thumb(size))).to_vec());
    ui.until("images", |ui| ui.thumbs.len() == 2);
    let expect = |file: &[u8]| {
        let image = memories_codec::image::decode(file).unwrap();
        image.shrunk(256, ui.thumbs[&a].height)
    };
    let (own, other, cropped) = (expect(&own), expect(&other), expect(&cropped));
    for (id, right, wrong) in [(a, &other, &own), (b, &cropped, &other)] {
        let thumb = &ui.thumbs[&id];
        let shown = memories_codec::bc1::decode(&thumb.bc1, thumb.width, thumb.height);
        let far = |image| memories_duplicates::difference(&shown, image).0;
        assert!(
            far(right) * 3.0 < far(wrong),
            "{} {}",
            far(right),
            far(wrong)
        );
    }
    // The photo itself is what opens.
    ui.engine.want(vec![want(a, Source::Original(2700))]);
    ui.until("the photo", |ui| !ui.originals.is_empty());
    assert_eq!(
        (ui.originals[0].width, ui.originals[0].height),
        (2700, 1800)
    );
}

#[test]
fn photos_are_changed_without_changing_their_files() {
    use memories_codec::{edit, image};
    use memories_engine::{Edit, EditChange, ExportFormat, Light};
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    let out = dir.path().join("out");
    fs::create_dir(&photos).unwrap();
    fs::create_dir(&out).unwrap();
    let sized = |seed, width, height, orientation| {
        jpeg(&JpegSpec {
            width,
            height,
            seed,
            exif: Some(Exif {
                make: "Test",
                model: "One",
                taken: "2024:06:03 12:00:00",
                orientation,
                gps: None,
                shot: None,
            }),
            ..Default::default()
        })
    };
    // Stored on its side: 800 x 1200 as it is shown.
    let file = sized(3, 1200, 800, 6);
    fs::write(photos.join("a.jpg"), &file).unwrap();
    // The same picture, smaller, which is hidden behind it.
    let upright = image::decode(&file).unwrap().oriented(6);
    let small = memories_codec::encode::jpeg(&upright.shrunk(400, 600), 90, None).unwrap();
    fs::write(photos.join("a small.jpg"), small).unwrap();
    fs::write(photos.join("b.jpg"), sized(8, 900, 600, 1)).unwrap();
    let before = listing(&photos);

    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until("the import", |ui| ui.progress.thumbs_done == 3);
    ui.until_imported(2);
    let index = |ui: &Ui, whole| {
        let row = |i: &usize| ui.scene.layout.photos[*i].row as usize;
        let photos = &ui.scene.snapshot.photos;
        (0..2).find(|i| photos.whole(row(i)) == whole).unwrap()
    };
    let a = ui.scene.photo_id(index(&ui, (800, 1200)));
    let shown = |ui: &Ui| ui.scene.photo_size(index(ui, (800, 1200)));
    let files = ui.scene.copies_of(index(&ui, (800, 1200)));
    assert_eq!(files.len(), 2);

    ui.engine.edit(vec![a], EditChange::Turn(true));
    ui.until("the new shape", |ui| shown(ui) == (1200, 800));
    let light = Light {
        gray: true,
        brightness: 40,
        ..Default::default()
    };
    let changes = Edit {
        crop: [0, 0, 32_768, 32_768],
        light,
        ..Edit::default().turned(true)
    };
    ui.engine.edit(vec![a], EditChange::Set(changes));
    ui.until("the crop", |ui| shown(ui) == (600, 400));
    // All files of the picture are changed, because each may be shown one day.
    let edited = &ui.scene.snapshot.photos.edited;
    assert!(edited.len() == 2 && files.iter().all(|f| edited[f].edit == changes));

    // Thumbnail, photo and export show the same.
    let alone = |count: usize, run: &(dyn Fn(usize) + Sync)| (0..count).for_each(run);
    let expected = edit::apply(&upright, &changes, &alone);
    let close = |image: &image::Image, what: &str| {
        let (w, h) = (image.width.min(600), image.height.min(400));
        let (a, b) = (image.shrunk(w, h), expected.shrunk(w, h));
        let far = memories_duplicates::difference(&a, &b).0;
        assert!(far < 4.0, "{what}: {far}");
    };
    let size = ThumbSize::new(256).unwrap();
    let key = {
        let photos = &ui.scene.snapshot.photos;
        photos.picture_key(photos.position(a).unwrap())
    };
    ui.engine.want(vec![want(a, Source::Thumb(size))]);
    ui.until("the thumbnail", |ui| {
        ui.thumbs
            .get(&a)
            .is_some_and(|thumb| thumb.source_key == key)
    });
    let thumb = &ui.thumbs[&a];
    assert_eq!((thumb.width, thumb.height), (256, 171));
    let thumb = memories_codec::bc1::decode(&thumb.bc1, thumb.width, thumb.height);
    close(&thumb, "the thumbnail");
    ui.engine.want(vec![want(a, Source::Original(600))]);
    ui.until("the photo", |ui| !ui.originals.is_empty());
    let made = ui.originals.pop().unwrap();
    assert_eq!((made.width, made.height, made.orientation), (600, 400, 1));
    assert_eq!(made.key, key);
    let rgba = image::Rgba {
        width: made.width,
        height: made.height,
        pixels: made.rgba,
    };
    close(&rgba.to_rgb(), "the photo");
    let mut choices = ui.preferences.clone().unwrap();
    for plain in [false, true] {
        choices.export.plain = plain;
        ui.engine.set_preferences(choices.clone());
        ui.engine.export(vec![a], ExportFormat::Png, out.clone());
    }
    ui.until("the exports", |ui| ui.exported.len() == 2);
    let read = |name: &str| image::decode(&fs::read(out.join(name)).unwrap()).unwrap();
    close(&read("a.png"), "the export");
    assert_eq!(read("a (2).png"), upright);

    // For the editor, all of it.
    ui.engine.plain(a, 1200);
    ui.until("the whole photo", |ui| !ui.plain.is_empty());
    let plain = ui.plain[0].as_ref().unwrap();
    assert_eq!(
        (plain.width, plain.height, plain.orientation),
        (1200, 800, 6)
    );

    // Copies are still found by the photo itself.
    ui.until("no work", |ui| ui.progress.is_idle());
    ui.engine.find_duplicates();
    ui.until("the duplicates", |ui| ui.duplicates_found == [1]);
    ui.engine.show_all_photos();
    ui.engine.search("is:edited");
    ui.until("what is changed", |ui| {
        ui.scene.base.len() == 1 && !ui.scene.duplicates
    });
    ui.engine.search("");
    ui.until("all", |ui| ui.scene.base.len() == 2);

    ui.engine.undo();
    // The setting of the export.
    ui.engine.undo();
    ui.until("undone", |ui| {
        shown(ui) == (1200, 800) || shown(ui) == (600, 400)
    });
    while shown(&ui) != (800, 1200) {
        let now = shown(&ui);
        ui.engine.undo();
        ui.until("one step back", |ui| shown(ui) != now);
    }
    ui.engine.redo();
    ui.until("turned again", |ui| shown(ui) == (1200, 800));
    ui.until("no work", |ui| ui.progress.is_idle());
    drop(ui);

    // It is remembered, with its thumbnails.
    let mut ui = Ui::start(&data);
    ui.until_imported(2);
    assert_eq!(shown(&ui), (1200, 800));
    assert_eq!(ui.progress.thumbs_done, 0);
    ui.engine.edit(vec![a], EditChange::Reset);
    ui.until("the original", |ui| shown(ui) == (800, 1200));
    assert!(ui.scene.snapshot.photos.edited.is_empty());
    assert_eq!(listing(&photos), before, "the files stay as they were");
}

#[test]
fn each_import_has_a_number_that_can_be_searched_for() {
    use memories_engine::{Came, Import};
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    write_photo(&photos.join("a/0.jpg"), 0, 1);
    write_photo(&photos.join("b/1.jpg"), 1, 2);
    let mut ui = Ui::start(&data);
    // Two folders at once are one import.
    ui.engine.add_folder(photos.join("a"));
    ui.engine.add_folder(photos.join("b"));
    ui.until("the import", |ui| ui.progress.thumbs_done == 2);
    ui.until_imported(2);
    let all = |ui: &Ui| -> Vec<Import> { ui.scene.snapshot.imports.to_vec() };
    assert_eq!(all(&ui).len(), 1);
    assert_eq!((all(&ui)[0].id, all(&ui)[0].came), (1, Came::Added));
    assert_eq!(ui.scene.snapshot.photos.import.to_vec(), [1, 1]);

    // Copied into the library.
    let (from, into) = (dir.path().join("card"), dir.path().join("library"));
    write_photo(&from.join("2.jpg"), 2, 3);
    ui.engine.bring(vec![from], Bring::Copy, into);
    ui.until("the copy", |ui| ui.scene.snapshot.photos.import.len() == 3);
    ui.until_imported(3);
    assert_eq!(all(&ui)[1].came, Came::Copied);

    // Found later, and a changed file stays where it was.
    std::thread::sleep(Duration::from_millis(1100));
    write_photo(&photos.join("a/3.jpg"), 3, 4);
    write_photo(&photos.join("a/0.jpg"), 5, 4);
    ui.engine.rescan();
    ui.until("the new one", |ui| ui.scene.snapshot.imports.len() == 3);
    ui.until_imported(4);
    let imports = ui.scene.snapshot.photos.import.to_vec();
    assert_eq!(imports, [1, 1, 2, 3]);
    assert_eq!(all(&ui)[2].came, Came::Found);

    for (text, count) in [
        ("import:1", 2),
        ("import:2..3", 2),
        ("import:last", 1),
        ("import:none", 0),
        ("import:1999", 0),
        ("import:2020..", 4),
    ] {
        ui.engine.search(text);
        ui.until(text, |ui| ui.scene.search == text);
        assert_eq!(ui.scene.base.len(), count, "{text}");
    }
    ui.engine.search("");
    ui.until("all", |ui| ui.scene.search.is_empty());
    group_by(&mut ui, &[Criterion::Import]);
    ui.until("the groups", |ui| ui.scene.labels.len() == 4);
    assert!(ui.scene.labels[1..]
        .iter()
        .all(|label| label.starts_with("Import ")));
    drop(ui);
    let mut ui = Ui::start(&data);
    ui.until_imported(4);
    assert_eq!(ui.scene.snapshot.photos.import.to_vec(), imports);
}

#[test]
fn an_import_is_shown_by_camera_and_the_user_adds_what_is_missing() {
    use memories_engine::{overview, Telling};
    let dir = tempfile::tempdir().unwrap();
    let (photos, data) = (dir.path().join("photos"), dir.path().join("data"));
    for seed in 0..5 {
        write_photo(&photos.join(format!("{seed}.jpg")), seed, 1 + seed as u32);
    }
    // Scanned slides say nothing at all.
    for (seed, (width, height)) in (10..).zip([(320, 180), (180, 320), (240, 240)]) {
        let file = jpeg(&JpegSpec {
            width,
            height,
            seed,
            ..Default::default()
        });
        fs::write(photos.join(format!("slide {seed}.jpg")), file).unwrap();
    }
    let before = listing(&photos);
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos.clone());
    ui.until("the import", |ui| ui.progress.thumbs_done == 8);
    ui.until_imported(8);
    let groups = |ui: &Ui| overview(&ui.scene.snapshot, 1);
    let all = groups(&ui);
    let sizes: Vec<_> = all.iter().map(|group| group.photos.len()).collect();
    assert_eq!(sizes, [3, 3, 2]);
    assert_eq!(
        (&all[0].camera, all[0].taken, all[0].undated),
        (&None, None, 3)
    );
    assert_eq!(all[1].camera.as_ref().unwrap().1, "Test One");
    assert_eq!(
        (all[1].undated, all[1].told, &all[1].kinds[..]),
        (0, 0, &["JPG"][..])
    );
    let [first, last] = all[1].taken.unwrap();
    assert_eq!((last - first) / 86_400, 4);

    // Matched to a camera that is known, and to a date.
    let slides = all[0].photos.clone();
    let same = Telling::Camera(Some("Test Two".into()));
    ui.engine.tell(slides.clone(), same);
    ui.until("the camera", |ui| groups(ui).len() == 2);
    let all = groups(&ui);
    assert_eq!(
        (all[0].photos.len(), all[0].told, all[0].undated),
        (5, 3, 3)
    );
    assert_eq!(
        ui.scene.snapshot.devices.len(),
        2,
        "no other one with that name"
    );
    let start = memories_engine::parse_time("1998-07-04 12:00", 0).unwrap();
    ui.engine.tell(slides.clone(), Telling::Taken(Some(start)));
    ui.until("the date", |ui| groups(ui)[0].undated == 0);
    let taken = |ui: &Ui| -> Vec<i64> {
        let photos = &ui.scene.snapshot.photos;
        slides
            .iter()
            .map(|id| photos.taken[photos.position(*id).unwrap()])
            .collect()
    };
    assert_eq!(
        taken(&ui),
        [start, start + 60, start + 120],
        "in their order"
    );
    ui.engine.search("1998");
    ui.until("the slides", |ui| ui.scene.base.len() == 3);
    ui.engine.search("");
    ui.until("all", |ui| ui.scene.base.len() == 8);

    ui.engine.undo();
    ui.until("without a date", |ui| groups(ui)[0].undated == 3);
    ui.engine.undo();
    ui.until("without a camera", |ui| groups(ui).len() == 3);
    ui.engine.redo();
    ui.until("with it again", |ui| groups(ui).len() == 2);
    // A new name, and back to what the files say.
    ui.engine.tell(
        slides.clone(),
        Telling::Camera(Some(" Slide scanner ".into())),
    );
    let named = |ui: &Ui| {
        groups(ui)
            .iter()
            .any(|g| g.camera.as_ref().is_some_and(|c| c.1 == "Slide scanner"))
    };
    ui.until("the new name", |ui| named(ui));
    ui.engine.tell(slides, Telling::Camera(None));
    ui.until("nothing", |ui| groups(ui)[0].camera.is_none());
    assert_eq!(listing(&photos), before, "the files stay as they were");
}

#[test]
fn groups_are_inside_other_groups() {
    use memories_engine::{group_path, groups_around};
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    for seed in 0..8 {
        write_photo(&photos.join(format!("{seed}.jpg")), seed, 1 + seed as u32);
    }
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos);
    ui.until("the import", |ui| ui.progress.thumbs_done == 8);
    ui.until_imported(8);
    let ids: Vec<PhotoId> = ui.scene.snapshot.photos.id.to_vec();
    ui.engine
        .assign(ids[..2].to_vec(), "Group", "Conventions/Magfest");
    ui.engine
        .assign(ids[2..5].to_vec(), "Group", "Anime Boston");
    ui.engine.assign(ids[5..6].to_vec(), "Group", "Conventions");
    let id = |ui: &Ui, name: &str| {
        let fields = &ui.scene.snapshot.fields;
        fields.with_name(fields::GROUP, name).map(|value| value.id)
    };
    ui.until("the groups", |ui| id(ui, "Anime Boston").is_some());
    let boston = id(&ui, "Anime Boston").unwrap();
    ui.engine.nest(boston, Some("Conventions"));
    let year = [Criterion::Field(fields::GROUP), Criterion::Year];
    let mut new = ui.preferences.clone().unwrap();
    new.criteria = year.to_vec();
    ui.engine.set_preferences(new);
    let tree = |ui: &Ui| -> Vec<String> {
        let groups = ui.scene.layout.groups.iter().zip(&ui.scene.labels);
        let shown = groups.filter(|(group, _)| !group.alone);
        shown
            .map(|(group, label)| format!("{} {label} {}", group.depth, group.count))
            .collect()
    };
    ui.until("the inner groups", |ui| {
        ui.scene.labels.contains(&"Anime Boston 2024".into())
    });
    let mut found = tree(&ui);
    found.sort();
    let mut expected = [
        "0 All photos 8",
        "1 Conventions 6",
        "2 Anime Boston 3",
        "2 Magfest 2",
        "2 Others 1",
        "3 Anime Boston 2024 3",
        "3 Magfest 2024 2",
        "3 Conventions 2024 1",
        "1 No group 2",
        "3 2024 2",
    ];
    expected.sort();
    assert_eq!(found, expected);
    // A group inside of its place, and the search for the outer one.
    let groups = &ui.scene.layout.groups;
    for group in groups.iter().filter(|group| group.depth > 1) {
        let outer = &groups[group.parent as usize];
        let far = (group.x - outer.x).hypot(group.y - outer.y);
        assert!(far + group.radius <= outer.radius * 1.0001);
    }
    ui.engine.search("group:conventions");
    ui.until("all conventions", |ui| ui.scene.base.len() == 6);
    ui.engine.search("");
    ui.until("everything", |ui| ui.scene.base.len() == 8);

    // It cannot go around itself.
    let outer = id(&ui, "Conventions").unwrap();
    ui.engine.nest(outer, Some("Magfest"));
    ui.until("the reason", |ui| !ui.problems.is_empty());
    ui.problems.clear();
    // One more around both, and then the middle one goes.
    ui.engine.nest(outer, Some("Travel"));
    ui.until("three steps", |ui| {
        ui.scene.labels.contains(&"Travel".into())
    });
    let way = |ui: &Ui, name: &str| {
        let around = groups_around(&ui.scene.snapshot.fields, fields::GROUP);
        group_path(&around, id(ui, name).unwrap()).len()
    };
    assert_eq!(way(&ui, "Magfest"), 3);
    ui.engine.remove_value(outer);
    ui.until("it is gone", |ui| id(ui, "Conventions").is_none());
    assert_eq!((way(&ui, "Magfest"), way(&ui, "Anime Boston")), (2, 2));
    ui.engine.undo();
    ui.until("it is back", |ui| id(ui, "Conventions").is_some());
    assert_eq!(way(&ui, "Magfest"), 3);
    ui.engine.nest(boston, None);
    ui.until("outside", |ui| way(ui, "Anime Boston") == 1);
    assert_eq!(ui.problems, Vec::<String>::new());
}

#[test]
fn cameras_are_offered_once_and_copied_as_the_user_said() {
    let dir = tempfile::tempdir().unwrap();
    let (disks, mut ui) = Disks::start(dir.path());
    let library = dir.path().join("library");
    let card = |i: u64| disks.at(&format!("drawer/DCIM/100MSDCF/DSC{i:05}.jpg"));
    for i in 1..4 {
        write_photo(&card(i), i, 1);
    }
    ui.engine.watch_space(library.clone());
    ui.until("preferences", |ui| ui.preferences.is_some());
    disks.plug("card", "drawer", "e");
    ui.until("the question", |ui| ui.cameras.len() == 1);
    let (camera, count) = ui.cameras[0].clone();
    assert_eq!((camera.name.as_str(), count), ("Disk card", 3));
    let mut as_there = ui.preferences.clone().unwrap();
    as_there.folders = memories_engine::ImportFolders::Same;
    ui.engine.set_preferences(as_there.clone());
    let before = listing(&disks.at("e/DCIM/100MSDCF"));
    ui.engine
        .bring(camera.folders.clone(), Bring::Camera, library.clone());
    ui.until_imported(3);
    ui.until("the news", |ui| ui.brought.len() == 1);
    assert_eq!(ui.brought[0].1.photos, 3);
    assert_eq!(listing(&disks.at("e/DCIM/100MSDCF")), before);

    // It goes, and comes back without anything new: no question.
    disks.plug("card", "e", "drawer");
    ui.until("it is gone", |ui| ui.cameras.is_empty());
    disks.plug("card", "drawer", "f");
    let start = Instant::now();
    ui.until("a while", |_| start.elapsed() > Duration::from_secs(8));
    assert!(ui.cameras.is_empty());
    disks.plug("card", "f", "drawer");
    ui.until("a while", |_| start.elapsed() > Duration::from_secs(12));

    // From now on always. What was removed from the library does not come back.
    let copy = library.join("DCIM/100MSDCF/DSC00001.jpg");
    fs::remove_file(&copy).unwrap();
    write_photo(&card(9), 9, 1);
    let mut preferences = as_there;
    preferences.cameras = vec![memories_engine::CameraRule {
        id: "card".into(),
        name: "Mine".into(),
        always: true,
    }];
    ui.engine.set_preferences(preferences.clone());
    disks.plug("card", "drawer", "g");
    ui.until("copied by itself", |ui| ui.brought.len() == 2);
    assert_eq!(ui.brought[1].1.photos, 1);
    assert!(!copy.exists() && library.join("DCIM/100MSDCF/DSC00009.jpg").exists());
    assert!(ui.cameras.is_empty());

    // By date, as usual.
    preferences.folders = Default::default();
    ui.engine.set_preferences(preferences.clone());
    disks.plug("card", "g", "drawer");
    write_photo(&card(10), 10, 1);
    // Until it is noticed that it is gone.
    let start = Instant::now();
    ui.until("a while", |_| start.elapsed() > Duration::from_secs(4));
    disks.plug("card", "drawer", "g");
    ui.until("copied by itself again", |ui| ui.brought.len() == 3);
    let names: Vec<String> = listing(&library)
        .into_iter()
        .map(|(path, _)| path.to_string_lossy().replace('\\', "/"))
        .collect();
    let new = names.iter().find(|name| name.ends_with("DSC00010.jpg"));
    let folders: Vec<&str> = new.unwrap().rsplit('/').skip(1).take(2).collect();
    assert!(folders[0].starts_with(folders[1]), "{names:?}");
    assert_eq!((folders[0].len(), folders[1].len()), (10, 4));

    // Another one is ignored.
    write_photo(&disks.at("drawer2/DCIM/a.jpg"), 20, 1);
    preferences.cameras[0].id = "phone".into();
    preferences.cameras[0].always = false;
    ui.engine.set_preferences(preferences);
    disks.plug("phone", "drawer2", "h");
    let start = Instant::now();
    ui.until("a while", |_| start.elapsed() > Duration::from_secs(8));
    assert!(ui.cameras.is_empty() && ui.brought.len() == 3);
}

#[test]
fn shots_of_the_same_second_are_no_copies() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    fs::create_dir_all(&photos).unwrap();
    // The same picture each time, as two shots can look on a tripod.
    let write = |name: &str, width: u16, quality: u8| {
        let file = jpeg(&JpegSpec {
            width,
            height: width * 2 / 3,
            seed: 5,
            quality,
            exif: Some(Exif {
                make: "Sony",
                model: "A7",
                taken: "2024:06:03 12:00:01",
                orientation: 1,
                gps: None,
                shot: None,
            }),
            ..Default::default()
        });
        fs::write(photos.join(name), file).unwrap();
    };
    write("DSC1.jpg", 900, 95);
    write("DSC2.jpg", 900, 94);
    // A smaller copy of the first, as a messenger makes it.
    let first = fs::read(photos.join("DSC1.jpg")).unwrap();
    let small = memories_codec::image::decode(&first)
        .unwrap()
        .shrunk(450, 300);
    let small = memories_codec::encode::jpeg(&small, 80, None).unwrap();
    fs::write(photos.join("small.jpg"), small).unwrap();
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until("thumbnails", |ui| {
        ui.progress.thumbs_done == 3 && ui.progress.is_idle()
    });
    ui.engine.find_duplicates();
    ui.until("the search", |ui| ui.duplicates_found == [1]);
    ui.engine.show_all_photos();
    ui.until("two pictures", |ui| {
        !ui.scene.duplicates && ui.scene.base.len() == 2
    });
    let mut copies = ui.scene.copies.clone();
    copies.sort();
    assert_eq!(copies, [1, 2], "the small one belongs to one of the two");
}

#[test]
fn frequent_searches_are_suggested_and_can_be_forgotten() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    for i in 0..3 {
        write_photo(&photos.join(format!("{i}.jpg")), i, 1 + i as u32);
    }
    let data = dir.path().join("data");
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos);
    ui.until_imported(3);
    let ids = vec![ui.scene.photo_id(0)];
    ui.engine.assign(ids, "Keyword", "Beach");
    ui.until("the keyword", |ui| {
        let fields = &ui.scene.snapshot.fields;
        fields.values.iter().any(|value| value.name == "Beach")
    });
    let suggested = |ui: &mut Ui| -> Vec<(String, u32)> {
        let before = ui.examples.len();
        ui.engine.suggest_searches();
        ui.until("suggestions", |ui| ui.examples.len() > before);
        let found = ui.examples.last().unwrap().iter();
        found.map(|e| (e.text.clone(), e.times)).collect()
    };
    let first = suggested(&mut ui);
    assert!(first.contains(&("Beach".into(), 0)), "{first:?}");
    assert!(first.iter().all(|(_, times)| *times == 0));
    // One of them finds nothing, so it is not suggested.
    for text in [
        "beach mp<99",
        "nowhere",
        "nowhere",
        "is:landscape",
        "is:landscape",
    ] {
        ui.engine.searched(text);
    }
    let expected = [("is:landscape", 2), ("beach mp<99", 1)];
    let expected = expected.map(|(text, times)| (text.to_owned(), times));
    assert_eq!(suggested(&mut ui)[..2], expected);
    // Still after a start.
    drop(ui);
    let mut ui = Ui::start(&data);
    ui.until("the library", |ui| ui.scene.base.len() == 3);
    assert_eq!(suggested(&mut ui)[..2], expected);
    // Without the switch nothing is used and nothing is added.
    let mut new = ui.preferences.clone().unwrap();
    new.habits = false;
    ui.engine.set_preferences(new.clone());
    ui.engine.searched("is:portrait");
    assert!(suggested(&mut ui).iter().all(|(_, times)| *times == 0));
    new.habits = true;
    ui.engine.set_preferences(new);
    assert_eq!(suggested(&mut ui)[..2], expected);
    ui.engine.forget_searches(memories_engine::Forget::All);
    assert!(suggested(&mut ui).iter().all(|(_, times)| *times == 0));
}

/// Nobody waits for a drive that is not connected if the same picture is on another one.
#[cfg(unix)]
#[test]
fn a_file_on_a_drive_that_is_away_is_not_tried_first() {
    let dir = tempfile::tempdir().unwrap();
    let [large, small] = ["large", "small"].map(|name| dir.path().join(name));
    three_versions(&large);
    fs::create_dir(&small).unwrap();
    fs::remove_file(large.join("small.png")).unwrap();
    fs::rename(large.join("middle.png"), small.join("a.png")).unwrap();
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(large.clone());
    ui.engine.add_folder(small);
    ui.until_imported(2);
    ui.until("one picture", |ui| ui.scene.copies == [2]);
    let photo = ui.scene.photo_id(0);
    assert_eq!(ui.scene.photo_size(0), (600, 400));
    rename(&large, &dir.path().join("away"));
    ui.engine.rescan();
    ui.until("it is away", |ui| {
        ui.scene
            .snapshot
            .folders
            .iter()
            .any(|folder| folder.offline)
    });
    // At its place is something that never answers when it is opened.
    fs::create_dir(&large).unwrap();
    let status = std::process::Command::new("mkfifo")
        .arg(large.join("large.png"))
        .status();
    assert!(status.unwrap().success());
    ui.originals.clear();
    ui.engine.want(vec![want(photo, Source::Original(600))]);
    ui.until("the other file", |ui| !ui.originals.is_empty());
    let shown = &ui.originals[0];
    assert_eq!((shown.photo, shown.substitute), (photo, true));
    assert_eq!((shown.width, shown.height), (450, 300));
}

#[test]
fn merged_groups_are_changed_after_a_backup() {
    use memories_engine::Step;
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    for i in 0..3 {
        write_photo(&photos.join(format!("{i}.jpg")), i, 1 + i as u32);
    }
    let data = dir.path().join("data");
    let mut ui = Ui::start(&data);
    ui.engine.add_folder(photos);
    ui.until_imported(3);
    let ids: Vec<PhotoId> = (0..3).map(|i| ui.scene.photo_id(i)).collect();
    ui.engine.assign(ids[..2].to_vec(), "Group", "Rome");
    ui.engine.assign(ids[1..].to_vec(), "Group", "Italy");
    let value = |ui: &Ui, name: &str| {
        let fields = &ui.scene.snapshot.fields;
        let found = fields.with_name(fields::GROUP, name);
        found.map(|value| (value.id, value.photos.len()))
    };
    ui.until("the groups", |ui| {
        value(ui, "Rome").is_some() && value(ui, "Italy").is_some()
    });
    let (rome, italy) = (
        value(&ui, "Rome").unwrap().0,
        value(&ui, "Italy").unwrap().0,
    );
    let backups = || {
        let files = fs::read_dir(data.join("backups"))
            .into_iter()
            .flatten()
            .flatten();
        let names = files.map(|file| file.file_name().into_string().unwrap());
        names.filter(|name| name.contains("before-merge")).count()
    };
    ui.engine.change_merges(vec![Step::Merge(italy, rome)]);
    ui.until("one group", |ui| {
        value(ui, "Rome").is_some_and(|(_, n)| n == 3)
    });
    assert_eq!((value(&ui, "Italy"), backups()), (None, 1));
    // One step that is not possible, so none is done.
    ui.engine
        .change_merges(vec![Step::Separate(italy), Step::Separate(rome)]);
    ui.until("the refusal", |ui| !ui.problems.is_empty());
    assert_eq!(value(&ui, "Italy"), None);
    // A backup is not possible, so nothing is done either.
    ui.problems.clear();
    fs::remove_dir_all(data.join("backups")).unwrap();
    fs::write(data.join("backups"), b"in the way").unwrap();
    ui.engine.change_merges(vec![Step::Separate(italy)]);
    ui.until("the refusal", |ui| !ui.problems.is_empty());
    assert_eq!(value(&ui, "Italy"), None);
    fs::remove_file(data.join("backups")).unwrap();
    ui.engine.change_merges(vec![Step::Separate(italy)]);
    ui.until("two groups", |ui| value(ui, "Italy").is_some());
    assert_eq!(value(&ui, "Italy"), Some((italy, 2)));
    assert_eq!(value(&ui, "Rome"), Some((rome, 2)));
}

/// A picture of one color for each face, from left to right. Red, green and blue are three
/// people, and how strong a color is tells their faces apart.
fn write_people(path: &Path, faces: &[[u8; 3]]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let (width, height) = (200 * faces.len() as u32, 200);
    let file = fs::File::create(path).unwrap();
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().unwrap();
    let row: Vec<u8> = faces.iter().flat_map(|face| face.repeat(200)).collect();
    writer.write_image_data(&row.repeat(200)).unwrap();
    writer.finish().unwrap();
}

#[test]
fn people_are_found_named_merged_and_separated() {
    use memories_engine::{AboutFaces, FaceModelNews, People, Step, PEOPLE_FIELD};
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    let (red, green, blue) = (
        |n: u8| [200 + n, 0, 0],
        |n: u8| [0, 200 + n, 0],
        |n: u8| [0, 0, 200 + n],
    );
    write_people(&photos.join("0.png"), &[red(1), green(1)]);
    write_people(&photos.join("1.png"), &[red(2)]);
    write_people(&photos.join("2.png"), &[red(3), blue(3)]);
    write_people(&photos.join("3.png"), &[green(4)]);
    write_people(&photos.join("4.png"), &[green(5), blue(5)]);
    write_people(&photos.join("5.png"), &[red(6), green(6), blue(6)]);

    let data = dir.path().join("data");
    let there = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let start = || {
        let there = there.clone();
        let models: memories_engine::OpenFaces =
            Arc::new(
                move |_, _, _| match there.load(std::sync::atomic::Ordering::Relaxed) {
                    true => Ok((
                        Box::new(memories_faces::sample::Colors),
                        Box::new(memories_faces::sample::Colors),
                    )),
                    false => Err("not there".into()),
                },
            );
        let (sender, woken) = channel();
        let waker = Arc::new(move || {
            let _ = sender.send(());
        });
        let engine = Engine::with_faces(data.clone(), GpuImport::Off, models, waker);
        Ui::with_engine(engine, woken)
    };
    let mut ui = start();
    ui.engine.add_folder(photos.clone());
    ui.until_imported(6);
    // Nothing happens unless the user wants it.
    let mut new = ui.preferences.clone().unwrap();
    assert!(!new.people);
    ui.engine.guess_people();
    std::thread::sleep(Duration::from_millis(200));
    ui.until("nothing", |_| true);
    assert!(ui.scene.snapshot.photos.faces.is_empty() && ui.people.is_none());
    // Without its file, the model has to be fetched first.
    new.people = true;
    ui.engine.set_preferences(new.clone());
    ui.until("the model", |ui| !ui.face_model.is_empty());
    assert_eq!(ui.face_model, [FaceModelNews::Missing]);
    there.store(true, std::sync::atomic::Ordering::Relaxed);
    new.people = false;
    ui.engine.set_preferences(new.clone());
    new.people = true;
    ui.engine.set_preferences(new.clone());
    ui.until("everyone", |ui| {
        ui.people.as_ref().is_some_and(|people| people.looked == 6)
    });
    assert_eq!(ui.face_model.last(), Some(&FaceModelNews::Ready));

    // Three people whom nobody has named.
    let unknown = |ui: &Ui| -> Vec<usize> {
        let guesses = &ui.people.as_ref().unwrap().guesses;
        guesses.unknown.iter().map(Vec::len).collect()
    };
    assert_eq!(unknown(&ui), [4, 4, 3]);
    ui.until("the faces", |ui| ui.scene.snapshot.photos.faces.len() == 11);
    let faces = |ui: &Ui, photo: usize| -> Vec<u32> {
        let id = ui.scene.photo_id(photo);
        let all = ui.scene.snapshot.photos.faces.iter();
        let mut own: Vec<_> = all.filter(|(_, face)| face.photo == id).collect();
        own.sort_by_key(|(_, face)| face.found.rect[0]);
        own.into_iter().map(|(id, _)| *id).collect()
    };
    let index = |ui: &Ui, name: usize| {
        // Photos have the numbers of their files, which are read in that order.
        let mut ids: Vec<PhotoId> = (0..6).map(|i| ui.scene.photo_id(i)).collect();
        ids.sort_unstable();
        (0..6).find(|i| ui.scene.photo_id(*i) == ids[name]).unwrap()
    };
    let first = index(&ui, 0);
    let [r0, g0] = faces(&ui, first)[..] else {
        panic!("two faces")
    };
    ui.people = None;
    ui.engine
        .tell_faces(vec![r0], AboutFaces::Are("Ruby".into()));
    ui.until("the guesses", |ui| ui.people.is_some());
    let person = |ui: &Ui, name: &str| {
        let value = ui.scene.snapshot.fields.person(name);
        value.map(|value| (value.id, value.photos.len()))
    };
    ui.until("Ruby", |ui| person(ui, "Ruby").is_some());
    let (ruby, count) = person(&ui, "Ruby").unwrap();
    assert_eq!(count, 1, "only what the user has said");
    let maybe = ui.people.as_ref().unwrap().guesses.maybe[&ruby].clone();
    assert_eq!((maybe.len(), unknown(&ui)), (3, vec![4, 3]));

    // One is said not to be her, the others are, and Gina gets a name.
    let mine: Vec<u32> = maybe.iter().map(|(face, _)| *face).collect();
    ui.engine
        .tell_faces(vec![mine[0]], AboutFaces::AreNot(ruby));
    ui.engine
        .tell_faces(mine[1..].to_vec(), AboutFaces::Are("Ruby".into()));
    ui.engine
        .tell_faces(vec![g0], AboutFaces::Are("Gina".into()));
    ui.until("both", |ui| {
        person(ui, "Ruby").is_some_and(|(_, n)| n == 3) && person(ui, "Gina").is_some()
    });
    let (gina, _) = person(&ui, "Gina").unwrap();
    let field = ui.scene.snapshot.fields.value(gina).unwrap().field;
    let name = &ui.scene.snapshot.fields.field(field).unwrap().name;
    assert_eq!(name, PEOPLE_FIELD, "a group like others");
    ui.people = None;
    ui.engine.guess_people();
    ui.until("the guesses", |ui| ui.people.is_some());
    let guesses = ui.people.as_ref().unwrap().guesses.clone();
    let again = guesses.maybe.get(&ruby).into_iter().flatten();
    assert!(again.into_iter().all(|(face, _)| *face != mine[0]));

    // A face was somebody else. The photo leaves the group with it, and undo takes it back.
    ui.engine.tell_faces(vec![r0], AboutFaces::Unknown);
    ui.until("one less", |ui| {
        person(ui, "Ruby").is_some_and(|(_, n)| n == 2)
    });
    ui.engine.undo();
    ui.until("as before", |ui| {
        person(ui, "Ruby").is_some_and(|(_, n)| n == 3)
    });
    let who = |ui: &Ui, face: u32| {
        let snapshot = &ui.scene.snapshot;
        People::new(&snapshot.fields).of(&snapshot.photos.faces[&face])
    };
    assert_eq!(who(&ui, r0), Some(ruby));

    // Two people become one and are separated again. Their faces go along.
    ui.engine.change_merges(vec![Step::Merge(gina, ruby)]);
    ui.until("one person", |ui| person(ui, "Gina").is_none());
    assert_eq!((who(&ui, r0), who(&ui, g0)), (Some(ruby), Some(ruby)));
    ui.engine.change_merges(vec![Step::Separate(gina)]);
    ui.until("two people", |ui| person(ui, "Gina").is_some());
    assert_eq!((who(&ui, r0), who(&ui, g0)), (Some(ruby), Some(gina)));

    // All of it is there after a start. The numbers can get lost and are made again.
    drop(ui);
    fs::remove_file(data.join("faces.db")).unwrap();
    let mut ui = start();
    ui.until("everyone", |ui| {
        ui.people.as_ref().is_some_and(|people| people.looked == 6)
    });
    assert_eq!((who(&ui, r0), who(&ui, g0)), (Some(ruby), Some(gina)));
    let guesses = &ui.people.as_ref().unwrap().guesses;
    assert!(guesses.maybe.contains_key(&gina));

    ui.engine.forget_faces();
    ui.until("nothing", |ui| ui.scene.snapshot.photos.faces.is_empty());
    assert!(person(&ui, "Ruby").is_some(), "the group stays");
}

#[test]
fn text_in_photos_is_read_and_found() {
    use memories_reading::sample::{Colors, WORDS};
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    let (red, green, blue, gray) = ([220, 0, 0], [0, 220, 0], [0, 0, 220], [90, 90, 90]);
    write_people(&photos.join("0.png"), &[red, green]);
    write_people(&photos.join("1.png"), &[gray]);
    write_people(&photos.join("2.png"), &[gray, blue]);
    write_people(&photos.join("3.png"), &[gray, gray, red]);
    let data = dir.path().join("data");
    let there = Arc::new(AtomicBool::new(false));
    let start = || {
        let there = there.clone();
        let reader: memories_engine::OpenReader = Arc::new(move |_| match there.load(Relaxed) {
            true => Ok(Box::new(Colors)),
            false => Err("not there".into()),
        });
        let (sender, woken) = channel();
        let waker = Arc::new(move || {
            let _ = sender.send(());
        });
        Ui::with_engine(Engine::with_reader(data.clone(), reader, waker), woken)
    };
    let mut ui = start();
    ui.engine.add_folder(photos.clone());
    ui.until_imported(4);
    let mut new = ui.preferences.clone().unwrap();
    assert!(!new.texts, "only if the user wants it");
    std::thread::sleep(Duration::from_millis(200));
    ui.until("nothing", |_| true);
    assert_eq!(ui.scene.words.read, 0);
    assert!(!data.join("texts.db").exists());

    new.texts = true;
    ui.engine.set_preferences(new.clone());
    ui.until("the model", |ui| {
        let why = memories_engine::FaceModelNews::Failed("not there".into());
        ui.text_model.last() == Some(&why)
    });
    there.store(true, Relaxed);
    new.texts = false;
    ui.engine.set_preferences(new.clone());
    new.texts = true;
    ui.engine.set_preferences(new.clone());
    ui.until("everything", |ui| ui.scene.words.read == 4);
    assert_eq!(ui.scene.words.pages.len(), 3);

    let find = |ui: &mut Ui, text: &str, count: usize| {
        ui.engine.search(text);
        let text = text.to_owned();
        ui.until(&text.clone(), move |ui| {
            ui.scene.search == text && ui.scene.base.len() == count
        });
    };
    for (text, count) in [
        ("hotel", 2),
        ("text:hotel", 2),
        ("text:ラーメン", 1),
        ("says:\"grand hotel\" text:本日", 1),
        ("is:written", 3),
        ("-is:written", 1),
        ("note:hotel", 0),
        // A small mistake.
        ("text:invoise", 1),
        ("text:nothing", 0),
    ] {
        find(&mut ui, text, count);
    }
    find(&mut ui, "text:hotel", 2);
    let wide = (0..2).find(|i| ui.scene.photo_size(*i).0 == 600).unwrap();
    let at = ui.scene.written_at(ui.scene.photo_id(wide));
    assert_eq!(at.len(), 1, "only the line with the word");
    // The third of three squares.
    let [[left, top], [right, _], ..] = at[0];
    for (is, wanted) in [(left, 0.7), (right, 0.967), (top, 0.4)] {
        assert!((is - wanted).abs() < 0.01, "{at:?}");
    }
    let page = ui.scene.words.pages[&ui.scene.photo_id(wide)].clone();
    assert_eq!(page.text(), WORDS[0]);
    find(&mut ui, "", 4);

    // A file that changes is read again, and a new one as well.
    std::thread::sleep(Duration::from_millis(20));
    write_people(&photos.join("1.png"), &[blue]);
    write_people(&photos.join("4.png"), &[blue, gray]);
    ui.engine.rescan();
    ui.until("both", |ui| {
        ui.scene.words.read == 5 && ui.scene.words.pages.len() == 5
    });

    // It is there after a start, also if no more is read.
    new.texts = false;
    ui.engine.set_preferences(new);
    ui.until("off", |ui| ui.preferences.is_some());
    drop(ui);
    let mut ui = start();
    ui.until("what was read", |ui| ui.scene.words.read == 5);
    find(&mut ui, "text:invoice", 3);
    ui.engine.forget_texts();
    ui.until("nothing", |ui| ui.scene.words.read == 0);
    find(&mut ui, "text:invoice", 0);
    assert_eq!(ui.problems, Vec::<String>::new());
}

/// Sees only how much of a photo is red or blue.
struct Colored;

impl memories_engine::Looker for Colored {
    fn id(&self) -> &str {
        "colored"
    }

    fn picture(&self, _: usize, _: usize, rgb: &[u8]) -> Result<Vec<f32>, memories_looking::Error> {
        let pixels = rgb.as_chunks::<3>().0.iter();
        let part = |strong: usize, weak: usize| {
            let is = |p: &&[u8; 3]| p[strong] > 150 && p[weak] < 80;
            let count = pixels.clone().filter(is).count();
            count as f32 * 100.0 / (rgb.len() / 3) as f32
        };
        Ok(vec![part(0, 2), part(2, 0), 1.0])
    }

    fn words(&self, text: &str) -> Result<Vec<f32>, memories_looking::Error> {
        Ok(match text {
            "red" => vec![1.0, 0.0, 0.0],
            "blue" => vec![0.0, 1.0, 0.0],
            _ => vec![0.0, 0.0, 1.0],
        })
    }

    fn margin(&self) -> f32 {
        0.0
    }
}

#[test]
fn photos_are_found_by_what_they_show() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    let (red, blue, gray) = ([220, 0, 0], [0, 0, 220], [90, 90, 90]);
    write_people(&photos.join("0.png"), &[red]);
    write_people(&photos.join("1.png"), &[gray]);
    write_people(&photos.join("2.png"), &[blue, red]);
    let data = dir.path().join("data");
    let start = || {
        let looker: memories_engine::OpenLooker = Arc::new(|_, _| Ok(Box::new(Colored)));
        let (sender, woken) = channel();
        let waker = Arc::new(move || {
            let _ = sender.send(());
        });
        Ui::with_engine(Engine::with_looker(data.clone(), looker, waker), woken)
    };
    let mut ui = start();
    ui.engine.add_folder(photos.clone());
    ui.until_imported(3);
    let mut new = ui.preferences.clone().unwrap();
    assert!(!new.looks, "only if the user wants it");
    new.looks = true;
    ui.engine.set_preferences(new.clone());
    ui.until("no model yet", |ui| {
        ui.look_model.last() == Some(&memories_engine::FaceModelNews::Missing)
    });
    assert!(!data.join("sights.db").exists());
    // Its files only have to be there for a model of a test.
    for part in memories_engine::LOOK_MODELS[0].parts {
        let folder = data.join("models");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(part.file), "").unwrap();
    }
    new.looks = false;
    ui.engine.set_preferences(new.clone());
    new.looks = true;
    ui.engine.set_preferences(new.clone());
    ui.until("everything", |ui| ui.scene.words.looks.seen() == 3);

    let find = |ui: &mut Ui, text: &str, count: usize| {
        ui.engine.search(text);
        let text = text.to_owned();
        ui.until(&text.clone(), move |ui| {
            ui.scene.search == text && ui.scene.base.len() == count
        });
    };
    find(&mut ui, "shows:red", 2);
    find(&mut ui, "shows:blue", 1);
    find(&mut ui, "shows:red -shows:blue", 1);

    // It is there after a start, and can be thrown away.
    drop(ui);
    let mut ui = start();
    ui.until("what was seen", |ui| ui.scene.words.looks.seen() == 3);
    find(&mut ui, "shows:red", 2);
    ui.engine.forget_looks();
    ui.until("nothing", |ui| ui.scene.words.looks.seen() == 0);
    find(&mut ui, "shows:red", 0);
    assert_eq!(ui.problems, Vec::<String>::new());
}

/// Whatever happens in a job, the user hears of it, whoever waits gets an answer, and all
/// others go on.
#[test]
fn a_job_that_fails_is_told_and_ends_nothing_else() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    write_photo(&photos.join("1.jpg"), 1, 3);
    let reader: memories_engine::OpenReader = Arc::new(|_| panic!("on purpose"));
    let (sender, woken) = channel();
    let waker = Arc::new(move || {
        let _ = sender.send(());
    });
    let engine = Engine::with_reader(dir.path().join("data"), reader, waker);
    let mut ui = Ui::with_engine(engine, woken);
    ui.engine.add_folder(photos.clone());
    ui.until_imported(1);
    let mut new = ui.preferences.clone().unwrap();
    new.texts = true;
    ui.engine.set_preferences(new);
    ui.until("the answer", |ui| {
        let failed = |news: &_| matches!(news, memories_engine::FaceModelNews::Failed(_));
        ui.text_model.last().is_some_and(failed)
    });
    ui.until("the notice", |ui| !ui.problems.is_empty());
    assert_eq!(
        ui.problems,
        ["Memories had a failure. It could not load texts. Other tasks continue."]
    );
    write_photo(&photos.join("2.jpg"), 2, 3);
    ui.engine.rescan();
    ui.until_imported(2);
}

#[test]
fn photos_are_given_as_jpeg_without_touching_them() {
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    write_photo(&photos.join("1.jpg"), 1, 3);
    let mut image = memories_codec::image::Image::new(300, 200);
    image.rgb.fill(90);
    image.rgb[..300 * 100 * 3].fill(200);
    let png = memories_codec::encode::png(&image).unwrap();
    fs::write(photos.join("2.png"), png).unwrap();
    let before = listing(&photos);
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until_imported(2);
    let find = |ui: &Ui, kind| (0..2).find(|&i| ui.scene.kinds(i) == [kind]).unwrap();
    let [jpg, png] = ["JPG", "PNG"].map(|kind| ui.scene.photo_id(find(&ui, kind)));

    ui.engine.as_jpeg(memories_engine::MAIN_VIEW, vec![png]);
    ui.until("the copy", |ui| ui.files.len() == 1);
    let [(made, size)] = &ui.files[0][..] else {
        panic!("{:?}", ui.files);
    };
    let made = made.clone();
    assert!(made.file_name().unwrap() == "2.jpg" && !made.starts_with(dir.path()));
    let file = fs::read(&made).unwrap();
    assert_eq!(file.len() as u64, *size);
    let same = memories_codec::image::decode(&file).unwrap();
    assert_eq!((same.width, same.height), (300, 200));
    assert!(same.rgb[0].abs_diff(200) < 4 && same.rgb[300 * 199 * 3].abs_diff(90) < 4);

    // One that is a JPEG already stays what it is, unless it was changed.
    ui.engine
        .as_jpeg(memories_engine::MAIN_VIEW, vec![jpg, png]);
    ui.until("both", |ui| ui.files.len() == 2);
    let names: Vec<&PathBuf> = ui.files[1].iter().map(|(path, _)| path).collect();
    assert_eq!(names.len(), 2);
    assert_eq!(*names[0], photos.join("1.jpg"));
    assert!(names[1].is_file() && !made.exists(), "the last one is gone");
    assert_eq!(ui.problems, Vec::<String>::new());
    drop(ui);
    assert_eq!(listing(&photos), before, "the photos must not change");
}

#[test]
fn the_time_of_several_photos_is_moved_together_and_not_in_their_files() {
    use memories_engine::Telling;
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    for i in 0..3 {
        write_photo(&photos.join(format!("{i}.jpg")), i, 1 + i as u32);
    }
    let before = fs::read(photos.join("1.jpg")).unwrap();
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until_imported(3);
    let ids: Vec<PhotoId> = (0..3).map(|i| ui.scene.photo_id(i)).collect();
    let times = |ui: &Ui| {
        let photos = &ui.scene.snapshot.photos;
        let at = |id: &PhotoId| photos.taken[photos.position(*id).unwrap()];
        ids.iter().map(at).collect::<Vec<i64>>()
    };
    let old = times(&ui);
    let later: Vec<i64> = old.iter().map(|taken| taken + 3600).collect();
    ui.engine.tell(ids.clone(), Telling::Later(3600));
    ui.until("they are later", |ui| times(ui) == later);
    ui.engine.tell(ids.clone(), Telling::Later(-3600));
    ui.until("and back", |ui| times(ui) == old);
    assert_eq!(fs::read(photos.join("1.jpg")).unwrap(), before);
}

#[test]
fn a_date_is_written_into_a_jpeg_and_beside_nothing_that_is_there() {
    use memories_engine::Telling;
    let dir = tempfile::tempdir().unwrap();
    let photos = dir.path().join("photos");
    write_photo(&photos.join("a.jpg"), 1, 1);
    let mut ui = Ui::start(&dir.path().join("data"));
    ui.engine.add_folder(photos.clone());
    ui.until_imported(1);
    let photo = ui.scene.photo_id(0);
    let at = |ui: &Ui| ui.scene.snapshot.photos.taken[0];
    ui.engine
        .tell(vec![photo], Telling::Taken(Some(1_000_000_000)));
    ui.until("told", |ui| at(ui) == 1_000_000_000);
    let path = photos.join("a.jpg");
    let before = fs::read(&path).unwrap();
    ui.engine.write_times(vec![photo]);
    ui.until("it is written", |_| fs::read(&path).unwrap() != before);
    ui.until("read again", |ui| ui.progress.is_idle());
    let now = memories_ingest::read_metadata(&path).unwrap();
    assert_eq!(now.taken, Some(1_000_000_000));
    assert_eq!(fs::read(&path).unwrap().len(), before.len());
    ui.until("noted", |ui| ui.old_dates == [1, 0]);
    ui.engine.restore_times();
    ui.until("put back", |ui| {
        ui.old_dates == [0, 0] && fs::read(&path).unwrap() == before
    });
}

/// A phone that is not real: its files are in a folder of the test.
struct Pretend {
    photos: std::path::PathBuf,
    there: std::sync::atomic::AtomicBool,
}

impl memories_engine::Phones for Pretend {
    fn list(&self) -> Vec<memories_engine::Phone> {
        let there = self.there.load(std::sync::atomic::Ordering::SeqCst);
        let phone = memories_engine::Phone {
            id: "usb#1".into(),
            name: "A phone".into(),
        };
        there.then_some(phone).into_iter().collect()
    }

    fn files(
        &self,
        _: &str,
        _: &dyn Fn() -> bool,
    ) -> Result<Vec<memories_engine::PhoneItem>, String> {
        let entries = fs::read_dir(&self.photos).map_err(|error| error.to_string())?;
        let item = |entry: fs::DirEntry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            memories_engine::PhoneItem {
                object: name.clone(),
                path: format!("DCIM/100APPLE/{name}"),
                size: entry.metadata().unwrap().len(),
                modified: 1_700_000_000,
            }
        };
        Ok(entries.map(|entry| item(entry.unwrap())).collect())
    }

    fn fetch(
        &self,
        _: &str,
        items: &[memories_engine::PhoneItem],
        take: &mut dyn FnMut(&memories_engine::PhoneItem, &mut dyn std::io::Read) -> bool,
    ) -> Result<(), String> {
        for item in items {
            let mut file = fs::File::open(self.photos.join(&item.object)).unwrap();
            if !take(item, &mut file) {
                break;
            }
        }
        Ok(())
    }
}

#[test]
fn the_photos_of_a_phone_are_offered_and_copied_once() {
    use std::sync::atomic::Ordering::SeqCst;
    let dir = tempfile::tempdir().unwrap();
    let on_it = dir.path().join("on the phone");
    for i in 1..3 {
        write_photo(&on_it.join(format!("IMG_{i}.jpg")), i, 1);
    }
    let library = dir.path().join("library");
    let phone = Arc::new(Pretend {
        photos: on_it.clone(),
        there: true.into(),
    });
    let (sender, woken) = channel();
    let waker = Arc::new(move || {
        let _ = sender.send(());
    });
    let data = dir.path().join("data");
    let engine = Engine::with_phones(data.clone(), phone.clone(), waker);
    let mut ui = Ui::with_engine(engine, woken);
    ui.engine.watch_space(library.clone());
    ui.until("the question", |ui| ui.cameras.len() == 1);
    let (camera, count) = ui.cameras[0].clone();
    assert_eq!((camera.name.as_str(), count), ("A phone", 2));
    let before = listing(&on_it);
    ui.engine
        .bring(camera.folders.clone(), Bring::Camera, library.clone());
    ui.until_imported(2);
    ui.until("the news", |ui| ui.brought.len() == 1);
    assert_eq!(ui.brought[0].1.photos, 2);
    assert_eq!(listing(&on_it), before);
    // They are known as photos of this phone.
    let fields = &ui.scene.snapshot.fields;
    let phones = fields.values.iter().find(|value| value.name == "A phone");
    assert_eq!(phones.map(|value| value.photos.len()), Some(2));
    // Our own copies on the way are gone.
    let waiting = camera.folders[0].join("100APPLE");
    assert_eq!(fs::read_dir(waiting).unwrap().count(), 0);

    // It goes, and comes back without anything new: no question.
    phone.there.store(false, SeqCst);
    ui.until("it is gone", |ui| ui.cameras.is_empty());
    phone.there.store(true, SeqCst);
    let start = Instant::now();
    ui.until("a while", |_| start.elapsed() > Duration::from_secs(8));
    assert!(ui.cameras.is_empty(), "{:?}", ui.cameras);
}
