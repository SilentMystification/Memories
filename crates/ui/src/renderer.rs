//! Pipelines, buffers and the order in which things are drawn.

use crate::shape::Shape;
use crate::text::ATLAS;
use memories_gpu::wgpu;
use memories_gpu::Gpu;
use std::ops::Range;

/// Matches `Globals` in common.wgsl.
#[derive(Clone, Copy, Debug, Default)]
#[repr(C)]
pub struct Globals {
    pub size: [f32; 2],
    pub scale: f32,
    /// Largest tilt of a photo now, in radians.
    pub lean: f32,
    pub outside: [f32; 4],
    pub inside: [f32; 4],
    pub outline: [f32; 4],
    pub zoom: f32,
    pub stride: u32,
    pub enlarge: f32,
    pub neutral: f32,
    /// Clock of the drifting photos, from 0 to 1.
    pub time: f32,
    /// How strongly the marks of the user show: 0 up close, 1 at a distance.
    pub marks: f32,
    /// Share of the usual drift.
    pub reach: f32,
    /// How many of `shakes` are used.
    pub shaking: u32,
    /// Clock of breathing from 0 to 1, how much smaller photos get, whether to draw
    /// softly, and nothing.
    pub breath: [f32; 4],
    pub shakes: [[f32; 4]; 4],
    /// Of the outlines, sRGB.
    pub labels: [[f32; 4]; 5],
    pub glow: [f32; 4],
}

/// Matches `Photo` in photos.wgsl.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[repr(C)]
pub struct PhotoQuad {
    pub center: [f32; 2],
    pub size: [f32; 2],
    pub uv: [f32; 4],
    pub layer: u32,
    pub alpha: f32,
    /// EXIF orientation by which the image is turned while it is drawn. In the next
    /// byte, the color label counted from 1.
    pub turn: u32,
    /// By which the photo is tilted, clockwise in radians.
    pub angle: f32,
    /// Where in the texture to sample at most, so that neighbors in an atlas do
    /// not show: left, top, right, bottom.
    pub bounds: [f32; 4],
}

/// Types made only of 32-bit numbers, without padding between them.
///
/// # Safety
/// Implementors must be `repr(C)` and have no padding or invalid bytes.
pub unsafe trait Plain: Copy {}
// SAFETY: all of these are `repr(C)` structs of f32 and u32 fields only, or arrays of f32.
unsafe impl Plain for Globals {}
unsafe impl Plain for PhotoQuad {}
unsafe impl Plain for Shape {}
unsafe impl Plain for [f32; 4] {}
unsafe impl Plain for memories_engine::BasePhoto {}

pub fn bytes_of<T: Plain>(items: &[T]) -> &[u8] {
    // SAFETY: `Plain` guarantees that every byte is initialized, and u8 has no
    // alignment requirement.
    unsafe { std::slice::from_raw_parts(items.as_ptr().cast(), std::mem::size_of_val(items)) }
}

/// A storage buffer that is replaced by a larger one when needed.
pub struct Growing {
    pub buffer: wgpu::Buffer,
    label: &'static str,
}

impl Growing {
    pub fn new(gpu: &Gpu, label: &'static str) -> Self {
        Self {
            buffer: Self::create(gpu, label, 4096),
            label,
        }
    }

