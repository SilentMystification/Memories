//! The photos of a window on a map of the world: coasts, borders and names of cities, all from
//! a table in the program. Nothing is asked from anybody, so no place leaves the computer.

use crate::appear::Fade;
use crate::counted::counted;
use crate::frame::{fades, Fades, OPENING};
use crate::icons::Icon;
use crate::photos::Place;
use crate::renderer::{bytes_of, MapDraw, Plain, Renderer};
use crate::shape::Effect;
use crate::theme::{alpha, mix, Theme};
use crate::widgets::{Id, Widgets, TARGET};
use crate::{Point, Rect};
use memories_engine::world::{Level, Map, CREDIT, SIDE};
use memories_engine::{Criterion, MapPart, PhotoId, Pin, Pins, Scene};
use memories_gpu::{wgpu, Gpu};
use std::ops::Range;
use std::sync::Arc;

mod story;
use story::{Story, PACE};

const CLOSE: Id = crate::widgets::Id(4400);
const ALL: Id = crate::widgets::Id(4401);
const CLOSER: Id = crate::widgets::Id(4402);
const AWAY: Id = crate::widgets::Id(4403);
const SHOW: Id = crate::widgets::Id(4404);
const SLIDES: Id = crate::widgets::Id(4405);
const APPROACH: Id = crate::widgets::Id(4406);

const ARRIVING: f64 = 0.25;
/// Logical pixels. Photos that would be closer to each other are one pin.
const NEAR: f32 = 92.0;
const SMALLEST: f32 = 50.0;
const LARGEST: f32 = 84.0;
const MARGIN: f32 = 12.0;
const GAP: f32 = 8.0;
const CARD: f32 = 420.0;
/// The width of the world in logical pixels, at the closest: 10 m for each.
const CLOSEST: f64 = 4e6;
/// Not closer than this when the map opens by itself, or one could not tell where it is.
const REGION: f64 = 6e4;
/// From here on, the fine table is used.
const FINE: f64 = 5e3;
/// The dates of more photos would take too long for a frame.
const MOST_DATED: usize = 20_000;
const MOST_NAMES: usize = 60;
/// Points of lines that are drawn or left out together.
const PIECE: usize = 512;

const NO_LINE: u32 = 1 << 31;
const BORDER: u32 = 1 << 30;

#[repr(C)]
#[derive(Clone, Copy)]
struct Uniforms {
    whole: [i32; 2],
    rest: [f32; 2],
    zoom: f32,
    width: f32,
    unused: [f32; 2],
    land: [f32; 4],
    coast: [f32; 4],
    border: [f32; 4],
}

// SAFETY: a `repr(C)` struct of 32-bit numbers only, without padding.
unsafe impl Plain for Uniforms {}
// SAFETY: the same for these arrays.
unsafe impl Plain for [u32; 2] {}
unsafe impl Plain for u32 {}

/// Left, top, right, bottom, in units of the table.
type Bounds = [u32; 4];

/// One level of the table on the GPU.
struct Land {
    points: wgpu::Buffer,
    corners: wgpu::Buffer,
    areas: Vec<(Range<u32>, Bounds)>,
    lines: Vec<(Range<u32>, Bounds)>,
    group: wgpu::BindGroup,
}

/// The map on the GPU, for all windows.
pub struct World {
    pub map: Arc<Map>,
    uniforms: wgpu::Buffer,
    levels: [Land; 2],
}

/// Whether a line is only the edge of the table: the date line, the end in the south, or from
/// one side to the other for land on both sides of the date line.
fn is_edge(a: [u32; 2], b: [u32; 2]) -> bool {
    let along = |axis: usize, at: u32| a[axis] == at && b[axis] == at;
    along(0, 0) || along(0, SIDE) || along(1, SIDE) || a[0].abs_diff(b[0]) > SIDE / 2
}

/// The points with what the shader has to know about the line after each of them.
fn packed(level: &Level) -> Vec<[u32; 2]> {
    let mut out = level.points.clone();
    for line in &level.lines {
        let kind = if line.border { BORDER } else { 0 };
        for i in line.points.clone() {
            let i = i as usize;
            let last = i + 1 >= line.points.end as usize;
            let none = last || is_edge(level.points[i], level.points[i + 1]);
            out[i][0] |= if none { NO_LINE } else { kind };
        }
    }
    out
}

fn pieces(level: &Level) -> Vec<(Range<u32>, Bounds)> {
    let points = &level.points;
    let starts = (0..points.len().saturating_sub(1)).step_by(PIECE);
    starts
        .map(|from| {
            let end = (from + PIECE).min(points.len() - 1);
            let first = [points[from][0], points[from][1]];
            let bounds = points[from..=end].iter().fold(
                [first[0], first[1], first[0], first[1]],
                |[l, t, r, b], [x, y]| [l.min(*x), t.min(*y), r.max(*x), b.max(*y)],
            );
            (from as u32..end as u32, bounds)
        })
        .collect()
}

