//! Pictures for 3D (`.mpo`): the picture for one eye, or a view from any place between both,
//! which moves with a finger or the mouse.

use crate::photos::ORIGINAL_BUDGET;
use crate::renderer::{bytes_of, original_texture, PhotoQuad, Renderer, Shrinker};
use crate::shape::Effect;
use crate::theme::alpha;
use crate::widgets::{Id, Widgets, TARGET};
use crate::Rect;
use memories_engine::{PhotoId, Stereo};
use memories_gpu::{wgpu, Gpu};
use std::collections::HashMap;

/// The first of three buttons.
const EYES: Id = crate::widgets::Id(1120);
/// Logical pixels: of each button, and around them.
const WIDTH: f32 = 72.0;
const PADDING: f32 = 5.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Left,
    Right,
    /// Seen from between both eyes, or a little beside them.
    Deep,
}

impl Mode {
    const ALL: [(Mode, &'static str); 3] = [
        (Mode::Left, "Left"),
        (Mode::Right, "Right"),
        (Mode::Deep, "3D"),
    ];

    pub fn next(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Deep,
            Self::Deep => Self::Left,
        }
    }
}

/// Seconds for a change of what is shown.
const APPEARING: f64 = 0.12;
const DEEPENING: f64 = 0.3;
/// How far beyond the eyes the view can go, where -1 is the left one and 1 the right one.
/// Further out, what no eye has seen would have to be made up.
const FARTHEST: f32 = 1.2;
/// Share of the width of a picture to drag from one eye to the other.
const DRAG: f32 = 0.5;
/// What a key does.
const NUDGE: f32 = 0.35;
/// The picture sways that far by itself, and so many seconds for back and forth.
const SWAY: f32 = 0.6;
const SWAYING: f64 = 6.0;
/// Seconds that a view chosen with a key stays.
const PATIENCE: f64 = 2.5;

/// What a window shows of a picture for 3D.
pub struct Eyes {
    /// What the user has chosen. The photo is shown as it is everywhere else until then.
    pub mode: Option<Mode>,
    /// From where it is looked at now, and where that goes: -1 is the left eye.
    tilt: f32,
    goal: f32,
    /// The view while a pointer that moves it is down, before it was moved.
    held: Option<f32>,
    /// Seconds until it begins to sway.
    patience: f64,
    /// Seconds of swaying.
    clock: f64,
    /// How quickly it follows, in seconds. Slowly after it was let go.
    lag: f64,
    /// How much the pair covers the photo, how much of it is the right eye, and how much is
    /// in 3D. From 0 to 1.
    on: f32,
    right: f32,
    deep: f32,
    /// Of the control.
    shown: f32,
    /// The photo, by its place in the scene, and its file for 3D. And since when.
    pub subject: Option<(usize, PhotoId)>,
    pub since: f64,
    /// Where the control was drawn.
    pub rect: Option<Rect>,
}

impl Default for Eyes {
    fn default() -> Self {
        Self {
            mode: None,
            tilt: -1.0,
            goal: -1.0,
            held: None,
            patience: 0.0,
            clock: 0.0,
            lag: 0.05,
            on: 0.0,
            right: 0.0,
            deep: 0.0,
            shown: 0.0,
            subject: None,
            since: 0.0,
            rect: None,
        }
    }
}

impl Eyes {
    /// The photo that is large in the window now, if it has a file for 3D.
    pub fn look_at(&mut self, subject: Option<(usize, PhotoId)>, now: f64) {
        if subject.map(|(_, file)| file) != self.subject.map(|(_, file)| file) {
            // The next one starts as it is shown everywhere else, and then becomes this.
            (self.on, self.deep, self.shown) = (0.0, 0.0, 0.0);
            self.right = (self.mode == Some(Mode::Right)) as u32 as f32;
            self.held = None;
            self.since = now;
        }
        self.subject = subject;
    }

