//! Drives the whole interface without a window, as fingers, mouse and keys do.

#![allow(clippy::disallowed_methods)]

mod chaos;
mod choosing;
mod duplicates;
mod editor;
mod groups;
mod library;
mod look;
mod map;
mod menus;
mod merging;
mod originals;
mod people;
mod pictures;
mod search;
mod slideshow;
mod sorting;
mod timeline;
mod trips;
mod videos;

use groups::*;
use menus::*;
use people::*;
use sorting::*;
use timeline::*;

use memories_catalog::Catalog;
use memories_engine::{fields, Criterion, Engine, GpuImport, Original, Release, Track, Update};
use memories_gpu::{wgpu, Gpu};
use memories_lightroom::sample::Sample;
use memories_testkit::exif::Exif;
use memories_testkit::photo::{jpeg, mpo, JpegSpec, Views};
use memories_thumbdb::ThumbDb;
use memories_ui::Rect;
use memories_ui::{
    Absence, Action, Fonts, Input, Key, Layer, More, Next, Point, PointerKind, Shared, Viewer,
    LONGEST_REST,
};
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};
use PointerKind::{Mouse, Touch};

/// Identifiers from viewer.rs and panel.rs.
const SETTINGS: u64 = 900;
const CLOSE: u64 = 1;
const SETTINGS_TABS: u64 = 80;
const GROUP_BY_DEVICE: u64 = 10;
const THEME_PAPER: u64 = 24;
/// Three for each folder.
const FOLDERS: u64 = 1 << 21;
const SYSTEM_NOTICES: u64 = 26;
const SHOW_HIDDEN: u64 = 27;
/// The first card had the number after this one.
const NOTICES: u64 = 1 << 40;
const SILENCE: u64 = 1 << 32;

/// The levels of the log belong to the whole process. Whoever presses controls at random may move
/// them, so the one test that looks at them runs without those.
static LOG_LEVELS: std::sync::RwLock<()> = std::sync::RwLock::new(());

/// Whether the engine has had news since the last look.
#[derive(Default)]
struct News(Mutex<bool>, Condvar);

thread_local! {
    /// Of the engine of this test.
    static NEWS: Arc<News> = Arc::default();
}

/// What an engine calls when it has news. To be made on the thread of the test.
fn waker() -> Arc<dyn Fn() + Send + Sync> {
    let news = NEWS.with(Arc::clone);
    Arc::new(move || {
        *news.0.lock().unwrap() = true;
        news.1.notify_one();
    })
}

/// Until the engine has news. What does not tell, such as a video, is looked at again soon.
fn wait_for_news() {
    NEWS.with(|news| {
        let known = news.0.lock().unwrap();
        let soon = Duration::from_millis(2);
        let (mut known, _) = news.1.wait_timeout_while(known, soon, |new| !*new).unwrap();
        *known = false;
    });
}

/// Nothing takes that long, however slow or busy the computer is. Only to end a test that hangs,
/// and to say where.
const HANGS: Duration = Duration::from_secs(match option_env!("CI") {
    Some(_) => 600,
    None => 50,
});
/// With all work done, what a test waits for does not come any more. Only a video still goes on,
/// which plays by the clock: a slow computer sees few of its pictures, and needs longer.
const AT_REST: Duration = Duration::from_secs(match option_env!("CI") {
    Some(_) => 60,
    None => 10,
});

thread_local! {
    /// When the test of this thread began its latest library. With one thread for all tests, it
    /// is the same thread for all of them.
    static BEGAN: Cell<Instant> = Cell::new(Instant::now());
}

/// Everything that a test does draws frames, so this ends any test that never comes to an end.
fn has_time_left() {
    let long = BEGAN.get().elapsed() >= HANGS;
    assert!(
        !long,
        "this test has no end, or waits for what does not come"
    );
}

struct Test {
    photos: std::path::PathBuf,
    shared: Shared,
    viewer: Viewer,
    /// Opened from the menu.
    windows: Vec<Viewer>,
    gpu: Gpu,
    texture: wgpu::Texture,
    now: f64,
    /// Seconds between frames.
    step: f64,
    _dir: tempfile::TempDir,
}