/// Those that can be seen, as few ranges as possible.
fn visible(all: &[(Range<u32>, Bounds)], part: MapPart) -> Vec<Range<u32>> {
    let [left, top, right, bottom] = part.map(|v| v * SIDE as f64);
    let mut out: Vec<Range<u32>> = Vec::new();
    for (range, bounds) in all {
        let [l, t, r, b] = bounds.map(f64::from);
        if l > right || r < left || t > bottom || b < top {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.end == range.start => last.end = range.end,
            _ => out.push(range.clone()),
        }
    }
    out
}

impl World {
    pub fn new(gpu: &Gpu, renderer: &Renderer, map: Arc<Map>) -> Self {
        let buffer = |label, bytes: &[u8], usage| {
            let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                // One that is empty cannot be used at all.
                size: (bytes.len() as u64).max(16),
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            gpu.queue.write_buffer(&buffer, 0, bytes);
            buffer
        };
        let uniforms = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("map view"),
            size: size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let levels = [0, 1].map(|n| {
            let level = &map.levels[n];
            let points = bytes_of(&packed(level)).to_vec();
            let points = buffer("map points", &points, wgpu::BufferUsages::STORAGE);
            let corners = bytes_of(&level.corners);
            let corners = buffer("map corners", corners, wgpu::BufferUsages::INDEX);
            let areas = level.areas.iter();
            Land {
                group: renderer.map_group(gpu, &uniforms, &points),
                points,
                corners,
                areas: areas.map(|a| (a.corners.clone(), a.bounds)).collect(),
                lines: pieces(level),
            }
        });
        Self {
            map,
            uniforms,
            levels,
        }
    }

    /// Bytes on the GPU.
    pub fn size(&self) -> u64 {
        let all = self.levels.iter();
        all.map(|land| land.points.size() + land.corners.size())
            .sum()
    }
}

/// What the user does on the map that concerns more than the map.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Close,
    /// Photos with the name of their place.
    Show(Vec<PhotoId>, String),
    Slides(Vec<PhotoId>),
    /// One photo in the large view.
    Open(PhotoId),
}

struct Chosen {
    photos: Vec<PhotoId>,
    /// Of the places in the pins.
    ranges: Vec<Range<usize>>,
    at: [f64; 2],
    title: String,
    note: String,
}

struct Shown {
    pin: Pin,
    photo: PhotoId,
    rect: Rect,
}

pub struct Atlas {
    fade: Fade,
    arrived: f64,
    /// What is in the middle of the window, from 0 to 1.
    center: [f64; 2],
    /// Width of the world in pixels.
    zoom: f64,
    /// Where the view flies to.
    goal: Option<([f64; 2], f64)>,
    /// Pixels per second after a flick.
    speed: [f64; 2],
    size: [f32; 2],
    scale: f32,
    pins: Option<Arc<Pins>>,
    /// The scene that the pins were asked for.
    asked: Option<Arc<Scene>>,
    /// To show first, instead of everything.
    first: Option<PhotoId>,
    fitted: bool,
    shown: Vec<Shown>,
    /// The pictures of the pins.
    pub places: Vec<Place>,
    chosen: Option<Chosen>,
    /// A trip is shown instead of all photos.
    story: Option<Story>,
    /// The photos of the story with their opacity.
    pub slides: Vec<(Place, f32)>,
}

fades!(Atlas);

impl Atlas {
    pub fn new(first: Option<PhotoId>, size: [f32; 2], scale: f32) -> Self {
        let mut out = Self {
            fade: Fade::new(OPENING),
            arrived: 0.0,
            center: [0.5, 0.42],
            zoom: 0.0,
            goal: None,
            speed: [0.0; 2],
            size,
            scale,
            pins: None,
            asked: None,
            first,
            fitted: false,
            shown: Vec::new(),
            places: Vec::new(),
            chosen: None,
            story: None,
            slides: Vec::new(),
        };
        out.zoom = out.farthest();
        out
    }

    /// Of the map and its photos, once it covers everything.
    pub fn arrived(&self) -> f32 {
        crate::appear::ease(self.arrived as f32)
    }

    /// The width of the window in worlds, for tests. And for them, all pins with their numbers.
    pub fn width(&self) -> f64 {
        self.size[0] as f64 / self.zoom
    }

    pub fn pins(&self) -> Vec<(Rect, usize)> {
        let shown = self.shown.iter();
        shown.map(|shown| (shown.rect, shown.pin.count)).collect()
    }

    pub fn chosen(&self) -> Option<&[PhotoId]> {
        self.chosen.as_ref().map(|chosen| &chosen.photos[..])
    }

    /// Whether to ask the engine where the photos of this scene are.
    pub fn wants(&mut self, scene: &Arc<Scene>) -> bool {
        let same = |asked: &Arc<Scene>| Arc::ptr_eq(asked, scene);
        if self.asked.as_ref().is_some_and(same) {
            return false;
        }
        self.asked = Some(scene.clone());
        self.read_story(scene);
        self.story.is_none()
    }

