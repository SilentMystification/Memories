//! Pipelines, buffers and the order in which things are drawn.

use crate::shape::Shape;
use crate::text::{ATLAS, PICTURES};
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
    /// softly, and [`Pieces::size`].
    pub breath: [f32; 4],
    pub shakes: [[f32; 4]; 4],
    /// Of the outlines, sRGB.
    pub labels: [[f32; 4]; 5],
    /// The colors of groups, see [`crate::emblem::palette`].
    pub groups: [[[u32; 4]; 32]; 2],
    pub glow: [f32; 4],
    /// How far every other photo of the base layer has faded, 0 to 1, and 1 if photos have the
    /// colors of their groups. The rest is unused.
    pub far: [f32; 4],
    /// First and last of the marked months, as in the photos, and how far all others have
    /// faded, 0 to 1. The rest is unused.
    pub months: [f32; 4],
    /// Photos that bob: their clock from 0 to 1, how far in photo units, and the largest angle.
    pub bob: [f32; 4],
    /// The seed of the photo that does not, and whether there is one.
    pub still: [u32; 4],
    /// By how much the view is turned, clockwise: the angle, its cosine and its sine. The rest
    /// is unused.
    pub turn: [f32; 4],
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
    /// EXIF orientation by which the image is turned while it is drawn. Above
    /// that byte, the number of a color: see [`mark_of`]. See also [`BARE`].
    pub turn: u32,
    /// By which the photo is tilted, clockwise in radians.
    pub angle: f32,
    /// Where in the texture to sample at most, so that neighbors in an atlas do
    /// not show: left, top, right, bottom.
    pub bounds: [f32; 4],
}

/// Added to [`PhotoQuad::turn`], shows only the photo, without a frame and round corners.
pub const BARE: u32 = 1 << 24;

/// Added to the color of a group, which tells it from that of a label.
const GROUPS: u32 = 8;

/// The color of a photo for [`PhotoQuad::turn`]: its label from 1 or that of its group. 0 for
/// none. The same as `mark` in photos.wgsl.
pub fn mark_of(photo: &memories_engine::BasePhoto, by_group: bool) -> u32 {
    let mark = match (by_group, photo.slot_of_group()) {
        (false, _) => photo.label(),
        (true, 0) => 0,
        (true, slot) => GROUPS + slot,
    };
    mark << 8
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
unsafe impl Plain for crate::stereo::PairUniform {}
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
        let grow = self.reserve(gpu, bytes.len() as u64);
        if !bytes.is_empty() {
            gpu.queue.write_buffer(&self.buffer, 0, bytes);
        }
        grow
    }

    /// Makes room for so many bytes. What was there is lost if that needs another buffer.
    fn reserve(&mut self, gpu: &Gpu, needed: u64) -> bool {
        let grow = needed > self.buffer.size();
        if grow {
            let largest = gpu.device.limits().max_storage_buffer_binding_size;
            let size = needed.next_power_of_two().min(largest);
            self.buffer = Self::create(gpu, self.label, size.max(needed));
        }
        grow
    }
}

struct Pipelines {
    background: wgpu::RenderPipeline,
    base: wgpu::RenderPipeline,
    glow: wgpu::RenderPipeline,
    photo: wgpu::RenderPipeline,
    stereo: wgpu::RenderPipeline,
    edited: wgpu::RenderPipeline,
    ui: wgpu::RenderPipeline,
    land: wgpu::RenderPipeline,
    coasts: wgpu::RenderPipeline,
    average: wgpu::ComputePipeline,
}

/// Shader sources, which development builds can replace while running.
#[derive(Clone)]
pub struct Shaders {
    pub common: String,
    pub background: String,
    pub photos: String,
    pub stereo: String,
    pub ui: String,
    pub map: String,
}