    pub fn is_deep(&self) -> bool {
        self.mode == Some(Mode::Deep) && self.subject.is_some() && self.shown > 0.0
    }

    pub fn choose(&mut self, mode: Mode) {
        if mode == Mode::Deep && self.mode != Some(Mode::Deep) {
            // From the eye that is shown now.
            self.tilt = self.right * 2.0 - 1.0;
            self.goal = 0.0;
            (self.clock, self.patience, self.lag) = (0.0, 0.0, 0.5);
        }
        self.mode = Some(mode);
        self.held = None;
    }

    /// A pointer went down on it.
    pub fn hold(&mut self) {
        self.held = Some(self.tilt);
        (self.goal, self.lag) = (self.tilt, 0.04);
    }

    pub fn is_held(&self) -> bool {
        self.held.is_some()
    }

    /// The pointer moved by this share of the width of the picture.
    pub fn drag(&mut self, share: f32) {
        if let Some(held) = &mut self.held {
            *held += share * 2.0 / DRAG;
            // It goes on where it turns around, and gives way more and more at the end.
            *held = held.clamp(-FARTHEST - 0.3, FARTHEST + 0.3);
            self.goal = held.clamp(-FARTHEST, FARTHEST);
        }
    }

    pub fn release(&mut self) {
        if self.held.take().is_some() {
            (self.patience, self.lag) = (0.4, 0.9);
        }
    }

    pub fn nudge(&mut self, right: bool) {
        let by = if right { NUDGE } else { -NUDGE };
        self.goal = (self.goal + by).clamp(-FARTHEST, FARTHEST);
        (self.patience, self.lag) = (PATIENCE, 0.12);
    }

    /// `ready` once the pair is on the GPU. Returns whether anything still changes, and
    /// whether it only sways.
    pub fn update(&mut self, seconds: f64, ready: bool, moves: bool) -> (bool, bool) {
        let ready = ready && self.subject.is_some();
        let toward = |value: &mut f32, goal: bool, time: f64| {
            let (goal, step) = (goal as u32 as f32, (seconds / time) as f32);
            *value += (goal - *value).clamp(-step, step);
            *value != goal
        };
        let mut busy = toward(&mut self.shown, ready, 0.2);
        busy |= toward(&mut self.on, ready && self.mode.is_some(), APPEARING);
        let deep = self.mode == Some(Mode::Deep);
        busy |= toward(&mut self.deep, deep && self.on == 1.0, DEEPENING);
        let right = match self.mode {
            // The eye that is nearer, for when it is left again.
            Some(Mode::Deep) => self.right > 0.5,
            mode => mode == Some(Mode::Right),
        };
        busy |= toward(&mut self.right, right, APPEARING);
        if self.on == 0.0 && self.deep == 0.0 {
            return (busy, false);
        }
        let mut swaying = false;
        if !deep {
            (self.goal, self.lag) = (self.right.round() * 2.0 - 1.0, 0.06);
        } else if self.held.is_none() {
            self.patience = (self.patience - seconds).max(0.0);
            if self.patience == 0.0 && moves {
                self.clock += seconds;
                self.goal = SWAY * (self.clock / SWAYING * std::f64::consts::TAU).sin() as f32;
                // From where it was let go it comes slowly, and then keeps up.
                self.lag = (self.lag - seconds * 0.2).max(0.15);
                swaying = true;
            } else {
                busy |= self.patience > 0.0;
            }
        }
        self.tilt += (self.goal - self.tilt) * (1.0 - (-seconds / self.lag).exp()) as f32;
        if !swaying {
            if (self.goal - self.tilt).abs() < 0.002 {
                self.tilt = self.goal;
            }
            busy |= self.tilt != self.goal;
        }
        (busy, swaying)
    }

    /// Nothing of the photo itself can be seen.
    pub fn covers(&self) -> bool {
        self.on == 1.0
    }

    pub fn tilt(&self) -> f32 {
        self.tilt
    }