    pub fn located(&mut self, pins: Arc<Pins>) {
        self.pins = Some(pins);
        // Its places are in another order now.
        if let Some(chosen) = self.chosen.take() {
            self.choose_photos(&chosen);
        }
        if std::mem::replace(&mut self.fitted, true) {
            return;
        }
        let place = self.first.and_then(|photo| {
            let pins = self.pins.as_ref()?;
            pins.place(photo)
        });
        match place {
            Some(at) => {
                (self.center, self.zoom) = (at, REGION * self.scale as f64);
                self.settle();
                self.arrange();
                let photo = self.first;
                let with = |shown: &Shown| Some(shown.photo) == photo;
                let there = self
                    .shown
                    .iter()
                    .position(with)
                    .or_else(|| self.nearest(at));
                if let Some(index) = there {
                    self.choose(index);
                }
            }
            None => {
                if let Some((center, zoom)) = self.fitting(None) {
                    (self.center, self.zoom) = (center, zoom);
                    self.settle();
                }
            }
        }
    }

    fn nearest(&self, at: [f64; 2]) -> Option<usize> {
        let far = |shown: &Shown| (shown.pin.at[0] - at[0]).hypot(shown.pin.at[1] - at[1]);
        let all = 0..self.shown.len();
        all.min_by(|a, b| far(&self.shown[*a]).total_cmp(&far(&self.shown[*b])))
    }

    /// The same photos after the pins have changed, as far as they are still there.
    fn choose_photos(&mut self, before: &Chosen) {
        let Some(pins) = &self.pins else { return };
        let there: std::collections::HashSet<_> = before.photos.iter().collect();
        let mut ranges: Vec<Range<usize>> = Vec::new();
        for (i, photo) in pins.photos.iter().enumerate() {
            if there.contains(photo) {
                match ranges.last_mut() {
                    Some(last) if last.end == i => last.end += 1,
                    _ => ranges.push(i..i + 1),
                }
            }
        }
        if !ranges.is_empty() {
            let count = ranges.iter().map(Range::len).sum();
            let at = before.at;
            self.chosen = Some(self.describe(&Pin {
                at,
                count,
                guessed: 0,
                ranges,
            }));
        }
    }

    /// The view with all photos of these ranges, or of the window.
    fn fitting(&self, ranges: Option<&[Range<usize>]>) -> Option<([f64; 2], f64)> {
        let [left, top, right, bottom] = self.pins.as_ref()?.bounds(ranges)?;
        let s = self.scale as f64;
        let room = 1.2 * NEAR as f64 * s;
        // What was chosen must not be behind its card.
        let tall = self.size[1] as f64 > 420.0 * s;
        let [above, below] = match ranges {
            Some(_) if tall => [60.0 * s, 154.0 * s],
            _ => [0.0; 2],
        };
        let [w, h] = [self.size[0] as f64, self.size[1] as f64 - above - below];
        let side = |size: f64, extent: f64| (size - room).max(0.5 * room) / extent.max(1e-9);
        let zoom = side(w, right - left).min(side(h, bottom - top));
        let limit = match ranges {
            Some(_) => CLOSEST,
            None => REGION,
        };
        let zoom = zoom.min(limit * s);
        let lower = (below - above) / 2.0 / zoom;
        let center = [(left + right) / 2.0, (top + bottom) / 2.0 + lower];
        Some((center, zoom))
    }

    /// The width of the world in pixels at which all that is of interest can be seen.
    fn farthest(&self) -> f64 {
        let [w, h] = self.size.map(f64::from);
        w.max(0.75 * h).max(1.0)
    }

    /// Within the limits: the world fills the window, as far as that is possible.
    fn settle(&mut self) {
        let closest = CLOSEST * self.scale as f64;
        self.zoom = self.zoom.clamp(self.farthest(), closest);
        for i in 0..2 {
            let half = self.size[i] as f64 / 2.0 / self.zoom;
            self.center[i] = if half >= 0.5 {
                0.5
            } else {
                self.center[i].clamp(half, 1.0 - half)
            };
        }
    }

    pub fn resize(&mut self, size: [f32; 2], scale: f32) {
        self.zoom *= (scale / self.scale) as f64;
        (self.size, self.scale) = (size, scale);
        self.goal = None;
        self.settle();
    }

    fn place(&self, at: Point) -> [f64; 2] {
        let from = |i: usize| (at[i] - self.size[i] / 2.0) as f64 / self.zoom;
        [self.center[0] + from(0), self.center[1] + from(1)]
    }

    fn on_screen(&self, at: [f64; 2]) -> Point {
        let to = |i: usize| ((at[i] - self.center[i]) * self.zoom) as f32 + self.size[i] / 2.0;
        [to(0), to(1)]
    }

    pub fn hold(&mut self) {
        (self.goal, self.speed) = (None, [0.0; 2]);
    }

    pub fn pan(&mut self, dx: f32, dy: f32) {
        self.hold();
        self.center[0] -= dx as f64 / self.zoom;
        self.center[1] -= dy as f64 / self.zoom;
        self.settle();
    }

    pub fn fling(&mut self, vx: f32, vy: f32) {
        self.speed = [vx, vy].map(f64::from);
    }

    /// What is under the pointer stays there.
    fn zoomed(&self, from: ([f64; 2], f64), at: Point, factor: f64) -> ([f64; 2], f64) {
        let mut then = Self::new(None, self.size, self.scale);
        (then.center, then.zoom) = from;
        let place = then.place(at);
        then.zoom *= factor;
        then.settle();
        let now = then.place(at);
        then.center[0] += place[0] - now[0];
        then.center[1] += place[1] - now[1];
        then.settle();
        (then.center, then.zoom)
    }

