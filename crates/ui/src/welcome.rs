//! What a new user sees before there are any photos, and anyone who opens it from
//! the debug section of the settings. The text is in
//! `welcome.txt`.

use crate::icons::Icon;
use crate::shared::Absence;
use crate::text::Text;
use crate::widgets::{Id, Widgets, TARGET};
use crate::Rect;
use memories_engine::WayBack;
use std::path::{Path, PathBuf};

const TEXT: &str = include_str!("welcome.txt");

/// Logical pixels.
const WIDTH: f32 = 560.0;
const HEADING: f32 = 28.0;
const SIZE: f32 = 16.0;
/// Letters at the bottom of the screen.
const LAST: f32 = 14.0;
const LINE: f32 = 1.45;

pub const FOLDER: Id = crate::widgets::Id(903);
pub const IMPORT: Id = crate::widgets::Id(905);
pub const DONE: Id = crate::widgets::Id(906);
pub const LIGHTROOM: Id = crate::widgets::Id(907);
pub const PLACE: Id = crate::widgets::Id(5001);
pub const AGAIN: Id = crate::widgets::Id(1121);
pub const NEW: Id = crate::widgets::Id(1122);
pub const OPEN: Id = crate::widgets::Id(1123);
pub const CLOSE: Id = crate::widgets::Id(1124);
pub const MEND: Id = crate::widgets::Id(1125);
pub const BACKUP: Id = crate::widgets::Id(1126);
/// And the numbers after it, one for each recent library.
pub const RECENT: u64 = 3360;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    Folder,
    Import,
    Lightroom,
    /// Only if something is set up already.
    Done,
    /// Choose where the library is.
    Place,
    /// Open a library that exists, or begin one in an empty folder.
    Open,
    /// Look for the missing library again.
    Again,
    /// Put aside that the library is open elsewhere.
    Close,
    /// One of the recent libraries, by its place among them.
    Recent(usize),
    /// Go on without the missing one.
    New,
    /// Take the way back that was found.
    Mend,
    /// Choose another backup.
    Backup,
    /// Begin a new library in the place of the damaged one.
    Anew,
}

/// The heading, the paragraphs, and what is at the bottom of the screen.
fn parts(text: &str) -> (&str, Vec<&str>, Vec<&str>) {
    let lines = text.lines().map(str::trim);
    let lines = lines.filter(|line| !line.is_empty() && !line.starts_with('#'));
    let (last, mut others): (Vec<&str>, Vec<&str>) = lines.partition(|line| line.starts_with('!'));
    let last = last.iter().map(|line| line[1..].trim()).collect();
    let heading = if others.is_empty() {
        ""
    } else {
        others.remove(0)
    };
    (heading, others, last)
}

/// Breaks a paragraph into lines.
fn wrap(text: &mut Text, paragraph: &str, size: f32, width: f32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in paragraph.split_whitespace() {
        if let Some(line) = lines.last_mut() {
            let longer = format!("{line} {word}");
            if text.width(&longer, size) <= width {
                *line = longer;
                continue;
            }
        }
        lines.push(word.to_owned());
    }
    lines
}

/// A button of a [`Screen`].
pub struct Button<T> {
    pub id: Id,
    pub icon: Option<Icon>,
    pub label: String,
    /// The one that most people want.
    pub main: bool,
    pub answer: T,
}

/// A page of text with buttons below it, in place of the photos.
pub struct Screen<'a, T> {
    pub heading: &'a str,
    pub paragraphs: Vec<&'a str>,
    /// At the bottom of the window.
    pub last: Vec<&'a str>,
    pub buttons: Vec<Button<T>>,
}

/// Returns what was tapped. `import` is whether photos can be copied here, and `place`
/// where the library is, if that can be changed. `known` has a line for everything that
/// is set up, or nothing for a new user.
pub fn draw(
    ui: &mut Widgets,
    inside: Rect,
    import: bool,
    place: Option<&Path>,
    known: &[String],
) -> Option<Start> {
    let (heading, mut paragraphs, last) = parts(TEXT);
    let at = place.map(|place| format!("Your library is in {}", place.display()));
    paragraphs.extend(known.iter().map(String::as_str));
    paragraphs.extend(at.as_deref());
    let button = |id, icon, label: &str, main, answer| Button {
        id,
        icon,
        label: label.into(),
        main,
        answer,
    };
    let folder = Some(Icon::AddFolder);
    let all = [
        (
            true,
            button(FOLDER, folder, "Choose a photo folder", true, Start::Folder),
        ),
        (
            import,
            button(IMPORT, None, "Import photos…", false, Start::Import),
        ),
        (
            import,
            button(
                LIGHTROOM,
                None,
                "Import from Lightroom…",
                false,
                Start::Lightroom,
            ),
        ),
        (
            place.is_some(),
            // A new user has no library to move, but may have one from before.
            match known.is_empty() {
                true => button(OPEN, None, "Open an existing library…", false, Start::Open),
                false => button(
                    PLACE,
                    None,
                    "Change the library folder…",
                    false,
                    Start::Place,
                ),
            },
        ),
        (
            !known.is_empty(),
            button(DONE, None, "Done", false, Start::Done),
        ),
    ];
    let buttons = all.into_iter().filter(|(wanted, _)| *wanted);
    let screen = Screen {
        heading,
        paragraphs,
        last,
        buttons: buttons.map(|(_, button)| button).collect(),
    };
    screen.draw(ui, inside)
}

