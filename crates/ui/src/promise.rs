//! What the author promises to a new user, before the setup of the library. The text is in
//! `promise.txt`.

use crate::text::Style;
use crate::theme::alpha;
use crate::widgets::{Id, Widgets, TARGET};
use crate::Rect;

const TEXT: &str = include_str!("promise.txt");

pub const NEXT: Id = 904;

/// Logical pixels.
const WIDTH: f32 = 640.0;
const HEADING: f32 = 28.0;
const SIZE: f32 = 16.0;
const LINE: f32 = 1.45;
/// Letters get this much smaller at most. What does not fit then is on another page.
const SMALLEST: f32 = 0.8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Text,
    /// A small heading.
    Title,
    /// Of a list.
    Point,
}

type Words = Vec<(String, bool)>;

/// The heading, and the paragraphs with their words, `true` for bold ones.
fn parts(text: &str) -> (&str, Vec<(Kind, Words)>) {
    let lines = text.lines().map(str::trim);
    let mut lines = lines.filter(|line| !line.is_empty() && !line.starts_with('#'));
    let heading = lines.next().unwrap_or("");
    let part = |line: &str| {
        let (kind, line) = match line.strip_prefix("* ") {
            Some(point) => (Kind::Point, point),
            None if line.ends_with(':') && line.len() < 40 => (Kind::Title, line),
            None => (Kind::Text, line),
        };
        let mut words = Vec::new();
        for (i, some) in line.split("**").enumerate() {
            let bold = i % 2 == 1 || kind == Kind::Title;
            words.extend(some.split_whitespace().map(|word| (word.to_owned(), bold)));
        }
        (kind, words)
    };
    (heading, lines.map(part).collect())
}

fn style(bold: bool) -> Style {
    match bold {
        true => Style::Bold,
        false => Style::Regular,
    }
}

/// A line that is ready: from the left, and with room above it. In pixels.
struct Line {
    words: Words,
    kind: Kind,
    first: bool,
}

fn lines(ui: &mut Widgets, all: &[(Kind, Words)], size: f32, width: f32) -> Vec<Line> {
    let mut out: Vec<Line> = Vec::new();
    for (kind, words) in all {
        let width = width - indent(*kind, size);
        let space = ui.text.width(" ", size);
        let mut used = f32::MAX;
        for (first, word) in words.iter().enumerate() {
            let wide = ui.text.styled_width(&word.0, size, style(word.1));
            if used + space + wide > width {
                out.push(Line {
                    words: Vec::new(),
                    kind: *kind,
                    first: first == 0,
                });
                used = -space;
            }
            used += space + wide;
            if let Some(line) = out.last_mut() {
                line.words.push(word.clone());
            }
        }
    }
    out
}

fn indent(kind: Kind, size: f32) -> f32 {
    match kind {
        Kind::Point => 1.4 * size,
        _ => 0.0,
    }
}

/// Draws a page. Returns whether the user has read the last one.
pub fn draw(ui: &mut Widgets, inside: Rect, page: &mut usize) -> bool {
    let s = ui.scale;
    let width = (WIDTH * s).min(inside.w - 32.0 * s);
    let (heading, all) = parts(TEXT);
    let button = (TARGET + 8.0) * s;
    let below = button + 28.0 * s;
    let title = 1.9 * HEADING * s;
    let room = (inside.h - title - below).max(SIZE * s * LINE);
    let mut scale = 1.0;
    let (pages, size) = loop {
        let size = SIZE * s * scale;
        let lines = lines(ui, &all, size, width);
        // Each with the room above it, if it begins a paragraph.
        let high = |line: &Line, top: bool| {
            let above = if line.first && !top { 0.55 } else { 0.0 };
            (LINE + above) * size
        };
        let mut pages: Vec<Vec<(f32, Line)>> = vec![Vec::new()];
        let mut y = 0.0;
        for line in lines {
            let mut step = high(&line, y == 0.0);
            if y + step > room && y > 0.0 {
                pages.push(Vec::new());
                y = 0.0;
                step = high(&line, true);
            }
            y += step;
            if let Some(page) = pages.last_mut() {
                page.push((y - LINE * size / 2.0, line));
            }
        }
        if pages.len() == 1 || scale <= SMALLEST {
            break (pages, size);
        }
        scale -= 0.05;
    };
    // The window can have become larger.
    *page = (*page).min(pages.len() - 1);
    let text = pages[*page].last().map_or(0.0, |(y, _)| y + size);
    let top = inside.y + ((inside.h - title - text - below) * 0.4).max(0.0);
    let left = inside.x + (inside.w - width) / 2.0;
    let ink = ui.theme.ink;
    let wide = ui.text.styled_width(heading, HEADING * s, Style::Bold);
    let at = [
        inside.x + (inside.w - wide.min(width)) / 2.0,
        top + title * 0.45,
    ];
    ui.text
        .draw_styled(ui.shapes, heading, at, HEADING * s, ink, Style::Bold, false);
    for (y, line) in &pages[*page] {
        let y = top + title + y;
        let mut x = left + indent(line.kind, size);
        if line.kind == Kind::Point && line.first {
            let at = [left + 0.6 * size, y];
            ui.shapes
                .circle(at, 0.17 * size, ui.theme.accent, 0.0, ui.theme.accent);
        }
        let space = ui.text.width(" ", size);
        for (word, bold) in &line.words {
            let ink = if *bold { ink } else { alpha(ink, 0.86) };
            let style = style(*bold);
            ui.text
                .draw_styled(ui.shapes, word, [x, y], size, ink, style, false);
            x += ui.text.styled_width(word, size, style) + space;
        }
    }
    let wide = (220.0 * s).min(width);
    let y = (top + title + text + 20.0 * s).min(inside.y + inside.h - button);
    let rect = Rect::new(inside.x + (inside.w - wide) / 2.0, y, wide, button);
    let last = *page + 1 == pages.len();
    if ui.button(NEXT, rect, None, "Next", true) {
        *page += 1;
        return last;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_promise_has_its_parts() {
        let (heading, all) = parts(TEXT);
        assert_eq!(heading, "Welcome to Memories");
        let kinds: Vec<Kind> = all.iter().map(|(kind, _)| *kind).collect();
        use Kind::*;
        assert_eq!(kinds, [Text, Title, Text, Text, Text, Point, Point]);
        let bold: Vec<&str> = all
            .iter()
            .flat_map(|(_, words)| words)
            .filter(|(_, bold)| *bold)
            .map(|(word, _)| &**word)
            .collect();
        let expected = "My Promise to You: NEVER NEVER DOWNLOAD ONLY";
        assert_eq!(bold.join(" "), expected);
        assert!(all.iter().all(|(_, words)| !words.is_empty()));
    }
}