    /// Follows two fingers.
    pub fn zoom_now(&mut self, at: Point, factor: f32) {
        self.hold();
        let view = (self.center, self.zoom);
        (self.center, self.zoom) = self.zoomed(view, at, factor as f64);
    }

    pub fn zoom_to(&mut self, at: Point, factor: f32) {
        let from = self.goal.unwrap_or((self.center, self.zoom));
        self.speed = [0.0; 2];
        self.goal = Some(self.zoomed(from, at, factor as f64));
    }

    fn fly(&mut self, view: Option<([f64; 2], f64)>) {
        let Some((center, zoom)) = view else { return };
        let mut then = Self::new(None, self.size, self.scale);
        (then.center, then.zoom) = (center, zoom);
        then.settle();
        self.speed = [0.0; 2];
        self.goal = Some((then.center, then.zoom));
    }

    /// Returns whether something moves.
    pub fn update(&mut self, seconds: f64, moves: bool) -> bool {
        let mut busy = self.fade.update(seconds);
        self.tell(seconds);
        if self.covers() {
            self.arrived = (self.arrived + seconds / ARRIVING).min(1.0);
            busy |= self.arrived < 1.0;
        }
        if let Some((center, zoom)) = self.goal {
            // The size changes evenly for the eye, and the place that stays under the pointer
            // does so on the way too.
            let share = if moves {
                let pace = if self.story.is_some() { PACE } else { 11.0 };
                1.0 - (-seconds * pace).exp()
            } else {
                1.0
            };
            let from = self.zoom;
            let ratio = zoom / from;
            self.zoom = from * ratio.powf(share);
            let t = if (ratio - 1.0).abs() < 1e-6 {
                share
            } else {
                (1.0 / from - 1.0 / self.zoom) / (1.0 / from - 1.0 / zoom)
            };
            for i in 0..2 {
                self.center[i] += (center[i] - self.center[i]) * t;
            }
            let far = |i: usize| ((center[i] - self.center[i]) * zoom).abs();
            if (self.zoom / zoom - 1.0).abs() < 1e-3 && far(0) < 0.5 && far(1) < 0.5 {
                (self.center, self.zoom, self.goal) = (center, zoom, None);
            }
            busy = true;
        }
        if self.speed != [0.0; 2] {
            for i in 0..2 {
                self.center[i] -= self.speed[i] * seconds / self.zoom;
                self.speed[i] *= (-4.0 * seconds).exp();
            }
            self.settle();
            if self.speed[0].hypot(self.speed[1]) < 10.0 || !moves {
                self.speed = [0.0; 2];
            }
            busy = true;
        }
        busy
    }

    /// The part that is in the window.
    fn part(&self) -> MapPart {
        let [left, top] = self.place([0.0; 2]);
        let [right, bottom] = self.place(self.size);
        [left, top, right, bottom]
    }

    /// Finds the pins of this view.
    pub fn arrange(&mut self) {
        self.shown.clear();
        self.places.clear();
        if self.story.is_some() {
            if let Some(scene) = self.asked.clone() {
                self.arrange_story(&scene);
            }
            return;
        }
        let Some((pins, scene)) = self.pins.clone().zip(self.asked.clone()) else {
            return;
        };
        let s = self.scale;
        let photos = &scene.snapshot.photos;
        let near = (NEAR * s) as f64 / self.zoom;
        for pin in pins.find(self.part(), near) {
            let Some(photo) = pins.face(&pin) else {
                continue;
            };
            let many = (pin.count as f32).log10().min(4.0) / 4.0;
            let side = (SMALLEST + (LARGEST - SMALLEST) * many) * s;
            let [x, y] = self.on_screen(pin.at);
            let row = photos.position(photo);
            let pixels = row.map_or((1, 1), |row| (photos.width[row], photos.height[row]));
            let (w, h) = (pixels.0.max(1) as f32, pixels.1.max(1) as f32);
            let fit = side / w.max(h);
            // Very long ones could not be tapped.
            let (w, h) = ((w * fit).max(24.0 * s), (h * fit).max(24.0 * s));
            let rect = Rect::new(x - w / 2.0, y - h / 2.0, w, h);
            self.places.push(Place {
                photo,
                pixels,
                rect,
                part: None,
            });
            self.shown.push(Shown { pin, photo, rect });
        }
    }

    fn pin_at(&self, at: Point) -> Option<usize> {
        let far = |shown: &Shown| {
            let [x, y] = shown.rect.center();
            (x - at[0]).hypot(y - at[1])
        };
        // As large as everything that can be tapped.
        let half = |shown: &Shown| shown.rect.w.max(shown.rect.h).max(TARGET * self.scale) / 2.0;
        let all = (0..self.shown.len()).filter(|i| far(&self.shown[*i]) <= half(&self.shown[*i]));
        all.min_by(|a, b| far(&self.shown[*a]).total_cmp(&far(&self.shown[*b])))
    }

