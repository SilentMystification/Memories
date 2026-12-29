//! What a frame costs while the user moves around inside one very large group.
//!
//! ```text
//! cargo run --release -p memories-ui --example crowd_speed -- [PHOTOS] [spread]
//! ```
//!
//! Makes a catalog of photos that are in no files, all in one group, and draws it without a
//! window at several sizes of the photos while the pointer drags it, and while it zooms all the
//! way in and out. With `spread`, they are taken over ten years with several cameras in many
//! places instead, as in a real library, and new groupings are timed as well. Reads nothing of the user.
//!
//! The aim is a frame time as low as possible, also of the slowest frames. No number is good
//! enough. Those that a screen of 120 Hz would miss are counted as late.

use memories_catalog::{Catalog, NewPhoto};
use memories_engine::{Criterion, Engine, GpuImport, Level, Preferences};
use memories_gpu::{wgpu, Gpu};
use memories_testkit::catalog::synthetic_catalog;
use memories_ui::{Fonts, Input, PointerKind, Shared, Viewer};
use std::sync::Arc;
use std::time::{Duration, Instant};

const SIZE: [u32; 2] = [1920, 1080];
const FRAMES: usize = 240;
/// Of a screen of 120 Hz.
const STEP: f64 = 1.0 / 120.0;

/// How long frames took, in milliseconds.
struct Times(Vec<f64>);

impl std::fmt::Display for Times {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let mut all = self.0.clone();
        all.sort_by(f64::total_cmp);
        let count = all.len().max(1);
        let mean = all.iter().sum::<f64>() / count as f64;
        let of = |share: f64| {
            let last = all.len().saturating_sub(1);
            all.get((last as f64 * share) as usize).copied()
        };
        let [most, worst] = [0.99, 1.0].map(|share| of(share).unwrap_or(0.0));
        let late = all.iter().filter(|time| **time > STEP * 1000.0).count();
        write!(f, "{mean:>8.1}{most:>8.1}{worst:>8.1}{late:>7} of {count}")
    }
}

fn photo(number: usize) -> NewPhoto {
    NewPhoto {
        serial: None,
        path: format!("{number}.jpg"),
        raw: None,
        file_size: 1000 + number as u64,
        modified: 5,
        taken: Some(1_500_000_000 + number as i64),
        device: None,
        location: None,
        width: 6000,
        height: 4000,
        duration: 0,
        shot: Default::default(),
        lens: None,
        caption: None,
    }
}

/// Somewhere in Europe.
fn place(day: i64) -> [i32; 2] {
    let some = (day % 300) as i32;
    [
        44_000_000 + some % 20 * 500_000,
        -2_000_000 + some / 20 * 1_000_000,
    ]
}

struct App {
    gpu: Gpu,
    view: wgpu::TextureView,
    shared: Shared,
    viewer: Viewer,
    now: f64,
}

impl App {
    /// Says how long it took, in milliseconds.
    fn frame(&mut self) -> f64 {
        let start = Instant::now();
        self.now += STEP;
        self.shared.poll(self.now, &mut [&mut self.viewer]);
        self.viewer.frame(&mut self.shared, &self.view, self.now);
        let _ = self.gpu.device.poll(wgpu::PollType::wait_indefinitely());
        start.elapsed().as_secs_f64() * 1000.0
    }

    fn send(&mut self, input: Input) {
        self.viewer.input(&mut self.shared, input);
    }

