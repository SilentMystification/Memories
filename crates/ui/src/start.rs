//! The first picture of the window: the background in the colors of the user with the name of
//! the program, while everything else is made ready. It needs nothing but the GPU. The name is
//! drawn with lines, because no font is loaded yet.

use crate::renderer::{bytes_of, Plain};
use crate::theme::{by_name, Theme};
use memories_gpu::{wgpu, Gpu};

/// Of `lines` in start.wgsl.
const MOST_LINES: usize = 128;
/// Logical pixels: the usual height of a small letter, and room at the sides.
const LETTER: f32 = 34.0;
const MARGIN: f32 = 24.0;
/// Seconds to appear and to make way.
const APPEARING: f64 = 0.45;
const LEAVING: f64 = 0.35;
/// The user gets to see the window by then, whatever takes so long.
const LONGEST: f64 = 15.0;

#[repr(C)]
#[derive(Clone, Copy)]
struct Uniforms {
    size: [f32; 2],
    unit: f32,
    count: u32,
    origin: [f32; 2],
    word: f32,
    cover: f32,
    outside: [f32; 4],
    inside: [f32; 4],
    ink: [f32; 4],
    lines: [[f32; 4]; MOST_LINES],
}

// SAFETY: a `repr(C)` struct of f32 and u32 fields only, without padding.
unsafe impl Plain for Uniforms {}

/// "Memories" as lines, and how wide it is. The unit is the height of a small letter.
fn word() -> (Vec<[f32; 4]>, f32) {
    let mut lines = Vec::new();
    let mut x = 0.0;
    let mut line = |x: f32, points: &[[f32; 2]]| {
        for pair in points.windows(2) {
            let [[a, b], [c, d]] = [pair[0], pair[1]];
            lines.push([x + a, b, x + c, d]);
        }
    };
    // Part of an ellipse, from one angle to another in degrees.
    let arc = |center: [f32; 2], radius: [f32; 2], from: f32, to: f32| -> Vec<[f32; 2]> {
        let steps = ((to - from).abs() / 24.0).ceil() as usize;
        let point = |i: usize| {
            let angle = (from + (to - from) * i as f32 / steps as f32).to_radians();
            let (sin, cos) = angle.sin_cos();
            [center[0] + radius[0] * cos, center[1] + radius[1] * sin]
        };
        (0..=steps).map(point).collect()
    };
    let gap = 0.34;
    for letter in "Memories".chars() {
        x += match letter {
            'M' => {
                let points = [[0.0, 0.0], [0.0, 1.4], [0.6, 0.5], [1.2, 1.4], [1.2, 0.0]];
                line(x, &points);
                1.2
            }
            'e' => {
                let mut points = vec![[0.0, 0.5]];
                points.extend(arc([0.5, 0.5], [0.5, 0.5], 0.0, 318.0));
                line(x, &points);
                0.94
            }
            'm' => {
                line(x, &[[0.0, 0.0], [0.0, 1.0]]);
                for center in [0.36, 1.08] {
                    let mut points = arc([center, 0.64], [0.36, 0.36], 180.0, 0.0);
                    points.push([center + 0.36, 0.0]);
                    line(x, &points);
                }
                1.44
            }
            'o' => {
                line(x, &arc([0.5, 0.5], [0.5, 0.5], 0.0, 360.0));
                1.0
            }
            'r' => {
                line(x, &[[0.0, 0.0], [0.0, 1.0]]);
                line(x, &arc([0.4, 0.6], [0.4, 0.4], 180.0, 60.0));
                0.56
            }
            'i' => {
                line(x, &[[0.0, 0.0], [0.0, 1.0]]);
                line(x, &[[0.0, 1.38], [0.0, 1.39]]);
                0.0
            }
            _ => {
                let mut points = arc([0.32, 0.75], [0.31, 0.25], 35.0, 270.0);
                points.extend(arc([0.32, 0.25], [0.32, 0.25], 90.0, -145.0));
                line(x, &points);
                0.64
            }
        } + gap;
    }
    (lines, x - gap)
}