    /// For tests and pictures of it.
    pub fn look_from(&mut self, tilt: f32) {
        self.choose(Mode::Deep);
        self.hold();
        (self.tilt, self.goal, self.held) = (tilt, tilt, Some(tilt));
    }

    /// What to draw above a photo, given how that would be drawn in full. `true` for 3D.
    pub fn quads(&self, pair: &Pair, photo: &PhotoQuad) -> Vec<(bool, PhotoQuad)> {
        let mut out = Vec::new();
        if self.on == 0.0 {
            return out;
        }
        let sideways = pair.orientation >= 5;
        let upright = |[along, other]: [f32; 2]| {
            if sideways {
                [other, along]
            } else {
                [along, other]
            }
        };
        // The middle of the pair, if the photo has another shape.
        let [w, h] = upright(photo.size);
        let shape = (w / h) / (pair.width as f32 / pair.height as f32);
        let full = [shape.min(1.0), (1.0 / shape).min(1.0)];
        // In 3D, only what both eyes see.
        let deep = crate::appear::ease(self.deep);
        let subject = pair.subject;
        let both = full[0].min(1.0 - subject.abs() - 0.004);
        let across = full[0] + (both - full[0]) * deep;
        let size = upright([w * across / full[0], h]);
        let quad = |shift: f32, layer: u32, alpha: f32, bounds: [f32; 4]| {
            let (x, y) = (0.5 + shift, 0.5);
            PhotoQuad {
                size,
                uv: [
                    x - across / 2.0,
                    y - full[1] / 2.0,
                    x + across / 2.0,
                    y + full[1] / 2.0,
                ],
                layer,
                alpha: alpha * photo.alpha,
                turn: photo.turn & !255 | pair.orientation,
                bounds,
                ..*photo
            }
        };
        let whole = [0.0, 0.0, 1.0, 1.0];
        if deep < 1.0 {
            // Each moves so that it ends where the same is in 3D.
            let shift = deep * subject / 2.0;
            out.push((false, quad(shift, 0, self.on, whole)));
            if self.right > 0.0 {
                out.push((false, quad(-shift, 1, self.on * self.right, whole)));
            }
        }
        if deep > 0.0 {
            let place = (self.tilt + 1.0) / 2.0;
            out.push((
                true,
                quad(0.0, 0, self.on * deep, [place, subject, 0.0, 0.0]),
            ));
        }
        out
    }

    /// The control, in the middle of the bottom of `area`, and above `below`: what is there
    /// already. Returns what was chosen.
    pub fn draw(&mut self, ui: &mut Widgets, area: Rect, below: &[Rect]) -> Option<Mode> {
        self.rect = None;
        if self.shown == 0.0 {
            return None;
        }
        let s = ui.scale;
        let (padding, target) = (PADDING * s, TARGET * s);
        let width = (WIDTH * s).min((area.w - 2.0 * padding) / 3.0);
        let size = [3.0 * width + 2.0 * padding, target + 2.0 * padding];
        let mut rect = Rect::new(
            area.x + (area.w - size[0]) / 2.0,
            area.y + area.h - size[1],
            size[0],
            size[1],
        );
        // Each one moves it up at most once.
        for _ in below {
            let gap = rect.inset(-4.0 * s);
            if let Some(other) = below.iter().find(|other| other.overlaps(&gap)) {
                rect.y = other.y - 4.5 * s - rect.h;
            }
        }
        if width < target || rect.y < area.y {
            return None;
        }
        ui.shapes.effect(Effect {
            origin: rect.center(),
            scale: 1.0,
            opacity: self.shown,
            turn: 0.0,
        });
        ui.surface(rect, 16.0);
        let mut chosen = None;
        for (i, (mode, label)) in Mode::ALL.into_iter().enumerate() {
            let x = rect.x + padding + i as f32 * width;
            let button = Rect::new(x, rect.y + padding, width, target);
            let (clicked, reaction) = ui.target(EYES + i as u64, button);
            let (shape, highlight) = ui.alive(button.inset(2.0 * s), reaction);
            let on = self.mode.unwrap_or(Mode::Left) == mode;
            let (fill, ink) = if on {
                (ui.theme.accent, ui.theme.surface)
            } else {
                (alpha(ui.theme.ink, 0.06 + highlight), ui.theme.ink)
            };
            ui.shapes.rounded(shape, 11.0 * s, fill);
            let size = 15.0 * s;
            let wide = ui.text.width(label, size);
            let [x, y] = shape.center();
            ui.text.draw(ui.shapes, label, x - wide / 2.0, y, size, ink);
            if clicked {
                chosen = Some(mode);
            }
        }
        ui.shapes.effect(Effect::NONE);
        self.rect = Some(rect);
        chosen
    }
}