impl Default for Shaders {
    fn default() -> Self {
        Self {
            common: include_str!("shaders/common.wgsl").into(),
            background: include_str!("shaders/background.wgsl").into(),
            photos: include_str!("shaders/photos.wgsl").into(),
            stereo: include_str!("shaders/stereo.wgsl").into(),
            ui: include_str!("shaders/ui.wgsl").into(),
            map: include_str!("shaders/map.wgsl").into(),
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
            stereo: read("stereo")?,
            ui: read("ui")?,
            map: read("map")?,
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
    /// What a picture for 3D needs besides its images.
    pair_layout: wgpu::BindGroupLayout,
    map_layout: wgpu::BindGroupLayout,
    means_layout: wgpu::BindGroupLayout,
    averages_layout: wgpu::BindGroupLayout,
    centers: Growing,
    centers_group: wgpu::BindGroup,
    globals: wgpu::Buffer,
    globals_group: wgpu::BindGroup,
    sampler: wgpu::Sampler,
    quads: Growing,
    shapes: Growing,
    /// Letters, and pictures in color.
    glyphs: [wgpu::Texture; 2],
    ui_group: wgpu::BindGroup,
    /// Changes when bind groups made with [`Renderer::image_group`] expire.
    pub generation: u32,
}

/// Bytes of a photo in the base layer.
const PHOTO: u64 = std::mem::size_of::<memories_engine::BasePhoto>() as u64;

/// Photos of the base layer, in as many buffers as the GPU needs for them.
pub struct Pieces {
    buffers: Vec<Growing>,
    /// Photos in each but the last.
    pub size: u32,
    pub count: u32,
    /// For each buffer, made for this generation of the images.
    groups: Option<(u32, Vec<wgpu::BindGroup>)>,
    /// For each buffer, the mean colors of its photos.
    means: Vec<Means>,
    /// The stride and the pictures that these were made for.
    averaged: Option<(u32, u64)>,
    label: &'static str,
}

/// Colors of photos that stand for others. See `average` in photos.wgsl.
struct Means {
    colors: Growing,
    /// To read them.
    group: wgpu::BindGroup,
    numbers: wgpu::Buffer,
}

impl Means {
    fn new(gpu: &Gpu, renderer: &Renderer) -> Self {
        let colors = Growing::new(gpu, "mean colors");
        Self {
            group: single_group(gpu, "mean colors", &renderer.means_layout, &colors.buffer),
            colors,
            numbers: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("averages"),
                size: 16,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
        }
    }
}

impl Pieces {
    pub fn new(gpu: &Gpu, label: &'static str) -> Self {
        let limits = gpu.device.limits();
        let most = limits
            .max_buffer_size
            .min(limits.max_storage_buffer_binding_size);
        Self {
            buffers: Vec::new(),
            // Not more, because the shader gets it as a number with a point.
            size: (most / PHOTO).min(1 << 22) as u32,
            count: 0,
            groups: None,
            means: Vec::new(),
            averaged: None,
            label,
        }
    }

    pub fn write(&mut self, gpu: &Gpu, photos: &[memories_engine::BasePhoto]) {
        self.reserve(gpu, photos.len());
        self.write_part(gpu, photos, 0..photos.len());
    }

    /// The same if all before `from` are there already.
    pub fn write_from(&mut self, gpu: &Gpu, photos: &[memories_engine::BasePhoto], from: usize) {
        let lost = self.reserve(gpu, photos.len());
        let from = if lost { 0 } else { from };
        self.write_part(gpu, photos, from..photos.len());
    }

    /// Makes room for so many. Returns whether that needed other buffers, and all of them have to
    /// be written.
    pub fn reserve(&mut self, gpu: &Gpu, count: usize) -> bool {
        let mut lost = false;
        self.count = count as u32;
        let size = self.size as usize;
        let needed = count.div_ceil(size).max(1);
        if self.buffers.len() != needed {
            self.groups = None;
        }
        self.buffers
            .resize_with(needed, || Growing::new(gpu, self.label));
        for (number, buffer) in self.buffers.iter_mut().enumerate() {
            let here = (count - number * size).min(size);
            if buffer.reserve(gpu, here as u64 * PHOTO) {
                self.groups = None;
                lost = true;
            }
        }
        lost
    }

    pub fn write_part(
        &mut self,
        gpu: &Gpu,
        photos: &[memories_engine::BasePhoto],
        part: Range<usize>,
    ) {
        self.averaged = None;
        let size = self.size as usize;
        let mut from = part.start;
        while from < part.end {
            let end = ((from / size + 1) * size).min(part.end);
            let (buffer, at) = (
                &self.buffers[from / size].buffer,
                (from % size) as u64 * PHOTO,
            );
            gpu.queue
                .write_buffer(buffer, at, bytes_of(&photos[from..end]));
            from = end;
        }
    }

    /// Call before drawing. `generation` changes when `images` is another texture.
    pub fn bind(
        &mut self,
        gpu: &Gpu,
        renderer: &Renderer,
        images: &wgpu::Texture,
        generation: u32,
    ) {
        if self
            .groups
            .as_ref()
            .is_none_or(|(made, _)| *made != generation)
        {
            let buffers = self.buffers.iter();
            let group = |b: &Growing| renderer.image_group(gpu, images, Some(&b.buffer));
            self.groups = Some((generation, buffers.map(group).collect()));
        }
    }

    /// Call after [`Pieces::bind`] and before drawing with this stride. Works out the mean colors,
    /// if they are needed and something has changed. `pictures` changes with the images.
    pub fn average(
        &mut self,
        gpu: &Gpu,
        renderer: &Renderer,
        (stride, fading): (u32, f32),
        pictures: u64,
    ) {
        let count = self.buffers.len();
        self.means.truncate(count);
        self.means.resize_with(count, || Means::new(gpu, renderer));
        let wanted = Some((stride, pictures));
        if stride == 1 && fading == 0.0 || self.averaged == wanted {
            return;
        }
        let Some((_, groups)) = &self.groups else {
            return;
        };
        self.averaged = wanted;
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        for (number, (means, images)) in self.means.iter_mut().zip(groups).enumerate() {
            let here = in_piece(number as u32, self.size, stride);
            let before = number as u32 * self.size;
            let last = self.count.div_ceil(stride);
            let drawn = here.end.min(last).saturating_sub(here.start);
            if drawn == 0 {
                continue;
            }
            if means.colors.reserve(gpu, drawn as u64 * 8) {
                let (layout, colors) = (&renderer.means_layout, &means.colors.buffer);
                means.group = single_group(gpu, "mean colors", layout, colors);
            }
            let numbers = [stride, before, here.start * stride - before, drawn];
            gpu.queue
                .write_buffer(&means.numbers, 0, bytes_of(&numbers));
            let own = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("averages"),
                layout: &renderer.averages_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: means.numbers.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: means.colors.buffer.as_entire_binding(),
                    },
                ],
            });
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&renderer.pipelines.average);
            pass.set_bind_group(0, &own, &[]);
            pass.set_bind_group(1, images, &[]);
            pass.dispatch_workgroups(drawn.div_ceil(128), 1, 1);
        }
        gpu.queue.submit([encoder.finish()]);
    }

    /// `ranges` count only every `stride`th photo.
    fn draw(&self, pass: &mut wgpu::RenderPass, ranges: &[Range<u32>], stride: u32) {
        let groups = self.groups.iter().flat_map(|(_, groups)| groups);
        for (number, group) in groups.enumerate() {
            let number = number as u32;
            let here = in_piece(number, self.size, stride);
            let mut bound = false;
            for range in ranges {
                let range = range.start.max(here.start)..range.end.min(here.end);
                if range.is_empty() {
                    continue;
                }
                if !std::mem::replace(&mut bound, true) {
                    pass.set_bind_group(1, group, &[]);
                    if let Some(means) = self.means.get(number as usize) {
                        pass.set_bind_group(3, &means.group, &[]);
                    }
                }
                // The shader finds out from the vertices which piece it is.
                pass.draw(4 * number..4 * number + 4, range);
            }
        }
    }
}