pub struct StartScreen {
    pipeline: wgpu::RenderPipeline,
    uniforms: wgpu::Buffer,
    group: wgpu::BindGroup,
    lines: Vec<[f32; 4]>,
    width: f32,
    theme: Theme,
    still: bool,
    began: Option<f64>,
    last: f64,
    word: f64,
    cover: f64,
}

impl StartScreen {
    /// For textures of this format. `theme` as in the preferences. If `still`, nothing fades.
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat, theme: &str, still: bool) -> Self {
        let device = &gpu.device;
        let source = include_str!("shaders/start.wgsl");
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("start"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("start"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fragment"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("start"),
            size: size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("start"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            }],
        });
        let (lines, width) = word();
        Self {
            pipeline,
            uniforms,
            group,
            lines,
            width,
            theme: by_name(theme),
            still,
            began: None,
            last: 0.0,
            word: 0.0,
            cover: 1.0,
        }
    }

    /// For the parts of the window that the system draws.
    pub fn is_light(&self) -> bool {
        self.theme.is_light()
    }

    /// Nothing below it can be seen, so nothing there can be meant by the user.
    pub fn covers(&self) -> bool {
        self.cover == 1.0
    }

    /// It has made way for the library.
    pub fn is_over(&self) -> bool {
        self.cover == 0.0
    }

    /// Whether the next picture is different.
    pub fn moves(&self) -> bool {
        self.word < 1.0 || !self.covers() && !self.is_over()
    }

    /// Goes on to this time in seconds. `ready` as soon as there is something to see below.
    pub fn update(&mut self, now: f64, ready: bool) {
        let began = *self.began.get_or_insert(now);
        // Making things ready can hold up a picture. It goes on where it was then.
        let passed = (now - self.last).clamp(0.0, 0.05);
        self.last = now;
        let ready = ready || now - began > LONGEST;
        if self.still {
            self.word = 1.0;
            self.cover = if ready { 0.0 } else { 1.0 };
        } else if ready {
            self.cover = (self.cover - passed / LEAVING).max(0.0);
        } else {
            self.word = (self.word + passed / APPEARING).min(1.0);
        }
    }

    /// Draws it over what is in the texture, of this size in pixels.
    pub fn draw(&self, gpu: &Gpu, target: &wgpu::TextureView, size: [f32; 2], scale: f32) {
        let ease = |t: f64| (t * t * (3.0 - 2.0 * t)) as f32;
        let room = (size[0] - 2.0 * MARGIN * scale).max(1.0);
        let unit = (LETTER * scale).min(room / self.width);
        let mut lines = [[0.0; 4]; MOST_LINES];
        for (to, from) in lines.iter_mut().zip(&self.lines) {
            *to = *from;
        }
        let uniforms = Uniforms {
            size,
            unit,
            count: self.lines.len() as u32,
            origin: [
                (size[0] - self.width * unit) / 2.0,
                size[1] / 2.0 + 0.6 * unit,
            ],
            // It goes first, so that it does not lie over other words.
            word: ease(self.word) * ease((2.0 * self.cover - 1.0).max(0.0)),
            cover: ease(self.cover),
            outside: self.theme.outside,
            inside: self.theme.inside,
            ink: self.theme.ink,
            lines,
        };
        gpu.queue
            .write_buffer(&self.uniforms, 0, bytes_of(std::slice::from_ref(&uniforms)));
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let load = if self.covers() {
            wgpu::LoadOp::Clear(wgpu::Color::BLACK)
        } else {
            wgpu::LoadOp::Load
        };
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("start"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.group, &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        gpu.queue.submit([encoder.finish()]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_word_fits_into_the_shader() {
        let (lines, width) = word();
        assert!(lines.len() <= MOST_LINES, "{}", lines.len());
        let inside = |x: &f32| (-0.01..=width + 0.01).contains(x);
        assert!(lines.iter().all(|[a, _, c, _]| inside(a) && inside(c)));
        assert_eq!(size_of::<Uniforms>(), 80 + 16 * MOST_LINES);
    }
}
