//! The settings panel that slides in from the right.

use crate::icons::Icon;
use crate::menu::ease;
use crate::shape::Effect;
use crate::theme::{alpha, THEMES};
use crate::widgets::{Id, Widgets, TARGET};
use crate::Rect;
use memories_engine::{
    Criterion, FolderId, Preferences, Progress, Snapshot, ThumbSize, MAX_LEVELS,
};

/// Logical pixels.
const WIDTH: f32 = 400.0;
const PADDING: f32 = 20.0;
const GAP: f32 = 8.0;

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Close,
    Preferences(Preferences),
    AddFolder,
    /// Copy or move photos into the library.
    Import,
    Rescan,
    FindDuplicates,
    EnableFolder(FolderId, bool),
    /// Ask where the folder is now.
    FindFolder(FolderId),
    ForgetFolder(FolderId),
    /// Show or hide the debug overlay.
    Overlay(bool),
}

#[derive(Default)]
pub struct Panel {
    pub open: bool,
    /// Parts of the window that the system covers: left, top, right, bottom.
    pub insets: [f32; 4],
    /// Whether the debug overlay is on. Not a preference: it ends with the app.
    pub overlay: bool,
    /// 0 is hidden, 1 fully visible.
    shown: f32,
    scroll: f32,
    /// Highest useful value of `scroll`.
    overflow: f32,
    /// Folder whose removal waits for a second tap.
    confirm: Option<FolderId>,
    /// 0 is hidden, 1 completely open.
    confirm_shown: f32,
    confirm_closing: bool,
}

/// Identifiers. Folders count up from here, three per folder.
const FOLDERS: Id = 1000;

impl Panel {
    /// Returns whether it is still moving.
    pub fn update(&mut self, seconds: f64) -> bool {
        let goal = self.open as u32 as f32;
        let step = 1.0 - (-seconds / 0.06).exp() as f32;
        self.shown += (goal - self.shown) * step;
        if (goal - self.shown).abs() < 0.003 {
            self.shown = goal;
        }
        if self.shown == 0.0 {
            self.confirm = None;
        }
        let goal_confirm = (self.confirm.is_some() && !self.confirm_closing) as u32 as f32;
        let step = (seconds / 0.18) as f32;
        let change = (goal_confirm - self.confirm_shown).clamp(-step, step);
        self.confirm_shown += change;
        if self.confirm_shown == 0.0 && self.confirm_closing {
            self.confirm = None;
        }
        self.shown != goal || change != 0.0
    }

    pub fn rect(&self, [w, h]: [f32; 2], scale: f32) -> Rect {
        let width = (WIDTH * scale + self.insets[2]).min(w);
        Rect::new(w - width * self.shown, 0.0, width, h)
    }

    pub fn is_visible(&self) -> bool {
        self.shown > 0.0
    }

    pub fn scroll_by(&mut self, pixels: f32) {
        self.scroll = (self.scroll + pixels).clamp(0.0, self.overflow);
    }

    /// Scrolls so that the control with the keyboard focus is visible.
    pub fn reveal(&mut self, target: Rect, window: [f32; 2], scale: f32) {
        let top = self.insets[1] + (TARGET + 2.0 * GAP) * scale;
        if target.y < top {
            self.scroll_by(target.y - top);
        } else if target.y + target.h > window[1] {
            self.scroll_by(target.y + target.h - window[1] + GAP * scale);
        }
    }

