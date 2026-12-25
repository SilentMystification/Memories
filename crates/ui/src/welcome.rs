//! What a new user sees before there are any photos, and anyone who opens it from
//! the debug section of the settings. The text is in
//! `welcome.txt`.

use crate::icons::Icon;
use crate::text::Text;
use crate::widgets::{Id, Widgets, TARGET};
use crate::Rect;

const TEXT: &str = include_str!("welcome.txt");

/// Logical pixels.
const WIDTH: f32 = 560.0;
const HEADING: f32 = 28.0;
const SIZE: f32 = 16.0;
/// Letters at the bottom of the screen.
const LAST: f32 = 14.0;
const LINE: f32 = 1.45;

pub const FOLDER: Id = 903;
pub const IMPORT: Id = 905;
pub const DONE: Id = 906;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    Folder,
    Import,
    /// Only if something is set up already.
    Done,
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

/// Returns what was tapped. `import` is whether photos can be copied here. `known`
/// has a line for everything that is set up, or nothing for a new user.
pub fn draw(ui: &mut Widgets, inside: Rect, import: bool, known: &[String]) -> Option<Start> {
    let s = ui.scale;
    let (heading, mut paragraphs, last) = parts(TEXT);
    paragraphs.extend(known.iter().map(String::as_str));
    let width = (WIDTH * s).min(inside.w - 32.0 * s);
    let whole = inside;
    let last: Vec<String> = last
        .iter()
        .flat_map(|paragraph| wrap(ui.text, paragraph, LAST * s, width))
        .collect();
    let below = last.len() as f32 * LAST * s * LINE;
    // Everything else is above it.
    let inside = Rect::new(inside.x, inside.y, inside.w, inside.h - below - LAST * s);
    let row = (TARGET + 8.0) * s;
    let gap = 10.0 * s;
    let beside = import && width >= 440.0 * s;
    let done = !known.is_empty();
    let rows = if import && !beside { 2.0 } else { 1.0 } + done as u32 as f32;
    let buttons = rows * (row + gap);
    // Long texts and small windows: smaller letters, down to where they can still
    // be read.
    let mut scale = 1.0;
    let (lines, height) = loop {
        let size = SIZE * s * scale;
        let lines: Vec<Vec<String>> = paragraphs
            .iter()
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
    line(
        ui,
        heading,
        y + 0.7 * HEADING * s * scale,
        HEADING * scale,
        1.0,
    );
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
    let wide = if beside { (width - gap) / 2.0 } else { width };
    let wide = wide.min(300.0 * s);
    let left = if beside {
        center - wide - gap / 2.0
    } else {
        center - wide / 2.0
    };
    let mut start = None;
    let folder = Rect::new(left, y, wide, row);
    let icon = Some(Icon::AddFolder);
    if ui.button(FOLDER, folder, icon, "Choose a photo folder", true) {
        start = Some(Start::Folder);
    }
    if import {
        let rect = if beside {
            Rect::new(left + wide + gap, y, wide, row)
        } else {
            Rect::new(left, y + row + gap, wide, row)
        };
        if ui.button(IMPORT, rect, None, "Import photos…", false) {
            start = Some(Start::Import);
        }
    }
    if done {
        let y = y + (rows - 1.0) * (row + gap);
        let rect = Rect::new(center - wide / 2.0, y, wide, row);
        if ui.button(DONE, rect, None, "Done", false) {
            start = Some(Start::Done);
        }
    }
    start
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_text_has_a_heading_and_paragraphs() {
        let text = "# a comment\n\nHello\n  One. \n# no\n! Last.\n\nTwo.\n";
        assert_eq!(parts(text), ("Hello", vec!["One.", "Two."], vec!["Last."]));
        assert_eq!(parts(""), ("", vec![], vec![]));
        assert!(!parts(TEXT).0.is_empty(), "welcome.txt has no heading");
        assert!(parts(TEXT).2[0].contains("fast disk"));
    }
}
