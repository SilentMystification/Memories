//! Draws what is searched for, everywhere in the same way: filters such as `camera:` as badges
//! with a color and an icon of their own, their values as text, and words between terms
//! fainter. A filter that does not exist has a wavy line below it.

use crate::badges;
use crate::icons::{self, Icon};
use crate::text::Text;
use crate::theme::{alpha, readable_on, Color, LABELS};
use crate::widgets::Widgets;
use crate::Rect;
use memories_engine::{search_filters, Fields};
use std::collections::HashMap;
use std::ops::Range;

/// Logical pixels: beside the letters of a badge, and between it and its value.
const PADDING: f32 = 6.0;
const GAP: f32 = 3.0;

/// What a part of a search is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece {
    /// Such as `near:`, `camera:` or `person(`, which tells where to look for the value behind it.
    Filter,
    /// Looks like one, but there is none with this name.
    Wrong,
    /// "or", "not" and "-", between terms, and brackets.
    Link,
    Value,
}

/// Filters to suggest, and what they are for. Others can be typed as well.
pub const MEANINGS: [(&str, &str); 24] = [
    ("camera", "Category: which camera"),
    ("lens", "Category: which lens"),
    ("near", "Category: around a place, such as near:paris,50km"),
    ("place", "Category: which place"),
    ("city", "Category: which city"),
    ("country", "Category: which country"),
    ("tag", "Category: only tags"),
    ("group", "Category: only groups"),
    ("origin", "The folder that a photo was copied from"),
    ("folder", "Category: which folder"),
    ("file", "Category: name of the file"),
    ("text", "Category: words that are written in photos"),
    (
        "has",
        "Category: what there is, such as has(person), or !has(location)",
    ),
    ("note", "Category: words in your notes"),
    ("caption", "Category: words in captions"),
    ("status", "Category: to edit, done, printed"),
    ("before", "Category: taken before a date"),
    ("after", "Category: taken after a date"),
    ("hour", "Category: time of the day, such as hour:18..21"),
    ("stars", "Category: how many stars"),
    (
        "resolution",
        "Category: size in pixels, such as resolution:1920x1080 or resolution>=4k",
    ),
    ("color", "Category: which color label, such as color:red"),
    ("import", "Category: which import, such as import:last"),
    ("is", "Category: picked, edited, portrait and more"),
];

/// A small picture for what a filter is about.
fn icon(filter: &str) -> Icon {
    match filter {
        "near" | "place" | "places" | "location" | "town" | "city" | "state" | "country"
        | "continent" => Icon::Pin,
        "date" | "taken" | "year" | "before" | "until" | "after" | "since" | "from" | "hour"
        | "time" => Icon::Clock,
        "camera" | "device" => Icon::Camera,
        "lens" => Icon::Lens,
        "folder" | "origin" | "file" | "path" | "import" | "imported" | "imports" => Icon::Folder,
        "note" | "notes" | "caption" | "title" | "text" | "says" | "shows" => Icon::Note,
        "stars" | "star" | "rating" => Icon::Star,
        "has" => Icon::Check,
        "is" | "flag" | "status" => Icon::Check,
        "mp" | "megapixels" | "mb" | "size" | "width" | "height" | "resolution" | "res" => {
            Icon::ShowAll
        }
        "person" | "people" => Icon::Person,
        // Keywords, groups, colors, and what the user has added.
        _ => Icon::Tag,
    }
}

/// A part of a search that belongs together: a filter with its value, or a bracket with
/// everything inside of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub range: Range<usize>,
    /// 1 for the innermost ones, and more for those around them.
    pub level: usize,
    /// It is turned around.
    pub not: bool,
    pub filter: Option<String>,
}

/// Logical pixels that a block takes at most. More are drawn as high as this.
const HIGHEST: f32 = 44.0;

/// How to draw searches in this library.
pub struct Terms {
    filters: Vec<String>,
    colors: HashMap<String, Color>,
}

impl Terms {
    pub fn new(known: &Fields) -> Self {
        Self {
            filters: search_filters(known),
            colors: badges::colors(known),
        }
    }

