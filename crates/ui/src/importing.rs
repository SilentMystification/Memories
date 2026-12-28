//! "Import": where the new photos come from. A folder, single files, a catalog of
//! Lightroom, or one of the phones, cameras and memory cards that are connected.

use memories_engine::Camera;

use crate::appear::Fade;
use crate::counted::counted;
use crate::icons::Icon;
use crate::shape::Effect;
use crate::widgets::{Id, Widgets, TARGET};
use crate::Rect;

/// Logical pixels.
const WIDTH: f32 = 460.0;
const PADDING: f32 = 16.0;
const GAP: f32 = 8.0;
const ROW: f32 = 60.0;
/// Seconds to appear.
const OPENING: f64 = 0.2;
/// How dark it gets behind it.
const VEIL: f32 = 0.35;
/// More devices than this are not connected to one computer.
const MOST_DEVICES: usize = 6;

pub const CLOSE: Id = crate::widgets::Id(3320);
const FOLDER: Id = crate::widgets::Id(3321);
const FILES: Id = crate::widgets::Id(3322);
const LIGHTROOM: Id = crate::widgets::Id(3323);
const AGAIN: Id = crate::widgets::Id(3324);
/// One for each device.
const DEVICES: Id = crate::widgets::Id(3330);

/// What was pressed.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Folder,
    Files,
    Lightroom,
    Device(Camera),
    /// Look for devices again, such as after a phone was unlocked.
    LookAgain,
}

pub struct Importing {
    /// The connected ones with the number of their new photos. `None` while they are
    /// looked for.
    devices: Option<Vec<(Camera, usize)>>,
    fade: Fade,
}

impl Importing {
    pub fn new() -> Self {
        Self {
            devices: None,
            fade: Fade::new(OPENING),
        }
    }

    pub fn found(&mut self, devices: &[(Camera, usize)]) {
        self.devices = Some(devices.to_vec());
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

    pub fn update(&mut self, seconds: f64) -> bool {
        self.fade.update(seconds)
    }

    pub fn draw(&mut self, ui: &mut Widgets, window: Rect, inside: Rect) -> Option<Source> {
        let visible = self.fade.shown();
        ui.inert = !self.fade.is_open();
        ui.veil(window, VEIL * visible);
        let mut devices = self.devices.clone().unwrap_or_default();
        devices.truncate(MOST_DEVICES);
        // Three ways, the heading of the devices, a line for each or one that says there
        // is none, and the one to look again.
        let rows = 3 + devices.len().max(1) + 1;
        let whole = ui.scale;
        let height = 2.0 * PADDING + TARGET + 24.0 + rows as f32 * (ROW + GAP);
        // All of it has to be there, so it gets smaller in a tiny window.
        ui.scale *= (inside.h / (height * ui.scale)).min(1.0);
        let s = ui.scale;
        let (gap, row, padding) = (GAP * s, ROW * s, PADDING * s);
        let (width, height) = ((WIDTH * s).min(inside.w), height * s);
        let area = Rect::new(
            inside.x + (inside.w - width) / 2.0,
            inside.y + ((inside.h - height) * 0.3).max(0.0),
            width,
            height,
        );
        ui.shapes.effect(Effect {
            origin: [area.x + width / 2.0, area.y],
            scale: 0.9 + 0.1 * visible,
            opacity: visible,
            turn: 0.0,
        });
        let color = ui.theme.surface;
        ui.shapes.rounded(area, 16.0 * s, color);
        ui.surface(area, 16.0);
        let (left, inner) = (area.x + padding, width - 2.0 * padding);
        let mut y = area.y + padding;
        let title = TARGET * s;
        ui.label("Import", left, y + title / 2.0, inner - title, 16.0, 1.0);
        let close = Rect::new(area.x + width - padding / 2.0 - title, y, title, title);
        if ui.icon_button(CLOSE, close, Icon::Close) {
            self.close();
        }
        y += title + gap;

        let mut pressed = None;
        let choice = |ui: &mut Widgets, y: &mut f32, id, label: &str, note: &str| {
            let rect = Rect::new(left, *y, inner, row);
            *y += row + gap;
            ui.called(label).choice(id, rect, label, note)
        };
        for (id, label, note, source) in [
            (
                FOLDER,
                "A folder",
                "Show its photos where they are, or copy or move them.",
                Source::Folder,
            ),
            (FILES, "Photos and videos", "Single files.", Source::Files),
            (
                LIGHTROOM,
                "A Lightroom catalog",
                "With stars, keywords and collections.",
                Source::Lightroom,
            ),
        ] {
            if choice(ui, &mut y, id, label, note) {
                pressed = Some(source);
            }
        }
        ui.label(
            "Phones, cameras and memory cards",
            left,
            y + 8.0 * s,
            inner,
            13.0,
            0.7,
        );
        y += 24.0 * s;
        for (i, (camera, count)) in devices.iter().enumerate() {
            let note = match count {
                0 => "Nothing new".to_owned(),
                count => format!("Copy {} into the library", counted(*count, "new photo")),
            };
            let id = DEVICES + i as u64;
            if choice(ui, &mut y, id, &camera.name, &note) {
                pressed = Some(Source::Device(camera.clone()));
            }
        }
        if devices.is_empty() {
            let text = match self.devices {
                None => "Looking…",
                Some(_) => "None is connected",
            };
            ui.label(text, left + 14.0 * s, y + row / 2.0, inner, 15.0, 0.55);
            y += row + gap;
        }
        let note = "A phone has to be unlocked, and may ask you to allow it.";
        if choice(ui, &mut y, AGAIN, "Look again", note) {
            pressed = Some(Source::LookAgain);
        }
        ui.shapes.effect(Effect::NONE);
        ui.scale = whole;
        ui.inert = false;
        pressed
    }
}
