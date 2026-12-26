//! Pictures of what the 3D mode shows from several places, to look for errors in it.
//!
//! ```text
//! cargo run --release -p memories-ui --example stereo_views -- FOLDER_WITH_MPO_FILES FOLDER_FOR_THE_PICTURES
//! ```
//!
//! Each picture has the views from -1 (left eye), -0.5, 0, 0.5, 1 (right eye) and 1.2, from the
//! top left to the bottom right. The folder with the files is only read.

use memories_engine::{Engine, GpuImport};
use memories_gpu::{wgpu, Gpu};
use memories_ui::{Fonts, Input, Key, Shared, Viewer};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const SIZE: [u32; 2] = [768, 640];
const PLACES: [f32; 6] = [-1.0, -0.5, 0.0, 0.5, 1.0, 1.2];

fn main() {
    let mut arguments = std::env::args_os().skip(1).map(PathBuf::from);
    let (Some(photos), Some(out)) = (arguments.next(), arguments.next()) else {
        println!("Give a folder with photos and one for the pictures");
        return;
    };
    let Some(gpu) = Gpu::all().into_iter().next() else {
        println!("There is no GPU");
        return;
    };
    let [width, height] = SIZE;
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
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let target = texture.create_view(&Default::default());
    let library = tempfile::tempdir().expect("a folder for the library");
    let engine = Engine::start(library.path().into(), GpuImport::Off, Arc::new(|| {}));
    engine.add_folder(photos);
    let mut shared = Shared::new(gpu.clone(), engine, texture.format());
    shared.set_fonts(Fonts::load(""));
    let mut viewer = Viewer::new(&shared, SIZE.map(|side| side as f32), 1.0);
    let mut now = 0.0;
    let mut run = |shared: &mut Shared, viewer: &mut Viewer, frames: usize| {
        for _ in 0..frames {
            now += 1.0 / 60.0;
            shared.poll(now, &mut [viewer]);
            viewer.frame(shared, &target, now);
            let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    run(&mut shared, &mut viewer, 100);
    while !shared.progress().is_idle() || viewer.scene().base.is_empty() {
        run(&mut shared, &mut viewer, 10);
    }
    run(&mut shared, &mut viewer, 100);
    viewer.input(&mut shared, Input::Key(Key::Enter));
    while viewer.focused() != Some(0) {
        viewer.input(&mut shared, Input::Key(Key::Left));
    }
    for index in 0..viewer.scene().base.len() {
        let mut waited = 0;
        while viewer.eyes_rect().is_none() && waited < 300 {
            run(&mut shared, &mut viewer, 10);
            waited += 10;
        }
        if viewer.eyes_rect().is_some() {
            let mut sheet = vec![0u8; (3 * width * 2 * height * 4) as usize];
            for (i, place) in PLACES.into_iter().enumerate() {
                viewer.look_from(place);
                run(&mut shared, &mut viewer, 40);
                let (left, top) = (i % 3 * width as usize, i / 3 * height as usize);
                let pixels = read(&gpu, &texture);
                for (y, row) in pixels.chunks_exact(width as usize * 4).enumerate() {
                    let at = ((top + y) * 3 * width as usize + left) * 4;
                    sheet[at..at + row.len()].copy_from_slice(row);
                }
            }
            save(&out.join(format!("views-{index}.png")), &sheet);
        }
        viewer.input(&mut shared, Input::Key(Key::Right));
        run(&mut shared, &mut viewer, 40);
    }
}

fn read(gpu: &Gpu, texture: &wgpu::Texture) -> Vec<u8> {
    let row = texture.width() * 4;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (row * texture.height()) as u64,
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
    let pixels = gpu.read_u32(&buffer);
    pixels.into_iter().flat_map(u32::to_le_bytes).collect()
}

fn save(path: &Path, rgba: &[u8]) {
    let file = std::fs::File::create(path).expect("the file can be written");
    let mut encoder = png::Encoder::new(file, 3 * SIZE[0], 2 * SIZE[1]);
    encoder.set_color(png::ColorType::Rgba);
    let mut writer = encoder.write_header().expect("a PNG");
    writer.write_image_data(rgba).expect("a PNG");
}