/// Which of every `stride`th photos are in a piece.
fn in_piece(number: u32, size: u32, stride: u32) -> Range<u32> {
    let first = |piece: u64| (piece * size as u64).div_ceil(stride as u64) as u32;
    first(number.into())..first(number as u64 + 1)
}

/// Quads that use the same images.
pub struct Draw<'a> {
    pub images: &'a wgpu::BindGroup,
    /// From [`Renderer::pair_group`], for a picture that is drawn in 3D.
    pub pair: Option<&'a wgpu::BindGroup>,
    /// With other colors. The quads have numbers for these in place of parts of the
    /// texture: see `edited_vertex` in photos.wgsl.
    pub edited: bool,
    pub quads: Range<u32>,
}

/// Land, coasts and borders.
pub struct MapDraw<'a> {
    pub group: &'a wgpu::BindGroup,
    pub corners: &'a wgpu::Buffer,
    /// Of the corners.
    pub land: Vec<Range<u32>>,
    /// Of the points where a piece of a line begins.
    pub lines: Vec<Range<u32>>,
}

pub struct FrameData<'a> {
    pub globals: Globals,
    pub shapes: &'a [Shape],
    /// The first shapes go below the photos, the rest above.
    pub shapes_below: u32,
    /// Center of each group of the scene, relative to that of the view, and its
    /// size as a share of the usual one. Used by the base layer.
    pub centers: &'a [[f32; 4]],
    /// The base layer, and which photos to draw after leaving out those that `stride`
    /// does.
    pub base: (&'a Pieces, &'a [Range<u32>]),
    /// Photos with stars, whose glow is below all photos.
    pub glow: Option<&'a Pieces>,
    pub draws: &'a [Draw<'a>],
    /// Below everything else.
    pub map: Option<&'a MapDraw<'a>>,
}

