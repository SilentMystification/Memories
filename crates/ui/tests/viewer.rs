//! Drives the whole interface without a window, as fingers, mouse and keys do.

use memories_engine::{Criterion, Engine, GpuImport};
use memories_gpu::{wgpu, Gpu};
use memories_testkit::photo::{jpeg, JpegSpec};
use memories_ui::{Fonts, Input, Key, Point, PointerKind, Viewer};
use std::sync::Arc;
use std::time::{Duration, Instant};
use PointerKind::{Mouse, Touch};

/// Identifiers from viewer.rs and panel.rs.
const SETTINGS: u64 = 900;
const CLOSE: u64 = 1;
const GROUP_BY_DEVICE: u64 = 10;
const THEME_PAPER: u64 = 24;
const RESCAN: u64 = 51;

struct Test {
    viewer: Viewer,
    gpu: Gpu,
    texture: wgpu::Texture,
    now: f64,
    _dir: tempfile::TempDir,
}

const SIZE: [u32; 2] = [800, 600];

impl Test {
    fn new() -> Option<Self> {
        let gpu = Gpu::for_test()?;
        let dir = tempfile::tempdir().unwrap();
        let photos = dir.path().join("photos");
        std::fs::create_dir(&photos).unwrap();
        for seed in 0..9 {
            let file = jpeg(&JpegSpec {
                width: 900,
                height: 600,
                seed,
                ..Default::default()
            });
            std::fs::write(photos.join(format!("{seed}.jpg")), file).unwrap();
        }
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: SIZE[0],
                height: SIZE[1],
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
        let engine = Engine::start(dir.path().join("data"), GpuImport::Off, Arc::new(|| {}));
        engine.add_folder(photos);
        let size = SIZE.map(|side| side as f32);
        let mut viewer = Viewer::new(gpu.clone(), engine, texture.format(), size, 1.0);
        viewer.set_fonts(Fonts::load());
        let mut test = Self {
            viewer,
            gpu,
            texture,
            now: 0.0,
            _dir: dir,
        };
        test.until("import", |viewer| {
            viewer.progress().thumbs_done == 9 && viewer.scene().base.len() == 9
        });
        test.rest();
        Some(test)
    }

    fn frame(&mut self) -> bool {
        self.now += 1.0 / 60.0;
        let view = self.texture.create_view(&Default::default());
        let busy = self.viewer.frame(&view, self.now);
        let _ = self.gpu.device.poll(wgpu::PollType::wait_indefinitely());
        busy
    }

    fn until(&mut self, what: &str, done: impl Fn(&Viewer) -> bool) {
        let start = Instant::now();
        while !done(&self.viewer) {
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "timed out: {what}"
            );
            self.frame();
            std::thread::sleep(Duration::from_millis(2));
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
        panic!("never came to rest");
    }

    fn tap(&mut self, kind: PointerKind, at: Point) {
        self.viewer.input(Input::Down(kind, 7, at));
        self.frame();
        self.viewer.input(Input::Up(kind, 7, at));
        self.frame();
        // Long enough that the next tap is not a double tap.
        self.now += 0.5;
        self.rest();
    }

    fn center(&self, id: u64) -> Point {
        let rect = self.viewer.target_rect(id);
        rect.unwrap_or_else(|| panic!("control {id} is not there"))
            .center()
    }

    fn tap_control(&mut self, kind: PointerKind, id: u64) {
        let at = self.center(id);
        self.tap(kind, at);
    }
}

#[test]
fn everything_works_with_fingers_and_with_a_mouse() {
    let Some(mut test) = Test::new() else { return };
    for kind in [Touch, Mouse] {
        // Settings open, change something and close.
        test.tap_control(kind, SETTINGS);
        test.tap_control(kind, GROUP_BY_DEVICE);
        let grouped = |t: &Test| t.viewer.preferences().criteria.contains(&Criterion::Device);
        assert!(grouped(&test));
        test.tap_control(kind, GROUP_BY_DEVICE);
        assert!(!grouped(&test));
        test.tap_control(kind, THEME_PAPER);
        assert_eq!(test.viewer.preferences().theme, "Paper");
        test.tap_control(kind, CLOSE);
        assert!(test.viewer.target_rect(CLOSE).is_none());

        // A photo opens, and a second tap goes back.
        let at = test.viewer.photo_position(4);
        test.tap(kind, at);
        if test.viewer.focused().is_none() {
            // Too small to aim at: the tap zoomed in on its group first.
            let at = test.viewer.photo_position(4);
            test.tap(kind, at);
        }
        assert_eq!(test.viewer.focused(), Some(4), "{kind:?}");
        let [x, y] = test.viewer.photo_position(4);
        assert!((x - 400.0).abs() < 1.0 && (y - 300.0).abs() < 1.0);
        test.tap(kind, [400.0, 300.0]);
        assert_eq!(test.viewer.focused(), None);
        test.viewer.input(Input::Key(Key::Home));
        test.rest();
    }
}