/// For long stories, which are told once. That a mouse does the same is tested in `look.rs`, and
/// that a right click is a long press in `menus.rs`.
const BY_TOUCH: [PointerKind; 1] = [Touch];

const SIZE: [u32; 2] = [800, 600];
/// Drawing takes nearly all of the time. Unless a test looks at the pixels, all that is drawn
/// is checked, but no graphics card does it.
const UNSEEN: [u32; 2] = [8, 6];

/// Takes files in place of the recycle bin, and refuses those with "stuck" in their name.
struct Folder(std::path::PathBuf);

impl memories_engine::Bin for Folder {
    fn takes(&mut self, _: &std::path::Path, _: u64) -> Result<(), String> {
        Ok(())
    }

    fn put(&mut self, file: &std::path::Path) -> Result<(), memories_engine::Refusal> {
        let name = file.file_name().unwrap();
        if name.to_string_lossy().contains("stuck") {
            return Err(memories_engine::Refusal::Skip("it is in use".into()));
        }
        std::fs::rename(file, self.0.join(name)).unwrap();
        Ok(())
    }
}

/// The file of the library in its folder.
const CATALOG: &str = "catalog.db";

/// All files of a library with nine photos, and of these photos, as the first test made them.
fn finished_library() -> &'static [(PathBuf, Vec<u8>, SystemTime)] {
    static FILES: std::sync::OnceLock<Vec<(PathBuf, Vec<u8>, SystemTime)>> =
        std::sync::OnceLock::new();
    FILES.get_or_init(|| {
        let write = |photos: &Path| {
            for seed in 0..9 {
                let spec = JpegSpec {
                    width: 900,
                    height: 600,
                    seed,
                    ..Default::default()
                };
                let path = photos.join(format!("{seed}.jpg"));
                std::fs::write(&path, jpeg(&spec)).unwrap();
                // One after the other. Otherwise their order would be that in which the threads
                // are done with them.
                let taken = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000 + seed);
                let file = std::fs::File::options().write(true).open(path).unwrap();
                file.set_modified(taken).unwrap();
            }
        };
        let start =
            |dir: &Path| Engine::undisturbed(dir.join("data"), GpuImport::Off, None, waker());
        let test = Test::with_photos(UNSEEN, 9, write, start).expect("a pretended card");
        let Test {
            shared,
            viewer,
            _dir: dir,
            ..
        } = test;
        // Everything is on the disk once the engine is gone.
        drop((viewer, shared));
        let mut files = Vec::new();
        let mut folders = vec![dir.path().to_owned()];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                let modified = path.metadata().unwrap().modified().unwrap();
                let name = path.strip_prefix(dir.path()).unwrap().to_owned();
                files.push((name, std::fs::read(&path).unwrap(), modified));
            }
        }
        files
    })
}

/// Nine photos that are only in memory, as those of a phone are not files either.
struct NinePhotos([memories_codec::image::Image; 9]);

impl NinePhotos {
    /// When the first one was taken, and each other one a second later.
    const TAKEN: i64 = 1_600_000_000;

    fn shared() -> Arc<Self> {
        static ALL: LazyLock<Arc<NinePhotos>> = LazyLock::new(|| {
            Arc::new(NinePhotos(std::array::from_fn(|seed| {
                let spec = JpegSpec {
                    width: 900,
                    height: 600,
                    seed: seed as u64,
                    ..Default::default()
                };
                memories_codec::image::decode(&jpeg(&spec)).unwrap()
            })))
        });
        ALL.clone()
    }
}

impl memories_engine::Album for NinePhotos {
    fn root(&self) -> &Path {
        Path::new("photos")
    }

    fn list(&self) -> Option<Vec<memories_engine::AlbumPhoto>> {
        let photo = |i: usize| memories_engine::AlbumPhoto {
            id: format!("{i}.jpg"),
            modified: Self::TAKEN + i as i64,
            taken: None,
            location: None,
            width: 900,
            height: 600,
        };
        Some((0..9).map(photo).collect())
    }

