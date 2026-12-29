//! Draws into a file instead of a window. For development and bug reports.

use memories_engine::{Engine, GpuImport};
use memories_gpu::{wgpu, Gpu};
use memories_ui::{Fonts, Input, Key, More, Next, Shared, Viewer};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Gives up waiting for the library after this long.
const PATIENCE: Duration = Duration::from_secs(600);

pub fn run(
    data_dir: PathBuf,
    folders: Vec<PathBuf>,
    dropped: Vec<PathBuf>,
    file: &Path,
    [width, height]: [u32; 2],
    (search, keys): (&str, &[Key]),
) -> Result<(), String> {
    let gpu = Gpu::all().into_iter().next().ok_or("no GPU found")?;
    // Rows of a copied texture are padded to 256 bytes.
    let row = (width * 4).next_multiple_of(256);
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("screenshot"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&Default::default());
    let engine = Engine::start(data_dir, GpuImport::Real, Arc::new(|| {}));
    folders.into_iter().for_each(|path| engine.add_folder(path));
    let size = [width as f32, height as f32];
    let mut shared = Shared::new(gpu.clone(), engine, format);
    shared.set_fonts(Fonts::load(""));
    shared.set_usual_library(crate::platform::usual_library());
    let mut viewer = Viewer::new(&shared, size, 1.0);

    let start = Instant::now();
    let settle = |shared: &mut Shared, viewer: &mut Viewer| -> Result<(), String> {
        // Work arrives from other threads, so be quiet for a while first.
        let mut quiet = 0;
        while quiet < 30 {
            if start.elapsed() > PATIENCE {
                return Err("the library is still busy".into());
            }
            let now = start.elapsed().as_secs_f64();
            shared.poll(now, &mut [viewer]);
            if let Some(font) = shared.take_font_request() {
                shared.set_fonts(Fonts::load(&font));
            }
            if let Some(missing) = shared.take_missing() {
                shared.add_fonts(More::find(missing));
                quiet = 0;
            }
            let mut busy = viewer.frame(shared, &view, now) == Next::Now;
            busy |= shared.is_measuring();
            let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
            quiet = if busy || !shared.progress().is_idle() || shared.due().is_some() {
                0
            } else {
                quiet + 1
            };
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    };
    settle(&mut shared, &mut viewer)?;
    viewer.dropped(dropped);
    settle(&mut shared, &mut viewer)?;
    if !search.is_empty() {
        for input in [Input::Key(Key::Search), Input::Text(search.into())] {
            viewer.input(&mut shared, input);
            settle(&mut shared, &mut viewer)?;
        }
    }
    for key in keys {
        viewer.input(&mut shared, Input::Key(*key));
        settle(&mut shared, &mut viewer)?;
    }

    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("screenshot"),
        size: (row * height) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: None,
            },
        },
        texture.size(),
    );
    gpu.queue.submit([encoder.finish()]);
    let pixels: Vec<u8> = gpu
        .read_u32(&buffer)
        .chunks_exact(row as usize / 4)
        .flat_map(|line| &line[..width as usize])
        .flat_map(|pixel| pixel.to_le_bytes())
        .collect();
    save(file, width, height, &pixels).map_err(|error| error.to_string())
}

fn save(file: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), png::EncodingError> {
    let file = std::io::BufWriter::new(std::fs::File::create(file)?);
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.write_header()?.write_image_data(rgba)
}