    fn rest(&mut self, seconds: f64) {
        let start = Instant::now();
        while start.elapsed().as_secs_f64() < seconds {
            self.frame();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// While the mouse drags the photos back and forth.
    fn drag(&mut self) -> Times {
        let [w, h] = SIZE.map(|side| side as f32);
        let at = |i: usize| {
            let along = (i % 30) as f32 - 15.0;
            [w / 2.0 + 8.0 * along.abs(), h / 2.0]
        };
        self.send(Input::Down(PointerKind::Mouse, 1, at(0)));
        let mut times = Vec::new();
        for i in 1..=FRAMES {
            self.send(Input::Move(PointerKind::Mouse, 1, at(i)));
            times.push(self.frame());
        }
        self.send(Input::Up(PointerKind::Mouse, 1, at(FRAMES)));
        Times(times)
    }

    /// While the wheel zooms by this many notches, one every few frames.
    fn zoom(&mut self, notches: i32) -> Times {
        let middle = SIZE.map(|side| side as f32 / 2.0);
        let mut times = Vec::new();
        for _ in 0..notches.abs() {
            self.send(Input::Wheel(middle, notches.signum() as f32));
            times.extend((0..8).map(|_| self.frame()));
        }
        Times(times)
    }
}

/// The parts of a frame that take the longest.
fn print_parts(recording: &memories_profile::Recording, folder: &std::path::Path) {
    if let Ok(path) = recording.save_into(folder) {
        let table = std::fs::read_to_string(path.with_extension("txt")).unwrap_or_default();
        for line in table.lines().filter(|line| line.starts_with("frame")) {
            println!("    {line}");
        }
    }
}

fn main() {
    let count = std::env::args().nth(1).and_then(|n| n.parse().ok());
    let count: usize = count.unwrap_or(200_000);
    let dir = tempfile::tempdir().expect("a temporary directory");
    let data = dir.path().join("data");
    std::fs::create_dir(&data).expect("a folder for the library");
    let catalog = Catalog::open(&data.join("catalog.db")).expect("a catalog");
    // It is not there, so it is like a drive that is not connected.
    let folder = catalog.add_folder(dir.path().join("elsewhere"));
    let folder = folder.wait().expect("a folder");
    let spread = std::env::args().any(|argument| argument == "spread");
    let photos = if spread {
        synthetic_catalog(count, 5, 7)
            .into_iter()
            .map(|made| NewPhoto {
                taken: Some(made.taken),
                device: Some(format!("Camera {}", made.device)),
                // A few hundred places, the same for the photos of a day.
                location: Some(place(made.taken / 86_400)),
                ..photo(made.id as usize)
            })
            .collect()
    } else {
        (0..count).map(photo).collect()
    };
    catalog.put_photos(folder, photos).wait().expect("photos");
    drop(catalog);

    let gpu = Gpu::all().into_iter().next().expect("a GPU");
    let engine = Engine::start(data, GpuImport::Off, Arc::new(|| {}));
    engine.set_preferences(Preferences {
        criteria: vec![Criterion::Device],
        ..Default::default()
    });
    let mut shared = Shared::new(gpu.clone(), engine, wgpu::TextureFormat::Rgba8UnormSrgb);
    shared.set_fonts(Fonts::load(""));
    let [w, h] = SIZE.map(|side| side as f32);
    let viewer = Viewer::new(&shared, [w, h], 1.0);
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
    let mut app = App {
        view: texture.create_view(&Default::default()),
        gpu,
        shared,
        viewer,
        now: 0.0,
    };
    let start = Instant::now();
    while app.viewer.scene().base.len() < count && start.elapsed() < Duration::from_secs(120) {
        app.frame();
        std::thread::sleep(Duration::from_millis(10));
    }
    app.rest(3.0);
    println!(
        "{count} photos {}, {w}x{h}, on {}",
        if spread {
            "as in a library"
        } else {
            "in one group"
        },
        app.gpu.info.name
    );
    println!(
        "{:<28}{:>8}{:>8}{:>8}{:>7}",
        "ms a frame", "mean", "99 %", "worst", "late"
    );
    let folder = dir.path().join("profiles");
    let mut notches = 0;
    for more in [0, 8, 8, 4, 4, 4] {
        app.zoom(more);
        notches += more;
        app.rest(2.0);
        memories_profile::start();
        let times = app.drag();
        memories_profile::stop();
        println!("{:<28}{times}", format!("dragging after {notches} notches"));
        print_parts(&memories_profile::collect(), &folder);
    }
    for (name, by) in [("zooming out", -notches), ("zooming in", notches)] {
        memories_profile::start();
        let times = app.zoom(by);
        memories_profile::stop();
        println!("{name:<28}{times}");
        print_parts(&memories_profile::collect(), &folder);
        app.rest(2.0);
    }

    if !spread {
        return;
    }
    // How long a new grouping takes, and how long the window stands still while it does.
    println!(
        "\n{:<28}{:>12}{:>16}",
        "grouped by", "ms until", "longest frame"
    );
    for (name, criteria) in [
        ("trip", vec![Criterion::Trip]),
        (
            "country, town",
            vec![
                Criterion::Location(Level::Country),
                Criterion::Location(Level::Town),
            ],
        ),
        (
            "year, month, day",
            vec![Criterion::Year, Criterion::Month, Criterion::Day],
        ),
        ("camera", vec![Criterion::Device]),
        ("year", vec![Criterion::Year]),
    ] {
        memories_profile::start();
        let mut new = app.shared.preferences().clone();
        new.criteria = criteria.clone();
        app.shared.change_preferences(new);
        let (start, mut longest) = (Instant::now(), 0.0f64);
        while app.viewer.scene().criteria != criteria && start.elapsed().as_secs() < 120 {
            let frame = Instant::now();
            app.frame();
            longest = longest.max(frame.elapsed().as_secs_f64() * 1000.0);
        }
        let took = start.elapsed().as_secs_f64() * 1000.0;
        memories_profile::stop();
        println!("{name:<28}{took:>12.0}{longest:>16.1}");
        let recording = memories_profile::collect();
        if let Ok(path) = recording.save_into(&dir.path().join("profiles")) {
            let table = std::fs::read_to_string(path.with_extension("txt")).unwrap_or_default();
            for line in table.lines().take(20) {
                println!("    {line}");
            }
        }
        app.rest(1.0);
    }
}