#[test]
fn fingers_pinch_and_drag() {
    let Some(mut test) = Test::new() else { return };
    let before = test.viewer.view();
    test.viewer.input(Input::Down(Touch, 1, [300.0, 300.0]));
    test.viewer.input(Input::Down(Touch, 2, [500.0, 300.0]));
    test.viewer.input(Input::Move(Touch, 1, [200.0, 300.0]));
    test.viewer.input(Input::Move(Touch, 2, [600.0, 300.0]));
    let zoomed = test.viewer.view();
    assert!((zoomed.zoom / before.zoom - 2.0).abs() < 0.01);
    assert!(
        (zoomed.x - before.x).abs() * zoomed.zoom < 1.0,
        "center stays"
    );
    test.viewer.input(Input::Up(Touch, 1, [200.0, 300.0]));
    test.viewer.input(Input::Up(Touch, 2, [600.0, 300.0]));

    let before = test.viewer.view();
    test.viewer.input(Input::Down(Touch, 3, [400.0, 300.0]));
    test.viewer.input(Input::Move(Touch, 3, [430.0, 300.0]));
    let moved = test.viewer.view();
    assert!(((before.x - moved.x) * moved.zoom - 30.0).abs() < 0.01);
    test.viewer.input(Input::Cancel);
}

#[test]
fn sliding_over_a_control_does_not_press_it() {
    let Some(mut test) = Test::new() else { return };
    test.tap_control(Touch, SETTINGS);
    let before = test.viewer.preferences().clone();
    let view = test.viewer.view();
    let [x, y] = test.center(THEME_PAPER);
    let scroll_from = test.center(RESCAN)[1];
    test.viewer.input(Input::Down(Touch, 1, [x, y]));
    test.viewer.input(Input::Move(Touch, 1, [x, y - 60.0]));
    test.frame();
    test.viewer.input(Input::Move(Touch, 1, [x, y]));
    test.viewer.input(Input::Up(Touch, 1, [x, y]));
    test.rest();
    assert_eq!(*test.viewer.preferences(), before);
    assert_eq!(test.viewer.view(), view, "the canvas behind stays put");
    // The panel is taller than this window, so it scrolls.
    test.viewer.input(Input::Wheel([x, y], -3.0));
    test.frame();
    assert!(test.center(RESCAN)[1] < scroll_from);
}

#[test]
fn everything_works_with_keys() {
    let Some(mut test) = Test::new() else { return };
    test.viewer.input(Input::Key(Key::Enter));
    test.rest();
    let first = test.viewer.focused().expect("Enter opens a photo");
    let (key, next) = if first < 8 {
        (Key::Right, first + 1)
    } else {
        (Key::Left, first - 1)
    };
    test.viewer.input(Input::Key(key));
    test.rest();
    assert_eq!(test.viewer.focused(), Some(next));
    test.viewer.input(Input::Key(Key::Escape));
    test.rest();
    assert_eq!(test.viewer.focused(), None);

    // Tab reaches the settings button, and Enter presses it.
    for _ in 0..3 {
        test.viewer.input(Input::Key(Key::Tab(false)));
        test.frame();
    }
    test.viewer.input(Input::Key(Key::Enter));
    test.rest();
    assert!(test.viewer.target_rect(CLOSE).is_some());
}

#[test]
fn an_open_photo_is_visible() {
    let Some(mut test) = Test::new() else { return };
    test.viewer.input(Input::Key(Key::Enter));
    test.rest();
    let row = SIZE[0] * 4;
    assert_eq!(row % 256, 128, "rows need padding to 256 bytes");
    let padded = row.next_multiple_of(256);
    let buffer = memories_gpu::storage_buffer(&test.gpu, "pixels", (padded / 4 * SIZE[1]) as u64);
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
    let pixels = test.gpu.read_u32(&buffer);
    // The synthetic photo is full of different colors, the background is not.
    let line = &pixels[(300 * padded / 4) as usize..][100..700];
    let colors: std::collections::HashSet<&u32> = line.iter().collect();
    assert!(colors.len() > 100, "only {} colors", colors.len());
}

#[test]
fn right_click_and_long_press_do_the_same() {
    let Some(mut test) = Test::new() else { return };
    let at = test.viewer.photo_position(2);
    let view = test.viewer.view();
    test.viewer.input(Input::Secondary(at));
    test.frame();
    let clicked = test.viewer.message().map(str::to_owned);
    assert!(clicked
        .as_ref()
        .is_some_and(|text| text.contains("900 × 600")));

    let path = |viewer: &Viewer| viewer.message().is_some_and(|text| text.contains(".jpg"));
    test.until("the path", path);
    let clicked = test.viewer.message().map(str::to_owned);

    test.viewer.show_message(String::new());
    test.viewer.input(Input::Down(Touch, 1, at));
    test.now += 0.6;
    test.until("the path again", path);
    assert_eq!(test.viewer.message(), clicked.as_deref());
    // Lifting the finger afterwards is not a tap.
    test.viewer.input(Input::Up(Touch, 1, at));
    test.frame();
    assert_eq!(test.viewer.focused(), None);
    assert_eq!(test.viewer.view(), view);
}