impl Renderer {
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat) -> Self {
        let device = &gpu.device;
        // The small pictures are also averaged.
        let both = wgpu::ShaderStages::VERTEX_FRAGMENT | wgpu::ShaderStages::COMPUTE;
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
                    visibility: both,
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
                texture(2, wgpu::TextureViewDimension::D2),
            ],
        );
        let centers_layout = layout("centers", &[buffer(0, storage)]);
        let pair_layout = layout(
            "pair",
            &[
                buffer(0, wgpu::BufferBindingType::Uniform),
                texture(1, wgpu::TextureViewDimension::D2Array),
            ],
        );
        let map_layout = layout(
            "map",
            &[
                buffer(0, wgpu::BufferBindingType::Uniform),
                buffer(1, storage),
            ],
        );
        let means_layout = layout("mean colors", &[buffer(0, storage)]);
        let averages_layout = layout(
            "averages",
            &[
                buffer(0, wgpu::BufferBindingType::Uniform),
                wgpu::BindGroupLayoutEntry {
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ..buffer(1, wgpu::BufferBindingType::Storage { read_only: false })
                },
            ],
        );
        let centers = Growing::new(gpu, "centers");
        let centers_group = single_group(gpu, "centers", &centers_layout, &centers.buffer);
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
        let page = |label, side, format| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: side,
                    height: side,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
        };
        let glyphs = [
            page("glyphs", ATLAS, wgpu::TextureFormat::R8Unorm),
            page("emoji", PICTURES, wgpu::TextureFormat::Rgba8UnormSrgb),
        ];
        let shapes = Growing::new(gpu, "shapes");
        let ui_group = ui_group(gpu, &ui_layout, &shapes.buffer, &glyphs);
        let pipelines = pipelines(
            gpu,
            format,
            &Shaders::default(),
            [
                &globals_layout,
                &images_layout,
                &ui_layout,
                &centers_layout,
                &pair_layout,
                &map_layout,
                &means_layout,
                &averages_layout,
            ],
        );
        Self {
            format,
            pipelines,
            globals_layout,
            images_layout,
            ui_layout,
            centers_layout,
            pair_layout,
            map_layout,
            means_layout,
            averages_layout,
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
            &self.pair_layout,
            &self.map_layout,
            &self.means_layout,
            &self.averages_layout,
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

    /// For [`Draw::pair`].
    pub fn pair_group(
        &self,
        gpu: &Gpu,
        uniform: &wgpu::Buffer,
        depths: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("pair"),
            layout: &self.pair_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(depths),
                },
            ],
        })
    }

    /// For [`MapDraw::group`].
    pub fn map_group(
        &self,
        gpu: &Gpu,
        uniform: &wgpu::Buffer,
        points: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("map"),
            layout: &self.map_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: points.as_entire_binding(),
                },
            ],
        })
    }

    /// The lines of letters and pictures that have changed.
    pub fn upload_glyphs(&self, gpu: &Gpu, pages: [Option<(Range<u32>, &[u8])>; 2]) {
        for (texture, lines) in self.glyphs.iter().zip(pages) {
            let Some((lines, pixels)) = lines else {
                continue;
            };
            let size = [texture.width(), lines.len() as u32];
            write_texture(gpu, texture, [0, lines.start, 0], size, pixels);
        }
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
            let (layout, centers) = (&self.centers_layout, &self.centers.buffer);
            self.centers_group = single_group(gpu, "centers", layout, centers);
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
            if let Some(map) = frame.map {
                pass.set_bind_group(1, map.group, &[]);
                pass.set_pipeline(&self.pipelines.land);
                pass.set_index_buffer(map.corners.slice(..), wgpu::IndexFormat::Uint32);
                for range in &map.land {
                    pass.draw_indexed(range.clone(), 0, 0..1);
                }
                pass.set_pipeline(&self.pipelines.coasts);
                for range in &map.lines {
                    pass.draw(0..4, range.clone());
                }
            }
            shape_range(&mut pass, 0..frame.shapes_below);
            if let Some(pieces) = frame.glow {
                pass.set_pipeline(&self.pipelines.glow);
                pass.set_bind_group(2, &self.centers_group, &[]);
                let all = 0..pieces.count;
                pieces.draw(&mut pass, std::slice::from_ref(&all), 1);
            }
            {
                let (pieces, ranges) = frame.base;
                pass.set_pipeline(&self.pipelines.base);
                pass.set_bind_group(2, &self.centers_group, &[]);
                pieces.draw(&mut pass, ranges, frame.globals.stride);
            }
            for draw in frame.draws {
                match draw.pair {
                    None if draw.edited => pass.set_pipeline(&self.pipelines.edited),
                    None => pass.set_pipeline(&self.pipelines.photo),
                    Some(pair) => {
                        pass.set_pipeline(&self.pipelines.stereo);
                        pass.set_bind_group(2, pair, &[]);
                    }
                }
                pass.set_bind_group(1, draw.images, &[]);
                pass.draw(0..4, draw.quads.clone());
            }
            shape_range(&mut pass, frame.shapes_below..shapes);
        }
        gpu.queue.submit([encoder.finish()]);
    }
}

