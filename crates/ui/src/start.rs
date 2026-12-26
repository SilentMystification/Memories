//! The first picture of the window: the background in the colors of the user with the name of
//! the program, while everything else is made ready. It needs nothing but the GPU. The name is
//! drawn with lines, because no font is loaded yet. It breathes and drifts like the photos do.
//! If the start takes longer, a bar and a line of text tell what goes on.

use crate::renderer::{bytes_of, Plain};
use crate::theme::{by_name, Theme};
use memories_gpu::{wgpu, Gpu};

/// Of `lines` in start.wgsl.
const MOST_LINES: usize = 512;
/// Logical pixels: the usual height of a small letter, and room at the sides.
const LETTER: f32 = 34.0;
const MARGIN: f32 = 24.0;
/// Seconds to appear and to make way.
const APPEARING: f64 = 0.45;
const LEAVING: f64 = 0.35;
/// The user gets to see the window by then, whatever takes so long.
const LONGEST: f64 = 15.0;
/// Seconds until the bar and its text come. Most starts are over by then.
const PATIENCE: f64 = 0.6;
/// The height of a small letter of that text, in that of the name.
const SMALL: f32 = 0.26;
/// Half of the width of a line, for the name and the text.
const PEN: [f32; 2] = [0.075, 0.085];

/// What the program does before the library can be seen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    Opening,
    Reading,
    Arranging,
}

impl Stage {
    fn text(self) -> &'static str {
        match self {
            Self::Opening => "Opening your library",
            Self::Reading => "Reading your library",
            Self::Arranging => "Arranging your photos",
        }
    }

    /// How far the bar goes until the next one begins.
    fn goal(self) -> f64 {
        match self {
            Self::Opening => 0.4,
            Self::Reading => 0.75,
            Self::Arranging => 0.97,
        }
    }
}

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
    accent: [f32; 4],
    /// How strong the halo is, the end of the lines of the name, how much of the bar and its
    /// text shows, and how far it is.
    glow: f32,
    name: u32,
    news: f32,
    share: f32,
    /// Where the text begins, the height of its small letters, and the width of a line.
    text: [f32; 4],
    /// The bar: left, top, width and height.
    bar: [f32; 4],
    pen: f32,
    rest: [f32; 3],
    lines: [[f32; 4]; MOST_LINES],
}

// SAFETY: a `repr(C)` struct of f32 and u32 fields only, without padding.
unsafe impl Plain for Uniforms {}