    fn describe(&self, pin: &Pin) -> Chosen {
        let pins = self.pins.clone().unwrap_or_default();
        let photos = pins.photos_of(pin);
        let count = photos.len();
        let title = counted(count, "photo");
        let mut note = self.dates(&photos);
        if let Some(scene) = &self.asked {
            let guesses = &scene.snapshot.photos.guessed;
            let guessed = photos.iter().filter(|photo| guesses.contains_key(photo));
            let guessed = guessed.count();
            if guessed > 0 {
                let of = if guessed == count {
                    "Only".into()
                } else {
                    guessed.to_string()
                };
                let dot = if note.is_empty() { "" } else { "  ·  " };
                note += &format!("{dot}{of} guessed");
            }
        }
        Chosen {
            note,
            photos,
            ranges: pin.ranges.clone(),
            at: pin.at,
            title,
        }
    }

    fn dates(&self, photos: &[PhotoId]) -> String {
        let Some(scene) = self.asked.as_ref().filter(|_| photos.len() <= MOST_DATED) else {
            return String::new();
        };
        let columns = &scene.snapshot.photos;
        let rows = photos.iter().filter_map(|photo| columns.position(*photo));
        let taken = rows.map(|row| columns.taken[row]);
        let days = taken.filter_map(|time| {
            let day = time.div_euclid(86_400);
            Some((day, Criterion::Day.date_label(day)?))
        });
        let days: Vec<(i64, String)> = days.collect();
        let first = days.iter().min();
        let last = days.iter().max();
        match first.zip(last) {
            Some((first, last)) if first.0 == last.0 => first.1.clone(),
            Some((first, last)) => format!("{} to {}", first.1, last.1),
            None => String::new(),
        }
    }

    fn choose(&mut self, index: usize) {
        let pin = self.shown[index].pin.clone();
        self.chosen = Some(self.describe(&pin));
    }

    fn is_chosen(&self, pin: &Pin) -> bool {
        let first = |ranges: &[Range<usize>]| ranges.first().map(|range| range.start);
        let Some(photo) = self.chosen.as_ref().and_then(|c| first(&c.ranges)) else {
            return false;
        };
        pin.ranges.iter().any(|range| range.contains(&photo))
    }

    /// Whether there is anything to see closer.
    fn can_approach(&self) -> bool {
        self.chosen.as_ref().is_some_and(|chosen| {
            let fitting = self.fitting(Some(&chosen.ranges));
            let zoom = self.goal.map_or(self.zoom, |(_, zoom)| zoom);
            fitting.is_some_and(|(_, to)| to > 1.3 * zoom)
                && zoom < 0.7 * CLOSEST * self.scale as f64
        })
    }

    fn approach(&mut self) {
        let ranges = self.chosen.as_ref().map(|chosen| chosen.ranges.clone());
        self.fly(ranges.and_then(|ranges| self.fitting(Some(&ranges))));
    }

    pub fn tap(&mut self, at: Point) {
        if self.story.is_some() {
            if let Some(stop) = self.stop_at(at) {
                self.go_to(stop, 0);
            }
            return;
        }
        match self.pin_at(at) {
            Some(index) => self.choose(index),
            None => self.chosen = None,
        }
    }

    /// Closer to a pin, or to where nothing is.
    pub fn double_tap(&mut self, at: Point) {
        if self.story.is_some() {
            return self.zoom_to(at, 3.0);
        }
        match self.pin_at(at) {
            Some(index) => {
                self.choose(index);
                if self.can_approach() {
                    self.approach();
                }
            }
            None => self.zoom_to(at, 3.0),
        }
    }

    /// Another pin, from left to right.
    pub fn turn(&mut self, forward: bool) {
        if self.story.is_some() {
            return self.step(forward);
        }
        let mut order: Vec<usize> = (0..self.shown.len()).collect();
        let x = |i: &usize| self.shown[*i].pin.at[0];
        order.sort_by(|a, b| x(a).total_cmp(&x(b)));
        let now = order
            .iter()
            .position(|i| self.is_chosen(&self.shown[*i].pin));
        let next = match (now, forward) {
            (None, true) => Some(0),
            (None, false) => order.len().checked_sub(1),
            (Some(now), true) => Some((now + 1) % order.len()),
            (Some(now), false) => Some((now + order.len() - 1) % order.len()),
        };
        if let Some(index) = next.and_then(|next| order.get(next)) {
            self.choose(*index);
        }
    }

    pub fn zoom_by_key(&mut self, factor: f32) {
        // Towards what is chosen.
        let at = self.chosen.as_ref().map(|chosen| self.on_screen(chosen.at));
        let window = Rect::new(0.0, 0.0, self.size[0], self.size[1]);
        let at = at.filter(|at| window.contains(*at));
        self.zoom_to(at.unwrap_or(window.center()), factor);
    }

    pub fn glide(&mut self, dx: f32, dy: f32) {
        let (center, zoom) = self.goal.unwrap_or((self.center, self.zoom));
        let to = [center[0] + dx as f64 / zoom, center[1] + dy as f64 / zoom];
        self.fly(Some((to, zoom)));
    }

    pub fn show_all(&mut self) {
        let all = match self.story.is_some() {
            true => self.view_of(0..usize::MAX),
            false => self.fitting(None),
        };
        self.fly(all.or(Some(([0.5, 0.42], 0.0))));
    }

