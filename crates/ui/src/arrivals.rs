//! What came with an import: a panel at the left with a card for each camera, which says what
//! the files say themselves. What they do not say can be added there.

use crate::appear::Drawer;
use crate::icons::Icon;
use crate::theme::alpha;
use crate::widgets::{Id, Widgets, TARGET};
use crate::Rect;
use memories_engine::{
    import_label, next_import, overview, time_text, Came, ImportGroup, PhotoId, Snapshot,
};

pub const CLOSE: Id = crate::widgets::Id(4200);
/// The import before, and the next one.
pub const OTHER: Id = crate::widgets::Id(4201);
pub const ALONE: Id = crate::widgets::Id(4203);
/// For each card: show, camera, date.
pub const CARDS: Id = crate::widgets::Id(4210);

/// Logical pixels.
const WIDTH: f32 = 400.0;
const PADDING: f32 = 16.0;
const GAP: f32 = 8.0;
/// It opens by itself only in windows that have room beside it.
pub const ROOM: f32 = 1000.0;
/// Its name among what the user has switched off.
pub const NAME: &str = "import overview";
/// Cards that are shown. No import has more cameras than that, except by mistake.
const MOST: usize = 60;

pub enum Wish {
    Close,
    /// `true` for the later one.
    Other(bool),
    Show(String, Vec<PhotoId>),
    Camera(Vec<PhotoId>, bool),
    Taken(Vec<PhotoId>, bool),
    /// Whether it opens by itself.
    Alone(bool),
}

#[derive(Default)]
pub struct Arrivals {
    pub drawer: Drawer,
    /// Parts of the window that the system covers: left, top, right, bottom.
    pub insets: [f32; 4],
    /// Other screens are beside it, which it leaves free.
    pub apart: bool,
    /// Which import is shown.
    import: u32,
    /// The last one that was seen. `None` before the first scene.
    seen: Option<u32>,
    groups: Vec<ImportGroup>,
    title: String,
    about: String,
    /// Whether there are others before and after.
    others: [bool; 2],
}

impl Arrivals {
    pub fn is_open(&self) -> bool {
        self.drawer.open
    }

    pub fn rect(&self, [w, h]: [f32; 2], scale: f32) -> Rect {
        if self.apart {
            let width = WIDTH * scale;
            let x = self.insets[0] + width * (self.drawer.shown() - 1.0);
            return Rect::new(x, 0.0, width, h);
        }
        let width = (WIDTH * scale + self.insets[0]).min(w);
        Rect::new(width * (self.drawer.shown() - 1.0), 0.0, width, h)
    }

    /// For each new scene. Returns whether the user has just added something that was not
    /// shown yet.
    pub fn look(&mut self, snapshot: &Snapshot) -> bool {
        let last = snapshot.imports.last();
        let new = last.filter(|last| self.seen.is_some_and(|seen| last.id > seen));
        // What a scan finds comes too often.
        let asked = new.filter(|import| import.came != Came::Found);
        if let Some(import) = asked {
            self.import = import.id;
        }
        self.seen = Some(last.map_or(0, |last| last.id));
        if self.drawer.open || self.drawer.is_visible() || asked.is_some() {
            self.read(snapshot);
        }
        asked.is_some()
    }

    /// Shows the last import, or none if there is none.
    pub fn open(&mut self, snapshot: &Snapshot) -> bool {
        if let Some(last) = next_import(snapshot, u32::MAX, false) {
            self.import = last.id;
            self.read(snapshot);
            self.drawer.open = true;
        }
        self.drawer.open
    }

    pub fn turn(&mut self, snapshot: &Snapshot, later: bool) {
        if let Some(other) = next_import(snapshot, self.import, later) {
            self.import = other.id;
            self.read(snapshot);
        }
    }

    fn read(&mut self, snapshot: &Snapshot) {
        self.groups = overview(snapshot, self.import);
        self.others =
            [false, true].map(|later| next_import(snapshot, self.import, later).is_some());
        let import = snapshot.imports.iter().find(|i| i.id == self.import);
        self.title = import.map_or(String::new(), import_label);
        let count = self.groups.iter().map(|group| group.photos.len()).sum();
        let how = import.map_or("", |import| match import.came {
            Came::Added => "added",
            Came::Copied => "copied into the library",
            Came::Moved => "moved into the library",
            Came::Found => "found in folders of the library",
        });
        self.about = format!("{} {how}", counted(count, "photo"));
        // Its beginning is in the title already.
        let ended = import.and_then(|import| Some((import.at, import.ended?)));
        if let Some((from, to)) = ended.filter(|(from, to)| from / 60 != to / 60) {
            let (from, to) = (time_text(from), time_text(to));
            let same_day = from.split(' ').next() == to.split(' ').next();
            let to = to.split(' ').nth(1).filter(|_| same_day).unwrap_or(&to);
            self.about += &format!(", until {to}");
        }
    }

    pub fn groups(&self) -> &[ImportGroup] {
        &self.groups
    }