/// Matches `Pair` in stereo.wgsl.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct PairUniform {
    range: [f32; 2],
    room: [f32; 2],
    gain: [f32; 4],
    skew: [f32; 4],
}

/// Both pictures and their distances, on the GPU.
pub struct Pair {
    pub width: u32,
    pub height: u32,
    orientation: u32,
    /// How much further to the left the right eye sees what the picture is about.
    subject: f32,
    eyes: wgpu::Texture,
    images: Option<(u32, wgpu::BindGroup)>,
    depths: wgpu::BindGroup,
    last_used: f64,
}

impl Pair {
    fn bytes(&self) -> u64 {
        // With smaller versions, for two eyes, and with little for the distances.
        self.width as u64 * self.height as u64 * 2 * 16 / 3
    }
}

enum State {
    Asked,
    /// There is nothing for the other eye.
    Unusable,
    /// Copied so many rows of both pictures, one after the other.
    Arriving(Box<Stereo>, wgpu::Texture, u32),
    Ready(Pair),
}

/// Pairs that stay on the GPU although they are not on the screen, so that going back to one
/// is immediate.
const KEPT: usize = 4;
/// Seconds without being drawn until a pair can be given up.
const UNUSED: f64 = 1.0;

/// Pictures for 3D on the GPU, by their file. Used by all windows.
#[derive(Default)]
pub struct Pairs {
    known: HashMap<PhotoId, State>,
}

impl Pairs {
    /// Whether to ask the engine for it, which happens once.
    pub fn wants(&mut self, file: PhotoId) -> bool {
        let new = !self.known.contains_key(&file);
        if new {
            self.known.insert(file, State::Asked);
        }
        new
    }

    /// Whether nobody has asked for it yet.
    pub fn is_new(&self, file: PhotoId) -> bool {
        !self.known.contains_key(&file)
    }

    pub fn add(&mut self, gpu: &Gpu, file: PhotoId, stereo: Option<Box<Stereo>>) {
        let state = match stereo {
            None => State::Unusable,
            Some(stereo) => {
                let [left, _] = &stereo.eyes;
                let texture = original_texture(gpu, left.width, left.height, 2);
                State::Arriving(stereo, texture, 0)
            }
        };
        self.known.insert(file, state);
    }

    /// Files may be back that could not be read.
    pub fn forget_failures(&mut self) {
        self.known
            .retain(|_, state| !matches!(state, State::Unusable));
    }

    pub fn is_ready(&self, file: PhotoId) -> bool {
        matches!(self.known.get(&file), Some(State::Ready(_)))
    }

    pub fn bytes(&self) -> u64 {
        let pairs = self.known.values().map(|state| match state {
            State::Ready(pair) => pair.bytes(),
            _ => 0,
        });
        pairs.sum()
    }