    /// What Enter does.
    pub fn enter(&self) -> Option<Act> {
        if let Some((_, photo)) = self.told() {
            return Some(Act::Open(photo));
        }
        let chosen = self.chosen.as_ref()?;
        Some(Act::Show(chosen.photos.clone(), chosen.title.clone()))
    }

    /// Lets go of what is chosen, or closes the map.
    pub fn escape(&mut self) -> Option<Act> {
        match self.chosen.take() {
            Some(_) => None,
            None => Some(Act::Close),
        }
    }

    /// What the GPU draws of the world.
    pub fn draw_world<'a>(&self, gpu: &Gpu, world: &'a World, theme: &Theme) -> MapDraw<'a> {
        let fine = self.zoom >= FINE * self.scale as f64;
        let land = &world.levels[fine as usize];
        let at = self.center.map(|v| v * SIDE as f64);
        let shown = self.arrived();
        let light = |color: [f32; 4], opacity: f32| alpha(color, opacity * shown);
        let uniforms = Uniforms {
            whole: at.map(|v| v.floor() as i32),
            rest: at.map(|v| v.fract() as f32),
            zoom: (self.zoom / SIDE as f64) as f32,
            width: 1.1 * self.scale.max(1.0),
            unused: [0.0; 2],
            land: light(mix(theme.surface, theme.ink, 0.10), 1.0),
            coast: light(theme.ink, 0.30),
            border: light(theme.ink, 0.11),
        };
        gpu.queue
            .write_buffer(&world.uniforms, 0, bytes_of(&[uniforms]));
        let part = self.part();
        MapDraw {
            group: &land.group,
            corners: &land.corners,
            land: visible(&land.areas, part),
            lines: visible(&land.lines, part),
        }
    }

    /// Names of countries and cities, which are below the photos.
    pub fn draw_names(&self, ui: &mut Widgets, world: &World) {
        let s = self.scale;
        let shown = self.arrived();
        let window = Rect::new(0.0, 0.0, self.size[0], self.size[1]);
        // Names keep clear of each other and of the photos.
        let mut taken: Vec<Rect> = self.shown.iter().map(|shown| shown.rect).collect();
        let pins = taken.len();
        let free = |taken: &mut Vec<Rect>, rect: Rect| {
            let clear = !taken.iter().any(|other| other.overlaps(&rect));
            let inside = window.contains([rect.x, rect.y])
                && window.contains([rect.x + rect.w, rect.y + rect.h]);
            if clear && inside {
                taken.push(rect);
            }
            clear && inside
        };
        let unit = self.zoom / SIDE as f64;
        for country in &world.map.countries {
            let wide = country.width as f64 * unit;
            // Up close, the name in the middle of a large country says nothing.
            if wide < 30.0 * s as f64 || wide > 3.0 * self.size[0] as f64 {
                continue;
            }
            let [x, y] = self.on_screen(country.at.map(|v| v as f64 / SIDE as f64));
            if !window.contains([x, y]) {
                continue;
            }
            let size = 13.0 * s;
            let width = ui.text.width(&country.name, size);
            if width as f64 > 1.3 * wide {
                continue;
            }
            let rect = Rect::new(x - width / 2.0, y - 9.0 * s, width, 18.0 * s);
            if free(&mut taken, rect.inset(-3.0 * s)) {
                ui.label(&country.name, rect.x, y, width + s, 13.0, 0.5 * shown);
            }
        }
        // More of them the closer the view is.
        let people = 4e10 / (self.zoom / s as f64).powf(1.12);
        for city in &world.map.cities {
            let enough = f64::from(city.people) * if city.capital { 4.0 } else { 1.0 };
            if enough < people {
                if city.people == 0 || f64::from(city.people) * 4.0 < people {
                    break;
                }
                continue;
            }
            if taken.len() >= pins + MOST_NAMES {
                break;
            }
            let [x, y] = self.on_screen(city.at.map(|v| v as f64 / SIDE as f64));
            if !window.contains([x, y]) {
                continue;
            }
            let width = ui.text.width(&city.name, 12.0 * s);
            let rect = Rect::new(x - 4.0 * s, y - 8.0 * s, width + 12.0 * s, 16.0 * s);
            if free(&mut taken, rect.inset(-3.0 * s)) {
                let ink = alpha(ui.theme.ink, 0.75 * shown);
                let r = if city.capital { 2.8 } else { 2.0 };
                ui.shapes.circle([x, y], r * s, ink, 0.0, ink);
                ui.label(&city.name, x + 7.0 * s, y, width + s, 12.0, 0.75 * shown);
            }
        }
        self.draw_way(ui);
    }

    /// Frames and numbers of the pins, and everything else that is above the photos.
    pub fn draw(&mut self, ui: &mut Widgets, world: Option<&World>, inside: Rect) -> Option<Act> {
        let s = ui.scale;
        let shown = self.arrived();
        ui.shapes.effect(Effect {
            origin: inside.center(),
            scale: 1.0,
            opacity: shown,
            turn: 0.0,
        });
        let theme = ui.theme;
        for pin in &self.shown {
            let chosen = self.is_chosen(&pin.pin);
            let (color, width) = if chosen {
                (theme.accent, 3.0 * s)
            } else {
                (alpha(theme.ink, 0.7), 1.5 * s)
            };
            let around = pin.rect.inset(-width);
            ui.shapes.bordered(around, 6.0 * s, [0.0; 4], width, color);
            // Nobody knows it for sure if all of them are guessed.
            let guess = pin.pin.guessed == pin.pin.count;
            if pin.pin.count > 1 || guess {
                let text = match (guess, pin.pin.count) {
                    (true, 1) => "?".to_owned(),
                    (true, count) => format!("{}?", short(count)),
                    (false, count) => short(count),
                };
                let wide = ui.text.width(&text, 12.0 * s) + 12.0 * s;
                let (x, y) = (around.x + around.w, around.y);
                let badge = Rect::new(x - 0.6 * wide, y - 9.0 * s, wide.max(20.0 * s), 20.0 * s);
                ui.shapes.rounded(badge, 10.0 * s, theme.accent);
                let [cx, cy] = badge.center();
                let left = cx - (wide - 12.0 * s) / 2.0;
                ui.text
                    .draw(ui.shapes, &text, left, cy, 12.0 * s, theme.surface);
            }
        }
        let mut act = None;
        let (margin, gap, target) = (MARGIN * s, GAP * s, TARGET * s);
        let right = inside.x + inside.w - margin - target;
        let top = inside.y + margin;
        if ui.called("Close the map").icon_button(
            CLOSE,
            Rect::new(right, top, target, target),
            Icon::Close,
        ) {
            act = Some(Act::Close);
        }
        let left = right - target - gap;
        if ui.called("Show all places").icon_button(
            ALL,
            Rect::new(left, top, target, target),
            Icon::ShowAll,
        ) {
            self.show_all();
        }
        self.draw_title(
            ui,
            Rect::new(inside.x + margin, top, left - 2.0 * gap - inside.x, target),
            world,
        );

        // With a finger or a mouse without a wheel.
        let card = self.chosen.is_some() || self.story.is_some();
        let below = inside.y + inside.h - margin - target;
        let wide = self.story.is_none() && inside.w > (CARD + 2.0 * (TARGET + 3.0 * MARGIN)) * s;
        if !card || wide {
            if ui.called("Zoom out").icon_button(
                AWAY,
                Rect::new(right, below, target, target),
                Icon::Minus,
            ) {
                self.zoom_by_key(1.0 / 1.8);
            }
            let above = Rect::new(right, below - target - gap, target, target);
            if ui.called("Zoom in").icon_button(CLOSER, above, Icon::Plus) {
                self.zoom_by_key(1.8);
            }
        }
        // It says little while the window shows half of the world.
        if self.width() < 0.25 && (!card || wide) {
            self.draw_scale(ui, [inside.x + margin, inside.y + inside.h - margin]);
        }
        if self.story.is_some() {
            act = self.draw_story(ui).or(act);
        } else if card {
            act = self.draw_card(ui, inside, world).or(act);
        }
        ui.shapes.effect(Effect::NONE);
        act
    }

    fn draw_title(&self, ui: &mut Widgets, area: Rect, world: Option<&World>) {
        let s = ui.scale;
        let (title, note) = match (&self.pins, world) {
            _ if self.story.is_some() => self.story_title().unwrap_or_default(),
            (Some(pins), Some(_)) if pins.photos.is_empty() => (
                "No photo here has a location".to_owned(),
                "Phones and some cameras save where a photo was taken".to_owned(),
            ),
            (Some(pins), Some(_)) => {
                let without = match pins.without {
                    0 => String::new(),
                    without => format!("{without} without a location. "),
                };
                let photos = pins.photos.len();
                let many = if photos == 1 { "photo" } else { "photos" };
                (
                    format!("{photos} {many} on the map"),
                    format!("{without}Map: {CREDIT}"),
                )
            }
            _ => ("One moment…".to_owned(), String::new()),
        };
        let title = ui.text.fitted(&title, 15.0 * s, area.w - 24.0 * s);
        let note = ui.text.fitted(&note, 12.0 * s, area.w - 24.0 * s);
        let wide = ui.text.width(&title, 15.0 * s);
        let wide = wide.max(ui.text.width(&note, 12.0 * s)) + 24.0 * s;
        ui.surface(Rect::new(area.x, area.y, wide, area.h), 14.0);
        let (x, y) = (area.x + 12.0 * s, area.y);
        if note.is_empty() {
            ui.label(&title, x, y + area.h / 2.0, wide, 15.0, 0.95);
        } else {
            ui.label(&title, x, y + 0.34 * area.h, wide, 15.0, 0.95);
            ui.label(&note, x, y + 0.72 * area.h, wide, 12.0, 0.6);
        }
    }

    /// A line with its length, from its lower left corner.
    fn draw_scale(&self, ui: &mut Widgets, [x, y]: Point) {
        let s = ui.scale;
        let per_pixel = circumference(self.center[1]) / self.zoom;
        let meters = round_meters(per_pixel, 110.0 * s as f64);
        let long = (meters / per_pixel) as f32;
        let text = match meters {
            1000.0.. => format!("{} km", meters / 1000.0),
            _ => format!("{meters} m"),
        };
        let ink = alpha(ui.theme.ink, 0.7);
        let points = [
            [x, y - 6.0 * s],
            [x, y],
            [x + long, y],
            [x + long, y - 6.0 * s],
        ];
        for pair in points.windows(2) {
            ui.shapes.line(pair[0], pair[1], 1.5 * s, ink);
        }
        ui.label(&text, x + 6.0 * s, y - 12.0 * s, 110.0 * s, 12.0, 0.7);
    }

    /// What was chosen, and what can be done with it.
    fn draw_card(&mut self, ui: &mut Widgets, inside: Rect, world: Option<&World>) -> Option<Act> {
        let chosen = self.chosen.as_ref()?;
        let s = ui.scale;
        let (margin, gap, target) = (MARGIN * s, GAP * s, TARGET * s);
        let width = (CARD * s).min(inside.w - 2.0 * margin);
        let height = 2.0 * margin + 46.0 * s + target;
        let rect = Rect::new(
            inside.x + (inside.w - width) / 2.0,
            inside.y + inside.h - margin - height,
            width,
            height,
        );
        ui.surface(rect, 16.0);
        let place = world.and_then(|world| near_city(&world.map, chosen.at));
        let title = match &place {
            Some(city) => format!("{} near {city}", chosen.title),
            None => chosen.title.clone(),
        };
        let (x, inner) = (rect.x + margin, width - 2.0 * margin);
        let text = ui.text.fitted(&title, 16.0 * s, inner);
        ui.label(&text, x, rect.y + margin + 9.0 * s, inner, 16.0, 0.95);
        let note = ui.text.fitted(&chosen.note, 13.0 * s, inner);
        ui.label(&note, x, rect.y + margin + 30.0 * s, inner, 13.0, 0.65);
        let y = rect.y + height - margin - target;
        let closer = self.can_approach();
        let buttons = if closer { 3.0 } else { 2.0 };
        let wide = (inner - (buttons - 1.0) * gap) / buttons;
        let button = |i: f32| Rect::new(x + i * (wide + gap), y, wide, target);
        let mut act = None;
        if ui.button(SHOW, button(0.0), None, "Show", true) {
            act = Some(Act::Show(chosen.photos.clone(), title));
        }
        if ui.button(SLIDES, button(1.0), None, "Slideshow", false) {
            act = Some(Act::Slides(chosen.photos.clone()));
        }
        if closer && ui.button(APPROACH, button(2.0), None, "Closer", false) {
            self.approach();
        }
        act
    }
}

