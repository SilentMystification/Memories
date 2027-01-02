//! How long it takes from a command until an original is shown, in the real
//! viewer at 1920x1200 and 60 frames per second, without a window.
//!
//! ```text
//! cargo run --release -p memories-ui --example zoom_speed -- [FOLDER]
//! ```
//!
//! The folder is only read. It is imported into a temporary directory, so put
//! only a few photos in it. The first ones larger than their thumbnails are
//! measured, among small synthetic ones, so that they are small on screen at
//! first. Without a folder, synthetic photos of 24 and 60 megapixels are measured.
//! "needed" is when a photo outgrew its thumbnail, and "blurry" how long after
//! that the original started to show.

#![allow(clippy::disallowed_methods)]

use memories_engine::{Engine, GpuImport, PhotoId};
use memories_gpu::{wgpu, Gpu};
use memories_testkit::exif::Exif;
use memories_testkit::photo::{jpeg, JpegSpec};
use memories_ui::{Input, PointerKind, Shared, Viewer};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const SIZE: [u32; 2] = [1920, 1200];
const FRAME: f64 = 1.0 / 60.0;
const RUNS: usize = 3;
/// Photos of a library that the measured ones are among, so that all of them are
/// small at first.
const FILLERS: u64 = 60;
const MEASURED: usize = 3;

struct App {
    gpu: Gpu,
    texture: wgpu::Texture,
    shared: Shared,
    viewer: Viewer,
    start: Instant,
}

impl App {
    fn start(gpu: &Gpu, data: &Path, folders: &[PathBuf]) -> Self {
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
        let engine = Engine::start(data.to_path_buf(), GpuImport::Off, Arc::new(|| {}));
        for folder in folders {
            engine.add_folder(folder.clone());
        }
        let shared = Shared::new(gpu.clone(), engine, texture.format());
        let viewer = Viewer::new(&shared, SIZE.map(|side| side as f32), 1.0);
        Self {
            gpu: gpu.clone(),
            texture,
            shared,
            viewer,
            start: Instant::now(),
        }
    }

    fn now(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }

    /// Draws a frame and waits for the next one, as with vertical sync.
    fn frame(&mut self) {
        let begin = Instant::now();
        let now = self.now();
        let view = self.texture.create_view(&Default::default());
        self.shared.poll(now, &mut [&mut self.viewer]);
        self.viewer.frame(&mut self.shared, &view, now);
        let _ = self.gpu.device.poll(wgpu::PollType::wait_indefinitely());
        std::thread::sleep(Duration::from_secs_f64(FRAME).saturating_sub(begin.elapsed()));
    }

    fn frames(&mut self, seconds: f64) {
        let until = self.now() + seconds;
        while self.now() < until {
            self.frame();
        }
    }

    /// Longest side of a photo on screen.
    fn longest(&self, index: usize) -> f32 {
        let photo = &self.viewer.scene().base[index];
        photo.width.max(photo.height) * self.viewer.view().zoom as f32
    }