    pub fn draw(&mut self, ui: &mut Widgets, window: [f32; 2], alone: bool) -> Option<Wish> {
        let s = ui.scale;
        let panel = self.rect(window, s);
        ui.surface(panel, 0.0);
        let [beside, above, _, below] = self.insets;
        let beside = if self.apart { 0.0 } else { beside };
        let (gap, target) = (GAP * s, TARGET * s);
        let left = panel.x + beside + PADDING * s;
        let width = panel.w - beside - 2.0 * PADDING * s;
        let mut wish = None;
        let top = above + gap;
        let mut right = left + width - target;
        // Not while it slides in, when they would be outside the window.
        if panel.x >= 0.0 {
            if ui.icon_button(CLOSE, Rect::new(right, top, target, target), Icon::Close) {
                wish = Some(Wish::Close);
            }
            for (i, icon) in [(1, Icon::Right), (0, Icon::Left)] {
                right -= target + gap;
                let rect = Rect::new(right, top, target, target);
                let name = ["Earlier import", "Later import"][i];
                if self.others[i] && ui.called(name).icon_button(OTHER + i as u64, rect, icon) {
                    wish = Some(Wish::Other(i == 1));
                }
            }
        }
        let room = right - left - gap;
        ui.two_lines(left, top + target / 2.0, room, &self.title, &self.about);

        let top = top + target + gap;
        ui.clip(Some(Rect::new(panel.x, top, panel.w, window[1] - top)));
        let mut y = self.drawer.start(top);
        for (i, group) in self.groups.iter().take(MOST).enumerate() {
            let line = 20.0 * s;
            let facts = facts(group);
            let height = gap * 3.0 + 24.0 * s + facts.len() as f32 * line + target;
            let card = Rect::new(left, y, width, height);
            let accent = ui.theme.accent;
            let ink = ui.theme.ink;
            let border = match group.camera {
                Some(_) => alpha(ink, 0.12),
                // Something can be done about it.
                None => alpha(accent, 0.8),
            };
            ui.shapes
                .bordered(card, 14.0 * s, alpha(ink, 0.04), s.max(1.0), border);
            let (x, inner) = (left + 12.0 * s, width - 24.0 * s);
            let name = match &group.camera {
                Some((_, name)) => name.as_str(),
                None => "No camera in the files",
            };
            let mut at = y + gap + 14.0 * s;
            ui.label(name, x, at, inner, 16.0, 1.0);
            at += 24.0 * s;
            for fact in &facts {
                ui.label(fact, x, at, inner, 13.0, 0.75);
                at += line;
            }
            let row = Rect::new(x, y + height - gap - target, inner, target);
            let each = (inner - 2.0 * gap) / 3.0;
            let id = CARDS + 3 * i as u64;
            let part = |n: usize| Rect::new(x + n as f32 * (each + gap), row.y, each, target);
            if ui.button(id, part(0), None, "Show", false) {
                wish = Some(Wish::Show(name.to_owned(), group.photos.clone()));
            }
            let told = group.told > 0;
            let missing = group.camera.is_none();
            if ui.button(id + 1, part(1), None, "Camera…", missing) {
                wish = Some(Wish::Camera(group.photos.clone(), told));
            }
            let missing = group.undated > 0;
            if ui.button(id + 2, part(2), None, "Date…", missing) {
                wish = Some(Wish::Taken(group.photos.clone(), told));
            }
            y += height + gap;
        }
        ui.label(
            "Cameras and dates that you set are kept in the library.",
            left,
            y + 10.0 * s,
            width,
            12.0,
            0.7,
        );
        ui.label(
            "The files stay as they are.",
            left,
            y + 28.0 * s,
            width,
            12.0,
            0.7,
        );
        y += 44.0 * s;
        let rect = Rect::new(left, y, width, target);
        if ui.toggle(ALONE, rect, "Open this after each import", "", alone) {
            wish = Some(Wish::Alone(!alone));
        }
        y += target + gap + below;
        self.drawer.end(y, window[1]);
        ui.clip(None);
        wish
    }
}

fn counted(count: usize, what: &str) -> String {
    match count {
        1 => format!("1 {what}"),
        _ => format!("{count} {what}s"),
    }
}

/// What the files of a group say, in a few lines.
fn facts(group: &ImportGroup) -> Vec<String> {
    let photos = group.photos.len() - group.videos;
    let mut first = Vec::new();
    if photos > 0 {
        first.push(counted(photos, "photo"));
    }
    if group.videos > 0 {
        first.push(counted(group.videos, "video"));
    }
    first.extend((!group.kinds.is_empty()).then(|| group.kinds.join(", ")));
    let day = |taken: i64| time_text(taken)[..10].to_owned();
    let mut dates = match group.taken.map(|both| both.map(day)) {
        Some([from, to]) if from == to => from,
        Some([from, to]) => format!("{from} to {to}"),
        None => "No dates in the files".into(),
    };
    if group.undated > 0 && group.taken.is_some() {
        dates += &format!(", {} without a date", group.undated);
    }
    let places = match group.located {
        0 => "No places".to_owned(),
        all if all == group.photos.len() => "All with a place".into(),
        some => format!("{some} with a place"),
    };
    let mut out = vec![first.join(" · "), dates, places];
    if group.told > 0 {
        out.push(format!(
            "You added something to {}",
            counted(group.told, "photo")
        ));
    }
    out
}