/// Shown while there is no library. `news` is what the user should know besides.
pub fn draw_absence(
    ui: &mut Widgets,
    inside: Rect,
    absence: &Absence,
    news: Option<&str>,
    usual: bool,
    recent: &[PathBuf],
) -> Option<Start> {
    let button = |id, label: &str, main, answer| Button {
        id,
        icon: None,
        label: label.into(),
        main,
        answer,
    };
    let (heading, text, buttons) = match absence {
        Absence::Restoring => (
            "Going back to the backup",
            [
                "This takes a moment.".into(),
                "The state until now is backed up first.".into(),
                "Please leave Memories open.".into(),
            ],
            Vec::new(),
        ),
        Absence::Beginning => (
            "Starting a new library",
            [
                "This takes a moment.".into(),
                "The damaged one is kept beside it.".into(),
                String::new(),
            ],
            Vec::new(),
        ),
        Absence::Damaged(way, visible) => {
            let (found, mend) = match way {
                Some(WayBack { whole: true, .. }) => (
                    "It can be repaired, and nothing is lost.".into(),
                    Some("Repair the library".into()),
                ),
                Some(WayBack { backup, .. }) => (
                    format!(
                        "There is a good backup from {}. What you changed after that is lost.",
                        backup.date
                    ),
                    Some(format!("Go back to {}", backup.date)),
                ),
                None => (
                    "There is no good backup in the folder of the library. If you have one in \
                     another place, choose it."
                        .into(),
                    None,
                ),
            };
            let none = mend.is_none();
            let mend = mend.map(|label: String| button(MEND, &label, true, Start::Mend));
            let others = [
                button(BACKUP, "Choose another backup…", none, Start::Backup),
                button(NEW, "Start a new library", false, Start::Anew),
            ];
            let close = visible.then(|| button(CLOSE, "Not now", false, Start::Close));
            (
                "Your library is damaged",
                [
                    "Your photos are safe. Only the file with your groups, stars, tags and \
                     settings is damaged. Memories did not delete anything."
                        .into(),
                    found,
                    match visible {
                        true => "Until then, what you change is not saved.".into(),
                        false => String::new(),
                    },
                ],
                mend.into_iter().chain(others).chain(close).collect(),
            )
        }
        Absence::Erasing(share) => (
            "Deleting facial data",
            [
                format!("{:.0}% done", share * 100.0),
                "Please leave Memories open. It starts again by itself.".into(),
                String::new(),
            ],
            Vec::new(),
        ),
        Absence::Missing(path) => (
            "Where is your library?",
            [
                format!("It was in {}", path.display()),
                "If it is on a disk that is not connected, connect it, and it opens by itself. If you have moved the folder, find it.".into(),
                "It holds your groups, stars, tags and thumbnails. Your photos are not part of it.".into(),
            ],
            vec![
                button(PLACE, "Find the library…", true, Start::Place),
                button(AGAIN, "Try again", false, Start::Again),
                button(NEW, "Start a new library", false, Start::New),
            ],
        ),
        Absence::InUse(path) => (
            "This library is already open",
            [
                format!("Another window of Memories has {}", path.display()),
                "Close that one and try again, or open another library here.".into(),
                String::new(),
            ],
            vec![
                button(OPEN, "Open or create another library…", true, Start::Open),
                button(AGAIN, "Try again", false, Start::Again),
                button(CLOSE, "Close", false, Start::Close),
            ],
        ),
        Absence::Closed => {
            let open = button(OPEN, "Open or create a library…", true, Start::Open);
            let usual = usual.then(|| button(NEW, "Open the usual library", false, Start::New));
            let recent = recent.iter().enumerate().map(|(i, folder)| {
                let id = Id(RECENT + i as u64);
                let label = format!("Open {}", folder.display());
                button(id, &label, false, Start::Recent(i))
            });
            (
                "No library is open",
                [String::new(), String::new(), String::new()],
                std::iter::once(open).chain(usual).chain(recent).collect(),
            )
        }
        Absence::Copying(path, share) => (
            "Copying your library",
            [
                format!("To {}", path.display()),
                format!("{:.0}% done", share * 100.0),
                "Please leave Memories open. The old library stays where it is.".into(),
            ],
            Vec::new(),
        ),
    };
    let screen = Screen {
        heading,
        paragraphs: text
            .iter()
            .map(String::as_str)
            .chain(news)
            .filter(|text| !text.is_empty())
            .collect(),
        last: Vec::new(),
        buttons,
    };
    screen.draw(ui, inside)
}