    pub fn draw(
        &mut self,
        ui: &mut Widgets,
        window: [f32; 2],
        preferences: &Preferences,
        snapshot: &Snapshot,
        progress: &Progress,
        [gpu, importer]: [Option<&String>; 2],
    ) -> Option<Change> {
        let s = ui.scale;
        let panel = self.rect(window, s);
        ui.surface(panel, 0.0);
        let mut change = None;
        let [_, above, beside, below] = self.insets;
        let left = panel.x + PADDING * s;
        let width = panel.w - 2.0 * PADDING * s - beside;
        let target = TARGET * s;
        let gap = GAP * s;

        let middle = above + gap + target / 2.0;
        ui.label("Settings", left, middle, width, 20.0, 1.0);
        let close = Rect::new(left + width - target, above + gap, target, target);
        if ui.icon_button(1, close, Icon::Close) {
            change = Some(Change::Close);
        }

        let top = above + target + 2.0 * gap;
        ui.clip(Some(Rect::new(panel.x, top, panel.w, window[1] - top)));
        self.scroll = self.scroll.clamp(0.0, self.overflow);
        let mut y = top - self.scroll;
        let heading = |ui: &mut Widgets, y: &mut f32, text: &str| {
            *y += 14.0 * s;
            ui.label(text, left, *y + 10.0 * s, width, 13.0, 0.7);
            *y += 28.0 * s;
        };
        let mut set = |edit: &dyn Fn(&mut Preferences)| {
            let mut new = preferences.clone();
            edit(&mut new);
            change = Some(Change::Preferences(new));
        };

        heading(ui, &mut y, "Group photos by, in the order you tap");
        let columns = 3;
        let cell = (width - gap * (columns - 1) as f32) / columns as f32;
        // Groups and tags of the user work like all others.
        let fields = snapshot.fields.fields.iter();
        let own = fields.map(|field| (100 + field.id as Id, Criterion::Field(field.id)));
        let all: Vec<(Id, Criterion)> = (10..).zip(Criterion::ALL).chain(own).collect();
        for (i, &(id, criterion)) in all.iter().enumerate() {
            let rect = Rect::new(
                left + (i % columns) as f32 * (cell + gap),
                y + (i / columns) as f32 * (target + gap),
                cell,
                target,
            );
            let position = preferences.criteria.iter().position(|c| *c == criterion);
            let name = criterion_name(criterion, snapshot);
            let label = match position {
                Some(n) => format!("{}  {name}", n + 1),
                None => name.to_owned(),
            };
            if ui.button(id, rect, None, &label, position.is_some()) {
                set(&|new| match position {
                    Some(n) => drop(new.criteria.remove(n)),
                    None if new.criteria.len() < MAX_LEVELS => new.criteria.push(criterion),
                    None => {}
                });
            }
        }
        y += all.len().div_ceil(columns) as f32 * (target + gap);

        heading(ui, &mut y, "Background");
        let cell = (width - gap * (THEMES.len() - 1) as f32) / THEMES.len() as f32;
        for (i, theme) in THEMES.iter().enumerate() {
            let rect = Rect::new(left + i as f32 * (cell + gap), y, cell, target);
            let (clicked, reaction) = ui.target(20 + i as Id, rect);
            let (rect, _) = ui.alive(rect, reaction);
            let chosen = theme.name == preferences.theme;
            let (line, color) = if chosen {
                (3.0 * s, ui.theme.accent)
            } else {
                (s.max(1.0), alpha(ui.theme.ink, 0.3))
            };
            ui.shapes
                .bordered(rect, 12.0 * s, theme.outside, line, color);
            ui.shapes
                .circle(rect.center(), 11.0 * s, theme.inside, 0.0, theme.inside);
            if clicked {
                set(&|new| new.theme = theme.name.to_owned());
            }
        }
        y += target + gap;

        let toggle = Rect::new(left, y, width, 56.0 * s);
        let note = "The photo cloud drifts at a distance";
        if ui.toggle(25, toggle, "Slow movement", note, preferences.motion) {
            set(&|new| new.motion = !new.motion);
        }
        y += toggle.h + gap;

        // Phones have no way to show them yet.
        if !cfg!(any(target_os = "android", target_os = "ios")) {
            let toggle = Rect::new(left, y, width, 56.0 * s);
            let note = "When Memories is in the background";
            let on = preferences.system_notices;
            if ui.toggle(26, toggle, "System notifications", note, on) {
                set(&|new| new.system_notices = !on);
            }
            y += toggle.h + gap;
        }

        let silenced = preferences.silenced.len();
        if silenced > 0 {
            let show = Rect::new(left, y, width, target);
            let label = format!("Show {silenced} hidden notifications again");
            let label = match silenced {
                1 => "Show hidden notification again",
                _ => &label,
            };
            if ui.button(27, show, None, label, false) {
                set(&|new| new.silenced.clear());
            }
            y += target + gap;
        }

        heading(ui, &mut y, "Largest thumbnail");
        let max = preferences.settings.max_thumb;
        let sizes: Vec<ThumbSize> = ThumbSize::MAX.ladder().filter(|s| s.px() >= 128).collect();
        let current = sizes.iter().position(|size| *size == max).unwrap_or(0);
        let minus = Rect::new(left, y, target, target);
        let plus = Rect::new(left + width - target, y, target, target);
        let text = format!("{} px", max.px());
        let middle = left + (width - ui.text.width(&text, 16.0 * s)) / 2.0;
        ui.label(&text, middle, y + target / 2.0, width, 16.0, 1.0);
        if ui.icon_button(30, minus, Icon::Minus) && current > 0 {
            set(&|new| new.settings.max_thumb = sizes[current - 1]);
        }
        if ui.icon_button(31, plus, Icon::Plus) && current + 1 < sizes.len() {
            set(&|new| new.settings.max_thumb = sizes[current + 1]);
        }
        y += target + gap;

        heading(ui, &mut y, "Folders");
        for (i, folder) in snapshot.folders.iter().enumerate() {
            let id = FOLDERS + 3 * i as Id;
            let row = 56.0 * s;
            let toggle = Rect::new(left, y, width - target - gap, row);
            let name = folder.path.file_name();
            let name = name.map_or_else(
                || folder.path.display().to_string(),
                |name| name.to_string_lossy().into_owned(),
            );
            let note = if folder.offline {
                "Not connected".to_owned()
            } else {
                folder.path.display().to_string()
            };
            if ui.toggle(id, toggle, &name, &note, folder.enabled) {
                change = Some(Change::EnableFolder(folder.id, !folder.enabled));
            }
            let remove = Rect::new(
                left + width - target,
                y + (row - target) / 2.0,
                target,
                target,
            );
            if ui.icon_button(id + 1, remove, Icon::Close) {
                self.confirm = Some(folder.id);
                (self.confirm_shown, self.confirm_closing) = (0.0, false);
            }
            y += row + gap;
            if folder.offline {
                let find = Rect::new(left, y, width, target);
                if ui.button(id + 2, find, None, "Find folder", false) {
                    change = Some(Change::FindFolder(folder.id));
                }
                y += target + gap;
            }
            if self.confirm == Some(folder.id) {
                // What is below makes room while the question appears.
                let open = ease(self.confirm_shown);
                ui.shapes.effect(Effect {
                    origin: [left + width, y],
                    scale: 0.85 + 0.15 * open,
                    opacity: open * open,
                });
                ui.inert = self.confirm_closing;
                let top = y;
                let lines = [
                    "Remove from Memories? Files stay on disk.",
                    "Groups and stars of its photos are forgotten.",
                ];
                for line in lines {
                    ui.label(line, left, y + 8.0 * s, width, 13.0, 0.85);
                    y += 18.0 * s;
                }
                y += 6.0 * s;
                let half = (width - gap) / 2.0;
                let yes = Rect::new(left, y, half, target);
                let no = Rect::new(left + half + gap, y, half, target);
                if ui.button(40, yes, None, "Remove", true) {
                    self.confirm_closing = true;
                    change = Some(Change::ForgetFolder(folder.id));
                }
                if ui.button(41, no, None, "Keep", false) {
                    self.confirm_closing = true;
                }
                y += target + gap;
                y = top + (y - top) * open;
                ui.inert = false;
                ui.shapes.effect(Effect::NONE);
            }
        }
        let half = (width - gap) / 2.0;
        let add = Rect::new(left, y, half, target);
        if ui.button(50, add, Some(Icon::AddFolder), "Add folder", false) {
            change = Some(Change::AddFolder);
        }
        let rescan = Rect::new(left + half + gap, y, half, target);
        if ui.button(51, rescan, Some(Icon::Rescan), "Rescan", false) {
            change = Some(Change::Rescan);
        }
        y += target + gap;
        // Phones keep all photos in one place already.
        if !cfg!(any(target_os = "android", target_os = "ios")) {
            let import = Rect::new(left, y, width, target);
            if ui.button(53, import, None, "Import photos into the library", false) {
                change = Some(Change::Import);
            }
            y += target + gap;
        }
        let find = Rect::new(left, y, width, target);
        if ui.button(52, find, None, "Find duplicates", false) {
            change = Some(Change::FindDuplicates);
        }
        y += target + gap;

        heading(ui, &mut y, "Library");
        let mut lines = vec![format!("{} photos", snapshot.photos.len())];
        lines.extend(progress_text(progress));
        if progress.failed > 0 {
            lines.push(format!("{} could not be read", progress.failed));
        }
        lines.extend(gpu.map(|gpu| format!("Drawn by {gpu}")));
        lines.extend(importer.cloned());
        for line in lines {
            ui.label(&line, left, y + 10.0 * s, width, 14.0, 0.85);
            y += 24.0 * s;
        }
        y += gap;
        let toggle = Rect::new(left, y, width, 56.0 * s);
        let note = "Memory, threads, GPUs and disks";
        if ui.toggle(28, toggle, "Debug overlay", note, self.overlay) {
            change = Some(Change::Overlay(!self.overlay));
        }
        y += toggle.h + 2.0 * gap + below;
        self.overflow = (y + self.scroll - window[1]).max(0.0);
        ui.clip(None);
        change
    }
}

fn criterion_name(criterion: Criterion, snapshot: &Snapshot) -> &str {
    match criterion {
        Criterion::Device => "Device",
        Criterion::Folder => "Folder",
        Criterion::Year => "Year",
        Criterion::Month => "Month",
        Criterion::Day => "Day",
        Criterion::Field(id) => snapshot.fields.field(id).map_or("", |field| &field.name),
    }
}

/// What is going on in the background, if anything.
pub fn progress_text(progress: &Progress) -> Option<String> {
    if progress.files_left > 0 {
        Some(format!("Reading {} files", progress.files_left))
    } else if progress.folders_scanning > 0 {
        Some("Looking for photos".into())
    } else if progress.comparing > 0 {
        Some(format!("Comparing {} photos", progress.comparing))
    } else if progress.thumbs_left > 0 {
        Some(format!("Making {} thumbnails", progress.thumbs_left))
    } else {
        None
    }
}