/// A letter as lines, and its width. The unit is the height of a small letter, y goes up from
/// the base line.
fn letter(letter: char) -> (Vec<[f32; 4]>, f32) {
    let mut lines = Vec::new();
    let mut line = |points: &[[f32; 2]]| {
        for pair in points.windows(2) {
            let [[a, b], [c, d]] = [pair[0], pair[1]];
            lines.push([a, b, c, d]);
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
    let round = || arc([0.5, 0.5], [0.5, 0.5], 0.0, 360.0);
    let width = match letter {
        'M' => {
            line(&[[0.0, 0.0], [0.0, 1.4], [0.6, 0.5], [1.2, 1.4], [1.2, 0.0]]);
            1.2
        }
        'O' => {
            line(&arc([0.68, 0.7], [0.68, 0.7], 0.0, 360.0));
            1.36
        }
        'R' => {
            line(&[[0.0, 0.0], [0.0, 1.4], [0.5, 1.4]]);
            line(&arc([0.5, 1.03], [0.37, 0.37], 90.0, -90.0));
            line(&[[0.5, 0.66], [0.0, 0.66]]);
            line(&[[0.45, 0.66], [0.9, 0.0]]);
            0.9
        }
        'A' => {
            line(&[[0.0, 0.0], [0.58, 1.4], [1.16, 0.0]]);
            line(&[[0.2, 0.48], [0.96, 0.48]]);
            1.16
        }
        'a' | 'd' => {
            line(&round());
            line(&[[1.0, 0.0], [1.0, if letter == 'd' { 1.45 } else { 1.0 }]]);
            1.0
        }
        'b' => {
            line(&round());
            line(&[[0.0, 0.0], [0.0, 1.45]]);
            1.0
        }
        'p' => {
            line(&round());
            line(&[[0.0, 1.0], [0.0, -0.45]]);
            1.0
        }
        'e' => {
            let mut points = vec![[0.0, 0.5]];
            points.extend(arc([0.5, 0.5], [0.5, 0.5], 0.0, 318.0));
            line(&points);
            0.94
        }
        'g' => {
            line(&round());
            let mut points = vec![[1.0, 1.0]];
            points.extend(arc([0.5, 0.0], [0.5, 0.45], 0.0, -150.0));
            line(&points);
            1.0
        }
        'h' | 'n' => {
            line(&[[0.0, 0.0], [0.0, if letter == 'h' { 1.45 } else { 1.0 }]]);
            let mut points = arc([0.42, 0.58], [0.42, 0.42], 180.0, 0.0);
            points.push([0.84, 0.0]);
            line(&points);
            0.84
        }
        'l' => {
            line(&[[0.0, 0.0], [0.0, 1.45]]);
            0.0
        }
        'm' => {
            line(&[[0.0, 0.0], [0.0, 1.0]]);
            for center in [0.36, 1.08] {
                let mut points = arc([center, 0.64], [0.36, 0.36], 180.0, 0.0);
                points.push([center + 0.36, 0.0]);
                line(&points);
            }
            1.44
        }
        'o' => {
            line(&round());
            1.0
        }
        'r' => {
            line(&[[0.0, 0.0], [0.0, 1.0]]);
            line(&arc([0.4, 0.6], [0.4, 0.4], 180.0, 60.0));
            0.56
        }
        'i' => {
            line(&[[0.0, 0.0], [0.0, 1.0]]);
            line(&[[0.0, 1.38], [0.0, 1.39]]);
            0.0
        }
        's' => {
            let mut points = arc([0.32, 0.75], [0.31, 0.25], 35.0, 270.0);
            points.extend(arc([0.32, 0.25], [0.32, 0.25], 90.0, -145.0));
            line(&points);
            0.64
        }
        't' => {
            let mut points = vec![[0.22, 1.35]];
            points.extend(arc([0.47, 0.25], [0.25, 0.25], 180.0, 290.0));
            line(&points);
            line(&[[0.0, 1.0], [0.52, 1.0]]);
            0.55
        }
        'u' => {
            let mut points = vec![[0.0, 1.0]];
            points.extend(arc([0.42, 0.42], [0.42, 0.42], 180.0, 360.0));
            line(&points);
            line(&[[0.84, 1.0], [0.84, 0.0]]);
            0.84
        }
        'y' => {
            line(&[[0.0, 1.0], [0.43, 0.0]]);
            line(&[[0.86, 1.0], [0.24, -0.45]]);
            0.86
        }
        // A space.
        _ => 0.3,
    };
    (lines, width)
}

/// Where it begins, its width and its lines.
type Letter = (f32, f32, Vec<[f32; 4]>);

/// The letters of a text, each with where it begins, and how wide all of it is.
fn word(text: &str) -> (Vec<Letter>, f32) {
    let mut x = 0.0;
    let gap = 0.34;
    let place = |own: char| {
        let (lines, width) = letter(own);
        let at = x;
        x += width + gap;
        (at, width, lines)
    };
    let letters = text.chars().map(place).collect();
    (letters, x - gap)
}

/// The lines of the name at a time: every letter drifts and leans a little by itself, as the
/// photos do, and all of them breathe together.
fn moved(letters: &[Letter], width: f32, time: f64) -> Vec<[f32; 4]> {
    let breath = 1.0 + 0.018 * (time * 1.7).sin() as f32;
    let mut out = Vec::new();
    for (i, (x, wide, lines)) in letters.iter().enumerate() {
        let phase = i as f64 * 1.9;
        let up = 0.045 * (time * 1.15 + phase).sin() as f32;
        let aside = 0.025 * (time * 0.83 + 2.0 * phase).sin() as f32;
        let (sin, cos) = (0.03 * (time * 0.95 + 1.3 * phase).sin() as f32).sin_cos();
        let center = [x + wide / 2.0, 0.5];
        let point = |a: f32, b: f32| {
            let (dx, dy) = (x + a - center[0], b - center[1]);
            let at = [
                center[0] + dx * cos - dy * sin + aside,
                center[1] + dx * sin + dy * cos + up,
            ];
            // Around the middle of the name.
            [
                width / 2.0 + (at[0] - width / 2.0) * breath,
                0.5 + (at[1] - 0.5) * breath,
            ]
        };
        out.extend(lines.iter().map(|[a, b, c, d]| {
            let ([a, b], [c, d]) = (point(*a, *b), point(*c, *d));
            [a, b, c, d]
        }));
    }
    out
}

pub struct StartScreen {
    pipeline: wgpu::RenderPipeline,
    uniforms: wgpu::Buffer,
    group: wgpu::BindGroup,
    letters: Vec<Letter>,
    width: f32,
    stage: Stage,
    /// How much of the bar and the text shows, and how far it is.
    news: f64,
    share: f64,
    time: f64,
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
        let (letters, width) = word("Memories");
        Self {
            pipeline,
            uniforms,
            group,
            letters,
            width,
            stage: Stage::Opening,
            news: 0.0,
            share: 0.0,
            time: 0.0,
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
        !self.is_over() && (!self.still || self.news > 0.0 && self.news < 1.0)
    }

    /// What goes on now. It never goes back.
    pub fn set_stage(&mut self, stage: Stage) {
        self.stage = self.stage.max(stage);
    }

    /// What is told about it, if it takes long.
    pub fn news(&self) -> Option<(&'static str, f64)> {
        (self.news > 0.0).then(|| (self.stage.text(), self.share))
    }

    /// Goes on to this time in seconds. `ready` as soon as there is something to see below.
    pub fn update(&mut self, now: f64, ready: bool) {
        let began = *self.began.get_or_insert(now);
        // Making things ready can hold up a picture. It goes on where it was then.
        let passed = (now - self.last).clamp(0.0, 0.05);
        self.last = now;
        self.time += passed;
        if now - began > PATIENCE && !ready {
            let step = if self.still { 1.0 } else { passed / APPEARING };
            self.news = (self.news + step).min(1.0);
        }
        // Slower and slower, so that it always moves and never says too much.
        let goal = if ready { 1.0 } else { self.stage.goal() };
        let speed = if ready { 12.0 } else { 1.2 };
        self.share += (goal - self.share).max(0.0) * (1.0 - (-passed * speed).exp());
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
        let time = if self.still { 0.0 } else { self.time };
        let mut all = moved(&self.letters, self.width, time);
        let name = all.len();
        let (text, wide) = word(self.stage.text());
        for (x, _, lines) in &text {
            all.extend(lines.iter().map(|[a, b, c, d]| [x + a, *b, x + c, *d]));
        }
        let mut lines = [[0.0; 4]; MOST_LINES];
        for (to, from) in lines.iter_mut().zip(&all) {
            *to = *from;
        }
        let small = (SMALL * unit).min(room / wide);
        let middle = size[1] / 2.0 + 0.6 * unit;
        let bar = [
            (size[0] - self.width * unit * 0.6) / 2.0,
            middle + 1.05 * unit,
            self.width * unit * 0.6,
            (0.11 * unit).max(3.0),
        ];
        let pulse = 0.5 + 0.5 * (time * 1.7).sin() as f32;
        let uniforms = Uniforms {
            size,
            unit,
            count: all.len().min(MOST_LINES) as u32,
            origin: [(size[0] - self.width * unit) / 2.0, middle],
            // It goes first, so that it does not lie over other words.
            word: ease(self.word) * ease((2.0 * self.cover - 1.0).max(0.0)),
            cover: ease(self.cover),
            outside: self.theme.outside,
            inside: self.theme.inside,
            ink: self.theme.ink,
            accent: self.theme.accent,
            glow: if self.still { 0.0 } else { 0.10 + 0.14 * pulse },
            name: name as u32,
            news: ease(self.news) * ease((2.0 * self.cover - 1.0).max(0.0)),
            share: self.share as f32,
            text: [
                (size[0] - wide * small) / 2.0,
                bar[1] + bar[3] + 0.4 * unit + 1.4 * small,
                small,
                PEN[1],
            ],
            bar,
            pen: PEN[0] * (1.0 + 0.10 * if self.still { 0.0 } else { pulse }),
            rest: [0.0; 3],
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
    fn the_name_and_every_text_fit_into_the_shader() {
        let (letters, width) = word("Memories");
        for stage in [Stage::Opening, Stage::Reading, Stage::Arranging] {
            let (text, _) = word(stage.text());
            for (own, (_, _, lines)) in stage.text().chars().zip(&text) {
                assert_eq!(lines.is_empty(), own == ' ', "{own:?} cannot be drawn");
            }
            let lines =
                |all: &[Letter]| -> usize { all.iter().map(|(_, _, lines)| lines.len()).sum() };
            let count = lines(&letters) + lines(&text);
            assert!(count <= MOST_LINES, "{count}");
        }
        // However it moves, it stays where the shader looks for it.
        for i in 0..200 {
            for [a, b, c, d] in moved(&letters, width, i as f64 * 0.37) {
                assert!([a, c].iter().all(|x| (-0.3..=width + 0.3).contains(x)));
                assert!([b, d].iter().all(|y| (-0.3..=1.7).contains(y)));
            }
        }
        assert_eq!(size_of::<Uniforms>(), 160 + 16 * MOST_LINES);
    }
}
