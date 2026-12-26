//! The debug overlay: what the computer and the app are doing, bottom left.
//!
//! It is shown in all windows or in none. While it is off nothing is measured,
//! neither here nor in the engine. While it is on, the engine's measurement once a
//! second is the only reason for a frame, so a view at rest stays nearly idle.

use crate::shape::Shapes;
use crate::theme::{mix, Color, Theme};
use crate::widgets::Widgets;
use crate::Rect;
use memories_engine::{GpuLoad, Memory, Stats, Transfer};
use std::time::{Duration, Instant};

/// Logical pixels.
const WIDTH: f32 = 300.0;
const PADDING: f32 = 12.0;
const ROW: f32 = 18.0;
const PIE: f32 = 27.0;
const BAR: f32 = 5.0;
const TEXT: f32 = 12.0;
/// Between groups of rows.
const GAP: f32 = 8.0;

/// Shortest time, in seconds, for which frames are counted.
const LEAST: f64 = 0.5;

/// Originals on the GPU, which only the UI knows about.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Originals {
    /// Bytes held, also of those that are being copied, and how many may be.
    pub held: u64,
    pub limit: u64,
    /// Decoded, but not completely copied yet.
    pub arriving: usize,
}

/// Frames of all windows between two measurements.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Frames {
    per_second: f64,
    /// Time that the processor worked on one.
    mean: Duration,
    worst: Duration,
}

/// Counts frames until the next measurement.
#[derive(Default)]
struct Counting {
    since: Option<f64>,
    count: u32,
    sum: Duration,
    worst: Duration,
}

#[derive(Default)]
pub struct Overlay {
    on: bool,
    stats: Option<Box<Stats>>,
    /// Measurements since it was turned on. Rates need two.
    samples: u32,
    counting: Counting,
    frames: Option<Frames>,
}

impl Overlay {
    pub fn is_on(&self) -> bool {
        self.on
    }

    pub fn set(&mut self, on: bool) {
        // Old numbers would look like new ones.
        *self = Self {
            on,
            ..Self::default()
        };
    }

    pub fn samples(&self) -> u32 {
        self.samples
    }

    /// Takes a measurement of the engine. `now` is as for frames.
    pub fn take(&mut self, stats: Box<Stats>, now: f64) {
        // It may have been on its way when the overlay was turned off.
        if !self.on {
            return;
        }
        self.stats = Some(stats);
        self.samples = self.samples.saturating_add(1);
        let since = *self.counting.since.get_or_insert(now);
        let counting = &self.counting;
        if now - since >= LEAST {
            self.frames = Some(Frames {
                per_second: counting.count as f64 / (now - since),
                mean: counting.sum / counting.count.max(1),
                worst: counting.worst,
            });
            self.counting = Counting {
                since: Some(now),
                ..Counting::default()
            };
        }
    }

    /// When a frame begins. `None` while the overlay is off.
    pub fn frame_started(&self) -> Option<Instant> {
        self.on.then(Instant::now)
    }

    pub fn frame_ended(&mut self, started: Option<Instant>) {
        // Turned on or off during the frame.
        let Some(started) = started.filter(|_| self.on) else {
            return;
        };
        let took = started.elapsed();
        self.counting.count += 1;
        self.counting.sum += took;
        self.counting.worst = self.counting.worst.max(took);
    }

    /// Draws it into the lower left corner of `area`, smaller if there is too
    /// little room. Returns where. It lets the pointer through to the canvas.
    pub fn draw(&self, ui: &mut Widgets, area: Rect, originals: Originals) -> Rect {
        let sections = self.sections(originals);
        let height = 2.0 * PADDING + sections.iter().map(Section::height).sum::<f32>();
        let window_scale = ui.scale;
        let fits = (area.w / WIDTH).min(area.h / height).max(0.0);
        ui.scale = fits.min(window_scale);
        let s = ui.scale;
        let (w, h) = (WIDTH * s, height * s);
        let rect = Rect::new(area.x, area.y + area.h - h, w, h);
        ui.inert = true;
        ui.surface(rect, 12.0);
        ui.inert = false;
        let left = rect.x + PADDING * s;
        let width = rect.w - 2.0 * PADDING * s;
        let mut y = rect.y + PADDING * s;
        for section in &sections {
            section.draw(ui, Rect::new(left, y, width, section.height() * s));
            y += section.height() * s;
        }
        ui.scale = window_scale;
        rect
    }

