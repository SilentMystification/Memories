//! What the window shows before anything else is ready.

use memories_gpu::{wgpu, Gpu};
use memories_ui::{Stage, StartScreen};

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
fn the_name_fades_in_on_the_colors_of_the_user_and_makes_way() {
    let Some(gpu) = Gpu::for_test() else { return };
    let mut screen = StartScreen::new(&gpu, FORMAT, "Paper", false);
    screen.update(3.0, false);
    let size = [600, 300];
    // How many pixels are dark like the ink, and in which columns.
    let dark = |screen: &StartScreen, size: [u32; 2]| {
        let all = picture(&gpu, screen, size, 1.0);
        assert!(all[0][0] > 235, "white at the edge: {:?}", all[0]);
        let marked = all.iter().enumerate().filter(|(_, p)| p[1] < 120);
        let columns: Vec<usize> = marked.map(|(i, _)| i % size[0] as usize).collect();
        let ends = (columns.iter().min().copied(), columns.iter().max().copied());
        (columns.len(), ends)
    };
    assert_eq!(
        dark(&screen, size).0,
        0,
        "nothing but the background at first"
    );
    assert_eq!(screen.news(), None, "most starts are over soon");
    assert!(screen.moves() && screen.covers());
    for i in 0..60 {
        screen.update(3.0 + i as f64 / 60.0, false);
    }
    assert!(screen.moves(), "the name breathes");
    let (count, (Some(left), Some(right))) = dark(&screen, size) else {
        panic!("no name");
    };
    assert!(count > 800, "{count}");
    assert!(left.abs_diff(599 - right) < 6, "{left} to {right}");
    // It gets smaller in a narrow window.
    let (_, (left, right)) = dark(&screen, [180, 200]);
    assert!(
        left.unwrap() >= 20 && right.unwrap() < 160,
        "{left:?} {right:?}"
    );

    // It takes longer, so there is news about it.
    assert!(screen.news().is_some());
    let (_, before) = screen.news().unwrap();
    screen.set_stage(Stage::Arranging);
    screen.set_stage(Stage::Reading);
    for i in 0..60 {
        screen.update(4.0 + i as f64 / 60.0, false);
    }
    let (text, share) = screen.news().unwrap();
    assert_eq!(text, "Arranging your photos", "it never goes back");
    assert!(share > before && share < 0.97);
    let still = picture(&gpu, &screen, size, 1.0);
    screen.update(5.2, false);
    assert!(picture(&gpu, &screen, size, 1.0) != still, "it moves");
    if let Ok(path) = std::env::var("MEMORIES_PICTURE") {
        std::fs::write(path, still.concat()).unwrap();
    }

    screen.update(6.0, true);
    assert!(!screen.covers() && !screen.is_over() && screen.moves());
    for i in 0..40 {
        screen.update(6.0 + i as f64 / 60.0, true);
    }
    assert!(screen.is_over() && !screen.moves());
}

#[test]
fn without_movement_it_is_there_at_once_and_gone_at_once() {
    let Some(gpu) = Gpu::for_test() else { return };
    let mut screen = StartScreen::new(&gpu, FORMAT, "no such theme", true);
    screen.update(0.0, false);
    assert!(screen.covers() && !screen.moves());
    screen.update(0.1, true);
    assert!(screen.is_over());
    // Whatever goes wrong, the window is not covered forever.
    let mut screen = StartScreen::new(&gpu, FORMAT, "Ember", true);
    screen.update(0.0, false);
    screen.update(60.0, false);
    assert!(screen.is_over());
}