/// How many meters a scale bar of at most this many pixels stands for: 1, 2 or 5 with zeros.
fn round_meters(per_pixel: f64, longest: f64) -> f64 {
    let most = (per_pixel * longest).max(1e-6);
    let ten = 10f64.powf(most.log10().floor());
    let steps = [5.0, 2.0, 1.0];
    ten * steps.into_iter().find(|n| n * ten <= most).unwrap_or(1.0)
}

/// Around the world at this height of the map, in meters.
fn circumference(y: f64) -> f64 {
    let latitude = (std::f64::consts::PI * (1.0 - 2.0 * y)).sinh().atan();
    40_075_000.0 * latitude.cos()
}

/// The name of the largest city around a place, or of the closest one.
fn near_city(map: &Map, at: [f64; 2]) -> Option<String> {
    let around = circumference(at[1]) / 1000.0;
    let far = |city: &[u32; 2]| {
        let [x, y] = city.map(|v| v as f64 / SIDE as f64);
        (x - at[0]).hypot(y - at[1]) * around
    };
    // Half a million people count for 10 km, five millions for 20.
    let mut best: Option<(f64, &str)> = None;
    for city in &map.cities {
        let distance = far(&city.at);
        let reach = 10.0 * (f64::from(city.people) / 5e4).max(1.0).log10();
        let counted = distance - reach;
        if distance < 120.0 && best.is_none_or(|(least, _)| counted < least) {
            best = Some((counted, &city.name));
        }
    }
    best.map(|(_, name)| name.to_owned())
}