    fn image(&self, id: &str, longest: u32, _: bool) -> Option<memories_codec::image::Image> {
        let number: usize = id.strip_suffix(".jpg")?.parse().ok()?;
        let image = self.0.get(number)?;
        Some(match longest {
            900.. => image.clone(),
            _ => image.shrunk(longest, longest * 2 / 3),
        })
    }
}

impl Test {
    /// For tests that do not look at the pixels. Nothing of it is a file: whoever needs files
    /// asks for [`Test::with_files`].
    fn new() -> Option<Self> {
        Self::in_memory(UNSEEN)
    }

    /// Every test begins with the same library, which was made once, and gets a copy of its own.
    fn in_memory(pixels: [u32; 2]) -> Option<Self> {
        static READY: LazyLock<(Arc<Catalog>, memories_thumbdb::Reader)> = LazyLock::new(|| {
            let catalog = Arc::new(Catalog::in_memory(None).unwrap());
            let thumbs = ThumbDb::in_memory(None);
            let ready = (catalog.clone(), thumbs.reader());
            let photos = NinePhotos::shared();
            let dir = tempfile::tempdir().unwrap();
            let data = dir.path().join("data");
            let engine = Engine::in_memory(data, (catalog, thumbs), photos.clone(), waker());
            engine.add_folder(memories_engine::Album::root(&*photos).to_owned());
            let gpu = Test::graphics(UNSEEN).expect("a pretended card");
            let mut test = Test::made(gpu, UNSEEN, dir, engine);
            test.until("import", |t| t.viewer.scene().base.len() == 9);
            // The library keeps its notices, and no test asked for this one.
            test.step = 0.2;
            test.until("notice", |t| t.titles() == ["9 photos added"]);
            test.shared.dismiss_notices();
            test.come_to_rest(9);
            ready
        });
        let library = Catalog::in_memory(Some(&READY.0)).unwrap();
        let library = (Arc::new(library), ThumbDb::in_memory(Some(&READY.1)));
        let gpu = Self::graphics(pixels)?;
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let engine = Engine::in_memory(data, library, NinePhotos::shared(), waker());
        let mut test = Self::made(gpu, pixels, dir, engine);
        test.until("the library", |t| t.viewer.scene().base.len() == 9);
        test.come_to_rest(9);
        Some(test)
    }

    fn with_files() -> Option<Self> {
        Self::drawing(UNSEEN)
    }

    /// The same for tests that call [`Test::pixels`].
    fn with_files_and_pixels() -> Option<Self> {
        Self::drawing(SIZE)
    }

    /// For tests that call [`Test::pixels`].
    fn with_pixels() -> Option<Self> {
        Self::in_memory(SIZE)
    }

    /// For tests that only call [`Test::picture`], for somebody who wants to see it.
    fn for_pictures() -> Option<Self> {
        match std::env::var_os("MEMORIES_PICTURES") {
            Some(_) => Self::in_memory(SIZE),
            None => Self::in_memory(UNSEEN),
        }
    }

    fn drawing(pixels: [u32; 2]) -> Option<Self> {
        Self::with(pixels, false)
    }

    /// With nine photos that were imported before. They are only imported once, by the first
    /// test, and every other one begins with a copy of that library.
    fn with(pixels: [u32; 2], binned: bool) -> Option<Self> {
        let gpu = Self::graphics(pixels)?;
        let dir = tempfile::tempdir().unwrap();
        for (path, bytes, modified) in finished_library() {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let mut file = std::fs::File::create(path).unwrap();
            std::io::Write::write_all(&mut file, bytes).unwrap();
            file.set_modified(*modified).unwrap();
        }
        let data = dir.path().join("data");
        let catalog = Catalog::open(&data.join(CATALOG)).unwrap();
        let folder = catalog.snapshot().folders[0].id;
        let moved = catalog.move_folder(folder, dir.path().join("photos"));
        moved.wait().unwrap();
        drop(catalog);
        let engine = if binned {
            // Never the one of this computer.
            let bin = dir.path().join("bin");
            std::fs::create_dir(&bin).unwrap();
            let bin: memories_engine::OpenBin = Arc::new(move || Ok(Box::new(Folder(bin.clone()))));
            Engine::with_bin(data, GpuImport::Off, bin, waker())
        } else {
            Engine::undisturbed(data, GpuImport::Off, None, waker())
        };
        let mut test = Self::made(gpu, pixels, dir, engine);
        test.until("the library", |t| t.viewer.scene().base.len() == 9);
        test.come_to_rest(9);
        Some(test)
    }