    fn create(gpu: &Gpu, label: &'static str, size: u64) -> wgpu::Buffer {
        gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    /// Returns whether the buffer was replaced, which outdates bind groups.
    pub fn write(&mut self, gpu: &Gpu, bytes: &[u8]) -> bool {
        let needed = bytes.len() as u64;
        let grow = needed > self.buffer.size();
        if grow {
            let largest = gpu.device.limits().max_storage_buffer_binding_size;
            let size = needed.next_power_of_two().min(largest);
            self.buffer = Self::create(gpu, self.label, size.max(needed));
        }
        if !bytes.is_empty() {
            gpu.queue.write_buffer(&self.buffer, 0, bytes);
        }
        grow
    }
}

struct Pipelines {
    background: wgpu::RenderPipeline,
    base: wgpu::RenderPipeline,
    glow: wgpu::RenderPipeline,
    photo: wgpu::RenderPipeline,
    ui: wgpu::RenderPipeline,
}

/// Shader sources, which development builds can replace while running.
#[derive(Clone)]
pub struct Shaders {
    pub common: String,
    pub background: String,
    pub photos: String,
    pub ui: String,
}

impl Default for Shaders {
    fn default() -> Self {
        Self {
            common: include_str!("shaders/common.wgsl").into(),
            background: include_str!("shaders/background.wgsl").into(),
            photos: include_str!("shaders/photos.wgsl").into(),
            ui: include_str!("shaders/ui.wgsl").into(),
        }
    }
}

impl Shaders {
    /// Reads them from the source directory they were built from.
    pub fn from_source_dir() -> std::io::Result<Self> {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src/shaders/");
        let read = |name: &str| std::fs::read_to_string(format!("{dir}{name}.wgsl"));
        Ok(Self {
            common: read("common")?,
            background: read("background")?,
            photos: read("photos")?,
            ui: read("ui")?,
        })
    }
}

pub struct Renderer {
    format: wgpu::TextureFormat,
    pipelines: Pipelines,
    globals_layout: wgpu::BindGroupLayout,
    /// Storage buffer, image array and sampler.
    images_layout: wgpu::BindGroupLayout,
    ui_layout: wgpu::BindGroupLayout,
    centers_layout: wgpu::BindGroupLayout,
    centers: Growing,
    centers_group: wgpu::BindGroup,
    globals: wgpu::Buffer,
    globals_group: wgpu::BindGroup,
    sampler: wgpu::Sampler,
    quads: Growing,
    shapes: Growing,
    glyphs: wgpu::Texture,
    ui_group: wgpu::BindGroup,
    /// Changes when bind groups made with [`Renderer::image_group`] expire.
    pub generation: u32,
}

/// Quads that use the same images.
pub struct Draw<'a> {
    pub images: &'a wgpu::BindGroup,
    pub quads: Range<u32>,
}

pub struct FrameData<'a> {
    pub globals: Globals,
    pub shapes: &'a [Shape],
    /// The first shapes go below the photos, the rest above.
    pub shapes_below: u32,
    /// Center of each group of the scene, relative to that of the view, and its
    /// size as a share of the usual one. Used by the base layer.
    pub centers: &'a [[f32; 4]],
    /// Bind group and instance ranges of the base layer.
    pub base: Option<(&'a wgpu::BindGroup, &'a [Range<u32>])>,
    /// Bind group and number of the photos with stars, whose glow is below all
    /// photos.
    pub glow: Option<(&'a wgpu::BindGroup, u32)>,
    pub draws: &'a [Draw<'a>],
}