    /// Goes on with copying one to the GPU. Returns whether there is more to copy.
    pub fn upload(
        &mut self,
        gpu: &Gpu,
        renderer: &Renderer,
        shrinker: &Shrinker,
        now: f64,
    ) -> bool {
        let arriving = |state: &State| matches!(state, State::Arriving(..));
        let next = self.known.iter().find(|(_, state)| arriving(state));
        let Some(file) = next.map(|(file, _)| *file) else {
            return false;
        };
        if let Some(State::Arriving(stereo, texture, rows)) = self.known.get_mut(&file) {
            let (width, height) = (texture.width(), texture.height());
            let row = width as usize * 4;
            let mut budget = (ORIGINAL_BUDGET / row).max(1) as u32;
            while budget > 0 && *rows < 2 * height {
                let (eye, y) = (*rows / height, *rows % height);
                let count = budget.min(height - y);
                let pixels = &stereo.eyes[eye as usize].pixels[y as usize * row..];
                write(gpu, texture, [0, y, eye], [width, count], pixels, row);
                *rows += count;
                budget -= count;
            }
            if *rows < 2 * height {
                return true;
            }
            shrinker.run(gpu, texture);
            let pair = finish(gpu, renderer, stereo, texture.clone(), now);
            self.known.insert(file, State::Ready(pair));
            self.tidy(file, now);
        }
        self.known.values().any(arriving)
    }

    fn tidy(&mut self, new: PhotoId, now: f64) {
        let mut unused: Vec<(f64, PhotoId)> = Vec::new();
        let mut count = 0;
        for (file, state) in &self.known {
            if let State::Ready(pair) = state {
                count += 1;
                if *file != new && now - pair.last_used > UNUSED {
                    unused.push((pair.last_used, *file));
                }
            }
        }
        unused.sort_by(|a, b| a.0.total_cmp(&b.0));
        let surplus = usize::saturating_sub(count, KEPT);
        for (_, file) in unused.into_iter().take(surplus) {
            self.known.remove(&file);
        }
    }

    /// Call before [`Pairs::groups`], after the quads were uploaded.
    pub fn bind(&mut self, gpu: &Gpu, renderer: &Renderer, file: PhotoId) {
        if let Some(State::Ready(pair)) = self.known.get_mut(&file) {
            let generation = renderer.generation;
            if pair
                .images
                .as_ref()
                .is_none_or(|(made, _)| *made != generation)
            {
                let group = renderer.image_group(gpu, &pair.eyes, None);
                pair.images = Some((generation, group));
            }
        }
    }

    /// Its images, and what is needed to draw it in 3D.
    pub fn groups(&self, file: PhotoId) -> Option<(&wgpu::BindGroup, &wgpu::BindGroup)> {
        match self.known.get(&file) {
            Some(State::Ready(pair)) => Some((&pair.images.as_ref()?.1, &pair.depths)),
            _ => None,
        }
    }

    pub fn get(&mut self, file: PhotoId, now: f64) -> Option<&Pair> {
        match self.known.get_mut(&file) {
            Some(State::Ready(pair)) => {
                pair.last_used = now;
                Some(pair)
            }
            _ => None,
        }
    }
}

/// Some rows of one layer.
fn write(
    gpu: &Gpu,
    texture: &wgpu::Texture,
    [x, y, z]: [u32; 3],
    [width, height]: [u32; 2],
    bytes: &[u8],
    row: usize,
) {
    gpu.queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d { x, y, z },
            aspect: wgpu::TextureAspect::All,
        },
        &bytes[..height as usize * row],
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(row as u32),
            rows_per_image: None,
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
}

