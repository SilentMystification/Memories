//! Chooses a folder where the system has no window of its own for that, as on
//! Android. The engine lists what is in a folder; nothing is read here.

use std::path::{Path, PathBuf};

use memories_engine::FolderId;

use crate::appear::{Drawer, Fade};
use crate::frame::{fades, Card, Fades, GAP, OPENING, PADDING};
use crate::icons::Icon;
use crate::widgets::{Id, Widgets, TARGET};
use crate::{Point, Rect};

/// Logical pixels.
const WIDTH: f32 = 560.0;

pub const CLOSE: Id = Id(3400);
const UP: Id = Id(3401);
pub const USE: Id = Id(3402);
/// One for each folder in the one that is looked at.
pub const ROWS: Id = Id(1 << 35);

/// What was pressed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Chosen {
    /// What is in this folder is wanted.
    List(PathBuf),
    /// This is the folder.
    Folder(PathBuf),
}

pub struct Browser {
    /// The folder that is chosen anew, or `None` for another one.
    pub target: Option<FolderId>,
    /// Photos come from it, and it does not become a part of the library.
    pub imports: bool,
    /// The places of the device. Nothing above them can be reached.
    top: Vec<PathBuf>,
    /// The folder that is looked at, or `None` for the list of places.
    at: Option<PathBuf>,
    /// The names of the folders in it. `None` while they are looked for.
    folders: Option<Vec<String>>,
    /// Only its list is used, which can be longer than the window.
    pub list: Drawer,
    area: Rect,
    fade: Fade,
}

fades!(Browser);

impl Browser {
    /// Also returns the folder to list first.
    pub fn new(target: Option<FolderId>, top: Vec<PathBuf>) -> (Self, Option<PathBuf>) {
        let at = match top.as_slice() {
            [only] => Some(only.clone()),
            _ => None,
        };
        let browser = Self {
            target,
            imports: false,
            top,
            at: at.clone(),
            folders: None,
            list: Drawer::default(),
            area: Rect::default(),
            fade: Fade::new(OPENING),
        };
        (browser, at)
    }

    pub fn listed(&mut self, folder: &Path, names: &[String]) {
        if self.at.as_deref() == Some(folder) {
            self.folders = Some(names.to_vec());
        }
    }

    fn go(&mut self, to: Option<PathBuf>) -> Option<Chosen> {
        self.at = to.clone();
        self.folders = None;
        self.list.scroll.rewind();
        to.map(Chosen::List)
    }

    /// To the folder around this one.
    pub fn up(&mut self) -> Option<Chosen> {
        let at = self.at.as_ref()?;
        if self.top.contains(at) {
            return match self.top.len() {
                1 => None,
                _ => self.go(None),
            };
        }
        let parent = at.parent().map(Path::to_owned);
        self.go(parent)
    }

    fn can_go_up(&self) -> bool {
        let at = self.at.as_ref();
        at.is_some_and(|at| self.top.len() > 1 || !self.top.contains(at))
    }

    pub fn contains(&self, at: Point) -> bool {
        self.is_open() && self.area.contains(at)
    }

    pub fn update(&mut self, seconds: f64) -> bool {
        let moving = self.fade.update(seconds);
        self.list.scroll.update(seconds) || moving
    }

    pub fn draw(&mut self, ui: &mut Widgets, window: Rect, inside: Rect) -> Option<Chosen> {
        Card::veil(ui, &self.fade, window);
        let s = ui.scale;
        let (gap, padding, target) = (GAP * s, PADDING * s, TARGET * s);
        let size = [WIDTH, inside.h / s];
        let card = Card::begin(ui, &self.fade, CLOSE, inside, size, "Choose a folder");
        if card.closed {
            self.close();
        }
        let area = card.area;
        let (left, inner, mut y) = (card.left, card.width, card.y);
        let shown = self.at.as_ref().map(|at| at.display().to_string());
        let shown = shown.unwrap_or_else(|| "On this device".into());
        ui.label(&shown, left, y + 10.0 * s, inner, 13.0, 0.7);
        y += 24.0 * s;

        let mut chosen = None;
        let half = (inner - gap) / 2.0;
        if self.can_go_up() {
            let up = Rect::new(left, y, half, target);
            if ui.button(UP, up, Some(Icon::Up), "Folder above", false) {
                chosen = self.up();
            }
        }
        if let Some(at) = &self.at {
            let here = Rect::new(left + half + gap, y, half, target);
            if ui.button(USE, here, Some(Icon::Check), "Use this folder", true) {
                chosen = Some(Chosen::Folder(at.clone()));
                self.fade.close();
            }
        }
        y += target + gap;

        self.area = area;
        let view = Rect::new(
            area.x,
            y,
            area.w,
            (area.y + area.h - padding / 2.0 - y).max(0.0),
        );
        ui.clip(Some(view));
        let mut row = self.list.start(y);
        let names: Vec<(String, Option<PathBuf>)> = match &self.at {
            Some(at) => (self.folders.iter().flatten())
                .map(|name| (name.clone(), Some(at.join(name))))
                .collect(),
            None => (self.top.iter())
                .map(|place| (place.display().to_string(), Some(place.clone())))
                .collect(),
        };
        let mut to = None;
        for (i, (name, path)) in names.into_iter().enumerate() {
            let rect = Rect::new(left, row, inner, target);
            row += target + gap;
            if rect.y + rect.h < view.y || rect.y > view.y + view.h {
                continue;
            }
            if ui.button(ROWS + i as u64, rect, Some(Icon::Folder), &name, false) {
                to = path;
            }
        }
        if self.at.is_some() {
            let note = match &self.folders {
                None => Some("Looking…"),
                Some(folders) if folders.is_empty() => Some("No folders in here"),
                Some(_) => None,
            };
            if let Some(note) = note {
                ui.label(note, left, row + target / 2.0, inner, 15.0, 0.55);
                row += target;
            }
        }
        self.list.end(row, view.y + view.h);
        ui.clip(None);
        Card::end(ui, s);
        match to {
            Some(path) => self.go(Some(path)),
            None => chosen,
        }
    }
}