impl Renderer {
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat) -> Self {
        let device = &gpu.device;
        let both = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let buffer = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: both,
            ty: wgpu::BindingType::Buffer {
                ty,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let texture = |binding, view_dimension| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: both,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension,
                multisampled: false,
            },
            count: None,
        };
        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        let storage = wgpu::BufferBindingType::Storage { read_only: true };
        let globals_layout = layout("globals", &[buffer(0, wgpu::BufferBindingType::Uniform)]);
        let images_layout = layout(
            "images",
            &[
                buffer(0, storage),
                texture(1, wgpu::TextureViewDimension::D2Array),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        );
        let ui_layout = layout(
            "ui",
            &[
                buffer(0, storage),
                texture(1, wgpu::TextureViewDimension::D2),
            ],
        );
        let centers_layout = layout("centers", &[buffer(0, storage)]);
        let centers = Growing::new(gpu, "centers");
        let centers_group = centers_group(gpu, &centers_layout, &centers.buffer);
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let globals_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("globals"),
            layout: &globals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            }],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("smooth"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            // Only originals have smaller versions of themselves.
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let glyphs = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("glyphs"),
            size: wgpu::Extent3d {
                width: ATLAS,
                height: ATLAS,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let shapes = Growing::new(gpu, "shapes");
        let ui_group = ui_group(gpu, &ui_layout, &shapes.buffer, &glyphs);
        let pipelines = pipelines(
            gpu,
            format,
            &Shaders::default(),
            [&globals_layout, &images_layout, &ui_layout, &centers_layout],
        );
        Self {
            format,
            pipelines,
            globals_layout,
            images_layout,
            ui_layout,
            centers_layout,
            centers,
            centers_group,
            globals,
            globals_group,
            sampler,
            quads: Growing::new(gpu, "photo quads"),
            shapes,
            glyphs,
            ui_group,
            generation: 0,
        }
    }

    /// Uses other shader sources. If they do not compile, nothing changes and
    /// the compiler's message is returned.
    pub fn replace_shaders(&mut self, gpu: &Gpu, shaders: &Shaders) -> Result<(), String> {
        let scope = gpu.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let layouts = [
            &self.globals_layout,
            &self.images_layout,
            &self.ui_layout,
            &self.centers_layout,
        ];
        let pipelines = pipelines(gpu, self.format, shaders, layouts);
        match memories_gpu::block_on(scope.pop()) {
            Some(error) => Err(error.to_string()),
            None => {
                self.pipelines = pipelines;
                Ok(())
            }
        }
    }

    /// For photo quads by default, or for the base layer with its own buffer.
    pub fn image_group(
        &self,
        gpu: &Gpu,
        images: &wgpu::Texture,
        buffer: Option<&wgpu::Buffer>,
    ) -> wgpu::BindGroup {
        let view = images.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("images"),
            layout: &self.images_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.unwrap_or(&self.quads.buffer).as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        })
    }

    pub fn upload_glyphs(&self, gpu: &Gpu, pixels: &[u8]) {
        gpu.queue.write_texture(
            self.glyphs.as_image_copy(),
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(ATLAS),
                rows_per_image: None,
            },
            self.glyphs.size(),
        );
    }

    /// Call before making bind groups for a frame with these quads.
    pub fn upload_quads(&mut self, gpu: &Gpu, quads: &[PhotoQuad]) {
        if self.quads.write(gpu, bytes_of(quads)) {
            self.generation += 1;
        }
    }

    pub fn render(&mut self, gpu: &Gpu, target: &wgpu::TextureView, frame: &FrameData) {
        if self.shapes.write(gpu, bytes_of(frame.shapes)) {
            self.ui_group = ui_group(gpu, &self.ui_layout, &self.shapes.buffer, &self.glyphs);
        }
        if self.centers.write(gpu, bytes_of(frame.centers)) {
            self.centers_group = centers_group(gpu, &self.centers_layout, &self.centers.buffer);
        }
        gpu.queue
            .write_buffer(&self.globals, 0, bytes_of(&[frame.globals]));
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("window"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_bind_group(0, &self.globals_group, &[]);
            pass.set_pipeline(&self.pipelines.background);
            pass.draw(0..3, 0..1);
            let shapes = frame.shapes.len() as u32;
            let shape_range = |pass: &mut wgpu::RenderPass, range: Range<u32>| {
                if !range.is_empty() {
                    pass.set_pipeline(&self.pipelines.ui);
                    pass.set_bind_group(1, &self.ui_group, &[]);
                    pass.draw(0..4, range);
                }
            };
            shape_range(&mut pass, 0..frame.shapes_below);
            if let Some((group, count)) = frame.glow {
                pass.set_pipeline(&self.pipelines.glow);
                pass.set_bind_group(1, group, &[]);
                pass.set_bind_group(2, &self.centers_group, &[]);
                pass.draw(0..4, 0..count);
            }
            if let Some((group, ranges)) = frame.base {
                pass.set_pipeline(&self.pipelines.base);
                pass.set_bind_group(1, group, &[]);
                pass.set_bind_group(2, &self.centers_group, &[]);
                for range in ranges {
                    pass.draw(0..4, range.clone());
                }
            }
            pass.set_pipeline(&self.pipelines.photo);
            for draw in frame.draws {
                pass.set_bind_group(1, draw.images, &[]);
                pass.draw(0..4, draw.quads.clone());
            }
            shape_range(&mut pass, frame.shapes_below..shapes);
        }
        gpu.queue.submit([encoder.finish()]);
    }
}