    fn sections(&self, originals: Originals) -> Vec<Section> {
        let Some(stats) = &self.stats else {
            return vec![Section::row("Measuring", String::new())];
        };
        // A rate that cannot be known yet, or one that the system does not tell.
        let missing = if self.samples < 2 { "…" } else { UNKNOWN };
        let mut out = vec![match stats.memory {
            Some(memory) => Section::Memory(memory),
            None => Section::row("Memory", UNKNOWN.into()),
        }];
        out.push(Section::Gap);
        let threads = stats.threads.map_or(UNKNOWN.into(), |n| n.to_string());
        out.push(Section::row("Threads", threads));
        let jobs = format!(
            "{} running, {} waiting",
            stats.jobs_running, stats.jobs_waiting
        );
        out.push(Section::row("Jobs", jobs));
        out.push(Section::Gap);
        if stats.gpus.is_empty() {
            out.push(Section::row("GPU", UNKNOWN.into()));
        }
        // Each of them ends with a gap.
        out.extend(
            stats
                .gpus
                .iter()
                .map(|gpu| Section::Gpu(gpu.clone(), missing)),
        );
        if stats.gpus.is_empty() {
            out.push(Section::Gap);
        }
        let columns = |label, [read, write]: [String; 2]| Section::Columns(label, read, write);
        out.push(columns("", ["Read".into(), "Write".into()]));
        for (label, rate) in [
            ("Disks", stats.disk),
            ("This app, with file cache", stats.app_io),
        ] {
            out.push(columns(label, transfer(rate, missing)));
        }
        out.push(Section::Gap);
        let frames = self.frames.map_or("…".into(), |frames| {
            let [mean, worst] = [frames.mean, frames.worst].map(|t| t.as_secs_f64() * 1000.0);
            let per_second = frames.per_second;
            format!("{per_second:.0}/s, {mean:.1} ms, worst {worst:.1}")
        });
        out.push(Section::row("Frames, on the CPU", frames));
        let mut held = format!("{} of {}", bytes(originals.held), bytes(originals.limit));
        if originals.arriving > 0 {
            held += &format!(", {} arriving", originals.arriving);
        }
        out.push(Section::row("Originals", held));
        let last = stats.last_original.map_or("none yet".into(), |(ms, w, h)| {
            format!("{ms:.0} ms, {w} × {h}")
        });
        out.push(Section::row("Last original", last));
        out
    }
}

const UNKNOWN: &str = "not reported";

