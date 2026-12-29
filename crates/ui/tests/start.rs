//! What the window shows before anything else is ready.

use memories_gpu::{wgpu, Gpu};
use memories_ui::StartScreen;

fn picture(gpu: &Gpu, screen: &StartScreen, size: [u32; 2], scale: f32) -> Vec<[u8; 4]> {
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = texture.create_view(&Default::default());
    screen.draw(gpu, &view, size.map(|side| side as f32), scale);
    let row = (size[0] * 4).next_multiple_of(256);
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (row * size[1]).into(),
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
    let rows = pixels.chunks(row as usize / 4);
    rows.flat_map(|line| &line[..size[0] as usize])
        .map(|pixel| pixel.to_le_bytes())
        .collect()
}

const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

#[test]
fn without_movement_it_is_there_at_once_and_gone_at_once() {
    let Some(gpu) = Gpu::for_test() else { return };
    let mut screen = StartScreen::new(&gpu, FORMAT, "no such theme", true);
    screen.update(0.0, false);
    assert!(screen.covers() && !screen.moves());
    let drawn = picture(&gpu, &screen, [600, 300], 1.0);
    assert!(drawn.iter().any(|pixel| *pixel != drawn[0]), "no name");
    screen.update(0.1, true);
    assert!(screen.is_over());
    // Whatever goes wrong, the window is not covered forever.
    let mut screen = StartScreen::new(&gpu, FORMAT, "Ember", true);
    screen.update(0.0, false);
    screen.update(60.0, false);
    assert!(screen.is_over());
}