/// With only one buffer.
fn single_group(
    gpu: &Gpu,
    label: &str,
    layout: &wgpu::BindGroupLayout,
    buffer: &wgpu::Buffer,
) -> wgpu::BindGroup {
    gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: buffer.as_entire_binding(),
        }],
    })
}

fn ui_group(
    gpu: &Gpu,
    layout: &wgpu::BindGroupLayout,
    shapes: &wgpu::Buffer,
    glyphs: &[wgpu::Texture; 2],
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
                    &glyphs[0].create_view(&Default::default()),
                ),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(
                    &glyphs[1].create_view(&Default::default()),
                ),
            },
        ],
    })
}

/// Draws without buffers of corners: the shaders know where all is. Without a layout, it is what
/// the shaders use.
pub(crate) fn render_pipeline(
    gpu: &Gpu,
    module: &wgpu::ShaderModule,
    [vertex, fragment]: [&str; 2],
    layout: Option<&wgpu::PipelineLayout>,
    topology: wgpu::PrimitiveTopology,
    (format, blend): (wgpu::TextureFormat, Option<wgpu::BlendState>),
) -> wgpu::RenderPipeline {
    gpu.device
        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(vertex),
            layout,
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
                    blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        })
}

/// The same for one shader that fills the whole window.
pub(crate) fn window_pipeline(
    gpu: &Gpu,
    label: &str,
    source: &str,
    look: (wgpu::TextureFormat, Option<wgpu::BlendState>),
) -> wgpu::RenderPipeline {
    let module = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
    let list = wgpu::PrimitiveTopology::TriangleList;
    render_pipeline(gpu, &module, ["vertex", "fragment"], None, list, look)
}