fn centers_group(
    gpu: &Gpu,
    layout: &wgpu::BindGroupLayout,
    centers: &wgpu::Buffer,
) -> wgpu::BindGroup {
    gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("centers"),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: centers.as_entire_binding(),
        }],
    })
}

fn ui_group(
    gpu: &Gpu,
    layout: &wgpu::BindGroupLayout,
    shapes: &wgpu::Buffer,
    glyphs: &wgpu::Texture,
) -> wgpu::BindGroup {
    gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("ui"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: shapes.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(
                    &glyphs.create_view(&Default::default()),
                ),
            },
        ],
    })
}

fn pipelines(
    gpu: &Gpu,
    format: wgpu::TextureFormat,
    shaders: &Shaders,
    [globals, images, ui, centers]: [&wgpu::BindGroupLayout; 4],
) -> Pipelines {
    let module = |label, source: &str| {
        gpu.device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(format!("{}\n{source}", shaders.common).into()),
            })
    };
    let pipeline = |module: &wgpu::ShaderModule,
                    [vertex, fragment]: [&str; 2],
                    groups: &[&wgpu::BindGroupLayout],
                    topology| {
        let layouts: Vec<_> = std::iter::once(Some(globals))
            .chain(groups.iter().copied().map(Some))
            .collect();
        let layout = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(vertex),
                bind_group_layouts: &layouts,
                immediate_size: 0,
            });
        gpu.device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(vertex),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some(vertex),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some(fragment),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
    };
    let strip = wgpu::PrimitiveTopology::TriangleStrip;
    let list = wgpu::PrimitiveTopology::TriangleList;
    let background = module("background", &shaders.background);
    let photos = module("photos", &shaders.photos);
    let shapes = module("ui", &shaders.ui);
    Pipelines {
        background: pipeline(&background, ["vertex", "fragment"], &[], list),
        base: pipeline(
            &photos,
            ["base_vertex", "base_fragment"],
            &[images, centers],
            strip,
        ),
        glow: pipeline(
            &photos,
            ["glow_vertex", "glow_fragment"],
            &[images, centers],
            strip,
        ),
        photo: pipeline(
            &photos,
            ["photo_vertex", "photo_fragment"],
            &[images],
            strip,
        ),
        ui: pipeline(&shapes, ["vertex", "fragment"], &[ui], strip),
    }
}

const ORIGINAL: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// An empty texture for a decoded photo, with room for smaller versions of it.
pub fn original_texture(gpu: &Gpu, width: u32, height: u32) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("original"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: width.max(height).ilog2() + 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: ORIGINAL,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            | wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

/// Makes the smaller versions, without which a large photo would flicker when it
/// is shown small.
pub struct Shrinker(wgpu::util::TextureBlitter);

impl Shrinker {
    pub fn new(gpu: &Gpu) -> Self {
        let builder = wgpu::util::TextureBlitterBuilder::new(&gpu.device, ORIGINAL);
        Self(builder.sample_type(wgpu::FilterMode::Linear).build())
    }

    pub fn run(&self, gpu: &Gpu, texture: &wgpu::Texture) {
        let level = |n| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: n,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        for n in 1..texture.mip_level_count() {
            self.0
                .copy(&gpu.device, &mut encoder, &level(n - 1), &level(n));
        }
        gpu.queue.submit([encoder.finish()]);
    }
}