    fn graphics(pixels: [u32; 2]) -> Option<Gpu> {
        match pixels == SIZE || std::env::var_os("MEMORIES_PICTURES").is_some() {
            true => Gpu::for_test(),
            false => Gpu::pretend(),
        }
    }

    /// `write` makes so many photos in a folder.
    fn with_photos(
        pixels: [u32; 2],
        count: usize,
        write: impl Fn(&Path),
        start: impl Fn(&Path) -> Engine,
    ) -> Option<Self> {
        Self::with_shown(pixels, [count; 2], write, start)
    }

    /// The same if some of them are shown as one.
    fn with_shown(
        pixels: [u32; 2],
        [count, shown]: [usize; 2],
        write: impl Fn(&Path),
        start: impl Fn(&Path) -> Engine,
    ) -> Option<Self> {
        let gpu = Self::graphics(pixels)?;
        let dir = tempfile::tempdir().unwrap();
        let photos = dir.path().join("photos");
        std::fs::create_dir(&photos).unwrap();
        write(&photos);
        let engine = start(dir.path());
        engine.add_folder(photos);
        let mut test = Self::made(gpu, pixels, dir, engine);
        test.until("import", |t| {
            t.shared.progress().thumbs_done == count && t.viewer.scene().base.len() == shown
        });
        // The notice about the result comes, and is not needed.
        test.step = 0.2;
        if count > 0 {
            let title = format!("{count} photos added");
            test.until("notice", |t| t.titles() == [title.as_str()]);
        }
        test.shared.dismiss_notices();
        test.come_to_rest(shown);
        Some(test)
    }