enum Section {
    Gap,
    Memory(Memory),
    Row(&'static str, String),
    /// A label and two numbers below each other in all such rows.
    Columns(&'static str, String, String),
    /// And what to write for a load that is missing.
    Gpu(GpuLoad, &'static str),
}

impl Section {
    fn row(label: &'static str, value: String) -> Self {
        Self::Row(label, value)
    }

    fn height(&self) -> f32 {
        match self {
            Self::Gap => GAP,
            Self::Memory(_) => 2.0 * PIE,
            Self::Row(..) | Self::Columns(..) => ROW,
            Self::Gpu(..) => 2.0 * ROW + BAR + GAP,
        }
    }

    fn draw(&self, ui: &mut Widgets, area: Rect) {
        let s = ui.scale;
        let row = ROW * s;
        match self {
            Self::Gap => {}
            Self::Memory(memory) => draw_memory(ui, area, memory),
            Self::Row(label, value) => line(ui, area, label, value),
            Self::Columns(label, read, write) => {
                let column = 76.0 * s;
                line(ui, area, "", write);
                let without = Rect::new(area.x, area.y, area.w - column, area.h);
                line(ui, without, label, read);
            }
            Self::Gpu(gpu, missing) => {
                let load = match gpu.load {
                    Some(load) => format!("{:.0}%", load * 100.0),
                    None => (*missing).to_owned(),
                };
                line(ui, Rect::new(area.x, area.y, area.w, row), &gpu.name, &load);
                let memory = match (gpu.memory_used, gpu.memory_total) {
                    (Some(used), Some(total)) => format!("{} of {}", bytes(used), bytes(total)),
                    (Some(used), None) => bytes(used),
                    (None, Some(total)) => format!("{UNKNOWN}, has {}", bytes(total)),
                    (None, None) => UNKNOWN.into(),
                };
                let bar = Rect::new(area.x, area.y + row, area.w, BAR * s);
                let radius = bar.h / 2.0;
                ui.shapes.rounded(bar, radius, free_color(ui.theme));
                let filled = bar.w * gpu.load.unwrap_or(0.0).clamp(0.0, 1.0);
                if filled > 0.0 {
                    let filled = Rect::new(bar.x, bar.y, filled.max(bar.h), bar.h);
                    ui.shapes.rounded(filled, radius, ui.theme.accent);
                }
                let below = Rect::new(area.x, bar.y + bar.h, area.w, row);
                line(ui, below, "Its own memory", &memory);
            }
        }
    }
}

/// A label on the left, and a value on the right that always has its room.
fn line(ui: &mut Widgets, area: Rect, label: &str, value: &str) {
    let s = ui.scale;
    let y = area.center()[1];
    let wide = ui.text.width(value, TEXT * s).min(area.w);
    let x = area.x + area.w - wide;
    ui.label(value, x, y, wide + 1.0, TEXT, 1.0);
    let room = area.w - wide - 8.0 * s;
    if !label.is_empty() && room > 0.0 {
        ui.label(label, area.x, y, room, TEXT, 0.7);
    }
}

fn other_color(theme: &Theme) -> Color {
    mix(theme.surface, theme.ink, 0.55)
}

fn free_color(theme: &Theme) -> Color {
    mix(theme.surface, theme.ink, 0.2)
}

/// What this app and all others hold, as shares of the whole.
fn shares(memory: &Memory) -> [f32; 2] {
    let total = memory.total.max(1) as f64;
    let used = memory.total.saturating_sub(memory.available);
    let app = memory.app.min(used);
    [app, used - app].map(|bytes| (bytes as f64 / total) as f32)
}

fn draw_memory(ui: &mut Widgets, area: Rect, memory: &Memory) {
    let s = ui.scale;
    let theme = ui.theme;
    let [app, others] = shares(memory);
    let center = [area.x + PIE * s, area.y + PIE * s];
    pie(
        ui.shapes,
        center,
        (PIE - 2.0) * s,
        free_color(theme),
        &[(app, theme.accent), (others, other_color(theme))],
    );
    let used = memory.total.saturating_sub(memory.available);
    let rows = [
        ("This app", memory.app, theme.accent),
        (
            "Others",
            used.saturating_sub(memory.app),
            other_color(theme),
        ),
        ("Free", memory.available, free_color(theme)),
    ];
    let left = area.x + (2.0 * PIE + 12.0) * s;
    for (i, (label, amount, color)) in rows.into_iter().enumerate() {
        let y = area.y + i as f32 * ROW * s;
        let dot = Rect::new(left, y + (ROW / 2.0 - 4.0) * s, 8.0 * s, 8.0 * s);
        ui.shapes.rounded(dot, 2.0 * s, color);
        let start = left + 16.0 * s;
        let row = Rect::new(start, y, area.x + area.w - start, ROW * s);
        line(ui, row, label, &bytes(amount));
    }
}

/// Slices from the top on, clockwise. What they leave over has the color `rest`.
fn pie(shapes: &mut Shapes, center: [f32; 2], r: f32, rest: Color, slices: &[(f32, Color)]) {
    shapes.circle(center, r, rest, 0.0, rest);
    let mut from = 0.0;
    for (share, color) in slices {
        shapes.sector(center, r, from, from + share, *color);
        from += share;
    }
}

/// Counted in 1024s, as Windows does.
pub(crate) fn bytes(count: u64) -> String {
    amount(count as f64)
}

fn amount(count: f64) -> String {
    let units = ["B", "KB", "MB", "GB", "TB"];
    let (mut value, mut unit) = (count, 0);
    // Never four digits: 1000 MB is written as 1.0 GB.
    while value >= 999.5 && unit + 1 < units.len() {
        value /= 1024.0;
        unit += 1;
    }
    let digits = (unit > 0 && value < 9.95) as usize;
    format!("{value:.digits$} {}", units[unit])
}

fn transfer(rate: Option<Transfer>, missing: &str) -> [String; 2] {
    match rate {
        Some(rate) => [rate.read, rate.write].map(|n| amount(n) + "/s"),
        None => [String::new(), missing.to_owned()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_are_short() {
        let cases = [
            (0.0, "0 B"),
            (999.0, "999 B"),
            (1000.0, "1.0 KB"),
            (1536.0, "1.5 KB"),
            (20.0 * 1024.0 * 1024.0, "20 MB"),
            (1000.0 * 1024.0 * 1024.0, "1.0 GB"),
            (31.8 * (1u64 << 30) as f64, "32 GB"),
        ];
        for (count, expected) in cases {
            assert_eq!(amount(count), expected);
        }
    }

    #[test]
    fn shares_of_the_memory_never_exceed_it() {
        let memory = |total, available, app| Memory {
            total,
            available,
            app,
        };
        assert_eq!(shares(&memory(100, 40, 10)), [0.1, 0.5]);
        // Pages shared with other programs can count twice.
        assert_eq!(shares(&memory(100, 95, 10)), [0.05, 0.0]);
        assert_eq!(shares(&memory(0, 0, 10)), [0.0, 0.0]);
    }

    #[test]
    fn counts_frames_only_while_on() {
        let mut overlay = Overlay::default();
        assert!(overlay.frame_started().is_none());
        overlay.take(Box::default(), 0.0);
        assert!(overlay.stats.is_none(), "too late");

        overlay.set(true);
        overlay.take(Box::default(), 10.0);
        assert_eq!(overlay.frames, None);
        for _ in 0..30 {
            let started = overlay.frame_started();
            overlay.frame_ended(started);
        }
        overlay.take(Box::default(), 10.1);
        assert_eq!(overlay.frames, None, "too short to say anything");
        overlay.take(Box::default(), 12.0);
        let frames = overlay.frames.unwrap();
        assert_eq!(frames.per_second, 15.0);
        assert!(frames.worst >= frames.mean);
        overlay.take(Box::default(), 13.0);
        assert_eq!(overlay.frames.unwrap().per_second, 0.0, "starts over");

        let started = overlay.frame_started();
        overlay.set(false);
        overlay.frame_ended(started);
        assert_eq!((overlay.counting.count, overlay.samples), (0, 0));
        assert!(overlay.stats.is_none() && overlay.frames.is_none());
    }

    #[test]
    fn says_what_the_system_does_not_tell() {
        let mut overlay = Overlay::default();
        overlay.set(true);
        let gpu = |name: &str| GpuLoad {
            name: name.into(),
            ..Default::default()
        };
        let stats = Stats {
            gpus: vec![gpu("One"), gpu("Two")],
            ..Default::default()
        };
        let shown = |overlay: &Overlay| {
            let sections = overlay.sections(Originals::default());
            let gpus = sections.iter().filter(|s| matches!(s, Section::Gpu(..)));
            let count = gpus.count();
            let disks = sections.iter().find_map(|section| match section {
                Section::Columns("Disks", _, write) => Some(write.clone()),
                _ => None,
            });
            (count, disks.unwrap())
        };
        overlay.take(Box::new(stats.clone()), 0.0);
        assert_eq!(shown(&overlay), (2, "…".into()), "not known yet");
        overlay.take(Box::new(stats), 1.0);
        assert_eq!(shown(&overlay), (2, UNKNOWN.into()));
    }
}