    /// The parts of a search. Together they are the whole text.
    pub fn pieces<'a>(&self, text: &'a str) -> Vec<(Piece, &'a str)> {
        let mut out: Vec<(Piece, &str)> = Vec::new();
        let mut from = 0;
        let mut cut = |piece, start: usize, end: usize| {
            if from < start {
                out.push((Piece::Value, &text[from..start]));
            }
            if start < end {
                out.push((piece, &text[start..end]));
            }
            from = end;
        };
        let (mut word, mut quoted) = (0, false);
        for (at, c) in text.char_indices().chain([(text.len(), ' ')]) {
            let end = (at + c.len_utf8()).min(text.len());
            let own = || text[word..at].to_lowercase();
            match c {
                '"' => (quoted, word) = (!quoted, end),
                _ if quoted => {}
                ':' => {
                    let own = own();
                    if self.filters.contains(&own) {
                        cut(Piece::Filter, word, end);
                    } else if own.chars().count() > 1 && own.chars().all(char::is_alphabetic) {
                        cut(Piece::Wrong, word, end);
                    }
                    word = end;
                }
                '(' => {
                    let own = own();
                    if self.filters.contains(&own) {
                        cut(Piece::Filter, word, end);
                    } else {
                        let is_word =
                            own.chars().count() > 1 && own.chars().all(char::is_alphabetic);
                        if is_word && !["or", "xor", "and", "not"].contains(&own.as_str()) {
                            cut(Piece::Wrong, word, at);
                        }
                        cut(Piece::Link, at, end);
                    }
                    word = end;
                }
                ')' => {
                    cut(Piece::Link, at, end);
                    word = end;
                }
                '-' | '!' if at == word => {
                    cut(Piece::Link, at, end);
                    word = end;
                }
                c if !c.is_alphanumeric() => {
                    let before = text[..word].chars().next_back();
                    let alone = before.is_none_or(|c| c.is_whitespace() || c == '(');
                    if alone && ["or", "xor", "not"].contains(&own().as_str()) && c.is_whitespace()
                    {
                        cut(Piece::Link, word, at);
                    }
                    word = end;
                }
                _ => {}
            }
        }
        cut(Piece::Value, text.len(), text.len());
        out
    }

    /// The first word before a colon that is no category.
    pub fn unknown<'a>(&self, text: &'a str) -> Option<&'a str> {
        let mut pieces = self.pieces(text).into_iter();
        let (_, word) = pieces.find(|(piece, _)| *piece == Piece::Wrong)?;
        Some(word.trim_end_matches([':', '(']))
    }

    /// The text with the first wrong filter replaced by the one that was probably meant, and
    /// the name of that.
    pub fn corrected(&self, text: &str) -> Option<(String, String)> {
        let mut at = 0;
        for (piece, part) in self.pieces(text) {
            if piece == Piece::Wrong {
                let sign = &part[part.trim_end_matches(':').len()..];
                let typed = part.trim_end_matches(':').to_lowercase();
                let near = self.filters.iter().map(|name| (steps(&typed, name), name));
                let (steps, name) = near.min_by_key(|(steps, name)| (*steps, name.len()))?;
                let allowed = if typed.chars().count() < 5 { 1 } else { 2 };
                let new = format!("{}{name}{sign}{}", &text[..at], &text[at + part.len()..]);
                return (steps <= allowed).then(|| (new, name.clone()));
            }
            at += part.len();
        }
        None
    }

    /// How much wider the badges make a text, in logical pixels, for letters of this size.
    fn extra(&self, text: &str, size: f32) -> f32 {
        let pieces = self.pieces(text);
        let badges = pieces.iter().filter(|(piece, _)| *piece == Piece::Filter);
        badges.count() as f32 * badge(size)
    }

    /// Both in pixels of the screen.
    pub fn width(&self, text: &mut Text, words: &str, size: f32, scale: f32) -> f32 {
        text.width(words, size) + self.extra(words, size / scale) * scale
    }

    /// Frames behind filters with their values and behind brackets, one inside of the other, so
    /// that it can be seen what belongs together.
    fn draw_blocks(&self, ui: &mut Widgets, words: &str, [x, y]: [f32; 2], size: f32, end: f32) {
        let s = ui.scale;
        for block in self.blocks(words) {
            let mut place = |at: usize| x + self.width(ui.text, &words[..at], size * s, s);
            let (from, to) = (place(block.range.start), place(block.range.end));
            // So that the line is beside a "!" and not on it.
            let out = (1.0 + block.level as f32 + block.not as u32 as f32) * s;
            let (from, to) = (from - out, (to + out).min(end));
            if from >= end {
                continue;
            }
            let high = ((1.6 * size).min(28.0) + 5.0 * block.level as f32).min(HIGHEST) * s;
            let color = block.filter.as_ref().and_then(|name| self.colors.get(name));
            let color = color.copied().unwrap_or(ui.theme.ink);
            let (line, wide) = match block.not {
                true => (LABELS[0], 2.0 * s),
                false => (alpha(color, 0.6), 1.2 * s),
            };
            let rect = Rect::new(from, y - high / 2.0, to - from, high);
            let round = (0.45 * size + 1.5 * block.level as f32) * s;
            ui.shapes
                .bordered(rect, round, alpha(color, 0.12), wide, line);
        }
    }

    /// The blocks that a search is made of, those outside before what is in them.
    pub fn blocks(&self, text: &str) -> Vec<Block> {
        /// A bracket that is not closed yet.
        struct Open {
            term: Term,
            level: usize,
            /// What was found before it, and is not inside of it.
            before: usize,
        }
        #[derive(Clone, Default)]
        struct Term {
            start: Option<usize>,
            not: bool,
            filter: Option<String>,
        }
        let mut out: Vec<Block> = Vec::new();
        let mut open: Vec<Open> = Vec::new();
        let mut term = Term::default();
        // How deep the blocks beside the current place go.
        let mut deep = 0;
        let mut at = 0;
        let end = |term: &mut Term, to: usize, deep: &mut usize, out: &mut Vec<Block>| {
            let term = std::mem::take(term);
            if let Some(start) = term.start.filter(|_| term.not || term.filter.is_some()) {
                *deep = (*deep).max(1);
                out.push(Block {
                    range: start..to,
                    level: 1,
                    not: term.not,
                    filter: term.filter,
                });
            }
        };
        let close = |open: &mut Vec<Open>, to: usize, deep: &mut usize, out: &mut Vec<Block>| {
            let Some(own) = open.pop() else { return };
            let level = *deep + 1;
            *deep = own.level.max(level);
            let block = Block {
                range: own.term.start.unwrap_or(to)..to,
                level,
                not: own.term.not,
                filter: own.term.filter,
            };
            // Drawn first, because it is behind the others.
            out.insert(own.before, block);
        };
        let mut quoted = false;
        for (piece, part) in self.pieces(text) {
            let from = at;
            at += part.len();
            match piece {
                Piece::Filter if part.ends_with('(') => {
                    let name = part.trim_end_matches(['(', ':']).to_lowercase();
                    term.start.get_or_insert(from);
                    term.filter = Some(name);
                    let before = out.len();
                    let own = std::mem::take(&mut term);
                    open.push(Open {
                        term: own,
                        level: std::mem::take(&mut deep),
                        before,
                    });
                }
                Piece::Link if part == "(" => {
                    term.start.get_or_insert(from);
                    let before = out.len();
                    let own = std::mem::take(&mut term);
                    open.push(Open {
                        term: own,
                        level: std::mem::take(&mut deep),
                        before,
                    });
                }
                Piece::Link if part == ")" => {
                    end(&mut term, from, &mut deep, &mut out);
                    close(&mut open, at, &mut deep, &mut out);
                }
                Piece::Link if is_either(part) => {
                    end(&mut term, from, &mut deep, &mut out);
                }
                // "not", "-" and "!" belong to what comes next.
                Piece::Link => {
                    term.start.get_or_insert(from);
                    term.not = !term.not;
                }
                Piece::Filter => {
                    term.start.get_or_insert(from);
                    term.filter = Some(part.trim_end_matches(':').to_lowercase());
                }
                Piece::Wrong | Piece::Value => {
                    let mut has_word = false;
                    for (i, c) in part.char_indices() {
                        // "&&" and "^^", but not the "&" of a name.
                        let twice = |c: char| {
                            let [before, after] = [&part[..i], &part[i + c.len_utf8()..]];
                            matches!(c, '&' | '^') && (before.ends_with(c) || after.starts_with(c))
                        };
                        let ends = c.is_whitespace() || c == ',' || c == '|' || twice(c);
                        let ends = !quoted && ends;
                        quoted ^= c == '"';
                        if ends {
                            // The space behind "not" is no end.
                            if has_word || term.filter.is_some() {
                                end(&mut term, from + i, &mut deep, &mut out);
                            }
                            has_word = false;
                        } else {
                            has_word = true;
                            term.start.get_or_insert(from + i);
                        }
                    }
                }
            }
        }
        // While it is still being typed.
        end(&mut term, text.len(), &mut deep, &mut out);
        while !open.is_empty() {
            close(&mut open, text.len(), &mut deep, &mut out);
        }
        out
    }

    /// Draws it from the left, `y` being its middle, and returns where it ends. What does not
    /// fit into `room` is left out. `size` is in logical pixels.
    pub fn draw(
        &self,
        ui: &mut Widgets,
        words: &str,
        [x, y]: [f32; 2],
        size: f32,
        room: f32,
    ) -> f32 {
        let s = ui.scale;
        let big = size * s;
        let ink = ui.theme.ink;
        let end = x + room;
        self.draw_blocks(ui, words, [x, y], size, end);
        let mut x = x;
        for (piece, part) in self.pieces(words) {
            let left = end - x;
            if left < 0.3 * big {
                break;
            }
            if piece == Piece::Filter {
                let name = part.trim_end_matches([':', '(']).to_lowercase();
                let color = self.colors.get(&name).copied().unwrap_or(ui.theme.accent);
                let ink = readable_on(color);
                let wide = ui.text.width(part, big) + (badge(size) - GAP) * s;
                if wide > left {
                    break;
                }
                let high = (1.6 * size).min(28.0) * s;
                let back = Rect::new(x, y - high / 2.0, wide, high);
                ui.shapes.rounded(back, 0.45 * big, color);
                let at = [x + (PADDING + size * 0.42) * s, y];
                icons::draw(ui.shapes, icon(&name), at, size * 0.40 * s, 0.0, ink);
                let start = x + (PADDING + size * 1.05) * s;
                ui.text.draw(ui.shapes, part, start, y, big, ink);
                x += wide + GAP * s;
                continue;
            }
            let shown = ui.text.fitted(part, big, left);
            let ink = match piece {
                Piece::Link => alpha(ink, 0.6),
                _ => ink,
            };
            ui.text.draw(ui.shapes, &shown, x, y, big, ink);
            let wide = ui.text.width(&shown, big);
            if piece == Piece::Wrong {
                wave(ui, x, y + 0.72 * big, wide);
            }
            x += wide;
        }
        x
    }
}