/// A number with at most four signs.
fn short(count: usize) -> String {
    match count {
        0..=9_999 => count.to_string(),
        10_000..=999_999 => format!("{}k", count / 1000),
        _ => format!("{}M", count / 1_000_000),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_under_the_pointer_stays_there() {
        let mut map = Atlas::new(None, [800.0, 600.0], 1.0);
        for at in [[100.0, 100.0], [700.0, 300.0], [400.0, 599.0]] {
            map.zoom_now([400.0, 300.0], 8.0);
            let place = map.place(at);
            map.zoom_to(at, 3.0);
            for _ in 0..300 {
                map.update(1.0 / 60.0, true);
                let now = map.on_screen(place);
                let far = (now[0] - at[0]).hypot(now[1] - at[1]);
                assert!(far < 0.6, "{far}");
            }
            assert!(map.goal.is_none());
            map.zoom_now(at, 1e-9);
            assert!(
                (map.width() - 1.0).abs() < 1e-9,
                "never smaller than the window"
            );
        }
        map.zoom_now([0.0, 0.0], 1e12);
        assert!(map.zoom <= CLOSEST);
        // Not beyond the edge of the world.
        map.pan(1e9, 1e9);
        let [left, top, ..] = map.part();
        assert!(left.abs() < 1e-9 && top.abs() < 1e-9, "{left} {top}");
    }
}
