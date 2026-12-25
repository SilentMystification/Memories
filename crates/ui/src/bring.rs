//! Asks what to do with files and folders that were dropped or chosen.

use crate::icons::Icon;
use crate::menu::ease;
use crate::shape::Effect;
use crate::widgets::{Id, Widgets, TARGET};
use crate::Rect;
use memories_engine::Bring;
use std::path::{Path, PathBuf};

/// Logical pixels.
const WIDTH: f32 = 460.0;
const PADDING: f32 = 16.0;
const GAP: f32 = 8.0;
const ROW: f32 = 60.0;
/// Seconds to appear, and to disappear.
const OPENING: f64 = 0.2;
const CLOSING: f64 = 0.13;

/// Identifiers of the controls.
const CLOSE: Id = 3200;
const CHOICES: Id = 3201;
const PLACE: Id = 3204;

const ALL: [(Bring, &str, &str); 3] = [
    (
        Bring::Reference,
        "Show them where they are",
        "Nothing is copied. They stay in their folder.",
    ),
    (
        Bring::Copy,
        "Copy into the library",
        "The originals stay as well.",
    ),
    (
        Bring::Move,
        "Move into the library",
        "The originals are removed after a check.",
    ),
];

#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Bring(Vec<PathBuf>, Bring),
    /// Choose another folder for the library.
    Place,
}

/// The question. Stays until it has faded out.
pub struct Arrival {
    paths: Vec<PathBuf>,
    title: String,
    shown: f32,
    closing: bool,
}

fn title(paths: &[PathBuf]) -> String {
    match paths {
        [one] => {
            let name = one.file_name().unwrap_or(one.as_os_str());
            format!("Add “{}”", name.to_string_lossy())
        }
        _ => format!("Add {} files and folders", paths.len()),
    }
}

impl Arrival {
    pub fn new(paths: Vec<PathBuf>) -> Self {
        Self {
            title: title(&paths),
            paths,
            shown: 0.0,
            closing: false,
        }
    }

    /// More arrived before the user has answered.
    pub fn add(&mut self, paths: Vec<PathBuf>) {
        for path in paths {
            if !self.paths.contains(&path) {
                self.paths.push(path);
            }
        }
        self.title = title(&self.paths);
    }

    pub fn close(&mut self) {
        self.closing = true;
    }

    pub fn is_open(&self) -> bool {
        !self.closing
    }

    pub fn is_gone(&self) -> bool {
        self.closing && self.shown == 0.0
    }

    /// Returns whether it is still moving.
    pub fn update(&mut self, seconds: f64) -> bool {
        let (goal, step) = if self.closing {
            (0.0, -seconds / CLOSING)
        } else {
            (1.0, seconds / OPENING)
        };
        self.shown = (self.shown + step as f32).clamp(0.0, 1.0);
        self.shown != goal
    }

    /// `library` is where photos are copied to.
    pub fn draw(&mut self, ui: &mut Widgets, inside: Rect, library: &Path) -> Option<Answer> {
        let window_scale = ui.scale;
        // Every answer has to be there, so all of it is smaller in a low window.
        let full = 2.0 * PADDING + 2.0 * TARGET + 3.0 * ROW + 4.0 * GAP;
        ui.scale = window_scale.min(inside.h / full);
        let s = ui.scale;
        let (gap, target, row) = (GAP * s, TARGET * s, ROW * s);
        let padding = PADDING * s;
        let width = (WIDTH * s).min(inside.w - 2.0 * gap);
        let height = full * s;
        let area = Rect::new(
            inside.x + (inside.w - width) / 2.0,
            inside.y + ((inside.h - height) * 0.4).max(0.0),
            width,
            height,
        );
        let shown = ease(self.shown);
        ui.inert = self.closing;
        ui.shapes.effect(Effect {
            origin: [area.x + width / 2.0, area.y + height / 2.0],
            scale: 0.9 + 0.1 * shown,
            opacity: shown,
        });
        ui.surface(area, 16.0);
        let (left, inner) = (area.x + padding, width - 2.0 * padding);
        let mut y = area.y + padding;
        let middle = y + target / 2.0;
        ui.label(&self.title, left, middle, inner - target - gap, 17.0, 1.0);
        let close = Rect::new(left + inner - target, y, target, target);
        if ui.icon_button(CLOSE, close, Icon::Close) {
            self.close();
        }
        y += target + gap;
        let mut answer = None;
        for (i, (how, label, note)) in ALL.iter().enumerate() {
            let rect = Rect::new(left, y, inner, row);
            if ui.choice(CHOICES + i as Id, rect, label, note) {
                answer = Some(Answer::Bring(std::mem::take(&mut self.paths), *how));
            }
            y += row + gap;
        }
        let change = 104.0 * s;
        let text = format!("Library: {}", library.display());
        let room = inner - change - gap;
        ui.label(&text, left, y + target / 2.0, room, 13.0, 0.75);
        let place = Rect::new(left + inner - change, y, change, target);
        if ui.button(PLACE, place, None, "Change", false) {
            answer = Some(Answer::Place);
        }
        ui.shapes.effect(Effect::NONE);
        ui.inert = false;
        ui.scale = window_scale;
        if matches!(answer, Some(Answer::Bring(..))) {
            self.close();
        }
        answer
    }
}