    fn made(gpu: Gpu, pixels: [u32; 2], dir: tempfile::TempDir, engine: Engine) -> Self {
        // Looking for them takes as long as many a test.
        static FONTS: std::sync::OnceLock<Fonts> = std::sync::OnceLock::new();
        Engine::hurry();
        BEGAN.set(Instant::now());
        let photos = dir.path().join("photos");
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: pixels[0],
                height: pixels[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let size = SIZE.map(|side| side as f32);
        let mut shared = Shared::new(gpu.clone(), engine, texture.format());
        shared.set_fonts(FONTS.get_or_init(|| Fonts::load("")).clone());
        // Where photos go unless a test says else. Never into the folder of the sources.
        shared.set_usual_library(dir.path().join("library"));
        shared.any_space = true;
        let viewer = Viewer::new(&shared, size, 1.0);
        Self {
            photos,
            shared,
            viewer,
            windows: Vec::new(),
            gpu,
            texture,
            now: 0.0,
            // Slower than the real time. Otherwise a break of a busy computer looks like the
            // end of the import, and the notice comes with fewer photos.
            step: 1.0 / 1000.0,
            _dir: dir,
        }
    }

    /// Until the photos stay where they are and have pictures.
    fn come_to_rest(&mut self, shown: usize) {
        // New photos still move for some seconds, which pass here in few frames.
        self.step = 0.2;
        (0..50).for_each(|_| {
            self.frame();
        });
        self.step = 1.0 / 60.0;
        // The thumbnails come from the threads of the engine.
        self.until("thumbnails", |t| {
            t.shared.progress().is_idle()
                && (0..shown).all(|i| !matches!(t.viewer.layers(i)[..], [(Layer::Tiny, _)]))
        });
        self.rest();
    }

    /// Saves what is drawn, for somebody who wants to see it.
    fn picture(&mut self, name: &str) {
        if let Some(folder) = std::env::var_os("MEMORIES_PICTURES") {
            let file = Path::new(&folder).join(format!(
                "{name}-{}x{}.rgba",
                self.texture.width(),
                self.texture.height()
            ));
            std::fs::write(file, self.bytes()).unwrap();
        }
    }

    fn titles(&self) -> Vec<&str> {
        self.shared.notices().map(|n| n.title.as_str()).collect()
    }

    fn input(&mut self, input: Input) {
        self.viewer.input(&mut self.shared, input);
    }

    /// Whoever waits for something types nothing.
    fn stop_typing(&mut self) {
        if self.viewer.is_typing() {
            self.now += LONGEST_REST;
        }
    }

    fn frame(&mut self) -> bool {
        has_time_left();
        self.now += self.step;
        let view = self.texture.create_view(&Default::default());
        let mut all: Vec<&mut Viewer> = self.windows.iter_mut().collect();
        all.push(&mut self.viewer);
        self.shared.poll(self.now, &mut all);
        let mut busy = false;
        for viewer in all {
            busy |= viewer.frame(&mut self.shared, &view, self.now) == Next::Now;
        }
        let _ = self.gpu.device.poll(wgpu::PollType::wait_indefinitely());
        if let Some(missing) = self.shared.take_missing() {
            // On another thread in the program.
            self.shared.add_fonts(More::find(missing));
            busy = true;
        }
        busy
    }

    /// Until the engine has done all of its work and this is so. What is so for a moment only,
    /// while work goes on, is not enough: how long that lasts differs between computers. See
    /// [`Test::during`].
    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        self.stop_typing();
        let mut rested: Option<Instant> = None;
        loop {
            // This sends what the last input has led to.
            self.frame();
            self.shared.ask_when_done();
            self.during(what, |t| t.shared.is_done());
            self.frame();
            if done(self) {
                return;
            }
            // Nothing is left to do, so only what comes by itself could change it.
            let since = rested.get_or_insert_with(Instant::now);
            assert!(
                since.elapsed() < AT_REST,
                "it is not so: {what}, with {} photos, {:?}, {:?}, {:?}",
                self.viewer.scene().base.len(),
                self.shared.notices().collect::<Vec<_>>(),
                self.viewer.video(),
                self.shared.progress()
            );
            wait_for_news();
        }
    }

    /// Until this is so, also in the middle of the work.
    fn during(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        self.stop_typing();
        let start = Instant::now();
        while !done(self) {
            assert!(
                start.elapsed() < HANGS,
                "timed out: {what}, with {} photos, {:?}, {:?}, {:?}",
                self.viewer.scene().base.len(),
                self.shared.notices().collect::<Vec<_>>(),
                self.viewer.video(),
                self.shared.progress()
            );
            self.frame();
            wait_for_news();
        }
    }

    /// Until nothing moves, and the engine has answered and done all that this has led to.
    fn rest(&mut self) {
        loop {
            self.stand_still();
            self.shared.ask_when_done();
            let start = Instant::now();
            let mut moved = false;
            while !self.shared.is_done() {
                assert!(start.elapsed() < HANGS, "{:?}", self.shared.progress());
                moved |= self.frame();
                if !self.shared.is_done() {
                    wait_for_news();
                }
            }
            // The answers may have moved something.
            if !moved && !self.frame() {
                return;
            }
        }
    }