/// What a badge needs besides its letters, in logical pixels.
fn badge(size: f32) -> f32 {
    2.0 * PADDING + size * 1.05 + GAP
}

/// As other programs mark words that are written wrong.
fn wave(ui: &mut Widgets, x: f32, y: f32, wide: f32) {
    let s = ui.scale;
    let step = 3.0 * s;
    let mut from = [x, y];
    for i in 1..=(wide / step) as usize {
        let up = if i % 2 == 0 { 0.0 } else { 2.5 * s };
        let to = [x + i as f32 * step, y + up];
        ui.shapes.line(from, to, 1.5 * s, LABELS[0]);
        from = to;
    }
}

/// Letters to change, add or take away between two words.
fn steps(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let a: Vec<char> = a.chars().collect();
    let mut before: Vec<usize> = Vec::new();
    let mut last: Vec<usize> = (0..=b.len()).collect();
    for i in 0..a.len() {
        let mut now = vec![i + 1];
        for j in 0..b.len() {
            let mut best = last[j] + (a[i] != b[j]) as usize;
            best = best.min(last[j + 1] + 1).min(now[j] + 1);
            // Two that changed places are one mistake.
            if i > 0 && j > 0 && a[i] == b[j - 1] && a[i - 1] == b[j] {
                best = best.min(before[j - 1] + 1);
            }
            now.push(best);
        }
        before = std::mem::replace(&mut last, now);
    }
    last[b.len()]
}

