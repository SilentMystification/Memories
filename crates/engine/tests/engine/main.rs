#![allow(clippy::disallowed_methods)]
mod changing;
mod chaos;
mod copies;
mod drives;
mod full_disk;
mod grouping;
mod importing;
mod killed;
mod library;
mod lightroom;
mod pictures;
mod prune;
mod searching;
mod trouble;

use memories_codec::image::Image;
use memories_engine::{
    fields, Album, AlbumPhoto, Bring, Brought, Criterion, Engine, Event, GpuImport, Level,
    Lightroom, ListVolumes, PhotoId, Preferences, Progress, Scene, Source, ThumbSize, Trouble,
    View, Volume, Want, MAIN_VIEW,
};
use memories_engine::{restore_backup, Backup, Reason, Shortage};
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
    write_photo_of([300, 200], path, seed, day, gps);
}

/// For tests that need many files and do not look at them.
fn write_tiny_photo(path: &Path, seed: u64) {
    write_photo_of([30, 20], path, seed, 1, None);
}

fn write_photo_of(size: [u16; 2], path: &Path, seed: u64, day: u32, gps: Option<[f64; 2]>) {
    let file = jpeg(&JpegSpec {
        width: size[0],
        height: size[1],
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
        assert!(start.elapsed() < HANGS, "{error}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Nothing takes that long, however slow the computer is. Only to end a test that hangs.
const HANGS: Duration = Duration::from_secs(match option_env!("CI") {
    Some(_) => 300,
    None => 50,
});
/// With all work done, what a test waits for does not come any more.
const AT_REST: Duration = Duration::from_secs(20);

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
    /// Large tasks that wait now.
    paused: Vec<memories_engine::Pause>,
    warnings: Vec<String>,
    copied: Vec<memories_engine::Copied>,
    importer: Vec<String>,
    history: [Option<String>; 2],
    steps: Vec<String>,
    lightroom: Vec<Lightroom>,
    linked: Vec<(u32, std::path::PathBuf)>,
    backups: Vec<Backup>,
    shortage: Shortage,
    on_this_day: Vec<usize>,
    ways_back: Vec<Option<memories_engine::WayBack>>,
    /// The disk of the library was full, or has space again.
    no_room: Vec<bool>,
    careful: bool,
    left_out: Vec<PathBuf>,
    plain: Vec<Option<Box<memories_engine::Original>>>,
    cameras: Vec<(memories_engine::Camera, usize)>,
    /// The last answer to a look for devices.
    devices: Option<Vec<(memories_engine::Camera, usize)>>,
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
    ignored: Vec<(std::collections::BTreeMap<String, usize>, bool)>,
    side_files: Vec<memories_engine::SideFiles>,
    /// The last question whether everything is done, and the last answer.
    asked: u64,
    done: u64,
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
        Self::with_engine(
            Engine::undisturbed(data.to_owned(), gpus, None, waker),
            woken,
        )
    }

    fn with_engine(engine: Engine, woken: Receiver<()>) -> Self {
        Engine::hurry();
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
            devices: None,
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
            paused: Vec::new(),
            warnings: Vec::new(),
            copied: Vec::new(),
            importer: Vec::new(),
            history: Default::default(),
            steps: Vec::new(),
            lightroom: Vec::new(),
            linked: Vec::new(),
            shortage: Shortage::None,
            backups: Vec::new(),
            on_this_day: Vec::new(),
            ways_back: Vec::new(),
            no_room: Vec::new(),
            careful: false,
            left_out: Vec::new(),
            old_dates: [0; 2],
            ignored: Vec::new(),
            side_files: Vec::new(),
            asked: 0,
            done: 0,
        }
    }

    /// Until all work is done and this is so. What is so for a moment only, while work goes on,
    /// is not enough: how long that lasts differs between computers. See [`Ui::during`].
    fn until(&mut self, what: &str, condition: impl Fn(&Self) -> bool) {
        let mut rested: Option<Instant> = None;
        loop {
            self.asked += 1;
            self.engine.tell_when_done(self.asked);
            self.during(what, |t| t.done == t.asked);
            if condition(self) {
                return;
            }
            // Nothing is left to do, so only what comes by itself could change it.
            let since = rested.get_or_insert_with(Instant::now);
            assert!(
                since.elapsed() < AT_REST,
                "it is not so: {what}; {:?}",
                self.progress
            );
            let _ = self.woken.recv_timeout(Duration::from_millis(5));
        }
    }

    /// Until this is so, also in the middle of the work.
    fn during(&mut self, what: &str, condition: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        loop {
            while let Some(event) = self.engine.poll() {
                match event.without_photos() {
                    Event::About(..) | Event::PhotosOf(..) => {}
                    Event::Compared(compared) => self.compared.push(compared),
                    Event::World(_) | Event::Pins(..) => {}
                    Event::Lens(..) => {}
                    Event::Files(_, files) => self.files.push(files),
                    Event::OriginalSearched(found) => self.searched.push(found),
                    Event::Examples(found) => self.examples.push(found),
                    Event::MergesRefused(why) => self.problems.push(why),
                    Event::Update(_) => {}
                    Event::SideFiles(done) => self.side_files.push(done),
                    Event::Paused(all) => self.paused = all,
                    Event::SecondDisk(memories_engine::SecondDisk::Copied(done)) => {
                        self.copied.push(done)
                    }
                    Event::SideFilesKept(_)
                    | Event::SecondDisk(_)
                    | Event::BestShot(_)
                    | Event::Cleanup(_) => {}
                    Event::Ignored(all, new) => self.ignored.push((all, new)),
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
                    Event::Devices(found) => self.devices = Some(found),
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
                    Event::Readable(photos) => self.unreadable.retain(|own| !photos.contains(own)),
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
                    Event::Warning(message) => {
                        self.warnings.push(message.clone());
                        self.problems.push(message);
                    }
                    Event::Problem(message) | Event::Fatal(message) => self.problems.push(message),
                    Event::Done(number) => self.done = number,
                    Event::Stopped => panic!("the engine has ended"),
                    Event::LibraryDamaged(way) => self.ways_back.push(way),
                    Event::NoRoom(disk) => self.no_room.push(disk.is_some()),
                    Event::Careful(careful) => self.careful = careful,
                    Event::LeftOut(files) => self.left_out.extend(files),
                    Event::DecoderCrashed(file) => self.left_out.push(file),
                    Event::Critical(message) => self.critical.push(message),
                    Event::Damaged(count) => self.damaged.push(count),
                    // For the folder chooser of the UI.
                    Event::Folders(..) | Event::FileFound(..) => {}
                    Event::PhotoProblem(message, ..) => self.problems.push(message),
                    // See `prune.rs`.
                    Event::Review(_) | Event::Removed(_) | Event::KeptNotices(_) => {}
                    Event::BackupAdvice(_) | Event::KeptTyping(_) => {}
                }
            }
            if condition(self) {
                return;
            }
            let waited = start.elapsed() < HANGS;
            let known = (&self.problems, &self.critical, &self.ways_back);
            assert!(waited, "timed out: {what}; {:?}; {known:?}", self.progress);
            let _ = self.woken.recv_timeout(Duration::from_millis(50));
        }
    }

    /// Until all that was asked for is done, and cameras and drives were looked for again. What
    /// has not happened by then does not happen.
    fn settle(&mut self) {
        self.until("everything is done", |_| true);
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

fn write_png(path: &Path, image: &memories_codec::image::Image) {
    let file = fs::File::create(path).unwrap();
    let mut encoder = png::Encoder::new(file, image.width, image.height);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&image.rgb).unwrap();
    writer.finish().unwrap();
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

/// Photos that exist only as pixels.
#[derive(Default)]
struct FakeAlbum {
    allowed: AtomicBool,
    photos: Mutex<Vec<AlbumPhoto>>,
    /// Longest sides asked for as originals.
    originals: Mutex<Vec<u32>>,
    /// All that were asked for, in this order.
    asked: Mutex<Vec<String>>,
    /// Nothing is given while a test has this.
    held: Mutex<()>,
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
        self.asked.lock().unwrap().push(id.into());
        drop(self.held.lock());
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
        let ui = disks.restart();
        (disks, ui)
    }

    /// Another process with the same disks. The one before has to be gone.
    fn restart(&self) -> Ui {
        let connected = self.connected.clone();
        let volumes: ListVolumes = Arc::new(move || connected.lock().unwrap().clone());
        let (sender, woken) = channel();
        let waker = Arc::new(move || {
            let _ = sender.send(());
        });
        let data = self.dir.join("data");
        let engine = Engine::with_volumes(data, GpuImport::Off, None, volumes, waker);
        Ui::with_engine(engine, woken)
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

/// What a process would have left that has ended in the middle of its work.
fn leave_unfinished(data: &Path, text: &str) {
    fs::create_dir_all(data).unwrap();
    let head = "memories: unfinished work, version 1";
    fs::write(data.join("unfinished.txt"), format!("{head}\n{text}end\n")).unwrap();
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

/// A phone that is not real: its files are in a folder of the test.
struct Pretend {
    photos: std::path::PathBuf,
    there: std::sync::atomic::AtomicBool,
    locked: std::sync::atomic::AtomicBool,
    /// It is taken away after so many more files.
    lasts: std::sync::atomic::AtomicUsize,
}

impl Pretend {
    fn new(photos: &std::path::Path) -> Self {
        Self {
            photos: photos.into(),
            there: true.into(),
            locked: false.into(),
            lasts: usize::MAX.into(),
        }
    }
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

    fn shows_photos(&self, _: &str) -> bool {
        use std::sync::atomic::Ordering::SeqCst;
        self.there.load(SeqCst) && !self.locked.load(SeqCst)
    }

    fn files(
        &self,
        _: &str,
        _: &dyn Fn() -> bool,
    ) -> Result<Vec<memories_engine::PhoneItem>, String> {
        if self.locked.load(std::sync::atomic::Ordering::SeqCst) {
            return Ok(Vec::new());
        }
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
        use std::sync::atomic::Ordering::SeqCst;
        for item in items {
            if self.lasts.load(SeqCst) == 0 {
                self.there.store(false, SeqCst);
                return Err("it was taken away".into());
            }
            self.lasts.fetch_sub(1, SeqCst);
            let mut file = fs::File::open(self.photos.join(&item.object)).unwrap();
            if !take(item, &mut file) {
                break;
            }
        }
        Ok(())
    }
}
