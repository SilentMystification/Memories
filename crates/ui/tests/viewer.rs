//! Drives the whole interface without a window, as fingers, mouse and keys do.

use memories_engine::{
    fields, Criterion, Engine, GpuImport, GpuLoad, Level, Memory, Original, Stats, Transfer,
};
use memories_gpu::{wgpu, Gpu};
use memories_lightroom::sample::Sample;
use memories_testkit::exif::Exif;
use memories_testkit::photo::{jpeg, mpo, JpegSpec, Views};
use memories_ui::Rect;
use memories_ui::{
    Absence, Action, Fonts, Input, Key, Layer, More, Next, Point, PointerKind, Shared, StereoMode,
    Viewer,
};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use PointerKind::{Mouse, Touch};

/// Identifiers from viewer.rs and panel.rs.
const SETTINGS: u64 = 900;
const CLOSE: u64 = 1;
const SETTINGS_TABS: u64 = 80;
const GROUP_BY_DEVICE: u64 = 10;
const THEME_PAPER: u64 = 24;
/// Three for each folder.
const FOLDERS: u64 = 1 << 21;
const MOTION: u64 = 25;
const STILL: u64 = 34;
const BREATHING: u64 = 35;
const OWN: u64 = 36;
const SMOOTH: u64 = 42;
const SYSTEM_NOTICES: u64 = 26;
const SHOW_HIDDEN: u64 = 27;
const OVERLAY: u64 = 28;
const SPACING: u64 = 29;
const FONT: u64 = 32;
const FONTS: u64 = 1 << 20;
/// The first card had the number after this one.
const NOTICES: u64 = 1 << 40;
const SILENCE: u64 = 1 << 32;

struct Test {
    /// Half the distance of two fingers.
    apart: f32,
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

const SIZE: [u32; 2] = [800, 600];
/// Drawing in software takes nearly all of the time. Everything is still drawn, but
/// into few pixels, unless a test looks at them.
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

impl Test {
    /// For tests that do not look at the pixels.
    fn new() -> Option<Self> {
        Self::drawing(UNSEEN)
    }

    /// For tests that call [`Test::pixels`].
    fn with_pixels() -> Option<Self> {
        Self::drawing(SIZE)
    }

    fn drawing(pixels: [u32; 2]) -> Option<Self> {
        Self::with(pixels, false)
    }

    fn with(pixels: [u32; 2], binned: bool) -> Option<Self> {
        let write = |photos: &Path| {
            for seed in 0..9 {
                let file = jpeg(&JpegSpec {
                    width: 900,
                    height: 600,
                    seed,
                    ..Default::default()
                });
                std::fs::write(photos.join(format!("{seed}.jpg")), file).unwrap();
            }
        };
        Self::with_photos(pixels, 9, write, move |dir| {
            let data = dir.join("data");
            if !binned {
                return Engine::start(data, GpuImport::Off, Arc::new(|| {}));
            }
            // Never the one of this computer.
            let bin = dir.join("bin");
            std::fs::create_dir(&bin).unwrap();
            let bin: memories_engine::OpenBin = Arc::new(move || Ok(Box::new(Folder(bin.clone()))));
            Engine::with_bin(data, GpuImport::Off, bin, Arc::new(|| {}))
        })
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
        let gpu = Gpu::for_test()?;
        let dir = tempfile::tempdir().unwrap();
        let photos = dir.path().join("photos");
        std::fs::create_dir(&photos).unwrap();
        write(&photos);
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
        let engine = start(dir.path());
        engine.add_folder(photos.clone());
        let size = SIZE.map(|side| side as f32);
        let mut shared = Shared::new(gpu.clone(), engine, texture.format());
        shared.set_fonts(Fonts::load(""));
        shared.any_space = true;
        let viewer = Viewer::new(&shared, size, 1.0);
        let mut test = Self {
            apart: 0.0,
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
        };
        test.until("import", |t| {
            t.shared.progress().thumbs_done == count && t.viewer.scene().base.len() == shown
        });
        // The notice about the result comes, and is not needed.
        test.step = 0.2;
        let title = format!("{count} photos added");
        test.until("notice", |t| t.titles() == [title.as_str()]);
        test.shared.dismiss_notices();
        test.step = 1.0 / 60.0;
        // New photos still move for some seconds, which pass here in few frames.
        test.step = 0.2;
        (0..50).for_each(|_| {
            test.frame();
        });
        test.step = 1.0 / 60.0;
        // The thumbnails come from the threads of the engine.
        test.until("thumbnails", |t| {
            t.shared.progress().is_idle()
                && (0..shown).all(|i| !matches!(t.viewer.layers(i)[..], [(Layer::Tiny, _)]))
        });
        test.rest();
        Some(test)
    }

    /// Saves what is drawn, for somebody who wants to see it.
    fn picture(&mut self, name: &str) {
        if let Some(folder) = std::env::var_os("MEMORIES_PICTURES") {
            let file = Path::new(&folder).join(format!("{name}-{}x{}.rgba", SIZE[0], SIZE[1]));
            std::fs::write(file, self.bytes()).unwrap();
        }
    }

    fn titles(&self) -> Vec<&str> {
        self.shared.notices().map(|n| n.title.as_str()).collect()
    }

    fn input(&mut self, input: Input) {
        self.viewer.input(&mut self.shared, input);
    }

    fn frame(&mut self) -> bool {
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

    fn until(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        // Shorter while one works on a test.
        let most = std::env::var("MEMORIES_WAIT").ok();
        let most = most.and_then(|most| most.parse().ok()).unwrap_or(120);
        while !done(self) {
            let frame = Instant::now();
            assert!(
                start.elapsed() < Duration::from_secs(most),
                "timed out: {what}, with {} photos, {:?}, {:?}, {:?}",
                self.viewer.scene().base.len(),
                self.shared.notices().collect::<Vec<_>>(),
                self.viewer.video(),
                self.shared.progress()
            );
            self.frame();
            // Drawing in software takes all processors. Leave half of the time to
            // the engine, which this waits for.
            std::thread::sleep(frame.elapsed().max(Duration::from_millis(2)));
        }
    }

    /// Until nothing moves or loads any more.
    fn rest(&mut self) {
        let mut quiet = 0;
        for _ in 0..2000 {
            quiet = if self.frame() { 0 } else { quiet + 1 };
            if quiet == 10 {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        self.picture("restless");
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
}

#[test]
fn everything_works_with_fingers_and_with_a_mouse() {
    let Some(mut test) = Test::new() else { return };
    for kind in [Touch, Mouse] {
        // Settings open, change something and close.
        test.tap_control(kind, SEARCH);
        test.tap_control(kind, GROUP_BY_DEVICE);
        let grouped = |t: &Test| t.shared.preferences().criteria.contains(&Criterion::Device);
        assert!(grouped(&test));
        test.tap_control(kind, GROUP_BY_DEVICE);
        assert!(!grouped(&test));
        test.tap_control(kind, CLOSE_FINDER);
        assert!(test.viewer.target_rect(GROUP_BY_DEVICE).is_none());
        test.tap_control(kind, SETTINGS);
        test.tap_control(kind, THEME_PAPER);
        assert_eq!(test.shared.preferences().theme, "Paper");
        test.tap_control(kind, CLOSE);
        assert!(test.viewer.target_rect(CLOSE).is_none());

        // A tap selects a photo, two open it, and one more goes back.
        let at = test.viewer.photo_position(4);
        test.tap(kind, at);
        assert_eq!(test.viewer.selected(), Some(4), "{kind:?}");
        assert_eq!(test.viewer.focused(), None);
        test.double_tap(kind, at);
        assert_eq!(test.viewer.focused(), Some(4), "{kind:?}");
        let [x, y] = test.viewer.photo_position(4);
        assert!((x - 400.0).abs() < 1.0 && (y - 300.0).abs() < 1.0);
        test.tap(kind, [400.0, 300.0]);
        assert_eq!(test.viewer.focused(), None);
        assert_eq!(test.viewer.selected(), Some(4), "still selected");
        test.input(Input::Key(Key::Home));
        test.rest();
    }
}

#[test]
fn a_double_tap_shows_a_photo_as_large_as_its_thumbnail() {
    let Some(mut test) = Test::new() else { return };
    // The largest thumbnail has 512 pixels, which fit into this window.
    let longest = |t: &Test, i: usize| {
        let photo = t.viewer.scene().base[i];
        photo.width.max(photo.height) * t.viewer.view().zoom as f32
    };
    for kind in [Touch, Mouse] {
        // The first tap selects it at once and moves nothing.
        let home = test.viewer.view();
        let at = test.viewer.photo_position(4);
        test.input(Input::Down(kind, 7, at));
        test.input(Input::Up(kind, 7, at));
        for _ in 0..6 {
            test.frame();
        }
        assert_eq!(test.viewer.view(), home, "{kind:?}");
        assert_eq!(test.viewer.selected(), Some(4), "{kind:?}");
        test.input(Input::Down(kind, 7, at));
        test.input(Input::Up(kind, 7, at));
        assert_eq!(test.viewer.focused(), Some(4), "at once");
        test.now += 0.5;
        test.rest();
        assert_eq!(test.viewer.focused(), Some(4), "{kind:?}");
        assert!((longest(&test, 4) - 512.0).abs() < 1.0);
        let [x, y] = test.viewer.photo_position(4);
        assert!((x - 400.0).abs() < 1.0 && (y - 300.0).abs() < 1.0);
        // The next one shows it in the whole window, and it is loaded by then.
        let photo = test.viewer.scene().photo_id(4);
        test.until("the whole photo", |t| {
            t.shared.original_size(photo).is_some()
        });
        test.double_tap(kind, [400.0, 300.0]);
        assert_eq!(test.viewer.focused(), Some(4), "{kind:?}");
        // And from there back to that size.
        assert!(longest(&test, 4) > 600.0);
        test.double_tap(kind, [400.0, 300.0]);
        assert_eq!(test.viewer.focused(), Some(4), "{kind:?}");
        assert!((longest(&test, 4) - 512.0).abs() < 1.0);
        test.input(Input::Key(Key::Home));
        test.rest();
        test.input(Input::Key(Key::Escape));
        test.rest();
    }
}

#[test]
fn a_photo_answers_to_the_mouse() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let at = test.viewer.photo_position(4);
    let before = test.pixels();
    let widest = |t: &mut Test| {
        let still = t.viewer.photo_angle(4);
        let mut most = 0f64;
        for _ in 0..25 {
            t.frame();
            most = most.max((t.viewer.photo_angle(4) - still).abs());
        }
        most
    };
    test.input(Input::Move(Mouse, 7, at));
    assert!(widest(&mut test) > 0.004);
    assert_eq!(test.viewer.selected(), None, "only looked at");
    assert!(test.pixels() != before, "it has an outline");
    // Also for those who want everything to stay in its place.
    let mut new = test.shared.preferences().clone();
    new.still = true;
    test.shared.change_preferences(new);
    test.frame();
    test.input(Input::Down(Mouse, 7, at));
    test.input(Input::Up(Mouse, 7, at));
    // Not after coming to rest, because the shaking is over then.
    assert!(widest(&mut test) > 0.004);
    assert_eq!(test.viewer.selected(), Some(4));
}

/// Once when the mouse reaches it, and not again while it stays or moves on it.
#[test]
fn a_photo_shakes_once_under_the_mouse() {
    let Some(mut test) = Test::new() else { return };
    let mut new = test.shared.preferences().clone();
    new.still = true;
    test.shared.change_preferences(new);
    test.rest();
    let widest = |t: &mut Test, still: f64| {
        let mut most = 0f64;
        for _ in 0..90 {
            t.frame();
            most = most.max((t.viewer.photo_angle(4) - still).abs());
        }
        most
    };
    let still = test.viewer.photo_angle(4);
    let at = test.viewer.photo_position(4);
    test.input(Input::Move(Mouse, 7, at));
    assert!(widest(&mut test, still) > 0.004);
    test.rest();
    // What is left fades without an end, but can no longer be seen.
    assert!(widest(&mut test, still) < 1e-4, "it stays there");
    test.input(Input::Move(Mouse, 7, [at[0] + 3.0, at[1] + 2.0]));
    assert!(widest(&mut test, still) < 1e-4, "still the same photo");
    test.input(Input::Move(Mouse, 7, [2.0, 598.0]));
    test.rest();
    test.input(Input::Move(Mouse, 7, at));
    assert!(widest(&mut test, still) > 0.004, "it comes back");

    // Not when it is large, and not when a zoom brings it below the mouse.
    test.input(Input::Move(Mouse, 7, [2.0, 598.0]));
    test.rest();
    test.input(Input::Key(Key::Home));
    test.rest();
    let at = test.viewer.photo_position(4);
    test.double_tap(Touch, at);
    assert_eq!(test.viewer.focused(), Some(4));
    let still = test.viewer.photo_angle(4);
    test.input(Input::Move(Mouse, 7, [400.0, 300.0]));
    assert!(widest(&mut test, still) < 1e-4, "it is looked at");
}

#[test]
fn a_photo_fills_the_window_with_one_key() {
    let Some(mut test) = Test::new() else { return };
    let filled = |t: &Test, index: usize| {
        let [x, y] = t.viewer.photo_position(index);
        let base = &t.viewer.scene().base[index];
        let side = base.width * t.viewer.view().zoom as f32;
        assert!((x - 400.0).abs() < 2.0 && (y - 300.0).abs() < 2.0);
        side
    };
    // The one below the mouse, from far away.
    let at = test.viewer.photo_position(4);
    test.input(Input::Move(Mouse, 7, at));
    test.frame();
    test.input(Input::Key(Key::Fit));
    test.rest();
    let side = filled(&test, 4);
    // The same from closer.
    for _ in 0..4 {
        test.input(Input::Key(Key::Plus));
    }
    test.rest();
    let base = test.viewer.scene().base[4].width;
    assert!(base * test.viewer.view().zoom as f32 > 1.5 * side);
    test.input(Input::Key(Key::Fit));
    test.rest();
    assert!((filled(&test, 4) - side).abs() < 1.0);
}

/// Control can stay held down meanwhile.
#[test]
fn control_and_delete_take_one_word_of_the_search_at_a_time() {
    let Some(mut test) = Test::new() else { return };
    test.input(Input::Key(Key::Search));
    test.rest();
    test.input(Input::Text("camera:nobody text:ramen".into()));
    let control = |control| Input::Modifiers {
        shift: false,
        control,
    };
    test.input(control(true));
    for left in ["camera:nobody text:", "camera:nobody ", "camera:", ""] {
        test.input(Input::Key(Key::EraseWord));
        test.until(left, |t| t.viewer.scene().search.trim() == left.trim());
    }
    test.input(control(false));
}

/// All that goes on is in one place, which steps back for photos.
#[test]
fn what_goes_on_is_told_in_one_place() {
    use memories_engine::{Background, Quiet};
    /// From workers.rs in `ui`.
    const WORKERS: u64 = 1520;
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let quiet = |what, done, all| Quiet { what, done, all };
    let progress = memories_engine::Progress {
        background: vec![
            quiet(Background::Faces, 1204, 9876),
            quiet(Background::Texts, 5310, 9876),
        ],
        thumbs_left: 740,
        thumbs_done: 260,
        file: "IMG_1204.jpg".into(),
        ..Default::default()
    };
    let run = |t: &mut Test, seconds: f64| {
        for _ in 0..(seconds * 60.0) as usize {
            t.shared.pretend(progress.clone());
            t.frame();
        }
    };
    let opacity = |t: &Test| t.shared.workers().opacity();
    assert!(opacity(&test) == 0.0 && !test.there(WORKERS));
    run(&mut test, 4.0);
    assert_eq!(opacity(&test), 1.0);
    assert!(test.titles().is_empty(), "nothing is told twice");
    test.picture("workers-folded");
    for kind in [Mouse, Touch] {
        let folded = test.viewer.target_rect(WORKERS).unwrap();
        let at = folded.center();
        test.touch_and_go(kind, at);
        run(&mut test, 1.0);
        let place = test.shared.workers().rect().unwrap();
        assert!(place.h > 3.0 * folded.h && place.x < 20.0, "{place:?}");
        test.picture("workers");
        test.touch_and_go(kind, at);
        run(&mut test, 1.0);
        let place = test.shared.workers().rect().unwrap();
        assert!((place.h - folded.h).abs() < 1.0);
    }
    // As a photo fills the window it is faint, until the mouse is there. Closer it is gone.
    test.input(Input::Move(Mouse, 7, [790.0, 300.0]));
    let photo = test.viewer.photo_position(4);
    test.input(Input::Magnify(photo, 6.5));
    test.input(Input::Key(Key::Fit));
    run(&mut test, 1.5);
    let faint = opacity(&test);
    assert!(faint > 0.0 && faint < 0.3, "{faint}");
    let place = test.shared.workers().rect().unwrap();
    test.input(Input::Move(Mouse, 7, place.center()));
    run(&mut test, 1.0);
    assert_eq!(opacity(&test), 1.0);
    test.input(Input::Move(Mouse, 7, [790.0, 300.0]));
    test.input(Input::Magnify([400.0, 300.0], 2.0));
    run(&mut test, 1.0);
    assert_eq!(opacity(&test), 0.0);
    assert!(!test.there(WORKERS), "the photo gets all taps");
    let place = test.shared.workers().rect().unwrap();
    test.input(Input::Move(Mouse, 7, place.center()));
    run(&mut test, 1.0);
    assert_eq!(opacity(&test), 0.0, "the mouse does not bring it back");
    // And it goes with the work.
    test.input(Input::Key(Key::Home));
    test.shared.pretend(Default::default());
    // Not at once, because more often comes.
    (0..500).for_each(|_| {
        test.frame();
    });
    assert!(opacity(&test) == 0.0 && !test.there(WORKERS));
}

#[test]
fn badges_fade_with_the_zoom() {
    let Some(mut test) = Test::new() else { return };
    // From where none can be seen to where all can.
    test.input(Input::Wheel([400.0, 300.0], -20.0));
    test.rest();
    let mut seen = vec![test.viewer.badges()];
    let at = test.viewer.photo_position(4);
    for _ in 0..200 {
        test.input(Input::Magnify(at, 1.02));
        test.frame();
        seen.push(test.viewer.badges());
    }
    assert!(seen[0] == 0.0 && *seen.last().unwrap() == 1.0, "{seen:?}");
    let steps = seen.windows(2).map(|pair| pair[1] - pair[0]);
    let steps: Vec<f32> = steps.collect();
    assert!(
        steps.iter().all(|step| (0.0..0.15).contains(step)),
        "{steps:?}"
    );
    // On a screen with twice the pixels, a photo needs twice as many.
    test.input(Input::Key(Key::Home));
    test.rest();
    let zoom_at_half = |t: &mut Test| {
        let at = t.viewer.photo_position(4);
        while t.viewer.badges() < 0.5 {
            t.input(Input::Magnify(at, 1.01));
            t.frame();
        }
        t.viewer.view().zoom
    };
    let usual = zoom_at_half(&mut test);
    test.input(Input::Key(Key::Home));
    test.viewer.resize([1600.0, 1200.0], 2.0);
    test.rest();
    let fine = zoom_at_half(&mut test);
    assert!((fine / usual - 2.0).abs() < 0.05, "{usual} and {fine}");
}

/// The numbers fade in once the whole library is in the window, wherever the user was
/// before, and out again on the way to a photo.
#[test]
fn numbers_of_the_library_show_while_all_of_it_can_be_seen() {
    let Some(mut test) = Test::new() else { return };
    let numbers = test.viewer.scene().numbers;
    assert_eq!((numbers.photos, numbers.copies), (9, 0));
    assert!(numbers.size > 9 * 1000);
    assert_eq!(test.viewer.numbers_shown(), 1.0);

    // Into a corner, away from the middle.
    let corner = [600.0, 200.0];
    let mut seen = Vec::new();
    test.input(Input::Magnify(corner, 6.0));
    for _ in 0..60 {
        test.frame();
        seen.push(test.viewer.numbers_shown());
    }
    assert_eq!(seen.last(), Some(&0.0));
    assert!(seen.windows(2).all(|two| (two[0] - two[1]).abs() < 0.2));
    assert!(seen.iter().any(|shown| (0.2..0.8).contains(shown)));
    test.rest();
    let away = test.viewer.view();
    assert!(away.x.hypot(away.y) * away.zoom > 100.0);

    // And out again, with the mouse in that corner.
    for _ in 0..12 {
        test.input(Input::Wheel(corner, -1.0));
        test.rest();
    }
    let view = test.viewer.view();
    assert_eq!((view.x, view.y), (0.0, 0.0));
    assert_eq!(test.viewer.numbers_shown(), 1.0);
}

#[test]
fn a_double_tap_beside_the_photos_does_nothing() {
    let Some(mut test) = Test::new() else { return };
    // Spots in the group, where one tap would fly to it, and outside.
    let near = |t: &Test, at: Point| {
        (0..9).any(|i| {
            let [x, y] = t.viewer.photo_position(i);
            (x - at[0]).hypot(y - at[1]) < 0.6 * t.viewer.view().zoom as f32
        })
    };
    let all = (0..40).flat_map(|x| (0..30).map(move |y| [x as f32 * 20.0, y as f32 * 20.0]));
    let middle = |at: &Point| (at[0] - 400.0).hypot(at[1] - 300.0);
    let free: Vec<Point> = all.filter(|at| !near(&test, *at)).collect();
    let inside = free
        .iter()
        .copied()
        .min_by(|a, b| middle(a).total_cmp(&middle(b)));
    let home = test.viewer.view();
    for kind in [Touch, Mouse] {
        for at in [inside.unwrap(), [400.0, 590.0]] {
            test.double_tap(kind, at);
            assert_eq!(test.viewer.view(), home, "{kind:?} at {at:?}");
            assert_eq!(test.viewer.focused(), None);
        }
    }
}

#[test]
fn a_slider_sets_how_close_photos_are() {
    let Some(mut test) = Test::new() else { return };
    let spacing = |t: &Test| t.shared.preferences().spacing;
    let shown = |t: &mut Test, percent: u8| {
        assert_eq!(spacing(t), percent);
        t.until("the spacing", |t| t.viewer.scene().spacing == percent);
        t.rest();
        t.viewer.scene().layout.groups[0].radius
    };
    let usual = shown(&mut test, 100);
    for kind in [Touch, Mouse] {
        test.tap_control(kind, SETTINGS);
        let area = test.viewer.target_rect(SPACING).unwrap();
        let y = area.center()[1];
        let end = area.x + area.w - 2.0;
        // A tap at the end, then dragged back beyond the other end.
        test.tap(kind, [end, y]);
        assert!(shown(&mut test, 65) < 0.85 * usual, "{kind:?}");
        test.input(Input::Down(kind, 7, [end, y]));
        test.frame();
        for x in [end - 40.0, area.center()[0], area.x - 60.0] {
            test.input(Input::Move(kind, 7, [x, y + 4.0]));
            test.frame();
        }
        assert_eq!(spacing(&test), 120, "it follows the pointer");
        test.input(Input::Up(kind, 7, [area.x - 60.0, y + 4.0]));
        test.frame();
        assert!(shown(&mut test, 120) > usual);
        // Scrolling the settings from here changes nothing.
        test.input(Input::Down(kind, 7, area.center()));
        test.input(Input::Move(kind, 7, [area.center()[0] + 3.0, y - 40.0]));
        test.frame();
        test.input(Input::Up(kind, 7, [area.center()[0] + 3.0, y - 40.0]));
        test.frame();
        assert_eq!(spacing(&test), 120);
        // With keys.
        while test.viewer.focused_control() != Some(SPACING) {
            test.input(Input::Key(Key::Tab(false)));
            test.frame();
        }
        for _ in 0..2 {
            test.input(Input::Key(Key::Right));
            test.frame();
        }
        assert!((shown(&mut test, 100) - usual).abs() < 1e-3);
        test.tap_control(kind, CLOSE);
    }
}

#[test]
fn the_first_setup_can_be_opened_again() {
    let Some(mut test) = Test::new() else { return };
    let photos = test.viewer.scene().base.len();
    for (kind, by_key) in [(Touch, false), (Mouse, true)] {
        test.tap_control(kind, SETTINGS);
        test.input(Input::Wheel([700.0, 300.0], -60.0));
        test.rest();
        test.tap_control(kind, SETUP);
        test.read_promise(kind);
        // It covers everything, and shows what a new user sees.
        assert!(test.viewer.target_rect(CLOSE).is_none());
        assert!(test.viewer.target_rect(SETTINGS).is_none());
        test.tap_control(kind, WELCOME_FOLDER);
        test.tap_control(kind, WELCOME_IMPORT);
        let wanted = [Action::PickFolder(None), Action::PickImport];
        assert_eq!(test.viewer.take_actions(), wanted);
        if by_key {
            test.input(Input::Key(Key::Escape));
            test.rest();
        } else {
            test.tap_control(kind, WELCOME_DONE);
        }
        assert!(test.viewer.target_rect(WELCOME_DONE).is_none());
        assert!(test.viewer.target_rect(SETTINGS).is_some());
    }
    // Nothing was reset.
    assert_eq!(test.viewer.scene().base.len(), photos);
    assert_eq!(test.shared.folders().len(), 1);
}

/// Zooming in brings the photo under the mouse to the middle, but never away from under
/// the mouse, so that the next turn of the wheel is still on it. Also at its edge, and
/// after small movements of the hand.
#[test]
fn the_wheel_zooms_in_on_the_photo_under_the_mouse() {
    let Some(mut test) = Test::new() else { return };
    let far = |t: &Test, i: usize| {
        let [x, y] = t.viewer.photo_position(i);
        (x - 400.0).hypot(y - 300.0)
    };
    let photo = (0..9)
        .max_by(|a, b| far(&test, *a).total_cmp(&far(&test, *b)))
        .unwrap();
    let start = far(&test, photo);
    let [x, y] = test.viewer.photo_position(photo);
    let mut at = [0.0; 2];
    for edge in [0.0, 0.25] {
        test.input(Input::Key(Key::Home));
        test.rest();
        let [x, y] = if edge == 0.0 {
            [x, y]
        } else {
            test.viewer.photo_position(photo)
        };
        // On the side that is away from the middle, which it would leave first.
        let out = edge * test.viewer.view().zoom as f32 / start;
        at = [x + (x - 400.0) * out, y + (y - 300.0) * out];
        test.input(Input::Move(Mouse, 7, at));
        test.rest();
        for notch in 0..12 {
            // One that is under the mouse gets a line.
            assert_eq!(test.viewer.hovered(), Some(photo), "{edge} after {notch}");
            test.input(Input::Wheel(at, 1.0));
            test.rest();
        }
    }
    assert!(far(&test, photo) < 0.2 * start, "{start}");
    // Once it fills the window, the mouse tells which part to see.
    for _ in 0..12 {
        test.input(Input::Wheel(at, 1.0));
        test.rest();
    }
    let part = [500.0, 380.0];
    let place = |t: &Test| {
        let [x, y] = t.viewer.photo_position(photo);
        let zoom = t.viewer.view().zoom as f32;
        [(part[0] - x) / zoom, (part[1] - y) / zoom]
    };
    let before = place(&test);
    test.input(Input::Wheel(part, 2.0));
    test.rest();
    let after = place(&test);
    assert!((after[0] - before[0]).hypot(after[1] - before[1]) < 0.01);
}

/// The hand moves a little, so that the mouse is just beside the photo. Changes of the
/// library, as during an import, must not make the wheel forget which one it was.
#[test]
fn the_wheel_keeps_its_photo_when_the_library_changes() {
    let Some(mut test) = Test::new() else { return };
    let from_middle = |t: &Test, i: usize| {
        let [x, y] = t.viewer.photo_position(i);
        ([x, y], (x - 400.0).hypot(y - 300.0))
    };
    let photo = (0..9)
        .max_by(|a, b| {
            let far = |i: usize| from_middle(&test, i).1;
            far(*a).total_cmp(&far(*b))
        })
        .unwrap();
    test.tap(Mouse, test.viewer.photo_position(photo));
    assert_eq!(test.viewer.selected(), Some(photo));
    let ([x, y], far) = from_middle(&test, photo);
    // So many pixels farther out than the photo.
    let beyond = |by: f32| [x + (x - 400.0) / far * by, y + (y - 300.0) / far * by];
    let edge = 0.27 * test.viewer.view().zoom as f32;
    test.input(Input::Key(Key::Digit(3)));
    test.input(Input::Wheel(beyond(edge), 1.0));
    test.until("stars", |t| !t.viewer.scene().marks.is_empty());
    test.rest();
    // Less than what counts as another place.
    let at = beyond(edge + 23.0);
    test.input(Input::Move(Mouse, 7, at));
    test.rest();
    assert_ne!(test.viewer.hovered(), Some(photo), "beside it");
    for _ in 0..8 {
        test.input(Input::Wheel(at, 1.0));
        test.rest();
        assert_eq!(test.viewer.hovered(), Some(photo));
    }
}

#[test]
fn the_user_mixes_a_background() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    test.tap_control(Touch, SETTINGS);
    let brightness = OWN + 5;
    assert!(test.viewer.target_rect(brightness).is_none());
    test.tap_control(Touch, OWN);
    let first = test.shared.preferences().theme.clone();
    assert!(first.starts_with("own "), "{first}");
    let before = test.pixels();
    for (kind, which) in [(Touch, OWN + 1), (Mouse, OWN + 2)] {
        test.tap_control(kind, which);
        let old = test.shared.preferences().theme.clone();
        test.reveal(brightness);
        let rect = test.viewer.target_rect(brightness).unwrap();
        test.tap(kind, [rect.x + rect.w * 0.8, rect.y + rect.h / 2.0]);
        assert_ne!(test.shared.preferences().theme, old);
    }
    let corner = |pixels: &[u32]| {
        pixels[5].to_le_bytes()[..3]
            .iter()
            .map(|v| *v as u32)
            .sum::<u32>()
    };
    let after = test.pixels();
    assert!(
        corner(&after) > corner(&before) + 60,
        "the edge is brighter"
    );
}

#[test]
fn the_user_chooses_a_font() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    test.tap_control(Touch, SETTINGS);
    test.input(Input::Wheel([700.0, 300.0], -10.0));
    test.rest();
    assert!(test.viewer.target_rect(FONTS).is_none());
    test.tap_control(Touch, FONT);
    // The first one is the usual font, which is used already.
    assert_eq!(test.shared.take_font_request(), None);
    let before = test.pixels();
    test.tap_control(Mouse, FONTS + 1);
    let name = test.shared.preferences().font.clone();
    assert!(!name.is_empty());
    // One that comes too late is not used.
    assert_eq!(test.shared.take_font_request(), Some(name.clone()));
    assert_eq!(test.shared.take_font_request(), None);
    test.shared.set_fonts(Fonts::load(""));
    test.shared.set_fonts(Fonts::load(&name));
    assert!(test.pixels() != before);
    test.tap_control(Mouse, FONTS);
    assert_eq!(test.shared.take_font_request(), Some(String::new()));
    // A font that is not installed any more.
    test.shared.set_fonts(Fonts::load("No such font"));
    assert!(!Fonts::load("No such font").is_empty());
}

#[test]
fn an_open_photo_stays_in_place_when_the_spacing_changes() {
    let Some(mut test) = Test::new() else { return };
    let at = test.viewer.photo_position(4);
    test.double_tap(Mouse, at);
    let before = (test.viewer.photo_position(4), test.viewer.view().zoom);
    let photo = test.viewer.scene().photo_id(4);
    let mut new = test.shared.preferences().clone();
    new.spacing = 65;
    test.shared.change_preferences(new);
    test.until("the spacing", |t| t.viewer.scene().spacing == 65);
    test.rest();
    let open = test.viewer.focused().unwrap();
    assert_eq!(test.viewer.scene().photo_id(open), photo);
    let [x, y] = test.viewer.photo_position(open);
    assert!((x - before.0[0]).hypot(y - before.0[1]) < 1.0);
    assert_eq!(test.viewer.view().zoom, before.1);
}

#[test]
fn keys_act_on_a_selected_photo_at_any_zoom() {
    let Some(mut test) = Test::new() else { return };
    let photo = test.viewer.scene().photo_id(2);
    let stars = move |t: &Test| t.viewer.scene().marks.get(&photo).map(|mark| mark.stars);
    let at = test.viewer.photo_position(2);
    test.tap(Mouse, at);
    // Zooming out by far keeps it.
    for (key, times, rating) in [(Key::Minus, 0, 5), (Key::Minus, 3, 2), (Key::Plus, 4, 4)] {
        for _ in 0..times {
            test.input(Input::Key(key));
            test.rest();
        }
        let view = test.viewer.view();
        test.input(Input::Key(Key::Digit(rating)));
        test.until("the rating", |t| stars(t) == Some(rating));
        assert_eq!(test.viewer.view(), view, "nothing moves");
        assert_eq!(test.viewer.selected(), Some(2));
        assert_eq!(test.viewer.focused(), None);
    }
    // Enter opens it, and zooming far out leaves it selected.
    test.input(Input::Key(Key::Enter));
    test.rest();
    assert_eq!(test.viewer.focused(), Some(2));
    for _ in 0..4 {
        test.input(Input::Key(Key::Minus));
        test.rest();
    }
    assert_eq!(test.viewer.focused(), None);
    assert_eq!(test.viewer.selected(), Some(2));
    // Escape and a tap beside the photos let go of it.
    test.input(Input::Key(Key::Escape));
    assert_eq!(test.viewer.selected(), None);
    test.input(Input::Key(Key::Home));
    test.rest();
    let at = test.viewer.photo_position(2);
    test.tap(Touch, at);
    assert_eq!(test.viewer.selected(), Some(2));
    test.tap(Touch, [400.0, 590.0]);
    assert_eq!(test.viewer.selected(), None);
}

#[test]
fn fingers_pinch_and_drag() {
    let Some(mut test) = Test::new() else { return };
    // While everything can be seen, there is nowhere to drag it to.
    test.input(Input::Magnify([400.0, 300.0], 3.0));
    test.rest();
    let before = test.viewer.view();
    test.input(Input::Down(Touch, 1, [300.0, 300.0]));
    test.input(Input::Down(Touch, 2, [500.0, 300.0]));
    test.input(Input::Move(Touch, 1, [200.0, 300.0]));
    test.input(Input::Move(Touch, 2, [600.0, 300.0]));
    let zoomed = test.viewer.view();
    assert!((zoomed.zoom / before.zoom - 2.0).abs() < 0.01);
    assert!(
        (zoomed.x - before.x).abs() * zoomed.zoom < 1.0,
        "center stays"
    );
    test.input(Input::Up(Touch, 1, [200.0, 300.0]));
    test.input(Input::Up(Touch, 2, [600.0, 300.0]));

    let before = test.viewer.view();
    test.input(Input::Down(Touch, 3, [400.0, 300.0]));
    test.input(Input::Move(Touch, 3, [430.0, 300.0]));
    let moved = test.viewer.view();
    assert!(((before.x - moved.x) * moved.zoom - 30.0).abs() < 0.01);
    test.input(Input::Cancel);
}

#[test]
fn sliding_over_a_control_does_not_press_it() {
    let Some(mut test) = Test::new() else { return };
    test.tap_control(Touch, SETTINGS);
    let before = test.shared.preferences().clone();
    let view = test.viewer.view();
    let [x, y] = test.center(THEME_PAPER);
    let scroll_from = test.center(THEME_PAPER)[1];
    test.input(Input::Down(Touch, 1, [x, y]));
    test.input(Input::Move(Touch, 1, [x, y - 60.0]));
    test.frame();
    test.input(Input::Move(Touch, 1, [x, y]));
    test.input(Input::Up(Touch, 1, [x, y]));
    test.rest();
    assert_eq!(*test.shared.preferences(), before);
    assert_eq!(test.viewer.view(), view, "the canvas behind stays put");
    // The panel is taller than this window, so it scrolls.
    test.input(Input::Wheel([x, y], -3.0));
    test.frame();
    assert!(test.center(THEME_PAPER)[1] < scroll_from);
}

#[test]
fn everything_works_with_keys() {
    let Some(mut test) = Test::new() else { return };
    test.input(Input::Key(Key::Enter));
    test.rest();
    let first = test.viewer.focused().expect("Enter opens a photo");
    let (key, next) = if first < 8 {
        (Key::Right, first + 1)
    } else {
        (Key::Left, first - 1)
    };
    test.input(Input::Key(key));
    test.rest();
    assert_eq!(test.viewer.focused(), Some(next));
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert_eq!(test.viewer.focused(), None);

    // Tab reaches the settings button, and Enter presses it.
    test.tab_to(SETTINGS);
    test.input(Input::Key(Key::Enter));
    test.rest();
    assert!(test.viewer.target_rect(CLOSE).is_some());
}

#[test]
fn the_cloud_always_drifts_unless_it_is_turned_off() {
    let Some(mut test) = Test::new() else { return };
    let position = |t: &Test| t.viewer.photo_position(8);
    let run = |t: &mut Test, seconds: f64| {
        for _ in 0..(seconds * 60.0) as usize {
            t.frame();
        }
    };
    let distance = |a: Point, b: Point| (a[0] - b[0]).hypot(a[1] - b[1]);
    // Nine photos fill this window, so look at them from further away.
    test.input(Input::Wheel([400.0, 300.0], -20.0));
    run(&mut test, 2.0);
    let start = position(&test);
    run(&mut test, 6.0);
    assert!(distance(start, position(&test)) > 2.0, "nothing drifts");

    // Whatever the user does, it goes on.
    for control in [
        Input::Move(Mouse, 7, [100.0, 500.0]),
        Input::Key(Key::Settings),
        Input::Secondary(position(&test)),
    ] {
        test.input(control.clone());
        run(&mut test, 1.0);
        let before = position(&test);
        run(&mut test, 2.0);
        assert_ne!(position(&test), before, "{control:?}");
        test.input(Input::Key(Key::Escape));
        run(&mut test, 1.0);
    }
    // Only a finger or button that is held down stops it.
    test.input(Input::Down(Touch, 7, [100.0, 500.0]));
    run(&mut test, 0.3);
    let held = position(&test);
    run(&mut test, 0.3);
    assert_eq!(position(&test), held);
    test.input(Input::Cancel);

    // And it can be turned off.
    test.input(Input::Key(Key::Settings));
    run(&mut test, 0.5);
    test.tap_control(Touch, STILL);
    let now = test.shared.preferences();
    assert!(now.still && !now.moves() && !now.breathes());
    assert!(now.motion && now.breathing, "remembered for later");
    // The others cannot be used meanwhile.
    for id in [MOTION, BREATHING] {
        assert!(test.viewer.target_rect(id).is_none());
    }
    test.input(Input::Key(Key::Settings));
    run(&mut test, 3.0);
    let held = position(&test);
    run(&mut test, 5.0);
    assert_eq!(position(&test), held);
}

/// The switches under "Animation", each for itself.
#[test]
fn every_animation_can_be_turned_off() {
    let Some(mut test) = Test::new() else { return };
    test.input(Input::Wheel([400.0, 300.0], -20.0));
    test.input(Input::Key(Key::Settings));
    let run = |t: &mut Test| {
        let sizes = |t: &Test| (0..9).map(|i| t.viewer.photo_swell(i)).collect::<Vec<_>>();
        let places = |t: &Test| (0..9).map(|i| t.viewer.photo_angle(i)).collect::<Vec<_>>();
        // Breathing takes some seconds to end.
        (0..240).for_each(|_| {
            t.frame();
        });
        let before = (places(t), sizes(t));
        (0..60).for_each(|_| {
            t.frame();
        });
        [places(t) != before.0, sizes(t) != before.1]
    };
    assert_eq!(run(&mut test), [true, true]);
    test.tap_control(Touch, MOTION);
    assert!(!test.shared.preferences().moves() && test.shared.preferences().breathes());
    assert_eq!(run(&mut test), [false, true]);
    test.tap_control(Mouse, BREATHING);
    assert!(!test.shared.preferences().breathes());
    assert_eq!(run(&mut test), [false, false]);
    test.tap_control(Touch, MOTION);
    assert_eq!(run(&mut test), [true, false]);

    let smooth = test.shared.preferences().smooth;
    test.tap_control(Mouse, SMOOTH);
    assert_eq!(test.shared.preferences().smooth, !smooth);
    test.tap_control(Touch, SMOOTH);
    assert_eq!(test.shared.preferences().smooth, smooth);
}

/// The graphics card works out where the smallest photos are, and the processor the
/// others. Both have to agree, also with what a click hits.
#[test]
fn photos_are_drawn_where_they_are_said_to_be() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let line = (SIZE[0] * 4).next_multiple_of(256) as usize / 4;
    // As large as thumbnails, and so small that only the base layer has them.
    let mut tilts = Vec::new();
    for (px, pause, shrink) in [(60.0, 7.0, 1.0), (10.5, 3.0, 4.0)] {
        // A small window has small photos. Its picture is stretched here.
        let size = SIZE.map(|side| side as f32 / shrink);
        test.viewer.resize(size, 1.0);
        test.input(Input::Key(Key::Home));
        test.rest();
        let notches = (px / 0.83 / test.viewer.view().zoom).ln() / 1.25f64.ln();
        test.input(Input::Wheel(size.map(|side| side / 2.0), notches as f32));
        for _ in 0..(pause * 60.0) as u32 {
            test.frame();
        }
        let pixels = test.pixels();
        let zoom = test.viewer.view().zoom as f32;
        assert!((zoom * 0.83 - px as f32).abs() < 1.0, "{zoom}");
        // The background is dark, and the photos are bright inside their lines.
        let bright = |[x, y]: Point| {
            let [x, y] = [x, y].map(|v| (v * shrink) as usize);
            let [r, g, b, _] = pixels[y * line + x].to_le_bytes();
            r.max(g).max(b) > 100
        };
        for i in 0..9 {
            let [x, y] = test.viewer.photo_position(i);
            // The buttons are above it.
            if y < 80.0 {
                continue;
            }
            let photo = test.viewer.scene().base[i];
            let angle = test.viewer.photo_angle(i) as f32;
            tilts.push(angle.abs());
            let (sin, cos) = angle.sin_cos();
            let at = |dx: f32, dy: f32| [x + dx * cos - dy * sin, y + dx * sin + dy * cos];
            let size = zoom * test.viewer.photo_swell(i) as f32;
            let half = [photo.width, photo.height].map(|side| side * size / 2.0);
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                let corner = |more: f32| at(sx * (half[0] + more), sy * (half[1] + more));
                let place = format!("photo {i} at {px} pixels, {:?}", corner(0.0));
                // A photo can be dark in one spot.
                let inside = [-0.8, -1.8, -2.8].iter().any(|by| bright(corner(*by)));
                assert!(inside, "nothing inside the corner of {place}");
                assert!(
                    !bright(corner(1.8)),
                    "something outside the corner of {place}"
                );
            }
        }
    }
    assert!(tilts.iter().any(|tilt| *tilt > 0.08), "{tilts:?}");
}

/// The photos of a very large library do not fit into one buffer of the GPU.
#[test]
fn several_buffers_look_like_one() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    test.tap_control(Mouse, SETTINGS);
    test.tap_control(Mouse, STILL);
    test.tap_control(Mouse, CLOSE);
    for photo in [1, 5, 6] {
        test.input(Input::Key(Key::Escape));
        let at = test.viewer.photo_position(photo);
        test.tap(Mouse, at);
        test.input(Input::Key(Key::Digit(5)));
        test.until("stars", |t| {
            let marks = &t.viewer.scene().marks;
            marks.contains_key(&t.viewer.scene().photo_id(photo))
        });
    }
    test.input(Input::Key(Key::Escape));
    test.input(Input::Key(Key::Home));
    test.quiet();
    // Breathing takes some seconds to end.
    for _ in 0..400 {
        test.frame();
    }
    // Small enough that they come from the base layer.
    test.input(Input::Wheel([400.0, 300.0], -4.0));
    test.rest();
    assert!(test.viewer.view().zoom * 0.83 < 64.0);
    test.viewer.set_piece(&test.shared, 1 << 20);
    test.frame();
    let one = test.pixels();
    for piece in [1, 2, 4, 5, 9] {
        test.viewer.set_piece(&test.shared, piece);
        test.frame();
        assert!(test.pixels() == one, "{piece} in each");
    }

    // A new scene comes in parts, too, and is only shown when it is there.
    test.viewer.set_piece(&test.shared, 2);
    let stars = |t: &Test| t.viewer.scene().marks.len();
    for (key, count) in [(Key::Undo, 2), (Key::Redo, 3)] {
        test.input(Input::Key(key));
        test.until("another scene", |t| stars(t) == count);
        test.quiet();
        test.rest();
        assert_eq!(test.pixels() == one, count == 3);
    }
}

#[test]
fn colors_and_stars_show_from_a_distance_and_not_up_close() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    test.input(Input::Key(Key::Settings));
    test.rest();
    test.tap_control(Mouse, MOTION);
    test.input(Input::Key(Key::Settings));
    test.rest();
    let place = |t: &Test, i: usize| t.viewer.photo_position(i);
    // Those in the middle, away from all controls.
    let mut order: Vec<usize> = (0..9).collect();
    let from_center = |i: &usize| {
        let [x, y] = place(&test, *i);
        ((x - 400.0).hypot(y - 300.0) * 100.0) as u32
    };
    order.sort_by_key(from_center);
    let [five, one, red] = [order[0], order[1], order[2]];
    let line = (SIZE[0] * 4).next_multiple_of(256) as usize / 4;
    // A point beside the middle of an edge, `by` pixels out of the photo.
    let beside = |t: &Test, pixels: &[u32], i: usize, by: f32| {
        let [x, y] = t.viewer.photo_position(i);
        let photo = t.viewer.scene().base[i];
        let (sin, cos) = (t.viewer.photo_angle(i) as f32).sin_cos();
        let up = photo.height * t.viewer.view().zoom as f32 / 2.0 + by;
        // Not at the very middle, where a button is above an open photo.
        let along = if t.viewer.focused().is_some() {
            60.0
        } else {
            0.0
        };
        let at = [x + up * sin + along * cos, y - up * cos + along * sin];
        let [r, g, b, _] = pixels[at[1] as usize * line + at[0] as usize].to_le_bytes();
        [r, g, b].map(i32::from)
    };
    let before = test.pixels();
    let id = |i: usize| test.viewer.scene().photo_id(i);
    let marks = [
        (id(five), Key::Digit(5)),
        (id(one), Key::Digit(1)),
        (id(red), Key::Digit(6)),
    ];
    for (photo, key) in marks {
        let scene = test.viewer.scene();
        let index = (0..9).find(|&i| scene.photo_id(i) == photo).unwrap();
        let at = test.viewer.photo_position(index);
        test.tap(Mouse, at);
        assert_eq!(test.viewer.selected(), Some(index));
        test.input(Input::Key(key));
        test.until("the mark", |t| t.viewer.scene().marks.contains_key(&photo));
        test.input(Input::Key(Key::Home));
        // Away from all photos: the one under the mouse has a line of its own.
        test.input(Input::Move(Mouse, 7, [2.0, 598.0]));
        test.rest();
    }
    let after = test.pixels();
    let zoom = test.viewer.view().zoom as f32;
    let change = |i, by| {
        let [old, new] = [&before, &after].map(|pixels| beside(&test, pixels, i, by * zoom));
        [new[0] - old[0], new[1] - old[1], new[2] - old[2]]
    };
    // Five stars reach further than one, and are golden.
    let [near, far] = [0.015, 0.15];
    assert!(change(one, near)[0] > 20, "{:?}", change(one, near));
    assert!(change(one, far)[0].abs() < 8, "{:?}", change(one, far));
    let golden = change(five, far);
    assert!(golden[0] > 25 && golden[0] > golden[2] + 15, "{golden:?}");
    assert!(change(red, near)[0].abs() < 8);
    let [r, g, b] = beside(&test, &after, red, -2.0);
    assert!(r > g + 50 && r > b + 50, "no red line: {:?}", [r, g, b]);

    // Nothing of it is left around an open photo, which fills most of the window.
    test.input(Input::Key(Key::Settings));
    test.rest();
    test.input(Input::Key(Key::Settings));
    test.rest();
    for i in [five, red] {
        let at = test.viewer.photo_position(i);
        test.tap(Mouse, at);
        test.input(Input::Key(Key::Enter));
        test.rest();
        assert_eq!(test.viewer.focused(), Some(i));
        let pixels = test.pixels();
        let [r, g, b] = beside(&test, &pixels, i, 6.0);
        assert!(
            (r - b).abs() < 25 && r < 90,
            "{:?} beside photo {i}",
            [r, g, b]
        );
        test.input(Input::Key(Key::Home));
        test.rest();
    }
}

/// Identifiers from menu.rs, for a photo inside a group.
const MENU_PHOTO: u64 = 910;
const MENU_PHOTO_WINDOW: u64 = 911;
const MENU_DETAILS: u64 = 912;
const MENU_GROUP_WINDOW: u64 = 914;

#[test]
fn right_click_and_long_press_open_the_same_menu() {
    let Some(mut test) = Test::new() else { return };
    let at = test.viewer.photo_position(2);
    let view = test.viewer.view();
    let mut menus = Vec::new();
    for touch in [false, true] {
        if touch {
            test.input(Input::Down(Touch, 1, at));
            test.now += 0.6;
            test.frame();
            // A finger never rests completely.
            test.input(Input::Move(Touch, 1, [at[0] + 1.0, at[1]]));
            // Lifting the finger is neither a tap nor a choice.
            test.input(Input::Up(Touch, 1, at));
        } else {
            test.input(Input::Secondary(at));
        }
        test.frame();
        let entry = |id| {
            let rect = test.viewer.target_rect(id);
            rect.unwrap_or_else(|| panic!("{id} is not in the menu, {touch}"))
        };
        menus.push([MENU_PHOTO, MENU_DETAILS, MENU_GROUP_WINDOW].map(entry));
        assert_eq!(test.viewer.focused(), None);
        assert_eq!(test.viewer.view(), view);
        // A tap beside the menu closes it and does nothing else.
        test.tap(Touch, [60.0, 100.0]);
        assert!(test.viewer.target_rect(MENU_PHOTO).is_none());
        assert_eq!(test.viewer.view(), view);
    }
    assert_eq!(menus[0], menus[1]);

    // It appears gradually, but can be used from its first frame.
    test.input(Input::Secondary(at));
    assert!(test.frame(), "it starts to open");
    let entry = test.center(MENU_PHOTO);
    test.input(Input::Down(Mouse, 7, entry));
    test.input(Input::Up(Mouse, 7, entry));
    test.frame();
    assert_eq!(test.viewer.focused(), Some(2));
    test.input(Input::Key(Key::Escape));
    test.input(Input::Key(Key::Home));
    test.rest();

    test.input(Input::Secondary(at));
    test.frame();
    // Not `tap`, which waits until the message is gone.
    let entry = test.center(MENU_DETAILS);
    test.input(Input::Down(Touch, 7, entry));
    test.input(Input::Up(Touch, 7, entry));
    test.until("the path", |t| {
        t.viewer.message().is_some_and(|text| text.contains(".jpg"))
    });
    assert!(test.viewer.message().unwrap().contains("900 × 600"));
}

#[test]
fn photos_and_groups_open_in_windows_of_their_own() {
    let Some(mut test) = Test::new() else { return };
    let at = test.viewer.photo_position(2);
    let photo = test.viewer.scene().photo_id(2);
    for (entry, count) in [(MENU_PHOTO_WINDOW, 1), (MENU_GROUP_WINDOW, 9)] {
        test.input(Input::Secondary(at));
        test.frame();
        let position = test.center(entry);
        test.input(Input::Down(Mouse, 7, position));
        test.input(Input::Up(Mouse, 7, position));
        test.frame();
        let actions = test.viewer.take_actions();
        let [Action::OpenWindow(id, title)] = &actions[..] else {
            panic!("expected a new window, not {actions:?}");
        };
        assert!(!title.is_empty());
        let size = SIZE.map(|side| side as f32);
        let window = Viewer::with_id(&test.shared, *id, size, 1.0);
        test.windows.push(window);
        test.until("the window", |t| {
            t.windows.last().unwrap().scene().base.len() == count
        });
    }
    test.rest();
    let single = &mut test.windows[0];
    assert_eq!(single.scene().photo_id(0), photo);
    // It fills the window at once, and has no controls of the library.
    assert_eq!(single.focused(), Some(0));
    assert!(single.target_rect(SETTINGS).is_none());
    // Escape closes it, because there is nothing further out.
    single.input(&mut test.shared, Input::Key(Key::Escape));
    assert_eq!(single.take_actions(), [Action::CloseWindow]);
    let closed = test.windows.remove(0);
    test.shared.close(&closed);
    test.rest();
    assert_eq!(test.viewer.scene().base.len(), 9);
}

#[test]
fn animations_take_equally_long_at_every_frame_rate() {
    let Some(mut test) = Test::new() else { return };
    let mut views = Vec::new();
    for rate in [8.0, 30.0, 144.0] {
        test.step = 1.0 / rate;
        test.input(Input::Key(Key::Home));
        test.rest();
        test.input(Input::Key(Key::Enter));
        // The first frame after a pause is shorter, so start counting there.
        test.frame();
        let start = test.now;
        while test.now < start + 0.25 - 1e-9 {
            test.frame();
        }
        views.push(test.viewer.view().zoom);
    }
    let target = views.iter().fold(0.0, |a: f64, b| a.max(*b));
    for zoom in &views {
        assert!((zoom / target - 1.0).abs() < 0.12, "{views:?}");
    }
}

#[test]
fn an_open_menu_survives_changes_of_the_library() {
    let Some(mut test) = Test::new() else { return };
    let photo = test.viewer.scene().photo_id(5);
    let at = test.viewer.photo_position(5);
    test.input(Input::Secondary(at));
    test.rest();
    // Older than all others, so every index changes.
    let older = jpeg(&JpegSpec {
        seed: 50,
        ..Default::default()
    });
    std::fs::write(test.photos.join("older.jpg"), older).unwrap();
    test.input(Input::Key(Key::Rescan));
    test.until("the new photo", |t| t.viewer.scene().base.len() == 10);
    let entry = test.center(MENU_PHOTO);
    test.input(Input::Down(Mouse, 7, entry));
    test.input(Input::Up(Mouse, 7, entry));
    test.frame();
    let opened = test.viewer.focused().expect("the menu still works");
    assert_eq!(test.viewer.scene().photo_id(opened), photo);

    // If the photo itself disappears, so does the menu.
    test.input(Input::Key(Key::Escape));
    test.rest();
    test.input(Input::Secondary(test.viewer.photo_position(opened)));
    test.rest();
    assert!(test.viewer.target_rect(MENU_PHOTO).is_some());
    for entry in std::fs::read_dir(&test.photos).unwrap() {
        let path = entry.unwrap().path();
        if !path.ends_with("older.jpg") {
            std::fs::remove_file(path).unwrap();
        }
    }
    test.input(Input::Key(Key::Rescan));
    test.until("the change", |t| t.viewer.scene().base.len() == 1);
    test.rest();
    assert!(test.viewer.target_rect(MENU_PHOTO).is_none());
}

#[test]
fn notices_can_be_closed_with_fingers_mouse_and_keys() {
    let Some(mut test) = Test::new() else { return };
    let before = test.viewer.view();
    for (id, kind) in [(1, Some(Touch)), (2, Some(Mouse)), (3, None)] {
        test.shared.report_problem(&format!("Problem {id}"));
        test.rest();
        assert_eq!(test.titles(), ["Something went wrong"]);
        // A tap on the card itself does not reach the photos behind it.
        let card = test.card();
        let [x, y] = test.center(card);
        test.tap(Touch, [x - 150.0, y]);
        assert_eq!(test.titles().len(), 1);
        match kind {
            Some(kind) => test.tap(kind, [x, y]),
            None => {
                test.tab_to(card);
                test.input(Input::Key(Key::Enter));
                test.rest();
            }
        }
        assert!(test.titles().is_empty(), "{kind:?}");
        assert!(test.viewer.target_rect(card).is_none());
    }
    assert_eq!(test.viewer.view(), before);
}

#[test]
fn a_result_waits_for_the_mouse_and_for_the_user() {
    let Some(mut test) = Test::new() else { return };
    test.input(Input::Key(Key::Rescan));
    test.frame();
    test.step = 0.2;
    test.until("result", |t| t.titles() == ["No new photos found"]);
    let card = test.card();
    let [x, y] = test.center(card);
    // Somebody is there, or not.
    let wait = |test: &mut Test, at: Option<Point>| {
        (0..150).for_each(|_| {
            if let Some(at) = at {
                test.input(Input::Move(Mouse, 7, at));
            }
            test.frame();
        })
    };

    wait(&mut test, Some([x - 200.0, y]));
    assert!(
        test.viewer.target_rect(card).is_some(),
        "the mouse is on it"
    );
    let away = Some([100.0, 500.0]);
    test.shared.set_active(false);
    wait(&mut test, away);
    assert!(test.viewer.target_rect(card).is_some(), "in the background");
    test.shared.set_active(true);
    test.input(Input::Move(Mouse, 7, [100.0, 501.0]));
    wait(&mut test, None);
    assert!(test.viewer.target_rect(card).is_some(), "left alone");
    wait(&mut test, away);
    assert!(test.viewer.target_rect(card).is_none());
    assert_eq!(test.titles(), ["No new photos found"], "it is in the shelf");
}

#[test]
fn what_popups_say_can_be_copied() {
    /// From viewer.rs and notices.rs in `ui`.
    const COPY_MESSAGE: u64 = 1510;
    const COPY: u64 = 1 << 36;
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let copied = |t: &mut Test| {
        let actions = t.viewer.take_actions().into_iter();
        let texts = actions.filter_map(|action| match action {
            Action::Copy(text) => Some(text),
            _ => None,
        });
        texts.collect::<Vec<_>>()
    };
    assert!(!test.there(COPY_MESSAGE));
    let text = "This video cannot be played: it is damaged";
    let frames = |t: &mut Test| {
        (0..3).for_each(|_| {
            t.frame();
        });
    };
    for kind in [Mouse, Touch] {
        test.viewer.show_error(text.into());
        frames(&mut test);
        let at = test.center(COPY_MESSAGE);
        test.touch_and_go(kind, at);
        frames(&mut test);
        assert_eq!(copied(&mut test), [text]);
    }
    test.viewer.show_error(text.into());
    test.shared.report_problem("a.jpg cannot be read");
    (0..60).for_each(|_| {
        test.frame();
    });
    test.picture("popups");
    // Each kind has its color.
    test.shared.show_on_this_day(12);
    test.shared
        .report_problem("Memories had a failure. It could not load texts. Other tasks continue.");
    test.shared.confirm("Backup made");
    (0..60).for_each(|_| {
        test.frame();
    });
    test.picture("popups-colors");
    let button = test.card() + COPY;
    test.tap_control(Touch, button);
    assert_eq!(copied(&mut test).len(), 1);
}

#[test]
fn many_notices_are_stacked_and_closed_with_one_button() {
    /// From notices.rs in `ui`.
    const DISMISS_ALL: u64 = NOTICES - 1;
    const SHOW: u64 = 1 << 33;
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let cards = |t: &Test| {
        let all = NOTICES..NOTICES + 20;
        all.filter(|id| t.viewer.target_rect(*id).is_some()).count()
    };
    for (i, name) in ["One", "Two", "Three", "Four"].into_iter().enumerate() {
        test.shared.report_problem(name);
        test.rest();
        assert_eq!(cards(&test), [1, 2, 1, 1][i]);
        assert_eq!(test.there(DISMISS_ALL), i > 0);
    }
    test.picture("stacked");
    let card = test.card();
    for id in [card, card + SHOW, DISMISS_ALL] {
        let rect = test.viewer.target_rect(id).unwrap();
        assert!(rect.w >= 47.9 && rect.h >= 47.9, "{rect:?}");
    }
    let [all, first] = [DISMISS_ALL, card].map(|id| test.center(id)[1]);
    assert!(all < first, "at the top");
    test.tap_control(Touch, card + SHOW);
    test.rest();
    // The last one has to wait until there is room.
    assert_eq!((cards(&test), test.titles().len()), (3, 4));
    test.picture("spread");
    test.tap_control(Mouse, DISMISS_ALL);
    test.rest();
    assert!(test.titles().is_empty());
    assert!(!test.there(DISMISS_ALL));
    // A stack also goes away as one.
    for name in ["Five", "Six", "Seven"] {
        test.shared.report_problem(name);
    }
    test.rest();
    let card = test.card();
    test.tap_control(Touch, card);
    test.rest();
    assert!(test.titles().is_empty());
}

#[test]
fn the_system_shows_notices_once_turned_on() {
    let Some(mut test) = Test::new() else { return };
    test.shared.set_active(false);
    test.shared.report_problem("One");
    assert!(test.shared.take_system_notices().is_empty(), "off at first");
    test.shared.set_active(true);
    test.tap_control(Touch, SETTINGS);
    test.input(Input::Wheel([700.0, 300.0], -6.0));
    test.rest();
    test.tap_control(Touch, SYSTEM_NOTICES);
    assert!(test.shared.preferences().system_notices);
    let told = test.shared.take_system_notices();
    assert_eq!(told.len(), 1, "shows that it works");
    test.shared.report_problem("Two");
    assert!(test.shared.take_system_notices().is_empty(), "in front");
    test.shared.set_active(false);
    test.shared.report_problem("Three");
    let told = test.shared.take_system_notices();
    assert_eq!(told[0].note, "Three");
}

#[test]
fn all_notices_can_be_switched_off() {
    /// From panel.rs in `ui`.
    const ALL_NOTICES: u64 = 49;
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    assert!(test.shared.preferences().notices, "on at first");
    test.shared.report_problem("One");
    test.tap_control(Touch, SETTINGS);
    test.input(Input::Wheel([700.0, 300.0], -6.0));
    test.rest();
    test.picture("notices");
    test.tap_control(Touch, ALL_NOTICES);
    test.rest();
    assert!(!test.shared.preferences().notices && test.titles().is_empty());
    assert!(!test.there(SYSTEM_NOTICES), "there is nothing to pass on");
    test.shared.report_problem("Two");
    test.shared.set_active(false);
    test.shared.report_problem("Three");
    assert!(test.titles().is_empty() && test.shared.take_system_notices().is_empty());
    test.shared.set_active(true);
    test.tap_control(Mouse, ALL_NOTICES);
    test.shared.report_problem("Four");
    assert_eq!(test.titles().len(), 1);
}

#[test]
fn a_notice_can_be_silenced_and_brought_back() {
    let Some(mut test) = Test::new() else { return };
    test.shared.report_problem("The disk is full");
    test.rest();
    let card = test.card();
    // The switch alone does nothing yet, and can be switched back.
    test.tap_control(Touch, card + SILENCE);
    test.tap_control(Touch, card + SILENCE);
    test.tap_control(Touch, card);
    test.rest();
    assert!(test.titles().is_empty() && test.shared.preferences().silenced.is_empty());
    test.shared.report_problem("The disk is full, too");
    test.rest();
    let card = test.card();
    test.tap_control(Touch, card + SILENCE);
    assert!(test.shared.preferences().silenced.is_empty());
    test.tap_control(Touch, card);
    test.rest();
    assert!(test.titles().is_empty());
    assert_eq!(
        test.shared.preferences().silenced,
        ["The disk is full, too"]
    );
    test.shared.report_problem("The disk is full, too");
    assert!(test.titles().is_empty());

    test.tap_control(Mouse, SETTINGS);
    test.tap_control(Mouse, SHOW_HIDDEN);
    assert!(test.shared.preferences().silenced.is_empty());
    assert!(test.viewer.target_rect(SHOW_HIDDEN).is_none());
}

#[test]
fn an_open_photo_that_breaks_is_replaced_and_marked() {
    let Some(mut test) = Test::new() else { return };
    // The same picture, larger.
    let decoded = memories_codec::image::decode(&std::fs::read(test.photos.join("4.jpg")).unwrap());
    let small = decoded.unwrap().shrunk(450, 300);
    let file = std::fs::File::create(test.photos.join("small.png")).unwrap();
    let mut encoder = png::Encoder::new(file, small.width, small.height);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&small.rgb).unwrap();
    writer.finish().unwrap();
    test.input(Input::Key(Key::Rescan));
    test.until("the copy", |t| t.viewer.scene().copies.contains(&2));
    test.step = 0.2;
    test.shared.dismiss_notices();
    test.rest();
    test.step = 1.0 / 60.0;
    let copies = &test.viewer.scene().copies;
    let index = copies.iter().position(|n| *n == 2).unwrap();
    assert_eq!(test.viewer.scene().photo_size(index), (900, 600));
    std::fs::write(test.photos.join("4.jpg"), b"\xff\xd8 broken").unwrap();
    let at = test.viewer.photo_position(index);
    test.input(Input::Move(Mouse, 7, at));
    test.input(Input::Key(Key::Home));
    // Open it the way the keyboard does, whatever is in the middle first.
    test.input(Input::Key(Key::Enter));
    while test.viewer.focused() != Some(index) {
        let key = if test.viewer.focused() < Some(index) {
            Key::Right
        } else {
            Key::Left
        };
        test.input(Input::Key(key));
    }
    test.until("the other file", |t| {
        let scene = t.viewer.scene();
        let open = t.viewer.focused();
        open.is_some_and(|i| scene.photo_size(i) == (450, 300) && !scene.troubles.is_empty())
    });
    assert_eq!(test.viewer.scene().base.len(), 9);
    // It is where the user is looking.
    let [x, y] = test.viewer.photo_position(test.viewer.focused().unwrap());
    assert!(
        (x - 400.0).abs() < 1.0 && (y - 300.0).abs() < 1.0,
        "{x} {y}"
    );
    // A line around the photo says so, and the notice for damaged photos.
    assert_eq!(test.titles(), ["1 photo is damaged"]);
}

#[test]
fn a_window_for_one_photo_shows_all_its_pixels() {
    let Some(mut test) = Test::new() else { return };
    let at = test.viewer.photo_position(2);
    let photo = test.viewer.scene().photo_id(2);
    test.input(Input::Secondary(at));
    test.frame();
    let entry = test.center(MENU_PHOTO_WINDOW);
    test.input(Input::Down(Mouse, 7, entry));
    test.input(Input::Up(Mouse, 7, entry));
    test.frame();
    let actions = test.viewer.take_actions();
    let [Action::OpenWindow(id, _)] = &actions[..] else {
        panic!("expected a new window, not {actions:?}");
    };
    let window = Viewer::with_id(&test.shared, *id, SIZE.map(|side| side as f32), 1.0);
    test.windows.push(window);
    // More than fit into the window.
    test.until("all pixels", |t| t.shared.original_size(photo) == Some(900));
    test.rest();
    let input = |test: &mut Test, input| test.windows[0].input(&mut test.shared, input);
    let place = |test: &Test| test.windows[0].photo_position(0);
    assert_eq!(place(&test), [400.0, 300.0]);

    // Tapping changes nothing. Dragging far away leaves a corner in the middle.
    for (from, to) in [
        ([500.0, 300.0], [500.0, 300.0]),
        ([100.0, 100.0], [790.0, 590.0]),
    ] {
        for kind in [Touch, Mouse] {
            input(&mut test, Input::Down(kind, 7, from));
            input(&mut test, Input::Move(kind, 7, to));
            input(&mut test, Input::Up(kind, 7, to));
            test.now += 1.0;
            test.rest();
        }
    }
    let [x, y] = place(&test);
    // The photo is 720 x 480 here.
    assert!(
        (x - 760.0).abs() < 1.0 && (y - 540.0).abs() < 1.0,
        "{x} {y}"
    );

    // A double tap shows its pixels as they are, the next one all of it.
    for zoom in [900.0, 720.0] {
        for _ in 0..2 {
            input(&mut test, Input::Down(Touch, 7, [400.0, 300.0]));
            input(&mut test, Input::Up(Touch, 7, [400.0, 300.0]));
            test.frame();
        }
        test.now += 1.0;
        test.rest();
        let width = test.windows[0].view().zoom * test.windows[0].scene().base[0].width as f64;
        assert!((width - zoom).abs() < 1.0, "{width}");
    }
    assert_eq!(place(&test), [400.0, 300.0]);
}

const ASSIGN_PHOTO: u64 = 916;
const ASSIGN_GROUP: u64 = 917;
const RENAME: u64 = 918;
const DELETE: u64 = 919;
const UNASSIGN: u64 = 920;
const STARS: u64 = 930;
const COLORS: u64 = 940;
const PICKER_ROWS: u64 = 3010;
const PICKER_KEYS: u64 = 3100;
/// Groups made by the user, in "Group photos by".
const GROUP_BY_GROUP: u64 = 100 + fields::GROUP as u64;

impl Test {
    /// Until no card can cover a photo any more.
    fn quiet(&mut self) {
        let step = std::mem::replace(&mut self.step, 0.2);
        self.shared.dismiss_notices();
        self.rest();
        self.step = step;
    }

    /// How a menu is opened with a finger or a mouse.
    fn menu(&mut self, kind: PointerKind, at: Point) {
        match kind {
            Mouse => self.input(Input::Secondary(at)),
            Touch => {
                self.input(Input::Down(Touch, 7, at));
                self.now += 0.6;
                self.frame();
                self.input(Input::Up(Touch, 7, at));
            }
        }
        self.rest();
    }

    /// Names and sizes of the groups directly inside everything.
    fn groups(&self) -> Vec<(String, u32)> {
        let scene = self.viewer.scene();
        let groups = scene.layout.groups.iter().zip(&scene.labels);
        let groups = groups.filter(|(group, _)| group.depth == 1);
        groups.map(|(g, label)| (label.clone(), g.count)).collect()
    }

    fn values(&self, photo: memories_engine::PhotoId) -> Vec<String> {
        let scene = self.viewer.scene();
        let index = (0..scene.base.len()).find(|&i| scene.photo_id(i) == photo);
        let values = scene.values(index.unwrap());
        values.iter().map(|value| value.name.clone()).collect()
    }
}

#[test]
fn photos_are_put_into_groups_and_grouped_by_them() {
    let Some(mut test) = Test::new() else { return };
    let photo = test.viewer.scene().photo_id(2);
    let at = test.viewer.photo_position(2);

    // With mouse and keyboard.
    test.menu(Mouse, at);
    test.tap_control(Mouse, ASSIGN_PHOTO);
    assert!(test.viewer.wants_text());
    test.input(Input::Text("Romf".into()));
    test.input(Input::Key(Key::Backspace));
    test.input(Input::Text("e".into()));
    test.input(Input::Key(Key::Enter));
    test.until("the group", |t| t.values(photo) == ["Rome"]);
    assert!(!test.viewer.wants_text());
    assert_eq!(test.titles(), ["Photo added to Rome"]);

    // With fingers only, on the keys of the window.
    let other = test.viewer.scene().photo_id(5);
    test.menu(Touch, test.viewer.photo_position(5));
    test.tap_control(Touch, ASSIGN_PHOTO);
    for key in ["o", "s", "l", "o"] {
        let n = key.as_bytes()[0] - b'a';
        test.tap_control(Touch, PICKER_KEYS + n as u64);
    }
    test.tap_control(Touch, PICKER_ROWS);
    test.until("the group", |t| t.values(other) == ["Oslo"]);
    // The first letters are enough for one that exists.
    test.menu(Touch, test.viewer.photo_position(5));
    test.tap_control(Touch, ASSIGN_PHOTO);
    test.tap_control(Touch, PICKER_KEYS + 17);
    test.tap_control(Touch, PICKER_ROWS);
    test.until("both", |t| t.values(other) == ["Rome", "Oslo"]);

    // Grouped by them, one photo is in both.
    test.step = 0.2;
    test.shared.dismiss_notices();
    test.rest();
    test.step = 1.0 / 60.0;
    test.tap_control(Touch, SEARCH);
    for criterion in [10 + 2, 10 + 4, GROUP_BY_GROUP] {
        // Year and day are on at first.
        test.tap_control(Touch, criterion);
    }
    test.tap_control(Touch, CLOSE_FINDER);
    let expected = |list: &[(&str, u32)]| -> Vec<(String, u32)> {
        list.iter()
            .map(|(name, n)| (name.to_string(), *n))
            .collect()
    };
    let groups = expected(&[("Oslo", 1), ("Rome", 2), ("No group", 7)]);
    test.until("the groups", |t| t.groups() == groups);
    assert_eq!(test.viewer.scene().base.len(), 10);
    test.rest();

    // A group can be put into another one, like any other group.
    let rome = |t: &Test, inside: memories_engine::PhotoId| {
        let scene = t.viewer.scene();
        let place = (0..scene.base.len()).find(|&i| {
            let group = scene.base[i].group as usize;
            scene.photo_id(i) == inside && scene.labels[group] == "Rome"
        });
        t.viewer.photo_position(place.unwrap())
    };
    test.menu(Mouse, rome(&test, photo));
    test.tap_control(Mouse, ASSIGN_GROUP);
    test.input(Input::Text("Trips".into()));
    test.input(Input::Key(Key::Enter));
    let groups = expected(&[("Oslo", 1), ("Rome", 2), ("Trips", 2), ("No group", 7)]);
    test.until("the groups", |t| t.groups() == groups);
    test.rest();

    // Renaming, removing one photo, and deleting after a question.
    test.menu(Mouse, rome(&test, photo));
    test.tap_control(Mouse, RENAME);
    test.input(Input::Text(" 2024".into()));
    test.input(Input::Key(Key::Enter));
    test.until("the name", |t| t.values(photo) == ["Rome 2024", "Trips"]);
    test.rest();
    let place = |t: &Test, label: &str| {
        let scene = t.viewer.scene();
        let index = (0..scene.base.len())
            .find(|&i| scene.labels[scene.base[i].group as usize] == label)
            .unwrap();
        t.viewer.photo_position(index)
    };
    test.quiet();
    test.rest();
    test.menu(Touch, place(&test, "Oslo"));
    test.tap_control(Touch, UNASSIGN);
    test.until("without Oslo", |t| {
        t.groups().iter().all(|(name, _)| name != "Oslo")
    });
    test.rest();
    test.quiet();
    test.rest();
    test.menu(Touch, place(&test, "Trips"));
    test.tap_control(Touch, DELETE);
    assert_eq!(test.groups().len(), 3, "only asked so far");
    test.tap_control(Touch, ROWS + 1);
    let groups = expected(&[("Rome 2024", 2), ("No group", 7)]);
    test.until("the groups", |t| t.groups() == groups);
}

#[test]
fn photos_get_stars_and_colors() {
    let Some(mut test) = Test::new() else { return };
    let photo = test.viewer.scene().photo_id(2);
    let mark = move |t: &Test| {
        let mark = t.viewer.scene().marks.get(&photo).copied();
        mark.map(|mark| (mark.stars, mark.color))
    };
    // It drifts, so where it is has to be asked each time.
    let menu = |t: &mut Test, kind| t.menu(kind, t.viewer.photo_position(2));
    for kind in [Touch, Mouse] {
        menu(&mut test, kind);
        test.tap_control(kind, STARS + 3);
        test.until("stars", |t| mark(t) == Some((4, None)));
        menu(&mut test, kind);
        test.tap_control(kind, COLORS + 2);
        test.until("a color", |t| mark(t) == Some((4, Some(2))));
        // The same again takes it away.
        menu(&mut test, kind);
        test.tap_control(kind, STARS + 3);
        test.until("no stars", |t| mark(t) == Some((0, Some(2))));
        menu(&mut test, kind);
        test.tap_control(kind, COLORS + 2);
        test.until("nothing", |t| mark(t).is_none());
    }
    // The keys of Lightroom, for the open photo.
    test.input(Input::Key(Key::Digit(3)));
    test.input(Input::Key(Key::Enter));
    let open = test.viewer.focused().unwrap();
    let photo = test.viewer.scene().photo_id(open);
    let mark = move |t: &Test| {
        let mark = t.viewer.scene().marks.get(&photo).copied();
        mark.map(|mark| (mark.stars, mark.color))
    };
    assert!(test.viewer.scene().marks.is_empty(), "no photo was open");
    test.input(Input::Key(Key::Digit(5)));
    test.input(Input::Key(Key::Digit(7)));
    test.until("both", |t| mark(t) == Some((5, Some(1))));
    test.input(Input::Key(Key::Digit(0)));
    test.until("only the color", |t| mark(t) == Some((0, Some(1))));
    assert_eq!(test.viewer.focused(), Some(open));
}

const LOCATION: u64 = 15;
const TAG_PHOTO: u64 = 950;
const TAG_GROUP: u64 = 951;
const KEYWORDS: u64 = 960;
const GROUP_KEYWORDS: u64 = 970;

#[test]
fn a_slider_sets_how_fine_locations_are() {
    let Some(mut test) = Test::new() else { return };
    let slider = LOCATION + 1;
    let level = |t: &Test| {
        let criteria = &t.shared.preferences().criteria;
        criteria.iter().find_map(|criterion| match criterion {
            Criterion::Location(level) => Some(*level),
            _ => None,
        })
    };
    for kind in [Touch, Mouse] {
        test.tap_control(kind, SEARCH);
        assert!(test.viewer.target_rect(slider).is_none());
        test.tap_control(kind, LOCATION);
        assert_eq!(level(&test), Some(Level::Town));
        test.until("one group", |t| t.viewer.scene().criteria.len() == 3);
        let unknown = "Unknown place".to_owned();
        assert!(test.viewer.scene().labels.contains(&unknown));
        for (share, expected) in [(0.99, Level::Continent), (0.01, Level::Neighborhood)] {
            test.reveal(slider);
            let rect = test.viewer.target_rect(slider).unwrap();
            assert!(rect.h >= 48.0 && rect.w >= 100.0);
            test.tap(kind, [rect.x + rect.w * share, rect.y + rect.h / 2.0]);
            assert_eq!(level(&test), Some(expected), "{kind:?}");
        }
        // The other criteria are still there, and the same button turns it off.
        assert_eq!(test.shared.preferences().criteria.len(), 3);
        test.tap_control(kind, LOCATION);
        assert_eq!(level(&test), None);
        test.tap_control(kind, CLOSE_FINDER);
    }
}

#[test]
fn photos_and_groups_get_keywords() {
    let Some(mut test) = Test::new() else { return };
    let names = |values: Vec<&memories_engine::Value>| -> Vec<String> {
        values.iter().map(|value| value.name.clone()).collect()
    };
    let words = move |t: &Test, i: usize| names(t.viewer.scene().keywords(i));
    let write = |t: &mut Test, text: &str| {
        t.input(Input::Text(text.into()));
        t.input(Input::Key(Key::Enter));
    };
    // Several, one after the other. The same one again is taken away.
    let at = test.viewer.photo_position(2);
    test.menu(Touch, at);
    test.tap_control(Touch, TAG_PHOTO);
    write(&mut test, "Beach: north");
    test.until("the first", |t| words(t, 2) == ["Beach: north"]);
    write(&mut test, "Sun");
    test.until("the second", |t| words(t, 2).len() == 2);
    write(&mut test, "sun");
    test.until("one less", |t| words(t, 2) == ["Beach: north"]);
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert!(!test.viewer.wants_text());

    // The group around the photos, so that all of them have it.
    let at = test.viewer.photo_position(2);
    test.menu(Mouse, at);
    test.tap_control(Mouse, TAG_GROUP);
    write(&mut test, "Holiday");
    test.until("all", |t| {
        (0..9).all(|i| words(t, i).contains(&"Holiday".into()))
    });
    test.input(Input::Key(Key::Escape));
    test.rest();

    // Tapping one shows all that have it, in a tab.
    for (kind, id, count) in [(Touch, KEYWORDS, 1), (Mouse, GROUP_KEYWORDS, 9)] {
        let at = test.viewer.photo_position(2);
        test.menu(kind, at);
        // The tab has to be there before the engine answers.
        let button = test.center(id);
        test.input(Input::Down(kind, 7, button));
        test.input(Input::Up(kind, 7, button));
        test.frame();
        let actions = test.viewer.take_actions();
        let [Action::OpenTab(view, title)] = &actions[..] else {
            panic!("{actions:?}");
        };
        assert_eq!(title, ["Beach: north", "Holiday"][(count == 9) as usize]);
        let tab = Viewer::with_id(&test.shared, *view, SIZE.map(|v| v as f32), 1.0);
        test.windows.push(tab);
        test.until("the tab", |t| {
            t.windows.last().unwrap().scene().base.len() == count
        });
    }
    // The key for the selected photo.
    let at = test.viewer.photo_position(4);
    test.tap(Mouse, at);
    test.input(Input::Key(Key::Keywords));
    assert!(test.viewer.wants_text());
}

const SEARCH: u64 = 1100;
const SELECT: u64 = 1101;
const CHOSEN: u64 = 1102;
const LEAVE_SEARCH: u64 = 1103;
const CLOSE_FINDER: u64 = 1155;
const PICK: u64 = 952;
const REJECT: u64 = 953;
const ROWS: u64 = 3010;

impl Test {
    fn shown(&self) -> usize {
        self.viewer.scene().base.len()
    }

    /// Moves the keyboard focus on until a control has it.
    fn tab_to(&mut self, id: u64) {
        for _ in 0..30 {
            self.input(Input::Key(Key::Tab(false)));
            self.frame();
            if self.viewer.focused_control() == Some(id) {
                return;
            }
        }
        panic!("Tab does not reach {id}");
    }

    fn write(&mut self, text: &str) {
        self.input(Input::Text(text.into()));
    }
}

#[test]
fn own_groups_are_renamed_with_a_key() {
    let Some(mut test) = Test::new() else { return };
    let at = test.viewer.photo_position(2);
    test.input(Input::Move(Mouse, 7, at));
    test.input(Input::Key(Key::Rename));
    assert!(!test.viewer.wants_text(), "a day keeps its name");
    assert!(test.viewer.message().unwrap().contains("Only groups"));

    let photo = test.viewer.scene().photo_id(2);
    test.tap(Mouse, at);
    test.input(Input::Key(Key::AddToGroup));
    test.write("Rome");
    test.input(Input::Key(Key::Enter));
    test.quiet();
    let mut new = test.shared.preferences().clone();
    new.criteria = vec![Criterion::Field(fields::GROUP), Criterion::Year];
    test.shared.change_preferences(new);
    test.until("the group", |t| t.groups().len() == 2);
    test.input(Input::Key(Key::Home));
    test.rest();
    // The year is under the mouse, and the group is the one around it.
    let place = |t: &Test| {
        let scene = t.viewer.scene();
        let index = (0..9).find(|&i| scene.photo_id(i) == photo).unwrap();
        t.viewer.photo_position(index)
    };
    let rename = |test: &mut Test, name: &str| {
        for _ in 0..80 {
            test.input(Input::Key(Key::Backspace));
        }
        test.write(name);
        test.input(Input::Key(Key::Enter));
        let name = name.to_owned();
        test.until("the name", |t| {
            t.groups().iter().any(|group| group.0 == name)
        });
        test.rest();
    };
    test.input(Input::Move(Mouse, 7, place(&test)));
    test.input(Input::Key(Key::Rename));
    assert!(test.viewer.wants_text());
    rename(&mut test, "Roma");
    // Without a mouse, by the photo that is selected.
    let at = place(&test);
    test.tap(Touch, at);
    test.input(Input::Key(Key::Rename));
    assert!(test.viewer.wants_text());
    rename(&mut test, "Italy");
}

/// Two groups never become one without a question, with fingers, mouse and keys.
#[test]
fn merging_groups_asks_first() {
    let Some(mut test) = Test::new() else { return };
    let names = |t: &Test| -> Vec<(String, usize)> {
        let known = &t.viewer.scene().snapshot.fields;
        let values = known.values_of(fields::GROUP).into_iter();
        values.map(|v| (v.name.clone(), v.photos.len())).collect()
    };
    let pair = |a: usize, b: usize| [("Italy".to_owned(), a), ("Rome".to_owned(), b)];
    for (i, name) in [(2, "Rome"), (5, "Italy")] {
        test.tap(Mouse, test.viewer.photo_position(i));
        test.input(Input::Key(Key::AddToGroup));
        test.write(name);
        test.input(Input::Key(Key::Enter));
        test.until("the group", |t| {
            names(t).iter().any(|known| known.0 == name)
        });
    }
    test.quiet();
    let mut new = test.shared.preferences().clone();
    new.criteria = vec![Criterion::Field(fields::GROUP)];
    test.shared.change_preferences(new);
    test.until("the grouping", |t| t.groups().len() == 3);
    test.input(Input::Key(Key::Home));
    test.rest();
    let rename = |test: &mut Test| {
        let scene = test.viewer.scene();
        let index = (0..9).find(|&i| {
            let group = scene.base[i].group as usize;
            scene.labels[group] == "Rome"
        });
        test.tap(Mouse, test.viewer.photo_position(index.unwrap()));
        test.input(Input::Key(Key::Rename));
        for _ in 0..10 {
            test.input(Input::Key(Key::Backspace));
        }
        test.write(" italy");
        test.input(Input::Key(Key::Enter));
        test.rest();
        assert!(test.viewer.has_question(), "there is a question");
        assert_eq!(names(test), pair(1, 1), "nothing has happened yet");
    };
    // Enter keeps both, as do Escape and the first button.
    for no in 0..3 {
        rename(&mut test);
        match no {
            0 => test.input(Input::Key(Key::Enter)),
            1 => test.input(Input::Key(Key::Escape)),
            _ => test.tap_control(Touch, ROWS),
        }
        for _ in 0..30 {
            test.frame();
        }
        test.rest();
        assert!(!test.viewer.wants_text());
        assert_eq!(names(&test), pair(1, 1));
    }
    rename(&mut test);
    test.tap_control(Touch, ROWS + 1);
    test.until("one group", |t| names(t) == [("Italy".to_owned(), 2)]);

    // The same for a search that is saved under the name of a group.
    let things = |t: &Test| {
        let known = &t.viewer.scene().snapshot.fields;
        known
            .with_name(fields::GROUP, "Italy")
            .unwrap()
            .things
            .len()
    };
    for (row, expected) in [(0, 0), (1, 1)] {
        test.input(Input::Key(Key::Search));
        test.write("mp<1");
        test.until("the search", |t| t.viewer.scene().search == "mp<1");
        test.rest();
        test.tap_control(Mouse, ROWS + 1);
        test.write("Italy");
        test.input(Input::Key(Key::Enter));
        test.rest();
        assert_eq!(things(&test), 0);
        test.tap_control(Mouse, ROWS + row);
        test.until("the answer", |t| things(t) == expected);
        test.shared
            .change_preferences(test.shared.preferences().clone());
        test.tap_control(Mouse, LEAVE_SEARCH);
        test.until("all", |t| t.viewer.scene().search.is_empty());
        test.quiet();
    }
}

const UNDO: u64 = 44;
const REDO: u64 = 45;

#[test]
fn actions_are_undone_with_keys_fingers_and_mouse() {
    let Some(mut test) = Test::new() else { return };
    let photo = test.viewer.scene().photo_id(2);
    let stars = move |t: &Test| {
        t.viewer
            .scene()
            .marks
            .get(&photo)
            .map_or(0, |mark| mark.stars)
    };
    test.tap(Mouse, test.viewer.photo_position(2));
    test.input(Input::Key(Key::Digit(3)));
    test.until("three", |t| stars(t) == 3);
    test.input(Input::Key(Key::Digit(5)));
    test.until("five", |t| stars(t) == 5);
    test.input(Input::Key(Key::Undo));
    test.until("three again", |t| stars(t) == 3);
    test.until("the news", |t| {
        t.titles().contains(&"Undone: ★★★★★ for one photo")
    });
    test.input(Input::Key(Key::Redo));
    test.until("five again", |t| stars(t) == 5);
    test.quiet();
    // The buttons, which also undo what is set beside them.
    for kind in [Touch, Mouse] {
        test.input(Input::Key(Key::Settings));
        test.rest();
        test.tap_control(kind, THEME_PAPER);
        assert_eq!(test.shared.preferences().theme, "Paper");
        test.until("something to undo", |t| {
            t.viewer.target_rect(UNDO).is_some()
        });
        test.rest();
        test.tap_control(kind, UNDO);
        test.until("the theme", |t| t.shared.preferences().theme != "Paper");
        test.rest();
        test.tap_control(kind, UNDO);
        test.until("the stars", |t| stars(t) == 3);
        test.rest();
        test.tap_control(kind, REDO);
        test.until("the stars again", |t| stars(t) == 5);
        test.input(Input::Key(Key::Settings));
        test.rest();
    }
    // While a name is typed, the keys belong to that.
    test.input(Input::Key(Key::Search));
    test.input(Input::Key(Key::Undo));
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert_eq!(stars(&test), 5);
}

#[test]
fn changing_very_many_photos_asks_first() {
    let Some(mut test) = Test::new() else { return };
    for i in 9..200 {
        let file = jpeg(&JpegSpec {
            // Of other shapes, or they would be taken for copies of each other.
            width: 40 + (i % 14) as u16 * 12,
            height: 40 + (i / 14) as u16 * 12,
            seed: i,
            ..Default::default()
        });
        std::fs::write(test.photos.join(format!("{i}.jpg")), file).unwrap();
    }
    test.input(Input::Key(Key::Rescan));
    test.until("the photos", |t| {
        t.shown() > 150 && t.shared.progress().thumbs_left == 0
    });
    test.quiet();
    test.input(Input::Key(Key::Home));
    test.rest();
    // Around everything, in the part of the window without buttons.
    test.input(Input::Wheel([400.0, 330.0], -3.0));
    test.rest();
    test.input(Input::Key(Key::Select));
    let corners = [[2.0, 70.0], [798.0, 70.0], [798.0, 598.0], [2.0, 598.0]];
    test.input(Input::Down(Mouse, 7, corners[0]));
    for corner in corners {
        test.input(Input::Move(Mouse, 7, corner));
    }
    test.input(Input::Up(Mouse, 7, corners[3]));
    test.rest();
    // Those that look alike have become one meanwhile.
    assert_eq!(test.viewer.chosen().len(), test.shown());
    assert!(test.shown() > 100, "{}", test.shown());
    let marked = |t: &Test| t.viewer.scene().marks.len();
    // Enter alone changes nothing.
    test.input(Input::Key(Key::Digit(4)));
    assert!(test.viewer.has_question());
    test.input(Input::Key(Key::Enter));
    (0..20).for_each(|_| {
        test.frame();
    });
    test.rest();
    assert_eq!(marked(&test), 0);
    test.input(Input::Key(Key::Digit(4)));
    test.rest();
    test.tap_control(Touch, ROWS + 1);
    test.until("all of them", |t| marked(t) > 100);
    test.input(Input::Key(Key::Undo));
    test.until("none", |t| marked(t) == 0);
}

const SKIP_SESSION: u64 = 3005;
const SKIP_EVER: u64 = 3006;
const PROMPTS: u64 = 60;

#[test]
fn questions_can_be_switched_off_and_on() {
    let Some(mut test) = Test::new() else { return };
    let count = |t: &Test| {
        let known = &t.viewer.scene().snapshot.fields;
        known.values_of(fields::GROUP).len()
    };
    let group = |test: &mut Test| {
        test.tap(Mouse, test.viewer.photo_position(2));
        test.input(Input::Key(Key::AddToGroup));
        test.write("Rome");
        test.input(Input::Key(Key::Enter));
        test.until("the group", |t| count(t) == 1);
        test.quiet();
        test.input(Input::Key(Key::Home));
        test.rest();
    };
    let mut new = test.shared.preferences().clone();
    new.criteria = vec![Criterion::Field(fields::GROUP)];
    test.shared.change_preferences(new);
    test.until("the grouping", |t| t.viewer.scene().criteria.len() == 1);
    let delete = |test: &mut Test| {
        let scene = test.viewer.scene();
        let index = (0..9).find(|&i| scene.labels[scene.base[i].group as usize] == "Rome");
        test.menu(Touch, test.viewer.photo_position(index.unwrap()));
        test.tap_control(Touch, DELETE);
    };
    // The fourth in the list. Not asked, then asked again after the switch was used.
    let switch = PROMPTS + 3;
    for (kind, skip) in [(Touch, SKIP_SESSION), (Mouse, SKIP_EVER)] {
        group(&mut test);
        delete(&mut test);
        assert!(test.viewer.has_question(), "a question");
        // With "Keep", what is ticked does not count.
        test.tap_control(kind, skip);
        test.tap_control(kind, ROWS);
        assert_eq!(count(&test), 1);
        delete(&mut test);
        assert!(test.viewer.has_question(), "still a question");
        // Only one of the boxes at a time, and the second tap takes it away.
        test.tap_control(kind, SKIP_EVER);
        test.tap_control(kind, SKIP_EVER);
        test.tap_control(kind, skip);
        test.tap_control(kind, ROWS + 1);
        test.until("no group", |t| count(t) == 0);
        let saved = &test.shared.preferences().skipped;
        assert_eq!(saved.len(), (skip == SKIP_EVER) as usize, "{saved:?}");

        group(&mut test);
        delete(&mut test);
        assert!(!test.viewer.has_question(), "at once");
        test.until("no group", |t| count(t) == 0);

        test.tap_control(kind, SETTINGS);
        test.tap_control(kind, switch);
        test.tap_control(kind, CLOSE);
        assert!(test.shared.preferences().skipped.is_empty());
        group(&mut test);
        delete(&mut test);
        assert!(test.viewer.has_question(), "asked again");
        test.tap_control(kind, ROWS + 1);
        test.until("no group", |t| count(t) == 0);
    }
    // Off from the list alone.
    test.tap_control(Touch, SETTINGS);
    test.tap_control(Touch, switch);
    assert_eq!(test.shared.preferences().skipped, ["delete_group"]);
}

const PLACE_IN_SETTINGS: u64 = 46;
const FIND_LIBRARY: u64 = 1120;
const TRY_AGAIN: u64 = 1121;
const NEW_LIBRARY: u64 = 1122;

#[test]
fn a_missing_library_is_asked_for() {
    let Some(mut test) = Test::new() else { return };
    // Where the user cannot change it, nothing says so.
    test.tap_control(Touch, SETTINGS);
    assert!(test.viewer.target_rect(PLACE_IN_SETTINGS).is_none());
    test.shared.set_place("/disk/Memories".into());
    test.rest();
    test.tap_control(Touch, PLACE_IN_SETTINGS);
    assert_eq!(test.viewer.take_actions(), [Action::PickPlace]);
    test.tap_control(Touch, CLOSE);

    let missing = Absence::Missing("/disk/Memories".into());
    test.shared.set_absence(Some(missing));
    for kind in [Touch, Mouse] {
        for (id, action) in [
            (FIND_LIBRARY, Action::PickPlace),
            (TRY_AGAIN, Action::FindPlace),
            (NEW_LIBRARY, Action::NewPlace),
        ] {
            test.frame();
            test.tap_control(kind, id);
            assert_eq!(test.viewer.take_actions(), [action]);
        }
    }
    // Nothing else can be reached, also with keys, in any window.
    for size in [[800.0, 600.0], [360.0, 640.0], [320.0, 320.0]] {
        test.viewer.resize(size, 1.0);
        for key in [Key::Settings, Key::Search, Key::Help, Key::Enter] {
            test.input(Input::Key(key));
        }
        test.rest();
        assert_eq!(test.viewer.targets().len(), 3, "{size:?}");
        for (id, rect) in test.viewer.targets() {
            let inside = rect.x >= 0.0 && rect.y >= 0.0;
            let inside = inside && rect.x + rect.w <= size[0] && rect.y + rect.h <= size[1];
            assert!(inside && rect.h >= 48.0, "{id} at {rect:?} in {size:?}");
        }
    }
    let copying = Absence::Copying("/other".into(), 0.5);
    test.shared.set_absence(Some(copying));
    test.rest();
    assert!(test.viewer.targets().is_empty());
    test.shared.set_absence(None);
    test.rest();
    assert!(test.viewer.target_rect(SETTINGS).is_some());
}

const HELP: u64 = 1110;
const HELP_CLOSE: u64 = 1111;

#[test]
fn a_panel_lists_all_shortcuts() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let gone = |t: &Test| t.viewer.target_rect(HELP_CLOSE).is_none();
    for kind in [None, Some(Touch), Some(Mouse)] {
        assert!(gone(&test));
        match kind {
            None => test.input(Input::Key(Key::Help)),
            Some(kind) => test.tap_control(kind, HELP),
        }
        test.rest();
        let close = test.viewer.target_rect(HELP_CLOSE).unwrap();
        assert!(close.x < 400.0, "at the left: {close:?}");
        // It scrolls, and what is behind it does not move.
        let (view, top) = (test.viewer.view(), test.pixels());
        test.input(Input::Wheel([200.0, 300.0], -3.0));
        test.rest();
        assert!(test.pixels() != top);
        assert_eq!(test.viewer.view(), view);
        match kind {
            None => test.input(Input::Key(Key::Help)),
            Some(kind) => test.tap_control(kind, HELP_CLOSE),
        }
        test.rest();
    }
    // Only one of the two panels at a time.
    test.input(Input::Key(Key::Help));
    test.rest();
    test.input(Input::Key(Key::Settings));
    test.rest();
    assert!(gone(&test) && test.viewer.target_rect(CLOSE).is_some());
    test.input(Input::Key(Key::Help));
    test.rest();
    assert!(!gone(&test) && test.viewer.target_rect(CLOSE).is_none());
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert!(gone(&test));
}

#[test]
fn a_search_shows_what_fits_while_it_is_typed() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let keyword = |test: &mut Test, i: usize, name: &str| {
        let at = test.viewer.photo_position(i);
        test.tap(Mouse, at);
        test.input(Input::Key(Key::Keywords));
        test.write(name);
        test.input(Input::Key(Key::Enter));
        let known = name.to_owned();
        test.until("the keyword", |t| {
            let words = t.viewer.scene().keywords(i);
            words.iter().any(|value| value.name == known)
        });
        test.input(Input::Key(Key::Escape));
        test.rest();
    };
    keyword(&mut test, 2, "Holiday");
    keyword(&mut test, 5, "Holiday");
    keyword(&mut test, 7, "Winter");
    test.input(Input::Key(Key::Home));
    test.rest();

    // Everything behind it gets darker, and there are examples.
    let before = test.pixels();
    test.input(Input::Key(Key::Search));
    test.rest();
    assert!(test.viewer.wants_text());
    let light = |pixels: &[u32]| -> u64 {
        let bytes = pixels.iter().flat_map(|p| p.to_le_bytes());
        bytes.map(u64::from).sum()
    };
    let corner = |pixels: &[u32]| pixels[5].to_le_bytes()[2];
    let dark = test.pixels();
    assert!(corner(&dark) < corner(&before) && light(&dark) != light(&before));
    // All of them find something in this library.
    test.until("examples", |t| t.there(ROWS));
    assert_eq!(test.shown(), 9);

    // With a letter too many, and not finished. What fits is shown at once.
    test.write("hollid");
    test.until("two", |t| t.shown() == 2);
    test.write("ay or winter");
    test.until("three", |t| t.shown() == 3);
    test.input(Input::Key(Key::Enter));
    test.rest();
    assert!(!test.viewer.wants_text());
    assert_eq!(test.shown(), 3, "it stays");
    // The button brings all back.
    test.tap_control(Touch, LEAVE_SEARCH);
    test.until("all", |t| t.shown() == 9);
    test.rest();
    assert!(test.viewer.target_rect(LEAVE_SEARCH).is_none());

    test.until("it is remembered", |t| {
        let first = t.viewer.examples().first();
        first.is_some_and(|first| first.text == "holliday or winter" && first.times == 1)
    });
    // What was searched for comes first. Escape closes the search and keeps what it found,
    // and only then brings back everything.
    test.tap_control(Touch, SEARCH);
    test.tap_control(Touch, ROWS);
    test.until("the same three", |t| t.shown() == 3);
    test.input(Input::Key(Key::Escape));
    test.rest();
    test.give_it_time();
    assert!(!test.viewer.wants_text());
    assert_eq!(test.shown(), 3, "it stays");
    assert!(test.there(LEAVE_SEARCH));
    test.input(Input::Key(Key::Escape));
    test.until("all again", |t| t.shown() == 9);
    test.rest();

    // Tab takes over a suggestion.
    test.tap_control(Mouse, SEARCH);
    test.write("win");
    test.until("one", |t| t.shown() == 1);
    test.input(Input::Key(Key::Tab(false)));
    test.input(Input::Key(Key::Enter));
    test.rest();
    test.until("the filter and the whole word", |t| {
        t.viewer.scene().search == "keyword:Winter "
    });
    assert_eq!(test.shown(), 1);

    // One term is taken away, and what is left stays.
    const TERMS: u64 = 1900;
    test.input(Input::Key(Key::Search));
    test.write("keyword:hol");
    test.until("both words", |t| t.shown() == 0);
    test.input(Input::Key(Key::Escape));
    test.rest();
    for (kind, text, count) in [(Touch, "keyword:hol", 2), (Mouse, "", 9)] {
        assert_eq!(test.there(TERMS + 1), count == 2);
        test.tap_control(kind, TERMS);
        test.until("without it", |t| {
            t.viewer.scene().search == text && t.shown() == count
        });
        test.rest();
    }
    assert!(!test.there(LEAVE_SEARCH) && !test.there(TERMS));

    // A mistake in a filter, and what there is for one.
    test.input(Input::Key(Key::Search));
    test.write("keywrd:");
    test.until("the news", |t| t.viewer.scene().search == "keywrd:");
    for _ in 0..20 {
        test.frame();
    }
    test.input(Input::Key(Key::Tab(false)));
    test.until("the right one", |t| t.viewer.scene().search == "keyword:");
    for _ in 0..20 {
        test.frame();
    }
    test.input(Input::Key(Key::Tab(false)));
    // The one that was searched for before, although others have more photos.
    test.until("a keyword", |t| {
        t.viewer.scene().search == "keyword:Winter "
    });
    test.until("one", |t| t.shown() == 1);
    test.write("not camera:x near:rome");
    for _ in 0..40 {
        test.frame();
    }
    test.input(Input::Key(Key::Escape));
    test.rest();
}

#[test]
fn a_search_becomes_a_group_that_fills_itself() {
    let Some(mut test) = Test::new() else { return };
    test.tap_control(Touch, SEARCH);
    test.write("stars>=4");
    test.until("nothing yet", |t| t.shown() == 0);
    test.rest();
    // "Nothing found", then the button to save it.
    test.tap_control(Touch, ROWS + 1);
    test.write("Best");
    test.input(Input::Key(Key::Enter));
    test.rest();
    test.input(Input::Key(Key::Escape));
    test.until("all", |t| t.shown() == 9);
    test.quiet();
    let mut new = test.shared.preferences().clone();
    new.criteria = vec![Criterion::Field(fields::GROUP)];
    test.shared.change_preferences(new);
    test.until("the grouping", |t| t.viewer.scene().criteria.len() == 1);
    assert_eq!(test.groups(), [("No group".to_owned(), 9)]);
    test.input(Input::Key(Key::Home));
    test.rest();
    let at = test.viewer.photo_position(3);
    test.tap(Mouse, at);
    test.input(Input::Key(Key::Digit(5)));
    test.until("the group", |t| t.groups().len() == 2);
    assert_eq!(test.groups()[0], ("Best".to_owned(), 1));
}

#[test]
fn photos_are_picked_and_rejected() {
    let Some(mut test) = Test::new() else { return };
    let photo = test.viewer.scene().photo_id(2);
    let flag = move |t: &Test| {
        let mark = t.viewer.scene().marks.get(&photo);
        mark.and_then(|mark| mark.picked)
    };
    for kind in [Touch, Mouse] {
        for (button, expected) in [(PICK, Some(true)), (REJECT, Some(false)), (REJECT, None)] {
            test.menu(kind, test.viewer.photo_position(2));
            test.tap_control(kind, button);
            test.until("the flag", |t| flag(t) == expected);
        }
    }
    // One key each, and on to the next photo.
    test.double_tap(Mouse, test.viewer.photo_position(2));
    let open = test.viewer.focused().unwrap();
    test.input(Input::Key(Key::Flag(false)));
    assert_eq!(test.viewer.focused(), Some(open + 1));
    test.input(Input::Key(Key::Flag(true)));
    assert_eq!(test.viewer.focused(), Some(open + 2));
    test.until("both", |t| t.viewer.scene().marks.len() == 2);
    // Those that were rejected, together.
    test.input(Input::Key(Key::Home));
    test.rest();
    test.input(Input::Key(Key::Search));
    test.write("is:rejected");
    test.until("one", |t| t.shown() == 1);
    assert_eq!(test.viewer.scene().photo_id(0), photo);
}

#[test]
fn many_photos_are_chosen_by_drawing_around_them() {
    let Some(mut test) = Test::new() else { return };
    for kind in [Touch, Mouse] {
        test.tap_control(kind, SELECT);
        let view = test.viewer.view();
        // Around the left half.
        let line = [[20.0, 130.0], [400.0, 130.0], [400.0, 580.0], [20.0, 580.0]];
        let inside: Vec<usize> = (0..9)
            .filter(|&i| {
                let [x, y] = test.viewer.photo_position(i);
                x < 396.0 && (134.0..576.0).contains(&y)
            })
            .collect();
        assert!((1..9).contains(&inside.len()), "{inside:?}");
        test.input(Input::Down(kind, 7, line[0]));
        for pair in line.windows(2) {
            for step in 1..=20 {
                let share = step as f32 / 20.0;
                let at = |i: usize| pair[0][i] + (pair[1][i] - pair[0][i]) * share;
                test.input(Input::Move(kind, 7, [at(0), at(1)]));
            }
        }
        test.input(Input::Up(kind, 7, line[3]));
        test.rest();
        assert_eq!(test.viewer.view(), view, "nothing moves");
        let chosen = test.viewer.chosen();
        let ids = |t: &Test, some: &[usize]| -> Vec<_> {
            let mut ids: Vec<_> = some.iter().map(|i| t.viewer.scene().photo_id(*i)).collect();
            ids.sort_unstable();
            ids
        };
        assert_eq!(chosen, ids(&test, &inside), "{kind:?}");
        // A tap adds one more, and another takes it away.
        let other = (0..9).find(|i| !inside.contains(i)).unwrap();
        test.tap(kind, test.viewer.photo_position(other));
        assert_eq!(test.viewer.chosen().len(), inside.len() + 1);
        test.tap(kind, test.viewer.photo_position(other));

        // Everything acts on all of them.
        test.tap_control(kind, CHOSEN);
        test.tap_control(kind, STARS + 2);
        let count = inside.len();
        test.until("stars", |t| t.viewer.scene().marks.len() == count);
        test.input(Input::Key(Key::Digit(0)));
        test.until("no stars", |t| {
            let marks = &t.viewer.scene().marks;
            marks.values().all(|mark| mark.stars == 0)
        });
        // And Escape ends it.
        test.input(Input::Key(Key::Escape));
        test.rest();
        assert!(test.viewer.chosen().is_empty());
        assert!(test.viewer.target_rect(CHOSEN).is_none());
    }
}

const PHOTO_TAB: u64 = 908;
const GROUP_TAB: u64 = 909;
const TABS: u64 = 4000;
const CLOSE_TAB: u64 = 3999;

#[test]
fn views_open_as_tabs_with_a_bar_to_switch() {
    let Some(mut test) = Test::new() else { return };
    let at = test.viewer.photo_position(2);
    // A phone has no other windows.
    test.viewer.allow_windows(false);
    test.menu(Touch, at);
    assert!(test.viewer.target_rect(MENU_PHOTO_WINDOW).is_none());
    assert!(test.viewer.target_rect(GROUP_TAB).is_some());
    let entry = test.center(PHOTO_TAB);
    test.input(Input::Down(Touch, 7, entry));
    test.input(Input::Up(Touch, 7, entry));
    test.frame();
    let actions = test.viewer.take_actions();
    let [Action::OpenTab(id, title)] = &actions[..] else {
        panic!("expected a new tab, not {actions:?}");
    };
    let mut tab = Viewer::with_id(&test.shared, *id, SIZE.map(|side| side as f32), 1.0);
    let titles = ["Library", title];
    test.viewer.set_tabs(&titles, 0);
    tab.set_tabs(&titles, 1);
    test.windows.push(tab);
    test.until("the photo", |t| t.windows[0].scene().base.len() == 1);
    test.rest();

    // The library cannot be closed, and says nothing about it.
    assert!(test.viewer.target_rect(CLOSE_TAB).is_none());
    test.tap_control(Touch, TABS + 1);
    assert_eq!(test.viewer.take_actions(), [Action::SelectTab(1)]);
    test.input(Input::Key(Key::NextTab(false)));
    assert_eq!(test.viewer.take_actions(), [Action::SelectTab(1)]);
    let close = test.windows[0].target_rect(CLOSE_TAB).unwrap();
    assert!(close.w >= 48.0 && close.h >= 48.0);
    for input in [
        Input::Down(Touch, 7, close.center()),
        Input::Up(Touch, 7, close.center()),
    ] {
        test.windows[0].input(&mut test.shared, input);
    }
    test.frame();
    assert_eq!(test.windows[0].take_actions(), [Action::CloseTab(1)]);

    // With the last tab the bar goes, too.
    test.viewer.set_tabs(&["Library"], 0);
    test.rest();
    assert!(test.viewer.target_rect(TABS).is_none());
}

#[test]
fn backups_are_made_and_restored_from_the_settings() {
    const NOW: u64 = 70;
    const FILE: u64 = 71;
    const FOLDER: u64 = 72;
    const RESTORE: u64 = 1 << 23;
    const YES: u64 = 3011;
    let Some(mut test) = Test::new() else { return };
    let second = test.photos.with_file_name("second");
    test.input(Input::Key(Key::Settings));
    test.rest();
    test.tap_control(Touch, FOLDER);
    assert_eq!(test.viewer.take_actions(), [Action::PickBackupFolder]);
    test.shared.backup_picked(Some(second.clone()));
    test.until("a backup", |t| t.titles().contains(&"Backup made"));
    assert_eq!(std::fs::read_dir(&second).unwrap().count(), 1);
    test.tap_control(Mouse, FOLDER);
    assert_eq!(test.shared.preferences().backup, None);
    test.quiet();
    test.tap_control(Touch, NOW);
    test.until("another one", |t| t.titles().contains(&"Backup made"));
    assert_eq!(std::fs::read_dir(&second).unwrap().count(), 1);
    test.tap_control(Mouse, FILE);
    assert_eq!(test.viewer.take_actions(), [Action::PickBackup]);

    // Asks first.
    test.tap_control(Touch, RESTORE);
    assert!(test.viewer.take_actions().is_empty());
    test.tap_control(Touch, YES);
    let [Action::Restore(path)] = &test.viewer.take_actions()[..] else {
        panic!("nothing is restored");
    };
    assert!(path.exists());
}

/// The levels belong to the whole process, so this is the only test that changes them.
#[test]
fn the_log_has_two_levels() {
    use memories_log::{levels, LevelFilter, Levels};
    const LOG: u64 = 56;
    let Some(mut test) = Test::new() else { return };
    test.input(Input::Key(Key::Settings));
    test.rest();
    test.reveal(LOG + 1);
    let rect = test.viewer.target_rect(LOG + 1).unwrap();
    // The right end is everything.
    test.tap(Touch, [rect.x + rect.w - 2.0, rect.center()[1]]);
    let (console, file) = (LevelFilter::Off, LevelFilter::Trace);
    assert_eq!(levels(), Levels { console, file });
    assert_eq!(test.shared.preferences().log, levels());
    let rect = test.viewer.target_rect(LOG).unwrap();
    test.tap(Mouse, rect.center());
    assert!(levels().console > LevelFilter::Off && levels().file == file);
    for _ in 0..2 {
        test.input(Input::Key(Key::Undo));
        test.rest();
    }
    test.until("both off", |_| levels() == Levels::OFF);
}

/// The recorder belongs to the whole process, so this is the only test that uses it.
#[test]
fn the_speed_is_recorded_and_saved() {
    const RECORD: u64 = 48;
    let Some(mut test) = Test::new() else { return };
    let folder = test._dir.path().join("data").join("profiles");
    // Once with F4, once with a finger.
    for (number, key) in [(1, true), (2, false)] {
        if key {
            test.input(Input::Key(Key::Profile));
            test.until("a notice", |t| t.titles().contains(&"Recording the speed"));
            test.input(Input::Key(Key::Rescan));
            test.frame();
            test.input(Input::Key(Key::Profile));
        } else {
            test.input(Input::Key(Key::Settings));
            test.rest();
            test.tap_control(Touch, RECORD);
            test.until("a notice", |t| t.titles().contains(&"Recording the speed"));
            test.input(Input::Key(Key::Rescan));
            test.tap_control(Touch, RECORD);
        }
        test.until("the file", |t| t.titles().contains(&"Recording saved"));
        let file = folder.join(format!("profile-{number}.json"));
        let path = file.display().to_string();
        assert!(test.shared.notices().any(|n| n.note == path), "{path}");
        let trace = std::fs::read_to_string(&file).unwrap();
        for part in ["frame", "frame: plan", "take news", "engine: command"] {
            assert!(trace.contains(&format!("{{\"name\":\"{part}\"")), "{part}");
        }
        // It may be sent to somebody.
        assert!(!trace.contains(".jpg") && !trace.contains("photos/"));
        assert!(file.with_extension("txt").exists());
    }
}

#[test]
fn the_debug_overlay_measures_only_while_it_is_on() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    // The photos drift otherwise, and so do the pixels around them.
    test.tap_control(Mouse, SETTINGS);
    test.tap_control(Mouse, MOTION);
    test.tap_control(Mouse, CLOSE);
    let plain = test.pixels();
    assert_eq!(test.shared.measurements(), None);
    assert_eq!(test.viewer.overlay_rect(), None);

    test.input(Input::Key(Key::Debug));
    assert!(test.shared.is_measuring());
    test.until("two measurements", |t| !t.shared.is_measuring());
    test.rest();
    // In the lower left corner, but clear of the line with the photo's text.
    let rect = test.viewer.overlay_rect().unwrap();
    assert_eq!(rect.x, 12.0);
    assert!(rect.y > 60.0 && rect.x + rect.w < 400.0, "{rect:?}");
    assert_eq!(rect.y + rect.h, 600.0 - 12.0 - 40.0 - 12.0);
    let line = (SIZE[0] * 4).next_multiple_of(256) as usize / 4;
    let pixel = |all: &[u32], x: f32, y: f32| all[y as usize * line + x as usize];
    let with = test.pixels();
    let [x, y] = rect.center();
    for at in [[rect.x + 5.0, rect.y + 20.0], [x, rect.y + rect.h - 3.0]] {
        let [before, after] = [&plain, &with].map(|all| pixel(all, at[0], at[1]));
        assert_ne!(before, after, "nothing drawn at {at:?}");
    }
    assert_eq!(pixel(&plain, 790.0, 590.0), pixel(&with, 790.0, 590.0));

    // It asks for no frames, and does not keep the pointer from the photos.
    assert!(!test.frame());
    let before = test.viewer.view();
    test.input(Input::Wheel([x, y], 1.0));
    test.rest();
    assert!(test.viewer.view().zoom > before.zoom);
    test.input(Input::Down(Mouse, 7, [x, y]));
    test.input(Input::Move(Mouse, 7, [x + 40.0, y]));
    assert_ne!(test.viewer.view().x, before.x);
    test.input(Input::Up(Mouse, 7, [x + 40.0, y]));
    test.rest();

    // Nor does it measure while no window can be seen.
    test.shared.set_hidden(true);
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(1500) {
        test.frame();
    }
    assert_eq!(test.shared.measurements(), Some(0));
    test.shared.set_hidden(false);
    test.until("measuring again", |t| !t.shared.is_measuring());

    // The same key turns it off, and then nothing is measured any more.
    test.input(Input::Key(Key::Debug));
    test.frame();
    assert_eq!(test.shared.measurements(), None);
    assert_eq!(test.viewer.overlay_rect(), None);

    // The switch in the settings does the same, for those without a keyboard.
    for kind in [Touch, Mouse] {
        test.tap_control(kind, SETTINGS);
        // It is at the end of the panel, which is taller than the window.
        test.input(Input::Wheel([700.0, 300.0], -100.0));
        test.rest();
        test.tap_control(kind, OVERLAY);
        assert!(test.shared.measurements().is_some(), "{kind:?}");
        test.tap_control(kind, OVERLAY);
        assert_eq!(test.shared.measurements(), None);
        test.tap_control(kind, CLOSE);
    }
}

#[test]
fn the_debug_overlay_draws_what_was_measured() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    // Alone, so that nothing shines through.
    test.input(Input::Wheel([400.0, 300.0], -40.0));
    test.rest();
    test.input(Input::Key(Key::Debug));
    let gpu = |name: &str, load, memory_total| GpuLoad {
        name: name.into(),
        load,
        memory_used: Some(1 << 30),
        memory_total,
    };
    let stats = Stats {
        threads: Some(59),
        memory: Some(Memory {
            total: 32 << 30,
            available: 8 << 30,
            app: 8 << 30,
        }),
        gpus: vec![
            gpu(
                "NVIDIA GeForce RTX 4070 Laptop GPU",
                Some(0.5),
                Some(8 << 30),
            ),
            gpu("Intel(R) Iris(R) Xe Graphics", None, None),
        ],
        disk: Some(Transfer {
            read: 1.5e9,
            write: 2e6,
        }),
        last_original: Some((123.4, 6000, 4000)),
        ..Default::default()
    };
    // The engine measures as well, but its news are not taken in between.
    test.shared.give_measurement(stats.clone(), test.now);
    test.shared.give_measurement(stats, test.now + 1.0);
    let view = test.texture.create_view(&Default::default());
    test.viewer.frame(&mut test.shared, &view, test.now);
    let rect = test.viewer.overlay_rect().unwrap();
    let pixels = test.pixels();
    let line = (SIZE[0] * 4).next_multiple_of(256) as usize / 4;
    let at = |x: f32, y: f32| pixels[(rect.y + y) as usize * line + (rect.x + x) as usize];
    // The pie, from the top on: a quarter for the app, two for others, one free.
    let slice = |turn: f32| {
        let (sin, cos) = (turn * std::f32::consts::TAU).sin_cos();
        at(39.0 + 15.0 * sin, 39.0 - 15.0 * cos)
    };
    // Its colors are those of the squares beside the names.
    let near = |a: u32, b: u32| {
        let pairs = a.to_le_bytes().into_iter().zip(b.to_le_bytes());
        pairs.map(|(a, b)| a.abs_diff(b)).max().unwrap() <= 4
    };
    for (row, turns) in [&[0.03, 0.12, 0.22][..], &[0.28, 0.5, 0.72], &[0.78, 0.97]]
        .iter()
        .enumerate()
    {
        let legend = at(82.0, 21.0 + 18.0 * row as f32);
        for turn in *turns {
            assert!(near(slice(*turn), legend), "{row}: {turn}");
        }
    }
    let colors = [0.12, 0.5, 0.9].map(slice);
    assert!(!near(colors[0], colors[1]) && !near(colors[1], colors[2]));
    // The bar of the first GPU is half full, and that of the second is empty.
    let bar = 12.0 + 54.0 + 8.0 + 36.0 + 8.0 + 18.0 + 2.5;
    assert!(near(at(100.0, bar), colors[0]), "filled");
    assert!(!near(at(200.0, bar), colors[0]), "not filled");
    assert!(!near(at(20.0, bar + 49.0), colors[0]), "not reported");
}

#[test]
fn the_debug_overlay_fits_into_small_windows() {
    let Some(mut test) = Test::new() else { return };
    test.input(Input::Key(Key::Debug));
    test.until("two measurements", |t| !t.shared.is_measuring());
    for size in [[320.0, 600.0], [800.0, 300.0], [200.0, 130.0]] {
        test.viewer.resize(size, 1.0);
        test.frame();
        let rect = test.viewer.overlay_rect().unwrap();
        assert!(rect.x + rect.w <= size[0], "{rect:?} in {size:?}");
        assert!(
            rect.y >= 0.0 && rect.y + rect.h <= size[1],
            "{rect:?} in {size:?}"
        );
    }
}

#[test]
fn controls_stay_clear_of_what_a_phone_covers() {
    let Some(mut test) = Test::new() else { return };
    let insets = [30.0, 90.0, 20.0, 40.0];
    test.viewer.set_insets(insets);
    test.viewer
        .set_tabs(&["Library", "Rome", "Oslo", "Paris"], 2);
    test.shared.report_problem("The disk is full");
    test.rest();
    let [w, h] = SIZE.map(|side| side as f32);
    let check = |test: &Test, ids: &[u64]| {
        for id in ids {
            let rect = test.viewer.target_rect(*id);
            let r = rect.unwrap_or_else(|| panic!("control {id} is not there"));
            let inside = r.x >= insets[0] && r.y >= insets[1];
            let inside = inside && r.x + r.w <= w - insets[2] && r.y + r.h <= h - insets[3];
            assert!(inside, "{id}: {r:?}");
        }
    };
    check(
        &test,
        &[900, 901, 902, TABS, TABS + 2, CLOSE_TAB, test.card()],
    );
    let free = |at: &Point| at[0] < 380.0 && (200.0..420.0).contains(&at[1]);
    let mut places = (0..9).map(|i| test.viewer.photo_position(i));
    let at = places.find(free).expect("a photo beside all controls");
    test.menu(Touch, at);
    check(&test, &[MENU_PHOTO, GROUP_TAB, ASSIGN_GROUP]);
    test.tap_control(Touch, ASSIGN_PHOTO);
    check(&test, &[PICKER_KEYS, PICKER_KEYS + 38]);
    test.input(Input::Key(Key::Escape));
    test.rest();
    test.tap_control(Touch, SETTINGS);
    test.input(Input::Wheel([600.0, 300.0], -7.0));
    test.rest();
    check(&test, &[CLOSE, MOTION]);
}

/// Identifiers from welcome.rs and bring.rs.
const WELCOME_FOLDER: u64 = 903;
const WELCOME_IMPORT: u64 = 905;
const WELCOME_DONE: u64 = 906;
const WELCOME_LIGHTROOM: u64 = 907;
const SETUP: u64 = 33;
const IMPORT: u64 = 53;
const BRING_CLOSE: u64 = 3200;
const REFERENCE: u64 = 3201;
const COPY: u64 = 3202;
const MOVE: u64 = 3203;
const PLACE: u64 = 3204;

#[test]
fn a_new_user_is_welcomed_until_there_is_a_folder() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let gone = |t: &Test, id| t.viewer.target_rect(id).is_none();
    assert!(gone(&test, WELCOME_FOLDER) && gone(&test, WELCOME_IMPORT));
    let folder = test.shared.folders()[0].id;
    test.tap_control(Touch, SETTINGS);
    for id in [FOLDERS + 1, ROWS + 1] {
        // The buttons are further down.
        test.input(Input::Wheel([700.0, 300.0], -20.0));
        test.rest();
        test.tap_control(Touch, id);
    }
    test.until("no folder", |t| t.shared.folders().is_empty());
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert_eq!(test.viewer.scene().snapshot.folder(folder), None);
    // Before anything else, what the author promises. Nothing of it is cut off anywhere.
    assert!(gone(&test, WELCOME_FOLDER) && gone(&test, WELCOME_IMPORT));
    test.read_promise(Touch);
    for kind in [Touch, Mouse] {
        test.tap_control(kind, WELCOME_FOLDER);
        test.tap_control(kind, WELCOME_IMPORT);
        test.tap_control(kind, WELCOME_LIGHTROOM);
        let wanted = [
            Action::PickFolder(None),
            Action::PickImport,
            Action::PickLightroom,
        ];
        assert_eq!(test.viewer.take_actions(), wanted);
    }
    // On a phone there is less room.
    for size in [[360.0, 640.0], [640.0, 360.0], [320.0, 320.0]] {
        test.viewer.resize(size, 1.0);
        test.rest();
        for id in [WELCOME_FOLDER, WELCOME_IMPORT, WELCOME_LIGHTROOM] {
            let rect = test.viewer.target_rect(id).unwrap();
            assert!(rect.x >= 0.0 && rect.x + rect.w <= size[0], "{size:?}");
            assert!(rect.y >= 0.0 && rect.y + rect.h <= size[1], "{size:?}");
        }
    }
}

#[test]
fn dropped_files_are_shown_copied_or_moved() {
    let Some(mut test) = Test::new() else { return };
    let library = test.photos.with_file_name("library");
    let new = test.photos.with_file_name("new");
    std::fs::create_dir(&new).unwrap();
    let file = |i: u64| {
        let path = new.join(format!("{i}.jpg"));
        let seed = 60 + i;
        let photo = jpeg(&JpegSpec {
            seed,
            ..Default::default()
        });
        std::fs::write(&path, photo).unwrap();
        path
    };
    let files: Vec<_> = (0..4).map(file).collect();
    test.shared.library_picked(library.clone());

    // Nothing happens before the user has chosen.
    test.viewer.set_hovering(true);
    test.rest();
    test.viewer.dropped(vec![files[0].clone()]);
    test.rest();
    test.tap(Touch, [10.0, 590.0]);
    assert!(test.viewer.target_rect(REFERENCE).is_none(), "closed");
    test.viewer.dropped(vec![files[0].clone()]);
    test.rest();
    test.tap_control(Mouse, BRING_CLOSE);
    assert!(test.viewer.target_rect(REFERENCE).is_none(), "closed");
    test.viewer.dropped(vec![files[0].clone()]);
    test.rest();
    test.tap_control(Touch, PLACE);
    assert_eq!(test.viewer.take_actions(), [Action::PickLibrary]);
    assert!(!library.exists());

    test.tap_control(Touch, REFERENCE);
    test.until("the first", |t| t.viewer.scene().base.len() == 10);
    // Two at once, and one that arrives a moment later.
    test.viewer.dropped(vec![files[1].clone()]);
    test.rest();
    test.viewer.dropped(vec![files[2].clone()]);
    test.rest();
    test.tap_control(Mouse, COPY);
    let copied = "2 photos copied into the library";
    test.until("copying", |t| t.titles().contains(&copied));
    test.until("both", |t| t.viewer.scene().base.len() == 12);
    assert!(files.iter().all(|file| file.exists()));
    // Single files are in a folder of their day.
    let dated = |name: &str| {
        let folders = |folder: &Path| -> Vec<std::path::PathBuf> {
            let entries = std::fs::read_dir(folder).unwrap().flatten();
            entries
                .map(|entry| entry.path())
                .filter(|path| path.is_dir())
                .collect()
        };
        let years = folders(&library).into_iter();
        years
            .flat_map(|year| folders(&year))
            .any(|day| day.join(name).exists())
    };
    assert!(dated("1.jpg") && dated("2.jpg"));

    test.viewer.dropped(vec![files[3].clone()]);
    test.rest();
    test.tap_control(Touch, MOVE);
    let moved = "1 photo moved into the library";
    test.until("moving", |t| t.titles().contains(&moved));
    test.until("the last", |t| t.viewer.scene().base.len() == 13);
    assert!(!files[3].exists() && dated("3.jpg"));

    // The same without dropping anything, for fingers.
    test.tap_control(Touch, SETTINGS);
    test.input(Input::Wheel([700.0, 300.0], -20.0));
    test.rest();
    test.tap_control(Touch, IMPORT);
    assert_eq!(test.viewer.take_actions(), [Action::PickImport]);
}

#[test]
fn a_lightroom_catalog_is_imported_once_or_linked() {
    const LIGHTROOM: u64 = 54;
    const ONCE: u64 = 3201;
    const LINK: u64 = 3202;
    const LINKED: u64 = 1 << 22;
    let Some(mut test) = Test::new() else { return };
    let catalog = test.photos.with_file_name("My photos.lrcat");
    let sample = Sample::new(&catalog);
    sample.root(1, &format!("{}/", test.photos.display()), None);
    sample.photo(10, 1, "", "3", "jpg", "rating = 5");
    sample.photo(11, 1, "", "4", "jpg", "pick = 1");
    drop(sample);
    let has = |t: &Test, name: &str| {
        let mut values = t.viewer.scene().snapshot.fields.values.iter();
        values.any(|v| v.name == name && v.photos.len() == 1)
    };
    for (kind, choice) in [(Touch, ONCE), (Mouse, LINK)] {
        test.tap_control(kind, SETTINGS);
        test.tap_control(kind, LIGHTROOM);
        assert_eq!(test.viewer.take_actions(), [Action::PickLightroom]);
        test.viewer.dropped(vec![catalog.clone()]);
        test.rest();
        for gone in [MOVE, PLACE] {
            assert!(test.viewer.target_rect(gone).is_none(), "is about files");
        }
        test.tap_control(kind, choice);
        test.until("the end", |t| {
            t.titles().contains(&"Lightroom catalog imported")
        });
        test.until("stars", |t| has(t, "★★★★★") && has(t, "Picked"));
    }
    test.tap_control(Mouse, SETTINGS);
    // The stars are from the first import, so the second one may still be running.
    test.until("the link", |t| t.viewer.target_rect(LINKED).is_some());
    // The settings are still sliding in.
    test.rest();
    test.tap_control(Mouse, LINKED);
    test.until("no link", |t| t.viewer.target_rect(LINKED).is_none());
    assert!(has(&test, "★★★★★"));

    // With files beside it, the question is about those.
    test.viewer.dropped(vec![catalog, test.photos.clone()]);
    test.rest();
    assert!(test.viewer.target_rect(MOVE).is_some());
}

impl Test {
    /// A frame without the engine's news: nothing that is asked for arrives, so
    /// that the test decides what does.
    fn unheard(&mut self) {
        self.now += self.step;
        let view = self.texture.create_view(&Default::default());
        self.viewer.frame(&mut self.shared, &view, self.now);
        let _ = self.gpu.device.poll(wgpu::PollType::wait_indefinitely());
    }

    /// Longest side of a photo on screen.
    fn longest(&self, index: usize) -> f64 {
        let photo = &self.viewer.scene().base[index];
        photo.width.max(photo.height) as f64 * self.viewer.view().zoom
    }

    /// Sizes of the originals asked for, of one photo.
    fn asked(&self, index: usize) -> Vec<u32> {
        let photo = self.viewer.scene().photo_id(index);
        let asked = self.shared.originals_asked().into_iter();
        asked.filter(|a| a.0 == photo).map(|a| a.1).collect()
    }

    fn wheel(&mut self, index: usize, notches: f32) {
        let at = self.viewer.photo_position(index);
        self.input(Input::Wheel(at, notches));
    }

    /// An original of one of the photos, as if it had been decoded.
    fn give(&mut self, index: usize, width: u32, full: bool) {
        let photo = self.viewer.scene().photo_id(index);
        let height = width * 2 / 3;
        self.shared.give_original(Original {
            key: 0,
            photo,
            width,
            height,
            orientation: 1,
            rgba: vec![200; (width * height * 4) as usize],
            full,
            substitute: false,
        });
    }
}

/// One swipe leads to the photo at most, the next one to its own pixels, and then further.
#[test]
fn a_quick_zoom_ends_when_the_photo_fills_the_window() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let sides = |t: &Test| {
        let base = &t.viewer.scene().base[4];
        [base.width, base.height].map(|side| side * t.viewer.view().zoom as f32)
    };
    for kind in ["wheel", "trackpad", "fingers"] {
        test.input(Input::Key(Key::Home));
        test.rest();
        let at = test.viewer.photo_position(4);
        let turn = |t: &mut Test, frames: usize| {
            match kind {
                "wheel" => t.input(Input::Wheel(at, 1.0)),
                "trackpad" => t.input(Input::Magnify(at, 1.2)),
                _ => {
                    // Two fingers that move apart, without letting go.
                    let [x, y] = at;
                    if t.apart == 0.0 {
                        t.input(Input::Down(Touch, 1, [x - 10.0, y]));
                        t.input(Input::Down(Touch, 2, [x + 10.0, y]));
                        t.apart = 10.0;
                    }
                    t.apart = (t.apart * 1.2).min(390.0);
                    t.input(Input::Move(Touch, 1, [x - t.apart, y]));
                    t.input(Input::Move(Touch, 2, [x + t.apart, y]));
                }
            }
            (0..frames).for_each(|_| {
                t.frame();
            });
        };
        for _ in 0..40 {
            turn(&mut test, 2);
        }
        if kind == "fingers" {
            for (id, side) in [(1, -390.0), (2, 390.0)] {
                test.input(Input::Up(Touch, id, [at[0] + side, at[1]]));
            }
            test.apart = 0.0;
        }
        (0..60).for_each(|_| {
            test.frame();
        });
        test.picture(kind);
        let [w, h] = sides(&test);
        let [x, y] = test.viewer.photo_position(4);
        assert!(w > 0.7 * 800.0 || h > 0.7 * 600.0, "{kind}: {w} {h}");
        let edges = [
            x - w / 2.0,
            y - h / 2.0,
            800.0 - x - w / 2.0,
            600.0 - y - h / 2.0,
        ];
        assert!(edges.iter().all(|edge| *edge > 0.0), "{kind}: {edges:?}");
        if kind == "fingers" {
            // The next pinches lead further, however long the fingers rest on the way.
            for expected in [900.0, 900.0 * 8.0] {
                for i in 0..20 {
                    turn(&mut test, if i == 12 { 40 } else { 2 });
                }
                for (id, side) in [(1, -390.0), (2, 390.0)] {
                    test.input(Input::Up(Touch, id, [at[0] + side, at[1]]));
                }
                test.apart = 0.0;
                (0..60).for_each(|_| {
                    test.frame();
                });
                let [w, _] = sides(&test);
                assert!((w - expected).abs() < 2.0, "{kind}: {w} and not {expected}");
            }
            continue;
        }
        let clear = edges[1] > 59.0 && edges[3] > 59.0;
        assert!(clear, "{kind}: not clear of the buttons: {edges:?}");
        // After a moment, to its own 900 pixels, and then far beyond.
        for (expected, turns) in [(900.0, 40), (900.0 * 8.0, 40)] {
            for _ in 0..turns {
                turn(&mut test, 2);
            }
            (0..60).for_each(|_| {
                test.frame();
            });
            let [w, _] = sides(&test);
            assert!((w - expected).abs() < 2.0, "{kind}: {w} and not {expected}");
        }
        // It says what this photo is, without being opened, and not from far away.
        assert!(test.viewer.focused().is_none());
        assert!(test.viewer.described().unwrap().contains("900 × 600"));
        test.input(Input::Key(Key::Home));
        test.rest();
        assert_eq!(test.viewer.described(), None);
        // A small swipe is a small zoom, and does not lead to a stop.
        test.input(Input::Key(Key::Home));
        test.rest();
        let [before, _] = sides(&test);
        (0..2).for_each(|_| turn(&mut test, 2));
        test.rest();
        let grown = sides(&test)[0] / before;
        assert!((1.3..1.8).contains(&grown), "{kind}: {grown}");
        // Slow swipes with a trembling hand lead to the same places.
        test.input(Input::Key(Key::Home));
        test.rest();
        let mut met = Vec::new();
        for _ in 0..12 {
            for i in 0..5 {
                match kind {
                    _ if i != 3 => turn(&mut test, 4),
                    "wheel" => test.input(Input::Wheel(at, -0.1)),
                    _ => test.input(Input::Magnify(at, 0.98)),
                }
            }
            (0..30).for_each(|_| {
                test.frame();
            });
            met.push(sides(&test)[0].round());
        }
        let fit = met.iter().position(|side| (*side - w).abs() < 3.0);
        let fit = fit.unwrap_or_else(|| panic!("{kind}: not at {w}: {met:?}"));
        assert!((met[fit + 1] - 900.0).abs() < 3.0, "{kind}: {met:?}");
        assert!(met[fit + 2] > 1200.0, "{kind}: {met:?}");
        assert!(met[11] > 5000.0, "{kind}: stuck, {met:?}");
    }
}

/// How photos are grouped is beside the search, and what is shown below that.
#[test]
fn what_to_show_is_below_the_groups_and_both_are_beside_the_search() {
    /// From finder.rs in `ui`.
    const STARS: u64 = 1130;
    const GROUPS: u64 = 10;
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let [w, h] = SIZE.map(|side| side as f32);
    for scale in [0.5, 1.0] {
        test.viewer.resize([w, h], scale);
        test.input(Input::Key(Key::Search));
        test.rest();
        let place = |id| test.viewer.target_rect(id).unwrap();
        let (stars, groups) = (place(STARS), place(GROUPS));
        assert!(stars.x > w / 2.0 && groups.x > w / 2.0);
        assert!(stars.y > groups.y, "the groups are above");
        test.input(Input::Key(Key::Escape));
        test.rest();
    }
}

/// From menu.rs in `ui`.
const COPY_FILES: u64 = 1737;
const COPY_JPEG: u64 = 1738;
const FILES: u64 = 1760;

#[test]
fn files_are_copied_to_the_clipboard() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let copied = |t: &mut Test| -> Vec<std::path::PathBuf> {
        let start = Instant::now();
        loop {
            match t.viewer.take_actions().pop() {
                Some(Action::CopyFiles(files, _)) => return files,
                Some(other) => panic!("{other:?}"),
                None => t.frame(),
            };
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    // One file: at once.
    let at = test.viewer.photo_position(4);
    test.input(Input::Secondary(at));
    test.rest();
    test.tap_control(Mouse, COPY_FILES);
    let one = copied(&mut test);
    assert!(one.len() == 1 && one[0].is_file(), "{one:?}");

    // Keys do the same for the photo that is selected.
    for key in [Key::CopyFile, Key::CopyJpeg] {
        test.input(Input::Key(Key::Home));
        test.rest();
        test.tap(Mouse, test.viewer.photo_position(4));
        test.rest();
        test.input(Input::Key(key));
        let by_key = copied(&mut test);
        assert_eq!(by_key.len(), 1, "{by_key:?}");
    }
    test.input(Input::Key(Key::Home));
    test.rest();

    // Others can be converted, in the same line of the menu.
    test.input(Input::Secondary(at));
    test.rest();
    assert!(!test.there(COPY_JPEG), "it is one");
    test.input(Input::Key(Key::Escape));
    test.rest();
    let mut image = memories_codec::image::Image::new(300, 200);
    image.rgb.fill(90);
    let png = memories_codec::encode::png(&image).unwrap();
    std::fs::write(test.photos.join("other.png"), png).unwrap();
    test.input(Input::Key(Key::Rescan));
    test.until("the PNG", |t| {
        t.viewer.scene().base.len() == 10 && t.shared.progress().is_idle()
    });
    test.quiet();
    test.rest();
    let scene = test.viewer.scene();
    let index = (0..10).find(|i| scene.kinds(*i) == ["PNG"]).unwrap();
    for (kind, id, name) in [
        (Touch, COPY_JPEG, "other.jpg"),
        (Mouse, COPY_FILES, "other.png"),
    ] {
        // No card about the last copy lies on the photo.
        test.quiet();
        test.input(Input::Secondary(test.viewer.photo_position(index)));
        test.rest();
        test.picture("pair");
        let [left, right] = [COPY_FILES, COPY_JPEG].map(|id| test.viewer.target_rect(id).unwrap());
        assert!(left.y == right.y && left.x + left.w < right.x);
        assert!([left, right].iter().all(|r| r.w >= 47.9 && r.h >= 47.9));
        test.tap_control(kind, id);
        let files = copied(&mut test);
        assert!(files.len() == 1 && files[0].ends_with(name), "{files:?}");
        test.rest();
    }

    // A copy of it in another folder, so another menu asks which.
    std::fs::create_dir(test.photos.join("Backup")).unwrap();
    let copy = test.photos.join("Backup").join(one[0].file_name().unwrap());
    std::fs::copy(&one[0], &copy).unwrap();
    test.input(Input::Key(Key::Rescan));
    let both = |t: &Test| {
        let scene = t.viewer.scene();
        (0..scene.base.len()).find(|i| scene.copies_of(*i).len() == 2)
    };
    test.until("the copy", |t| {
        both(t).is_some() && t.shared.progress().is_idle()
    });
    test.quiet();
    test.rest();
    let mut each = Vec::new();
    for (kind, entry) in [(Touch, 1), (Mouse, 2), (Mouse, 0)] {
        let at = test.viewer.photo_position(both(&test).unwrap());
        test.input(Input::Secondary(at));
        test.rest();
        test.tap_control(kind, COPY_FILES);
        test.until("the second menu", |t| t.there(FILES + 2));
        assert!(!test.there(COPY_FILES) && !test.there(FILES + 3));
        test.rest();
        test.picture("files");
        test.tap_control(kind, FILES + entry);
        each.push(copied(&mut test));
    }
    let all = each.pop().unwrap();
    assert_eq!(all, each.concat(), "one, the other, and both");
    assert!(all.len() == 2 && all.contains(&one[0]) && all.contains(&copy));
}

/// Nobody wants to see what is between photos.
#[test]
fn the_wheel_leads_to_the_closest_photo() {
    let Some(mut test) = Test::new() else { return };
    let spots = [
        [400.0, 300.0],
        [20.0, 300.0],
        [700.0, 120.0],
        [300.0, 520.0],
    ];
    for at in spots {
        test.input(Input::Key(Key::Home));
        test.rest();
        test.input(Input::Move(Mouse, 7, at));
        test.rest();
        let distance = |i: usize| {
            let [x, y] = test.viewer.photo_position(i);
            (x - at[0]).hypot(y - at[1])
        };
        let nearest = (0..9).min_by(|a, b| distance(*a).total_cmp(&distance(*b)));
        for _ in 0..14 {
            test.input(Input::Wheel(at, 1.0));
            test.rest();
        }
        assert_eq!(test.viewer.hovered(), nearest, "at {at:?}");
        // Without end, and still on it.
        for _ in 0..14 {
            test.input(Input::Wheel(at, 1.0));
            test.frame();
        }
        test.rest();
        let index = nearest.unwrap();
        let side = test.viewer.scene().base[index].width as f64 * test.viewer.view().zoom;
        let [x, y] = test.viewer.photo_position(index);
        let off = (x - at[0]).abs().max((y - at[1]).abs()) as f64;
        assert!(off < side / 2.0, "{off} of {side}");
    }
}

#[test]
fn originals_are_asked_for_while_the_camera_zooms_in() {
    let Some(mut test) = Test::new() else { return };
    assert!(test.shared.originals_asked().is_empty());
    assert!(test.longest(4) < 250.0, "{}", test.longest(4));
    // Turn the wheel, a notch in each frame.
    let mut notches = 0;
    while test.asked(4).is_empty() {
        assert!(notches < 20, "never asked");
        test.wheel(4, 1.0);
        test.unheard();
        notches += 1;
    }
    assert!(test.viewer.is_heading(), "the camera is still moving");
    // Before the 512 px thumbnail runs out.
    assert!(test.longest(4) < 512.0, "{}", test.longest(4));
    assert_eq!(test.asked(4), [900]);
    assert_eq!(test.shared.originals_asked().len(), 1, "only this one");

    // Zooming on keeps the load that runs.
    for _ in 0..12 {
        test.wheel(4, 1.0);
        for _ in 0..4 {
            test.unheard();
            assert_eq!(test.asked(4), [900]);
        }
    }
    for _ in 0..20 {
        test.unheard();
    }
    assert!(test.longest(4) > 512.0, "it fills the window");
    assert_eq!(test.asked(4), [900]);

    // Zooming out cancels it, as soon as the thumbnail is enough again.
    for _ in 0..24 {
        test.wheel(4, -1.0);
    }
    for _ in 0..30 {
        test.unheard();
    }
    assert!(test.longest(4) < 250.0);
    assert!(test.shared.originals_asked().is_empty());
}

#[test]
fn a_zoom_that_turns_to_another_photo_cancels_the_load() {
    let Some(mut test) = Test::new() else { return };
    let (first, other) = (0, 8);
    test.wheel(first, 9.0);
    for _ in 0..40 {
        test.unheard();
    }
    assert_eq!(test.asked(first).len(), 1);
    // Out again, and in on a photo far away.
    test.wheel(first, -12.0);
    for _ in 0..40 {
        test.unheard();
    }
    test.wheel(other, 13.0);
    for _ in 0..40 {
        test.unheard();
    }
    assert_eq!(test.asked(first), [0; 0]);
    assert_eq!(test.asked(other).len(), 1);
}

#[test]
fn opening_a_photo_asks_for_it_at_once() {
    let Some(mut test) = Test::new() else { return };
    test.input(Input::Key(Key::Enter));
    test.unheard();
    let open = test.viewer.focused().unwrap();
    assert!(test.viewer.is_heading());
    assert!(test.longest(open) < 512.0);
    assert_eq!(test.asked(open), [900]);
}

#[test]
fn passing_many_photos_quickly_loads_none_of_them() {
    let Some(mut test) = Test::new() else { return };
    // Close enough that every photo in view needs its original.
    test.input(Input::Magnify([400.0, 300.0], 11.0));
    for _ in 0..30 {
        test.unheard();
    }
    let before = test.shared.originals_asked();
    assert!(!before.is_empty());
    assert!(before.len() < 9, "not the whole library");

    let new = |test: &Test| {
        let asked = test.shared.originals_asked();
        asked.iter().filter(|a| !before.contains(a)).count()
    };
    // Dragged, with frames in which the pointer did not move.
    for i in 0..60 {
        if i % 3 != 2 {
            let direction = if i < 30 { 1.0 } else { -1.0 };
            test.input(Input::Scroll(40.0 * direction, 25.0 * direction));
        }
        test.unheard();
        assert_eq!(new(&test), 0, "frame {i}");
    }
    // Flung.
    test.input(Input::Down(Touch, 7, [700.0, 500.0]));
    for i in 1..6 {
        test.input(Input::Move(Touch, 7, [700.0 - 100.0 * i as f32, 500.0]));
        test.unheard();
    }
    test.input(Input::Up(Touch, 7, [200.0, 500.0]));
    for i in 0..10 {
        test.unheard();
        assert_eq!(new(&test), 0, "frame {i}");
    }
    // Going to one of them loads it.
    for _ in 0..100 {
        test.unheard();
    }
    test.input(Input::Key(Key::Enter));
    for _ in 0..40 {
        test.unheard();
    }
    let open = test.viewer.focused().unwrap();
    assert_eq!(test.asked(open).len(), 1);
}

#[test]
fn an_original_fades_in_over_the_thumbnail_by_time() {
    let Some(mut test) = Test::new() else { return };
    for rate in [30.0, 144.0] {
        // Each rate on a photo of its own, which has no original yet.
        let index = if rate == 30.0 { 0 } else { 4 };
        test.step = 1.0 / 60.0;
        test.input(Input::Key(Key::Home));
        test.rest();
        test.step = 1.0 / rate;
        let photo = test.viewer.scene().photo_id(index);
        // It arrives in the middle of a zoom, which goes on.
        test.wheel(index, 5.0);
        test.unheard();
        test.give(index, 450, false);
        let start = test.now + test.step;
        let (mut last, mut took) = (0.0, None);
        loop {
            test.unheard();
            let layers = test.viewer.layers(index);
            let (top, alpha) = *layers.last().unwrap();
            assert_eq!(top, Layer::Original, "{layers:?}");
            // It begins and ends gently. How long it takes depends on how soft the thumbnail
            // is, and not on the number of frames.
            if (0.05..0.95).contains(&alpha) {
                let share = 0.5 - ((1.0 - 2.0 * alpha as f64).asin() / 3.0).sin();
                let whole = (test.now - start) / share;
                assert!((0.17..0.36).contains(&whole), "{alpha}: {whole}");
                assert!(took.is_none_or(|took: f64| (took - whole).abs() < 0.01));
                took = Some(whole);
            }
            assert!(alpha >= last);
            last = alpha;
            if alpha == 1.0 {
                assert_eq!(layers.len(), 1, "nothing is needed below");
                break;
            }
            // The thumbnail stays below, opaque, in the same place.
            assert_eq!(layers.len(), 2, "{layers:?}");
            assert!(matches!(layers[0].0, Layer::Thumb(_) | Layer::Tiny));
            assert_eq!(layers[0].1, 1.0);
            assert_eq!(test.shared.original_opacity(photo, test.now), Some(alpha));
        }

        // A sharper one fades in over the softer one, not over the thumbnail.
        test.give(index, 900, true);
        let mut alphas = Vec::new();
        loop {
            test.unheard();
            let layers = test.viewer.layers(index);
            let (top, alpha) = *layers.last().unwrap();
            assert_eq!(top, Layer::Original);
            alphas.push(alpha);
            if alpha == 1.0 {
                assert_eq!(layers.len(), 1);
                break;
            }
            assert_eq!(layers[..layers.len() - 1], [(Layer::Previous, 1.0)]);
        }
        assert_eq!(alphas[0], 0.0);
        let time = (alphas.len() - 1) as f64 / rate;
        assert!((0.17..0.40).contains(&time), "{alphas:?}");
        assert!(alphas.windows(2).all(|a| a[0] < a[1]), "{alphas:?}");
    }
}

impl Test {
    /// The last frame, in rows of `(SIZE[0] * 4).next_multiple_of(256)` bytes.
    fn pixels(&self) -> Vec<u32> {
        assert_eq!(self.texture.width(), SIZE[0], "use Test::with_pixels");
        let test = self;
        let row = SIZE[0] * 4;
        assert_eq!(row % 256, 128, "rows need padding to 256 bytes");
        let padded = row.next_multiple_of(256);
        let buffer =
            memories_gpu::storage_buffer(&test.gpu, "pixels", (padded / 4 * SIZE[1]) as u64);
        let mut encoder = test.gpu.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            test.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: None,
                },
            },
            test.texture.size(),
        );
        test.gpu.queue.submit([encoder.finish()]);
        test.gpu.read_u32(&buffer)
    }

    /// Green of the last frame.
    fn green(&self) -> impl Fn(i32, i32) -> i32 {
        let pixels = self.pixels();
        let row = (SIZE[0] * 4).next_multiple_of(256) as usize / 4;
        move |x, y| (pixels[y as usize * row + x as usize] >> 8 & 255) as i32
    }
}

#[test]
fn an_original_lines_up_with_its_thumbnail() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let index = 4;
    // Large at once, so that only a small thumbnail is there to be stretched.
    let at = test.viewer.photo_position(index);
    test.input(Input::Magnify(at, 700.0 / test.longest(index) as f32));
    // The photo comes to rest first, without the sharper file.
    for _ in 0..30 {
        test.unheard();
    }
    let layers = test.viewer.layers(index);
    let [(Layer::Thumb(px), _)] = layers[..] else {
        panic!("expected a thumbnail, not {layers:?}");
    };
    assert!(px <= 256, "{px}");
    let thumbnail = test.green();

    // Which of the files it is.
    let [cx, cy] = test.viewer.photo_position(index);
    let width = test.longest(index) as f32;
    let [left, top] = [cx - width / 2.0, cy - width / 3.0];
    let decode = |seed| {
        let file = std::fs::read(test.photos.join(format!("{seed}.jpg"))).unwrap();
        memories_codec::image::decode(&file).unwrap()
    };
    let unlike = |image: &memories_codec::image::Image| -> i32 {
        let mut total = 0;
        for y in (25..600).step_by(50) {
            for x in (25..900).step_by(50) {
                let at = |start: f32, v: i32| (start + v as f32 * width / 900.0) as i32;
                let (sx, sy) = (at(left, x), at(top, y));
                if (0..800).contains(&sx) && (0..600).contains(&sy) {
                    let green = image.rgb[(y * 900 + x) as usize * 3 + 1];
                    total += (thumbnail(sx, sy) - green as i32).abs();
                }
            }
        }
        total
    };
    let image = (0..9).map(decode).min_by_key(unlike).unwrap();

    let photo = test.viewer.scene().photo_id(index);
    let rgb = image.rgb.as_chunks::<3>().0.iter();
    test.shared.give_original(Original {
        key: 0,
        photo,
        width: 900,
        height: 600,
        orientation: 1,
        rgba: rgb.flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        full: true,
        substitute: false,
    });
    for _ in 0..30 {
        test.unheard();
    }
    assert_eq!(test.viewer.layers(index), [(Layer::Original, 1.0)]);
    let original = test.green();

    // In strips along the edges, both match best without any shift.
    let inside = |at: f32, side: i32| (at as i32).clamp(4, side - 5);
    let right = inside(left + width, 800);
    let bottom = inside(top + width * 2.0 / 3.0, 600);
    let (left, top) = (inside(left, 800), inside(top, 600));
    let strips = [
        (left + 4..left + 60, top + 4..bottom - 4),
        (right - 60..right - 4, top + 4..bottom - 4),
        (left + 4..right - 4, top + 4..top + 60),
        (left + 4..right - 4, bottom - 60..bottom - 4),
    ];
    for (i, (across, down)) in strips.into_iter().enumerate() {
        let difference = |[dx, dy]: [i32; 2]| -> i64 {
            let columns = across.clone();
            let pairs = columns.flat_map(|x| down.clone().map(move |y| (x, y)));
            pairs
                .map(|(x, y)| (original(x, y) - thumbnail(x + dx, y + dy)).abs() as i64)
                .sum()
        };
        // Across the strips at the sides, down in the others.
        let shifts = (-3..=3).map(|d| if i < 2 { [d, 0] } else { [0, d] });
        let best = shifts.min_by_key(|&shift| difference(shift));
        // The thumbnail is too blurry to tell less than a pixel.
        let [dx, dy] = best.unwrap();
        eprintln!("strip {i}: {dx} {dy}");
        assert!(dx.abs() <= 1 && dy.abs() <= 1, "strip {i}: {dx} {dy}");
    }
}

#[test]
fn originals_are_turned_as_their_orientation_says() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    // Nothing moves by itself, which would move what is compared.
    let mut new = test.shared.preferences().clone();
    new.still = true;
    test.shared.change_preferences(new);
    test.rest();
    let index = 4;
    let at = test.viewer.photo_position(index);
    test.input(Input::Magnify(at, 600.0 / test.longest(index) as f32));
    // Clear of the buttons.
    test.input(Input::Scroll(400.0 - at[0], 300.0 - at[1]));
    test.unheard();
    let photo = test.viewer.scene().photo_id(index);
    // Stored 3 by 2, each sixth of it with a brightness of its own.
    const WIDTH: u32 = 300;
    const HEIGHT: u32 = 200;
    let value = |x: u32, y: u32| (40 + 35 * (x / 100 + 3 * (y / 100))) as u8;
    let pixels = (0..HEIGHT).flat_map(|y| (0..WIDTH).map(move |x| (x, y)));
    let rgba: Vec<u8> = pixels
        .flat_map(|(x, y)| [value(x, y), value(x, y), value(x, y), 255])
        .collect();
    let grey = memories_codec::image::Image {
        width: WIDTH,
        height: HEIGHT,
        rgb: rgba.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect(),
    };
    for orientation in 1..=8 {
        test.shared.give_original(Original {
            key: 0,
            photo,
            // Each replaces the last one, which only a sharper one does.
            width: WIDTH,
            height: HEIGHT,
            orientation,
            rgba: rgba.clone(),
            full: true,
            substitute: true,
        });
        for _ in 0..60 {
            test.unheard();
        }
        let green = test.green();
        let upright = grey.clone().oriented(orientation);
        // The place of the photo keeps its shape, so compare in shares of it.
        let [cx, cy] = test.viewer.photo_position(index);
        let width = test.longest(index) as f32;
        let height = width * 2.0 / 3.0;
        for (column, row) in (0..6).flat_map(|c| (0..6).map(move |r| (c, r))) {
            let share = |i: u32| (2 * i + 1) as f32 / 12.0;
            let x = (cx - width / 2.0 + share(column) * width) as i32;
            let y = (cy - height / 2.0 + share(row) * height) as i32;
            let from = (share(row) * upright.height as f32) as u32 * upright.width
                + (share(column) * upright.width as f32) as u32;
            let expected = upright.rgb[from as usize * 3] as i32;
            // Away from the borders between the sixths.
            let border = |i: u32, side: u32| {
                let at = share(i) * side as f32;
                (at % 100.0).min(100.0 - at % 100.0) < 6.0
            };
            if border(column, upright.width) || border(row, upright.height) {
                continue;
            }
            let shown = green(x, y);
            assert!(
                (shown - expected).abs() <= 2,
                "orientation {orientation} at {column},{row}: {shown} {expected}"
            );
        }
    }
}

#[test]
fn the_neighbors_of_an_open_photo_are_made_ready() {
    let Some(mut test) = Test::new() else { return };
    let at = test.viewer.photo_position(4);
    test.double_tap(Mouse, at);
    let open = test.viewer.focused().expect("a photo is open");
    assert!(open > 0 && open < 8, "{open}");
    let ids: Vec<_> = (0..9).map(|i| test.viewer.scene().photo_id(i)).collect();
    test.until("both neighbors", |t| {
        let there = |i: usize| t.shared.original_size(ids[i]).is_some();
        there(open - 1) && there(open) && there(open + 1)
    });
    // Going to one asks for nothing more of it, and it fades in as it comes.
    test.input(Input::Key(Key::Right));
    let mut alphas = Vec::new();
    for _ in 0..60 {
        test.unheard();
        assert_eq!(test.asked(open + 1), [0; 0]);
        let layers = test.viewer.layers(open + 1);
        if let Some(&(Layer::Original, alpha)) = layers.last() {
            alphas.push(alpha);
        }
    }
    assert!(alphas.windows(2).all(|a| a[0] <= a[1]), "{alphas:?}");
    assert_eq!(alphas.last(), Some(&1.0));
}

/// The photos that were viewed last stay in memory, with all of their pixels.
#[test]
fn coming_back_to_a_photo_reads_nothing_again() {
    let Some(mut test) = Test::new() else { return };
    let known: Vec<_> = (0..9).map(|i| test.viewer.scene().photo_id(i)).collect();
    let file = jpeg(&JpegSpec {
        width: 3000,
        height: 2000,
        seed: 77,
        ..Default::default()
    });
    std::fs::write(test.photos.join("large.jpg"), file).unwrap();
    test.input(Input::Key(Key::Rescan));
    test.until("the large photo", |t| {
        t.viewer.scene().base.len() == 10 && t.shared.progress().is_idle()
    });
    test.quiet();
    test.rest();
    let scene = test.viewer.scene();
    let large = (0..10)
        .find(|&i| !known.contains(&scene.photo_id(i)))
        .unwrap();
    let photo = scene.photo_id(large);
    let at = test.viewer.photo_position(large);
    // A new layout between the taps would move the photo away from under them.
    for _ in 0..2 {
        test.input(Input::Down(Mouse, 7, at));
        test.unheard();
        test.input(Input::Up(Mouse, 7, at));
        test.unheard();
    }
    test.rest();
    assert_eq!(test.viewer.focused(), Some(large));
    // First what the window needs, then the rest, without zooming in.
    test.until("some of it", |t| t.shared.original_size(photo).is_some());
    test.until("all of it", |t| t.shared.original_size(photo) == Some(3000));

    for _ in 0..2 {
        test.input(Input::Key(Key::Home));
        for _ in 0..90 {
            test.unheard();
            assert_eq!(test.asked(large), [0; 0], "zooming out");
        }
        for _ in 0..30 {
            test.wheel(large, 1.0);
            for _ in 0..3 {
                test.unheard();
                assert_eq!(test.asked(large), [0; 0], "zooming in");
            }
        }
        assert!(test.longest(large) > 512.0, "{}", test.longest(large));
        assert_eq!(test.shared.original_size(photo), Some(3000));
    }
}

/// Every key, and a tap, a long press and the wheel all over the window.
fn try_everything(test: &mut Test) {
    use Key::*;
    let keys = [
        Left,
        Right,
        Up,
        Down,
        Plus,
        Minus,
        Home,
        Enter,
        Left,
        Right,
        Menu,
        Escape,
        AddToGroup,
        Escape,
        Keywords,
        Escape,
        Rename,
        Escape,
        Undo,
        Redo,
        Help,
        Help,
        Search,
        Escape,
        Timeline,
        Timeline,
        Select,
        Escape,
        Flag(true),
        Flag(false),
        Digit(0),
        Digit(3),
        Digit(7),
        NextTab(false),
        NextTab(true),
        CloseTab,
        Backspace,
        Rescan,
        FindDuplicates,
        Remove,
        Digit(1),
        Right,
        Down,
        Escape,
        Debug,
        Settings,
        Tab(false),
        Tab(true),
        Settings,
        Debug,
        Escape,
        Escape,
        Home,
    ];
    for key in keys {
        test.input(Input::Key(key));
        test.frame();
    }
    for at in [[400.0, 300.0], [100.0, 500.0], [799.0, 599.0], [0.0, 0.0]] {
        for input in [
            Input::Wheel(at, 3.0),
            Input::Wheel(at, -60.0),
            Input::Wheel(at, 60.0),
            Input::Secondary(at),
            Input::Key(Escape),
            Input::Magnify(at, 0.5),
            Input::Scroll(1e6, -1e6),
            Input::Down(Touch, 1, at),
            Input::Up(Touch, 1, at),
            Input::Cancel,
            Input::Key(Home),
        ] {
            test.input(input);
            test.frame();
        }
    }
    test.viewer.take_actions();
    let view = test.viewer.view();
    assert!(view.x.is_finite() && view.y.is_finite() && view.zoom.is_finite() && view.zoom > 0.0);
}

#[test]
fn none_one_and_two_photos() {
    let Some(mut test) = Test::new() else { return };
    let file = |i: usize| test.photos.join(format!("{i}.jpg"));
    let files: Vec<_> = (0..9).map(file).collect();
    // From nine down to one, while everything is tried.
    for left in [2, 1] {
        files[left..]
            .iter()
            .for_each(|file| drop(std::fs::remove_file(file)));
        test.input(Input::Key(Key::Rescan));
        test.until("fewer photos", |t| t.viewer.scene().base.len() == left);
        try_everything(&mut test);
        test.input(Input::Key(Key::Home));
        test.unheard();
        test.rest();
        // They are where they can be seen, and large enough to recognize.
        for i in 0..left {
            let [x, y] = test.viewer.photo_position(i);
            assert!(
                (0.0..800.0).contains(&x) && (0.0..600.0).contains(&y),
                "{x} {y}"
            );
        }
        assert!(
            test.viewer.view().zoom > 60.0,
            "{}",
            test.viewer.view().zoom
        );
    }
    // One photo that is open when it goes away with its folder.
    test.input(Input::Key(Key::Enter));
    test.frame();
    assert_eq!(test.viewer.focused(), Some(0));
    let empty = test.photos.parent().unwrap().join("empty");
    std::fs::create_dir(&empty).unwrap();
    let folder = test.shared.folders()[0].id;
    test.shared.folder_picked(None, empty);
    test.until("the empty folder", |t| t.shared.folders().len() == 2);
    test.forget(folder);
    test.until("no photo", |t| t.viewer.scene().base.is_empty());
    assert_eq!(test.viewer.focused(), None);
    try_everything(&mut test);
    // Nothing moves where nothing is.
    test.unheard();
    test.rest();
    assert!(test.viewer.target_rect(SETTINGS).is_some());
}

#[test]
fn menus_are_always_completely_on_the_screen() {
    let Some(mut test) = Test::new() else { return };
    // Only where things end up matters here.
    test.step = 0.2;
    // A photo with a group of its own, a group around it, and stars has the longest.
    let photo = test.viewer.scene().photo_id(0);
    test.input(Input::Key(Key::Enter));
    test.rest();
    test.input(Input::Key(Key::Digit(4)));
    test.until("stars", |t| !t.viewer.scene().marks.is_empty());
    assert!(test
        .viewer
        .scene()
        .snapshot
        .photos
        .position(photo)
        .is_some());
    for (size, scale) in [
        ([800.0, 600.0], 1.0),
        ([1203.0, 590.0], 1.5),
        ([320.0, 640.0], 1.0),
        ([640.0, 320.0], 1.0),
        ([320.0, 320.0], 1.0),
        ([2560.0, 1440.0], 2.0),
    ] {
        test.viewer.resize(size, scale);
        // The window reaches beyond the edge of the screen on one side, or not.
        for off in [
            [0.0; 4],
            [0.0, 0.0, 0.0, 90.0],
            [60.0, 0.0, 0.0, 0.0],
            [0.0, 50.0, 40.0, 0.0],
        ] {
            test.viewer.set_off_screen(off);
            for (x, y) in [
                (0.02, 0.98),
                (0.98, 0.98),
                (0.5, 0.99),
                (0.99, 0.5),
                (0.5, 0.5),
            ] {
                test.input(Input::Key(Key::Home));
                test.rest();
                // The photo goes to where the menu is wanted. Close by, because the
                // cloud cannot be moved out of the window.
                let from = test.viewer.photo_position(0);
                test.input(Input::Magnify(from, 12.0));
                let at = [x * size[0], y * size[1]];
                test.input(Input::Scroll(at[0] - from[0], at[1] - from[1]));
                test.frame();
                // A panel that is just there, such as the line with a message while it
                // moves, keeps the click for itself.
                if test.viewer.is_over_interface(at) {
                    continue;
                }
                test.input(Input::Secondary(at));
                assert!(test.viewer.has_popup(), "no menu at {at:?} of {size:?}");
                for _ in 0..3 {
                    test.frame();
                }
                let area = test.viewer.menu_rect().unwrap();
                let place = format!("{area:?} at {at:?} of {size:?}, {off:?} beyond");
                assert!(area.w > 40.0 && area.h > 40.0, "{place}");
                assert!(area.x >= off[0] && area.y >= off[1], "{place}");
                assert!(area.x + area.w <= size[0] - off[2] + 0.01, "{place}");
                assert!(area.y + area.h <= size[1] - off[3] + 0.01, "{place}");
                // So is everything in it.
                for id in 910..1000 {
                    let Some(entry) = test.viewer.target_rect(id) else {
                        continue;
                    };
                    let inside = entry.y >= area.y && entry.y + entry.h <= area.y + area.h + 0.01;
                    assert!(inside, "entry {id} {entry:?} is not in {place}");
                }
                test.input(Input::Key(Key::Escape));
                test.rest();
            }
        }
    }
}

/// Opens every part of the interface in windows of all shapes.
#[test]
fn everything_fits_into_every_window() {
    let Some(mut test) = Test::new() else { return };
    test.add_places(&[[41.9, 12.5]]);
    test.step = 0.2;
    let sizes = [
        ([1280.0, 800.0], 1.0),
        ([1203.0, 590.0], 1.5),
        ([320.0, 320.0], 1.0),
        ([360.0, 780.0], 1.0),
        ([780.0, 360.0], 1.0),
        ([200.0, 150.0], 1.0),
        ([90.0, 700.0], 1.0),
        ([5120.0, 720.0], 1.0),
        ([1080.0, 3840.0], 1.0),
        ([3840.0, 2160.0], 1.0),
        ([7680.0, 4320.0], 1.0),
        ([1.0, 1.0], 1.0),
        ([1000.0, 700.0], 3.0),
    ];
    let mut wrong = Vec::new();
    let mut check = |test: &mut Test, what: &str, size: [f32; 2], scrolls: bool| {
        test.rest();
        let mut seen = std::collections::HashSet::new();
        for (id, rect) in test.viewer.targets() {
            // One would answer for the other.
            if !seen.insert(id) {
                wrong.push(format!("{what}: two controls have the number {id}"));
            }
            // What is scrolled away has no size.
            let hidden = rect.w <= 0.0 || rect.h <= 0.0;
            let inside = rect.x >= -0.5
                && rect.x + rect.w <= size[0] + 0.5
                && rect.y >= -0.5
                && rect.y + rect.h <= size[1] + 0.5;
            if hidden && !scrolls || !hidden && !inside {
                wrong.push(format!("{what}: {id} at {rect:?} in {size:?}"));
            }
        }
        if let Some(rect) = test.viewer.overlay_rect() {
            if rect.x + rect.w > size[0] || rect.y + rect.h > size[1] {
                wrong.push(format!("{what}: overlay {rect:?} in {size:?}"));
            }
        }
    };
    for (size, scale) in sizes {
        test.viewer.resize(size, scale);
        let usual = size[0].min(size[1]) >= 100.0;
        test.input(Input::Key(Key::Home));
        check(&mut test, "nothing open", size, false);
        // Tabs, and the overlay at the same time.
        test.viewer
            .set_tabs(&["Library", "A very long name of a group", "Third"], 1);
        test.input(Input::Key(Key::Debug));
        check(&mut test, "tabs", size, false);
        test.input(Input::Key(Key::Settings));
        check(&mut test, "settings", size, true);
        test.input(Input::Key(Key::Settings));
        test.viewer.set_tabs(&["Library"], 0);
        test.input(Input::Key(Key::Debug));
        test.input(Input::Key(Key::Help));
        check(&mut test, "the shortcuts", size, false);
        test.input(Input::Key(Key::Help));
        test.input(Input::Key(Key::Map));
        check(&mut test, "the map", size, false);
        test.input(Input::Key(Key::Right));
        assert!(test.viewer.map_chosen().is_some() || !usual);
        check(&mut test, "a place on the map", size, false);
        test.input(Input::Key(Key::Map));
        test.rest();
        test.input(Input::Key(Key::Sort));
        check(&mut test, "sorting", size, false);
        if let Some(at) = test.viewer.target_rect(SORT_NUMBERS) {
            test.tap(Mouse, at.center());
            check(&mut test, "sorting into groups", size, false);
            let at = test.viewer.target_rect(SORT_NUMBERS).unwrap();
            test.tap(Mouse, at.center());
        }
        for _ in 0..10 {
            test.input(Input::Key(Key::Right));
        }
        check(&mut test, "the end of sorting", size, false);
        test.input(Input::Key(Key::Sort));
        test.rest();
        // An open photo, the menu, and the question for a group.
        test.input(Input::Key(Key::Enter));
        check(&mut test, "a photo", size, false);
        if usual {
            test.input(Input::Key(Key::Menu));
            check(&mut test, "the menu", size, false);
            test.input(Input::Key(Key::Escape));
            test.input(Input::Key(Key::AddToGroup));
            check(&mut test, "the group", size, false);
            test.input(Input::Key(Key::Escape));
            test.input(Input::Key(Key::Home));
            test.input(Input::Key(Key::Search));
            check(&mut test, "the search", size, true);
            test.input(Input::Key(Key::Escape));
            test.input(Input::Key(Key::Select));
            check(&mut test, "choosing", size, false);
            test.input(Input::Key(Key::Escape));
            test.viewer.dropped(vec![test.photos.clone()]);
            check(&mut test, "the import", size, false);
            test.input(Input::Key(Key::Escape));
            test.viewer.dropped(vec!["a.lrcat".into()]);
            check(&mut test, "Lightroom", size, false);
            test.input(Input::Key(Key::Escape));
        }
        test.input(Input::Key(Key::Home));
        test.rest();
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // A very large screen shows the same, only larger.
    test.viewer.resize([7680.0, 4320.0], 1.0);
    assert!(test.viewer.scale() > 3.0);
    test.rest();
    assert!(test.viewer.target_rect(SETTINGS).unwrap().w > 3.0 * 48.0);
}

const FIND_STARS: u64 = 1130;
const FIND_COLORS: u64 = 1140;
const FIND_FLAGS: u64 = 1150;
const FIND_CLEAR: u64 = 1156;

#[test]
fn filters_narrow_down_the_library() {
    let Some(mut test) = Test::new() else { return };
    // Four stars and red, two stars, and one that is picked.
    for (index, keys) in [
        (1, vec![Key::Digit(4), Key::Digit(6)]),
        (3, vec![Key::Digit(2)]),
        (5, vec![Key::Flag(true)]),
    ] {
        test.tap(Mouse, test.viewer.photo_position(index));
        for key in keys {
            test.input(Input::Key(key));
        }
        test.rest();
    }
    test.until("the marks", |t| t.viewer.scene().marks.len() == 3);
    test.quiet();
    for kind in [Touch, Mouse] {
        test.tap_control(kind, SEARCH);
        test.tap_control(kind, FIND_STARS + 1);
        test.until("exactly two stars", |t| t.shown() == 1);
        test.tap_control(kind, FIND_STARS + 2);
        test.until("no photo has three", |t| t.shown() == 0);
        test.tap_control(kind, FIND_STARS + 3);
        test.until("four", |t| t.shown() == 1);
        test.tap_control(kind, FIND_COLORS);
        test.until("and red", |t| t.viewer.scene().search.contains("color:red"));
        assert_eq!(test.shown(), 1);
        // The same again takes it away.
        test.tap_control(kind, FIND_STARS + 3);
        test.until("only red", |t| {
            t.viewer.scene().search.trim() == "color:red"
        });
        test.tap_control(kind, FIND_COLORS + 1);
        test.until("yellow", |t| t.shown() == 0);
        test.tap_control(kind, FIND_COLORS + 1);
        test.until("all", |t| t.shown() == 9);
        test.tap_control(kind, FIND_FLAGS + 1);
        test.until("rejected", |t| t.shown() == 0);
        test.tap_control(kind, FIND_FLAGS);
        test.until("picked instead", |t| t.shown() == 1);
        test.tap_control(kind, FIND_CLEAR);
        test.until("all again", |t| t.shown() == 9);
        test.tap_control(kind, FIND_FLAGS + 2);
        test.until("without stars", |t| t.shown() == 7);
        // Closing keeps it, also with Escape. Only then Escape shows all again.
        test.tap_control(kind, CLOSE_FINDER);
        assert!(!test.viewer.wants_text() && test.shown() == 7);
        assert!(test.viewer.target_rect(LEAVE_SEARCH).is_some());
        test.input(Input::Key(Key::Search));
        test.rest();
        test.input(Input::Key(Key::Escape));
        test.rest();
        assert!(!test.viewer.wants_text() && test.shown() == 7);
        test.input(Input::Key(Key::Escape));
        test.until("all at the end", |t| t.shown() == 9);
        test.rest();
    }
    // Without a pointer: to the first star of the filter, and press it.
    test.input(Input::Key(Key::Search));
    test.rest();
    for _ in 0..40 {
        if test.viewer.focused_control() == Some(FIND_STARS) {
            break;
        }
        test.input(Input::Key(Key::Tab(false)));
        test.frame();
    }
    assert_eq!(test.viewer.focused_control(), Some(FIND_STARS));
    test.input(Input::Key(Key::Enter));
    test.until("exactly one star, which none has", |t| {
        t.viewer.scene().search.trim() == "★" && t.shown() == 0
    });
    // The key that opens it closes it as well.
    test.input(Input::Key(Key::Search));
    test.rest();
    assert!(!test.viewer.wants_text() && test.shown() == 0);
}

#[test]
fn photos_are_exported_from_the_menu() {
    use memories_engine::ExportFormat;
    const EXPORT: u64 = 956;
    const FOLDER: u64 = 84;
    const EACH_TIME: u64 = 85;
    let Some(mut test) = Test::new() else { return };
    let out = test.photos.with_file_name("out");
    std::fs::create_dir(&out).unwrap();
    let files = |ending: &str| {
        let entries = std::fs::read_dir(&out).unwrap().flatten();
        entries
            .filter(|e| e.path().extension().is_some_and(|other| other == ending))
            .count()
    };
    for (kind, id, format, ending) in [
        (Touch, EXPORT, ExportFormat::Jpeg, "jpg"),
        (Mouse, EXPORT + 1, ExportFormat::Png, "png"),
    ] {
        let photo = test.viewer.scene().photo_id(2);
        test.menu(kind, test.viewer.photo_position(2));
        test.tap_control(kind, id);
        // Without a folder, the user is asked.
        let what = Some((vec![photo], format));
        let asked = test.viewer.take_actions();
        assert_eq!(asked, [Action::PickExportFolder(what.clone())]);
        assert_eq!(files(ending), 0);
        test.shared.export_picked(what, out.clone());
        let title = format!("1 photo exported as {}", format.name());
        test.until("the export", |t| t.titles().contains(&title.as_str()));
        assert_eq!(files(ending), 1);
        assert!(test.shared.preferences().export.folder.is_none());
        test.quiet();
    }
    // With one, it goes ahead.
    test.tap_control(Touch, SETTINGS);
    test.tap_control(Touch, FOLDER);
    let asked = test.viewer.take_actions();
    assert_eq!(asked, [Action::PickExportFolder(None)]);
    test.shared.export_picked(None, out.clone());
    test.tap_control(Touch, CLOSE);
    test.menu(Mouse, test.viewer.photo_position(4));
    test.tap_control(Mouse, EXPORT);
    assert!(test.viewer.take_actions().is_empty());
    test.until("the second", |_| files("jpg") == 2);
    test.quiet();
    test.tap_control(Mouse, SETTINGS);
    test.tap_control(Mouse, EACH_TIME);
    assert!(test.shared.preferences().export.folder.is_none());
}

#[test]
fn the_new_settings_change_what_they_say() {
    const SIZE_OF_EXPORTS: u64 = 86;
    const QUALITY: u64 = 87;
    const MEMORY: u64 = 88;
    const CHANGES: u64 = 4100;
    const IMPORTS: u64 = 89;
    let Some(mut test) = Test::new() else { return };
    for kind in [Touch, Mouse] {
        test.tap_control(kind, SETTINGS);
        for (id, share) in [(SIZE_OF_EXPORTS, 0.01), (QUALITY, 0.99), (MEMORY, 0.99)] {
            test.reveal(id);
            let rect = test.viewer.target_rect(id).unwrap();
            let at = [rect.x + rect.w * share, rect.center()[1]];
            test.tap(kind, at);
        }
        let now = test.shared.preferences();
        assert_eq!((now.export.longest, now.export.quality), (1024, 100));
        assert_eq!(now.settings.photo_memory, 4096);
        assert!(!now.export.plain);
        test.tap_control(kind, CHANGES);
        assert!(test.shared.preferences().export.plain);
        test.tap_control(kind, IMPORTS);
        assert_eq!(test.viewer.take_actions(), [Action::PickLibrary]);
        test.shared.change_preferences(Default::default());
        test.tap_control(kind, CLOSE);
    }
}

/// The first of three buttons, from stereo.rs.
const EYES: u64 = 1120;

impl Test {
    /// Adds a file for 3D, whose picture for the right eye looks different, and one that has
    /// only one picture. Returns their places in the scene.
    fn add_stereo(&mut self) -> [usize; 2] {
        let picture = |seed, height| {
            jpeg(&JpegSpec {
                width: 480,
                height,
                seed,
                ..Default::default()
            })
        };
        let file = mpo(
            &[picture(20, 480), picture(34, 480)],
            Views::Numbered([1, 2]),
        );
        std::fs::write(self.photos.join("both.mpo"), file).unwrap();
        std::fs::write(self.photos.join("one.mpo"), picture(22, 320)).unwrap();
        self.shared.look_again();
        self.until("files for 3D", |t| {
            t.shared.progress().thumbs_done == 11 && t.viewer.scene().base.len() == 11
        });
        self.step = 0.2;
        self.shared.dismiss_notices();
        self.rest();
        self.step = 1.0 / 60.0;
        self.rest();
        let scene = self.viewer.scene();
        let found = |square: bool| {
            let mut all = 0..scene.base.len();
            let fits = |i: &usize| {
                let photo = scene.base[*i];
                scene.kinds(*i) == ["MPO"] && (photo.width == photo.height) == square
            };
            all.find(fits).unwrap()
        };
        [found(true), found(false)]
    }

    fn open(&mut self, index: usize) {
        self.input(Input::Key(Key::Home));
        self.rest();
        let at = self.viewer.photo_position(index);
        self.double_tap(Mouse, at);
        assert_eq!(self.viewer.focused(), Some(index));
        // From the size of its thumbnail to the whole window.
        self.input(Input::Key(Key::Enter));
        self.rest();
    }

    /// For what arrives a little after a photo was opened.
    fn wait(&mut self) {
        for _ in 0..40 {
            self.frame();
            std::thread::sleep(Duration::from_millis(5));
        }
        self.rest();
    }
}

#[test]
fn pictures_for_3d_show_each_eye_and_what_is_between() {
    let Some(mut test) = Test::new() else { return };
    let [both, one] = test.add_stereo();
    let there = |t: &Test| t.viewer.target_rect(EYES).is_some();
    assert!(!there(&test), "not while nothing is open");
    let plain = (0..11).find(|i| ![both, one].contains(i)).unwrap();
    for index in [plain, one] {
        test.open(index);
        test.wait();
        assert!(!there(&test), "nothing for the other eye");
        test.input(Input::Key(Key::Eyes));
        test.rest();
        assert_eq!(test.viewer.eyes().0, None);
    }

    test.open(both);
    test.until("the control", there);
    test.rest();
    let rect = test.viewer.eyes_rect().unwrap();
    assert!(rect.x >= 0.0 && rect.y >= 0.0 && rect.y + rect.h <= 600.0);
    for i in 0..3 {
        let button = test.viewer.target_rect(EYES + i).unwrap();
        assert!(button.w >= 48.0 && button.h >= 48.0, "{button:?}");
    }
    for label in test.viewer.corner_labels() {
        assert!(!label.overlaps(&rect), "{label:?} and {rect:?}");
    }

    // The picture stays where it is, so what is held is beside the control.
    let on_it = [350.0, 250.0];
    for kind in [Touch, Mouse] {
        for (i, mode, tilt) in [(1, StereoMode::Right, 1.0), (0, StereoMode::Left, -1.0)] {
            let at = test.center(EYES + i);
            test.tap(kind, at);
            assert_eq!(test.viewer.eyes(), (Some(mode), tilt), "{kind:?}");
            assert_eq!(test.viewer.focused(), Some(both), "still open");
        }
        let at = test.center(EYES + 2);
        test.tap(kind, at);
        assert_eq!(test.viewer.eyes().0, Some(StereoMode::Deep));

        // Dragging tilts, and does not move the picture.
        let view = test.viewer.view();
        let hold = |t: &mut Test| {
            (0..90).for_each(|_| {
                t.frame();
            })
        };
        test.input(Input::Down(kind, 7, on_it));
        test.input(Input::Move(kind, 7, [on_it[0] - 400.0, on_it[1] + 40.0]));
        hold(&mut test);
        assert_eq!(test.viewer.eyes().1, -1.2, "beyond the left eye");
        test.input(Input::Move(kind, 7, [on_it[0] + 400.0, on_it[1]]));
        hold(&mut test);
        assert_eq!(test.viewer.eyes().1, 1.2, "beyond the right eye");
        assert_eq!(test.viewer.view(), view);
        test.input(Input::Up(kind, 7, [on_it[0] + 400.0, on_it[1]]));
        hold(&mut test);
        assert!(test.viewer.eyes().1 < 1.1, "it comes back");
        hold(&mut test);
        let tilt = test.viewer.eyes().1;
        hold(&mut test);
        assert!(test.viewer.eyes().1 != tilt, "and sways");
        assert_eq!(test.viewer.view(), view);
        assert_eq!(test.viewer.focused(), Some(both));

        // Beside it, everything moves as it does everywhere.
        let beside = [30.0, 300.0];
        test.input(Input::Down(kind, 7, beside));
        test.input(Input::Move(kind, 7, [beside[0] + 40.0, beside[1]]));
        assert!(test.viewer.view().x < view.x, "{kind:?}");
        test.input(Input::Cancel);
        test.open(both);
    }

    // Two fingers zoom also in 3D.
    let view = test.viewer.view();
    test.input(Input::Down(Touch, 1, [300.0, 200.0]));
    test.input(Input::Down(Touch, 2, [500.0, 200.0]));
    test.input(Input::Move(Touch, 1, [250.0, 200.0]));
    test.input(Input::Move(Touch, 2, [550.0, 200.0]));
    assert!((test.viewer.view().zoom / view.zoom - 1.5).abs() < 0.01);
    test.input(Input::Up(Touch, 1, [250.0, 200.0]));
    test.input(Input::Up(Touch, 2, [550.0, 200.0]));

    // With keys, and without movement of its own.
    test.input(Input::Key(Key::Settings));
    test.rest();
    test.tap_control(Mouse, MOTION);
    assert!(!test.shared.preferences().moves());
    test.input(Input::Key(Key::Settings));
    test.open(both);
    let mut modes = Vec::new();
    for _ in 0..3 {
        test.input(Input::Key(Key::Eyes));
        test.rest();
        modes.push(test.viewer.eyes().0.unwrap());
    }
    let expected = [StereoMode::Left, StereoMode::Right, StereoMode::Deep];
    assert_eq!(modes, expected);
    let before = test.viewer.eyes().1;
    test.input(Input::Key(Key::Tilt(true)));
    test.rest();
    let after = test.viewer.eyes().1;
    assert!((after - before - 0.35).abs() < 0.01, "{before} {after}");
    test.input(Input::Key(Key::Tilt(false)));
    test.rest();
    test.wait();
    assert!((test.viewer.eyes().1 - before).abs() < 0.01, "it stays");
    assert_eq!(test.viewer.focused(), Some(both));

    // Another photo has nothing of it.
    test.open(plain);
    test.wait();
    assert!(!there(&test));
}

#[test]
fn each_eye_sees_its_own_picture() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let [both, _] = test.add_stereo();
    test.open(both);
    test.until("the control", |t| t.viewer.target_rect(EYES).is_some());
    // The flat picture is as sharp as each eye then.
    test.until("the photo", |t| {
        let layers = t.viewer.layers(both);
        matches!(
            layers[..],
            [(Layer::Thumb(512..), _)] | [.., (Layer::Original, 1.0)]
        )
    });
    test.rest();
    // The middle, without the control.
    let middle = |t: &mut Test| -> Vec<u32> {
        t.input(Input::Move(Mouse, 7, [5.0, 300.0]));
        t.rest();
        let pixels = t.pixels();
        let rows = pixels.chunks(800).skip(150).take(250);
        rows.flat_map(|row| row[300..500].to_vec()).collect()
    };
    let difference = |a: &[u32], b: &[u32]| {
        let one = |(a, b): (&u32, &u32)| -> u32 {
            let bytes = a.to_le_bytes().into_iter().zip(b.to_le_bytes());
            bytes.map(|(a, b)| a.abs_diff(b) as u32).sum()
        };
        a.iter().zip(b).map(one).sum::<u32>() as f64 / a.len() as f64
    };
    // The engine can still arrange the photos while they are compared, which moves them by a
    // part of a pixel. Then all is looked at again.
    let mut all = Vec::new();
    let right = (0..5).any(|_| {
        let plain = middle(&mut test);
        let mut seen = Vec::new();
        for i in 0..2 {
            let at = test.center(EYES + i);
            test.tap(Touch, at);
            seen.push(middle(&mut test));
        }
        let apart = difference(&seen[0], &seen[1]);
        let same = difference(&seen[0], &plain);
        all.push((same, apart));
        test.open(both);
        test.until("the control", |t| t.viewer.target_rect(EYES).is_some());
        apart > 60.0 && same < apart / 8.0
    });
    assert!(right, "{all:?}");
}

/// Identifiers from timeline.rs and toolbar.rs.
const TIMELINE: u64 = 1600;
const EARLIER: u64 = 1601;
const ONLY_THESE: u64 = 1603;
const UNMARK: u64 = 1604;
const TIMELINE_BUTTON: u64 = 1609;
const TIMELINE_SWITCH: u64 = 1610;

impl Test {
    /// More photos, each with the date and the camera.
    fn add_dated(&mut self, all: &[(&str, &str)]) {
        let before = self.viewer.scene().base.len();
        for (i, (taken, model)) in all.iter().enumerate() {
            let file = jpeg(&JpegSpec {
                width: 900,
                height: 600,
                seed: 1000 + (before + i) as u64,
                exif: Some(Exif {
                    make: "Test",
                    model,
                    taken,
                    orientation: 1,
                    gps: None,
                    shot: None,
                }),
                ..Default::default()
            });
            let name = format!("dated {}.jpg", before + i);
            std::fs::write(self.photos.join(name), file).unwrap();
        }
        self.input(Input::Key(Key::Rescan));
        let count = before + all.len();
        self.until("photos with dates", |t| {
            t.viewer.scene().base.len() == count && t.shared.progress().thumbs_left == 0
        });
        self.step = 0.2;
        self.shared.dismiss_notices();
        self.rest();
        self.step = 1.0 / 60.0;
        self.input(Input::Key(Key::Home));
        self.rest();
    }

    /// Two photos of May 2019, three of August 2019 and one of January 2021.
    fn with_months() -> Option<Self> {
        let mut test = Self::new()?;
        test.add_dated(&[
            ("2019:05:03 10:00:00", "One"),
            ("2019:05:20 10:00:00", "Two"),
            ("2019:08:01 10:00:00", "One"),
            ("2019:08:01 11:00:00", "Two"),
            ("2019:08:30 10:00:00", "One"),
            ("2021:01:01 00:10:00", "Two"),
        ]);
        Some(test)
    }

    /// The middle of a month in the bar, counted from May 2019. There are 21.
    fn month(&self, number: usize) -> Point {
        let bar = self.viewer.target_rect(TIMELINE).expect("the bar");
        let x = bar.x + bar.w * (number as f32 + 0.5) / 21.0;
        [x, bar.y + 10.0]
    }

    /// Photos that are drawn as strongly as ever.
    fn strong(&self) -> Vec<usize> {
        let count = self.viewer.scene().base.len();
        let strong = |i: &usize| self.viewer.layers(*i).iter().any(|(_, a)| *a > 0.9);
        (0..count).filter(strong).collect()
    }

    fn drag(&mut self, kind: PointerKind, from: Point, to: Point) {
        self.input(Input::Down(kind, 7, from));
        self.frame();
        for i in 1..=10 {
            let share = i as f32 / 10.0;
            let at = [0, 1].map(|n| from[n] + (to[n] - from[n]) * share);
            self.input(Input::Move(kind, 7, at));
            self.frame();
        }
        self.input(Input::Up(kind, 7, to));
        self.frame();
        self.now += 0.5;
        self.rest();
    }
}

fn taken_in(test: &Test, span: [&str; 2]) -> Vec<usize> {
    let scene = test.viewer.scene();
    let label = |i: &usize| {
        let taken = scene.snapshot.photos.taken[scene.layout.photos[*i].row as usize];
        Criterion::Month
            .date_label(Criterion::Month.key(taken, 0, memories_engine::FolderId(0)))
            .is_some_and(|month| month.as_str() >= span[0] && month.as_str() <= span[1])
    };
    (0..scene.base.len()).filter(label).collect()
}

#[test]
fn a_month_of_the_timeline_shows_its_photos() {
    let Some(mut test) = Test::with_months() else {
        return;
    };
    let timeline = &test.viewer.scene().timeline;
    assert_eq!((timeline.counts.len(), timeline.sum(0..=20)), (21, 6));
    let everything: Vec<usize> = (0..15).collect();
    for kind in [Touch, Mouse] {
        assert_eq!(test.strong(), everything);
        let home = test.viewer.view();
        let at = test.month(0);
        test.tap(kind, at);
        let may = taken_in(&test, ["2019-05", "2019-05"]);
        assert_eq!(may.len(), 2);
        let strong = test.strong();
        assert!(may.iter().all(|i| strong.contains(i)), "{strong:?}");
        assert!(strong.len() < 5, "the others are faint: {strong:?}");
        assert!(test.viewer.view().zoom > 1.2 * home.zoom, "it flew there");
        for photo in may {
            let [x, y] = test.viewer.photo_position(photo);
            assert!((0.0..800.0).contains(&x) && (0.0..600.0).contains(&y));
        }
        // Beside a month with photos.
        let at = test.month(2);
        test.tap(kind, at);
        let august = taken_in(&test, ["2019-08", "2019-08"]);
        let strong = test.strong();
        assert!(august.iter().all(|i| strong.contains(i)), "{strong:?}");
        // With a button as well, because months can be narrow.
        test.tap_control(kind, EARLIER);
        let strong = test.strong();
        assert!(!august.iter().any(|i| strong.contains(i)), "{strong:?}");
        test.tap_control(kind, UNMARK);
        test.input(Input::Key(Key::Home));
        test.rest();
    }
}

#[test]
fn both_ends_of_the_marked_time_can_be_dragged() {
    let Some(mut test) = Test::with_months() else {
        return;
    };
    for kind in [Touch, Mouse] {
        let (august, january) = (test.month(3), test.month(20));
        test.tap(kind, january);
        // From its left end back to August, and on to May.
        test.drag(kind, january, august);
        let august = test.month(3);
        let may = test.month(0);
        test.drag(kind, august, may);
        test.input(Input::Key(Key::Home));
        test.rest();
        let marked = taken_in(&test, ["2019-05", "2021-01"]);
        assert_eq!(test.strong(), marked);
        // The other end.
        let january = test.month(20);
        let august = test.month(3);
        test.drag(kind, january, august);
        test.tap_control(kind, ONLY_THESE);
        test.until("what was found", |t| t.viewer.scene().base.len() == 5);
        assert_eq!(test.viewer.scene().search.trim(), "2019-05..2019-08");
        test.rest();
        assert_eq!(test.strong().len(), 5, "nothing is marked any more");
        // The bar still has all months, and another choice replaces this one.
        let january = test.month(20);
        test.tap(kind, january);
        test.tap_control(kind, ONLY_THESE);
        test.until("the other month", |t| t.viewer.scene().base.len() == 1);
        assert_eq!(test.viewer.scene().search.trim(), "2021-01");
        test.input(Input::Key(Key::Home));
        test.input(Input::Key(Key::Escape));
        test.until("everything", |t| t.viewer.scene().base.len() == 15);
        test.rest();
    }
}

#[test]
fn dragging_over_the_timeline_goes_from_month_to_month() {
    let Some(mut test) = Test::with_months() else {
        return;
    };
    let (from, to) = (test.month(20), test.month(0));
    test.drag(Touch, from, to);
    test.input(Input::Key(Key::Home));
    test.rest();
    assert_eq!(test.strong(), taken_in(&test, ["2019-05", "2019-05"]));
}

#[test]
fn keys_do_all_that_the_timeline_can() {
    let Some(mut test) = Test::with_months() else {
        return;
    };
    test.tab_to(TIMELINE);
    let marked = |t: &mut Test| {
        let focus = t.viewer.focused_control();
        t.rest();
        assert_eq!(focus, Some(TIMELINE));
        let strong = t.strong();
        let all = [
            ["2019-05", "2019-05"],
            ["2019-08", "2019-08"],
            ["2021-01", "2021-01"],
        ];
        all.map(|span| taken_in(t, span).iter().all(|i| strong.contains(i)))
    };
    test.input(Input::Key(Key::Left));
    assert!(marked(&mut test)[2], "it begins with the latest");
    test.input(Input::Key(Key::Left));
    test.rest();
    test.input(Input::Key(Key::Left));
    assert!(marked(&mut test)[0]);
    for _ in 0..3 {
        test.input(Input::Key(Key::Plus));
    }
    assert_eq!(marked(&mut test)[..2], [true, true]);
    test.input(Input::Key(Key::Enter));
    test.until("what was found", |t| t.viewer.scene().base.len() == 5);
}

#[test]
fn the_timeline_marks_photos_whatever_they_are_grouped_by() {
    let Some(mut test) = Test::with_months() else {
        return;
    };
    for criteria in [
        vec![Criterion::Device],
        vec![Criterion::Month],
        vec![Criterion::Device, Criterion::Year],
        vec![],
    ] {
        let mut new = test.shared.preferences().clone();
        new.criteria = criteria.clone();
        test.shared.change_preferences(new);
        test.until("the grouping", |t| t.viewer.scene().criteria == criteria);
        test.rest();
        let at = test.month(3);
        test.tap(Touch, at);
        let august = taken_in(&test, ["2019-08", "2019-08"]);
        for photo in &august {
            let [x, y] = test.viewer.photo_position(*photo);
            assert!((0.0..800.0).contains(&x) && (0.0..600.0).contains(&y));
        }
        test.input(Input::Key(Key::Home));
        test.rest();
        assert_eq!(test.strong(), august, "{criteria:?}");
        test.tap_control(Touch, UNMARK);
    }
}

#[test]
fn the_timeline_can_be_hidden() {
    let Some(mut test) = Test::with_months() else {
        return;
    };
    let is_there = |t: &Test| t.viewer.target_rect(TIMELINE).is_some();
    assert!(is_there(&test));
    test.tap_control(Touch, TIMELINE_BUTTON);
    assert!(!is_there(&test));
    assert_eq!(test.shared.preferences().timeline, Some(false));
    test.input(Input::Key(Key::Timeline));
    test.rest();
    assert!(is_there(&test));
    test.tap_control(Mouse, SETTINGS);
    test.tap_control(Mouse, TIMELINE_SWITCH);
    assert!(!is_there(&test));
    // With no choice of the user, it depends on the window.
    let mut new = test.shared.preferences().clone();
    new.timeline = None;
    test.shared.change_preferences(new);
    test.input(Input::Key(Key::Settings));
    test.rest();
    assert!(is_there(&test));
    test.viewer.resize([360.0, 780.0], 1.0);
    test.rest();
    assert!(!is_there(&test));
    assert!(test.viewer.target_rect(TIMELINE_BUTTON).is_none());
    test.input(Input::Key(Key::Timeline));
    test.rest();
    assert!(
        is_there(&test),
        "also in a narrow window if the user wants it"
    );
}

#[test]
fn a_photo_that_fills_the_window_has_no_timeline() {
    let Some(mut test) = Test::with_months() else {
        return;
    };
    let photo = taken_in(&test, ["2021-01", "2021-01"])[0];
    let at = test.viewer.photo_position(photo);
    test.double_tap(Touch, at);
    assert_eq!(test.viewer.focused(), Some(photo));
    assert!(test.viewer.target_rect(TIMELINE).is_none());
    test.input(Input::Key(Key::Home));
    test.rest();
    assert!(test.viewer.target_rect(TIMELINE).is_some());
}

#[test]
fn the_timeline_fits_into_every_window() {
    let Some(mut test) = Test::with_months() else {
        return;
    };
    let mut new = test.shared.preferences().clone();
    new.timeline = Some(true);
    test.shared.change_preferences(new);
    for size in [
        [320.0, 320.0],
        [360.0, 780.0],
        [200.0, 150.0],
        [90.0, 700.0],
        [1.0, 1.0],
        [1280.0, 800.0],
        [5120.0, 720.0],
    ] {
        test.viewer.resize(size, 1.0);
        test.rest();
        test.viewer.set_tabs(&["Library", "Another", "Third"], 1);
        test.tab_to(TIMELINE);
        test.input(Input::Key(Key::Left));
        for open in [false, true] {
            if open {
                test.input(Input::Key(Key::Settings));
            }
            test.rest();
            for (id, rect) in test.viewer.targets().iter().filter(|(id, _)| *id >= 1600) {
                let hidden = rect.w <= 0.0 || rect.h <= 0.0;
                let inside = rect.x >= -0.5 && rect.x + rect.w <= size[0] + 0.5;
                let inside = inside && rect.y >= -0.5 && rect.y + rect.h <= size[1] + 0.5;
                assert!(hidden || inside, "{id} at {rect:?} in {size:?}, {open}");
            }
        }
        test.input(Input::Key(Key::Settings));
        test.viewer.set_tabs(&["Library"], 0);
        test.input(Input::Key(Key::Escape));
        test.rest();
    }
}

/// Identifiers from notices.rs and finder.rs.
const SHOW: u64 = 1 << 33;
const ON_THIS_DAY: u64 = 1650;

#[test]
fn photos_of_this_day_in_earlier_years_are_offered_once() {
    let Some(mut test) = Test::new() else { return };
    // Some days around it count as well, so it does not matter if midnight passes.
    let today = memories_catalog::backup::today().unwrap();
    let dates: Vec<String> = (1..=4)
        .map(|years| {
            let day = Criterion::Day.date_label(today - years * 365).unwrap();
            format!("{} 10:00:00", day.replace('-', ":"))
        })
        .collect();
    let all: Vec<(&str, &str)> = dates.iter().map(|date| (date.as_str(), "One")).collect();
    for kind in [Touch, Mouse] {
        if kind == Touch {
            test.add_dated(&all);
            // It is only looked for at times, so open the search by hand here.
            test.input(Input::Key(Key::Search));
            test.rest();
            test.tap_control(kind, ON_THIS_DAY);
        } else {
            // The engine may have said it as well.
            test.quiet();
            test.shared.show_on_this_day(4);
            assert_eq!(test.titles(), ["On this day"]);
            test.rest();
            let id = test.card() + SHOW;
            test.tap_control(kind, id);
            assert!(test.titles().is_empty(), "it has done its work");
        }
        test.until("what was found", |t| t.viewer.scene().base.len() == 4);
        assert_eq!(test.viewer.scene().search.trim(), "is:onthisday");
        test.input(Input::Key(Key::Escape));
        test.input(Input::Key(Key::Escape));
        test.until("everything", |t| t.viewer.scene().base.len() == 13);
        test.rest();
    }
}

/// From menu.rs and picker.rs.
const CLOCK: u64 = 1700;
const PICKER_ROW: u64 = 3010;

#[test]
fn the_time_of_a_camera_is_corrected_from_the_menu() {
    let Some(mut test) = Test::with_months() else {
        return;
    };
    let times = |t: &Test| -> Vec<String> {
        let taken = &t.viewer.scene().snapshot.photos.taken;
        let known = taken.iter().filter(|t| **t != memories_engine::NO_DATE);
        let mut all: Vec<String> = known.map(|t| memories_engine::time_text(*t)).collect();
        all.sort();
        all
    };
    let before = times(&test);
    for kind in [Touch, Mouse] {
        let index = taken_in(&test, ["2021-01", "2021-01"])[0];
        test.input(Input::Key(Key::Home));
        test.rest();
        let at = test.viewer.photo_position(index);
        test.menu(kind, at);
        test.tap_control(kind, CLOCK);
        // Two hours before what it says now.
        for _ in 0..5 {
            test.input(Input::Key(Key::Backspace));
        }
        test.write("22:1");
        test.tap_control(kind, PICKER_ROW);
        assert_eq!(times(&test), before, "nothing happens with half a time");
        test.write("0");
        test.tap_control(kind, PICKER_ROW);
        test.until("the right time", |t| times(t) != before);
        let after = times(&test);
        // Two more of the same camera, in May and August of 2019.
        assert!(after.contains(&"2021-01-01 22:10".to_owned()), "{after:?}");
        let changed = after.iter().filter(|time| !before.contains(time));
        assert_eq!(changed.count(), 3, "{after:?}");
        test.input(Input::Key(Key::Undo));
        test.until("undone", |t| times(t) == before);
        test.rest();
        test.quiet();
    }
}

/// From review.rs, toolbar.rs and menu.rs.
const REVIEW_CLOSE: u64 = 1400;
const REVIEW_NEXT: u64 = 1402;
const REVIEW_MARK: u64 = 1404;
const REVIEW_MOVE: u64 = 1405;
const REVIEW_IDENTICAL: u64 = 1406;
const REVIEW_GO_ON: u64 = 1411;
const REVIEW_TOOL: u64 = 1412;
const REVIEW_FILES: u64 = 1420;

impl Test {
    /// Three photos have a copy each, with these names. Those with "stuck" in them cannot
    /// be moved.
    fn with_copies(pixels: [u32; 2], names: [&str; 3]) -> Option<Self> {
        let mut test = Self::with(pixels, true)?;
        for (from, to) in names.into_iter().enumerate() {
            let from = test.photos.join(format!("{from}.jpg"));
            std::fs::copy(from, test.photos.join(format!("{to}.jpg"))).unwrap();
        }
        test.input(Input::Key(Key::Rescan));
        // They can only be compared once they were read.
        test.until("copies", |t| {
            let known = t.viewer.scene().snapshot.photos.len() == 12;
            known && t.shared.progress().thumbs_done == 12 && t.shared.progress().is_idle()
        });
        test.input(Input::Key(Key::FindDuplicates));
        test.until("duplicates", |t| t.viewer.scene().duplicates);
        test.quiet();
        Some(test)
    }

    fn files(&self) -> usize {
        std::fs::read_dir(&self.photos).unwrap().count()
    }

    fn in_bin(&self) -> usize {
        let bin = self.photos.parent().unwrap().join("bin");
        std::fs::read_dir(bin).unwrap().count()
    }

    /// Goes on to the setup, which can take several pages in a small window.
    fn read_promise(&mut self, kind: PointerKind) {
        const NEXT: u64 = 904;
        assert!(self.there(NEXT));
        for _ in 0..12 {
            if self.there(NEXT) {
                self.tap_control(kind, NEXT);
            }
        }
        assert!(!self.there(NEXT));
    }

    fn there(&self, id: u64) -> bool {
        self.viewer.target_rect(id).is_some()
    }

    /// Long enough for the engine to do what it should not.
    fn give_it_time(&mut self) {
        for _ in 0..30 {
            self.frame();
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[test]
fn a_photo_whose_file_is_missing_lets_the_text_behind_it_through() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let away = test.photos.with_file_name("not connected");
    let strength = |t: &Test, index| {
        let layers = t.viewer.layers(index);
        layers.iter().map(|(_, alpha)| *alpha).fold(0.0, f32::max)
    };
    let near = |t: &mut Test| {
        t.input(Input::Key(Key::Home));
        t.input(Input::Key(Key::Escape));
        t.rest();
        let at = t.viewer.photo_position(0);
        t.input(Input::Magnify(at, 4.0));
        t.rest();
    };
    near(&mut test);
    assert_eq!(strength(&test, 0), 1.0);
    std::fs::rename(&test.photos, &away).unwrap();
    test.input(Input::Key(Key::Rescan));
    test.until("the drive is gone", |t| {
        let folders = &t.viewer.scene().snapshot.folders;
        folders.iter().all(|folder| folder.offline)
    });
    test.rest();
    assert!(test.viewer.scene().is_absent(0));
    // From far away it looks like always.
    test.input(Input::Key(Key::Home));
    test.rest();
    assert_eq!(strength(&test, 0), 1.0);
    near(&mut test);
    let longest = |t: &Test| {
        let photo = t.viewer.scene().base[0];
        photo.width.max(photo.height) * t.viewer.view().zoom as f32
    };
    let closer = |t: &mut Test, factor: f32| {
        let at = t.viewer.photo_position(0);
        t.input(Input::Magnify(at, factor));
        t.rest();
    };
    // Its thumbnail has 512 pixels. Well below that, nothing is said yet.
    let factor = 330.0 / longest(&test);
    closer(&mut test, factor);
    assert_eq!(strength(&test, 0), 1.0);
    closer(&mut test, 1.5);
    let faded = strength(&test, 0);
    test.picture("absent");
    assert!((0.4..0.8).contains(&faded), "{faded}");
    for kind in [Mouse, Touch] {
        near(&mut test);
        // The thumbnail fills the window, and nothing shines through.
        let at = test.viewer.photo_position(0);
        test.double_tap(kind, at);
        test.rest();
        assert_eq!(test.viewer.focused(), Some(0));
        assert_eq!(strength(&test, 0), 1.0, "{kind:?}");
        let photo = test.viewer.scene().base[0];
        let zoom = test.viewer.view().zoom as f32;
        let fills = (photo.width * zoom / 800.0).max(photo.height * zoom / 600.0);
        assert!(fills > 0.75, "{fills}");
    }
    // It is back.
    std::fs::rename(&away, &test.photos).unwrap();
    test.input(Input::Key(Key::Rescan));
    test.until("connected", |t| !t.viewer.scene().is_absent(0));
    near(&mut test);
    assert_eq!(strength(&test, 0), 1.0);
}

#[test]
fn a_photo_gets_a_note_a_status_and_a_lens() {
    /// From menu.rs.
    const LENS: u64 = 1725;
    const NOTE: u64 = 1726;
    const STATUS: u64 = 1727;
    let Some(mut test) = Test::new() else { return };
    let photo = test.viewer.scene().photo_id(0);
    let menu = |t: &mut Test, kind, id| {
        t.open(0);
        t.input(Input::Secondary(t.viewer.photo_position(0)));
        t.rest();
        let entry = t.center(id);
        t.input(Input::Down(kind, 7, entry));
        t.input(Input::Up(kind, 7, entry));
        // The line where one types blinks, so it never rests.
        for _ in 0..20 {
            t.frame();
        }
    };
    let tap = |t: &mut Test, kind, id| {
        t.frame();
        let at = t.center(id);
        t.input(Input::Down(kind, 7, at));
        t.input(Input::Up(kind, 7, at));
        t.frame();
    };
    for kind in [Mouse, Touch] {
        menu(&mut test, kind, NOTE);
        test.input(Input::Text("For Anna: the big frame".into()));
        test.input(Input::Key(Key::Enter));
        test.until("the note", |t| {
            let photos = &t.viewer.scene().snapshot.photos;
            photos
                .notes
                .get(&photo)
                .is_some_and(|note| &**note == "For Anna: the big frame")
        });
        test.rest();
        // It is there again to be changed.
        menu(&mut test, kind, NOTE);
        for _ in 0.."For Anna: the big frame".len() {
            test.input(Input::Key(Key::Backspace));
        }
        test.input(Input::Key(Key::Enter));
        test.until("no note", |t| {
            t.viewer.scene().snapshot.photos.notes.is_empty()
        });
        test.rest();

        let status = |t: &Test| -> Vec<String> {
            let fields = &t.viewer.scene().snapshot.fields;
            let all = fields.values_of(fields.status().unwrap()).into_iter();
            let given = all.filter(|value| value.photos.contains(&photo));
            given.map(|value| value.name.clone()).collect()
        };
        menu(&mut test, kind, STATUS);
        test.input(Input::Text("done".into()));
        tap(&mut test, kind, ROWS);
        test.until("done", |t| status(t) == ["Done"]);
        test.rest();
        menu(&mut test, kind, STATUS);
        test.input(Input::Text("Framed".into()));
        test.input(Input::Key(Key::Enter));
        test.until("a new one", |t| status(t) == ["Framed"]);
        test.rest();
        menu(&mut test, kind, STATUS);
        test.input(Input::Key(Key::Up));
        test.input(Input::Key(Key::Enter));
        test.until("none", |t| status(t).is_empty());
        test.rest();

        menu(&mut test, kind, LENS);
        test.input(Input::Text("canon ef 50mm".into()));
        tap(&mut test, kind, ROWS);
        test.until("the lens", |t| {
            let photos = &t.viewer.scene().snapshot.photos;
            photos.fact(photo).lens.is_some() && !photos.edit(photo).lens.known.is_none()
        });
        test.quiet();
        test.input(Input::Key(Key::Undo));
        test.input(Input::Key(Key::Undo));
        test.until("undone", |t| {
            let photos = &t.viewer.scene().snapshot.photos;
            photos.fact(photo).lens.is_none() && photos.edit(photo).is_none()
        });
        test.rest();
    }
}

#[test]
fn a_long_menu_has_more_pages_in_a_small_window() {
    /// From menu.rs.
    const MORE: u64 = 1724;
    let Some(mut test) = Test::new() else { return };
    test.viewer.resize([320.0, 320.0], 1.0);
    // Most of the window is beyond the edge of the screen.
    test.viewer.set_off_screen([0.0, 0.0, 120.0, 150.0]);
    test.input(Input::Key(Key::Home));
    test.rest();
    test.input(Input::Secondary(test.viewer.photo_position(0)));
    test.rest();
    assert!(
        test.viewer.has_popup(),
        "{:?}",
        test.viewer.photo_position(0)
    );
    assert!(
        test.there(MORE) && test.there(MENU_PHOTO),
        "{:?}",
        test.viewer.targets()
    );
    let mut seen = std::collections::BTreeSet::<u64>::new();
    let mut pages = 0;
    while pages == 0 || !test.there(MENU_PHOTO) {
        seen.extend(test.viewer.targets().iter().map(|(id, _)| id));
        let entry = test.center(MORE);
        test.input(Input::Down(Touch, 7, entry));
        test.input(Input::Up(Touch, 7, entry));
        test.rest();
        assert!(test.viewer.has_popup(), "it stays open");
        pages += 1;
        assert!(pages < 9);
    }
    assert!(pages > 1);
    for id in [MENU_PHOTO, MENU_DETAILS, MENU_EDIT, MENU_GROUP_WINDOW] {
        assert!(seen.contains(&id), "{id} is on no page");
    }
}

#[test]
fn a_series_of_exposures_opens_from_the_menu() {
    /// From menu.rs.
    const BRACKET: u64 = 1721;
    const MERGE: u64 = 1722;
    let Some(mut test) = Test::new() else {
        return;
    };
    for (i, (time, bias)) in [(250, 0), (500, -1), (125, 1)].into_iter().enumerate() {
        let shot = memories_testkit::exif::Shot {
            time: [1, time],
            aperture: [8, 1],
            iso: 100,
            bias: [bias, 1],
            focal: 24,
            bracket: true,
            lens: "FE 24-105mm F4 G OSS",
        };
        let file = jpeg(&JpegSpec {
            width: 300,
            height: 200,
            seed: 20,
            exif: Some(Exif {
                make: "SONY",
                model: "ILCE-7M4",
                taken: "2024:07:01 12:00:00",
                orientation: 1,
                gps: None,
                shot: Some(shot),
            }),
            ..Default::default()
        });
        std::fs::write(test.photos.join(format!("DSC0100{i}.jpg")), file).unwrap();
    }
    test.input(Input::Key(Key::Rescan));
    test.until("the series", |t| {
        let scene = t.viewer.scene();
        scene.base.len() == 10 && scene.brackets.len() == 1 && t.shared.progress().is_idle()
    });
    test.quiet();
    let scene = test.viewer.scene();
    let shown = *scene.brackets.keys().next().unwrap();
    let index = (0..10).find(|i| scene.photo_id(*i) == shown).unwrap();
    for kind in [Mouse, Touch] {
        test.open(index);
        let at = test.viewer.photo_position(index);
        test.input(Input::Secondary(at));
        test.rest();
        assert!(test.there(BRACKET));
        let details = test.center(MENU_DETAILS);
        test.input(Input::Down(kind, 7, details));
        test.input(Input::Up(kind, 7, details));
        test.until("how it was exposed", |t| {
            let text = t.viewer.message().unwrap_or_default();
            text.contains("1/250 s · f/8 · ISO 100 · 24 mm · FE 24-105mm")
        });
        test.input(Input::Key(Key::Escape));
        test.open(index);
        let at = test.viewer.photo_position(index);
        test.input(Input::Secondary(at));
        test.rest();
        let entry = test.center(BRACKET);
        test.input(Input::Down(kind, 7, entry));
        test.input(Input::Up(kind, 7, entry));
        test.frame();
        let opened = test.viewer.take_actions();
        assert_eq!(opened.len(), 1, "{opened:?}");
        test.input(Input::Key(Key::Escape));
        test.rest();
        // Merged into one, and back.
        for merged in [true, false] {
            test.open(index);
            let at = test.viewer.photo_position(index);
            test.input(Input::Secondary(at));
            test.rest();
            let entry = test.center(MERGE);
            test.input(Input::Down(kind, 7, entry));
            test.input(Input::Up(kind, 7, entry));
            test.until("the change", |t| {
                t.viewer.scene().snapshot.photos.edit(shown).merged == merged
            });
            test.input(Input::Key(Key::Escape));
            test.rest();
        }
    }
}

/// From resolve.rs and panel.rs.
const RESOLVE_CLOSE: u64 = 1440;
const RESOLVE_BACK: u64 = 1441;
const RESOLVE_SAME: u64 = 1443;
const RESOLVE_DIFFERENT: u64 = 1444;
const RESOLVE_SETTING: u64 = 1661;

#[test]
fn the_user_says_which_photos_are_the_same_picture() {
    for (kind, pixels) in [(Mouse, SIZE), (Touch, [420, 800])] {
        let Some(mut test) = Test::with(pixels, false) else {
            return;
        };
        // One photo turned, and a part of another one.
        let photo = |n: u32| {
            let file = std::fs::read(test.photos.join(format!("{n}.jpg"))).unwrap();
            memories_codec::image::decode(&file).unwrap()
        };
        let (first, whole) = (photo(1).oriented(6), photo(2));
        let (w, h) = (whole.width as usize, whole.height as usize);
        let mut part = memories_codec::image::Image::new(w as u32 * 9 / 10, h as u32 * 9 / 10);
        let wide = part.width as usize * 3;
        for (y, row) in part.rgb.chunks_mut(wide).enumerate() {
            row.copy_from_slice(&whole.rgb[(y + h / 20) * w * 3..][..wide]);
        }
        for (name, image) in [("turned", first), ("part", part)] {
            let file = std::fs::File::create(test.photos.join(format!("{name}.png"))).unwrap();
            let mut encoder = png::Encoder::new(file, image.width, image.height);
            encoder.set_color(png::ColorType::Rgb);
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(&image.rgb).unwrap();
        }
        test.input(Input::Key(Key::Rescan));
        let count = test.viewer.scene().base.len() + 2;
        test.until("the new photos", |t| {
            let prints = &t.viewer.scene().snapshot.photos.fingerprint;
            prints.len() == count && prints.iter().all(|print| *print != 0)
        });
        test.input(Input::Key(Key::FindDuplicates));
        let same = |t: &Test| -> Vec<Option<bool>> {
            let pairs = &t.viewer.scene().snapshot.photos.pairs;
            pairs.values().map(|pair| pair.same).collect()
        };
        // Two of the others look a little alike as well, which is less likely.
        test.until("the search", |t| same(t) == [None; 3]);

        test.input(Input::Key(Key::Settings));
        test.rest();
        test.tap_control(kind, RESOLVE_SETTING);
        test.rest();
        assert!(test.there(RESOLVE_SAME) && !test.there(RESOLVE_BACK));
        test.quiet();
        // Nothing happens by a key that means something elsewhere.
        test.input(Input::Key(Key::Enter));
        test.tap_control(kind, RESOLVE_SAME);
        test.input(Input::Key(Key::Up));
        test.input(Input::Key(Key::Down));
        test.until("all answers", |t| {
            let mut told = same(t);
            told.sort();
            told == [Some(false), Some(true), Some(true)]
        });
        test.rest();
        assert!(!test.there(RESOLVE_SAME), "nothing is left to ask");
        // Two of them are hidden behind the others now.
        test.until("two pictures less", |t| {
            t.viewer.scene().base.len() == count - 2
        });
        // The user thinks again.
        test.tap_control(kind, RESOLVE_BACK);
        test.rest();
        test.input(Input::Key(Key::Left));
        test.input(Input::Key(Key::Down));
        test.rest();
        test.input(Input::Key(Key::Left));
        test.input(Input::Key(Key::Left));
        test.tap_control(kind, RESOLVE_DIFFERENT);
        test.until("all pictures", |t| {
            same(t) == [Some(false); 3] && t.viewer.scene().base.len() == count
        });
        test.tap_control(kind, RESOLVE_CLOSE);
        test.rest();
        assert!(!test.there(RESOLVE_CLOSE));
        test.input(Input::Key(Key::Settings));
        test.rest();
        assert!(!test.there(RESOLVE_SETTING), "there is nothing to decide");
    }
}

#[test]
fn duplicates_go_to_the_bin_only_after_a_question() {
    let Some(mut test) = Test::with_copies(UNSEEN, ["a", "b", "c"]) else {
        return;
    };
    for (round, kind) in [Touch, Mouse].into_iter().enumerate() {
        let files = test.files();
        test.tap_control(kind, REVIEW_TOOL);
        test.until("the files", |t| t.there(REVIEW_FILES + 1));
        test.rest();
        for id in [REVIEW_FILES, REVIEW_FILES + 1, REVIEW_MARK, REVIEW_MOVE] {
            let rect = test.viewer.target_rect(id).unwrap();
            assert!(rect.w >= 47.9 && rect.h >= 47.9, "{id}: {rect:?}");
        }
        // Nothing was chosen yet, so there is nothing to ask.
        test.tap_control(kind, REVIEW_MOVE);
        assert!(!test.there(PICKER_ROW));
        test.tap_control(kind, REVIEW_MARK);
        test.tap_control(kind, REVIEW_MOVE);
        assert!(test.there(PICKER_ROW), "the question");
        test.give_it_time();
        assert_eq!((test.files(), test.in_bin()), (files, round));

        // "Cancel", and then "Move them".
        test.tap_control(kind, PICKER_ROW);
        test.give_it_time();
        assert_eq!((test.files(), test.in_bin()), (files, round));
        test.tap_control(kind, REVIEW_MOVE);
        test.tap_control(kind, PICKER_ROW + 1);
        test.until("the result", |t| t.there(REVIEW_GO_ON));
        assert_eq!((test.files(), test.in_bin()), (files - 1, round + 1));
        test.tap_control(kind, REVIEW_GO_ON);
        test.rest();
        test.tap_control(kind, REVIEW_CLOSE);
        assert!(!test.there(REVIEW_FILES));
        test.quiet();
        test.rest();
    }
}

#[test]
fn duplicates_are_reviewed_with_keys_and_a_refused_file_stays() {
    let Some(mut test) = Test::with_copies(UNSEEN, ["a", "b", "stuck"]) else {
        return;
    };
    let view = test.viewer.view();
    test.tap_control(Mouse, REVIEW_TOOL);
    test.until("the files", |t| t.there(REVIEW_FILES + 1));
    test.rest();
    assert!(test.there(REVIEW_NEXT));
    // The photos behind it cannot be reached.
    test.input(Input::Wheel([400.0, 300.0], 3.0));
    test.input(Input::Magnify([400.0, 300.0], 2.0));
    test.input(Input::Scroll(50.0, 50.0));
    test.input(Input::Secondary([400.0, 300.0]));
    test.input(Input::Key(Key::Plus));
    test.input(Input::Key(Key::Remove));
    test.rest();
    assert_eq!(test.viewer.view(), view);
    assert!(!test.there(PICKER_ROW), "nothing is chosen");

    // Two pictures are chosen, and the third is left alone. Enter answers "Cancel".
    test.input(Input::Key(Key::Enter));
    test.input(Input::Key(Key::Enter));
    test.input(Input::Key(Key::Remove));
    test.input(Input::Key(Key::Enter));
    test.give_it_time();
    assert_eq!((test.files(), test.in_bin()), (12, 0));

    // With all identical ones, but one of them is in use.
    test.tap_control(Mouse, REVIEW_IDENTICAL);
    test.input(Input::Key(Key::Down));
    test.input(Input::Key(Key::Enter));
    test.until("the result", |t| t.there(REVIEW_GO_ON));
    assert_eq!((test.files(), test.in_bin()), (10, 2));
    assert!(test.photos.join("stuck.jpg").exists() && test.photos.join("2.jpg").exists());
    test.input(Input::Key(Key::Enter));
    // Only one picture has copies now.
    test.until("what is left", |t| {
        t.there(REVIEW_FILES + 1) && !t.there(REVIEW_NEXT)
    });
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert!(!test.there(REVIEW_CLOSE));
    assert_eq!(test.viewer.view(), view);
}

#[test]
fn the_files_of_a_picture_are_drawn_beside_each_other() {
    let Some(mut test) = Test::with_copies(SIZE, ["a", "b", "c"]) else {
        return;
    };
    test.tap_control(Mouse, REVIEW_TOOL);
    test.until("the files", |t| t.there(REVIEW_FILES + 1));
    test.rest();
    test.input(Input::Move(Mouse, 7, [5.0, 590.0]));
    test.rest();
    let green = test.green();
    // Both have the same picture, in the upper part of their cards.
    let [a, b] = [0, 1].map(|i| test.viewer.target_rect(REVIEW_FILES + i).unwrap());
    let samples = |rect: memories_ui::Rect| -> Vec<i32> {
        let at = |i: i32| {
            let x = rect.x + rect.w * (0.2 + 0.03 * i as f32);
            green(x as i32, (rect.y + 0.25 * rect.h) as i32)
        };
        (0..20).map(at).collect()
    };
    let (a, b) = (samples(a), samples(b));
    let range = a.iter().max().unwrap() - a.iter().min().unwrap();
    assert!(range > 20, "a picture, not a surface: {a:?}");
    let apart = a.iter().zip(&b).map(|(a, b)| (a - b).abs()).max().unwrap();
    assert!(apart < 40, "{a:?} and {b:?}");
}

/// From panel.rs and dialog.rs.
const CONSOLIDATE: u64 = 1660;
const DIALOG_CLOSE: u64 = 3000;
const DIALOG_NO: u64 = 3010;
const DIALOG_YES: u64 = 3011;
const DIALOG_SWITCH: u64 = 3030;

impl Test {
    /// With the photos outside of the folder of the library, and the settings open.
    fn scattered() -> Option<Self> {
        let mut test = Self::with(UNSEEN, true)?;
        let library = test.photos.parent().unwrap().join("library");
        test.shared.library_picked(library);
        test.tap_control(Mouse, SETTINGS);
        test.until("the button", |t| {
            // It is only there once it is known what is outside.
            t.shared.spread().is_some_and(|spread| spread.photos == 9)
        });
        test.rest();
        Some(test)
    }

    fn moved(&self) -> usize {
        let library = self.photos.parent().unwrap().join("library/photos");
        std::fs::read_dir(library).map_or(0, |entries| entries.count())
    }
}

#[test]
fn consolidating_asks_first_and_can_be_left_in_every_way() {
    let Some(mut test) = Test::scattered() else {
        return;
    };
    for (round, kind) in [Touch, Mouse, Touch, Mouse].into_iter().enumerate() {
        test.tap_control(kind, CONSOLIDATE);
        assert!(test.viewer.has_question());
        assert!(!test.viewer.wants_text(), "no keyboard for a question");
        for id in [DIALOG_CLOSE, DIALOG_NO, DIALOG_YES, DIALOG_SWITCH] {
            let rect = test
                .viewer
                .target_rect(id)
                .unwrap_or_else(|| panic!("{id}"));
            assert!(rect.w >= 47.9 && rect.h >= 47.9, "{id}: {rect:?}");
        }
        assert!(test.viewer.target_rect(CONSOLIDATE).is_none(), "behind it");
        match round {
            0 => test.tap_control(kind, DIALOG_NO),
            1 => test.tap_control(kind, DIALOG_CLOSE),
            2 => test.input(Input::Key(Key::Escape)),
            // The button that changes nothing is chosen at first.
            _ => test.input(Input::Key(Key::Enter)),
        }
        assert!(!test.viewer.has_question());
        test.rest();
        assert!(!test.there(DIALOG_YES), "it has faded out");
        test.give_it_time();
        assert_eq!((test.files(), test.moved()), (9, 0));
    }
    test.tap_control(Touch, CONSOLIDATE);
    test.tap_control(Touch, DIALOG_YES);
    test.until("the move", |t| t.moved() == 9 && t.files() == 0);
    // There is nothing left to do then.
    test.until("the button", |t| {
        t.shared.spread().is_some_and(|spread| spread.photos == 0)
    });
    test.rest();
    assert!(!test.there(CONSOLIDATE));
    assert_eq!(test.viewer.scene().base.len(), 9);
}

#[test]
fn consolidating_needs_enough_free_space() {
    let Some(mut test) = Test::scattered() else {
        return;
    };
    let real = test.shared.spread().unwrap().clone();
    test.tap_control(Mouse, CONSOLIDATE);
    assert!(test.there(DIALOG_YES));
    test.input(Input::Key(Key::Down));
    // The disk gets full while the question is there.
    test.shared.pretend_spread(memories_engine::Spread {
        needed: 5 << 30,
        needed_unique: 3 << 29,
        free: Some(2 << 30),
        total: Some(100 << 30),
        ..real.clone()
    });
    test.viewer.renew_question(&test.shared);
    test.rest();
    assert!(!test.there(DIALOG_YES), "it cannot be pressed");
    assert!(test.there(DIALOG_NO) && test.there(DIALOG_CLOSE));
    // Without duplicates there is room, and the numbers are right at once.
    test.tap_control(Mouse, DIALOG_SWITCH);
    assert!(test.there(DIALOG_YES), "it fits without duplicates");
    test.tap_control(Mouse, DIALOG_SWITCH);
    assert!(!test.there(DIALOG_YES));
    test.input(Input::Key(Key::Down));
    test.input(Input::Key(Key::Enter));
    test.give_it_time();
    assert!(!test.viewer.has_question(), "that was Cancel");
    assert_eq!((test.files(), test.moved()), (9, 0));
}

#[test]
fn a_question_fades_in_and_out() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    // Otherwise the photos move as well.
    test.tap_control(Mouse, SETTINGS);
    test.tap_control(Mouse, MOTION);
    test.tap_control(Mouse, CLOSE);
    let corner = |t: &Test| t.green()(3, 300);
    let plain = corner(&test);
    test.viewer.ask_to_restore("backup.db".into(), None);
    let mut seen = vec![plain];
    for _ in 0..30 {
        test.frame();
        seen.push(corner(&test));
    }
    assert!(seen[30] < plain, "darker behind it");
    test.input(Input::Key(Key::Escape));
    for _ in 0..30 {
        test.frame();
        seen.push(corner(&test));
    }
    assert_eq!(seen[60], plain);
    let steps = seen.windows(2).map(|pair| (pair[0] - pair[1]).abs());
    let whole = (plain - seen[30]).max(1);
    assert!(steps.max().unwrap() * 2 <= whole + 2, "{seen:?}");
}

#[test]
fn controls_behind_a_question_stay_as_they_are() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    test.tap_control(Mouse, SETTINGS);
    test.tap_control(Mouse, MOTION);
    test.tap_control(Mouse, CLOSE);
    test.input(Input::Move(Mouse, 7, [400.0, 590.0]));
    test.rest();
    // Around the first button at the top left.
    let shape = |t: &Test| -> Vec<bool> {
        let green = t.green();
        let ground = green(90, 100);
        (0..80).map(|x| (green(x, 36) - ground).abs() > 6).collect()
    };
    let before = shape(&test);
    test.viewer.ask_to_restore("backup.db".into(), None);
    test.rest();
    let during = shape(&test);
    let changed = before.iter().zip(&during).filter(|(a, b)| a != b).count();
    assert!(changed <= 4, "{changed}: {before:?} and {during:?}");
}

/// From video.rs in `ui`.
const VIDEO_PLAY: u64 = 1500;
const VIDEO_TIME: u64 = 1501;
const VIDEO_ELSEWHERE: u64 = 1504;

impl Test {
    /// Adds a video of ten pictures, each with another gray, that lasts three seconds, and
    /// one that only the operating system could play. Returns their places in the scene.
    fn add_videos(&mut self) -> [usize; 2] {
        self.add_videos_of(10)
    }

    /// As `add_videos`, with a film of so many pictures of 0.3 s each.
    fn add_videos_of(&mut self, count: u8) -> [usize; 2] {
        let gray = |i: u8| {
            let mut image = memories_codec::image::Image::new(320, 240);
            image.rgb.fill(20 + (i % 10) * 20);
            memories_codec::encode::jpeg(&image, 90, None).unwrap()
        };
        let pictures: Vec<Vec<u8>> = (0..count).map(gray).collect();
        let file = memories_testkit::video::avi(&pictures, [320, 240], 300);
        std::fs::write(self.photos.join("film.avi"), file).unwrap();
        let other = memories_testkit::video::mp4(&Default::default());
        std::fs::write(self.photos.join("other.mp4"), other).unwrap();
        self.input(Input::Key(Key::Rescan));
        self.until("the videos", |t| {
            t.viewer.scene().base.len() == 11 && t.shared.progress().is_idle()
        });
        self.quiet();
        self.rest();
        let scene = self.viewer.scene();
        ["AVI", "MP4"].map(|kind| {
            let mut all = 0..scene.base.len();
            all.find(|i| scene.kinds(*i) == [kind]).unwrap()
        })
    }

    /// Whether this computer has a font for them.
    fn has_emoji(&self) -> bool {
        More::find(vec![('🎉', true)]).is_colorful()
    }

    /// A tap after which the film goes on. [`Test::tap`] would wait for its end.
    fn touch_and_go(&mut self, kind: PointerKind, at: Point) {
        self.input(Input::Down(kind, 7, at));
        self.frame();
        self.input(Input::Up(kind, 7, at));
        self.frame();
    }

    /// Opens a photo in the whole window. A video changes all the time, so this does not
    /// wait for rest.
    fn watch(&mut self, index: usize) {
        self.input(Input::Key(Key::Home));
        self.rest();
        let at = self.viewer.photo_position(index);
        self.touch_and_go(Mouse, at);
        self.touch_and_go(Mouse, at);
        self.input(Input::Key(Key::Enter));
        for _ in 0..80 {
            self.frame();
        }
        assert_eq!(self.viewer.focused(), Some(index));
    }
}

#[test]
fn a_video_plays_pauses_and_goes_to_any_time() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let [film, other] = test.add_videos();
    test.watch(film);
    test.until("the controls", |t| {
        t.there(VIDEO_PLAY) && t.viewer.video().duration == 3000
    });
    test.until("it plays by itself", |t| {
        let video = t.viewer.video();
        video.playing || video.ended
    });
    // A slow computer may see it only after its three seconds.
    if test.viewer.video().ended {
        test.input(Input::Key(Key::Space));
        test.until("it plays once more", |t| t.viewer.video().playing);
    }
    test.input(Input::Key(Key::Space));
    test.until("it stands", |t| !t.viewer.video().playing);
    test.now += 0.5;
    let line = test.viewer.target_rect(VIDEO_TIME).unwrap();
    test.touch_and_go(Mouse, [line.x + 1.0, line.center()[1]]);
    test.until("the start", |t| t.viewer.video().position < 100);
    test.rest();
    for id in [VIDEO_PLAY, VIDEO_TIME] {
        let rect = test.viewer.target_rect(id).unwrap();
        assert!(rect.w >= 47.9 && rect.h >= 47.9, "{id}: {rect:?}");
    }
    let middle = |t: &Test| t.green()(400, 250);
    let start = middle(&test);

    for kind in [Touch, Mouse] {
        // Near its end, with a tap on the line.
        let line = test.viewer.target_rect(VIDEO_TIME).unwrap();
        test.tap(kind, [line.x + 0.85 * line.w, line.center()[1]]);
        test.until("that time", |t| t.viewer.video().position > 2000);
        test.until("another picture", |t| (middle(t) - start).abs() > 40);
        // Dragged back to the start.
        let line = test.viewer.target_rect(VIDEO_TIME).unwrap();
        let y = line.center()[1];
        test.drag(kind, [line.x + 0.8 * line.w, y], [line.x + 2.0, y]);
        // Windows goes to that very millisecond, and not to a picture.
        test.until("the start", |t| t.viewer.video().position < 100);
        test.until("the first picture", |t| (middle(t) - start).abs() < 8);

        let at = test.center(VIDEO_PLAY);
        test.touch_and_go(kind, at);
        test.until("it plays", |t| {
            t.viewer.video().playing && t.viewer.video().position > 300
        });
        // A tap on the picture pauses it, and it stays open.
        test.touch_and_go(kind, [400.0, 250.0]);
        test.until("it stands", |t| !t.viewer.video().playing);
        test.give_it_time();
        let state = test.viewer.video();
        assert!(!state.playing && !state.ended, "{state:?}");
        test.now += 0.5;
        assert_eq!(test.viewer.focused(), Some(film));
        test.rest();
    }
    test.input(Input::Key(Key::Space));
    test.until("the end", |t| t.viewer.video().ended);
    test.input(Input::Key(Key::Space));
    test.until("again from the start", |t| {
        t.viewer.video().playing && t.viewer.video().position < 1500
    });

    // Another one ends it, and has no controls if it cannot be played here.
    test.watch(other);
    assert!(!test.viewer.video().playing);
    if !cfg!(windows) {
        test.until("the button", |t| t.there(VIDEO_ELSEWHERE));
        assert!(!test.there(VIDEO_PLAY));
        test.tap_control(Touch, VIDEO_ELSEWHERE);
        let expected = Action::OpenFile(test.photos.join("other.mp4"));
        assert_eq!(test.viewer.take_actions(), [expected]);
    }
    // A photo has nothing of all this.
    let photo = (0..11).find(|i| ![film, other].contains(i)).unwrap();
    test.watch(photo);
    test.give_it_time();
    assert!(!test.there(VIDEO_PLAY) && !test.there(VIDEO_ELSEWHERE));
}

#[test]
fn a_video_plays_as_soon_as_it_is_larger_than_its_thumbnail() {
    let Some(mut test) = Test::new() else { return };
    // Long, so that a slow computer does not see only its end.
    let [film, other] = test.add_videos_of(200);
    test.until("the thumbnail", |t| t.shared.progress().is_idle());
    let longest = |t: &Test| {
        let base = &t.viewer.scene().base[film];
        base.width.max(base.height) as f64 * t.viewer.view().zoom
    };
    let wheel = |t: &mut Test, steps: f32| {
        let at = t.viewer.photo_position(film);
        t.input(Input::Wheel(at, steps));
        for _ in 0..40 {
            t.frame();
        }
    };
    // Its thumbnail has 320 pixels, which is all there is. On the way there, it is opened,
    // and nobody notices.
    while longest(&test) < 150.0 {
        wheel(&mut test, 1.0);
    }
    assert!(longest(&test) < 290.0);
    test.until("it is ready", |t| t.viewer.video().duration == 60_000);
    // Its length is written on it, and moves with it, also between two pixels.
    assert!(test.shared.preferences().smooth && test.viewer.has_moving_letters());
    for _ in 0..30 {
        test.frame();
    }
    assert!(!test.viewer.video().playing);
    assert!(!test.there(VIDEO_PLAY));
    assert_eq!(test.viewer.focused(), None);

    while longest(&test) < 310.0 {
        wheel(&mut test, 1.0);
    }
    test.until("it plays", |t| t.viewer.video().playing);
    assert!(test.there(VIDEO_PLAY));
    // The user has the last word.
    test.input(Input::Key(Key::Space));
    test.until("it stands", |t| !t.viewer.video().playing);
    wheel(&mut test, 1.0);
    assert!(!test.viewer.video().playing);
    test.input(Input::Key(Key::Space));
    test.until("it plays again", |t| t.viewer.video().playing);

    // It goes on as long as it is in the window.
    test.input(Input::Key(Key::Home));
    test.until("small again", |t| {
        longest(t) < 290.0 && t.viewer.videos() == 1
    });
    test.input(Input::Magnify([1.0, 1.0], 40.0));
    for _ in 0..3 {
        test.frame();
    }
    assert_eq!(test.viewer.videos(), 0, "nothing of it can be seen");
    test.input(Input::Key(Key::Home));
    test.rest();
    assert_eq!(test.viewer.video(), &Default::default());

    // One that cannot be played here says nothing before it is large.
    let at = test.viewer.photo_position(other);
    test.input(Input::Magnify(at, 1.5));
    test.give_it_time();
    assert!(!test.there(VIDEO_ELSEWHERE));
}

#[test]
fn a_photo_below_a_resting_mouse_is_loaded_before_it_is_opened() {
    let Some(mut test) = Test::new() else { return };
    // In a view of many, nobody looks at a single one.
    let at = test.viewer.photo_position(4);
    test.input(Input::Move(Mouse, 7, at));
    for _ in 0..60 {
        test.frame();
        assert!(!test.viewer.is_loading(test.viewer.scene().photo_id(4)));
    }
    // Closer, but not towards a photo, which would be loaded for that.
    test.input(Input::Move(Mouse, 7, [1.0, 599.0]));
    test.input(Input::Magnify([1.0, 1.0], 1.8));
    test.rest();
    let inside = |t: &Test, i: usize| {
        let [x, y] = t.viewer.photo_position(i);
        (100.0..700.0).contains(&x) && (150.0..450.0).contains(&y)
    };
    let index = (0..9).find(|i| inside(&test, *i)).unwrap();
    let photo = test.viewer.scene().photo_id(index);
    let at = test.viewer.photo_position(index);
    test.input(Input::Move(Mouse, 7, at));
    test.frame();
    assert!(!test.viewer.is_loading(photo), "the mouse may only pass");
    test.until("the original", |t| t.viewer.is_loading(photo));
    assert_eq!(
        (test.viewer.focused(), test.viewer.selected()),
        (None, None)
    );
}

#[test]
fn a_video_ends_when_it_is_left() {
    let Some(mut test) = Test::new() else { return };
    let [film, _] = test.add_videos();
    test.watch(film);
    test.until("it plays", |t| t.viewer.video().playing);
    // Nobody hears a tab that is not in front.
    test.viewer.leave();
    test.until("it stands", |t| !t.viewer.video().playing);
    test.input(Input::Key(Key::Space));
    test.until("it plays", |t| t.viewer.video().playing);
    // Out of the window.
    test.input(Input::Key(Key::Home));
    for _ in 0..60 {
        test.frame();
    }
    test.input(Input::Magnify([1.0, 1.0], 60.0));
    for _ in 0..3 {
        test.frame();
    }
    assert_eq!(test.viewer.videos(), 0);
    test.input(Input::Key(Key::Home));
    test.rest();
    assert!(!test.viewer.video().playing);
}

#[test]
fn videos_play_beside_each_other_until_they_are_out_of_the_window() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let gray = |i: u8| {
        let mut image = memories_codec::image::Image::new(320, 240);
        image.rgb.fill(20 + i * 2);
        memories_codec::encode::jpeg(&image, 90, None).unwrap()
    };
    let pictures: Vec<Vec<u8>> = (0..600).map(|i| gray((i % 100) as u8)).collect();
    // Long enough for a slow computer, and different.
    for (i, name) in ["one.avi", "two.avi"].iter().enumerate() {
        let file = memories_testkit::video::avi(&pictures[i..], [320, 240], 300);
        std::fs::write(test.photos.join(name), file).unwrap();
    }
    test.input(Input::Key(Key::Rescan));
    test.until("the videos", |t| {
        t.viewer.scene().base.len() == 11 && t.shared.progress().is_idle()
    });
    test.quiet();
    test.rest();
    let scene = test.viewer.scene();
    let all = 0..scene.base.len();
    let films: Vec<usize> = all.filter(|i| scene.kinds(*i) == ["AVI"]).collect();
    let frames = |t: &mut Test, count: usize| {
        for _ in 0..count {
            t.frame();
        }
    };
    // The first is opened by two clicks.
    let at = test.viewer.photo_position(films[0]);
    test.touch_and_go(Mouse, at);
    test.touch_and_go(Mouse, at);
    test.until("the first plays", |t| t.viewer.videos() == 1);
    // Out again, until both are in the window, and in on the other one.
    let seen = |t: &Test| {
        let [x, y] = t.viewer.photo_position(films[1]);
        (60.0..740.0).contains(&x) && (100.0..500.0).contains(&y)
    };
    while !seen(&test) {
        test.input(Input::Wheel([400.0, 300.0], -1.0));
        frames(&mut test, 30);
    }
    assert_eq!(test.viewer.videos(), 1, "it goes on");
    let longest = |t: &Test, i: usize| {
        let base = &t.viewer.scene().base[films[i]];
        base.width.max(base.height) as f64 * t.viewer.view().zoom
    };
    while longest(&test, 1) < 310.0 {
        let at = test.viewer.photo_position(films[1]);
        test.input(Input::Wheel(at, 1.0));
        frames(&mut test, 30);
    }
    let [x, y] = test.viewer.photo_position(films[0]);
    let away = longest(&test, 0) as f32 * 0.7;
    let out = x < -away || y < -away || x > 800.0 + away || y > 600.0 + away;
    let count = if out { 1 } else { 2 };
    test.until("the second plays", |t| {
        t.viewer.video().playing && t.viewer.videos() == count
    });
    test.picture("videos");
    // Both are out of the window.
    test.input(Input::Magnify([1.0, 1.0], 60.0));
    frames(&mut test, 3);
    assert_eq!(test.viewer.videos(), 0);
}

#[test]
fn a_nearly_full_disk_is_told_once_and_can_be_silenced() {
    let Some(mut test) = Test::new() else { return };
    let disk = memories_engine::LowSpace {
        folder: "/photos".into(),
        free: 5 << 30,
        total: 100 << 30,
    };
    let title = "The disk is nearly full";
    test.shared.show_low_space(&disk);
    test.rest();
    assert_eq!(test.titles(), [title]);
    // It stays until the user has seen it.
    for _ in 0..1200 {
        test.frame();
    }
    assert_eq!(test.titles(), [title]);
    let card = test.card();
    for id in [card, card + SILENCE] {
        let rect = test.viewer.target_rect(id).unwrap();
        assert!(rect.w >= 47.9 && rect.h >= 47.9, "{rect:?}");
    }
    test.tap_control(Touch, card);
    test.rest();
    assert!(test.titles().is_empty());
    test.shared.show_low_space(&disk);
    test.rest();
    let card = test.card();
    test.tap_control(Mouse, card + SILENCE);
    test.tap_control(Mouse, card);
    test.rest();
    test.shared.show_low_space(&disk);
    assert!(test.titles().is_empty(), "never again");
}

const EDIT_TABS: u64 = 4000;
const EDIT_TURNS: u64 = 4010;
const EDIT_ANGLE: u64 = 4020;
const EDIT_SHAPES: u64 = 4030;
const EDIT_COLORS: u64 = 4040;
const EDIT_LENS: u64 = 4052;
const EDIT_KNOWN: u64 = 4054;
/// From menu.rs.
const CORRECT_LENS: u64 = 1723;
const EDIT_GRAY: u64 = 4050;
const EDIT_MORE: u64 = 4051;
const EDIT_COMPARE: u64 = 4061;
const SHOW_EDITED: u64 = 4064;
const SHOW_ORIGINAL: u64 = 4065;
const EDIT_CANCEL: u64 = 4062;
const EDIT_DONE: u64 = 4063;
const EDIT_CORNER: u64 = 4070;
const MENU_EDIT: u64 = 1710;
const MENU_COPY_EDIT: u64 = 1711;
const MENU_PASTE_EDIT: u64 = 1712;
const MENU_RESET_EDIT: u64 = 1713;
const MENU_TURNS: u64 = 1714;

impl Test {
    fn edit_of(&self, index: usize) -> memories_engine::Edit {
        let scene = self.viewer.scene();
        scene.snapshot.photos.edit(scene.photo_id(index))
    }

    /// Four for each pixel.
    fn bytes(&mut self) -> Vec<u8> {
        let pixels = self.pixels();
        let row = (SIZE[0] * 4).next_multiple_of(256) as usize / 4;
        let rows = pixels.chunks(row).flat_map(|row| &row[..SIZE[0] as usize]);
        rows.flat_map(|pixel| pixel.to_le_bytes()).collect()
    }

    /// Everything that is loaded shows the photo as it is now.
    fn until_shown(&mut self, index: usize) {
        self.until("the changed photo", |t| {
            let scene = t.viewer.scene();
            let photo = scene.photo_id(index);
            t.shared.progress().is_idle() && t.shared.original_opacity(photo, t.now) == Some(1.0)
        });
        self.rest();
    }
}

#[test]
fn a_photo_is_changed_in_the_editor() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let before = std::fs::read(test.photos.join("4.jpg")).unwrap();
    for kind in [Touch, Mouse] {
        test.input(Input::Key(Key::Home));
        test.rest();
        let at = test.viewer.photo_position(4);
        test.tap(kind, at);
        test.input(Input::Key(Key::Enter));
        test.rest();
        test.input(Input::Secondary([400.0, 300.0]));
        test.rest();
        test.tap_control(kind, MENU_EDIT);
        test.until("the photo", |t| t.viewer.editor().unwrap().is_ready());
        test.rest();
        // Everything can be reached with a finger.
        for (id, rect) in test.viewer.targets() {
            assert!(rect.w >= 47.4 && rect.h >= 47.4, "{id}: {rect:?}");
        }
        let at = test.center(EDIT_TURNS + 1);
        test.tap(kind, at);
        let edit = |t: &Test| t.viewer.editor().unwrap().edit;
        assert_eq!(edit(&test).turns, 1);
        // Upright now, so the corner is dragged inwards from there.
        let corner = test.center(EDIT_CORNER);
        let to = [corner[0] + 30.0, corner[1] + 70.0];
        test.drag(kind, corner, to);
        let [l, t, r, b] = edit(&test).crop;
        assert!(l > 3000 && t > 3000 && r == u16::MAX && b == u16::MAX);
        // Straight down as well.
        let corner = test.center(EDIT_CORNER);
        test.drag(kind, corner, [corner[0], corner[1] + 40.0]);
        assert!(edit(&test).crop[1] > t + 1000);
        let line = test.viewer.target_rect(EDIT_ANGLE).unwrap();
        let y = line.center()[1];
        test.drag(kind, line.center(), [line.center()[0] + 40.0, y]);
        assert!(edit(&test).angle > 100, "{:?}", edit(&test));
        let at = test.center(EDIT_SHAPES + 1);
        test.tap(kind, at);
        let (w, h) = edit(&test).size((900, 600));
        assert!(w.abs_diff(h) <= 1, "a square: {w} x {h}");

        let at = test.center(EDIT_TABS + 1);
        test.tap(kind, at);
        let line = test.viewer.target_rect(EDIT_COLORS).unwrap();
        test.tap(kind, [line.x + 0.8 * line.w, line.center()[1]]);
        assert!(edit(&test).light.brightness > 30);
        let at = test.center(EDIT_GRAY);
        test.tap(kind, at);
        assert!(edit(&test).light.gray);
        let at = test.center(EDIT_TABS + 2);
        test.tap(kind, at);
        for i in 0..2 {
            let line = test.viewer.target_rect(EDIT_LENS + i).unwrap();
            test.tap(kind, [line.x + 0.85 * line.w, line.center()[1]]);
        }
        let lens = edit(&test).lens;
        assert!(lens.bend > 40 && lens.corners > 40, "{lens:?}");
        // Without the buttons, which answer to the pointer.
        let photo = |t: &mut Test| {
            let mut bytes = t.bytes();
            bytes
                .chunks_mut(SIZE[0] as usize * 4)
                .for_each(|row| row[450 * 4..].fill(0));
            bytes
        };
        let shown = photo(&mut test);
        let at = test.center(EDIT_COMPARE);
        test.tap(kind, at);
        assert!(photo(&mut test) != shown, "the photo as it was");
        test.tap(kind, at);
        assert!(photo(&mut test) == shown);
        // With gray, all three colors are the same in the middle of the photo.
        let rect = test.viewer.editor().unwrap().crop_rect();
        let place = |[x, y]: Point| (y as usize * SIZE[0] as usize + x as usize) * 4;
        let look = |pixels: &[u8], rect: Rect| -> Vec<f32> {
            let mut out = Vec::new();
            for i in 1..8 {
                for j in 1..8 {
                    let x = rect.x + rect.w * i as f32 / 8.0;
                    let y = rect.y + rect.h * j as f32 / 8.0;
                    // A few pixels together, because the size is another one.
                    let near = (-2..=2).flat_map(|a| (-2..=2).map(move |b| (a, b)));
                    let sum: f32 = near
                        .map(|(a, b)| pixels[place([x + a as f32, y + b as f32])] as f32)
                        .sum();
                    out.push(sum / 25.0);
                }
            }
            out
        };
        let at = place(rect.center());
        assert!(shown[at].abs_diff(shown[at + 1]) < 2 && shown[at].abs_diff(shown[at + 2]) < 2);

        // Nothing changes until the user is done.
        assert!(test.edit_of(4).is_none());
        let chosen = edit(&test);
        let in_editor = look(&shown, rect);
        let at = test.center(EDIT_DONE);
        test.tap(kind, at);
        test.until("the end", |t| t.viewer.editor().is_none());
        assert_eq!(test.edit_of(4), chosen);
        test.input(Input::Key(Key::Enter));
        test.until_shown(4);
        // The photo looks as it did in the editor.
        let photo = test.viewer.scene().base[4];
        let zoom = test.viewer.view().zoom as f32;
        let (w, h) = (photo.width * zoom, photo.height * zoom);
        let [x, y] = test.viewer.photo_position(4);
        let rect = Rect::new(x - w / 2.0, y - h / 2.0, w, h);
        let outside = look(&test.bytes(), rect);
        let pairs = in_editor.iter().zip(&outside);
        let far = pairs.map(|(a, b)| (a - b).abs()).sum::<f32>() / outside.len() as f32;
        assert!(far < 6.0, "{far}");

        test.input(Input::Key(Key::Undo));
        test.until("the original", |t| t.edit_of(4).is_none());
    }
    assert_eq!(std::fs::read(test.photos.join("4.jpg")).unwrap(), before);
}

/// The brightness of red at 49 places of a part of the window, a few pixels together.
fn look(pixels: &[u8], rect: Rect) -> Vec<f32> {
    let place = |x: f32, y: f32| (y as usize * SIZE[0] as usize + x as usize) * 4;
    let mut out = Vec::new();
    for (i, j) in (1..8).flat_map(|i| (1..8).map(move |j| (i, j))) {
        let x = rect.x + rect.w * i as f32 / 8.0;
        let y = rect.y + rect.h * j as f32 / 8.0;
        let near = (-2..=2).flat_map(|a| (-2..=2).map(move |b| (a as f32, b as f32)));
        let sum: f32 = near.map(|(a, b)| pixels[place(x + a, y + b)] as f32).sum();
        out.push(sum / 25.0);
    }
    out
}

#[test]
fn a_known_lens_is_corrected_in_the_editor() {
    use memories_testkit::exif::Shot;
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let shot = |lens| Shot {
        time: [1, 100],
        aperture: [4, 1],
        iso: 100,
        bias: [0, 1],
        focal: 24,
        bracket: false,
        lens,
    };
    for (name, lens) in [
        ("known", "FE 24-105mm F4 G OSS"),
        ("strange", "XY 24-99mm F4"),
    ] {
        let file = jpeg(&JpegSpec {
            width: 900,
            height: 600,
            seed: 60 + name.len() as u64,
            exif: Some(Exif {
                make: "SONY",
                model: "ILCE-7M4",
                taken: if name == "known" {
                    "2024:07:01 12:00:00"
                } else {
                    "2024:07:02 12:00:00"
                },
                orientation: 1,
                gps: None,
                shot: Some(shot(lens)),
            }),
            ..Default::default()
        });
        std::fs::write(test.photos.join(format!("{name}.jpg")), file).unwrap();
    }
    test.input(Input::Key(Key::Rescan));
    test.until("two more", |t| {
        t.viewer.scene().base.len() == 11 && t.shared.progress().is_idle()
    });
    test.quiet();
    let place = |t: &Test, day: i64| {
        let scene = t.viewer.scene();
        let photos = &scene.snapshot.photos;
        let taken = |i: &usize| {
            let row = photos.position(scene.photo_id(*i)).unwrap();
            photos.taken[row].div_euclid(86_400) == day
        };
        (0..11).find(taken).unwrap()
    };
    // The first and the second of July 2024.
    let (known, strange) = (place(&test, 19_905), place(&test, 19_906));
    let edit = |t: &mut Test, index| {
        t.input(Input::Key(Key::Home));
        t.rest();
        t.open(index);
        t.input(Input::Secondary([400.0, 300.0]));
        t.rest();
        t.tap_control(Mouse, MENU_EDIT);
        t.until("the photo", |t| t.viewer.editor().unwrap().is_ready());
        t.rest();
        let at = t.center(EDIT_TABS + 2);
        t.tap(Mouse, at);
    };
    edit(&mut test, strange);
    test.wait();
    assert!(!test.there(EDIT_KNOWN), "nobody has measured it");
    test.input(Input::Key(Key::Escape));
    test.rest();

    edit(&mut test, known);
    test.until("the lens", |t| t.there(EDIT_KNOWN));
    let rect = test.viewer.editor().unwrap().crop_rect();
    let plain = look(&test.bytes(), rect);
    let at = test.center(EDIT_KNOWN);
    test.tap(Touch, at);
    test.rest();
    let lens = test.viewer.editor().unwrap().edit.lens;
    assert!(!lens.known.is_none());
    let in_editor = look(&test.bytes(), rect);
    let at = test.center(EDIT_DONE);
    test.tap(Mouse, at);
    test.until("the end", |t| t.viewer.editor().is_none());
    assert_eq!(test.edit_of(known).lens, lens);
    test.input(Input::Key(Key::Enter));
    test.until_shown(known);
    // The photo looks as it did in the editor.
    let photo = test.viewer.scene().base[known];
    let zoom = test.viewer.view().zoom as f32;
    let (w, h) = (photo.width * zoom, photo.height * zoom);
    let [x, y] = test.viewer.photo_position(known);
    let outside = look(&test.bytes(), Rect::new(x - w / 2.0, y - h / 2.0, w, h));
    // The one in the middle, because the pattern has hard edges, which some of the places hit.
    let mut far: Vec<f32> = in_editor
        .iter()
        .zip(&outside)
        .map(|(a, b)| (a - b).abs())
        .collect();
    far.sort_by(f32::total_cmp);
    assert!(far[24] < 6.0, "{far:?}");
    let mean = |all: &[f32]| all.iter().sum::<f32>() / all.len() as f32;
    let brighter = mean(&in_editor) - mean(&plain);
    assert!(brighter > 3.0, "the corners are not: {brighter}");

    // The same for many from the menu, and undone.
    test.input(Input::Key(Key::Undo));
    test.until("the original", |t| t.edit_of(known).is_none());
    test.input(Input::Key(Key::Home));
    test.rest();
    test.input(Input::Wheel([400.0, 330.0], -3.0));
    test.rest();
    test.input(Input::Key(Key::Select));
    let corners = [[2.0, 70.0], [798.0, 70.0], [798.0, 598.0], [2.0, 598.0]];
    test.input(Input::Down(Mouse, 7, corners[0]));
    for corner in corners {
        test.input(Input::Move(Mouse, 7, corner));
    }
    test.input(Input::Up(Mouse, 7, corners[3]));
    test.rest();
    // One of the others can be behind the buttons.
    let photo = test.viewer.scene().photo_id(known);
    let chosen = test.viewer.chosen();
    assert!(chosen.len() > 1 && chosen.contains(&photo), "{chosen:?}");
    test.input(Input::Secondary(test.viewer.photo_position(known)));
    test.rest();
    let entry = test.center(CORRECT_LENS);
    test.input(Input::Down(Mouse, 7, entry));
    test.input(Input::Up(Mouse, 7, entry));
    test.until("it is corrected", |t| t.edit_of(known).lens == lens);
    // An older one can stay while the mouse is on it.
    test.until("the news", |t| {
        t.titles().contains(&"Lens corrected in 1 photo")
    });
}

/// The shader of the editor puts the colors together as everything else does.
#[test]
fn colored_edges_are_the_same_in_the_editor() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let (width, height) = (900u32, 600u32);
    // Rings, which are wide enough for places that are not exactly the same.
    let light = |i: u32| {
        let (x, y) = ((i % width) as f32 - 450.0, (i / width) as f32 - 300.0);
        (127.0 + 90.0 * (x.hypot(y) / 22.0).sin()) as u8
    };
    let rings: Vec<u8> = (0..width * height).flat_map(|i| [light(i); 3]).collect();
    let file = std::fs::File::create(test.photos.join("rings.png")).unwrap();
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&rings).unwrap();
    writer.finish().unwrap();
    test.input(Input::Key(Key::Rescan));
    test.until("one more", |t| {
        t.viewer.scene().base.len() == 10 && t.shared.progress().is_idle()
    });
    test.quiet();
    let scene = test.viewer.scene();
    let newest = scene.snapshot.photos.id.iter().max().copied().unwrap();
    // Much more than any lens does.
    let known =
        memories_engine::KnownLens::new([0.0; 3], [0.0; 3], [0.03, 0.0, 0.01, 0.0, -0.04, 0.0]);
    let edit = memories_engine::Edit {
        lens: memories_engine::Lens {
            known,
            ..Default::default()
        },
        ..Default::default()
    };
    test.shared.edit(vec![newest], edit);
    let place = |t: &Test| {
        let scene = t.viewer.scene();
        (0..10).find(|i| scene.photo_id(*i) == newest).unwrap()
    };
    test.until("the change", |t| !t.edit_of(place(t)).is_none());
    let index = place(&test);
    test.open(index);
    test.input(Input::Key(Key::Enter));
    test.until_shown(index);
    test.rest();
    let colors = |bytes: &[u8], rect: Rect| -> Vec<[f32; 3]> {
        let at = |i: usize, sides: usize| 0.1 + 0.8 * i as f32 / (sides - 1) as f32;
        let places = (0..77).map(|i| (at(i % 11, 11), at(i / 11, 7)));
        let row = SIZE[0] as usize * 4;
        places
            .map(|(u, v)| {
                let (x, y) = (rect.x + u * rect.w, rect.y + v * rect.h);
                let pixel = y as usize * row + x as usize * 4;
                std::array::from_fn(|c| bytes[pixel + c] as f32)
            })
            .collect()
    };
    let photo = test.viewer.scene().base[index];
    let zoom = (test.viewer.view().zoom * test.viewer.photo_swell(index)) as f32;
    let (w, h) = (photo.width * zoom, photo.height * zoom);
    let [x, y] = test.viewer.photo_position(index);
    let outside = colors(&test.bytes(), Rect::new(x - w / 2.0, y - h / 2.0, w, h));
    test.input(Input::Key(Key::Edit));
    test.until("the photo", |t| t.viewer.editor().unwrap().is_ready());
    test.rest();
    let rect = test.viewer.editor().unwrap().crop_rect();
    let inside = colors(&test.bytes(), rect);
    for color in 0..3 {
        let apart = |a: &[[f32; 3]], b: &[[f32; 3]], other: usize| -> f32 {
            let mut all: Vec<f32> = (a.iter().zip(b))
                .map(|(a, b)| (a[color] - b[other]).abs())
                .collect();
            all.sort_by(f32::total_cmp);
            all[all.len() / 2]
        };
        let same = apart(&inside, &outside, color);
        assert!(same < 9.0, "{color}: {same}");
        // Without it, all three would be gray.
        let gray = apart(&outside, &outside, 1);
        assert!(color == 1 || gray > 12.0, "{color}: {gray}");
    }
}

#[test]
fn a_changed_photo_can_be_seen_as_it_is_in_its_file() {
    let Some(mut test) = Test::new() else { return };
    test.open(4);
    // Nothing to show of a photo that was not changed.
    test.input(Input::Key(Key::Original));
    test.rest();
    assert!(test.viewer.editor().is_none() && !test.there(SHOW_ORIGINAL));

    test.input(Input::Key(Key::Turn(true)));
    test.until("the button", |t| t.there(SHOW_ORIGINAL));
    test.tap_control(Touch, SHOW_ORIGINAL);
    test.until("the file", |t| {
        t.viewer.editor().is_some_and(|editor| editor.is_ready())
    });
    test.rest();
    // It only looks: keys that change do nothing.
    test.input(Input::Key(Key::Turn(true)));
    let editor = test.viewer.editor().unwrap();
    assert!(editor.only_original && !editor.is_changed());
    test.tap_control(Mouse, SHOW_EDITED);
    test.until("back", |t| t.viewer.editor().is_none());
    test.until("the button again", |t| t.there(SHOW_ORIGINAL));
    test.input(Input::Key(Key::Original));
    assert!(test.viewer.editor().is_some());
    test.input(Input::Key(Key::Original));
    test.until("back", |t| t.viewer.editor().is_none());
}

#[test]
fn the_editor_asks_before_changes_are_lost() {
    let Some(mut test) = Test::new() else { return };
    let at = test.viewer.photo_position(4);
    test.tap(Mouse, at);
    // Without changes, it only closes.
    for key in [Key::Escape, Key::Enter] {
        test.input(Input::Key(Key::Edit));
        test.rest();
        assert!(test.viewer.editor().is_some());
        test.input(Input::Key(key));
        test.rest();
        assert!(test.viewer.editor().is_none() && !test.viewer.has_question());
    }
    test.input(Input::Key(Key::Edit));
    test.until("the photo", |t| t.viewer.editor().unwrap().is_ready());
    test.input(Input::Key(Key::Turn(true)));
    // Nothing behind it is reached.
    test.input(Input::Key(Key::Digit(5)));
    test.input(Input::Wheel([300.0, 200.0], 5.0));
    let view = test.viewer.view();
    let at = test.center(EDIT_CANCEL);
    test.tap(Touch, at);
    assert!(test.viewer.has_question());
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert!(test.viewer.editor().is_some(), "still there");
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert!(test.viewer.has_question());
    let discard = test.viewer.targets().iter().map(|(id, _)| *id);
    let discard = discard
        .filter(|id| (3010..3020).contains(id))
        .max()
        .unwrap();
    test.tap_control(Touch, discard);
    assert!(test.viewer.editor().is_none());
    assert_eq!(test.viewer.view(), view);
    assert!(test.edit_of(4).is_none() && test.viewer.scene().marks.is_empty());
}

#[test]
fn photos_are_turned_at_once_and_changes_are_copied() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let at = test.viewer.photo_position(4);
    test.tap(Mouse, at);
    test.input(Input::Key(Key::Enter));
    test.until_shown(4);
    // Right of the middle before, and below it after a turn to the right.
    let wide = test.longest(4) as f32;
    let before = test.green()(500, 300);
    test.input(Input::Key(Key::Turn(true)));
    test.until("the turn", |t| t.edit_of(4).turns == 1);
    // In the very next picture, although nothing of it was loaded yet.
    let [x, y] = test.viewer.photo_position(4);
    let at = y + 100.0 / wide * test.longest(4) as f32;
    let near = test.green()(x as i32, at as i32);
    assert!((near - before).abs() < 40, "{near} and {before}");
    test.input(Input::Key(Key::Enter));
    test.until_shown(4);

    // To two others, by the menu.
    test.input(Input::Secondary([400.0, 300.0]));
    test.rest();
    assert!(!test.there(MENU_PASTE_EDIT));
    test.tap_control(Touch, MENU_COPY_EDIT);
    test.input(Input::Key(Key::Home));
    test.rest();
    for index in [1, 7] {
        let at = test.viewer.photo_position(index);
        test.input(Input::Secondary(at));
        test.rest();
        assert!(!test.there(MENU_RESET_EDIT));
        test.tap_control(Mouse, MENU_PASTE_EDIT);
        test.until("the same", |t| t.edit_of(index) == t.edit_of(4));
    }
    let at = test.viewer.photo_position(7);
    test.input(Input::Secondary(at));
    test.rest();
    test.tap_control(Touch, MENU_TURNS);
    test.until("turned back", |t| t.edit_of(7).is_none());
    let at = test.viewer.photo_position(1);
    test.input(Input::Secondary(at));
    test.rest();
    test.tap_control(Touch, MENU_RESET_EDIT);
    test.until("the original", |t| t.edit_of(1).is_none());
}

#[test]
fn the_editor_fits_into_small_windows() {
    let Some(mut test) = Test::new() else { return };
    let at = test.viewer.photo_position(4);
    test.tap(Mouse, at);
    test.input(Input::Key(Key::Edit));
    test.until("the photo", |t| t.viewer.editor().unwrap().is_ready());
    for size in [
        [360.0, 740.0],
        [740.0, 360.0],
        [320.0, 480.0],
        [320.0, 320.0],
    ] {
        test.viewer.resize(size, 1.0);
        test.rest();
        for tab in 0..2 {
            let at = test.center(EDIT_TABS + tab);
            test.tap(Touch, at);
            // Page by page, if not everything fits.
            let mut found = std::collections::HashSet::new();
            for _ in 0..8 {
                for (id, rect) in test.viewer.targets() {
                    found.insert(*id);
                    assert!(rect.w >= 47.4 && rect.h >= 47.4, "{size:?} {id}: {rect:?}");
                    let handle = (EDIT_CORNER..EDIT_CORNER + 9).contains(id);
                    let inside = rect.x >= -3.0 && rect.x + rect.w <= size[0] + 3.0;
                    let inside = inside && rect.y >= -3.0 && rect.y + rect.h <= size[1] + 3.0;
                    assert!(inside || handle, "{size:?} {id}: {rect:?}");
                }
                if test.there(EDIT_MORE) {
                    let at = test.center(EDIT_MORE);
                    test.tap(Touch, at);
                }
            }
            let expected = match tab {
                0 => (EDIT_TURNS..EDIT_TURNS + 4).chain([EDIT_ANGLE]).collect(),
                _ => (EDIT_COLORS..EDIT_COLORS + 6)
                    .chain([EDIT_GRAY])
                    .collect::<Vec<_>>(),
            };
            assert!(
                expected.iter().all(|id| found.contains(id)),
                "{size:?} {tab}"
            );
            assert!(found.contains(&EDIT_DONE) && found.contains(&EDIT_CANCEL));
            let photo = test.viewer.editor().unwrap().crop_rect();
            assert!(photo.w > 40.0 && photo.h > 40.0, "{size:?}: {photo:?}");
        }
    }
}

const ARRIVALS: u64 = 4101;
const ARRIVALS_CLOSE: u64 = 4200;
const ARRIVALS_ALONE: u64 = 4203;
const ARRIVALS_CARDS: u64 = 4210;

#[test]
fn an_import_is_shown_and_completed() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    // It does not open by itself in a small window, or for what was there before.
    assert!(test.viewer.arrivals().is_none());
    test.tap_control(Touch, SETTINGS);
    test.tap_control(Touch, ARRIVALS);
    let groups = |t: &Test| t.viewer.arrivals().map_or(0, |groups| groups.len());
    assert_eq!(groups(&test), 1);
    for (id, rect) in test.viewer.targets() {
        assert!(rect.w >= 47.4 && rect.h >= 47.4, "{id}: {rect:?}");
    }
    // None of the photos says anything, so they get a camera and a date.
    test.tap_control(Touch, ARRIVALS_CARDS + 1);
    test.input(Input::Text("Old Kodak".into()));
    test.rest();
    test.input(Input::Key(Key::Enter));
    test.until("the camera", |t| {
        let camera = t
            .viewer
            .arrivals()
            .and_then(|all| all.first()?.camera.clone());
        camera.is_some_and(|(_, name)| name == "Old Kodak")
    });
    test.rest();
    test.tap_control(Mouse, ARRIVALS_CARDS + 2);
    test.input(Input::Text("1998-07-04".into()));
    test.rest();
    test.input(Input::Key(Key::Enter));
    test.until("the date", |t| {
        t.viewer
            .arrivals()
            .is_some_and(|all| all[0].undated == 0 && all[0].told == 9)
    });
    test.rest();
    test.input(Input::Key(Key::Undo));
    test.until("without it", |t| {
        t.viewer.arrivals().is_some_and(|all| all[0].undated == 9)
    });
    test.tap_control(Touch, ARRIVALS_CARDS);
    assert!(matches!(
        test.viewer.take_actions()[..],
        [Action::OpenTab(..)]
    ));
    test.tap_control(Touch, ARRIVALS_CLOSE);
    assert!(test.viewer.arrivals().is_none());

    // In a large one it comes with the next import, unless the user does not want that.
    test.viewer.resize([1200.0, 700.0], 1.0);
    for (n, open) in [(0, true), (1, false)] {
        let folder = test.photos.parent().unwrap().join(format!("more {n}"));
        std::fs::create_dir(&folder).unwrap();
        let file = jpeg(&JpegSpec {
            width: 500,
            height: 500 + 40 * n,
            seed: 50 + n as u64,
            ..Default::default()
        });
        std::fs::write(folder.join("new.jpg"), file).unwrap();
        test.shared.folder_picked(None, folder);
        let count = 10 + n as usize;
        test.until("the photo", |t| {
            t.viewer.scene().snapshot.photos.len() == count && t.shared.progress().is_idle()
        });
        test.rest();
        assert_eq!(test.viewer.arrivals().is_some(), open);
        if open {
            test.tap_control(Mouse, ARRIVALS_ALONE);
            test.input(Input::Key(Key::Escape));
            test.rest();
            assert!(test.viewer.arrivals().is_none());
        }
    }
}

#[test]
fn a_group_is_put_into_another_one() {
    const NEST: u64 = 1720;
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    for (index, name) in [
        (0, "Magfest"),
        (1, "Magfest"),
        (4, "Anime Boston"),
        (5, "Anime Boston"),
    ] {
        let at = test.viewer.photo_position(index);
        test.tap(Mouse, at);
        test.input(Input::Key(Key::AddToGroup));
        test.input(Input::Text(name.into()));
        test.rest();
        test.input(Input::Key(Key::Enter));
        test.rest();
        test.input(Input::Key(Key::Escape));
        test.rest();
    }
    let mut new = test.shared.preferences().clone();
    new.criteria = vec![Criterion::Field(fields::GROUP)];
    test.shared.change_preferences(new);
    let group = |t: &Test, name: &str| {
        let scene = t.viewer.scene();
        let mut all = scene.labels.iter().zip(&scene.layout.groups);
        all.position(|(label, group)| label == name && !group.alone)
    };
    let depth = |t: &Test, name: &str| {
        group(t, name).map(|index| t.viewer.scene().layout.groups[index].depth)
    };
    test.until("the groups", |t| depth(t, "Magfest").is_some());
    test.input(Input::Key(Key::Home));
    test.rest();
    for (kind, name) in [(Touch, "Magfest"), (Mouse, "Anime Boston")] {
        let at = test.viewer.group_edge(group(&test, name).unwrap());
        test.menu(kind, at);
        test.tap_control(kind, NEST);
        test.input(Input::Text("Conventions".into()));
        test.rest();
        test.input(Input::Key(Key::Enter));
        test.until("it is inside", |t| depth(t, name) == Some(2));
        test.input(Input::Key(Key::Home));
        test.rest();
    }
    let outer = group(&test, "Conventions").unwrap();
    assert_eq!(test.viewer.scene().layout.groups[outer].count, 4);
    test.input(Input::Key(Key::Undo));
    test.until("outside again", |t| depth(t, "Anime Boston") == Some(1));
}

/// From slideshow.rs, menu.rs, toolbar.rs and panel.rs in `ui`.
const SLIDE_BACK: u64 = 4300;
const SLIDE_PAUSE: u64 = 4301;
const SLIDE_NEXT: u64 = 4302;
const SLIDE_SHUFFLE: u64 = 4303;
const SLIDE_FASTER: u64 = 4304;
const SLIDE_CLOSE: u64 = 4306;
const SLIDE_FULL: u64 = 4307;
const SLIDES_BUTTON: u64 = 4310;
const MENU_SLIDES: u64 = 1730;
const KEEP_SLIDES: u64 = 4102;
const START_SLIDES: u64 = 4103;

impl Test {
    /// Presses a control of the slideshow, which only comes once the user does something.
    fn press_in_show(&mut self, kind: PointerKind, id: u64) {
        match kind {
            Mouse => self.input(Input::Move(Mouse, 7, [300.0, 200.0])),
            Touch => self.tap(Touch, [300.0, 200.0]),
        }
        self.input(Input::Move(Mouse, 7, [301.0, 200.0]));
        for _ in 0..30 {
            self.frame();
        }
        let rect = self.viewer.target_rect(id);
        let rect = rect.unwrap_or_else(|| panic!("control {id} is not there"));
        assert!(rect.w >= 47.9 && rect.h >= 47.9, "{id}: {rect:?}");
        self.input(Input::Down(kind, 7, rect.center()));
        self.frame();
        self.input(Input::Up(kind, 7, rect.center()));
        self.frame();
    }

    fn pace(&self) -> (u16, bool) {
        let slides = &self.shared.preferences().slides;
        (slides.seconds, slides.shuffled)
    }
}

#[test]
fn photos_show_one_after_the_other_by_themselves() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    assert!(test.viewer.slide().is_none() && !test.viewer.keeps_awake());
    test.input(Input::Key(Key::Slides));
    test.rest();
    let first = test.viewer.slide().unwrap();
    assert!(test.viewer.keeps_awake() && test.viewer.hides_cursor());
    // The whole photo on black, with nothing else.
    let green = test.green();
    assert_eq!([green(400, 5), green(5, 5), green(795, 595)], [0; 3]);
    assert!((0..8).any(|i| green(100 * i + 50, 300) > 20));
    // Its corner is not round, and there is no frame around it.
    let edge = (green(10, 36) - green(10, 40)).abs();
    assert!(edge < 40, "{edge}");
    assert!((green(1, 35) - green(4, 38)).abs() < 40);
    assert!(!test.there(SETTINGS) && !test.there(SLIDE_NEXT));

    // The next one comes by itself, and neither is dark meanwhile.
    let light = |t: &Test| {
        let green = t.green();
        let all = (0..40).flat_map(|x| (4..26).map(move |y| (x * 20, y * 20)));
        all.map(|(x, y)| green(x, y)).sum::<i32>() / 880
    };
    let before = light(&test);
    // In larger steps, or a slow computer draws for minutes until it is time.
    test.step = 0.2;
    test.until("the next one", |t| t.viewer.slide() != Some(first));
    test.step = 1.0 / 60.0;
    let mut darkest = before;
    for _ in 0..90 {
        test.frame();
        darkest = darkest.min(light(&test));
    }
    test.rest();
    let after = light(&test);
    assert!(
        darkest * 10 > before.min(after) * 6,
        "{before} {darkest} {after}"
    );
}

#[test]
fn a_slideshow_is_controlled_with_fingers_mouse_and_keys() {
    let Some(mut test) = Test::new() else { return };
    test.input(Input::Key(Key::Slides));
    test.rest();
    let first = test.viewer.slide().unwrap();
    // All of them come, and then the first one again.
    let mut seen = vec![first];
    test.input(Input::Key(Key::Right));
    test.rest();
    while test.viewer.slide() != Some(first) {
        seen.extend(test.viewer.slide());
        test.input(Input::Key(Key::Right));
        test.rest();
    }
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), 9);

    for kind in [Mouse, Touch] {
        let here = test.viewer.slide();
        test.press_in_show(kind, SLIDE_PAUSE);
        assert!(!test.viewer.keeps_awake());
        test.step = 0.5;
        for _ in 0..40 {
            test.frame();
        }
        test.step = 1.0 / 60.0;
        assert_eq!(test.viewer.slide(), here);
        test.press_in_show(kind, SLIDE_NEXT);
        assert_ne!(test.viewer.slide(), here);
        test.press_in_show(kind, SLIDE_BACK);
        assert_eq!(test.viewer.slide(), here);
        test.press_in_show(kind, SLIDE_PAUSE);
        let (seconds, shuffled) = test.pace();
        test.press_in_show(kind, SLIDE_SHUFFLE);
        test.press_in_show(kind, SLIDE_FASTER);
        assert_eq!(test.pace().1, !shuffled);
        assert_ne!(test.pace().0, seconds);
        assert_eq!(test.viewer.slide(), here, "it stays");
        test.press_in_show(kind, SLIDE_FULL);
        assert_eq!(test.viewer.take_actions(), [Action::ToggleFullscreen]);
        test.press_in_show(kind, SLIDE_CLOSE);
        test.rest();
        assert!(test.viewer.slide().is_none() && test.there(SETTINGS));
        test.input(Input::Key(Key::Slides));
        test.rest();
    }
    test.input(Input::Key(Key::Space));
    assert!(!test.viewer.keeps_awake());
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert!(test.viewer.slide().is_none());

    // With a button where there is room for it.
    test.viewer.resize([1000.0, 600.0], 1.0);
    test.rest();
    test.tap_control(Touch, SLIDES_BUTTON);
    assert!(test.viewer.slide().is_some());
    // The most important controls fit into a small window.
    test.viewer.resize([360.0, 500.0], 1.0);
    test.press_in_show(Mouse, SLIDE_PAUSE);
    for id in [
        SLIDE_BACK,
        SLIDE_NEXT,
        SLIDE_SHUFFLE,
        SLIDE_FULL,
        SLIDE_CLOSE,
    ] {
        let rect = test.viewer.target_rect(id).unwrap();
        assert!(rect.x >= 0.0 && rect.x + rect.w <= 360.0, "{id}: {rect:?}");
    }
}

#[test]
fn a_window_shows_the_slides_of_its_group() {
    let Some(mut test) = Test::new() else { return };
    let add = |t: &mut Test, photo: memories_engine::PhotoId| {
        let scene = t.viewer.scene();
        let index = (0..scene.base.len()).find(|i| scene.photo_id(*i) == photo);
        let at = t.viewer.photo_position(index.unwrap());
        t.tap(Mouse, at);
        t.input(Input::Key(Key::AddToGroup));
        t.input(Input::Text("Magfest".into()));
        t.rest();
        t.input(Input::Key(Key::Enter));
        t.until("the group", |t| t.values(photo) == ["Magfest"]);
        t.rest();
        t.input(Input::Key(Key::Home));
        t.rest();
    };
    let photos = [0, 1, 2].map(|index| test.viewer.scene().photo_id(index));
    add(&mut test, photos[0]);
    add(&mut test, photos[1]);
    let usual = test.shared.preferences().criteria.clone();
    let mut new = test.shared.preferences().clone();
    new.criteria = vec![Criterion::Field(fields::GROUP)];
    test.shared.change_preferences(new.clone());
    let group = |t: &Test| {
        let mut labels = t.viewer.scene().labels.iter();
        labels.position(|label| label == "Magfest")
    };
    test.until("the group", |t| group(t).is_some());
    test.input(Input::Key(Key::Home));
    test.rest();
    let at = test.viewer.group_edge(group(&test).unwrap());
    test.menu(Touch, at);
    // The window must be there before its photos are.
    let entry = test.center(MENU_SLIDES);
    test.input(Input::Down(Touch, 7, entry));
    test.input(Input::Up(Touch, 7, entry));
    test.frame();
    let actions = test.viewer.take_actions();
    let [Action::OpenSlides(id, title)] = &actions[..] else {
        panic!("expected a slideshow, not {actions:?}");
    };
    assert_eq!(title, "Magfest");
    let size = SIZE.map(|side| side as f32);
    let mut window = Viewer::with_id(&test.shared, *id, size, 1.0);
    window.begin_slides();
    test.windows.push(window);
    test.until("the show", |t| t.windows[0].slide().is_some());
    let bound = test.windows[0].slides().unwrap();
    assert!(bound.is_some());
    // The window of the library goes on as before.
    assert!(test.viewer.slide().is_none());

    // What is added to the group is shown, too.
    new.criteria = usual;
    test.shared.change_preferences(new);
    test.until("by date", |t| group(t).is_none());
    test.rest();
    add(&mut test, photos[2]);
    test.until("three", |t| t.windows[0].scene().base.len() == 3);
    let mut seen = Vec::new();
    for _ in 0..3 {
        seen.extend(test.windows[0].slide());
        test.windows[0].input(&mut test.shared, Input::Key(Key::Right));
        test.rest();
    }
    seen.sort();
    let mut expected = photos.to_vec();
    expected.sort();
    assert_eq!(seen, expected);

    // It is remembered with its screen, and can be started again.
    test.tap_control(Mouse, SETTINGS);
    test.tap_control(Touch, KEEP_SLIDES);
    assert_eq!(test.viewer.take_actions(), [Action::KeepSlides]);
    let place = memories_engine::SlidesPlace {
        group: bound,
        screen: "HDMI 1 at 0, 0".into(),
    };
    test.shared.keep_slides(vec![place.clone()]);
    test.rest();
    assert_eq!(test.shared.slide_places(), [place]);
    test.tap_control(Mouse, START_SLIDES);
    assert_eq!(test.viewer.take_actions(), [Action::StartSlides]);
    let (view, title) = test.shared.open_group(bound.unwrap()).unwrap();
    assert_eq!(title, "Magfest");
    let mut window = Viewer::with_id(&test.shared, view, size, 1.0);
    window.begin_slides();
    test.windows.push(window);
    test.until("the show", |t| t.windows[1].slides() == Some(bound));
    assert!(test.shared.open_group(u32::MAX).is_none());

    // Without any photo left, it ends.
    let folder = test.shared.folders()[0].id;
    test.forget(folder);
    test.until("the end", |t| t.windows.iter().all(|w| w.slide().is_none()));
}

#[test]
fn a_video_in_a_slideshow_plays_to_its_end() {
    let Some(mut test) = Test::new() else { return };
    let [film, _] = test.add_videos();
    let film = test.viewer.scene().photo_id(film);
    let mut new = test.shared.preferences().clone();
    // Shorter than the video.
    new.slides.seconds = 2;
    test.shared.change_preferences(new);
    test.input(Input::Key(Key::Slides));
    test.rest();
    while test.viewer.slide() != Some(film) {
        test.input(Input::Key(Key::Right));
        test.frame();
    }
    test.until("it plays", |t| t.viewer.video().position > 300);
    test.input(Input::Key(Key::Space));
    test.until("it stands", |t| !t.viewer.video().playing);
    test.input(Input::Key(Key::Space));
    test.until("near its end", |t| t.viewer.video().position > 2500);
    assert_eq!(test.viewer.slide(), Some(film));
    test.until("the next one", |t| t.viewer.slide() != Some(film));
}

/// From atlas.rs, toolbar.rs, menu.rs and panel.rs in `ui`.
const MAP_CLOSE: u64 = 4400;
const MAP_ALL: u64 = 4401;
const MAP_CLOSER: u64 = 4402;
const MAP_AWAY: u64 = 4403;
const MAP_SHOW: u64 = 4404;
const MAP_SLIDES: u64 = 4405;
const MAP_APPROACH: u64 = 4406;
const MAP_BUTTON: u64 = 4311;
const MAP_SETTING: u64 = 4104;
const MENU_ON_MAP: u64 = 1731;

impl Test {
    /// More photos, each taken at this latitude and longitude.
    fn add_places(&mut self, all: &[[f64; 2]]) {
        let before = self.viewer.scene().base.len();
        // Test pictures differ by a shift of their colors. With a small one, two are the same
        // picture for the program, which shows them as one once it has compared them.
        let shift = |seed: u64| memories_testkit::Rng(seed).below(256) as i64;
        let mut used: Vec<i64> = (0..9).map(shift).collect();
        let mut apart = move |seed: &u64| {
            let new = shift(*seed);
            let near =
                |old: &i64| (new - old).rem_euclid(256).min((old - new).rem_euclid(256)) < 16;
            let free = !used.iter().any(near);
            used.extend(free.then_some(new));
            free
        };
        // Those that are there have the first ones.
        let seeds: Vec<u64> = (2000..)
            .filter(|seed| apart(seed))
            .take(before - 9 + all.len())
            .collect();
        for (i, at) in all.iter().enumerate() {
            // Those of the same minute could be taken for a burst.
            let taken = format!("2022:07:{:02} 10:00:00", i + 1);
            let file = jpeg(&JpegSpec {
                width: 900,
                height: 600,
                seed: seeds[before - 9 + i],
                exif: Some(Exif {
                    make: "Test",
                    model: "One",
                    taken: &taken,
                    orientation: 1,
                    gps: Some(*at),
                    shot: None,
                }),
                ..Default::default()
            });
            let name = format!("placed {}.jpg", before + i);
            std::fs::write(self.photos.join(name), file).unwrap();
        }
        self.input(Input::Key(Key::Rescan));
        let count = before + all.len();
        self.until("photos with places", |t| {
            t.viewer.scene().base.len() == count && t.shared.progress().thumbs_left == 0
        });
        self.quiet();
        self.input(Input::Key(Key::Home));
        self.rest();
    }

    /// The numbers on the map, from left to right, and where they are.
    fn pins(&self) -> Vec<(usize, Point)> {
        let mut all = self.viewer.map_pins().expect("the map");
        all.sort_by(|a, b| a.0.center()[0].total_cmp(&b.0.center()[0]));
        all.iter().map(|(rect, n)| (*n, rect.center())).collect()
    }

    fn counts(&self) -> Vec<usize> {
        self.pins().iter().map(|(count, _)| *count).collect()
    }
}

#[test]
fn photos_are_on_the_map_where_they_were_taken() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let rome = [41.9, 12.5];
    let near = [41.95, 12.55];
    test.add_places(&[rome, rome, near, [40.7, -74.0], [-33.87, 151.2]]);
    test.viewer.resize([800.0, 600.0], 1.0);
    test.input(Input::Key(Key::Map));
    test.until("the places", |t| t.counts() == [1, 3, 1]);
    test.rest();
    // Nothing of the library can be reached behind it.
    assert!(!test.there(SETTINGS));
    for id in [MAP_CLOSE, MAP_ALL, MAP_CLOSER, MAP_AWAY] {
        let rect = test.viewer.target_rect(id).unwrap();
        assert!(rect.w >= 47.9 && rect.h >= 47.9, "{id}: {rect:?}");
    }
    // Land and water look different: the Sahara and the Atlantic.
    let world = test.viewer.map_width();
    let pins = test.pins();
    let green = test.green();
    let at = |latitude: f64, longitude: f64| {
        // From where New York is.
        let project = |latitude: f64, longitude: f64| {
            memories_engine::world::project([latitude, longitude].map(|v| (v * 1e6) as i32))
        };
        let (from, to) = (project(40.7, -74.0), project(latitude, longitude));
        let pixel = |i: usize| pins[0].1[i] as f64 + (to[i] - from[i]) * 800.0 / world;
        green(pixel(0) as i32, pixel(1) as i32)
    };
    let (land, water) = (at(17.0, 24.0), at(-20.0, 75.0));
    assert!((land - water).abs() > 8, "{land} {water}");

    for kind in [Touch, Mouse] {
        // A tap chooses a place, and what can be done with it comes.
        let rome = test.pins()[1].1;
        test.tap(kind, rome);
        assert_eq!(test.viewer.map_chosen().unwrap().len(), 3);
        test.tap_control(kind, MAP_APPROACH);
        test.until("closer", |t| t.counts() == [2, 1]);
        test.rest();
        assert!(test.viewer.map_width() < 0.01);
        assert_eq!(test.viewer.map_chosen().unwrap().len(), 3, "still chosen");
        test.tap_control(kind, MAP_SHOW);
        let actions = test.viewer.take_actions();
        let [Action::OpenTab(_, title)] = &actions[..] else {
            panic!("expected a tab, not {actions:?}");
        };
        assert_eq!(title, "3 photos near Rome");
        test.tap_control(kind, MAP_SLIDES);
        assert!(test.viewer.slide().is_some());
        test.input(Input::Key(Key::Escape));
        test.rest();
        assert!(test.viewer.slide().is_none() && test.viewer.map_pins().is_some());
        test.tap_control(kind, MAP_ALL);
        assert_eq!(test.counts(), [1, 3, 1]);

        // Beside the places, a tap lets go, and dragging moves the map.
        test.tap(kind, [230.0, 330.0]);
        assert!(test.viewer.map_chosen().is_none());
        test.tap_control(kind, MAP_CLOSER);
        let rome = |t: &Test| t.pins().iter().find(|(n, _)| *n == 3).map(|(_, at)| at[0]);
        let before = rome(&test).unwrap();
        // It may glide on for a while afterwards.
        test.drag(kind, [230.0, 330.0], [260.0, 320.0]);
        assert!(rome(&test).is_none_or(|after| after - before > 25.0));
        test.tap_control(kind, MAP_AWAY);
        test.tap_control(kind, MAP_ALL);
        test.double_tap(kind, test.pins()[1].1);
        test.until("closer", |t| t.counts() == [2, 1]);
        test.tap_control(kind, MAP_ALL);
        test.tap(kind, [230.0, 330.0]);
        test.tap_control(kind, MAP_CLOSE);
        assert!(test.viewer.map_pins().is_none() && test.there(SETTINGS));
        test.input(Input::Key(Key::Map));
        test.until("the places", |t| t.counts() == [1, 3, 1]);
        test.rest();
    }
    // The wheel and two fingers.
    let width = test.viewer.map_width();
    test.input(Input::Wheel([400.0, 300.0], 3.0));
    test.rest();
    assert!((width / test.viewer.map_width() - 1.95).abs() < 0.02);
    test.input(Input::Magnify([400.0, 300.0], 0.5));
    test.rest();
    assert!(test.viewer.map_width() > 0.9 * width);

    // With keys: from place to place, closer, and back.
    test.input(Input::Key(Key::Home));
    test.rest();
    test.input(Input::Key(Key::Right));
    assert_eq!(test.viewer.map_chosen().unwrap().len(), 1);
    test.input(Input::Key(Key::Right));
    assert_eq!(test.viewer.map_chosen().unwrap().len(), 3);
    test.input(Input::Key(Key::Enter));
    assert_eq!(test.viewer.take_actions().len(), 1);
    test.input(Input::Key(Key::Escape));
    assert!(test.viewer.map_chosen().is_none());
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert!(test.viewer.map_pins().is_none());
}

#[test]
fn the_map_opens_at_a_photo_and_follows_the_search() {
    let Some(mut test) = Test::new() else { return };
    test.input(Input::Key(Key::Map));
    test.rest();
    assert_eq!(test.counts(), [0; 0], "no photo has a location");
    test.input(Input::Key(Key::Escape));
    test.rest();

    test.add_places(&[[41.9, 12.5], [48.85, 2.35], [48.86, 2.35]]);
    let scene = test.viewer.scene();
    let mut all = 0..scene.base.len();
    let index = all.find(|i| scene.has_location(*i)).unwrap();
    let plain = (0..scene.base.len()).find(|i| !scene.has_location(*i));
    let photo = scene.photo_id(index);
    for kind in [Mouse, Touch] {
        test.menu(kind, test.viewer.photo_position(plain.unwrap()));
        assert!(!test.there(MENU_ON_MAP));
        test.input(Input::Key(Key::Escape));
        test.rest();
        test.menu(kind, test.viewer.photo_position(index));
        test.tap_control(kind, MENU_ON_MAP);
        test.until("the place", |t| t.viewer.map_chosen().is_some());
        let chosen = test.viewer.map_chosen().unwrap();
        assert!(chosen.contains(&photo));
        assert!(test.viewer.map_width() < 0.02, "close enough to see where");
        test.rest();
        test.tap_control(kind, MAP_CLOSE);
    }
    // From the settings, and by a button in wide windows.
    test.tap_control(Touch, SETTINGS);
    test.tap_control(Touch, MAP_SETTING);
    test.until("all places", |t| t.counts() == [2, 1]);
    test.rest();
    test.tap_control(Touch, MAP_CLOSE);
    test.viewer.resize([1000.0, 600.0], 1.0);
    test.rest();
    test.tap_control(Mouse, MAP_BUTTON);
    test.until("all places", |t| t.counts() == [2, 1]);
    test.rest();
    test.tap_control(Mouse, MAP_CLOSE);
    // Only what is found is on the map.
    test.input(Input::Key(Key::Search));
    test.input(Input::Text("near:Rome".into()));
    test.until("Rome", |t| t.viewer.scene().base.len() == 1);
    test.input(Input::Key(Key::Enter));
    test.rest();
    test.input(Input::Key(Key::Map));
    test.until("one place", |t| t.counts() == [1]);
}

/// From sorting.rs, toolbar.rs, menu.rs and panel.rs in `ui`.
const SORT_CLOSE: u64 = 4500;
const SORT_BACK: u64 = 4501;
const SORT_NEXT: u64 = 4502;
const SORT_PICK: u64 = 4503;
const SORT_REJECT: u64 = 4504;
const SORT_NUMBERS: u64 = 4505;
const SORT_NEW_GROUP: u64 = 4506;
const SORT_OTHERS: u64 = 4507;
const SORT_SHOW_PICKED: u64 = 4508;
const SORT_AGAIN: u64 = 4510;
const SORT_TARGETS: u64 = 4520;
const SORT_BUTTON: u64 = 4312;
const MENU_SORT: u64 = 1732;

impl Test {
    fn mark(&self, photo: memories_engine::PhotoId) -> memories_engine::Mark {
        let marks = &self.viewer.scene().marks;
        marks.get(&photo).copied().unwrap_or_default()
    }

    /// The photo that is sorted now.
    fn now(&self) -> memories_engine::PhotoId {
        self.viewer.sorting().expect("a photo to sort")
    }
}

#[test]
fn photos_are_sorted_quickly_with_keys_fingers_and_mouse() {
    let Some(mut test) = Test::new() else { return };
    test.input(Input::Key(Key::Sort));
    test.rest();
    assert!(!test.there(SETTINGS), "nothing behind it can be reached");
    // Keys: each decision goes on at once.
    let first = test.now();
    test.input(Input::Key(Key::Flag(true)));
    let second = test.now();
    assert_ne!(first, second);
    test.input(Input::Key(Key::Down));
    let third = test.now();
    test.input(Input::Key(Key::Digit(4)));
    test.until("the marks", |t| {
        let (a, b, c) = (t.mark(first), t.mark(second), t.mark(third));
        a.picked == Some(true) && b.picked == Some(false) && c.stars == 4
    });
    test.rest();
    // Undo goes back to that photo.
    let fourth = test.now();
    test.input(Input::Key(Key::Undo));
    assert_eq!(test.now(), third);
    test.until("without stars", |t| t.mark(third).stars == 0);
    test.input(Input::Key(Key::Right));
    assert_eq!(test.now(), fourth);
    test.input(Input::Key(Key::Left));
    test.input(Input::Key(Key::Right));
    assert_eq!(test.now(), fourth);

    // Buttons, all large enough.
    for (kind, target, picked) in [(Touch, SORT_PICK, true), (Mouse, SORT_REJECT, false)] {
        for id in [
            SORT_CLOSE,
            SORT_BACK,
            SORT_NEXT,
            SORT_PICK,
            SORT_REJECT,
            SORT_NUMBERS,
        ] {
            let rect = test.viewer.target_rect(id).unwrap();
            assert!(rect.w >= 47.9 && rect.h >= 47.9, "{id}: {rect:?}");
        }
        let photo = test.now();
        test.tap_control(kind, target);
        assert_ne!(test.now(), photo);
        test.until("the mark", |t| t.mark(photo).picked == Some(picked));
        let photo = test.now();
        test.tap_control(kind, SORT_NEXT);
        assert_ne!(test.now(), photo);
        test.tap_control(kind, SORT_BACK);
        assert_eq!(test.now(), photo);
    }
    // Swipes: up picks, and sideways only goes on.
    let photo = test.now();
    let swipe = |test: &mut Test, to: Point| {
        test.input(Input::Down(Touch, 7, [400.0, 300.0]));
        test.frame();
        for i in 1..=4 {
            let at = [0, 1].map(|n| 400.0 - 100.0 * n as f32 + to[n] * i as f32 / 4.0);
            test.input(Input::Move(Touch, 7, at));
            test.frame();
        }
        let end = [400.0 + to[0], 300.0 + to[1]];
        test.input(Input::Up(Touch, 7, end));
        test.frame();
        test.now += 0.5;
        test.rest();
    };
    swipe(&mut test, [-200.0, 0.0]);
    assert_ne!(test.now(), photo);
    swipe(&mut test, [200.0, 0.0]);
    assert_eq!(test.now(), photo);
    swipe(&mut test, [0.0, -150.0]);
    assert_ne!(test.now(), photo);
    test.until("the mark", |t| t.mark(photo).picked == Some(true));

    // Closer, where dragging moves the photo and decides nothing.
    let photo = test.now();
    test.double_tap(Mouse, [400.0, 300.0]);
    swipe(&mut test, [0.0, -150.0]);
    assert_eq!(test.now(), photo);
    test.input(Input::Key(Key::Escape));
    assert_eq!(test.now(), photo, "only back to all of it");

    // To the end, where it says what there is, and through the rest.
    while test.viewer.sorting().is_some() {
        test.input(Input::Key(Key::Right));
    }
    test.rest();
    test.tap_control(Touch, SORT_SHOW_PICKED);
    let actions = test.viewer.take_actions();
    let [Action::OpenTab(_, title)] = &actions[..] else {
        panic!("expected a tab, not {actions:?}");
    };
    assert_eq!(title, "Picked");
    test.tap_control(Mouse, SORT_OTHERS);
    let mut open = 0;
    while let Some(photo) = test.viewer.sorting() {
        assert_eq!(test.mark(photo).picked, None);
        test.input(Input::Key(Key::Flag(false)));
        open += 1;
    }
    assert_eq!(open, 9 - 5);
    test.until("all decided", |t| {
        let marks = t.viewer.scene().marks.values();
        marks.filter(|mark| mark.picked.is_some()).count() == 9
    });
    test.rest();
    test.tap_control(Touch, SORT_AGAIN);
    assert_eq!(test.now(), first);
    test.tap_control(Touch, SORT_CLOSE);
    assert!(test.viewer.sorting().is_none() && test.there(SETTINGS));
}

#[test]
fn photos_are_sorted_into_groups_by_number() {
    let Some(mut test) = Test::new() else { return };
    test.viewer.resize([1000.0, 600.0], 1.0);
    test.rest();
    test.tap_control(Mouse, SORT_BUTTON);
    test.tap_control(Touch, SORT_NUMBERS);
    // The first group has no number yet, so it is asked for.
    let first = test.now();
    test.tap_control(Touch, SORT_NEW_GROUP);
    assert!(test.viewer.wants_text());
    test.input(Input::Text("Magfest".into()));
    test.input(Input::Key(Key::Enter));
    let second = test.now();
    assert_ne!(first, second);
    test.input(Input::Key(Key::AddToGroup));
    test.input(Input::Text("Anime Boston".into()));
    test.input(Input::Key(Key::Enter));
    let third = test.now();
    test.rest();
    // From then on, a number is enough.
    test.input(Input::Key(Key::Digit(2)));
    let fourth = test.now();
    test.tap_control(Mouse, SORT_TARGETS);
    assert_ne!(test.now(), fourth);
    test.input(Input::Key(Key::Digit(7)));
    test.until("the groups", |t| {
        let all = [first, second, third, fourth].map(|photo| t.values(photo).join(" "));
        all == ["Magfest", "Anime Boston", "Anime Boston", "Magfest"]
    });
    let scene = test.viewer.scene();
    assert!(
        scene.marks.is_empty(),
        "no stars, and no number without a group"
    );
    test.input(Input::Key(Key::Sort));
    test.rest();

    // A group has it in its menu, and shows only its own photos.
    let mut new = test.shared.preferences().clone();
    new.criteria = vec![Criterion::Field(fields::GROUP)];
    test.shared.change_preferences(new);
    let group = |t: &Test| {
        let mut labels = t.viewer.scene().labels.iter();
        labels.position(|label| label == "Magfest")
    };
    test.until("the group", |t| group(t).is_some());
    test.input(Input::Key(Key::Home));
    test.rest();
    let at = test.viewer.group_edge(group(&test).unwrap());
    test.menu(Touch, at);
    test.tap_control(Touch, MENU_SORT);
    let mut seen = Vec::new();
    while let Some(photo) = test.viewer.sorting() {
        seen.push(photo);
        test.input(Input::Key(Key::Right));
    }
    seen.sort();
    let mut expected = [first, fourth];
    expected.sort();
    assert_eq!(seen, expected);
}

#[test]
fn names_can_have_any_characters() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let name = "Magfest 🎉 マグ שלום";
    test.tap(Mouse, test.viewer.photo_position(0));
    test.input(Input::Key(Key::AddToGroup));
    test.input(Input::Text(name.into()));
    // A picture of several characters goes with one press.
    test.input(Input::Text("👩‍🚀".into()));
    test.input(Input::Key(Key::Backspace));
    test.rest();
    // The emoji has colors, and the letters around it do not.
    let pixels = test.bytes();
    let vivid = |p: &&[u8]| p[0] > 200 && p[1] > 120 && p[2] < 90;
    let colored = pixels.chunks(4).filter(vivid).count();
    if test.has_emoji() {
        assert!(colored > 15, "{colored}");
    }
    test.input(Input::Key(Key::Enter));
    let photo = test.viewer.scene().photo_id(0);
    test.until("the group", |t| t.values(photo) == [name]);
}

#[test]
fn a_camera_is_offered_and_the_answer_is_remembered() {
    // From notices.rs and panel.rs in `ui`.
    const ONCE: u64 = 1 << 33;
    const ALWAYS: u64 = 1 << 34;
    const IGNORE: u64 = 1 << 35;
    const ASK: u64 = 4106;
    const KNOWN: u64 = 1 << 22;
    let Some(mut test) = Test::new() else { return };
    let library = test.photos.parent().unwrap().join("library");
    let mut new = test.shared.preferences().clone();
    new.library = Some(library.clone());
    test.shared.change_preferences(new);
    // The last of the choices leaves the folders as they are.
    const SAME: u64 = 4113;
    test.tap_control(Touch, SETTINGS);
    test.rest();
    test.tap_control(Mouse, 82);
    test.tap_control(Touch, SAME - 1);
    test.tap_control(Mouse, SAME);
    test.input(Input::Key(Key::Escape));
    test.rest();
    let same = memories_engine::ImportFolders::Same;
    assert_eq!(test.shared.preferences().folders, same);
    let card = test.photos.parent().unwrap().join("card/DCIM");
    let camera = |id: &str| memories_engine::Camera {
        id: id.into(),
        name: format!("Card {id}"),
        folders: vec![card.clone()],
    };
    std::fs::create_dir_all(&card).unwrap();
    let file = jpeg(&JpegSpec {
        width: 900,
        height: 600,
        seed: 77,
        ..Default::default()
    });
    std::fs::write(card.join("DSC1.jpg"), file).unwrap();
    let rules = |t: &Test| -> Vec<(String, bool)> {
        let rules = t.shared.preferences().cameras.iter();
        rules.map(|rule| (rule.id.clone(), rule.always)).collect()
    };
    for (kind, id, answer) in [
        (Touch, "a", IGNORE),
        (Mouse, "b", ALWAYS),
        (Touch, "c", ONCE),
    ] {
        test.shared.offer_camera(camera(id), 1);
        for _ in 0..600 {
            test.frame();
        }
        let title = format!("1 new photo on “Card {id}”");
        assert!(
            test.titles().contains(&title.as_str()),
            "it waits for an answer"
        );
        for button in [ONCE, ALWAYS, IGNORE] {
            let rect = test.viewer.target_rect(test.card() + button).unwrap();
            assert!(rect.w >= 47.9 && rect.h >= 47.9, "{rect:?}");
        }
        let at = test.center(test.card() + answer);
        test.input(Input::Down(kind, 7, at));
        test.frame();
        test.input(Input::Up(kind, 7, at));
        test.frame();
        if answer != IGNORE {
            // The second time, everything is there already.
            test.until("the copy", |t| t.viewer.scene().base.len() == 10);
        }
        test.until("the answer", |t| {
            t.shared.progress().is_idle() && !t.titles().contains(&title.as_str())
        });
        // A notice stays while the mouse is on it.
        test.input(Input::Move(Mouse, 7, [300.0, 500.0]));
        test.quiet();
    }
    assert!(library.join("DCIM/DSC1.jpg").exists() && card.join("DSC1.jpg").exists());
    assert_eq!(rules(&test), [("a".into(), false), ("b".into(), true)]);
    // One that is taken away needs no answer.
    test.shared.offer_camera(camera("d"), 5);
    test.rest();
    test.shared.camera_gone("d");
    test.shared.dismiss_notices();
    test.rest();

    // In the settings, a device can be forgotten, and the question switched off.
    test.tap_control(Touch, SETTINGS);
    test.tap_control(Mouse, KNOWN);
    assert_eq!(rules(&test), [("b".into(), true)]);
    test.tap_control(Touch, ASK);
    assert!(!test.shared.preferences().ask_cameras);
}

#[test]
fn a_group_gets_a_color_for_its_title() {
    const COLORS: u64 = 1740;
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let photo = test.viewer.scene().photo_id(0);
    test.tap(Mouse, test.viewer.photo_position(0));
    test.input(Input::Key(Key::AddToGroup));
    test.input(Input::Text("Magfest".into()));
    test.input(Input::Key(Key::Enter));
    test.until("the group", |t| t.values(photo) == ["Magfest"]);
    let mut new = test.shared.preferences().clone();
    new.criteria = vec![Criterion::Field(fields::GROUP)];
    new.still = true;
    test.shared.change_preferences(new);
    let group = |t: &Test| {
        let mut labels = t.viewer.scene().labels.iter();
        labels.position(|label| label == "Magfest")
    };
    test.until("grouped", |t| group(t).is_some());
    test.quiet();
    test.input(Input::Key(Key::Home));
    test.input(Input::Move(Mouse, 7, [5.0, 300.0]));
    test.rest();
    let color = |t: &Test| -> u8 {
        let values = &t.viewer.scene().snapshot.fields.values;
        values.iter().find(|v| v.name == "Magfest").unwrap().color
    };
    // Clear green, which nothing else on the canvas above the circle has.
    let green = |t: &mut Test| {
        // The lower edge. The title is above the circle.
        let [x, y] = t.viewer.group_edge(group(t).unwrap());
        let pixels = t.bytes();
        let near = |i: usize| {
            let at = [(i % 800) as f32, (i / 800) as f32];
            (at[0] - x).abs() < 60.0 && at[1] < y - 105.0 && at[1] > y - 150.0
        };
        let clear = |p: &[u8]| p[1] as i32 > p[0] as i32 + 50 && p[1] as i32 > p[2] as i32 + 40;
        let all = pixels.chunks(4).enumerate();
        all.filter(|(i, p)| near(*i) && clear(p)).count()
    };
    let before = green(&mut test);
    for kind in [Touch, Mouse] {
        let at = test.viewer.group_edge(group(&test).unwrap());
        test.menu(kind, at);
        for n in 0..10 {
            let rect = test.viewer.target_rect(COLORS + n).unwrap();
            assert!(rect.w >= 47.9 && rect.h >= 47.9, "{n}: {rect:?}");
        }
        // The fifth is green. The same again takes it away.
        test.tap_control(kind, COLORS + 4);
        test.until("the color", |t| color(t) == 5);
        test.input(Input::Move(Mouse, 7, [5.0, 300.0]));
        test.rest();
        let now = green(&mut test);
        assert!(now > before + 15, "{now} after {before}");
        assert!(test.viewer.scene().marks.is_empty(), "photos have none");
        let at = test.viewer.group_edge(group(&test).unwrap());
        test.menu(kind, at);
        test.tap_control(kind, COLORS + 4);
        test.until("none", |t| color(t) == 0);
        test.input(Input::Key(Key::Undo));
        test.until("undone", |t| color(t) == 5);
        test.input(Input::Key(Key::Redo));
        test.until("done again", |t| color(t) == 0);
        test.input(Input::Move(Mouse, 7, [5.0, 300.0]));
        test.quiet();
        test.rest();
    }
}

#[test]
fn what_was_merged_into_a_group_can_be_seen_and_changed() {
    const MERGE_GROUP: u64 = 1729;
    const MERGES: u64 = 1733;
    const CLOSE: u64 = 1750;
    const SEPARATE: u64 = 1753;
    const LEAD: u64 = 1754;
    const UNDO: u64 = 1755;
    const REMOVE: u64 = 1757;
    const SAVE: u64 = 1756;
    const BRANCHES: u64 = 1770;
    const PHOTOS: u64 = 1800;
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    for (index, name) in [(0, "Rome"), (1, "Rome"), (4, "Italy"), (5, "Italy")] {
        test.tap(Mouse, test.viewer.photo_position(index));
        test.input(Input::Key(Key::AddToGroup));
        test.write(name);
        test.input(Input::Key(Key::Enter));
        test.rest();
        test.input(Input::Key(Key::Escape));
        test.rest();
    }
    let mut new = test.shared.preferences().clone();
    new.criteria = vec![Criterion::Field(fields::GROUP)];
    test.shared.change_preferences(new);
    let place = |t: &Test, name: &str| {
        let labels = &t.viewer.scene().labels;
        labels.iter().position(|label| label == name)
    };
    test.until("the groups", |t| {
        place(t, "Rome").is_some() && place(t, "Italy").is_some()
    });
    // The photos of each group, and of those that were merged into it.
    type Known = (String, usize, Vec<(String, usize)>);
    let now = |t: &Test| -> Vec<Known> {
        let known = &t.viewer.scene().snapshot.fields;
        let values = known.values_of(fields::GROUP).into_iter();
        let unions = |v: &memories_engine::Value| {
            let unions = v.unions.iter();
            unions.map(|u| (u.name.clone(), u.photos.len())).collect()
        };
        let mut all: Vec<Known> = values
            .map(|v| (v.name.clone(), v.photos.len(), unions(v)))
            .collect();
        all.sort();
        all
    };
    let of = |name: &str, count, merged: &[(&str, usize)]| {
        let merged = merged
            .iter()
            .map(|(name, count)| (name.to_string(), *count));
        (name.to_string(), count, merged.collect::<Vec<_>>())
    };
    let apart = [of("Italy", 2, &[]), of("Rome", 2, &[])];
    for kind in [Touch, Mouse] {
        assert_eq!(now(&test), apart);
        test.input(Input::Key(Key::Home));
        test.rest();
        let at = test.viewer.group_edge(place(&test, "Italy").unwrap());
        test.menu(kind, at);
        test.tap_control(kind, MERGE_GROUP);
        // The only other one is chosen already.
        test.input(Input::Key(Key::Enter));
        test.rest();
        assert!(test.viewer.has_question());
        test.tap_control(kind, ROWS + 1);
        test.until("one group", |t| now(t) == [of("Rome", 4, &[("Italy", 2)])]);
        test.input(Input::Key(Key::Home));
        test.rest();
        let at = test.viewer.group_edge(place(&test, "Rome").unwrap());
        test.menu(kind, at);
        test.tap_control(kind, MERGES);
        test.rest();
        // One photo of Rome was from Italy. Nothing is saved yet.
        let before = [of("Rome", 4, &[("Italy", 2)])];
        test.tap_control(kind, BRANCHES);
        test.tap_control(kind, PHOTOS);
        test.tap_control(kind, BRANCHES + 1);
        assert!(test.there(UNDO) && test.there(SAVE));
        test.tap_control(kind, UNDO);
        assert!(!test.there(UNDO) && !test.there(SAVE), "nothing is left");
        test.tap_control(kind, BRANCHES);
        test.tap_control(kind, PHOTOS);
        test.tap_control(kind, BRANCHES + 1);
        test.tap_control(kind, BRANCHES + 1);
        test.tap_control(kind, SEPARATE);
        test.give_it_time();
        assert_eq!(now(&test), before);
        // Leaving asks first, and so does saving. "No" keeps the draft.
        for (control, by_key) in [(CLOSE, false), (CLOSE, true), (SAVE, false)] {
            match by_key {
                true => test.input(Input::Key(Key::Escape)),
                false => test.tap_control(kind, control),
            }
            test.rest();
            assert!(test.viewer.has_question());
            test.tap_control(kind, ROWS);
            test.rest();
            assert!(test.there(SAVE) && !test.viewer.has_question());
            assert_eq!(now(&test), before);
        }
        test.tap_control(kind, SAVE);
        test.rest();
        test.tap_control(kind, ROWS + 1);
        test.until("two groups", |t| {
            now(t) == [of("Italy", 3, &[]), of("Rome", 1, &[])]
        });
        test.rest();
        assert!(!test.there(SAVE) && !test.there(UNDO), "all is saved");
        test.tap_control(kind, CLOSE);
        test.rest();
        assert!(!test.there(CLOSE) && !test.viewer.has_question());
        // All of it was one action.
        test.input(Input::Key(Key::Undo));
        test.until("one again", |t| now(t) == before);
        test.rest();

        // The other name, and one photo less. Discarded, then saved.
        for save in [false, true] {
            test.input(Input::Key(Key::Home));
            test.rest();
            let at = test.viewer.group_edge(place(&test, "Rome").unwrap());
            test.menu(kind, at);
            test.tap_control(kind, MERGES);
            test.rest();
            test.tap_control(kind, LEAD);
            test.tap_control(kind, BRANCHES);
            test.tap_control(kind, PHOTOS + 1);
            test.tap_control(kind, REMOVE);
            test.tap_control(kind, if save { SAVE } else { CLOSE });
            test.rest();
            test.tap_control(kind, ROWS + 1);
            if save {
                test.until("both", |t| now(t) == [of("Italy", 3, &[("Rome", 2)])]);
                test.rest();
                test.tap_control(kind, CLOSE);
                test.rest();
                test.input(Input::Key(Key::Undo));
                test.until("neither", |t| now(t) == before);
            } else {
                test.rest();
                test.give_it_time();
                assert!(!test.there(CLOSE));
                assert_eq!(now(&test), before);
            }
        }
        // Everything is taken back.
        test.rest();
        test.input(Input::Key(Key::Undo));
        test.until("two groups again", |t| now(t) == apart);
    }
}

#[test]
fn a_missing_original_is_looked_for_from_the_menu() {
    const FIND_ORIGINAL: u64 = 1728;
    let Some(mut test) = Test::new() else { return };
    let elsewhere = tempfile::tempdir().unwrap();
    let away = elsewhere.path().join("something else");
    std::fs::rename(&test.photos, &away).unwrap();
    test.input(Input::Key(Key::Rescan));
    test.until("the drive is gone", |t| t.viewer.scene().is_absent(0));
    for kind in [Mouse, Touch] {
        test.input(Input::Key(Key::Home));
        test.rest();
        let at = test.viewer.photo_position(0);
        test.menu(kind, at);
        test.tap_control(kind, FIND_ORIGINAL);
        test.until("the question", |t| t.viewer.has_question());
        test.rest();
        test.viewer.take_actions();
        test.tap_control(kind, ROWS + 1);
        test.rest();
        let folder = test.viewer.scene().snapshot.folders[0].id;
        let wanted = [Action::PickFolder(Some(folder))];
        assert_eq!(test.viewer.take_actions(), wanted);
    }
    // Now it is not far from where it was.
    let near = test.photos.with_file_name("Archive").join("photos");
    std::fs::create_dir_all(near.parent().unwrap()).unwrap();
    std::fs::rename(&away, &near).unwrap();
    let at = test.viewer.photo_position(0);
    test.menu(Mouse, at);
    test.tap_control(Mouse, FIND_ORIGINAL);
    test.until("its new place", |t| {
        let folder = &t.viewer.scene().snapshot.folders[0];
        !folder.offline && folder.path == near && !t.viewer.scene().is_absent(0)
    });
    // It is no longer offered.
    test.rest();
    let at = test.viewer.photo_position(0);
    test.menu(Mouse, at);
    assert!(!test.there(FIND_ORIGINAL));
}

/// The original of a photo is shown as soon as any of its files can be read, whichever drive
/// goes away or comes back.
#[test]
fn a_duplicate_on_another_drive_is_opened_instead() {
    for first_goes in [true, false] {
        let Some(test) = Test::with_pixels() else {
            return;
        };
        open_duplicates(test, first_goes);
    }
}

fn open_duplicates(mut test: Test, first_goes: bool) {
    let first = test.photos.clone();
    let second = first.with_file_name("second");
    let away = |path: &std::path::Path| path.with_extension("away");
    std::fs::create_dir(&second).unwrap();
    for file in std::fs::read_dir(&first).unwrap() {
        let file = file.unwrap().path();
        std::fs::copy(&file, second.join(file.file_name().unwrap())).unwrap();
    }
    test.shared.folder_picked(None, second.clone());
    test.until("both folders", |t| {
        let scene = t.viewer.scene();
        let idle = t.shared.progress().is_idle();
        idle && scene.base.len() == 9 && scene.copies.iter().all(|n| *n == 2)
    });
    let offline = |t: &Test| {
        let folders = &t.viewer.scene().snapshot.folders;
        folders.iter().filter(|folder| folder.offline).count()
    };
    // Each time a photo that was not opened before, and not beside one that was, because those
    // are loaded as well. Else its picture would be there already.
    let mut index = 0;
    let mut next = |test: &mut Test| {
        test.input(Input::Key(Key::Home));
        test.rest();
        test.open(index);
        index += 2;
        index - 2
    };
    let (gone, other) = match first_goes {
        true => (&first, &second),
        false => (&second, &first),
    };
    {
        // One of them is away before the photo is opened.
        std::fs::rename(gone, away(gone)).unwrap();
        test.input(Input::Key(Key::Rescan));
        test.until("one is away", |t| offline(t) == 1);
        let one = next(&mut test);
        test.until_shown(one);
        // Gone without anybody noticing, as a drive that was just pulled out.
        std::fs::rename(other, away(other)).unwrap();
        let one = next(&mut test);
        test.give_it_time();
        let photo = test.viewer.scene().photo_id(one);
        assert_eq!(test.shared.original_opacity(photo, test.now), None);
        // The other one is back, while the photo is open, and before a scan saw it leave.
        std::fs::rename(away(other), other).unwrap();
        test.input(Input::Key(Key::Rescan));
        test.until_shown(one);
        // Both are known to be away.
        std::fs::rename(other, away(other)).unwrap();
        test.input(Input::Key(Key::Rescan));
        test.until("both are away", |t| offline(t) == 2);
        let one = next(&mut test);
        test.give_it_time();
        std::fs::rename(away(other), other).unwrap();
        test.until("one is back", |t| offline(t) == 1);
        test.until_shown(one);
        std::fs::rename(away(gone), gone).unwrap();
        test.until("both are back", |t| offline(t) == 0);
        let one = next(&mut test);
        test.until_shown(one);
    }
}

#[test]
fn a_new_version_is_only_looked_for_if_the_user_wants_it() {
    const UPDATES: u64 = 1766;
    const UPDATE: u64 = 1767;
    let Some(mut test) = Test::new() else { return };
    assert!(!test.shared.preferences().updates, "off at first");
    for kind in [Touch, Mouse] {
        test.tap_control(kind, SETTINGS);
        test.turn_to(UPDATES);
        test.tap_control(kind, UPDATES);
        assert!(test.shared.preferences().updates);
        test.tap_control(kind, UPDATES);
        assert!(!test.shared.preferences().updates);
        // Without a program that can be replaced, as in tests, nothing is asked.
        test.tap_control(kind, UPDATE);
        test.give_it_time();
        assert!(test.titles().is_empty() && test.viewer.take_actions().is_empty());
        test.input(Input::Key(Key::Escape));
        test.rest();
    }
}

/// A picture of one color for each person, from left to right.
fn write_faces(path: &Path, faces: &[[u8; 3]]) {
    let (width, height) = (300 * faces.len() as u32, 300);
    let file = std::fs::File::create(path).unwrap();
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().unwrap();
    let row: Vec<u8> = faces.iter().flat_map(|face| face.repeat(300)).collect();
    writer.write_image_data(&row.repeat(300)).unwrap();
    writer.finish().unwrap();
}

#[test]
fn people_are_named_confirmed_and_denied() {
    std::thread::scope(|threads| {
        for kind in [Mouse, Touch] {
            threads.spawn(move || name_people(kind));
        }
    });
}

fn name_people(kind: PointerKind) {
    use memories_engine::{face_model, FACE_MODELS};
    use memories_faces::sample::Colors;
    const FACES: u64 = 1734;
    const FACE_MODEL: u64 = 1769;
    const FORGET_FACES: u64 = 1662;
    const PEOPLE: u64 = 1768;
    const CLOSE: u64 = 1900;
    const BACK: u64 = 1901;
    const TABS: u64 = 1902;
    const NAME: u64 = 1906;
    const YES: u64 = 1907;
    const NO: u64 = 1908;
    const IGNORE: u64 = 1909;
    const LEAVE_OUT: u64 = 1910;
    const TILES: u64 = 2000;
    let write = |photos: &Path| {
        let (red, green) = (|n: u8| [200 + n, 0, 0], |n: u8| [0, 200 + n, 0]);
        let blue = |n: u8| [0, 0, 200 + n];
        let all: [&[[u8; 3]]; 6] = [
            &[red(1), green(1)],
            &[red(2)],
            &[red(3), blue(3)],
            &[green(4)],
            &[green(5), blue(5)],
            &[red(6), green(6), blue(6)],
        ];
        for (i, faces) in all.iter().enumerate() {
            write_faces(&photos.join(format!("{i}.png")), faces);
        }
    };
    let start = |dir: &Path| {
        let models: memories_engine::OpenFaces =
            Arc::new(|_, _, _| Ok((Box::new(Colors), Box::new(Colors))));
        Engine::with_faces(dir.join("data"), GpuImport::Off, models, Arc::new(|| {}))
    };
    let Some(mut test) = Test::with_photos(SIZE, 6, write, start) else {
        return;
    };
    assert_eq!(
        face_model(&test.shared.preferences().face_model),
        &FACE_MODELS[0]
    );
    let photos = |t: &Test, name: &str| {
        let person = t.viewer.scene().snapshot.fields.person(name);
        person.map_or(0, |person| person.photos.len())
    };
    let color = |test: &mut Test, tile: u64| {
        test.rest();
        let [x, y] = test.center(TILES + tile);
        // Above the name, and beside the middle.
        let pixels = test.pixels();
        let at = pixels
            [(y as usize - 20) * (SIZE[0] * 4).next_multiple_of(256) as usize / 4 + x as usize];
        let [r, g, b, _] = at.to_le_bytes();
        (0..3).max_by_key(|i| [r, g, b][*i]).unwrap()
    };

    // Off until the user wants it.
    let library = |test: &mut Test, kind| {
        test.input(Input::Key(Key::Home));
        test.rest();
        test.tap_control(kind, SETTINGS);
        test.rest();
        // The tab of the library.
        test.tap_control(kind, 82);
        test.rest();
    };
    const PERSON: u64 = 4327;
    assert!(!test.there(PERSON));
    library(&mut test, kind);
    assert!(!test.there(FACE_MODEL) && !test.there(FORGET_FACES));
    test.tap_control(kind, PEOPLE);
    test.picture("people");
    test.until("the faces", |t| {
        t.viewer.scene().snapshot.photos.faces.len() == 11
    });
    test.rest();
    test.tap_control(kind, FACE_MODEL);
    test.until("the groups", |t| t.there(TILES + 2));
    test.input(Input::Key(Key::Escape));
    test.rest();
    // The same from the button above the photos, which is there from now on.
    test.input(Input::Key(Key::Escape));
    test.rest();
    test.tap_control(kind, PERSON);
    test.until("the groups again", |t| t.there(TILES + 2));
    // Three people without a name, the most frequent ones first.
    assert!(!test.there(TILES + 3) && !test.there(NAME));
    let first = color(&mut test, 0);
    assert_eq!(color(&mut test, 2), 2);
    test.tap_control(kind, TILES);
    assert_eq!(color(&mut test, 3), first, "the same person");
    // One is left out, and the others get a name.
    test.tap_control(kind, TILES + 1);
    test.tap_control(kind, LEAVE_OUT);
    assert!(!test.there(TILES + 3));
    test.tap_control(kind, NAME);
    test.write("Ruby");
    test.input(Input::Key(Key::Enter));
    test.until("Ruby", |t| photos(t, "Ruby") == 3);
    test.rest();
    // The one that was left out is a guess for her now.
    test.tap_control(kind, TABS);
    test.until("the guess", |t| t.there(TILES) && !t.there(TILES + 1));
    test.tap_control(kind, TILES);
    test.until("to check", |t| t.there(YES));
    assert_eq!(color(&mut test, 0), first);
    test.tap_control(kind, YES);
    test.until("all of her", |t| photos(t, "Ruby") == 4);
    test.rest();
    assert!(
        !test.there(YES) && test.there(TILES + 3),
        "nothing to check"
    );
    // One was a mistake.
    test.tap_control(kind, TILES + 2);
    test.tap_control(kind, NO);
    test.until("one less", |t| photos(t, "Ruby") == 3);
    test.input(Input::Key(Key::Undo));
    test.until("undone", |t| photos(t, "Ruby") == 4);
    test.rest();
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert!(!test.there(BACK), "everyone");

    // Those whom nobody knows are not shown any more.
    test.tap_control(kind, TABS + 1);
    test.until("two", |t| t.there(TILES + 1) && !t.there(TILES + 2));
    test.tap_control(kind, TILES + 1);
    test.tap_control(kind, IGNORE);
    test.until("one", |t| t.there(TILES) && !t.there(TILES + 1));
    test.tap_control(kind, CLOSE);
    test.rest();
    assert!(!test.there(CLOSE));

    // From a photo.
    let scene = test.viewer.scene();
    let both =
        (0..6).find(|i| scene.snapshot.photos.width[scene.layout.photos[*i].row as usize] == 900);
    let at = test.viewer.photo_position(both.unwrap());
    test.menu(kind, at);
    test.tap_control(kind, FACES);
    test.rest();
    assert!(
        test.there(TILES + 1) && !test.there(TILES + 2),
        "one is ignored"
    );
    test.tap_control(kind, TILES + 1);
    test.tap_control(kind, NAME);
    test.write("Gina");
    test.input(Input::Key(Key::Enter));
    test.until("Gina", |t| photos(t, "Gina") == 1);
    test.rest();
    test.tap_control(kind, CLOSE);
    test.rest();

    // Turning it off asks what happens to what was found. First it only turns it off.
    library(&mut test, kind);
    test.tap_control(kind, PEOPLE);
    test.rest();
    assert!(test.viewer.has_question() && test.shared.preferences().people);
    test.picture("off");
    test.tap_control(kind, ROWS + 1);
    test.until("off", |t| !t.shared.preferences().people);
    assert_eq!(test.viewer.scene().snapshot.photos.faces.len(), 11);
    test.input(Input::Key(Key::Escape));
    test.rest();
    // It can still be deleted. A second question follows, whose button has to be held.
    library(&mut test, kind);
    test.tap_control(kind, FORGET_FACES);
    test.rest();
    test.tap_control(kind, ROWS + 1);
    test.rest();
    test.viewer.take_actions();
    let okay = test.center(ROWS + 1);
    test.tap(kind, okay);
    assert!(test.viewer.has_question(), "a tap is not enough");
    test.input(Input::Down(kind, 7, okay));
    for _ in 0..4 * 60 {
        test.frame();
    }
    test.picture("held");
    assert_eq!(test.viewer.take_actions(), []);
    // Letting go begins anew.
    test.input(Input::Up(kind, 7, okay));
    test.rest();
    const IN_BACKUPS: u64 = 3030;
    let backups = kind == Mouse;
    if backups {
        test.tap_control(kind, IN_BACKUPS);
    }
    test.input(Input::Down(kind, 7, okay));
    for _ in 0..6 * 60 {
        test.frame();
    }
    let what = memories_engine::EraseFaces::Everything;
    let expected = Action::EraseFaces(what, backups);
    assert_eq!(test.viewer.take_actions(), [expected]);
    test.input(Input::Up(kind, 7, okay));
    test.rest();
    assert!(!test.viewer.has_question());
}

/// A screen of 480 x 600 at the right of one of 320 x 600, whose window has the controls.
#[test]
fn one_picture_is_shown_on_several_screens() {
    use memories_ui::screens::{arrange, Canvas, Screen};
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let screen = |x: i32, w: u32| Screen {
        name: format!("at {x}"),
        label: String::new(),
        at: [x, 0],
        size: [w, SIZE[1]],
    };
    // Nothing is chosen, so full screen is one screen.
    assert!(test
        .shared
        .set_screens(vec![screen(0, 480), screen(480, 160)]));
    assert!(test.shared.screens_for(Some("at 0")).is_none());
    test.tap_control(Mouse, SETTINGS);
    test.tap_control(Mouse, 81);
    for kind in [Mouse, Touch] {
        for toggle in [1670, 1671] {
            test.tap_control(kind, toggle);
            test.rest();
        }
        let both = test.shared.screens_for(Some("at 480"));
        let names: Option<Vec<String>> = both.map(|all| all.into_iter().map(|s| s.name).collect());
        match kind {
            Mouse => assert_eq!(names.unwrap(), ["at 480", "at 0"]),
            Touch => assert_eq!(names, None),
        }
    }
    for toggle in [1670, 1671] {
        test.tap_control(Mouse, toggle);
    }
    test.input(Input::Key(Key::Escape));
    test.rest();
    let screens = test.shared.screens_for(Some("at 0")).unwrap();
    let place = arrange(&screens);
    // The first one is in the middle.
    assert_eq!(
        (place.size, &place.corners[..]),
        (SIZE, &[[160, 0], [640, 0]][..])
    );
    test.viewer.set_insets([160.0, 0.0, 160.0, 0.0]);
    test.viewer.set_room(Some([480.0, 600.0]));
    test.input(Input::Key(Key::Home));
    test.rest();
    test.open(4);
    test.rest();
    // An opened photo fills the first screen, and not more.
    let photo = test.viewer.scene().base[4];
    let zoom = (test.viewer.view().zoom * test.viewer.photo_swell(4)) as f32;
    assert!(
        (380.0..480.0).contains(&(photo.width * zoom)),
        "{}",
        photo.width * zoom
    );
    assert!((test.viewer.photo_position(4)[0] - 400.0).abs() < 2.0);
    // Everything that can be pressed is on it, and the settings leave the others free.
    let beside = |t: &mut Test| t.bytes()[4 * (800 * 300 + 700)..][..3].to_vec();
    let before = beside(&mut test);
    test.tap_control(Mouse, SETTINGS);
    test.rest();
    let far = beside(&mut test)
        .iter()
        .zip(&before)
        .any(|(a, b)| a.abs_diff(*b) > 3);
    assert!(!far, "the settings are on another screen");
    for (id, rect) in test.viewer.targets().to_vec() {
        let inside = rect.x >= 159.0 && rect.x + rect.w <= 641.0;
        assert!(inside, "{id}: {rect:?}");
    }
    // Close to, it goes on over all of them.
    test.input(Input::Key(Key::Escape));
    test.rest();
    test.input(Input::Wheel([400.0, 300.0], 8.0));
    test.rest();
    let whole = test.bytes();

    // Each window shows its part, pixel by pixel.
    let format = test.texture.format();
    let canvas = Canvas::new(&test.gpu, format, place.size).unwrap();
    test.viewer
        .frame(&mut test.shared, &canvas.view(), test.now);
    let same = |a: &[u8], b: &[u8], from: usize, width: usize| {
        let row = SIZE[0] as usize * 4;
        let rows = a.chunks(row).zip(b.chunks(row));
        rows.map(|(a, b)| {
            let all = a[4 * from..][..4 * width].iter().zip(&b[..4 * width]);
            all.filter(|(a, b)| a.abs_diff(**b) > 3).count()
        })
        .sum::<usize>()
    };
    for (corner, width) in place.corners.iter().zip([480, 160]) {
        let view = test.texture.create_view(&Default::default());
        canvas.show(&test.gpu, &view, *corner);
        let part = test.bytes();
        let other = same(&whole, &part, corner[0] as usize, width);
        assert!(other < 400 * width / 100, "{corner:?}: {other}");
    }
    assert!(Canvas::new(&test.gpu, format, [1 << 20, 100]).is_none());
}

/// The one in the middle stands for a burst, until the user chooses another one.
#[test]
fn another_shot_stands_for_a_burst() {
    const BURST: u64 = 954;
    const BURST_TOP: u64 = 1735;
    let write = |photos: &Path| {
        for seed in 0..6u64 {
            // The last one is alone, and picked.
            let taken = match seed {
                5 => "2024:06:02 12:00:00".to_owned(),
                _ => format!("2024:06:01 12:00:0{seed}"),
            };
            let file = jpeg(&JpegSpec {
                width: 600,
                height: 400,
                seed,
                exif: Some(Exif {
                    make: "Test",
                    model: "One",
                    taken: &taken,
                    orientation: 1,
                    gps: None,
                    shot: None,
                }),
                ..Default::default()
            });
            std::fs::write(photos.join(format!("{seed}.jpg")), file).unwrap();
        }
    };
    let start = |dir: &Path| Engine::start(dir.join("data"), GpuImport::Off, Arc::new(|| {}));
    // Two pictures of six photos.
    let Some(mut test) = Test::with_shown(UNSEEN, [6, 2], write, start) else {
        return;
    };
    let burst = |t: &Test| -> (memories_engine::PhotoId, Vec<memories_engine::PhotoId>) {
        let (top, all) = t.viewer.scene().bursts.iter().next().unwrap();
        (*top, all.clone())
    };
    let (top, all) = burst(&test);
    assert_eq!((all.len(), top), (5, all[2]), "the middle");
    let place = |t: &Test, photo| {
        let scene = t.viewer.scene();
        (0..scene.base.len()).find(|i| scene.photo_id(*i) == photo)
    };
    let alone = (0..2)
        .find(|i| test.viewer.scene().photo_id(*i) != top)
        .unwrap();
    let alone = test.viewer.scene().photo_id(alone);
    let at = test.viewer.photo_position(place(&test, alone).unwrap());
    test.menu(Mouse, at);
    test.tap_control(Mouse, 952);
    test.until("picked", |t| t.viewer.scene().marks.contains_key(&alone));
    for (kind, wanted) in [(Mouse, all[4]), (Touch, all[0])] {
        let (top, _) = burst(&test);
        let at = test.viewer.photo_position(place(&test, top).unwrap());
        test.menu(kind, at);
        assert!(!test.there(BURST_TOP), "only among the shots");
        test.viewer.take_actions();
        // The tab has to be there before the engine answers.
        let button = test.center(BURST);
        test.input(Input::Down(kind, 7, button));
        test.input(Input::Up(kind, 7, button));
        test.frame();
        let actions = test.viewer.take_actions();
        let [Action::OpenTab(id, _)] = actions[..] else {
            panic!("no tab: {actions:?}")
        };
        let view = Viewer::with_id(&test.shared, id, SIZE.map(|side| side as f32), 1.0);
        let main = std::mem::replace(&mut test.viewer, view);
        test.windows.push(main);
        test.until("the shots", |t| t.viewer.scene().base.len() == 5);
        test.rest();
        let at = test.viewer.photo_position(place(&test, wanted).unwrap());
        test.menu(kind, at);
        test.tap_control(kind, BURST_TOP);
        test.viewer = test.windows.pop().unwrap();
        test.until("the other one", |t| {
            t.viewer.scene().bursts.contains_key(&wanted)
        });
        test.rest();
        // Only one of them is picked, and nothing changes for other photos.
        let marks = &test.viewer.scene().marks;
        let picked = |id: &memories_engine::PhotoId| {
            marks.get(id).is_some_and(|mark| mark.picked == Some(true))
        };
        assert!(picked(&alone));
        assert_eq!(all.iter().filter(|id| picked(id)).count(), 1);
    }
}

/// Text is found, marked where it is, and copied.
#[test]
fn words_in_photos_are_marked_and_copied() {
    use memories_reading::sample::{Colors, WORDS};
    const TEXTS: u64 = 1665;
    const FORGET_TEXTS: u64 = 1667;
    const COPY_TEXT: u64 = 1736;
    let write = |photos: &Path| {
        let (red, green, gray) = ([200, 0, 0], [0, 200, 0], [90, 90, 90]);
        write_faces(&photos.join("0.png"), &[gray, red]);
        write_faces(&photos.join("1.png"), &[green, gray]);
        write_faces(&photos.join("2.png"), &[gray, gray]);
    };
    let start = |dir: &Path| {
        let reader: memories_engine::OpenReader = Arc::new(|_| Ok(Box::new(Colors)));
        Engine::with_reader(dir.join("data"), reader, Arc::new(|| {}))
    };
    let Some(mut test) = Test::with_photos(SIZE, 3, write, start) else {
        return;
    };
    let library = |test: &mut Test, kind| {
        test.input(Input::Key(Key::Home));
        test.rest();
        test.tap_control(kind, SETTINGS);
        test.rest();
        // The tab of the library.
        test.tap_control(kind, 82);
        test.rest();
    };
    for kind in [Mouse, Touch] {
        library(&mut test, kind);
        assert!(!test.there(FORGET_TEXTS));
        test.picture("recognition");
        test.tap_control(kind, TEXTS);
        test.until("the texts", |t| t.viewer.scene().words.read == 3);
        assert_eq!(test.viewer.scene().words.pages.len(), 2);
        test.input(Input::Key(Key::Escape));
        test.rest();
        test.shared.search("text:hotel");
        test.until("one of them", |t| {
            t.viewer.scene().base.len() == 1 && !t.viewer.scene().search.is_empty()
        });
        test.rest();
        test.open(0);
        test.input(Input::Key(Key::Enter));
        test.rest();
        // The word is in the right half, at half of the height.
        let photo = test.viewer.scene().base[0];
        let zoom = (test.viewer.view().zoom * test.viewer.photo_swell(0)) as f32;
        let [x, y] = test.viewer.photo_position(0);
        let bytes = test.bytes();
        let color = |u: f32, v: f32| {
            let x = x + (u - 0.5) * photo.width * zoom;
            let y = y + (v - 0.5) * photo.height * zoom;
            let at = 4 * (y as usize * SIZE[0] as usize + x as usize);
            [bytes[at], bytes[at + 1], bytes[at + 2]]
        };
        let (marked, beside) = (color(0.75, 0.5), color(0.75, 0.3));
        assert!(marked[1] > 60 && beside[1] < 40, "{marked:?} {beside:?}");
        let at = test.viewer.photo_position(0);
        test.menu(kind, at);
        test.viewer.take_actions();
        test.tap_control(kind, COPY_TEXT);
        let copied = Action::Copy(WORDS[0].into());
        assert_eq!(test.viewer.take_actions(), [copied]);
        test.rest();
        test.shared.search("");
        test.until("all", |t| t.viewer.scene().base.len() == 3);
        library(&mut test, kind);
        test.tap_control(kind, FORGET_TEXTS);
        test.rest();
        assert!(test.viewer.has_question());
        test.tap_control(kind, ROWS + 1);
        test.until("nothing", |t| {
            t.viewer.scene().words.read == 0 && !t.shared.preferences().texts
        });
        test.input(Input::Key(Key::Escape));
        test.rest();
    }
}

/// The user chooses which graphics card draws, and which ones compute.
#[test]
fn graphics_cards_are_chosen_in_the_settings() {
    const DRAWING: u64 = 1 << 24;
    const COMPUTING: u64 = DRAWING + 1000;
    const DIALOG_BUTTONS: u64 = 3010;
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let card = |key: &str, name: &str, software| memories_engine::Card {
        key: key.into(),
        name: name.into(),
        software,
    };
    let cards = vec![
        card("1:1", "Large one", false),
        card("1:1 #2", "Large one", false),
        card("2:1", "Small one", false),
        card("3:0", "Pretended one", true),
    ];
    test.shared.set_cards(cards);
    for kind in [Mouse, Touch] {
        test.tap_control(kind, SETTINGS);
        test.rest();
        assert_eq!(test.shared.drawing_gpu(), Some(""));
        test.tap_control(kind, DRAWING);
        test.reveal(DRAWING + 3);
        // Automatic, and those that are real.
        assert!(!test.there(DRAWING + 5));
        test.tap_control(kind, DRAWING + 3);
        test.rest();
        // The present one draws until then.
        assert!(test.viewer.take_actions().is_empty());
        test.tap_control(kind, DIALOG_BUTTONS);
        assert!(test.viewer.take_actions().is_empty(), "later");
        test.rest();
        assert_eq!(test.shared.drawing_gpu(), Some("1:1 #2"));
        assert!(!test.there(DRAWING + 1), "the list is closed again");
        test.tap_control(kind, COMPUTING);
        test.tap_control(kind, COMPUTING + 2);
        assert_eq!(test.shared.preferences().spared_gpus, ["1:1", "2:1"]);
        assert!(
            !test.there(COMPUTING + 3),
            "the software cannot be turned off"
        );
        test.picture("cards");
        test.tap_control(kind, COMPUTING);
        test.tap_control(kind, COMPUTING + 2);
        assert!(test.shared.preferences().spared_gpus.is_empty());
        test.tap_control(kind, DRAWING);
        test.tap_control(kind, DRAWING + 1);
        test.rest();
        test.tap_control(kind, DIALOG_BUTTONS + 1);
        assert_eq!(test.viewer.take_actions(), [Action::StartAgain]);
        test.rest();
        test.input(Input::Key(Key::Escape));
        test.rest();
    }
}

/// macOS names the key Cmd.
const SEARCH_NAME: &str = if cfg!(target_os = "macos") {
    "Search and group (Cmd + F)"
} else {
    "Search and group (Ctrl + F)"
};

/// Icons do not say everything, so the name of a button shows once the mouse rests on it, or a
/// finger stays on it.
#[test]
fn a_button_tells_its_name() {
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let search = test.center(1100);
    test.input(Input::Move(Mouse, 0, search));
    test.frame();
    test.frame();
    assert_eq!(test.viewer.shown_name(), None, "not while the mouse passes");
    test.rest();
    assert_eq!(test.viewer.shown_name(), Some(SEARCH_NAME));
    test.picture("name");
    let settings = test.center(SETTINGS);
    test.input(Input::Move(Mouse, 0, settings));
    test.rest();
    assert_eq!(test.viewer.shown_name(), Some("Settings (,)"));
    test.input(Input::Move(Mouse, 0, [400.0, 590.0]));
    test.rest();
    assert_eq!(test.viewer.shown_name(), None);
    // Each button above the photos has a key, which does the same.
    for (id, name, _, key) in memories_ui::TOOLBAR {
        let Some(rect) = test.viewer.target_rect(id) else {
            continue;
        };
        test.input(Input::Move(Mouse, 0, rect.center()));
        test.rest();
        let shown = test.viewer.shown_name().unwrap();
        assert!(shown.starts_with(name) && shown.ends_with(')'), "{shown}");
        if key == Key::Import {
            test.viewer.take_actions();
            test.tap(Mouse, rect.center());
            test.input(Input::Key(key));
            let both = [Action::PickImport, Action::PickImport];
            assert_eq!(test.viewer.take_actions(), both);
        }
    }
    test.input(Input::Move(Mouse, 0, [400.0, 590.0]));
    test.rest();
    test.input(Input::Down(Touch, 7, search));
    for _ in 0..60 {
        test.frame();
    }
    assert_eq!(test.viewer.shown_name(), Some(SEARCH_NAME));
    test.input(Input::Cancel);
    test.rest();
    assert_eq!(test.viewer.shown_name(), None);
}

/// Rectangle, brush and whole groups, from the buttons below the one for choosing, and Shift
/// and Control as in other programs.
#[test]
fn photos_are_chosen_in_several_ways() {
    const WAYS: u64 = 4320;
    const MINUS: u64 = 4324;
    const ALL: u64 = 4325;
    const INVERT: u64 = 4326;
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    let count = |t: &Test| t.viewer.chosen().len();
    let drag = |t: &mut Test, kind, from: Point, to: Point| {
        t.input(Input::Down(kind, 7, from));
        for step in 1..=20 {
            let at = |i: usize| from[i] + (to[i] - from[i]) * step as f32 / 20.0;
            t.input(Input::Move(kind, 7, [at(0), at(1)]));
            t.frame();
        }
        t.input(Input::Up(kind, 7, to));
        t.rest();
    };
    let keys = |t: &mut Test, shift, control| t.input(Input::Modifiers { shift, control });
    let around = |t: &Test, i: usize| {
        let [x, y] = t.viewer.photo_position(i);
        ([x - 9.0, y - 9.0], [x + 9.0, y + 9.0])
    };
    // Not behind the buttons, nor behind the numbers at the bottom.
    let free: Vec<usize> = (0..9)
        .filter(|i| {
            let [x, y] = test.viewer.photo_position(*i);
            x > 200.0 && (140.0..480.0).contains(&y)
        })
        .collect();
    let [a, b, c, ..] = free[..] else {
        panic!("{free:?}")
    };
    for kind in [Touch, Mouse] {
        assert!(!test.there(WAYS));
        test.tap_control(kind, SELECT);
        test.tap_control(kind, WAYS + 1);
        let view = test.viewer.view();
        for (photo, expected) in [(a, 1), (b, if kind == Touch { 2 } else { 1 })] {
            let (from, to) = around(&test, photo);
            drag(&mut test, kind, from, to);
            // A finger adds. The mouse begins anew, as everywhere.
            assert_eq!(count(&test), expected, "{kind:?}");
        }
        assert_eq!(test.viewer.view(), view);
        test.tap_control(kind, ALL);
        assert_eq!(count(&test), 9);
        test.tap_control(kind, MINUS);
        let (from, to) = around(&test, a);
        drag(&mut test, kind, from, to);
        assert_eq!(count(&test), 8);
        test.tap_control(kind, MINUS);
        test.tap_control(kind, INVERT);
        let first = test.viewer.scene().photo_id(a);
        assert_eq!(test.viewer.chosen(), [first]);
        // The brush goes over two of them.
        test.tap_control(kind, INVERT);
        test.tap_control(kind, INVERT);
        test.tap_control(kind, WAYS + 2);
        let (from, to) = (test.viewer.photo_position(b), test.viewer.photo_position(c));
        test.picture("ways");
        drag(&mut test, kind, from, to);
        let chosen = test.viewer.chosen();
        for photo in [b, c] {
            assert!(chosen.contains(&test.viewer.scene().photo_id(photo)));
        }
        // One tap takes the whole day, and another one takes it away.
        test.tap_control(kind, INVERT);
        test.tap_control(kind, WAYS + 3);
        let at = test.viewer.photo_position(a);
        test.tap(kind, at);
        assert_eq!(count(&test), 9);
        test.tap(kind, at);
        assert_eq!(count(&test), 0);
        test.tap_control(kind, WAYS);
        test.tap_control(kind, SELECT);
        test.rest();
        assert!(!test.there(WAYS));
    }
    // With keys, without the buttons.
    let tap = |t: &mut Test, i: usize| {
        let at = t.viewer.photo_position(i);
        t.tap(Mouse, at);
    };
    tap(&mut test, a);
    keys(&mut test, false, true);
    tap(&mut test, b);
    assert_eq!(count(&test), 2, "the one before belongs to it");
    tap(&mut test, b);
    assert_eq!(count(&test), 1);
    keys(&mut test, true, false);
    let (from, to) = around(&test, c);
    drag(&mut test, Mouse, from, [to[0], to[1]]);
    keys(&mut test, false, false);
    test.input(Input::Key(Key::Escape));
    test.rest();
    assert_eq!(count(&test), 0);
    test.input(Input::Key(Key::Escape));
    tap(&mut test, 2);
    keys(&mut test, true, false);
    tap(&mut test, 6);
    assert_eq!(count(&test), 5, "all from one to the other");
    keys(&mut test, false, true);
    let near = |t: &Test, i: usize| around(t, i);
    let (from, to) = near(&test, 4);
    drag(&mut test, Mouse, from, to);
    assert!(count(&test) < 5);
    keys(&mut test, false, false);
    test.input(Input::Key(Key::SelectAll));
    assert_eq!(count(&test), 9);
    test.input(Input::Key(Key::Invert));
    assert_eq!(count(&test), 0);
}

/// Turned on for the first time, the button for people says what is missing. Nothing is
/// downloaded before the user presses the button for that.
#[test]
fn the_button_for_people_offers_the_model() {
    const PERSON: u64 = 4327;
    const FETCH: u64 = 1916;
    let Some(mut test) = Test::with_pixels() else {
        return;
    };
    assert!(!test.there(PERSON));
    let mut new = test.shared.preferences().clone();
    new.people = true;
    test.shared.change_preferences(new);
    for kind in [Mouse, Touch] {
        test.rest();
        test.tap_control(kind, PERSON);
        test.until("the offer", |t| t.there(FETCH));
        test.rest();
        test.picture("beginning");
        test.input(Input::Key(Key::Escape));
        test.rest();
        assert!(!test.there(FETCH));
    }
}

#[test]
fn a_file_can_be_gone_to_and_zooming_closes_the_menu() {
    /// From menu.rs in `ui`.
    const GO_TO_FILE: u64 = 1739;
    let Some(mut test) = Test::new() else { return };
    let at = test.viewer.photo_position(4);
    test.input(Input::Secondary(at));
    test.rest();
    test.tap_control(Mouse, GO_TO_FILE);
    let start = Instant::now();
    let shown = loop {
        match test.viewer.take_actions().pop() {
            Some(Action::ShowFile(path)) => break path,
            Some(other) => panic!("{other:?}"),
            None => test.frame(),
        };
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(1));
    };
    assert!(shown.is_file(), "{shown:?}");
    let folder = shown.parent().unwrap().to_string_lossy().into_owned();
    let file = shown.to_string_lossy().into_owned();
    for (kind, id, wanted) in [(Mouse, 1718, file), (Touch, 1719, folder)] {
        test.input(Input::Key(Key::Home));
        test.rest();
        test.input(Input::Secondary(test.viewer.photo_position(4)));
        test.rest();
        test.tap_control(kind, id);
        let start = Instant::now();
        let text = loop {
            match test.viewer.take_actions().pop() {
                Some(Action::Copy(text)) => break text,
                Some(other) => panic!("{other:?}"),
                None => test.frame(),
            };
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(1));
        };
        assert_eq!(text, wanted);
    }
    let zooms = [
        Input::Wheel(at, 1.0),
        Input::Magnify(at, 1.2),
        Input::Key(Key::Plus),
        Input::Key(Key::Minus),
    ];
    for zoom in zooms {
        test.input(Input::Key(Key::Home));
        test.rest();
        test.input(Input::Secondary(test.viewer.photo_position(4)));
        test.rest();
        assert!(test.there(GO_TO_FILE));
        test.input(zoom);
        test.rest();
        assert!(!test.there(GO_TO_FILE), "it is closed");
    }
}

#[test]
fn a_search_that_is_chosen_again_counts_again() {
    let Some(mut test) = Test::new() else { return };
    // With a term that finds something, typed and confirmed once.
    test.input(Input::Key(Key::Search));
    test.input(Input::Text("is:landscape".into()));
    test.rest();
    test.input(Input::Key(Key::Enter));
    test.rest();
    for times in 2..4 {
        test.input(Input::Key(Key::Search));
        test.until("the history", |t| {
            let first = t.viewer.examples().first();
            first.is_some_and(|e| e.times == times - 1)
        });
        test.rest();
        // The first row is the last search.
        test.tap_control(Mouse, ROWS);
        test.rest();
        test.input(Input::Key(Key::Escape));
        test.rest();
    }
    test.input(Input::Key(Key::Search));
    test.until("three times", |t| {
        t.viewer.examples().first().is_some_and(|e| e.times == 3)
    });
}

#[test]
fn identical_devices_get_names_and_a_photo_has_one() {
    let Some(mut test) = Test::new() else { return };
    let photo = test.viewer.scene().photo_id(0);
    let named = |t: &Test, name: &str| {
        let fields = &t.viewer.scene().snapshot.fields;
        let mut all = fields.values.iter();
        all.any(|value| value.name == name && value.photos[..] == [photo])
    };
    for name in ["Anna's iPhone", "Ben's iPhone"] {
        test.menu(Mouse, test.viewer.photo_position(0));
        // The entry "Device that took this photo".
        test.tap_control(Mouse, 1790);
        test.input(Input::Text(name.into()));
        test.input(Input::Key(Key::Enter));
        test.until("the name", |t| named(t, name));
        test.rest();
    }
    assert!(!named(&test, "Anna's iPhone"), "one name for each photo");
}

#[test]
fn the_time_of_chosen_photos_is_corrected_from_their_menu() {
    let Some(mut test) = Test::new() else { return };
    let photo = test.viewer.scene().photo_id(0);
    let taken = |t: &Test| {
        let photos = &t.viewer.scene().snapshot.photos;
        photos.taken[photos.position(photo).unwrap()]
    };
    let correct = |test: &mut Test, text: &str| {
        test.input(Input::Key(Key::SelectAll));
        test.rest();
        test.menu(Mouse, test.viewer.photo_position(0));
        // The entry "Correct the time of these photos".
        test.tap_control(Mouse, 1791);
        test.input(Input::Text(text.into()));
        test.input(Input::Key(Key::Enter));
    };
    // These have no date yet, so they get one first.
    correct(&mut test, "2000-01-01 10:00");
    test.until("a date", |t| taken(t) != memories_engine::NO_DATE);
    test.rest();
    test.input(Input::Key(Key::Escape));
    test.rest();
    let old = taken(&test);
    correct(&mut test, "+2h");
    test.until("two hours later", |t| taken(t) == old + 7200);
    // Writing it into the files asks first, and nothing is written by itself.
    let read = |t: &Test| std::fs::read(t.photos.join("4.jpg")).unwrap();
    let before = read(&test);
    test.input(Input::Key(Key::Escape));
    test.rest();
    test.input(Input::Key(Key::SelectAll));
    test.rest();
    test.menu(Mouse, test.viewer.photo_position(0));
    test.tap_control(Mouse, 1792);
    assert!(test.viewer.has_question());
    test.input(Input::Key(Key::Enter));
    test.rest();
    assert!(!test.viewer.has_question());
    assert_eq!(read(&test), before);
}