/// Whether a word of a search says that not all has to fit: "or", or a sign for it.
pub(crate) fn is_either(word: &str) -> bool {
    ["or", "xor"]
        .iter()
        .any(|own| word.eq_ignore_ascii_case(own))
        || word.contains('|')
        || word.contains("^^")
        || word.ends_with(',')
}

/// Where the terms of a search are that can be taken away one by one. Those with an "or"
/// between them, and what is in brackets, are one.
pub fn split(text: &str) -> Vec<Range<usize>> {
    let mut words: Vec<Range<usize>> = Vec::new();
    let (mut quoted, mut depth, mut from) = (false, 0usize, None);
    for (at, c) in text.char_indices().chain([(text.len(), ' ')]) {
        match c {
            '"' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted => depth = depth.saturating_sub(1),
            _ => {}
        }
        let inside = (quoted || depth > 0) && at < text.len();
        match from {
            Some(start) if c.is_whitespace() && !inside => {
                words.push(start..at);
                from = None;
            }
            None if !c.is_whitespace() => from = Some(at),
            _ => {}
        }
    }
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut joins = false;
    for word in words {
        let own = &text[word.clone()];
        let signs = [",", "|", "||", "^^"].contains(&own);
        let or = signs || ["or", "xor"].contains(&own.to_lowercase().as_str());
        // "4 stars" and "not rome" are one term as well.
        let stars = ["star", "stars"].contains(&own.to_lowercase().as_str());
        // "&&" goes with what is before it.
        let after = joins || or || stars || own == "&&" || own.starts_with([',', '|', '^']);
        joins = or || own.eq_ignore_ascii_case("not") || own.ends_with([',', '|', '^']);
        match out.last_mut().filter(|_| after) {
            Some(last) => last.end = word.end,
            None => out.push(word),
        }
    }
    out
}

