//! How long frames take while zooming into a video that plays, in the real viewer at 1920x1200,
//! without a window.
//!
//! ```text
//! cargo run --profile quick -p memories-ui --example video_speed -- [FILE]
//! ```
//!
//! The file is only read. Without one, videos of JPEGs are made and measured. `late` are frames
//! of more than 16.7 ms, `pictures` how many of the video reached the screen in a second.

#![allow(clippy::disallowed_methods)]

use memories_engine::{Engine, GpuImport};
use memories_gpu::{wgpu, Gpu};
use memories_testkit::photo::{jpeg, JpegSpec};
use memories_ui::{Input, Key, PointerKind, Shared, Viewer};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const SIZE: [u32; 2] = [1920, 1200];
const FRAME: f64 = 1.0 / 120.0;

struct App {
    gpu: Gpu,
    texture: wgpu::Texture,
    shared: Shared,
    viewer: Viewer,
    start: Instant,
    times: Vec<f64>,
}

impl App {
    fn frame(&mut self) {
        let begin = Instant::now();
        let now = self.start.elapsed().as_secs_f64();
        let view = self.texture.create_view(&Default::default());
        self.shared.poll(now, &mut [&mut self.viewer]);
        self.viewer.frame(&mut self.shared, &view, now);
        let _ = self.gpu.device.poll(wgpu::PollType::wait_indefinitely());
        self.times.push(begin.elapsed().as_secs_f64());
        std::thread::sleep(Duration::from_secs_f64(FRAME).saturating_sub(begin.elapsed()));
    }

    fn frames(&mut self, seconds: f64) {
        let until = Instant::now() + Duration::from_secs_f64(seconds);
        while Instant::now() < until {
            self.frame();
        }
    }

    /// Runs `what` and says how long its frames took.
    fn measure(&mut self, name: &str, folder: &Path, what: impl FnOnce(&mut Self)) {
        self.times.clear();
        memories_profile::start();
        let start = Instant::now();
        what(self);
        let seconds = start.elapsed().as_secs_f64();
        memories_profile::stop();
        let mut all = std::mem::take(&mut self.times);
        all.sort_by(f64::total_cmp);
        let mean = all.iter().sum::<f64>() / all.len() as f64;
        let late = all.iter().filter(|time| **time > 1.0 / 60.0).count();
        let mut table = String::new();
        if let Ok(path) = memories_profile::collect().save_into(folder) {
            table = std::fs::read_to_string(path.with_extension("txt")).unwrap_or_default();
        }
        let count = |line: &&str| line.starts_with("frame: video picture");
        let line = table.lines().find(count).unwrap_or_default();
        let shown = line.split_whitespace().nth(3).and_then(|n| n.parse().ok());
        println!(
            "{name:<14}{:>7.1}{:>7.1}{:>7.1}{:>5} of {:<5}{:>8.1}",
            mean * 1000.0,
            all[all.len() * 99 / 100] * 1000.0,
            all[all.len() - 1] * 1000.0,
            late,
            all.len(),
            shown.unwrap_or(0.0) / seconds
        );
        for line in table
            .lines()
            .filter(|line| line.starts_with("frame"))
            .take(5)
        {
            println!("        {line}");
        }
    }

    fn wheel(&mut self, at: [f32; 2], notches: i32) {
        for _ in 0..notches.abs() {
            self.viewer
                .input(&mut self.shared, Input::Wheel(at, notches.signum() as f32));
            self.frames(0.08);
        }
        self.frames(0.5);
    }
}

