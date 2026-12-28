//! Asks what to do with files and folders that were dropped or chosen.

use crate::appear::Fade;
use crate::icons::Icon;
use crate::shape::Effect;
use crate::widgets::{Id, Widgets, TARGET};
use crate::Rect;
use memories_engine::{is_lightroom_catalog, Bring};
use std::path::{Path, PathBuf};

/// Logical pixels.
const WIDTH: f32 = 460.0;
const PADDING: f32 = 16.0;
const GAP: f32 = 8.0;
const ROW: f32 = 60.0;
/// Seconds to appear.
const OPENING: f64 = 0.2;

/// Identifiers of the controls.
const CLOSE: Id = crate::widgets::Id(3200);
const CHOICES: Id = crate::widgets::Id(3201);
const PLACE: Id = crate::widgets::Id(3204);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    Bring(Bring),
    /// Whether a catalog of Lightroom stays linked.
    Lightroom(bool),
}

/// The answers, each with a label and what it means.
type Ways = &'static [(Way, &'static str, &'static str)];

const FILES: Ways = &[
    (
        Way::Bring(Bring::Reference),
        "Show them where they are",
        "Nothing is copied. They stay in their folder.",
    ),
    (
        Way::Bring(Bring::Copy),
        "Copy into the library",
        "The originals stay as well.",
    ),
    (
        Way::Bring(Bring::Move),
        "Move into the library",
        "The originals are removed after a check.",
    ),
];

const LIGHTROOM: Ways = &[
    (
        Way::Lightroom(false),
        "Import once",
        "Photos, stars, colors, flags, keywords and collections.",
    ),
    (
        Way::Lightroom(true),
        "Stay linked",
        "Also what you change in Lightroom later.",
    ),
];

#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Bring(Vec<PathBuf>, Bring),
    /// Import this catalog, and whether to follow it.
    Lightroom(PathBuf, bool),
    /// Choose another folder for the library.
    Place,
}

/// The question. Stays until it has faded out.
pub struct Arrival {
    paths: Vec<PathBuf>,
    title: String,
    fade: Fade,
}

/// What to ask. A catalog is always alone.
fn ways(paths: &[PathBuf]) -> Ways {
    match paths {
        [one] if is_lightroom_catalog(one) => LIGHTROOM,
        _ => FILES,
    }
}

fn title(paths: &[PathBuf]) -> String {
    match paths {
        [one] if is_lightroom_catalog(one) => {
            let name = one.file_stem().unwrap_or_default();
            format!("Lightroom: “{}”", name.to_string_lossy())
        }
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
            fade: Fade::new(OPENING),
        }
    }

    /// More arrived before the user has answered.
    pub fn add(&mut self, paths: Vec<PathBuf>) {
        // Not a question about both.
        if ways(&self.paths) == LIGHTROOM || ways(&paths) == LIGHTROOM {
            self.paths.clear();
        }
        for path in paths {
            if !self.paths.contains(&path) {
                self.paths.push(path);
            }
        }
        self.title = title(&self.paths);
    }

    pub fn close(&mut self) {
        self.fade.close();
    }

    pub fn is_open(&self) -> bool {
        self.fade.is_open()
    }

    pub fn is_gone(&self) -> bool {
        self.fade.is_gone()
    }

    /// Returns whether it is still moving.
    pub fn update(&mut self, seconds: f64) -> bool {
        self.fade.update(seconds)
    }

    /// `library` is where photos are copied to.
    pub fn draw(&mut self, ui: &mut Widgets, inside: Rect, library: &Path) -> Option<Answer> {
        let window_scale = ui.scale;
        // Every answer has to be there, so all of it is smaller in a low window.
        let ways = ways(&self.paths);
        let files = ways == FILES;
        let (rows, lines) = (ways.len() as f32, 1.0 + files as u32 as f32);
        let full = 2.0 * PADDING + lines * TARGET + rows * ROW + (rows + lines - 1.0) * GAP;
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
        let shown = self.fade.shown();
        ui.inert = !self.fade.is_open();
        ui.shapes.effect(Effect {
            origin: [area.x + width / 2.0, area.y + height / 2.0],
            scale: 0.9 + 0.1 * shown,
            opacity: shown,
            turn: 0.0,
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
        for (i, (way, label, note)) in ways.iter().enumerate() {
            let rect = Rect::new(left, y, inner, row);
            if ui.choice(CHOICES + i as u64, rect, label, note) {
                answer = Some(match way {
                    Way::Bring(how) => Answer::Bring(self.paths.clone(), *how),
                    Way::Lightroom(linked) => Answer::Lightroom(self.paths[0].clone(), *linked),
                });
            }
            y += row + gap;
        }
        if files {
            let change = 104.0 * s;
            let text = format!("Library: {}", library.display());
            let room = inner - change - gap;
            ui.label(&text, left, y + target / 2.0, room, 13.0, 0.75);
            let place = Rect::new(left + inner - change, y, change, target);
            if ui.button(PLACE, place, None, "Change", false) {
                answer = Some(Answer::Place);
            }
        }
        ui.shapes.effect(Effect::NONE);
        ui.inert = false;
        ui.scale = window_scale;
        if matches!(answer, Some(Answer::Bring(..) | Answer::Lightroom(..))) {
            self.close();
        }
        answer
    }
}