impl<T> Screen<'_, T> {
    pub fn draw(self, ui: &mut Widgets, inside: Rect) -> Option<T> {
        let s = ui.scale;
        let width = (WIDTH * s).min(inside.w - 32.0 * s);
        let whole = inside;
        let last = self.last.iter();
        let last: Vec<String> = last
            .flat_map(|paragraph| wrap(ui.text, paragraph, LAST * s, width))
            .collect();
        let below = last.len() as f32 * LAST * s * LINE;
        // Everything else is above it.
        let inside = Rect::new(inside.x, inside.y, inside.w, inside.h - below - LAST * s);
        let row = (TARGET + 8.0) * s;
        let gap = 10.0 * s;
        // Two beside each other where there is room.
        let columns = if width >= 440.0 * s { 2 } else { 1 };
        let rows = self.buttons.len().div_ceil(columns);
        let buttons = rows as f32 * (row + gap);
        // Long texts and small windows: smaller letters, down to where they can still
        // be read.
        let mut scale = 1.0;
        let (lines, height) = loop {
            let size = SIZE * s * scale;
            let paragraphs = self.paragraphs.iter();
            let lines: Vec<Vec<String>> = paragraphs
                .map(|paragraph| wrap(ui.text, paragraph, size, width))
                .collect();
            let count: usize = lines.iter().map(Vec::len).sum();
            let text = count as f32 * size * LINE + lines.len() as f32 * 0.6 * size;
            let height = 1.8 * HEADING * s * scale + text + 1.2 * size + buttons;
            if height <= inside.h || scale < 0.75 {
                break (lines, height);
            }
            scale -= 0.05;
        };
        let mut y = inside.y + ((inside.h - height) * 0.45).max(0.0);
        let bottom = inside.y + inside.h - buttons;
        let center = inside.x + inside.w / 2.0;
        let line = |ui: &mut Widgets, text: &str, y: f32, size: f32, opacity: f32| {
            let wide = ui.text.width(text, size * s).min(width);
            // The buttons are more important than the end of a text that is too long.
            if y + size * s / 2.0 < bottom {
                ui.label(text, center - wide / 2.0, y, width + 1.0, size, opacity);
            }
        };
        let middle = y + 0.7 * HEADING * s * scale;
        line(ui, self.heading, middle, HEADING * scale, 1.0);
        y += 1.8 * HEADING * s * scale;
        let size = SIZE * scale;
        for paragraph in &lines {
            for text in paragraph {
                line(ui, text, y + size * s * LINE / 2.0, size, 0.8);
                y += size * s * LINE;
            }
            y += 0.6 * size * s;
        }
        y = (y + 1.2 * size * s).min(bottom);
        for (i, text) in last.iter().enumerate() {
            let wide = ui.text.width(text, LAST * s).min(width);
            let y = whole.y + whole.h - below + (i as f32 + 0.5) * LAST * s * LINE;
            ui.label(text, center - wide / 2.0, y, width + 1.0, LAST, 0.8);
        }
        let wide = ((width - gap * (columns - 1) as f32) / columns as f32).min(300.0 * s);
        let count = self.buttons.len();
        let mut answer = None;
        for (i, button) in self.buttons.into_iter().enumerate() {
            let line = i / columns;
            // The last line can be shorter, and is in the middle as well.
            let beside = (count - line * columns).min(columns) as f32;
            let left = center - (beside * (wide + gap) - gap) / 2.0;
            let x = left + (i % columns) as f32 * (wide + gap);
            let rect = Rect::new(x, y + line as f32 * (row + gap), wide, row);
            if ui.button(button.id, rect, button.icon, &button.label, button.main) {
                answer = Some(button.answer);
            }
        }
        answer
    }
}
