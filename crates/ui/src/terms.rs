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
    /// Such as `near:` or `camera:`, which tells where to look for the value behind it.
    Filter,
    /// Looks like one, but there is none with this name.
    Wrong,
    /// "or", "not" and "-", between terms.
    Link,
    Value,
}

/// Filters to suggest, and what they are for. Others can be typed as well.
pub const MEANINGS: [(&str, &str); 21] = [
    ("camera", "Filter: which camera"),
    ("lens", "Filter: which lens"),
    ("near", "Filter: around a place, such as near:paris,50km"),
    ("place", "Filter: which place"),
    ("city", "Filter: which city"),
    ("country", "Filter: which country"),
    ("keyword", "Filter: only keywords"),
    ("group", "Filter: only groups"),
    ("origin", "The folder that a photo was copied from"),
    ("folder", "Filter: which folder"),
    ("file", "Filter: name of the file"),
    ("text", "Filter: words that are written in photos"),
    ("note", "Filter: words in your notes"),
    ("caption", "Filter: words in captions"),
    ("status", "Filter: to edit, done, printed"),
    ("before", "Filter: taken before a date"),
    ("after", "Filter: taken after a date"),
    ("hour", "Filter: time of the day, such as hour:18..21"),
    ("stars", "Filter: how many stars"),
    ("import", "Filter: which import, such as import:last"),
    ("is", "Filter: picked, edited, portrait and more"),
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
        "is" | "flag" | "status" => Icon::Check,
        "mp" | "megapixels" | "mb" | "size" | "width" | "height" => Icon::ShowAll,
        "person" | "people" => Icon::Person,
        // Keywords, groups, colors, and what the user has added.
        _ => Icon::Tag,
    }
}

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
                '-' | '!' if at == word => {
                    cut(Piece::Link, at, end);
                    word = end;
                }
                c if !c.is_alphanumeric() => {
                    let before = text[..word].chars().next_back();
                    let alone = before.is_none_or(|c| c.is_whitespace() || c == '(');
                    if alone && ["or", "not"].contains(&own().as_str()) && c.is_whitespace() {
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

    /// The text with the first wrong filter replaced by the one that was probably meant, and
    /// the name of that.
    pub fn corrected(&self, text: &str) -> Option<(String, String)> {
        let mut at = 0;
        for (piece, part) in self.pieces(text) {
            if piece == Piece::Wrong {
                let typed = part.trim_end_matches(':').to_lowercase();
                let near = self.filters.iter().map(|name| (steps(&typed, name), name));
                let (steps, name) = near.min_by_key(|(steps, name)| (*steps, name.len()))?;
                let allowed = if typed.chars().count() < 5 { 1 } else { 2 };
                let new = format!("{}{name}:{}", &text[..at], &text[at + part.len()..]);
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
        let mut x = x;
        for (piece, part) in self.pieces(words) {
            let left = end - x;
            if left < 0.3 * big {
                break;
            }
            if piece == Piece::Filter {
                let name = part.trim_end_matches(':').to_lowercase();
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
        let or = own.eq_ignore_ascii_case("or") || own == "|" || own == ",";
        // "4 stars" and "not rome" are one term as well.
        let stars = ["star", "stars"].contains(&own.to_lowercase().as_str());
        let after = joins || or || stars || own.starts_with([',', '|']);
        joins = or || own.eq_ignore_ascii_case("not") || own.ends_with([',', '|']);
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
    fn words_that_tell_how_to_look_are_badges() {
        let terms = terms();
        let all = |text, wanted| -> Vec<&str> {
            let all = terms.pieces(text);
            assert_eq!(all.iter().map(|p| p.1).collect::<String>(), text);
            let fits = all.into_iter().filter(|(piece, _)| *piece == wanted);
            fits.map(|(_, own)| own).collect()
        };
        let badges = |text| all(text, Piece::Filter);
        assert_eq!(badges("near:paris,50km 2019"), ["near:"]);
        assert_eq!(
            badges("rome (Camera:sony or -lens:50mm)"),
            ["Camera:", "lens:"]
        );
        assert_eq!(badges("place:\"New: York\" is:"), ["place:", "is:"]);
        // A field of the user, and a mistake.
        assert_eq!(badges("person:anna camrea:sony"), ["person:"]);
        assert_eq!(
            all("person:anna camrea:sony 12:30", Piece::Wrong),
            ["camrea:"]
        );
        for text in ["12", ": \"a:b\" \"near:x\"", "", "ä:ö \"", "::", "near"] {
            assert!(badges(text).is_empty(), "{text}");
            assert!(all(text, Piece::Wrong).is_empty(), "{text}");
        }
        let links = |text| all(text, Piece::Link);
        assert_eq!(links("rome or -winter not cats"), ["or", "-", "not"]);
        assert!(links("orange knot x-ray \"a or b\" is:or").is_empty());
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

    #[test]
    fn any_text_is_drawn_and_taken_apart_without_losing_a_letter() {
        const PIECES: [&str; 26] = [
            "rome", "ä", "person:", "Person:", "camrea:", ":", "\"", "(", ")", "|", ",", "or",
            "not", "-", "!", " ", " ", "  ", "\t", "4", "stars", "★", "💚", "\u{200d}", "İ", "ﬁ",
        ];
        let terms = terms();
        let mut rng = memories_testkit::Rng(3);
        for _ in 0..50_000 {
            let count = rng.below(10);
            let text: String = (0..count)
                .map(|_| PIECES[rng.below(PIECES.len() as u64) as usize])
                .collect();
            let whole: String = terms.pieces(&text).iter().map(|piece| piece.1).collect();
            assert_eq!(whole, text);
            if let Some((new, name)) = terms.corrected(&text) {
                assert!(new.contains(&format!("{name}:")), "{text:?} {new:?}");
            }
            let parts = split(&text);
            assert!(parts.is_sorted_by(|a, b| a.end <= b.start), "{text:?}");
            let left = parts.iter().rev().fold(text.clone(), |mut left, part| {
                assert!(!part.is_empty() && !text[part.clone()].trim().is_empty());
                left.replace_range(part.clone(), "");
                left
            });
            assert!(left.trim().is_empty(), "{text:?}: {left:?}");
            // One term less each time, so that all can be taken away.
            let mut rest = text.clone();
            for _ in 0..=count {
                match split(&rest).first() {
                    Some(first) => {
                        let less = without(&rest, first);
                        assert!(less.len() < rest.len(), "{rest:?}");
                        rest = less;
                    }
                    None => break,
                }
            }
            assert!(split(&rest).is_empty(), "{text:?}: {rest:?}");
        }
    }
}