fn finish(gpu: &Gpu, renderer: &Renderer, stereo: &Stereo, eyes: wgpu::Texture, now: f64) -> Pair {
    let depth = &stereo.depth;
    let depths = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("distances"),
        size: wgpu::Extent3d {
            width: depth.width,
            height: depth.height,
            depth_or_array_layers: 2,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let [low, high] = depth.range;
    // Never nothing, by which the shader divides.
    let high = high.max(low + 1e-4);
    for (eye, map) in depth.eyes.iter().enumerate() {
        let share = map.iter().map(|d| half((d - low) / (high - low)));
        let bytes: Vec<u8> = share.flat_map(u16::to_le_bytes).collect();
        let size = [depth.width, depth.height];
        write(
            gpu,
            &depths,
            [0, 0, eye as u32],
            size,
            &bytes,
            2 * depth.width as usize,
        );
    }
    let uniform = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("pair"),
        size: std::mem::size_of::<PairUniform>() as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let [r, g, b] = depth.gain;
    let [x, y, z] = depth.skew;
    let values = PairUniform {
        range: [low, high],
        room: [0.0; 2],
        gain: [r, g, b, 1.0],
        skew: [x, y, z, 0.0],
    };
    gpu.queue.write_buffer(&uniform, 0, bytes_of(&[values]));
    let view = depths.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    Pair {
        width: eyes.width(),
        height: eyes.height(),
        orientation: stereo.orientation.into(),
        subject: depth.subject,
        eyes,
        images: None,
        depths: renderer.pair_group(gpu, &uniform, &view),
        last_used: now,
    }
}

/// A number from 0 to 1 with 16 bits, as GPUs know it.
fn half(value: f32) -> u16 {
    let value = value.clamp(0.0, 1.0);
    if value < 1.0 / 16384.0 {
        // Too small for an exponent.
        return (value * 16_777_216.0) as u16;
    }
    let bits = value.to_bits();
    // The exponent counts from 15 in place of 127, and 10 of 23 digits are left.
    ((bits >> 13) - ((127 - 15) << 10)) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_fit_into_16_bits() {
        let known = [
            (0.0, 0),
            (1.0, 0x3C00),
            (0.5, 0x3800),
            (0.75, 0x3A00),
            (0.25, 0x3400),
        ];
        for (value, bits) in known {
            assert_eq!(half(value), bits, "{value}");
        }
        let all: Vec<u16> = (0..=4096).map(|i| half(i as f32 / 4096.0)).collect();
        assert!(all.is_sorted());
    }

    fn run(eyes: &mut Eyes, seconds: f64, moves: bool) -> (bool, bool) {
        let mut last = (true, true);
        for _ in 0..(seconds * 60.0) as usize {
            last = eyes.update(1.0 / 60.0, true, moves);
        }
        last
    }

    #[test]
    fn it_follows_the_pointer_and_then_sways() {
        for moves in [true, false] {
            let mut eyes = Eyes::default();
            eyes.look_at(Some((0, PhotoId(1))), 0.0);
            run(&mut eyes, 1.0, moves);
            assert!(!eyes.covers() && !eyes.is_deep());
            eyes.choose(Mode::Deep);
            assert_eq!(eyes.tilt(), -1.0, "from the left eye");
            run(&mut eyes, 2.0, moves);
            assert!(eyes.covers() && eyes.is_deep());
            eyes.hold();
            let before = eyes.tilt();
            eyes.drag(0.1);
            run(&mut eyes, 0.5, moves);
            assert!((eyes.tilt() - before - 0.4).abs() < 0.02, "{}", eyes.tilt());
            eyes.drag(5.0);
            assert_eq!(run(&mut eyes, 1.0, moves), (false, false));
            assert_eq!(eyes.tilt(), FARTHEST);
            eyes.release();
            // It comes back slowly, or stays where it was put.
            let (busy, swaying) = run(&mut eyes, 0.2, moves);
            assert!(busy && !swaying && eyes.tilt() == FARTHEST);
            assert_eq!(run(&mut eyes, 6.0, moves), (false, moves));
            let there = eyes.tilt();
            run(&mut eyes, 1.0, moves);
            assert_eq!(eyes.tilt() != there, moves);
            assert!(!moves || eyes.tilt().abs() <= SWAY);
            eyes.choose(Mode::Right);
            assert_eq!(run(&mut eyes, 2.0, moves), (false, false));
            assert_eq!(eyes.tilt(), 1.0);
        }
    }
}