/// Without a stream of sound, our own decoder plays it on every system.
fn film(folder: &Path, width: u16, height: u16, sound: bool) -> PathBuf {
    let picture = |seed| {
        jpeg(&JpegSpec {
            width,
            height,
            seed,
            ..Default::default()
        })
    };
    let few: Vec<Vec<u8>> = (1..7).map(picture).collect();
    let all: Vec<Vec<u8>> = few.iter().cycle().take(300).cloned().collect();
    let mut file = memories_testkit::video::avi(&all, [width.into(), height.into()], 33);
    if !sound {
        let name = |at: &usize| file[*at] == b'0' && &file[at + 2..at + 4] == b"wb";
        let names: Vec<usize> = (0..file.len() - 4).filter(name).collect();
        for at in names {
            file[at + 2..at + 4].copy_from_slice(b"tx");
        }
    }
    let path = folder.join("film.avi");
    std::fs::write(&path, file).expect("temporary files");
    path
}

fn measure(gpu: &Gpu, file: Option<&Path>, size: [u16; 2], sound: bool) {
    let temp = tempfile::tempdir().expect("a temporary directory");
    let folder = temp.path().join("videos");
    std::fs::create_dir(&folder).expect("temporary files");
    match file {
        Some(file) => {
            let name = file.file_name().expect("a file");
            std::fs::copy(file, folder.join(name)).expect("the video");
        }
        None => {
            film(&folder, size[0], size[1], sound);
        }
    }
    for seed in 0..30 {
        let small = jpeg(&JpegSpec {
            width: 300,
            height: 200,
            seed: seed + 10,
            ..Default::default()
        });
        std::fs::write(folder.join(format!("{seed}.jpg")), small).expect("temporary files");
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
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let engine = Engine::start(temp.path().join("data"), GpuImport::Off, Arc::new(|| {}));
    engine.add_folder(folder);
    let shared = Shared::new(gpu.clone(), engine, texture.format());
    let viewer = Viewer::new(&shared, SIZE.map(|side| side as f32), 1.0);
    let mut app = App {
        gpu: gpu.clone(),
        texture,
        shared,
        viewer,
        start: Instant::now(),
        times: Vec::new(),
    };
    let limit = Instant::now() + Duration::from_secs(60);
    while app.viewer.scene().base.len() < 31 || !app.shared.progress().is_idle() {
        app.frame();
        assert!(Instant::now() < limit, "the import did not finish");
    }
    app.frames(1.5);
    let scene = app.viewer.scene();
    let large = |i: &usize| scene.photo_size(*i) != (300, 200);
    let index = (0..scene.base.len()).find(large).expect("the video");
    println!("\n{:?}", scene.photo_size(index));
    println!("ms a frame       mean   99 %  worst  late         pictures a second");
    let profiles = temp.path().join("profiles");
    let at = app.viewer.photo_position(index);
    let mouse = PointerKind::Mouse;
    app.measure("opening", &profiles, |app| {
        for _ in 0..2 {
            let now = app.start.elapsed().as_secs_f64();
            app.viewer.set_input_time(now);
            app.viewer.input(&mut app.shared, Input::Down(mouse, 1, at));
            app.viewer.input(&mut app.shared, Input::Up(mouse, 1, at));
            app.frame();
        }
        app.viewer.input(&mut app.shared, Input::Key(Key::Enter));
        app.frames(1.5);
    });
    assert_eq!(app.viewer.focused(), Some(index), "it did not open");
    println!("{}", app.viewer.video().decoder);
    app.measure("playing", &profiles, |app| app.frames(1.5));
    let middle = SIZE.map(|side| side as f32 / 2.0);
    app.measure("zooming in", &profiles, |app| app.wheel(middle, 8));
    app.measure("zooming out", &profiles, |app| app.wheel(middle, -14));
}

fn main() {
    let Some(gpu) = Gpu::all().into_iter().next() else {
        return println!("no GPU");
    };
    println!("{} ({:?})", gpu.info.name, gpu.info.backend);
    match std::env::args_os().nth(1) {
        Some(file) => measure(&gpu, Some(Path::new(&file)), [0, 0], true),
        None => {
            for sound in [true, false] {
                measure(&gpu, None, [1920, 1080], sound);
                measure(&gpu, None, [3840, 2160], sound);
            }
        }
    }
}