fn pipelines(
    gpu: &Gpu,
    format: wgpu::TextureFormat,
    shaders: &Shaders,
    [globals, images, ui, centers, pair, map, means, averages]: [&wgpu::BindGroupLayout; 8],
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
        let entries = [vertex, fragment];
        let blend = Some(wgpu::BlendState::ALPHA_BLENDING);
        render_pipeline(
            gpu,
            module,
            entries,
            Some(&layout),
            topology,
            (format, blend),
        )
    };
    let strip = wgpu::PrimitiveTopology::TriangleStrip;
    let list = wgpu::PrimitiveTopology::TriangleList;
    let background = module("background", &shaders.background);
    let photos = module("photos", &shaders.photos);
    let stereo = module("stereo", &format!("{}\n{}", shaders.photos, shaders.stereo));
    let shapes = module("ui", &shaders.ui);
    let world = module("map", &shaders.map);
    let average = gpu
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("average"),
            bind_group_layouts: &[Some(averages), Some(images)],
            immediate_size: 0,
        });
    let average = gpu
        .device
        .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("average"),
            layout: Some(&average),
            module: &photos,
            entry_point: Some("average"),
            compilation_options: Default::default(),
            cache: None,
        });
    Pipelines {
        background: pipeline(&background, ["vertex", "fragment"], &[], list),
        base: pipeline(
            &photos,
            ["base_vertex", "base_fragment"],
            &[images, centers, means],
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
        edited: pipeline(
            &photos,
            ["edited_vertex", "edited_fragment"],
            &[images],
            strip,
        ),
        stereo: pipeline(
            &stereo,
            ["photo_vertex", "stereo_fragment"],
            &[images, pair],
            strip,
        ),
        ui: pipeline(&shapes, ["vertex", "fragment"], &[ui], strip),
        land: pipeline(&world, ["land_vertex", "land_fragment"], &[map], list),
        coasts: pipeline(&world, ["line_vertex", "line_fragment"], &[map], strip),
        average,
    }
}

const ORIGINAL: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
/// Its numbers as they are.
const AS_STORED: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Writes a part of one layer. `bytes` are its lines without gaps.
pub(crate) fn write_texture(
    gpu: &Gpu,
    texture: &wgpu::Texture,
    [x, y, z]: [u32; 3],
    [width, height]: [u32; 2],
    bytes: &[u8],
) {
    // Compressed ones have lines of blocks.
    let format = texture.format();
    let block = format.block_copy_size(None).unwrap_or(4);
    let row = width.div_ceil(format.block_dimensions().0) * block;
    gpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            origin: wgpu::Origin3d { x, y, z },
            ..texture.as_image_copy()
        },
        bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(row),
            rows_per_image: None,
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
}

/// A texture and what shaders need to read it, which is made once and not for every frame.
pub struct Bound {
    texture: wgpu::Texture,
    /// With the [`Renderer::generation`] that it was made for.
    group: Option<(u32, wgpu::BindGroup)>,
}

impl Bound {
    pub fn new(texture: wgpu::Texture) -> Self {
        Self {
            texture,
            group: None,
        }
    }

    /// Call before [`Bound::group`], after the quads were uploaded.
    pub fn bind(&mut self, gpu: &Gpu, renderer: &Renderer) {
        let now = renderer.generation;
        if self.group.as_ref().is_none_or(|(made, _)| *made != now) {
            self.group = Some((now, renderer.image_group(gpu, &self.texture, None)));
        }
    }