    /// Until nothing moves on the screen, whatever the engine still does.
    fn stand_still(&mut self) {
        self.stop_typing();
        let mut quiet = 0;
        let step = self.step;
        // What moves gets there in fewer frames. What waits for a time sees no other one.
        let (start, mut rested) = (Instant::now(), Instant::now());
        let mut frames = 0;
        // A video goes on in the real time, however many frames there are. Work of the engine
        // takes as long as it takes.
        while frames < 2000 || rested.elapsed() < AT_REST && start.elapsed() < HANGS {
            frames += 1;
            self.step = if quiet == 0 { step.max(0.05) } else { step };
            quiet = if self.frame() { 0 } else { quiet + 1 };
            if quiet == 10 {
                self.step = step;
                return;
            }
            // Without work in the engine, the time of the test is all that passes.
            if !self.shared.progress().is_idle() {
                rested = Instant::now();
                wait_for_news();
            }
        }
        self.picture("restless");
        let moving = self.viewer.frame(
            &mut self.shared,
            &self.texture.create_view(&Default::default()),
            self.now + 1.0,
        );
        eprintln!("still {moving:?}, targets {:?}", self.viewer.targets());
        panic!(
            "never came to rest: {:?}, {:?}, {:?}",
            self.titles(),
            self.shared.progress(),
            self.viewer.shown_name(),
        );
    }

    fn tap(&mut self, kind: PointerKind, at: Point) {
        self.input(Input::Down(kind, 7, at));
        self.frame();
        self.input(Input::Up(kind, 7, at));
        self.frame();
        // Long enough that the next tap is not a double tap.
        self.now += 0.5;
        self.rest();
    }

    fn double_tap(&mut self, kind: PointerKind, at: Point) {
        for _ in 0..2 {
            self.input(Input::Down(kind, 7, at));
            self.frame();
            self.input(Input::Up(kind, 7, at));
            self.frame();
        }
        self.now += 0.5;
        self.rest();
    }

    /// The notice on the screen, by the button that closes it. Its number depends on
    /// how many there were before, which differs between slow and fast machines.
    fn card(&self) -> u64 {
        let mut ids = (NOTICES..NOTICES + 20).rev();
        let found = ids.find(|id| self.viewer.target_rect(*id).is_some());
        found.unwrap_or_else(|| panic!("no notice is visible: {:?}", self.titles()))
    }

    fn forget(&mut self, folder: memories_engine::FolderId) {
        self.shared.forget_folder(folder);
    }

    fn center(&self, id: u64) -> Point {
        let rect = self.viewer.target_rect(id);
        rect.unwrap_or_else(|| panic!("control {id} is not there"))
            .center()
    }

    /// Opens the tab of the settings that has a control.
    fn turn_to(&mut self, id: u64) {
        for tab in SETTINGS_TABS..SETTINGS_TABS + 4 {
            if self.viewer.target_rect(id).is_some() {
                return;
            }
            if self.viewer.target_rect(tab).is_some() {
                let at = self.center(tab);
                self.tap(Mouse, at);
            }
        }
    }

    /// Scrolls the settings, as the user would, until all of a control is visible.
    fn reveal(&mut self, id: u64) {
        self.turn_to(id);
        for _ in 0..40 {
            let rect = self.viewer.target_rect(id);
            let Some(rect) = rect.filter(|rect| rect.h < 47.0) else {
                return;
            };
            let below = rect.y - SIZE[1] as f32 / 2.0;
            // Quickly while it is far away.
            let notches = if below.abs() > 600.0 { 2.0 } else { 0.5 };
            let notches = if below < 0.0 { notches } else { -notches };
            self.input(Input::Wheel([700.0, 300.0], notches));
            self.rest();
        }
        panic!("control {id} cannot be reached");
    }

    fn tap_control(&mut self, kind: PointerKind, id: u64) {
        self.reveal(id);
        let at = self.center(id);
        self.tap(kind, at);
    }

    /// With a menu open: "Edit metadata", and then one of its lines.
    fn edit_line(&mut self, kind: PointerKind, line: u64) {
        self.tap_control(kind, METADATA);
        self.tap_control(kind, line);
    }
}

/// From menu.rs and metadata.rs.
pub(crate) const METADATA: u64 = 1791;
pub(crate) const METADATA_CLOSE: u64 = 3300;
pub(crate) const TAKEN_LINE: u64 = 3301;
pub(crate) const LENS_LINE: u64 = 3304;
pub(crate) const STATUS_LINE: u64 = 3305;
pub(crate) const NOTE_LINE: u64 = 3306;
pub(crate) const KEYWORDS_LINE: u64 = 3307;