    fn imported(&mut self) {
        let limit = Instant::now() + Duration::from_secs(1800);
        let mut quiet = 0;
        while quiet < 120 {
            self.frame();
            let progress = self.shared.progress();
            let done = self.shared.is_ready()
                && !self.viewer.scene().base.is_empty()
                && progress.is_idle();
            quiet = if done { quiet + 1 } else { 0 };
            assert!(Instant::now() < limit, "the import did not finish");
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Command {
    Open,
    Wheel,
}

/// Seconds after the command.
struct Times {
    /// The photo grew beyond its largest thumbnail.
    needed: f64,
    shown: f64,
    opaque: f64,
    rest: f64,
}

fn measure(app: &mut App, index: usize, photo: PhotoId, command: Command) -> Times {
    let at = app.viewer.photo_position(index);
    let thumb = app.shared.preferences().settings.max_thumb.px() as f32;
    let start = app.now();
    match command {
        Command::Open => {
            app.viewer.set_input_time(start);
            app.viewer
                .input(&mut app.shared, Input::Down(PointerKind::Mouse, 1, at));
            app.viewer
                .input(&mut app.shared, Input::Up(PointerKind::Mouse, 1, at));
        }
        Command::Wheel => {}
    }
    let (mut needed, mut shown, mut opaque, mut rest) = (None, None, None, None);
    let mut notch = start;
    let mut zoom = app.viewer.view().zoom;
    while opaque.is_none() || rest.is_none() {
        // A notch every 40 ms until the photo is large, like a quick turn.
        if command == Command::Wheel && app.now() >= notch && app.longest(index) < 1000.0 {
            let at = app.viewer.photo_position(index);
            app.viewer.input(&mut app.shared, Input::Wheel(at, 1.0));
            notch += 0.04;
        }
        app.frame();
        let now = app.now() - start;
        if app.longest(index) > thumb {
            needed.get_or_insert(now);
        }
        let opacity = app.shared.original_opacity(photo, app.now() - FRAME);
        if opacity.is_some_and(|a| a > 0.0) {
            shown.get_or_insert(now);
        }
        if opacity.is_some_and(|a| a >= 1.0) {
            opaque.get_or_insert(now);
        }
        let new = app.viewer.view().zoom;
        if (new / zoom - 1.0).abs() < 1e-6 && now > 0.1 {
            rest.get_or_insert(now);
        } else {
            rest = None;
        }
        zoom = new;
        if now > 30.0 {
            break;
        }
    }
    let never = f64::NAN;
    Times {
        needed: needed.unwrap_or(never),
        shown: shown.unwrap_or(never),
        opaque: opaque.unwrap_or(never),
        rest: rest.unwrap_or(never),
    }
}

/// Photos of 24 and 60 megapixels, one of them on its side.
fn make_large(folder: &Path) {
    let large: [(u16, u16, u16); 3] = [(6000, 4000, 1), (6000, 4000, 6), (9504, 6336, 1)];
    for (i, (width, height, orientation)) in large.into_iter().enumerate() {
        let file = jpeg(&JpegSpec {
            width,
            height,
            seed: i as u64 + 1,
            exif: Some(Exif {
                make: "Test",
                model: "Camera",
                taken: "2024:05:01 12:00:00",
                orientation,
                gps: None,
                shot: None,
            }),
            ..Default::default()
        });
        std::fs::write(folder.join(format!("large-{i}.jpg")), file).expect("temporary files");
    }
}

fn make_fillers(folder: &Path) {
    for seed in 0..FILLERS {
        let file = jpeg(&JpegSpec {
            width: 300,
            height: 200,
            seed: seed + 10,
            ..Default::default()
        });
        std::fs::write(folder.join(format!("small-{seed}.jpg")), file).expect("temporary files");
    }
}

fn main() {
    let Some(gpu) = Gpu::all().into_iter().next() else {
        return println!("no GPU");
    };
    println!("{} ({:?})", gpu.info.name, gpu.info.backend);
    let temp = tempfile::tempdir().expect("a temporary directory");
    println!("making photos ...");
    let fillers = temp.path().join("fillers");
    std::fs::create_dir(&fillers).expect("temporary files");
    make_fillers(&fillers);
    let photos = match std::env::args_os().nth(1) {
        Some(folder) => folder.into(),
        None => {
            let folder = temp.path().join("photos");
            std::fs::create_dir(&folder).expect("temporary files");
            make_large(&folder);
            folder
        }
    };
    let folders = [photos, fillers];
    let data = temp.path().join("data");
    println!("importing ...");
    App::start(&gpu, &data, &folders).imported();

    println!("\nms after the command, fastest of {RUNS} runs by the time it is opaque");
    println!("photo                command   needed    shown   opaque   at rest   blurry");
    let mut measured = 0;
    let mut index = 0;
    while measured < MEASURED {
        let mut fastest: [Option<Times>; 2] = [None, None];
        let mut size = None;
        for _ in 0..RUNS {
            for (kind, command) in [Command::Open, Command::Wheel].into_iter().enumerate() {
                // A new start, so that nothing is left in memory from before.
                let mut app = App::start(&gpu, &data, &folders);
                app.imported();
                app.frames(1.0);
                let scene = app.viewer.scene();
                let thumb = app.shared.preferences().settings.max_thumb.px();
                let large = |i: &usize| {
                    let (w, h) = scene.photo_size(*i);
                    w.max(h) > thumb
                };
                let Some(found) = (index..scene.base.len()).find(large) else {
                    return;
                };
                let (photo, pixels) = (scene.photo_id(found), scene.photo_size(found));
                size = Some((found, pixels));
                if app.longest(found) > thumb as f32 {
                    println!("the photos are large from the start; use more of them");
                    return;
                }
                let times = measure(&mut app, found, photo, command);
                if fastest[kind]
                    .as_ref()
                    .is_none_or(|t| times.opaque < t.opaque)
                {
                    fastest[kind] = Some(times);
                }
            }
        }
        let Some((found, (width, height))) = size else {
            break;
        };
        for (times, name) in fastest.into_iter().zip(["open", "wheel"]) {
            let Some(t) = times else { continue };
            println!(
                "{:<20} {name:<8}{:>8.0}{:>9.0}{:>9.0}{:>10.0}{:>9.0}",
                format!("{width}x{height} #{found}"),
                t.needed * 1000.0,
                t.shown * 1000.0,
                t.opaque * 1000.0,
                t.rest * 1000.0,
                (t.shown - t.needed).max(0.0) * 1000.0,
            );
        }
        index = found + 1;
        measured += 1;
    }
}