/// The text without one of its terms.
pub fn without(text: &str, term: &Range<usize>) -> String {
    let left = [&text[..term.start], &text[term.end..]].map(str::trim);
    left.join(" ").trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_engine::Field;

    fn terms() -> Terms {
        let field = |id, name: &str| Field {
            id,
            name: name.into(),
            exclusive: false,
        };
        Terms::new(&Fields {
            fields: vec![field(1, "Group"), field(4, "Person")],
            values: Vec::new(),
        })
    }

    #[test]
    fn a_wrong_filter_is_corrected() {
        let terms = terms();
        let right = |text: &str| terms.corrected(text).map(|(text, _)| text);
        let expected = Some("rome camera:sony 2023".to_owned());
        assert_eq!(right("rome camrea:sony 2023"), expected);
        assert_eq!(right("persn:anna").as_deref(), Some("person:anna"));
        assert_eq!(right("camera:sony"), None);
        assert_eq!(right("whatever:sony"), None);
    }

    #[test]
    fn blocks_show_what_is_inside_of_what() {
        let terms = terms();
        let blocks = |text: &str| -> Vec<(String, usize, bool)> {
            let all = terms.blocks(text).into_iter();
            all.map(|block| (text[block.range].to_owned(), block.level, block.not))
                .collect()
        };
        let one = |text: &str, level, not| (text.to_owned(), level, not);
        assert!(blocks("rome or berlin 2019").is_empty());
        assert_eq!(
            blocks("!has(person) person:\"Anna May\" rome not city:x"),
            [
                one("!has(person)", 1, true),
                one("person:\"Anna May\"", 1, false),
                one("not city:x", 1, true),
            ]
        );
        assert_eq!(
            blocks("!(person(anna or bert) or (is:video -rome)) 2019"),
            [
                one("!(person(anna or bert) or (is:video -rome))", 3, true),
                one("person(anna or bert)", 1, false),
                one("(is:video -rome)", 2, false),
                one("is:video", 1, false),
                one("-rome", 1, true),
            ]
        );
        // Whatever is typed, also when it is not finished.
        assert_eq!(blocks("person(ann"), [one("person(ann", 1, false)]);
        for text in [
            ")(", "((", "!", "not (", "ä(ö", "\"(", "has(", "!!x", ")))", "a:(b",
        ] {
            for block in terms.blocks(text) {
                assert!(text.get(block.range).is_some(), "{text}");
            }
        }
        assert_eq!(terms.corrected("persn(anna)").unwrap().0, "person(anna)");
    }

    #[test]
    fn terms_are_taken_away_one_by_one() {
        let all = |text: &str| -> Vec<String> {
            let parts = split(text).into_iter();
            parts.map(|part| text[part].to_owned()).collect()
        };
        let text = " rome camera:\"Canon EOS\"  (a or b) 4 stars -x cats or dogs, fish not y ";
        assert_eq!(
            all(text),
            [
                "rome",
                "camera:\"Canon EOS\"",
                "(a or b)",
                "4 stars",
                "-x",
                "cats or dogs, fish",
                "not y"
            ]
        );
        assert_eq!(all("\"open (and"), ["\"open (and"]);
        assert_eq!(all("a || b && c ^^ d e"), ["a || b &&", "c ^^ d", "e"]);
        assert!(all("  ").is_empty());
        let parts = split(text);
        assert!(!without(text, &parts[1]).contains("Canon"));
        assert_eq!(without("rome 2023", &(0..4)), "2023");
        assert_eq!(without("rome", &(0..4)), "");
        // Whatever is typed, nothing is lost between them but spaces.
        for text in [")(", "\"\"", "a,,b", "((((", "ä ö or", "or", "not", ", ,"] {
            let mut left = text.to_owned();
            for part in split(text).iter().rev() {
                left.replace_range(part.clone(), "");
            }
            assert!(left.trim().is_empty(), "{text}: {left}");
        }
    }
}
