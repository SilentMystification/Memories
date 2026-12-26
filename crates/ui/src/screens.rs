//! One picture across several screens. Everything is drawn once, into a canvas around the
//! screen where the user began. A window on each screen shows the part that is there.

use memories_gpu::{wgpu, Gpu};

/// A screen as the system has arranged it, in pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Screen {
    /// What the system calls it, and where it is.
    pub name: String,
    /// For the user.
    pub label: String,
    pub at: [i32; 2],
    pub size: [u32; 2],
}

/// Where screens are on the canvas.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Arrangement {
    pub size: [u32; 2],
    /// The left and upper corner of each.
    pub corners: Vec<[u32; 2]>,
}

/// The first screen is the one where the controls are. It is in the middle of the canvas, so
/// that a photo which is opened fills it. What is on no screen is drawn for nothing.
pub fn arrange(screens: &[Screen]) -> Arrangement {
    let Some(home) = screens.first() else {
        return Arrangement {
            size: [1, 1],
            corners: Vec::new(),
        };
    };
    let axis = |i: usize| -> (u32, Vec<u32>) {
        // Twice as large, because the middle can be between two pixels.
        let middle = 2 * home.at[i] as i64 + home.size[i] as i64;
        let ends = |screen: &Screen| {
            let from = 2 * screen.at[i] as i64 - middle;
            [from, from + 2 * screen.size[i] as i64]
        };
        let far = screens.iter().flat_map(ends).map(i64::abs).max();
        let far = far.unwrap_or(0);
        let corners = screens.iter().map(|s| ((ends(s)[0] + far) / 2) as u32);
        (far as u32, corners.collect())
    };
    let ((width, x), (height, y)) = (axis(0), axis(1));
    Arrangement {
        size: [width.max(1), height.max(1)],
        corners: x.into_iter().zip(y).map(|(x, y)| [x, y]).collect(),
    }
}

/// What all of them show together.
pub struct Canvas {
    texture: wgpu::Texture,
    format: wgpu::TextureFormat,
    pipeline: wgpu::RenderPipeline,
}

impl Canvas {
    /// `None` if the graphics card cannot have a picture of this size.
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat, [width, height]: [u32; 2]) -> Option<Self> {
        let most = gpu.device.limits().max_texture_dimension_2d;
        if width.max(height) > most || width.min(height) == 0 {
            return None;
        }
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("several screens"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let source = include_str!("shaders/screens.wgsl");
        let module = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("several screens"),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
        let pipeline = gpu
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("several screens"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vertex"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fragment"),
                    compilation_options: Default::default(),
                    targets: &[Some(format.into())],
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
        Some(Self {
            texture,
            format,
            pipeline,
        })
    }

    pub fn size(&self) -> [u32; 2] {
        [self.texture.width(), self.texture.height()]
    }

    /// To draw everything into.
    pub fn view(&self) -> wgpu::TextureView {
        self.texture.create_view(&Default::default())
    }

    /// Fills a window with the part of the canvas that begins at a corner.
    pub fn show(&self, gpu: &Gpu, window: &wgpu::TextureView, corner: [u32; 2]) {
        debug_assert_eq!(self.format, self.texture.format());
        let device = &gpu.device;
        let numbers = memories_gpu::storage_buffer(gpu, "corner", 2);
        let bytes: Vec<u8> = corner.iter().flat_map(|side| side.to_le_bytes()).collect();
        gpu.queue.write_buffer(&numbers, 0, &bytes);
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("several screens"),
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&self.view()),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: numbers.as_entire_binding(),
                },
            ],
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("several screens"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: window,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        gpu.queue.submit([encoder.finish()]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(at: [i32; 2], size: [u32; 2]) -> Screen {
        Screen {
            name: format!("{at:?}"),
            label: String::new(),
            at,
            size,
        }
    }

    #[test]
    fn the_first_screen_is_in_the_middle_and_all_are_where_they_were() {
        let own = arrange(&[screen([500, -20], [1920, 1080])]);
        assert_eq!((own.size, own.corners), ([1920, 1080], vec![[0, 0]]));
        // One to the right that is lower and larger.
        let two = [
            screen([0, 0], [1920, 1080]),
            screen([1920, 300], [2560, 1440]),
        ];
        let both = arrange(&two);
        assert_eq!(both.size, [7040, 2400]);
        assert_eq!(both.corners, [[2560, 660], [4480, 960]]);
        assert!(arrange(&[]).corners.is_empty());
        let mut rng = memories_testkit::Rng(1);
        for _ in 0..2000 {
            let mut side = |most: u64| rng.below(most) as i32;
            let count = 1 + side(5) as usize;
            let screens: Vec<Screen> = (0..count)
                .map(|_| {
                    let at = [side(9000) - 4000, side(5000) - 2000];
                    screen(at, [1 + side(4000) as u32, 1 + side(2000) as u32])
                })
                .collect();
            let all = arrange(&screens);
            for (screen, corner) in screens.iter().zip(&all.corners) {
                for i in 0..2 {
                    assert!(corner[i] + screen.size[i] <= all.size[i], "{screens:?}");
                    let away = corner[i] as i64 - all.corners[0][i] as i64;
                    let real = (screen.at[i] - screens[0].at[i]) as i64;
                    assert_eq!(away, real, "{screens:?}");
                    // The middle, which can be between two pixels.
                    let middle = 2 * all.corners[0][i] + screens[0].size[i];
                    assert!(middle.abs_diff(all.size[i]) <= 1, "{screens:?}");
                }
            }
        }
    }
}
