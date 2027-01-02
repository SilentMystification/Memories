//! How long each GPU of this computer takes to draw, to see how weak a one is enough.
//!
//! ```text
//! cargo run --release -p memories-ui --example frame_speed -- [FOLDER]
//! ```
//!
//! Draws without a window and waits for the GPU after every frame, so the times are
//! those of the processor and the GPU together. The folder is only read. Without one,
//! small synthetic photos are used. For 60 frames per second a frame may take 16 ms.

#![allow(clippy::disallowed_methods)]

use memories_engine::{Engine, GpuImport};
use memories_gpu::{wgpu, Gpu};
use memories_testkit::photo::{jpeg, JpegSpec};
use memories_ui::{Fonts, Input, Shared, Viewer};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const PHOTOS: u64 = 1000;
const FRAMES: usize = 40;
const SIZES: [[u32; 2]; 3] = [[1280, 720], [1920, 1080], [3840, 2160]];

struct App<'a> {
    gpu: &'a Gpu,
    view: wgpu::TextureView,
    shared: Shared,
    viewer: Viewer,
    now: f64,
}

impl App<'_> {
    /// The mean time for one frame.
    fn frames(&mut self, count: usize) -> Duration {
        let start = Instant::now();
        for _ in 0..count {
            self.now += 1.0 / 60.0;
            self.shared.poll(self.now, &mut [&mut self.viewer]);
            self.viewer.frame(&mut self.shared, &self.view, self.now);
            let _ = self.gpu.device.poll(wgpu::PollType::wait_indefinitely());
        }
        start.elapsed() / count as u32
    }

    /// Draws until images have arrived and nothing flies any more.
    fn settle(&mut self) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(2) {
            self.frames(1);
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn target(gpu: &Gpu, [width, height]: [u32; 2]) -> wgpu::TextureView {
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width,
            height,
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
    texture.create_view(&Default::default())
}

fn measure(gpu: &Gpu, data: &Path, folder: &Path) {
    println!("\n{} ({:?})", gpu.info.name, gpu.info.backend);
    println!("{:<12}{:>14}{:>14}", "", "all photos", "some, larger");
    let engine = Engine::start(data.to_path_buf(), GpuImport::Off, Arc::new(|| {}));
    engine.add_folder(folder.to_path_buf());
    let mut shared = Shared::new(gpu.clone(), engine, wgpu::TextureFormat::Rgba8UnormSrgb);
    shared.set_fonts(Fonts::load(""));
    let viewer = Viewer::new(&shared, [1280.0, 720.0], 1.0);
    let mut app = App {
        gpu,
        view: target(gpu, [64, 36]),
        shared,
        viewer,
        now: 0.0,
    };
    // While photos arrive, into few pixels.
    let start = Instant::now();
    loop {
        app.frames(1);
        std::thread::sleep(Duration::from_millis(10));
        let there = !app.viewer.scene().base.is_empty() && app.shared.progress().is_idle();
        if there && start.elapsed() > Duration::from_secs(2) {
            break;
        }
    }
    for size in SIZES {
        let [w, h] = size.map(|side| side as f32);
        app.view = target(gpu, size);
        app.viewer = Viewer::new(&app.shared, [w, h], 1.0);
        app.settle();
        let all = app.frames(FRAMES);
        for _ in 0..12 {
            app.viewer
                .input(&mut app.shared, Input::Wheel([w / 2.0, h / 2.0], 1.0));
        }
        app.settle();
        let some = app.frames(FRAMES);
        let ms = |time: Duration| format!("{:.1} ms", time.as_secs_f64() * 1000.0);
        let name = format!("{}x{}", size[0], size[1]);
        println!("{name:<12}{:>14}{:>14}", ms(all), ms(some));
    }
}

fn main() {
    let dir = tempfile::tempdir().expect("a temporary directory");
    let folder = std::env::args().nth(1).map(PathBuf::from);
    let folder = folder.unwrap_or_else(|| {
        let folder = dir.path().join("photos");
        std::fs::create_dir(&folder).expect("a folder for photos");
        for seed in 0..PHOTOS {
            let file = jpeg(&JpegSpec {
                width: 600,
                height: 400,
                seed,
                ..Default::default()
            });
            std::fs::write(folder.join(format!("{seed}.jpg")), file).expect("a photo");
        }
        folder
    });
    let gpus = Gpu::all();
    if gpus.is_empty() {
        println!("no GPU found");
    }
    for (index, gpu) in gpus.iter().enumerate() {
        measure(gpu, &dir.path().join(format!("{index}")), &folder);
    }
}