    pub fn group(&self) -> Option<&wgpu::BindGroup> {
        self.group.as_ref().map(|(_, group)| group)
    }
}

impl std::ops::Deref for Bound {
    type Target = wgpu::Texture;

    fn deref(&self) -> &wgpu::Texture {
        &self.texture
    }
}

/// An empty texture for a decoded photo, with room for smaller versions of it. `layers` is how
/// many pictures it has.
pub fn original_texture(gpu: &Gpu, width: u32, height: u32, layers: u32) -> wgpu::Texture {
    texture_of(gpu, [width, height], layers, &[])
}

/// The same for videos. See [`Shrinker::bring`].
pub fn video_texture(gpu: &Gpu, width: u32, height: u32) -> wgpu::Texture {
    texture_of(gpu, [width, height], 1, &[AS_STORED])
}

fn texture_of(
    gpu: &Gpu,
    [width, height]: [u32; 2],
    layers: u32,
    view_formats: &[wgpu::TextureFormat],
) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("original"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: layers,
        },
        mip_level_count: width.max(height).ilog2() + 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: ORIGINAL,
        usage: wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_DST
            // To compare pictures.
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats,
        texture_binding_view_dimension: None,
    })
}

/// Makes the smaller versions, without which a large photo would flicker when it
/// is shown small.
pub struct Shrinker {
    smaller: wgpu::util::TextureBlitter,
    same: wgpu::util::TextureBlitter,
}

impl Shrinker {
    pub fn new(gpu: &Gpu) -> Self {
        let builder = wgpu::util::TextureBlitterBuilder::new(&gpu.device, ORIGINAL);
        Self {
            smaller: builder.sample_type(wgpu::FilterMode::Linear).build(),
            same: wgpu::util::TextureBlitter::new(&gpu.device, AS_STORED),
        }
    }

    /// Copies a texture whose colors are in another order to a [`video_texture`] of the same
    /// size. `done` is called once the card has read it.
    pub fn bring(
        &self,
        gpu: &Gpu,
        from: &wgpu::Texture,
        to: &wgpu::Texture,
        done: impl FnOnce() + Send + 'static,
    ) {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let to = to.create_view(&wgpu::TextureViewDescriptor {
            format: Some(AS_STORED),
            mip_level_count: Some(1),
            ..Default::default()
        });
        let from = from.create_view(&Default::default());
        self.same.copy(&gpu.device, &mut encoder, &from, &to);
        encoder.on_submitted_work_done(done);
        gpu.queue.submit([encoder.finish()]);
    }

    pub fn run(&self, gpu: &Gpu, texture: &wgpu::Texture) {
        let level = |n, layer| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_mip_level: n,
                mip_level_count: Some(1),
                base_array_layer: layer,
                array_layer_count: Some(1),
                ..Default::default()
            })
        };
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        for layer in 0..texture.depth_or_array_layers() {
            for n in 1..texture.mip_level_count() {
                let (from, to) = (level(n - 1, layer), level(n, layer));
                self.smaller.copy(&gpu.device, &mut encoder, &from, &to);
            }
        }
        gpu.queue.submit([encoder.finish()]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_photo_is_in_one_piece() {
        for (size, stride) in [
            (4, 1),
            (4, 3),
            (4, 4),
            (4, 9),
            (1, 1),
            (7, 2),
            (1 << 22, 4095),
        ] {
            let mut next = 0;
            for piece in 0..12 {
                let here = in_piece(piece, size, stride);
                assert_eq!(here.start, next, "{size} {stride}");
                // As in the shader.
                let place = |i: u32| (i * stride).checked_sub(piece * size).unwrap();
                assert!(here.clone().all(|i| place(i) < size), "{size} {stride}");
                next = here.end;
            }
            assert_eq!(next, (12 * size).div_ceil(stride));
        }
    }
}
