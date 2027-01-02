//! What a very large library needs: memory and time, in the real engine and viewer.
//!
//! ```text
//! cargo run --release -p memories-ui --example large_library -- 1000000 [FOLDER]
//! ```
//!
//! Makes a library without photo files, as if their disk was not connected. `FOLDER`
//! keeps it for the next time. The first start arranges all photos, the second one finds
//! their places. `DETAILS=1` shows what took the time, and `LIMITS=1` ends with an error if
//! something took much longer than it should on the cloud machine with a million photos.
//! `SEARCHES=1` only starts once and searches.

#[path = "large_library/library.rs"]
mod library;

use memories_catalog::backup::CATALOG;
use memories_engine::{Engine, GpuImport, PhotoId};
use memories_gpu::{wgpu, Gpu};
use memories_ui::{Fonts, Input, Key, Shared, Viewer};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const SIZE: [u32; 2] = [1920, 1200];

/// Memory of this process now, and the most it has had, in megabytes.
fn memory() -> [u64; 2] {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    ["VmRSS:", "VmHWM:"].map(|name| {
        let line = status.lines().find_map(|line| line.strip_prefix(name));
        let number = line.and_then(|line| line.split_whitespace().next());
        number.and_then(|n| n.parse::<u64>().ok()).unwrap_or(0) / 1024
    })
}

fn say(what: &str, start: Instant) {
    let [now, most] = memory();
    println!("{what:<34}{:>9.2?}{now:>9} MB{most:>9} MB", start.elapsed());
}

struct App {
    gpu: Gpu,
    view: wgpu::TextureView,
    shared: Shared,
    viewer: Viewer,
    now: f64,
}

impl App {
    fn open(gpu: &Gpu, data: &Path) -> Self {
        let engine = Engine::start(data.to_path_buf(), GpuImport::Off, Arc::new(|| {}));
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut shared = Shared::new(gpu.clone(), engine, format);
        shared.set_fonts(Fonts::load(""));
        let viewer = Viewer::new(&shared, SIZE.map(|side| side as f32), 1.0);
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
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        Self {
            view: texture.create_view(&Default::default()),
            gpu: gpu.clone(),
            shared,
            viewer,
            now: 0.0,
        }
    }

    /// The longest time that the processor needed for one frame, without the GPU.
    fn until(&mut self, what: &str, limit: f64, done: impl Fn(&Self) -> bool) {
        let (start, mut longest) = (Instant::now(), Duration::ZERO);
        let details = std::env::var_os("DETAILS").is_some();
        if details {
            memories_profile::start();
        }
        loop {
            self.now += 1.0 / 60.0;
            let frame = Instant::now();
            self.shared.poll(self.now, &mut [&mut self.viewer]);
            self.viewer.frame(&mut self.shared, &self.view, self.now);
            longest = longest.max(frame.elapsed());
            let _ = self.gpu.device.poll(wgpu::PollType::wait_indefinitely());
            if done(self) {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(600), "{what}");
            std::thread::sleep(Duration::from_millis(5));
        }
        say(what, start);
        println!("{:<34}{longest:>9.2?} longest frame", "");
        let took = start.elapsed().as_secs_f64();
        if std::env::var_os("LIMITS").is_some() {
            assert!(
                took < limit,
                "{what}: {took:.1} s, and not {limit} s at most"
            );
            let frame = Duration::from_millis(50);
            assert!(longest < frame, "{what}: a frame of {longest:?}");
        }
        if details {
            memories_profile::stop();
            let table = memories_profile::collect().table();
            table
                .lines()
                .skip(2)
                .take(24)
                .for_each(|line| println!("    {line}"));
        }
    }
}

fn main() {
    let mut arguments = std::env::args().skip(1);
    let count = arguments
        .next()
        .and_then(|n| n.parse().ok())
        .unwrap_or(1_000_000);
    let kept = arguments.next().map(PathBuf::from);
    let dir = tempfile::tempdir().expect("a temporary directory");
    let data = kept.unwrap_or(dir.path().into());
    if !data.join(CATALOG).exists() {
        std::fs::create_dir_all(&data).expect("a folder");
        let start = Instant::now();
        // In a process of its own, whose memory is not measured.
        if std::env::var_os("MAKE").is_some() {
            return library::make(count, &data);
        }
        let program = std::env::current_exe().expect("this program");
        let mut command = std::process::Command::new(program);
        command.arg(count.to_string()).arg(&data).env("MAKE", "1");
        assert!(command.status().expect("a process").success());
        println!("made in {:.1?}", start.elapsed());
    }
    let gpu = Gpu::all().into_iter().next().expect("a GPU");
    println!("{count} photos{:>29}{:>12}{:>12}", "time", "memory", "most");
    say("a GPU, nothing else", Instant::now());
    let only_searches = std::env::var_os("SEARCHES").is_some();
    for start in ["first start", "second start"] {
        let mut app = App::open(&gpu, &data);
        app.until(start, 8.0, |app| {
            app.viewer.scene().snapshot.photos.len() == count
        });
        app.until("settled", 20.0, |app| {
            app.now > 5.0 && app.shared.progress().is_idle()
        });
        if !only_searches {
            let ids = app.viewer.scene().snapshot.photos.id.iter();
            let some: Vec<PhotoId> = ids.step_by(100).copied().collect();
            app.shared.give_keyword(some, "Measured");
            let has = |app: &App| {
                let values = &app.viewer.scene().snapshot.fields.values;
                values.iter().any(|value| value.name == "Measured")
            };
            app.until("1% of the photos get a keyword", 1.0, has);
            app.viewer.input(&mut app.shared, Input::Key(Key::Undo));
            app.until("undone", 1.0, |app| !has(app));
        }
        for text in [
            // The first one reads the paths.
            "zzzz",
            "ca",
            // Finds the same.
            "came",
            "camera 3",
            "family",
            "rome",
            "italy 2019",
            "img_00012",
            "qwxz",
        ] {
            app.shared.search(text);
            app.until(&format!("search: {text}"), 1.0, |app| {
                app.viewer.scene().search == text
            });
        }
        let start = Instant::now();
        memories_profile::start();
        drop(app);
        say("closed", start);
        memories_profile::stop();
        let table = memories_profile::collect().table();
        table
            .lines()
            .take(8)
            .for_each(|line| println!("    {line}"));
        if only_searches {
            break;
        }
    }
}
