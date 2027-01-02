//! Finds photos by words: `rome 2019..2022 ★★★★ (iphone or canon) -rejected`.
//!
//! - Words next to each other all have to fit. `or` or a comma, `not` or a minus, and brackets
//!   work as expected. `xor` is one or the other, but not both. Several words in quotes belong
//!   together. Programmers can write `&&`, `||`, `^^`, `!`, `==` and `!=`, see [`shorthand`].
//! - A word fits the beginning of a word in the name of a group, keyword, color, camera,
//!   folder or place, and file names if it has a digit in it. If nothing fits, names with
//!   one or two wrong letters do. `camera:`, `folder:`, `file:`, `place:` and the name of any
//!   field of the user, such as `keyword:`, look only there.
//! - Dates: `2023`, `2023-05`, `2023-05-17`, `may`, `monday`, `weekend`, ranges such as
//!   `2019..2022-05`, `before:2020`, `after:2020-05`, and `hour:18..21`.
//! - Numbers: `stars`, `mp` (megapixels), `mb`, `width` and `height` with `:`, `>`, `<`,
//!   `>=`, `<=` or a range. `resolution:1920x1080` in either direction, `resolution:4k`, and
//!   `resolution>=1920x1080` for at least so many pixels. `★★★` means exactly so many, and `stars>=3` at least.
//! - `near:rome` is within 30 km, and `near:rome,100` within 100 km.
//! - `import:12`, `import:12..14`, `import:last`, `import:none` for photos from before imports
//!   were counted, and a date such as `import:2026-12` for when they came.
//! - `person:`, `location:`, `device:` and so on without a value are photos that have one, also
//!   with a field of the user. `!person:` are those that have none.
//!   What was asked for like this is also what the photos are grouped by, see [`asked`].
//! - The same with brackets: `has(person)` and `has:person` are `person:`, and `person(anna or bert)` looks for
//!   everything inside of them there.
//! - `is:` one of [`IS`]. `on this day` is the same as `is:onthisday`.

use crate::habits::{Habit, Habits};
use crate::reading::{self, folded};
use crate::things::Facts;
use crate::travel::Located;
use memories_catalog::{fields, Condition, Fields, NO_DATE, NO_LOCATION};
use memories_cluster::{Criterion, Level};
pub(crate) use memories_core::date::days;
use memories_core::FolderId;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

/// Gives the paths of all photos. Reads the disk, so only if they are needed.
pub(crate) type Files<'a> = &'a dyn Fn() -> memories_catalog::Paths;

pub const IS: [&str; 19] = [
    "written",
    "noted",
    "captioned",
    "picked",
    "rejected",
    "unrated",
    "untagged",
    "ungrouped",
    "portrait",
    "landscape",
    "panorama",
    "video",
    "photo",
    "damaged",
    "unlocated",
    "guessed",
    "undated",
    "edited",
    "onthisday",
];

/// Filters for what is written in photos.
const TEXT: [&str; 2] = ["text", "says"];

/// More brackets than this inside each other are ignored.
const DEEPEST: usize = 20;
/// More words than this are ignored. Each needs a look at every photo.
const MOST_TERMS: usize = 40;
/// Values suggested for the last word. The list of them can be scrolled.
const MOST_HINTS: usize = 60;
const NEAR_KM: f64 = 30.0;
const DAY: i64 = 86_400;

#[derive(Clone, Debug, PartialEq)]
enum Query {
    All(Vec<Query>),
    Any(Vec<Query>),
    /// An odd number of them, which is one of two.
    Xor(Vec<Query>),
    Not(Box<Query>),
    Term(Term),
}

#[derive(Clone, Debug, PartialEq)]
enum Term {
    Word(Word),
    /// From the first to the second, both included.
    Number(Number, f64, f64),
    /// Seconds since 1970, without the second one.
    Taken(i64, i64),
    /// 0 is Monday.
    Weekdays(Vec<i64>),
    Near(String, f64),
    Is(&'static str),
    Import(Imported),
    /// What the photo shows, according to a model.
    Shows(String),
    /// A filter without a value: photos that have any.
    Has(String),
}

/// Which photos came into the library.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Imported {
    Last,
    None,
    /// By number, both included.
    Numbers(f64, f64),
    /// When, without the second one.
    Between(i64, i64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Number {
    Stars,
    Megapixels,
    Megabytes,
    Width,
    Height,
    /// Of the longer side.
    Longer,
    /// All of them.
    Pixels,
    Hour,
}

#[derive(Clone, Debug, PartialEq)]
struct Word {
    /// Lower case, without accents.
    text: String,
    /// In quotes: fits anywhere.
    phrase: bool,
    /// Where to look. Empty for everywhere.
    scope: String,
    /// It can be a date as well.
    taken: Option<(i64, i64)>,
    /// From 0, in any year.
    month: Option<i64>,
}

/// Letters as people type them who do not have the accents.
pub(crate) fn plain(text: &str) -> String {
    plain_letters(text).collect()
}

/// The same without a new text, to look through very many.
pub(crate) fn plain_letters(text: &str) -> impl Iterator<Item = char> + '_ {
    let lower = text.chars().flat_map(char::to_lowercase);
    lower.filter_map(|letter| {
        Some(match letter {
            'à'..='å' | 'ā' | 'ă' | 'ą' => 'a',
            'ç' | 'ć' | 'č' => 'c',
            'ď' | 'đ' => 'd',
            'è'..='ë' | 'ē' | 'ę' | 'ě' => 'e',
            'ì'..='ï' | 'ī' | 'ı' => 'i',
            'ł' => 'l',
            'ñ' | 'ń' | 'ň' => 'n',
            'ò'..='ö' | 'ø' | 'ō' | 'ő' => 'o',
            'ř' => 'r',
            'ś' | 'š' | 'ş' | 'ș' => 's',
            'ť' | 'ț' | 'ţ' => 't',
            'ù'..='ü' | 'ū' | 'ů' | 'ű' => 'u',
            'ý' | 'ÿ' => 'y',
            'ź' | 'ż' | 'ž' => 'z',
            // Left over from some capital letters.
            '\u{307}' => return None,
            other => other,
        })
    })
}

const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];

const WEEKDAYS: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];

/// The seconds of a year, month or day, without the last one.
fn date(text: &str) -> Option<(i64, i64)> {
    let parts: Vec<&str> = text.split('-').collect();
    let digits = |part: &&str| part.bytes().all(|b| b.is_ascii_digit());
    let long = |(i, part): (usize, &&str)| part.len() == if i == 0 { 4 } else { 2 };
    if !parts.iter().enumerate().all(long) || !parts.iter().all(digits) {
        return None;
    }
    let numbers: Option<Vec<i64>> = parts.iter().map(|part| part.parse().ok()).collect();
    // Others are parts of file names.
    let numbers = numbers?;
    if !(1800..2200).contains(&numbers[0]) {
        return None;
    }
    let (from, to) = match numbers[..] {
        [year] => (days(year, 1, 1), days(year + 1, 1, 1)),
        [year, 12] => (days(year, 12, 1), days(year + 1, 1, 1)),
        [year, month @ 1..=11] => (days(year, month, 1), days(year, month + 1, 1)),
        [year, month @ 1..=12, day @ 1..=31] => {
            let (next_year, next) = (year + month / 12, month % 12 + 1);
            let day = days(year, month, day);
            // There is no February 30.
            if day >= days(next_year, next, 1) {
                return None;
            }
            (day, day + 1)
        }
        _ => return None,
    };
    Some((from * DAY, to * DAY))
}

/// `2019..2022`, also open at one end.
fn dates(text: &str) -> Option<(i64, i64)> {
    let Some((from, to)) = text.split_once("..") else {
        return date(text);
    };
    if from.is_empty() && to.is_empty() {
        return None;
    }
    // Everything has a date then, but not those without one.
    let from = if from.is_empty() {
        NO_DATE + 1
    } else {
        date(from)?.0
    };
    let to = if to.is_empty() { i64::MAX } else { date(to)?.1 };
    Some((from, to))
}

/// `3`, `>3`, `>=3`, `<3`, `<=3` or `2..4`.
fn numbers(text: &str) -> Option<(f64, f64)> {
    let number = |text: &str| {
        let digits = text.trim_end_matches(char::is_alphabetic);
        let number: f64 = digits.parse().ok()?;
        number.is_finite().then_some(number)
    };
    // The next larger or smaller number that there is.
    let step = |number: f64| (number.abs() * 1e-9).max(1e-9);
    if let Some((from, to)) = text.split_once("..") {
        let from = if from.is_empty() {
            f64::MIN
        } else {
            number(from)?
        };
        let to = if to.is_empty() { f64::MAX } else { number(to)? };
        return Some((from, to));
    }
    if let Some(rest) = text.strip_prefix(">=") {
        return Some((number(rest)?, f64::MAX));
    }
    if let Some(rest) = text.strip_prefix("<=") {
        return Some((f64::MIN, number(rest)?));
    }
    if let Some(rest) = text.strip_prefix('>') {
        let number = number(rest)?;
        return Some((number + step(number), f64::MAX));
    }
    if let Some(rest) = text.strip_prefix('<') {
        let number = number(rest)?;
        return Some((f64::MIN, number - step(number)));
    }
    let number = number(text.trim_start_matches('='))?;
    Some((number, number))
}

const RESOLUTION: [&str; 2] = ["resolution", "res"];

/// The two sides that a name for a resolution stands for, such as "1920x1080" or "4k".
fn sides(text: &str) -> Option<(u32, u32)> {
    Some(match text {
        "hd" | "720p" => (1280, 720),
        "fullhd" | "fhd" | "1080p" => (1920, 1080),
        "qhd" | "1440p" => (2560, 1440),
        "uhd" | "4k" | "2160p" => (3840, 2160),
        "8k" | "4320p" => (7680, 4320),
        _ => {
            let (width, height) = text.split_once('x')?;
            (width.parse().ok()?, height.parse().ok()?)
        }
    })
}

/// "resolution>=4k", also with a range. One without an operator is a word, so that it can be
/// found and completed while it is typed.
fn resolution(value: &str) -> Option<Term> {
    if value.ends_with("mp") {
        let (from, to) = numbers(value)?;
        return Some(Term::Number(Number::Megapixels, from, to));
    }
    let ends = value
        .split("..")
        .map(|end| end.trim_start_matches(['<', '>', '=']));
    let ends: Vec<&str> = ends.collect();
    if value == ends[0] {
        return None;
    }
    let mut counted = value.to_owned();
    let mut pixels = false;
    for end in ends {
        if let Some((width, height)) = sides(end) {
            counted = counted.replace(end, &(width as u64 * height as u64).to_string());
            pixels = true;
        }
    }
    let kind = if pixels {
        Number::Pixels
    } else {
        Number::Longer
    };
    numbers(&counted).map(|(from, to)| Term::Number(kind, from, to))
}

/// Whether a photo of this size begins with what was typed, in either direction.
fn begins_with(text: &str, (width, height): (u32, u32)) -> bool {
    let (long, short) = (width.max(height), width.min(height));
    long > 0
        && (format!("{long}x{short}").starts_with(text)
            || format!("{short}x{long}").starts_with(text))
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Open,
    Close,
    Or,
    Xor,
    Not,
    Term(Term),
}

/// The words for what programmers write, except in quotes: "a&&b" is "a and b", and
/// "camera!=canon" is "!camera:canon".
fn shorthand(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut quoted = false;
    let mut rest = text;
    while let Some(first) = rest.chars().next() {
        quoted ^= first == '"';
        let pair = [("&&", " and "), ("||", " or "), ("^^", " xor ")];
        let pair = pair.iter().find(|(sign, _)| rest.starts_with(sign));
        if let Some((sign, word)) = pair.filter(|_| !quoted) {
            out.push_str(word);
            rest = &rest[sign.len()..];
            continue;
        }
        // Behind a filter: "=" and "==" are the colon. ">=" stays.
        let not = rest.starts_with("!=");
        let value = rest
            .strip_prefix('!')
            .unwrap_or(rest)
            .trim_start_matches('=');
        let filter = out.trim_end_matches(char::is_alphanumeric).len();
        if !quoted && (first == '=' || not) && filter < out.len() {
            if not {
                out.insert(filter, '!');
            }
            out.push(':');
            rest = value;
            continue;
        }
        out.push(first);
        rest = &rest[first.len_utf8()..];
    }
    out
}

/// Kilometers at the beginning, and what comes after them.
fn distance(text: &str) -> Option<(f64, &str)> {
    let end = text.find(|c: char| !c.is_alphanumeric() && c != '.');
    let (km, rest) = text.split_at(end.unwrap_or(text.len()));
    // "2023-05" is a date.
    let ends = |c: char| c.is_whitespace() || matches!(c, ',' | '"' | '(' | ')' | '|');
    if !rest.chars().next().is_none_or(ends) {
        return None;
    }
    let km: f64 = km.trim_end_matches("km").parse().ok()?;
    (0.0..=20_000.0).contains(&km).then_some((km, rest))
}

/// Says nothing about photos on its own. Stars do, and other signs in quotes.
fn is_sign(word: &str) -> bool {
    word.chars().all(|c| c.is_ascii_punctuation() && c != '*')
}

/// The text up to the bracket that closes this one, and what comes after it.
fn closed(text: &str) -> (&str, &str) {
    let (mut depth, mut quoted) = (0, false);
    for (at, c) in text.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '(' if !quoted => depth += 1,
            ')' if !quoted && depth == 0 => return (&text[..at], &text[at + 1..]),
            ')' if !quoted => depth -= 1,
            _ => {}
        }
    }
    // It is still being typed.
    (text, "")
}

/// What is inside of `person(...)`. Words beside each other are one name there.
fn inside(scope: &str, text: &str, depth: usize) -> Vec<Token> {
    fn end(scope: &str, words: &mut Vec<&str>, out: &mut Vec<Token>) {
        let words = std::mem::take(words);
        if scope == "has" {
            let kinds = words
                .into_iter()
                .map(|word| plain(word.trim_end_matches(':')));
            out.extend(kinds.map(|kind| Token::Term(Term::Has(kind))));
        } else if !words.is_empty() {
            out.push(Token::Term(term(scope, &words.join(" "), false)));
        }
    }
    let small = text.to_lowercase();
    // "near(new york, 50km)" is one place.
    if scope == "near" {
        let place = small.replace('"', "");
        let mut out = Vec::new();
        if !place.trim().is_empty() {
            out.push(Token::Term(term(scope, place.trim(), false)));
        }
        return out;
    }
    let mut out = Vec::new();
    let mut words: Vec<&str> = Vec::new();
    let mut rest = small.trim_start();
    while let Some(first) = rest.chars().next() {
        let after = &rest[first.len_utf8()..];
        match first {
            '|' | ',' => {
                end(scope, &mut words, &mut out);
                out.push(Token::Or);
                rest = after;
            }
            '!' | '-' => {
                end(scope, &mut words, &mut out);
                out.push(Token::Not);
                rest = after;
            }
            '(' => {
                end(scope, &mut words, &mut out);
                let (own, next) = closed(after);
                if depth < DEEPEST {
                    out.push(Token::Open);
                    out.extend(inside(scope, own, depth + 1));
                    out.push(Token::Close);
                }
                rest = next;
            }
            ')' => rest = after,
            '"' => {
                end(scope, &mut words, &mut out);
                let (own, next) = after.split_once('"').unwrap_or((after, ""));
                if !own.trim().is_empty() {
                    out.push(Token::Term(match scope {
                        "has" => Term::Has(plain(own.trim())),
                        _ => term(scope, own.trim(), true),
                    }));
                }
                rest = next;
            }
            _ => {
                let ends = |c: char| c.is_whitespace() || "|,()\"".contains(c);
                let (word, next) = rest.split_at(rest.find(ends).unwrap_or(rest.len()));
                match word {
                    "or" => {
                        end(scope, &mut words, &mut out);
                        out.push(Token::Or);
                    }
                    "xor" => {
                        end(scope, &mut words, &mut out);
                        out.push(Token::Xor);
                    }
                    "and" => end(scope, &mut words, &mut out),
                    "not" => {
                        end(scope, &mut words, &mut out);
                        out.push(Token::Not);
                    }
                    word => words.push(word),
                }
                rest = next;
            }
        }
        rest = rest.trim_start();
    }
    end(scope, &mut words, &mut out);
    out
}

/// "has:group:" is "group:", and "has:group:rome" is "group:rome".
fn without_has(text: &str) -> &str {
    let kind = text
        .get(..4)
        .filter(|start| start.eq_ignore_ascii_case("has:"))
        .map(|_| &text[4..]);
    let named = kind.filter(|kind| {
        let name = kind.trim_start_matches(char::is_alphanumeric);
        name.len() < kind.len() && name.starts_with(':')
    });
    named.unwrap_or(text)
}

/// Splits `camera:"EOS R5"` into what is before the quotes, inside, and after.
fn tokens(text: &str) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::new();
    let mut last_number: Option<u8> = None;
    let mut rest = text.trim_start();
    while let Some(first) = rest.chars().next() {
        rest = without_has(rest);
        let single = match first {
            '(' => Some(Token::Open),
            ')' => Some(Token::Close),
            '|' | ',' => Some(Token::Or),
            '-' | '!' if rest.len() > 1 && !rest[1..].starts_with(char::is_whitespace) => {
                Some(Token::Not)
            }
            // Nothing to leave out yet.
            '-' | '!' if rest[1..].is_empty() || rest[1..].starts_with(char::is_whitespace) => {
                rest = rest[1..].trim_start();
                continue;
            }
            _ => None,
        };
        if let Some(token) = single {
            out.push(token);
            last_number = None;
            rest = rest[first.len_utf8()..].trim_start();
            continue;
        }
        let near = rest
            .get(..5)
            .is_some_and(|s| s.eq_ignore_ascii_case("near:"));
        let ends = |&(at, c): &(usize, char)| match c {
            // In "near:rome,100" it is no "or".
            ',' => !(near && !rest[..at].contains(',') && distance(&rest[at + 1..]).is_some()),
            '"' | '(' | ')' | '|' => true,
            _ => c.is_whitespace(),
        };
        let end = rest.char_indices().find(ends).map_or(rest.len(), |e| e.0);
        let (before, after) = rest.split_at(end);
        let quoted = after.strip_prefix('"').map(|inside| {
            // While it is still being typed there is no second quote.
            let end = inside.find('"').unwrap_or(inside.len());
            (&inside[..end], inside.get(end + 1..).unwrap_or(""))
        });
        let number = last_number.take();
        // "person(anna or bert)", but not "or(...)".
        if let Some(own) = after.strip_prefix('(') {
            let scope = before.trim_end_matches(':').to_lowercase();
            let is_name = scope.starts_with(char::is_alphabetic)
                && scope.chars().all(char::is_alphanumeric)
                && !["and", "or", "xor", "not"].contains(&scope.as_str());
            if is_name {
                let (own, next) = closed(own);
                out.push(Token::Open);
                out.extend(inside(&scope, own, 0));
                out.push(Token::Close);
                rest = next.trim_start();
                continue;
            }
        }
        match quoted {
            Some((inside, after)) if before.is_empty() || before.ends_with(':') => {
                let scope = before.trim_end_matches(':').to_lowercase();
                let mut value = inside.trim().to_owned();
                let mut after = after;
                // near:"new york",100
                let far = after.strip_prefix(',').filter(|_| near);
                if let Some((km, rest)) = far.and_then(distance) {
                    value = format!("{value},{km}");
                    after = rest;
                }
                if !inside.trim().is_empty() {
                    out.push(Token::Term(term(&scope, &value, true)));
                }
                rest = after.trim_start();
                continue;
            }
            Some((_, _)) if before.is_empty() => {}
            _ => {}
        }
        rest = after.trim_start();
        match (before.to_lowercase().as_str(), number) {
            ("or", _) => out.push(Token::Or),
            ("xor", _) => out.push(Token::Xor),
            ("and", _) => {}
            ("not", _) => out.push(Token::Not),
            // "4 stars" is one thing.
            ("star" | "stars", Some(count)) => {
                out.pop();
                out.push(Token::Term(Term::Number(
                    Number::Stars,
                    count.into(),
                    count.into(),
                )));
            }
            // "anna & tom", or what is left of something that was changed.
            (sign, _) if is_sign(sign) => {}
            (word, _) => {
                let word = word.trim_start_matches(':');
                last_number = word.parse().ok().filter(|count| (0..=5).contains(count));
                let at = word.find([':', '<', '>', '=']).filter(|at| *at > 0);
                let (scope, value) = match at {
                    Some(at) => (&word[..at], word[at..].trim_start_matches(':')),
                    None => ("", word),
                };
                if scope == "has" && !value.is_empty() {
                    out.push(Token::Term(Term::Has(plain(value))));
                } else if !value.is_empty() {
                    out.push(Token::Term(term(scope, value, false)));
                } else if !scope.is_empty() {
                    out.push(Token::Term(Term::Has(plain(scope))));
                }
            }
        }
    }
    out
}

fn term(scope: &str, value: &str, phrase: bool) -> Term {
    let word = |scope: &str, text: &str, phrase: bool| {
        let text = plain(text);
        let long = text.chars().count() >= 3 && !phrase && scope.is_empty();
        let month = MONTHS
            .iter()
            .position(|name| long && name.starts_with(&text));
        Term::Word(Word {
            taken: date(&text).filter(|_| scope.is_empty() && !phrase),
            month: month.map(|n| n as i64),
            scope: plain(scope),
            text,
            phrase,
        })
    };
    let kind = match scope {
        "stars" | "star" | "rating" => Some(Number::Stars),
        "mp" | "megapixels" => Some(Number::Megapixels),
        "mb" | "size" => Some(Number::Megabytes),
        "width" => Some(Number::Width),
        "height" => Some(Number::Height),
        "hour" | "time" => Some(Number::Hour),
        _ => None,
    };
    if RESOLUTION.contains(&scope) {
        let mut value = value.to_lowercase().replace(['×', '*'], "x");
        value.retain(|c| !c.is_whitespace());
        return resolution(&value).unwrap_or_else(|| {
            let name = value.trim_start_matches('=');
            let sides = sides(name).map(|(width, height)| format!("{width}x{height}"));
            word(
                RESOLUTION[0],
                &sides.unwrap_or_else(|| name.to_owned()),
                phrase,
            )
        });
    }
    if let Some(kind) = kind {
        if let Some((from, to)) = numbers(value) {
            // "hour:22..4" goes over midnight, which is handled where it is compared.
            return Term::Number(kind, from, to);
        }
    }
    match scope {
        "" if !phrase => {
            let count = value.chars().count();
            if value.chars().all(|c| c == '★' || c == '*') {
                let count = count.min(5) as f64;
                return Term::Number(Number::Stars, count, count);
            }
            if value.contains("..") {
                if let Some((from, to)) = dates(value) {
                    return Term::Taken(from, to);
                }
            }
            if value == "weekend" {
                return Term::Weekdays(vec![5, 6]);
            }
            if let Some(day) = WEEKDAYS.iter().position(|day| *day == value) {
                return Term::Weekdays(vec![day as i64]);
            }
        }
        "date" | "taken" | "year" => {
            if let Some((from, to)) = dates(value) {
                return Term::Taken(from, to);
            }
        }
        "before" | "until" => {
            if let Some((from, to)) = date(value) {
                let end = if scope == "before" { from } else { to };
                return Term::Taken(NO_DATE + 1, end);
            }
        }
        "after" | "since" | "from" => {
            if let Some((from, to)) = date(value) {
                return Term::Taken(if scope == "after" { to } else { from }, i64::MAX);
            }
        }
        "near" => {
            let (name, km) = value.rsplit_once(',').unwrap_or((value, ""));
            let km: Option<f64> = km.trim().trim_end_matches("km").trim().parse().ok();
            let km = km.filter(|km| (0.0..=20_000.0).contains(km));
            return Term::Near(plain(name.trim()), km.unwrap_or(NEAR_KM));
        }
        "import" | "imported" | "imports" => {
            let found = match value {
                "last" | "latest" => Some(Imported::Last),
                "none" => Some(Imported::None),
                // A year is no number of an import that anybody reaches soon.
                _ => match dates(value) {
                    Some((from, to)) => Some(Imported::Between(from, to)),
                    None => numbers(value).map(|(from, to)| Imported::Numbers(from, to)),
                },
            };
            if let Some(found) = found {
                return Term::Import(found);
            }
        }
        "shows" => return Term::Shows(value.to_lowercase()),
        "is" => {
            if let Some(known) = IS.into_iter().find(|known| *known == value) {
                return Term::Is(known);
            }
        }
        _ => {}
    }
    word(scope, value, phrase)
}

/// Filters that every library has: what can be before a colon and tells where to look for the
/// value behind it.
const FILTERS: [&str; 53] = [
    "has",
    "tag",
    "tags",
    "shows",
    "text",
    "says",
    "stars",
    "star",
    "rating",
    "mp",
    "megapixels",
    "mb",
    "size",
    "width",
    "height",
    "resolution",
    "res",
    "hour",
    "time",
    "date",
    "taken",
    "year",
    "before",
    "until",
    "after",
    "since",
    "from",
    "near",
    "import",
    "imported",
    "imports",
    "is",
    "camera",
    "device",
    "lens",
    "note",
    "notes",
    "caption",
    "title",
    "folder",
    "origin",
    "file",
    "path",
    "place",
    "location",
    "town",
    "city",
    "state",
    "country",
    "continent",
    "keywords",
    "colour",
    "colours",
];

/// All filters of a library, in small letters: "camera", or "person" for a field of the user.
pub fn filters(fields: &memories_catalog::Fields) -> Vec<String> {
    let own = fields.fields.iter().map(|field| plain(&field.name));
    let own = own.flat_map(|name| [format!("{name}s"), name]);
    FILTERS.map(str::to_owned).into_iter().chain(own).collect()
}

/// What a filter is called here. People say "tag" for a keyword and "colour" for a color, unless
/// they have a field with that name.
fn usual_name<'a>(all: &Fields, scope: &'a str) -> &'a str {
    let (names, usual) = match scope {
        "tag" | "tags" => (["tag", "tags"], "keyword"),
        "colour" | "colours" => (["colour", "colours"], "color"),
        _ => return scope,
    };
    let own = |field: &memories_catalog::Field| names.contains(&&*plain(&field.name));
    match all.fields.iter().any(own) {
        true => scope,
        false => usual,
    }
}

/// The field of the user that is meant by this.
fn field_of(all: &Fields, kind: &str) -> Option<u32> {
    let named = |kind: &str| {
        let mut own = all.fields.iter();
        let own = own.find(|field| {
            let own = plain(&field.name);
            own == kind || format!("{own}s") == kind
        });
        own.map(|field| field.id)
    };
    match usual_name(all, kind) {
        "star" | "stars" | "rating" => Some(fields::RATING),
        "people" => named(&plain(memories_catalog::PERSON)),
        kind => named(kind),
    }
}

/// The fields of which a search wants photos with any value: "group:" is best shown with all
/// groups, each with its photos.
pub(crate) fn asked(all: &Fields, text: &str) -> Vec<u32> {
    fn collect(query: &Query, all: &Fields, out: &mut Vec<u32>) {
        match query {
            Query::All(parts) | Query::Any(parts) | Query::Xor(parts) => {
                parts.iter().for_each(|part| collect(part, all, out));
            }
            Query::Term(Term::Has(kind)) => {
                let field = field_of(all, kind).filter(|field| !out.contains(field));
                out.extend(field);
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    collect(&parse(text), all, &mut out);
    out
}

struct Parser {
    tokens: std::iter::Peekable<std::vec::IntoIter<Token>>,
}

impl Parser {
    fn any(&mut self, depth: usize) -> Query {
        self.linked(&Token::Or, Query::Any, |parser| {
            parser.linked(&Token::Xor, Query::Xor, |parser| parser.all(depth))
        })
    }

    fn linked(
        &mut self,
        link: &Token,
        together: fn(Vec<Query>) -> Query,
        part: impl Fn(&mut Self) -> Query,
    ) -> Query {
        let mut all = vec![part(self)];
        while self.tokens.next_if_eq(link).is_some() {
            all.push(part(self));
        }
        // "rome or" while the rest is still being typed.
        all.retain(|part| *part != Query::All(Vec::new()));
        match all.len() {
            0 => Query::All(Vec::new()),
            1 => all.remove(0),
            _ => together(all),
        }
    }

    fn all(&mut self, depth: usize) -> Query {
        let mut parts = Vec::new();
        let mut not = false;
        while let Some(token) = self.tokens.peek() {
            let part = match token {
                Token::Or | Token::Xor => break,
                Token::Close if depth > 0 => break,
                Token::Not => {
                    not = !not;
                    self.tokens.next();
                    continue;
                }
                _ => match self.tokens.next() {
                    Some(Token::Open) if depth < DEEPEST => {
                        let inside = self.any(depth + 1);
                        self.tokens.next_if_eq(&Token::Close);
                        if inside == Query::All(Vec::new()) {
                            continue;
                        }
                        inside
                    }
                    Some(Token::Term(term)) => Query::Term(term),
                    _ => continue,
                },
            };
            parts.push(if std::mem::take(&mut not) {
                Query::Not(Box::new(part))
            } else {
                part
            });
        }
        if parts.len() == 1 {
            parts.remove(0)
        } else {
            Query::All(parts)
        }
    }
}

/// The words "on this day", without quotes, become one term.
fn on_this_day(tokens: &mut Vec<Token>) {
    let is = |token: &Token, name: &str| match token {
        Token::Term(Term::Word(word)) => word.text == name && word.scope.is_empty() && !word.phrase,
        _ => false,
    };
    let words = ["on", "this", "day"];
    let mut at = 0;
    while at + words.len() <= tokens.len() {
        let here = &tokens[at..at + words.len()];
        if here.iter().zip(words).all(|(token, word)| is(token, word)) {
            let term = Token::Term(Term::Is("onthisday"));
            tokens.splice(at..at + words.len(), [term]);
        }
        at += 1;
    }
}

fn parse(text: &str) -> Query {
    let mut tokens = tokens(&shorthand(text));
    on_this_day(&mut tokens);
    tokens.truncate(4 * MOST_TERMS);
    let mut terms = 0;
    tokens.retain(|token| {
        terms += matches!(token, Token::Term(_)) as usize;
        terms <= MOST_TERMS || !matches!(token, Token::Term(_))
    });
    let tokens = tokens.into_iter().peekable();
    Parser { tokens }.any(0)
}

impl Word {
    /// Whether a name fits, or nearly does.
    fn fits(&self, name: &str, nearly: bool) -> bool {
        if self.text.is_empty() {
            return false;
        }
        let name = plain(name);
        if nearly {
            // Each of the words in quotes has to be there.
            let separate = |c: char| !c.is_alphanumeric();
            let typed = || self.text.split(separate).filter(|word| !word.is_empty());
            let fits = |typed: &str| name.split(separate).any(|word| nearly_same(typed, word));
            let same = |typed: &str| name.split(separate).any(|word| word == typed);
            return typed().any(fits) && typed().all(|typed| fits(typed) || same(typed));
        }
        let mut from = 0;
        while let Some(at) = name[from..].find(&self.text) {
            let at = from + at;
            let before = name[..at].chars().next_back();
            if self.phrase || before.is_none_or(|c| !c.is_alphanumeric()) {
                return true;
            }
            from = at + self.text.len();
        }
        false
    }
}

/// Letters that are wrong, missing, too many or swapped with the next one, until what
/// was typed is the beginning of a word.
fn mistakes(typed: &str, word: &str) -> usize {
    let (typed, word): (Vec<char>, Vec<char>) = (typed.chars().collect(), word.chars().collect());
    // Longer beginnings of the word than this cannot be better.
    let word = &word[..word.len().min(typed.len() + 2)];
    // For each beginning of the word, with one letter more that was typed each time.
    let mut before: Vec<usize> = Vec::new();
    let mut last: Vec<usize> = (0..=word.len()).collect();
    for (i, &letter) in typed.iter().enumerate() {
        let mut now = vec![i + 1];
        for (j, &other) in word.iter().enumerate() {
            let mut best = last[j] + (letter != other) as usize;
            best = best.min(last[j + 1] + 1).min(now[j] + 1);
            if i > 0 && j > 0 && letter == word[j - 1] && typed[i - 1] == other {
                best = best.min(before[j - 1] + 1);
            }
            now.push(best);
        }
        before = std::mem::replace(&mut last, now);
    }
    last.into_iter().min().unwrap_or(typed.len())
}

/// Whether a word is probably meant. Short ones and numbers have to be right.
fn nearly_same(typed: &str, word: &str) -> bool {
    let allowed = match typed.chars().count() {
        _ if typed.contains(|c: char| c.is_ascii_digit()) => return false,
        0..=3 => return false,
        4..=7 => 1,
        _ => 2,
    };
    mistakes(typed, word) <= allowed
}

/// A value of a filter that the last word can be meant to be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hint {
    /// What tells where to look, such as "camera". Empty if there is no filter for it.
    pub filter: String,
    /// The value: a camera, a person, a year, or what was typed.
    pub name: String,
    pub count: u32,
    /// Stands for every value that has the typed word in it.
    pub all: bool,
}

impl Hint {
    fn new(filter: &str, name: impl Into<String>, count: u32) -> Self {
        Self {
            filter: filter.to_owned(),
            name: name.into(),
            count,
            all: false,
        }
    }
}

/// Photos that were found, by row, and values for the last word with their photos.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Found {
    pub rows: Vec<bool>,
    /// No photo has all of the words without a filter. These have the most of them.
    pub partly: bool,
    pub hints: Vec<Hint>,
}

/// Paths that one thread looks through at a time.
const PATHS_AT_ONCE: usize = 1 << 14;

/// Adds the photos whose number is one of these.
fn mark<'a, K: Copy + Eq + Hash + 'a>(
    out: &mut [bool],
    column: impl IntoIterator<Item = &'a K>,
    wanted: &HashSet<K>,
) {
    if wanted.is_empty() {
        return;
    }
    // Most are the same as the one before.
    let mut last: Option<(K, bool)> = None;
    for (out, number) in out.iter_mut().zip(column) {
        let is = match last {
            Some((same, is)) if same == *number => is,
            _ => wanted.contains(number),
        };
        last = Some((*number, is));
        *out |= is;
    }
}

/// Whether these letters are in a name somewhere. They are [`plain`] already.
fn has_letters(name: &str, wanted: &str) -> bool {
    if !name.is_ascii() {
        return plain(name).contains(wanted);
    }
    let (name, wanted) = (name.as_bytes(), wanted.as_bytes());
    wanted.is_empty()
        || name
            .windows(wanted.len())
            .any(|part| part.eq_ignore_ascii_case(wanted))
}

struct Search<'a> {
    facts: Facts<'a>,
    files: Files<'a>,
    places: Option<Arc<Located>>,
    /// All paths as read, at most once for each search.
    read: Option<memories_catalog::Paths>,
}

/// Which rows are the same picture, for counting each of them once.
#[derive(Default)]
struct Pictures {
    /// The best row of each picture, and whether there are others. `None` if it is not shown.
    /// Empty if every row is a picture of its own.
    best: Vec<Option<(u32, bool)>>,
    /// Only these rows count, which the rest of the search finds. Empty for all.
    among: Vec<bool>,
}

impl Pictures {
    fn of(count: usize, once: &[u32], versions: &HashMap<u32, Vec<u32>>) -> Self {
        let mut best = vec![None; count];
        for &row in once {
            best[row as usize] = Some((row, false));
        }
        for (row, all) in versions {
            for one in all {
                best[*one as usize] = Some((*row, true));
            }
        }
        Self {
            best,
            among: Vec::new(),
        }
    }

    /// How many pictures belong to each of these.
    fn count<K: Copy + Eq + Hash>(
        &self,
        rows: impl IntoIterator<Item = (K, usize)>,
    ) -> HashMap<K, u32> {
        let mut out: HashMap<K, u32> = HashMap::new();
        let mut seen: HashSet<(K, u32)> = HashSet::new();
        // Most are of the same kind as the one before, and are added up first.
        let mut last: Option<(K, u32)> = None;
        for (kind, row) in rows {
            if self.among.get(row) == Some(&false) {
                continue;
            }
            let known = match self.best.is_empty() {
                true => Some((row as u32, false)),
                false => self.best[row],
            };
            let Some((best, several)) = known else {
                continue;
            };
            if !several || seen.insert((kind, best)) {
                match &mut last {
                    Some((same, count)) if *same == kind => *count += 1,
                    _ => {
                        if let Some((kind, count)) = last.replace((kind, 1)) {
                            *out.entry(kind).or_default() += count;
                        }
                    }
                }
            }
        }
        if let Some((kind, count)) = last {
            *out.entry(kind).or_default() += count;
        }
        out
    }

    fn count_all(&self, rows: impl IntoIterator<Item = usize>) -> u32 {
        let counts = self.count(rows.into_iter().map(|row| ((), row)));
        counts.get(&()).copied().unwrap_or(0)
    }
}

/// Finds all photos if nothing was typed.
pub(crate) fn find(facts: Facts, files: Files, text: &str) -> Found {
    find_with(facts, files, text, Pictures::default, false)
}

/// Counts each picture of the hints once: `once` has a row for each that is shown, and
/// `versions` all rows of those that have several, the best first. If several words without a
/// filter find nothing together, but each of them does, it finds what has the most of them.
pub(crate) fn find_once(
    facts: Facts,
    files: Files,
    text: &str,
    once: &[u32],
    versions: &HashMap<u32, Vec<u32>>,
) -> Found {
    let count = facts.snapshot.photos.len();
    let pictures = || Pictures::of(count, once, versions);
    find_with(facts, files, text, pictures, true)
}

fn find_with(
    facts: Facts,
    files: Files,
    text: &str,
    pictures: impl FnOnce() -> Pictures,
    partly: bool,
) -> Found {
    let mut search = Search {
        facts,
        files,
        places: None,
        read: None,
    };
    let query = parse(text);
    let text = shorthand(text);
    let step = memories_profile::scope("search: photos");
    let mut rows = search.run(&query);
    let some = partly.then(|| search.partly(&query, &rows)).flatten();
    let partly = some.is_some();
    rows = some.unwrap_or(rows);
    drop(step);
    let _step = memories_profile::scope("search: suggestions");
    // Not after a space or a bracket, because then the word is complete.
    let ends = |c: char| c.is_whitespace() || "-!()|,\"".contains(c);
    let typing = !text.ends_with(ends);
    // "camera:" without anything behind it: what there is.
    let filter = text.strip_suffix(':').map(|text| {
        let from = text.rfind(|c: char| !c.is_alphanumeric()).map_or(0, |at| {
            let after = text[at..].chars().next();
            at + after.map_or(0, char::len_utf8)
        });
        Word {
            text: String::new(),
            phrase: false,
            scope: plain(&text[from..]),
            taken: None,
            month: None,
        }
    });
    let hints = match filter.as_ref().or_else(|| last(&query)).filter(|_| typing) {
        Some(word) => {
            // Those that go together with what is before it, or else any.
            let mut pictures = pictures();
            if let Query::All(parts) = &query {
                let before = &parts[..parts.len().saturating_sub(1)];
                pictures.among = match before {
                    [] => Vec::new(),
                    _ => search.run(&Query::All(before.to_vec())),
                };
            }
            let hints = search.hints(word, &pictures);
            match hints.is_empty() && !pictures.among.is_empty() {
                true => {
                    pictures.among.clear();
                    search.hints(word, &pictures)
                }
                false => hints,
            }
        }
        None => Vec::new(),
    };
    Found {
        rows,
        partly,
        hints,
    }
}

/// Something to search for that finds photos in this library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Example {
    pub text: String,
    /// What it means.
    pub note: String,
    /// How often the user has searched for it. 0 if it only comes from the library.
    pub times: u32,
    /// Higher for one that was searched for later. 0 if it only comes from the library.
    pub last: u64,
    /// For an idea that narrows down another one of them: that one, whose words are in it.
    pub within: Option<String>,
}

/// Most of those that the user has searched for, and of those from the library.
const MOST_HABITS: usize = 12;
/// So many of them are the most frequent ones, however long ago they were.
const MOST_FREQUENT: usize = 3;
const MOST_EXAMPLES: usize = 24;
/// Ideas with a narrower one, and how many narrower ones are tried for each.
const MOST_PAIRS: usize = 6;
const MOST_NARROWED: usize = 8;
/// Ideas that are tried until there are enough, and how long that may take. Each is a search
/// through all photos.
const MOST_TRIED: usize = 120;
const LONGEST_TRY: std::time::Duration = std::time::Duration::from_millis(400);

/// What an idea can be made of: a text, and what it is.
type Part = (String, String);

/// Numbers that look random, which is all that ideas need.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        // Xorshift, which must not start at 0.
        self.0 |= 1 << 63;
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % sides.max(1) as u64) as usize
    }

    fn of<'a>(&mut self, parts: &'a [Part]) -> Option<&'a Part> {
        parts.get(self.roll(parts.len()))
    }
}

/// Filters that stand by themselves.
const IDEA_FILTERS: [(&str, &str); 14] = [
    ("stars>=3", "Three stars or more"),
    ("5 stars", "Five stars"),
    ("is:picked", "Everything that you have picked"),
    ("is:rejected", "Everything that you have rejected"),
    ("is:untagged", "No tag yet"),
    ("is:ungrouped", "In no group yet"),
    ("is:portrait", "Upright photos"),
    ("is:landscape", "Photos that are wider than high"),
    ("is:panorama", "Panoramas"),
    ("is:video", "Videos"),
    ("is:edited", "What you have changed"),
    ("weekend hour:18..21", "Evenings on Saturdays and Sundays"),
    ("hour:5..8", "Early in the morning"),
    ("hour:22..4", "At night"),
];

/// What photos can have, what it is called if they do, and if they do not.
const KINDS: [(&str, &str, &str); 9] = [
    ("person", "Somebody is named", "Nobody is named yet"),
    ("face", "There is a face", "No face was found"),
    ("tag", "With a tag", "Without a tag"),
    ("group", "In a group", "In no group"),
    ("color", "With a color", "Without a color"),
    ("stars", "With stars", "Without stars"),
    ("location", "A place is known", "No place is known"),
    ("note", "With a note", "Without a note"),
    ("caption", "With a caption", "Without a caption"),
];

/// What ideas with operations are made of.
struct Stuff {
    /// Filters with one of their values, and what that is.
    scoped: Vec<(String, String, String)>,
    years: Vec<Part>,
}

/// Each way in which a search can be put together has its own maker of ideas, so that all of
/// them are shown at times. A new operation needs one here.
type Maker = fn(&Stuff, &mut Dice) -> Option<Part>;
const MAKERS: [Maker; 7] = [
    // has(person)
    |_, dice| {
        let (kind, with, _) = KINDS[dice.roll(KINDS.len())];
        Some((format!("has({kind})"), with.into()))
    },
    // !has(person)
    |_, dice| {
        let (kind, _, without) = KINDS[dice.roll(KINDS.len())];
        Some((format!("!has({kind})"), without.into()))
    },
    // person(Anna or Bert)
    |stuff, dice| {
        let (filter, [one, other], what) = stuff.two(dice)?;
        let note = format!("{what}, either of them");
        Some((format!("{filter}({one} or {other})"), note))
    },
    // person(Anna) !person(Bert)
    |stuff, dice| {
        let (filter, [one, other], what) = stuff.two(dice)?;
        let text = format!("{filter}({one}) !{filter}({other})");
        Some((text, format!("{what}, one without the other")))
    },
    // person(Anna) ^^ person(Bert)
    |stuff, dice| {
        let (filter, [one, other], what) = stuff.two(dice)?;
        let text = format!("{filter}({one}) ^^ {filter}({other})");
        Some((text, format!("{what}, one of them but not both")))
    },
    // person(Anna) !has(location)
    |stuff, dice| {
        let (filter, name, what) = stuff.scoped.get(dice.roll(stuff.scoped.len()))?;
        let (kind, _, without) = KINDS[dice.roll(KINDS.len())];
        let note = format!("{what}. {without}");
        Some((format!("{filter}({name}) !has({kind})"), note))
    },
    // (person(Anna) or city(Rome)) 2019
    |stuff, dice| {
        let mut one = || stuff.scoped.get(dice.roll(stuff.scoped.len()));
        let (a, b) = one().zip(one()).filter(|(a, b)| a.0 != b.0)?;
        let year = &dice.of(&stuff.years)?.0;
        let text = format!("({}({}) or {}({})) {year}", a.0, a.1, b.0, b.1);
        Some((text, "Either of them, in one year".into()))
    },
];

impl Stuff {
    /// Two values of the same filter.
    fn two(&self, dice: &mut Dice) -> Option<(&str, [&str; 2], &str)> {
        let (filter, one, what) = self.scoped.get(dice.roll(self.scoped.len()))?;
        let others = self.scoped.iter();
        let others: Vec<_> = others
            .filter(|(own, name, _)| own == filter && name != one)
            .collect();
        let other = &others.get(dice.roll(others.len()))?.1;
        Some((filter, [one, other], what))
    }
}

/// Filters that narrow down something else.
const NARROWER: [(&str, &str); 6] = [
    ("is:portrait", "upright"),
    ("is:landscape", "wide"),
    ("is:video", "only videos"),
    ("is:picked", "only picked ones"),
    ("stars>=3", "with three stars or more"),
    ("weekend", "on a weekend"),
];

/// The most frequent searches of the user, and then the latest, in the order of [`Habits`].
/// Those that find the same photos are one, with the words of the latest. They are only put
/// together here, not where they are kept: with more photos they may find different ones.
fn alike(search: &mut Search, shown: &[u32], habits: &Habits) -> Vec<Habit> {
    let started = std::time::Instant::now();
    let mut order: Vec<usize> = (0..habits.0.len()).collect();
    // `habits` begin with the most frequent ones.
    let latest = order.len().min(MOST_FREQUENT);
    order[latest..].sort_by_key(|i| Reverse(habits.0[*i].last));
    let mut sets: HashMap<(usize, u64), Habit> = HashMap::new();
    for habit in order.into_iter().map(|i| &habits.0[i]) {
        // The others are looked at only to be counted with these.
        if sets.len() >= MOST_HABITS && started.elapsed() > LONGEST_TRY {
            break;
        }
        let found = search.run(&parse(&habit.text));
        let mut hasher = std::hash::DefaultHasher::new();
        let rows = shown.iter().filter(|row| found[**row as usize]);
        let count = rows.inspect(|row| row.hash(&mut hasher)).count();
        if count == 0 {
            continue;
        }
        let same = sets.entry((count, hasher.finish()));
        same.and_modify(|same| same.join(habit))
            .or_insert_with(|| habit.clone());
    }
    let mut out = Habits(sets.into_values().collect());
    out.sort();
    let mut rest = out.0.split_off(out.0.len().min(MOST_FREQUENT));
    rest.sort_by_key(|habit| Reverse(habit.last));
    rest.truncate(MOST_HABITS - MOST_FREQUENT);
    out.0.extend(rest);
    out.sort();
    out.0
}

/// What can be searched for: what the user has searched for before, then what there is much
/// of in the library, and combinations of it, chosen anew by `seed`. Each of them finds
/// something.
pub(crate) fn examples(facts: Facts, files: Files, habits: &Habits, seed: u64) -> Vec<Example> {
    let snapshot = facts.snapshot;
    let photos = &snapshot.photos;
    let shown = snapshot.shown();
    let mut search = Search {
        facts,
        files,
        places: None,
        read: None,
    };
    let mut out: Vec<Example> = Vec::new();
    let finds = |search: &mut Search, text: &str| {
        let found = search.run(&parse(text));
        shown.iter().any(|row| found[*row as usize])
    };
    for habit in alike(&mut search, &shown, habits) {
        out.push(Example {
            text: habit.text.clone(),
            note: match habit.times {
                1 => "Searched once".into(),
                times => format!("Searched {times} times"),
            },
            times: habit.times,
            last: habit.last,
            within: None,
        });
    }
    let known = out.len();

    let name = |name: &str| complete("", "", name).trim().to_owned();
    let part = |text: String, note: &str| (text, note.to_owned());
    // Everything that photos can be looked for by.
    let mut subjects: Vec<Part> = Vec::new();
    let cities: Vec<Option<i64>> = search.located().keys(Level::City).collect();
    let mut places: Vec<i64> = shown
        .iter()
        .filter_map(|row| cities[*row as usize])
        .collect();
    places.sort_unstable();
    places.dedup();
    let places = places.into_iter().filter_map(memories_places::name);
    // Within brackets, words beside each other are one name.
    let within = |name: &str| {
        let mut words = name.split_whitespace();
        let link = words.any(|word| ["or", "xor", "and", "not"].contains(&&*word.to_lowercase()));
        let plain = |c: char| c.is_alphanumeric() || c == ' ';
        match link || !name.chars().all(plain) {
            true => format!("\"{}\"", name.replace('"', " ")),
            false => name.to_owned(),
        }
    };
    let mut scoped: Vec<(String, String, String)> = Vec::new();
    for place in places {
        subjects.push(part(name(place), "A place"));
        scoped.push(("city".into(), within(place), "A place".into()));
    }
    let fields = snapshot.fields.fields.iter();
    for field in fields.filter(|field| !field.exclusive) {
        let values = snapshot.fields.values_of(field.id).into_iter();
        // A name of several words cannot be before a bracket.
        let filter = match plain(&field.name) {
            own if own == "keyword" => Some("tag".to_owned()),
            own => Some(own).filter(|own| own.chars().all(char::is_alphanumeric)),
        };
        for value in values {
            subjects.push(part(name(&value.name), field.shown()));
            if let Some(filter) = &filter {
                scoped.push((
                    filter.clone(),
                    within(&value.name),
                    field.shown().to_owned(),
                ));
            }
        }
    }
    let devices = shown.iter().map(|row| photos.device[*row as usize]);
    let mut devices: Vec<u32> = devices
        .filter(|device| *device != memories_catalog::NO_DEVICE)
        .collect();
    devices.sort_unstable();
    devices.dedup();
    let devices = devices
        .into_iter()
        .filter_map(|id| snapshot.device_name(id));
    for device in devices {
        subjects.push(part(name(device), "A camera"));
        scoped.push(("camera".into(), within(device), "A camera".into()));
    }
    let taken = shown.iter().map(|row| photos.taken[*row as usize]);
    let mut years: Vec<_> = taken
        .filter(|taken| *taken != NO_DATE)
        .map(|taken| crate::onthisday::civil(taken.div_euclid(DAY)).0)
        .collect();
    years.sort_unstable();
    years.dedup();
    let years: Vec<Part> = years
        .into_iter()
        .map(|y| part(y.to_string(), "A year"))
        .collect();

    let mut dice = Dice(seed);
    let stuff = Stuff {
        scoped,
        years: years.clone(),
    };
    let started = std::time::Instant::now();
    let mut tried: std::collections::HashSet<String> =
        out.iter().map(|other| other.text.to_lowercase()).collect();
    for attempt in 0..MOST_TRIED {
        if out.len() >= known + MOST_EXAMPLES || started.elapsed() > LONGEST_TRY {
            break;
        }
        // In turn words, something with a filter, and something put together.
        let idea = if attempt % 3 == 2 {
            MAKERS[dice.roll(MAKERS.len())](&stuff, &mut dice)
        } else if attempt % 3 == 0 {
            match dice.roll(4) {
                0 => dice.of(&subjects).cloned(),
                1 => dice.of(&years).cloned(),
                2 => dice
                    .of(&subjects)
                    .zip(dice.of(&years))
                    .map(|(a, b)| part(format!("{} {}", a.0, b.0), &format!("{} and a year", a.1))),
                _ => dice
                    .of(&subjects)
                    .zip(dice.of(&subjects))
                    .and_then(|(a, b)| {
                        let both = format!("{} {}", a.0, b.0);
                        (a.0 != b.0).then(|| part(both, "Both together"))
                    }),
            }
        } else {
            match dice.roll(3) {
                0 => {
                    let (text, note) = IDEA_FILTERS[dice.roll(IDEA_FILTERS.len())];
                    Some(part(text.into(), note))
                }
                which => {
                    let (filter, note) = NARROWER[dice.roll(NARROWER.len())];
                    let from = if which == 1 { &subjects } else { &years };
                    dice.of(from).map(|a| {
                        let note = format!("{}, {note}", a.1);
                        part(format!("{} {filter}", a.0), &note)
                    })
                }
            }
        };
        let Some((text, note)) = idea else { continue };
        if tried.insert(text.to_lowercase()) && finds(&mut search, &text) {
            out.push(Example {
                text,
                note,
                times: 0,
                last: 0,
                within: None,
            });
        }
    }
    pairs(
        &mut search,
        &shown,
        [&subjects, &years],
        &mut dice,
        &mut out,
    );
    out
}

/// Adds simple ideas, each with one that has its words and more, and finds less.
fn pairs(
    search: &mut Search,
    shown: &[u32],
    [subjects, years]: [&[Part]; 2],
    dice: &mut Dice,
    out: &mut Vec<Example>,
) {
    let part = |(text, note): (&str, &str)| (text.to_owned(), note.to_owned());
    let alone = IDEA_FILTERS.iter().filter(|(text, _)| !text.contains(' '));
    let alone: Vec<Part> = alone.map(|&(text, note)| part((text, note))).collect();
    let narrower: Vec<Part> = NARROWER.iter().map(|&pair| part(pair)).collect();
    let count = |search: &mut Search, text: &str| {
        let found = search.run(&parse(text));
        shown.iter().filter(|row| found[**row as usize]).count()
    };
    let example = |text: String, note: String, within: Option<String>| Example {
        text,
        note,
        times: 0,
        last: 0,
        within,
    };
    let started = std::time::Instant::now();
    let mut pairs = 0;
    for _ in 0..MOST_PAIRS * 3 {
        if pairs == MOST_PAIRS || started.elapsed() > LONGEST_TRY {
            break;
        }
        let from = [subjects, years, &alone][dice.roll(3)];
        let Some((simple, note)) = dice.of(from).cloned() else {
            continue;
        };
        // One that was searched for is no idea any more, and each has one narrower one.
        let same = |other: &Example| other.text.eq_ignore_ascii_case(&simple);
        let is_used = |other: &Example| {
            other.within.as_ref() == Some(&simple) || same(other) && other.times > 0
        };
        if out.iter().any(is_used) {
            continue;
        }
        let all = count(search, &simple);
        for _ in 0..MOST_NARROWED {
            let from = [subjects, years, &narrower][dice.roll(3)];
            let Some((more, what)) = dice.of(from) else {
                continue;
            };
            let text = format!("{simple} {more}");
            let taken = |other: &Example| other.text.eq_ignore_ascii_case(&text);
            if more.eq_ignore_ascii_case(&simple) || out.iter().any(taken) {
                continue;
            }
            let left = count(search, &text);
            if left == 0 || left >= all {
                continue;
            }
            if !out.iter().any(same) {
                out.push(example(simple.clone(), note.clone(), None));
            }
            let note = format!("{note}, {}", what.to_lowercase());
            out.push(example(text, note, Some(simple.clone())));
            pairs += 1;
            break;
        }
    }
}

fn last(query: &Query) -> Option<&Word> {
    match query {
        Query::All(parts) | Query::Any(parts) | Query::Xor(parts) => last(parts.last()?),
        Query::Not(part) => last(part),
        Query::Term(Term::Word(word)) if !word.phrase => Some(word),
        Query::Term(_) => None,
    }
}

/// How long a part of a search takes, compared with others: from a look at one number of each
/// photo to names of files, for which a list has to be read, and words that can be anything.
fn cost(query: &Query) -> usize {
    match query {
        Query::All(parts) | Query::Any(parts) | Query::Xor(parts) => parts.iter().map(cost).sum(),
        Query::Not(part) => cost(part),
        Query::Term(Term::Word(word)) => match word.scope.as_str() {
            "" | "folder" | "file" | "path" => 100,
            "text" | "says" | "note" | "notes" | "caption" | "title" => 30,
            _ => 10,
        },
        Query::Term(Term::Shows(_)) => 30,
        Query::Term(Term::Near(..)) => 5,
        Query::Term(_) => 1,
    }
}

/// The order does not change what is found, only how soon nothing else has to be looked at.
fn cheapest_first(parts: &[Query]) -> Vec<&Query> {
    let mut parts: Vec<&Query> = parts.iter().collect();
    parts.sort_by_key(|part| cost(part));
    parts
}

impl Search<'_> {
    fn count(&self) -> usize {
        self.facts.snapshot.photos.len()
    }

    fn run(&mut self, query: &Query) -> Vec<bool> {
        let count = self.count();
        match query {
            Query::All(parts) => {
                let mut out = vec![true; count];
                for part in cheapest_first(parts) {
                    let part = self.run(part);
                    out.iter_mut().zip(part).for_each(|(a, b)| *a &= b);
                    // Nothing is left that the others could take away.
                    if !out.contains(&true) {
                        break;
                    }
                }
                out
            }
            Query::Any(parts) => {
                let mut out = vec![false; count];
                for part in cheapest_first(parts) {
                    let part = self.run(part);
                    out.iter_mut().zip(part).for_each(|(a, b)| *a |= b);
                    // Everything is found already.
                    if !out.contains(&false) {
                        break;
                    }
                }
                out
            }
            Query::Xor(parts) => {
                let mut out = vec![false; count];
                for part in parts {
                    let part = self.run(part);
                    out.iter_mut().zip(part).for_each(|(a, b)| *a ^= b);
                }
                out
            }
            // "!near:" while the rest is still being typed.
            Query::Not(part) if self.asks_nothing(part) => vec![true; count],
            Query::Not(part) => {
                let mut out = self.run(part);
                out.iter_mut().for_each(|found| *found = !*found);
                out
            }
            Query::Term(term) => self.term(term),
        }
    }

    /// What to show in place of nothing: the photos that have the most of the words without a
    /// filter, and all that is asked for with one. `None` if something was found, or if there
    /// is nothing like that either.
    fn partly(&mut self, query: &Query, found: &[bool]) -> Option<Vec<bool>> {
        let missing = &self.facts.snapshot.photos.missing;
        let seen = |(row, found): (usize, &bool)| *found && !missing[row];
        let Query::All(parts) = query else {
            return None;
        };
        let is_free =
            |part: &&Query| matches!(part, Query::Term(Term::Word(word)) if word.scope.is_empty());
        let (free, fixed): (Vec<&Query>, Vec<&Query>) = parts.iter().partition(is_free);
        if free.len() < 2 || found.iter().enumerate().any(seen) {
            return None;
        }
        let fixed = self.run(&Query::All(fixed.into_iter().cloned().collect()));
        let mut words = vec![0_usize; self.count()];
        for part in free {
            let has = self.run(part);
            words
                .iter_mut()
                .zip(has)
                .for_each(|(n, has)| *n += has as usize);
        }
        let fits = |row: usize| fixed[row] && !missing[row];
        let most = (0..words.len())
            .filter(|row| fits(*row))
            .map(|row| words[row]);
        let most = most.max().filter(|most| *most > 0)?;
        Some(self.rows(|row| fits(row) && words[row] == most))
    }

    fn meant<'b>(&self, scope: &'b str) -> &'b str {
        usual_name(&self.facts.snapshot.fields, scope)
    }

    fn asks_nothing(&mut self, query: &Query) -> bool {
        match query {
            Query::Term(Term::Has(kind)) => self.missing(kind).is_none(),
            _ => false,
        }
    }

    fn rows(&self, fits: impl Fn(usize) -> bool) -> Vec<bool> {
        (0..self.count()).map(fits).collect()
    }

    fn term(&mut self, term: &Term) -> Vec<bool> {
        let photos = &self.facts.snapshot.photos;
        match term {
            Term::Word(word) => {
                // What nobody can see is no answer.
                let missing = &self.facts.snapshot.photos.missing;
                let some = |found: &[bool]| found.iter().zip(missing).any(|(f, m)| *f && !m);
                let mut found = self.word(word, false);
                let folders = self.inner_folders(word);
                found.iter_mut().zip(folders).for_each(|(a, b)| *a |= b);
                if some(&found) {
                    return found;
                }
                let offered = self.offered(word);
                match some(&offered) {
                    true => offered,
                    false => self.word(word, true),
                }
            }
            Term::Taken(from, to) => self.rows(|row| (from..to).contains(&&photos.taken[row])),
            Term::Weekdays(days) => self.rows(|row| {
                let taken = photos.taken[row];
                // 1970 began on a Thursday.
                taken != NO_DATE && days.contains(&(taken.div_euclid(DAY) + 3).rem_euclid(7))
            }),
            Term::Number(kind, from, to) => self.number(*kind, *from, *to),
            Term::Near(name, km) => {
                let centers = memories_places::named(|other| plain(other) == *name);
                let near = |at: [i32; 2]| {
                    let mut centers = centers.iter();
                    at != NO_LOCATION
                        && centers.any(|center| memories_places::kilometers(at, *center) <= *km)
                };
                // Somewhere in a country is not near its largest city.
                let vague = |row: usize| {
                    let guess = photos.guessed.get(&photos.id[row]);
                    guess.is_some_and(|finest| *finest > memories_catalog::Finest::City)
                };
                self.rows(|row| near(photos.location[row]) && !vague(row))
            }
            Term::Is(kind) => self.is(kind),
            Term::Has(kind) => match self.missing(kind) {
                Some(missing) => missing.into_iter().map(|missing| !missing).collect(),
                None => vec![true; self.count()],
            },
            Term::Shows(words) => {
                let photos = &self.facts.snapshot.photos;
                let mut out = vec![false; self.count()];
                let found = self.facts.words.looks.showing(words);
                let rows = found.iter().filter_map(|photo| photos.position(*photo));
                rows.for_each(|row| out[row] = true);
                out
            }
            Term::Import(which) => {
                let import = &photos.import;
                let all = &self.facts.snapshot.imports;
                match *which {
                    Imported::None => self.rows(|row| import[row] == 0),
                    Imported::Last => {
                        // Not one of which nothing is shown any more.
                        let shown = (0..self.count()).filter(|&row| !photos.missing[row]);
                        let last = shown.map(|row| import[row]).max().unwrap_or(0);
                        self.rows(|row| last > 0 && import[row] == last)
                    }
                    Imported::Numbers(from, to) => self
                        .rows(|row| import[row] > 0 && (from..=to).contains(&import[row].into())),
                    Imported::Between(from, to) => {
                        let then = all.iter().filter(|i| (from..to).contains(&i.at));
                        let then: HashSet<u32> = then.map(|import| import.id).collect();
                        self.rows(|row| then.contains(&import[row]))
                    }
                }
            }
        }
    }

    fn number(&self, kind: Number, from: f64, to: f64) -> Vec<bool> {
        let photos = &self.facts.snapshot.photos;
        let within = |number: f64| {
            if kind == Number::Hour && from > to {
                number >= from || number <= to
            } else {
                (from..=to).contains(&number)
            }
        };
        if kind == Number::Stars {
            let mut stars = vec![0u8; self.count()];
            for value in self.facts.snapshot.fields.values_of(fields::RATING) {
                let count = value.name.chars().count() as u8;
                for row in self.facts.rows(value) {
                    stars[row as usize] = count;
                }
            }
            return self.rows(|row| within(stars[row].into()));
        }
        let (width, height) = (&photos.width, &photos.height);
        self.rows(|row| match kind {
            Number::Megapixels => {
                // As cameras are sold: 24 for 6000 by 4000 and a few more.
                let exact = width[row] as f64 * height[row] as f64 / 1e6;
                within(exact) || from == to && exact.round() == from
            }
            Number::Megabytes => {
                let exact = photos.file_size[row] as f64 / 1e6;
                within(exact) || from == to && exact.round() == from
            }
            Number::Width => within(width[row].into()),
            Number::Height => within(height[row].into()),
            Number::Longer => within(width[row].max(height[row]).into()),
            Number::Pixels => within(width[row] as f64 * height[row] as f64),
            Number::Hour | Number::Stars => {
                let taken = photos.taken[row];
                taken != NO_DATE && within((taken.rem_euclid(DAY) / 3600) as f64)
            }
        })
    }

    fn is(&self, kind: &str) -> Vec<bool> {
        let (snapshot, photos) = (self.facts.snapshot, &self.facts.snapshot.photos);
        let flagged = |name: &str| {
            let values = snapshot
                .fields
                .values_of(snapshot.fields.flags().unwrap_or(0));
            let mut out = vec![false; self.count()];
            for value in values.into_iter().filter(|value| value.name == name) {
                self.facts
                    .rows(value)
                    .for_each(|row| out[row as usize] = true);
            }
            out
        };
        let without = |field: &dyn Fn(u32) -> bool| self.without(field);
        // Without a size, as damaged files are, it is none of them.
        let known = |row: usize| photos.width[row] > 0 && photos.height[row] > 0;
        let shape = |row: usize| match known(row) {
            true => photos.width[row] as f64 / photos.height[row] as f64,
            false => 1.0,
        };
        match kind {
            "picked" => flagged(fields::PICKED),
            "rejected" => flagged(fields::REJECTED),
            "unrated" => without(&|field| field == fields::RATING),
            "ungrouped" => without(&|field| field == fields::GROUP),
            // Neither a keyword nor a field that the user made, such as Person.
            "untagged" => {
                let fixed = [snapshot.fields.flags(), snapshot.fields.status()];
                without(&|field| field > fields::COLOR && !fixed.contains(&Some(field)))
            }
            "written" => self.rows(|row| self.facts.words.pages.contains_key(&photos.id[row])),
            "noted" => self.rows(|row| photos.notes.contains_key(&photos.id[row])),
            "captioned" => self.rows(|row| photos.captions.contains_key(&photos.id[row])),
            "portrait" => self.rows(|row| shape(row) < 0.98),
            "landscape" => self.rows(|row| shape(row) > 1.02),
            "panorama" => self.rows(|row| !(0.5..=2.0).contains(&shape(row))),
            "video" => self.rows(|row| photos.is_video(row)),
            "photo" => self.rows(|row| !photos.is_video(row)),
            "damaged" => self.rows(|row| photos.condition[row] >= Condition::Damaged),
            "guessed" => self.rows(|row| photos.guessed.contains_key(&photos.id[row])),
            "unlocated" => self.rows(|row| photos.location[row] == NO_LOCATION),
            "edited" => self.rows(|row| photos.edited.contains_key(&photos.id[row])),
            "onthisday" => {
                let taken = (0..self.count()).map(|row| photos.taken[row]);
                crate::onthisday::find(taken, self.facts.today)
            }
            _ => self.rows(|row| photos.taken[row] == NO_DATE),
        }
    }

    fn located(&mut self) -> Arc<Located> {
        let photos = &self.facts.snapshot.photos;
        let located = || Located::of(photos);
        self.places.get_or_insert_with(located).clone()
    }

    /// Photos that have nothing of this kind, which is the name of a filter or of a field.
    /// `None` if there is no such kind.
    fn missing(&mut self, kind: &str) -> Option<Vec<bool>> {
        let snapshot = self.facts.snapshot;
        let photos = &snapshot.photos;
        if let Some(field) = field_of(&snapshot.fields, kind) {
            return Some(self.without(&|other| other == field));
        }
        let texts =
            |texts: &memories_catalog::Texts| self.rows(|row| !texts.contains_key(&photos.id[row]));
        let level = match kind {
            "town" => Some(Level::Town),
            "city" => Some(Level::City),
            "state" => Some(Level::State),
            "country" => Some(Level::Country),
            "continent" => Some(Level::Continent),
            _ => None,
        };
        if let Some(level) = level {
            let located = self.located();
            return Some(located.keys(level).map(|key| key.is_none()).collect());
        }
        Some(match kind {
            // The field is there with the first of them.
            "person" | "people" | "keyword" | "keywords" | "tag" | "tags" | "group" | "groups" => {
                vec![true; self.count()]
            }
            "face" | "faces" => {
                let mut out = vec![true; self.count()];
                let faces = photos.faces.values().filter(|face| !face.told.ignored);
                let rows = faces.filter_map(|face| photos.position(face.photo));
                rows.for_each(|row| out[row] = false);
                out
            }
            "trip" | "trips" => {
                let mut out = vec![true; self.count()];
                let values = snapshot.fields.values.iter();
                let trips = values.filter(|value| value.trip.is_some());
                let rows = trips.flat_map(|value| value.photos.iter());
                let rows = rows.filter_map(|photo| photos.position(*photo));
                rows.for_each(|row| out[row] = false);
                out
            }
            "location" | "place" | "gps" => self.rows(|row| photos.location[row] == NO_LOCATION),
            "date" | "taken" | "year" | "time" | "hour" => {
                self.rows(|row| photos.taken[row] == NO_DATE)
            }
            "camera" | "device" => {
                self.rows(|row| photos.device[row] == memories_catalog::NO_DEVICE)
            }
            "lens" => self.rows(|row| photos.lens[row] == 0),
            "resolution" | "res" => self.rows(|row| photos.width[row] == 0),
            "note" | "notes" => texts(&photos.notes),
            "caption" | "captions" | "title" => texts(&photos.captions),
            "origin" => texts(&photos.origins),
            "text" | "says" => {
                self.rows(|row| !self.facts.words.pages.contains_key(&photos.id[row]))
            }
            "import" | "imports" => self.rows(|row| photos.import[row] == 0),
            _ => return None,
        })
    }

    /// Photos without any value of these fields.
    fn without(&self, field: &dyn Fn(u32) -> bool) -> Vec<bool> {
        let mut out = vec![true; self.count()];
        let values = self.facts.snapshot.fields.values.iter();
        for value in values.filter(|value| field(value.field)) {
            self.facts
                .rows(value)
                .for_each(|row| out[row as usize] = false);
        }
        out
    }

    /// `nearly` accepts names with small mistakes.
    fn word(&mut self, word: &Word, nearly: bool) -> Vec<bool> {
        let snapshot = self.facts.snapshot;
        let photos = &snapshot.photos;
        let mut out = vec![false; self.count()];
        let scope = self.meant(&word.scope);
        let any = scope.is_empty();
        if scope == RESOLUTION[0] || any {
            let exact = sides(&word.text).map(|(a, b)| (a.max(b), a.min(b)));
            let size = |row: usize| (photos.width[row], photos.height[row]);
            let same = |(a, b): (u32, u32)| Some((a.max(b), a.min(b))) == exact;
            if exact.is_some() {
                out = self.rows(|row| same(size(row)));
            }
            if !any {
                // Until it is typed completely.
                return match out.contains(&true) {
                    true => out,
                    false => self.rows(|row| begins_with(&word.text, size(row))),
                };
            }
        }
        for field in &snapshot.fields.fields {
            let own = plain(&field.name);
            // Also "people:" and "keywords:".
            if !(any || own == scope || format!("{own}s") == scope) || field.id == fields::RATING {
                continue;
            }
            let values = snapshot.fields.values_of(field.id).into_iter();
            for value in values.filter(|value| word.fits(&value.name, nearly)) {
                self.facts
                    .rows(value)
                    .for_each(|row| out[row as usize] = true);
            }
        }
        if any || ["camera", "device"].contains(&scope) {
            let devices = snapshot.devices.iter();
            let devices = devices.filter(|device| word.fits(&device.name, nearly));
            let devices: HashSet<u32> = devices.map(|device| device.id).collect();
            mark(&mut out, &photos.device, &devices);
        }
        if any || scope == "lens" {
            let lenses = snapshot.lenses.iter();
            let lenses = lenses.filter(|lens| word.fits(&lens.name, nearly));
            let lenses: HashSet<u32> = lenses.map(|lens| lens.id).collect();
            mark(&mut out, &photos.lens, &lenses);
        }
        for (texts, names) in [
            (&photos.notes, ["note", "notes"]),
            (&photos.captions, ["caption", "title"]),
            (&photos.origins, ["origin", "origin"]),
        ] {
            if any || names.contains(&scope) {
                let found = texts.iter().filter(|(_, text)| word.fits(text, nearly));
                let rows = found.filter_map(|(photo, _)| photos.position(*photo));
                rows.for_each(|row| out[row] = true);
            }
        }
        if any || TEXT.contains(&scope) {
            let wanted = folded(&word.text);
            let pages = self.facts.words.pages.iter();
            let found = pages.filter(|(_, page)| match nearly {
                true => word.fits(page.plain(), true),
                false => reading::has(page.plain(), &wanted, word.phrase),
            });
            let rows = found.filter_map(|(photo, _)| photos.position(*photo));
            rows.for_each(|row| out[row] = true);
        }
        if any || scope == "folder" {
            let folders = snapshot.folders.iter();
            let folders = folders.filter(|f| word.fits(&f.path.to_string_lossy(), nearly));
            let folders: HashSet<_> = folders.map(|folder| folder.id).collect();
            mark(&mut out, &photos.folder, &folders);
        }
        if any && !nearly && (word.taken.is_some() || word.month.is_some()) {
            for (out, &taken) in out.iter_mut().zip(&photos.taken) {
                let month = || {
                    let key = Criterion::Month.key(taken, 0, memories_core::FolderId(0));
                    word.month == Some(key.rem_euclid(12))
                };
                let within = |(from, to)| (from..to).contains(&taken);
                *out |= taken != NO_DATE
                    && (word.taken.is_some_and(within) || word.month.is_some() && month());
            }
        }
        let levels = match scope {
            "" | "place" | "location" => 0..6,
            "town" => 0..2,
            "city" => 2..3,
            "state" => 3..4,
            "country" => 4..5,
            "continent" => 5..6,
            _ => 0..0,
        };
        if !levels.is_empty() {
            let located = self.located();
            let mut known: HashMap<i64, bool> = HashMap::new();
            let mut fits = |key: i64| {
                let name = || memories_places::name(key).is_some_and(|n| word.fits(n, nearly));
                *known.entry(key).or_insert_with(name)
            };
            let places = located.places.iter();
            let places = places.map(|keys| keys[levels.clone()].iter().flatten().any(|k| fits(*k)));
            let places: Vec<bool> = places.collect();
            if places.contains(&true) {
                let rows = out.iter_mut().zip(&located.rows);
                rows.for_each(|(out, place)| *out |= places[*place as usize]);
            }
        }
        // Folders inside those of the library are only in the paths.
        let paths = ["file", "folder", "path"].contains(&scope);
        let numbered = any && word.text.contains(|c: char| c.is_ascii_digit() || c == '_');
        if !nearly && (paths || numbered && word.taken.is_none()) {
            let files = self.files;
            let paths = self.read.get_or_insert_with(files);
            // Every name is looked at, and the user waits.
            let crew = memories_scheduler::Crew::take(2);
            let threads = crew.as_ref().map_or(1, |crew| crew.threads());
            let parts: Vec<_> = paths.chunks(PATHS_AT_ONCE).collect();
            let found = memories_scheduler::each(threads, &parts, |paths| {
                // Files of the same folder are next to each other.
                let (mut last, mut found) = (("", false), Vec::new());
                for (photo, path) in *paths {
                    let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
                    let fits = match scope {
                        "folder" => {
                            if last.0 != folder {
                                last = (folder, word.fits(folder, false));
                            }
                            last.1
                        }
                        "path" => word.fits(path, false),
                        // "1234" for IMG_1234.
                        _ => has_letters(name, &word.text),
                    };
                    if fits {
                        found.extend(photos.position(*photo));
                    }
                }
                found
            });
            found.into_iter().flatten().for_each(|row| out[row] = true);
        }
        out
    }

    /// The photos in all folders inside those of the library whose names a word without a
    /// filter fits, also before it is typed to its end.
    fn inner_folders(&mut self, word: &Word) -> Vec<bool> {
        let mut out = vec![false; self.count()];
        if !word.scope.is_empty() || word.text.chars().count() < 2 {
            return out;
        }
        let photos = &self.facts.snapshot.photos;
        let read = self.read.get_or_insert_with(self.files);
        // There are far fewer folders than photos.
        let mut known: HashMap<&str, bool> = HashMap::new();
        let mut last = ("", false);
        for (photo, path) in read.iter() {
            let Some((folders, _)) = path.rsplit_once('/') else {
                continue;
            };
            let fits = || folders.split('/').any(|name| word.fits(name, false));
            if last.0 != folders {
                last = (folders, *known.entry(folders).or_insert_with(fits));
            }
            if last.1 {
                if let Some(row) = photos.position(*photo) {
                    out[row] = true;
                }
            }
        }
        out
    }

    /// Where [`Search::hints`] looks for a word without a filter, and [`Search::word`] does not:
    /// kinds such as "video" and the beginning of a year. Nobody understands suggestions for
    /// a search that finds nothing.
    fn offered(&mut self, word: &Word) -> Vec<bool> {
        let mut out = vec![false; self.count()];
        if !word.scope.is_empty() || word.text.chars().count() < 2 {
            return out;
        }
        for kind in IS.into_iter().filter(|kind| word.fits(kind, false)) {
            let found = self.is(kind);
            out.iter_mut().zip(found).for_each(|(a, b)| *a |= b);
        }
        let photos = &self.facts.snapshot.photos;
        if word.text.bytes().all(|b| b.is_ascii_digit()) && word.text.len() <= 4 {
            for (out, taken) in out.iter_mut().zip(&photos.taken) {
                let year = || crate::onthisday::civil(taken.div_euclid(DAY)).0.to_string();
                *out |= *taken != NO_DATE && year().starts_with(&word.text);
            }
        }
        out
    }

    /// What a word that is being typed can be meant to be: values of every filter that fit
    /// it. The most frequent of each filter come first, then the second of each, and so on.
    fn hints(&mut self, word: &Word, pictures: &Pictures) -> Vec<Hint> {
        let everything = word.text.is_empty() && !word.scope.is_empty();
        if word.text.chars().count() < 2 && word.scope.is_empty() {
            return Vec::new();
        }
        let fits = |name: &str| everything || word.fits(name, false);
        let any = word.scope.is_empty();
        let asked = |filters: &[&str]| any || filters.contains(&word.scope.as_str());
        let snapshot = self.facts.snapshot;
        let photos = &snapshot.photos;
        // One list for each filter, in the order in which they are offered.
        let mut kinds: Vec<Vec<Hint>> = Vec::new();

        let named = |ids: &mut dyn Iterator<Item = &u32>, names: Vec<(u32, &str)>, filter: &str| {
            let found = names.into_iter().filter(|(_, name)| fits(name));
            let found: Vec<(u32, &str)> = found.collect();
            if found.is_empty() {
                return Vec::new();
            }
            // Few of them fit, mostly.
            let fitting: HashSet<u32> = found.iter().map(|(id, _)| *id).collect();
            let mut last = (u32::MAX, fitting.contains(&u32::MAX));
            let ids = ids.copied().enumerate().filter(|(_, id)| {
                if last.0 != *id {
                    last = (*id, fitting.contains(id));
                }
                last.1
            });
            let counts = pictures.count(ids.map(|(row, id)| (id, row)));
            let found = found.into_iter().filter_map(|(id, name)| {
                let count = *counts.get(&id)?;
                Some(Hint::new(filter, name, count))
            });
            let mut found: Vec<Hint> = found.collect();
            // All of them at once, such as each camera of one maker.
            if found.len() > 1 && !word.text.is_empty() {
                let count = found.iter().map(|hint| hint.count).sum();
                let mut all = Hint::new(filter, word.text.clone(), count);
                all.all = true;
                found.push(all);
            }
            found
        };
        if asked(&["camera", "device"]) {
            let names = snapshot.devices.iter().map(|d| (d.id, d.name.as_str()));
            kinds.push(named(&mut photos.device.iter(), names.collect(), "camera"));
        }
        if asked(&["lens"]) {
            let names = snapshot.lenses.iter().map(|l| (l.id, l.name.as_str()));
            kinds.push(named(&mut photos.lens.iter(), names.collect(), "lens"));
        }
        for field in &snapshot.fields.fields {
            let own = plain(&field.name);
            let scope = self.meant(&word.scope);
            let scoped = own == scope || format!("{own}s") == scope;
            if !(any || scoped) || field.id == fields::RATING {
                continue;
            }
            // "tag" is what users see, unless they have a category with that name.
            let tag = own == "keyword" && usual_name(&snapshot.fields, "tag") == own;
            // A name of several words cannot be before a colon.
            let filter = match own.chars().all(char::is_alphanumeric) {
                _ if tag => "tag",
                true => own.as_str(),
                false => "",
            };
            let values = snapshot.fields.values_of(field.id).into_iter();
            let values = values.filter(|value| fits(&value.name)).map(|value| {
                let mut rows: Vec<u32> = self.facts.rows(value).collect();
                rows.sort_unstable();
                rows.dedup();
                let count = pictures.count_all(rows.into_iter().map(|row| row as usize));
                Hint::new(filter, value.name.clone(), count)
            });
            kinds.push(values.collect());
        }
        if RESOLUTION.contains(&word.scope.as_str()) {
            let sizes = photos.width.iter().zip(&photos.height).enumerate();
            let sizes = sizes.map(|(row, (w, h))| ((*w.max(h), *w.min(h)), row));
            let fitting = sizes.filter(|(size, _)| begins_with(&word.text, *size));
            let found = pictures.count(fitting).into_iter();
            let found = found.map(|((w, h), n)| Hint::new(RESOLUTION[0], format!("{w}x{h}"), n));
            kinds.push(found.collect());
        }
        // Around cities, and a place at any level.
        let (levels, filter) = match word.scope.as_str() {
            "" | "place" | "location" => (0..6, "place"),
            "town" => (0..2, "town"),
            "city" => (2..3, "city"),
            "near" => (2..3, "near"),
            "state" => (3..4, "state"),
            "country" => (4..5, "country"),
            "continent" => (5..6, "continent"),
            _ => (0..0, ""),
        };
        if !levels.is_empty() {
            let mut places: HashMap<&str, u32> = HashMap::new();
            let located = self.located();
            for level in levels {
                // Only a few places fit, so that the photos of others are not counted.
                let mut names: HashMap<i64, Option<&str>> = HashMap::new();
                let keys = located.places.iter().map(|keys| {
                    let name = |key| memories_places::name(key).filter(|name| fits(name));
                    keys[level]
                        .filter(|key| names.entry(*key).or_insert_with(|| name(*key)).is_some())
                });
                let keys: Vec<Option<i64>> = keys.collect();
                if keys.iter().all(Option::is_none) {
                    continue;
                }
                let rows = located.rows.iter().enumerate();
                let rows = rows.filter_map(|(row, place)| Some((keys[*place as usize]?, row)));
                for (key, count) in pictures.count(rows) {
                    if let Some(name) = names.get(&key).copied().flatten() {
                        // The same city has photos at several levels.
                        let known = places.entry(name).or_default();
                        *known = count.max(*known);
                    }
                }
            }
            let places = places.into_iter();
            kinds.push(places.map(|(n, c)| Hint::new(filter, n, c)).collect());
        }
        if asked(&["folder"]) {
            // The folders that were added, and each folder inside them.
            let roots = snapshot.folders.iter().filter_map(|folder| {
                let name = folder.path.file_name()?.to_string_lossy().into_owned();
                Some((folder.id, name))
            });
            let roots: HashMap<_, String> = roots.collect();
            let read = self.read.get_or_insert_with(self.files);
            let mut inside_of: Vec<(&str, usize)> = Vec::new();
            let mut known: HashMap<&str, bool> = HashMap::new();
            // The names that fit of the last folder. Its files are next to each other.
            let mut last: (Option<(FolderId, &str)>, Vec<&str>) = (None, Vec::new());
            // Mostly in the order of the photos.
            let mut next = 0;
            for (photo, path) in read.iter() {
                let row = match photos.id.get(next) == Some(photo) {
                    true => next,
                    false => match photos.position(*photo) {
                        Some(row) => row,
                        None => continue,
                    },
                };
                next = row + 1;
                let inside = path.rsplit_once('/').map_or("", |(folders, _)| folders);
                let folder = photos.folder[row];
                if last.0 != Some((folder, inside)) {
                    last = (Some((folder, inside)), Vec::new());
                    let root = roots.get(&folder).map(String::as_str);
                    for name in root.into_iter().chain(inside.split('/')) {
                        // A photo counts once for each name.
                        let fits = *known.entry(name).or_insert_with(|| fits(name));
                        if fits && !name.is_empty() && !last.1.contains(&name) {
                            last.1.push(name);
                        }
                    }
                }
                inside_of.extend(last.1.iter().map(|name| (*name, row)));
            }
            let found = pictures.count(inside_of).into_iter();
            kinds.push(found.map(|(n, c)| Hint::new("folder", n, c)).collect());
        }
        if asked(&["origin"]) {
            let names = photos.origins.iter().filter_map(|(photo, path)| {
                let name = path.trim_end_matches('/').rsplit('/').next()?;
                Some((name, photos.position(*photo)?))
            });
            let found = pictures
                .count(names)
                .into_iter()
                .filter(|(name, _)| fits(name));
            kinds.push(found.map(|(n, c)| Hint::new("origin", n, c)).collect());
        }
        let digits = word.text.bytes().all(|b| b.is_ascii_digit());
        if asked(&["year", "date", "taken"]) && digits && (!any || word.text.len() <= 4) {
            let dated = photos.taken.iter().enumerate();
            let dated = dated.filter(|(_, taken)| **taken != NO_DATE);
            let year = |taken: i64| crate::onthisday::civil(taken.div_euclid(DAY)).0;
            let years = pictures.count(dated.map(|(row, taken)| (year(*taken), row)));
            let years = years.into_iter();
            let years = years.map(|(year, count)| (year.to_string(), count));
            let years = years.filter(|(year, _)| year.starts_with(&word.text));
            kinds.push(years.map(|(y, c)| Hint::new("year", y, c)).collect());
        }
        if asked(&["is"]) {
            let found = IS.into_iter().filter(|kind| fits(kind)).map(|kind| {
                let found = self.is(kind);
                let count = pictures.count_all((0..found.len()).filter(|row| found[*row]));
                Hint::new("is", kind, count)
            });
            kinds.push(found.collect());
        }
        // Where the word only is in a text: in the photo, a note or a caption.
        if any {
            let wanted = folded(&word.text);
            let pages = self.facts.words.pages.iter();
            let pages = pages.filter(|(_, page)| reading::has(page.plain(), &wanted, word.phrase));
            let count = pictures.count_all(pages.filter_map(|(id, _)| photos.position(*id)));
            kinds.push(vec![Hint::new("text", word.text.clone(), count)]);
            for (texts, filter) in [(&photos.notes, "note"), (&photos.captions, "caption")] {
                let found = texts.iter().filter(|(_, text)| word.fits(text, false));
                let count = pictures.count_all(found.filter_map(|(id, _)| photos.position(*id)));
                kinds.push(vec![Hint::new(filter, word.text.clone(), count)]);
            }
        }

        for kind in &mut kinds {
            kind.retain(|hint| hint.count > 0);
            kind.sort_by(|a, b| {
                let order = a.all.cmp(&b.all).then(b.count.cmp(&a.count));
                order.then_with(|| a.name.cmp(&b.name))
            });
        }
        let longest = kinds.iter().map(Vec::len).max().unwrap_or(0);
        let rounds = (0..longest).flat_map(|at| kinds.iter().filter_map(move |k| k.get(at)));
        rounds.take(MOST_HINTS).cloned().collect()
    }
}

/// Words that a photo has to say, for showing where they are in it. Those behind a "not" and
/// those for something else are left out.
pub(crate) fn written(text: &str) -> Vec<(String, bool)> {
    fn collect(query: &Query, out: &mut Vec<(String, bool)>) {
        match query {
            Query::All(parts) | Query::Any(parts) | Query::Xor(parts) => {
                parts.iter().for_each(|p| collect(p, out));
            }
            Query::Term(Term::Word(word))
                if word.scope.is_empty() || TEXT.contains(&&*word.scope) =>
            {
                out.push((folded(&word.text), word.phrase));
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    collect(&parse(text), &mut out);
    out
}

/// Replaces the word that is being typed by a complete value, with the filter before it if
/// that has not been typed.
pub fn complete(text: &str, filter: &str, name: &str) -> String {
    let start = text
        .char_indices()
        .rev()
        .find(|(_, c)| {
            c.is_whitespace() || matches!(c, ':' | '(' | '|' | '-' | '!' | '=' | '&' | '^')
        })
        .map_or(0, |(at, c)| at + c.len_utf8());
    let quoted = name.contains(|c: char| !c.is_alphanumeric());
    let name = name.replace('"', " ");
    let before = &text[..start];
    let filter = match filter.is_empty() || before.ends_with([':', '=']) {
        true => String::new(),
        false => format!("{filter}:"),
    };
    if quoted {
        format!("{before}{filter}\"{name}\" ")
    } else {
        format!("{before}{filter}{name} ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::things::Searches;
    use memories_catalog::{Columns, Device, Field, Folder, Snapshot, Value};
    use memories_core::FolderId;
    use memories_core::PhotoId;
    use memories_testkit::Rng;
    use std::sync::Arc;

    /// 0: Rome, 2019-06-01 (Saturday) 09:00, Canon, ★★★★, keyword "Holiday"
    /// 1: Berlin, 2022-12-31 (Saturday) 23:00, iPhone, picked
    /// 2: Berlin, 2023-05-17 (Wednesday) 12:00, Canon, ★, person "Anna May"
    /// 3: nothing known, upright
    fn library() -> Snapshot {
        let at = |text: &str, hour: i64| date(text).unwrap().0 + hour * 3600;
        let berlin = [52_520_000, 13_405_000];
        let value = |id, field, name: &str, photos: &[u64]| Value {
            id,
            field,
            name: name.into(),
            photos: Arc::new(photos.iter().map(|id| PhotoId(*id)).collect()),
            things: Default::default(),
            color: 0,
            number: 0,
            emblem: 0,
            trip: None,
            unions: Default::default(),
        };
        let field = |id, name: &str| Field {
            id,
            name: name.into(),
            exclusive: false,
        };
        Snapshot {
            folders: Arc::new(vec![Folder {
                id: FolderId(1),
                path: "/home/me/Pictures".into(),
                enabled: true,
                offline: false,
                only: None,
                volume: None,
            }]),
            devices: Arc::new(vec![
                Device {
                    id: 1,
                    name: "Canon EOS R5".into(),
                },
                Device {
                    id: 2,
                    name: "Apple iPhone 15 Pro".into(),
                },
            ]),
            photos: Arc::new(Columns {
                created: Default::default(),
                directory: Default::default(),
                directories: Default::default(),
                id: (1..=4).map(PhotoId).collect(),
                folder: vec![FolderId(1); 4].into(),
                taken: vec![
                    at("2019-06-01", 9),
                    at("2022-12-31", 23),
                    at("2023-05-17", 12),
                    NO_DATE,
                ]
                .into(),
                device: vec![1, 2, 1, u32::MAX].into(),
                location: vec![[41_902_800, 12_496_400], berlin, berlin, NO_LOCATION].into(),
                width: vec![8192, 4032, 8192, 600].into(),
                height: vec![5464, 3024, 5464, 900].into(),
                source_key: vec![0; 4].into(),
                content: vec![0; 4].into(),
                file_size: vec![20_000_000, 3_000_000, 9_000_000, 100_000].into(),
                raw_size: vec![0; 4].into(),
                duration: vec![0; 4].into(),
                kinds: vec![Default::default(); 4].into(),
                name: vec![0; 4].into(),
                fingerprint: vec![0; 4].into(),
                picture: vec![0; 4].into(),
                condition: vec![Condition::Unknown; 4].into(),
                missing: vec![false; 4].into(),
                edited: Default::default(),
                facts: Default::default(),
                pairs: Default::default(),
                import: vec![1, 2, 2, 0].into(),
                shot: vec![Default::default(); 4].into(),
                lens: vec![0; 4].into(),
                notes: Default::default(),
                faces: Default::default(),
                captions: Default::default(),
                origins: Default::default(),
                guessed: Default::default(),
            }),
            fields: Arc::new(Fields {
                fields: vec![
                    field(1, "Group"),
                    field(2, "Rating"),
                    field(3, "Color"),
                    field(4, "Keyword"),
                    field(5, "Flag"),
                    field(6, "Person"),
                ],
                values: vec![
                    value(1, 2, "★", &[3]),
                    value(4, 2, "★★★★", &[1]),
                    value(6, 3, "Red", &[2]),
                    value(20, 4, "Holiday", &[1]),
                    value(21, 5, "Picked", &[2]),
                    value(22, 6, "Anna May", &[3]),
                ],
            }),
            ..Default::default()
        }
    }

    /// May 17, 2026.
    const TODAY: i64 = 20_590;

    fn run(text: &str) -> Found {
        run_in(&library(), text)
    }

    fn run_in(snapshot: &Snapshot, text: &str) -> Found {
        let names = ["2019/Trip/IMG_1234.jpg", "b.jpg", "c.jpg", "Scans/old.jpg"];
        run_among(snapshot, names, text)
    }

    fn run_among(snapshot: &Snapshot, names: [&str; 4], text: &str) -> Found {
        run_with(snapshot, names, text, false)
    }

    /// As the program does if `shown`.
    fn run_with(snapshot: &Snapshot, names: [&str; 4], text: &str, shown: bool) -> Found {
        let files = || {
            let ids = (1..).map(PhotoId);
            Arc::new(ids.zip(names.map(str::to_owned)).collect())
        };
        let facts = Facts {
            snapshot,
            words: &Default::default(),
            places: &Vec::new(),
            searches: &Searches::new(),
            spots: &Default::default(),
            today: TODAY,
        };
        match shown {
            true => find_once(facts, &files, text, &[0, 1, 2, 3], &HashMap::new()),
            false => find(facts, &files, text),
        }
    }

    /// Searches that find the same are one, with the latest words and all the times.
    #[test]
    fn searches_that_find_the_same_are_counted_together() {
        let snapshot = library();
        let all = ["berlin", "city:berlin", "is:video", "nothing like it"];
        let rows = |text: &str| run_in(&snapshot, text).rows;
        assert_eq!(rows(all[0]), rows(all[1]));
        let mut habits = Habits::default();
        let texts = [all[0], all[0], all[1], all[3], all[2]];
        for (text, now) in texts.into_iter().zip(10..) {
            habits.add(text, now);
        }
        assert_eq!(habits.0.len(), 4, "each is kept as it was typed");
        let facts = Facts {
            snapshot: &snapshot,
            words: &Default::default(),
            places: &Vec::new(),
            searches: &Searches::new(),
            spots: &Default::default(),
            today: TODAY,
        };
        let files = || Arc::new(Vec::new());
        let found = examples(facts, &files, &habits, 1).into_iter();
        let found = found.filter(|example| example.times > 0);
        let found: Vec<_> = found.map(|example| (example.text, example.times)).collect();
        let mut expected = vec![("city:berlin".to_owned(), 3)];
        if rows("is:video").iter().any(|found| *found) {
            expected.push(("is:video".to_owned(), 1));
        }
        assert_eq!(found, expected);
    }

    /// Whatever can be asked for is shown as an idea at times, and can be read again.
    #[test]
    fn all_operations_are_among_the_ideas() {
        let place = |filter: &str, name: &str| (filter.into(), name.into(), "What".into());
        let stuff = Stuff {
            scoped: vec![
                place("city", "Rome"),
                place("city", "Berlin"),
                place("camera", "\"EOS-R5\""),
                place("camera", "iphone 15"),
            ],
            years: vec![("2019".into(), "A year".into())],
        };
        for (number, maker) in MAKERS.iter().enumerate() {
            let ideas = (1..200).filter_map(|seed| maker(&stuff, &mut Dice(seed * 7919)));
            let ideas: Vec<_> = ideas.collect();
            assert!(!ideas.is_empty(), "{number}");
            let finds = |(text, _): &Part| !rows(text).is_empty();
            assert!(ideas.iter().any(finds), "{number}: {ideas:?}");
        }
        assert!(MAKERS[0](&stuff, &mut Dice(1))
            .unwrap()
            .0
            .starts_with("has("));
        // Also in what is offered for a library.
        let snapshot = library();
        let facts = Facts {
            snapshot: &snapshot,
            words: &Default::default(),
            places: &Vec::new(),
            searches: &Searches::new(),
            spots: &Default::default(),
            today: TODAY,
        };
        let files = || Arc::new(Vec::new());
        let offered = |seed| examples(facts, &files, &Habits::default(), seed);
        let texts = (1..40).flat_map(|seed| offered(seed * 7919));
        let texts: Vec<String> = texts.map(|example| example.text).collect();
        for sign in ["has(", "!has(", " or ", ") !", ") 20", " ^^ "] {
            assert!(texts.iter().any(|text| text.contains(sign)), "{sign}");
        }
    }

    /// A filter that does not exist finds nothing, and each that exists is told as one.
    #[test]
    fn all_filters_are_known() {
        let known = filters(&library().fields);
        for text in [
            "camera:canon",
            "place:berlin",
            "city:berlin",
            "country:germany",
            "folder:trip",
            "file:1234",
            "path:trip",
            "near:berlin",
            "year:2022",
            "before:2020",
            "since:2022",
            "stars:4",
            "mp:0..999",
            "is:picked",
            "person:anna",
            "keyword:holiday",
            "keywords:hol",
            "color:red",
            "colour:red",
        ] {
            assert!(!rows(text).is_empty(), "{text}");
            let filter = text.split(':').next().unwrap();
            assert!(known.iter().any(|name| name == filter), "{text}");
        }
        assert!(rows("camrea:canon").is_empty());
        assert!(!known.iter().any(|name| name == "camrea"));
    }

    fn rows(text: &str) -> Vec<usize> {
        let rows = run(text).rows.into_iter().enumerate();
        rows.filter(|(_, found)| *found)
            .map(|(row, _)| row)
            .collect()
    }

    #[test]
    fn finds_what_is_meant() {
        for (text, expected) in [
            ("", &[0, 1, 2, 3][..]),
            ("rome", &[0]),
            ("BERLIN canon", &[2]),
            ("germany", &[1, 2]),
            ("berlin or rome -canon", &[1, 2]),
            ("(berlin | rome) -canon", &[1]),
            ("not (canon or iphone)", &[3]),
            ("canon, iphone", &[0, 1, 2]),
            ("\"eos r5\"", &[0, 2]),
            ("camera:\"os r\"", &[0, 2]),
            ("camera:rome", &[]),
            ("place:rome", &[0]),
            ("country:italy", &[0]),
            ("city:italy", &[]),
            ("keyword:hol", &[0]),
            ("person:anna", &[2]),
            // The month, and Anna May.
            ("may", &[2]),
            ("june", &[0]),
            ("2019", &[0]),
            ("2022..2023", &[1, 2]),
            ("..2022", &[0, 1]),
            ("2023-05-17..", &[2]),
            ("before:2022-12-31", &[0]),
            ("until:2022-12-31", &[0, 1]),
            ("after:2019", &[1, 2]),
            ("saturday", &[0, 1]),
            ("weekend -berlin", &[0]),
            ("hour:22..4", &[1]),
            ("hour<12", &[0]),
            ("★★★★", &[0]),
            ("★★", &[]),
            ("4 stars", &[0]),
            ("stars:1", &[2]),
            ("stars<4", &[1, 2, 3]),
            ("stars:1..3", &[2]),
            ("mp>20", &[0, 2]),
            ("mp:12", &[1]),
            ("size>=9mb", &[0, 2]),
            ("width<1000", &[3]),
            ("near:rome", &[0]),
            ("near:potsdam,60km", &[1, 2]),
            ("near:nowhere", &[]),
            ("is:picked", &[1]),
            ("is:unrated", &[1, 3]),
            ("is:untagged", &[1, 3]),
            // Without a value: whatever there is, and with a sign before it nothing at all.
            ("camera:", &[0, 1, 2]),
            ("!location:", &[3]),
            ("!device: -date: !city:", &[3]),
            ("NOT Camera:", &[3]),
            ("!stars:", &[1, 3]),
            ("person:", &[2]),
            ("!person: berlin", &[1]),
            ("!people:", &[0, 1, 3]),
            ("!person:anna", &[0, 1, 3]),
            // The same with brackets, and other ways to say it.
            ("has(person)", &[2]),
            ("has:person !has(tag)", &[2]),
            ("has(person or tag)", &[0, 2]),
            // Both ways to write it.
            ("has(color)", &[1]),
            ("!has(colour)", &[0, 2, 3]),
            ("!colour:", &[0, 2, 3]),
            ("has(tag, location) !has(person)", &[0, 1]),
            ("!has(group)", &[0, 1, 2, 3]),
            ("has:group:", &[]),
            ("has:tag: has:nothing", &[0]),
            ("!has:person: has:tag:holiday", &[0]),
            ("has:person:\"anna may\"", &[2]),
            ("person(anna may)", &[2]),
            ("person(\"anna may\" or bert)", &[2]),
            // As programmers write it. The first of these binds the closest.
            ("person:anna || tag:holiday", &[0, 2]),
            ("canon&&berlin", &[2]),
            ("rome||iphone", &[0, 1]),
            ("canon ^^ berlin", &[0, 1]),
            ("canon xor berlin xor iphone", &[0]),
            ("rome || canon ^^ berlin && iphone", &[0, 1, 2]),
            ("city(rome ^^ berlin)", &[0, 1, 2]),
            ("camera==\"EOS R5\"", &[0, 2]),
            ("camera!=canon", &[1, 3]),
            ("stars!=4&&stars>=1", &[2]),
            ("rome ^^", &[0]),
            ("!person(anna)", &[0, 1, 3]),
            ("tag:holiday", &[0]),
            ("city(rome or berlin) !camera(canon)", &[1]),
            ("city(!rome) has(city)", &[1, 2]),
            ("camera:(canon or iphone)", &[0, 1, 2]),
            ("stars(1..3)", &[2]),
            ("near(potsdam, 60km)", &[1, 2]),
            ("not(rome or berlin)", &[3]),
            ("person(ann", &[2]),
            ("city((rome", &[0]),
            ("has()", &[0, 1, 2, 3]),
            ("!(rome or berlin)", &[3]),
            // Nothing is asked for yet.
            ("!near:", &[0, 1, 2, 3]),
            ("rome mp:", &[0]),
            ("is:portrait", &[3]),
            ("is:unlocated is:undated", &[3]),
            ("1234", &[0]),
            ("file:old", &[3]),
            ("folder:scans", &[3]),
            // Mistakes, but only if nothing fits.
            ("hollid", &[0]),
            ("gemrany", &[1, 2]),
            ("\"eso r5\"", &[]),
            ("\"canno eos\"", &[0, 2]),
            ("rmoe", &[0]),
            ("holidya", &[0]),
            ("berlln", &[1, 2]),
            ("iphne", &[1]),
            ("xyzzy", &[]),
        ] {
            assert_eq!(rows(text), expected, "{text}");
        }
    }

    /// Once the answer is known, nothing else is looked for. The names of files are the slowest.
    #[test]
    fn a_search_stops_as_soon_as_it_knows() {
        let snapshot = library();
        let facts = Facts {
            snapshot: &snapshot,
            words: &Default::default(),
            places: &Vec::new(),
            searches: &Searches::new(),
            spots: &Default::default(),
            today: TODAY,
        };
        let found = |text| {
            let files = &|| panic!("the names of the files are not needed");
            find(facts, files, text).rows
        };
        assert_eq!(found("file:old && is:video "), [false; 4]);
        assert_eq!(found("file:old || width>0 "), [true; 4]);
        assert_eq!(
            found("(file:old || folder:scans) stars>=1 is:portrait "),
            [false; 4]
        );
    }

    /// Whatever is offered for a word is also found without its filter.
    #[test]
    fn a_word_finds_what_its_hints_offer() {
        for text in [
            "video", "portrait", "picke", "unrat", "trip", "20", "202", "scans",
        ] {
            let found = run(text);
            let hints = found.hints.iter().any(|hint| hint.count > 0);
            assert_eq!(
                found.rows.contains(&true),
                hints,
                "{text}: {:?}",
                found.hints
            );
        }
        assert_eq!(rows("portrait"), [3]);
        assert_eq!(rows("trip"), [0]);
        assert_eq!(rows("202"), [1, 2]);
        assert_eq!(rows("berlin portrait"), []);
        // The photos of all folders that fit are there before a name is complete, also
        // beside something else that fits.
        let names = [
            "2019/Berlinale/a.jpg",
            "Zugspitze 2019/b.jpg",
            "x/Zugspitze 2020/c.jpg",
            "d.jpg",
        ];
        let rows = |text: &str| {
            let found = run_among(&library(), names, text).rows;
            let rows = found.iter().enumerate().filter(|(_, found)| **found);
            rows.map(|(row, _)| row).collect::<Vec<_>>()
        };
        for text in ["zug", "zugs", "zugspitze", "folder:zugs"] {
            assert_eq!(rows(text), [1, 2], "{text}");
        }
        assert_eq!(rows("zugspitze 2020"), [2]);
        assert!(rows("berlin").contains(&0));
    }

    /// Two words that no photo has together show those that have one of them, not nothing
    /// below a list of suggestions. Suggestions are for what goes together, if there is any.
    #[test]
    fn words_that_no_photo_has_together_find_either() {
        let snapshot = library();
        let run = |text: &str| {
            let names = ["alpha 1/a.jpg", "alpha 2/b.jpg", "beta/c.jpg", "d.jpg"];
            run_with(&snapshot, names, text, true)
        };
        let rows =
            |found: &Found| -> Vec<usize> { (0..4).filter(|row| found.rows[*row]).collect() };
        for (text, expected, partly) in [
            ("alpha beta", &[0, 1, 2][..], true),
            ("alpha and beta", &[0, 1, 2], true),
            ("alpha canon", &[0], false),
            ("alpha germany berlin", &[1], false),
            // Two of the three words.
            ("beta canon rome", &[0, 2], true),
            // What has a filter always counts.
            ("alpha beta camera:canon", &[0, 2], true),
            ("alpha camera:canon germany", &[0, 2], true),
            ("alpha -alpha", &[], false),
            ("alpha folder:beta", &[], false),
            ("nowhere nothing", &[], false),
        ] {
            let found = run(text);
            assert_eq!(
                (rows(&found), found.partly),
                (expected.to_vec(), partly),
                "{text}"
            );
        }
        let count = |text: &str, name: &str| {
            let hints = run(text).hints.into_iter();
            hints.filter(|h| h.name == name).map(|h| h.count).max()
        };
        assert_eq!(count("germany", "Germany"), Some(2));
        assert_eq!(count("alpha germany", "Germany"), Some(1));
        assert_eq!(
            count("alpha bet", "beta"),
            Some(1),
            "it is there, but not with the other"
        );
    }

    /// The numbers of the hints are those of what is found: each picture once.
    #[test]
    fn copies_are_not_counted_in_the_hints() {
        let snapshot = library();
        let words = Default::default();
        let facts = Facts {
            snapshot: &snapshot,
            words: &words,
            places: &Vec::new(),
            searches: &Searches::new(),
            spots: &Default::default(),
            today: TODAY,
        };
        let files = || {
            let ids = (1..=4).map(PhotoId);
            Arc::new(ids.map(|id| (id, "Trip/a.jpg".to_owned())).collect())
        };
        // 2 is a copy of 0, and 3 is hidden.
        let (once, versions) = ([0, 1], HashMap::from([(0, vec![0, 2])]));
        for (text, name, count) in [
            ("camera:", "Canon EOS R5", 1),
            ("folder:trip", "Trip", 2),
            ("city:", "Berlin", 2),
            ("is:portr", "portrait", 0),
        ] {
            let hints = find_once(facts, &files, text, &once, &versions).hints;
            let hint = hints.iter().find(|hint| hint.name == name);
            assert_eq!(hint.map_or(0, |hint| hint.count), count, "{text} {hints:?}");
        }
    }

    /// Groups are filters like all others, in brackets, turned around and one inside another.
    #[test]
    fn groups_go_together_with_every_filter() {
        let mut snapshot = library();
        let known = Arc::make_mut(&mut snapshot.fields);
        for (id, name, photos) in [(30, "Alps", [1, 2]), (31, "Best of all", [2, 3])] {
            known.values.push(Value {
                id,
                field: fields::GROUP,
                name: name.into(),
                photos: Arc::new(photos.map(PhotoId).into()),
                things: Default::default(),
                color: 0,
                number: 0,
                emblem: 0,
                trip: None,
                unions: Default::default(),
            });
        }
        for (text, expected) in [
            ("group:alps", &[0, 1][..]),
            ("group:alps group:best", &[1]),
            ("group:alps and group:\"best of all\"", &[1]),
            ("group:alps or group:best", &[0, 1, 2]),
            ("group:alps !group:best", &[0]),
            ("!(group:alps group:best)", &[0, 2, 3]),
            ("!(group:alps | group:best)", &[3]),
            (
                "(group:alps !group:best) or (group:best !group:alps)",
                &[0, 2],
            ),
            ("(group:alps or person:anna) !camera:iphone", &[0, 2]),
            ("group:best (stars:1 or is:picked) city:berlin", &[1, 2]),
            ("!(group:alps or (person: !location:rome))", &[3]),
            ("!!group:alps", &[0, 1]),
            ("!group:", &[3]),
        ] {
            let found = run_in(&snapshot, text).rows;
            let found: Vec<usize> = (0..found.len()).filter(|row| found[*row]).collect();
            assert_eq!(found, expected, "{text}");
        }
    }

    /// Each word that a query can have.
    #[test]
    fn every_kind_of_word_works() {
        for (text, expected) in [
            // Without a space, and with quotes before the comma.
            ("canon,iphone", &[0, 1, 2][..]),
            ("rome,xyzzy", &[0]),
            ("near:rome,100", &[0]),
            ("near:rome,1500", &[0, 1, 2]),
            ("near:rome,0", &[]),
            ("near:rome,1500km,xyzzy", &[0, 1, 2]),
            ("near:rome,berlin", &[0, 1, 2]),
            ("near:rome,2023-05", &[0, 2]),
            ("near:\"rome\",1500", &[0, 1, 2]),
            ("near:\"rome,1500\"", &[0, 1, 2]),
            ("Near:\"Rome\"", &[0]),
            ("near:\"rome\",1500 -canon", &[1]),
            ("(\"eos r5\",iphone) 2022", &[1]),
            ("!canon", &[1, 3]),
            ("- canon", &[0, 2]),
            ("--canon", &[0, 2]),
            ("not not canon", &[0, 2]),
            ("canon and rome", &[0]),
            ("CANON OR Rome AND 2019", &[0, 2]),
            ("canon (2019 or (berlin 2023))", &[0, 2]),
            ("-(berlin canon)", &[0, 1, 3]),
            ("rome|2023", &[0, 2]),
            ("camera:canon", &[0, 2]),
            ("Device:Canon", &[0, 2]),
            ("camera:2019", &[]),
            ("keywords:holiday", &[0]),
            ("keyword:anna", &[]),
            ("state:berlin", &[1, 2]),
            ("location:germany", &[1, 2]),
            ("continent:europe", &[0, 1, 2]),
            ("country:rome", &[]),
            ("folder:pictures", &[0, 1, 2, 3]),
            ("folder:trip", &[0]),
            ("path:img", &[0]),
            ("file:trip", &[]),
            ("file:1234", &[0]),
            ("img_1234", &[0]),
            ("nothing:rome", &[]),
            ("2023-05", &[2]),
            ("2023-05-17", &[2]),
            ("2023-05-18", &[]),
            ("-2023", &[0, 1, 3]),
            ("year:2019", &[0]),
            ("date:2019..2022", &[0, 1]),
            ("taken:2023-05", &[2]),
            ("before:2019", &[]),
            ("until:2019", &[0]),
            ("after:2022-12-30", &[1, 2]),
            ("after:2022-12-31", &[2]),
            ("since:2022-12-31", &[1, 2]),
            ("from:2023", &[2]),
            // There are no such days.
            ("2023-02-31", &[]),
            ("before:2023-02-31", &[]),
            ("jun", &[0]),
            ("december", &[1]),
            ("wednesday", &[2]),
            ("sunday", &[]),
            ("hour:9", &[0]),
            ("hour:9..12", &[0, 2]),
            ("time>=12", &[1, 2]),
            ("hour:23..9", &[0, 1]),
            ("*", &[2]),
            ("****", &[0]),
            ("★★★★★", &[]),
            ("rating:4", &[0]),
            ("stars>=1", &[0, 2]),
            ("stars=4", &[0]),
            ("stars>4", &[]),
            ("stars<=1", &[1, 2, 3]),
            ("stars:0", &[1, 3]),
            ("0 stars", &[1, 3]),
            ("canon 1 star", &[2]),
            ("mp:45", &[0, 2]),
            ("mp:12.19", &[]),
            ("mp:..13", &[1, 3]),
            ("megapixels:12..13", &[1]),
            ("mb:3", &[1]),
            ("mb>=3mb", &[0, 1, 2]),
            ("mb>3", &[0, 2]),
            ("height:900", &[3]),
            ("height>900", &[0, 1, 2]),
            ("width:4032..8192", &[0, 1, 2]),
            ("resolution:4032x3024", &[1]),
            ("resolution:3024×4032", &[1]),
            ("res:4032", &[1]),
            ("4032x3024", &[1]),
            ("resolution:12mp", &[1]),
            ("resolution>=4032x3024", &[0, 1, 2]),
            ("resolution>4032x3024", &[0, 2]),
            ("resolution<4k", &[3]),
            ("resolution:4k..4032x3024", &[1]),
            ("resolution>4032", &[0, 2]),
            ("resolution:8k", &[]),
            ("resolution:x", &[]),
            ("!has(resolution)", &[]),
            ("is:rejected", &[]),
            ("IS:Picked", &[1]),
            ("is:ungrouped", &[0, 1, 2, 3]),
            ("is:landscape", &[0, 1, 2]),
            ("is:panorama", &[]),
            ("is:damaged", &[]),
            ("-is:undated", &[0, 1, 2]),
            ("is:nonsense", &[]),
        ] {
            assert_eq!(rows(text), expected, "{text}");
        }
    }

    /// What a photo of a random library is, in the plainest form.
    struct Plain {
        /// Year, month, day and hour.
        taken: Option<(i64, i64, i64, i64)>,
        weekday: usize,
        camera: Option<usize>,
        place: Option<usize>,
        size: (u32, u32),
        bytes: u64,
        stars: usize,
        keywords: Vec<usize>,
        flag: Option<usize>,
        damaged: bool,
    }

    const CAMERAS: [&str; 3] = ["Canon EOS R5", "Nikon Z8", "iPhone 15"];
    const KEYWORDS: [&str; 4] = ["Holiday", "Dog", "Red Car", "Übung"];
    const PLACES: [(&str, &str, [i32; 2]); 3] = [
        ("Rome", "Italy", [41_902_800, 12_496_400]),
        ("Berlin", "Germany", [52_520_000, 13_405_000]),
        ("Tokyo", "Japan", [35_689_500, 139_691_700]),
    ];

    fn random_photos(rng: &mut Rng, count: usize) -> Vec<Plain> {
        // The calendar, day by day from 1970, a Thursday.
        let mut calendar = Vec::new();
        for year in 1970..2026 {
            let leap = year % 4 == 0 && year % 100 != 0 || year % 400 == 0;
            let february = if leap { 29 } else { 28 };
            let lengths = [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
            for (month, length) in (1..).zip(lengths) {
                calendar.extend((1..=length).map(|day| (year, month, day)));
            }
        }
        let mut below = |n: usize| rng.below(n as u64) as usize;
        let photos = (0..count).map(|_| {
            let day = calendar.len() - 1 - below(2000);
            let (year, month, date) = calendar[day];
            let sizes = [(6000, 4000), (4000, 6000), (800, 800), (9000, 2000), (0, 0)];
            Plain {
                taken: (below(8) > 0).then(|| (year, month, date, below(24) as i64)),
                weekday: (day + 3) % 7,
                camera: Some(below(4)).filter(|i| *i < 3),
                place: Some(below(4)).filter(|i| *i < 3),
                size: sizes[below(5)],
                bytes: below(30_000_000) as u64,
                stars: below(6),
                keywords: (0..4).filter(|_| below(4) == 0).collect(),
                flag: Some(below(3)).filter(|i| *i < 2),
                damaged: below(5) == 0,
            }
        });
        photos.collect()
    }

    fn as_library(photos: &[Plain]) -> Snapshot {
        let mut out = library();
        let columns = Arc::make_mut(&mut out.photos);
        let count = photos.len();
        let seconds = |p: &Plain| {
            p.taken.map_or(NO_DATE, |(year, month, day, hour)| {
                // Counted in another way than the search does it.
                let years =
                    (1970..year).map(|y| 365 + (y % 4 == 0 && y % 100 != 0 || y % 400 == 0) as i64);
                let leap = (year % 4 == 0 && year % 100 != 0 || year % 400 == 0) as i64;
                let lengths = [31, 28 + leap, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
                let months: i64 = lengths[..month as usize - 1].iter().sum();
                (years.sum::<i64>() + months + day - 1) * 86_400 + hour * 3600 + 1799
            })
        };
        let of = |wanted: &dyn Fn(&Plain) -> bool| -> Arc<Vec<PhotoId>> {
            let rows = (1..).zip(photos).filter(|(_, p)| wanted(p));
            Arc::new(rows.map(|(id, _)| PhotoId(id)).collect())
        };
        columns.id = (1..=count as u64).map(PhotoId).collect();
        columns.folder = vec![FolderId(1); count].into();
        columns.taken = photos.iter().map(seconds).collect();
        let camera = |p: &Plain| p.camera.map_or(u32::MAX, |i| i as u32);
        columns.device = photos.iter().map(camera).collect();
        let place = |p: &Plain| p.place.map_or(NO_LOCATION, |i| PLACES[i].2);
        columns.location = photos.iter().map(place).collect();
        columns.width = photos.iter().map(|p| p.size.0).collect();
        columns.height = photos.iter().map(|p| p.size.1).collect();
        columns.file_size = photos.iter().map(|p| p.bytes).collect();
        let condition = |p: &Plain| match p.damaged {
            true => Condition::Damaged,
            false => Condition::Good,
        };
        columns.condition = photos.iter().map(condition).collect();
        columns.source_key = vec![0; count].into();
        columns.content = vec![0; count].into();
        columns.fingerprint = vec![0; count].into();
        columns.picture = vec![0; count].into();
        columns.missing = vec![false; count].into();
        columns.kinds = vec![Default::default(); count].into();
        let cameras = (0..).zip(CAMERAS).map(|(id, name)| Device {
            id,
            name: name.into(),
        });
        out.devices = Arc::new(cameras.collect());
        let mut values = Vec::new();
        let mut add = |field, name: String, photos| {
            values.push(Value {
                id: values.len() as u32 + 1,
                field,
                name,
                photos,
                things: Default::default(),
                color: 0,
                number: 0,
                emblem: 0,
                trip: None,
                unions: Default::default(),
            })
        };
        for stars in 1..=5 {
            add(2, "★".repeat(stars), of(&|p| p.stars == stars));
        }
        for (i, name) in KEYWORDS.iter().enumerate() {
            add(4, (*name).into(), of(&|p| p.keywords.contains(&i)));
        }
        for (i, name) in ["Picked", "Rejected"].iter().enumerate() {
            add(5, (*name).into(), of(&|p| p.flag == Some(i)));
        }
        Arc::make_mut(&mut out.fields).values = values;
        out
    }

    type Fits = Box<dyn Fn(&Plain) -> bool>;

    /// A word and what it means.
    fn random_word(rng: &mut Rng) -> (String, Fits) {
        let mut below = |n: usize| rng.below(n as u64) as usize;
        let ops = ["<", "<=", ">", ">=", ":", ".."];
        let op = ops[below(6)];
        // A number compared as the operator says it, or a range of ten.
        let compare = move |a: f64, b: f64| match op {
            "<" => a < b,
            "<=" => a <= b,
            ">" => a > b,
            ">=" => a >= b,
            ":" => a == b,
            _ => (b..=b + 10.0).contains(&a),
        };
        let typed = |name: &str, n: usize| match op {
            ".." => format!("{name}:{n}..{}", n + 10),
            op => format!("{name}{op}{n}"),
        };
        match below(16) {
            0 => {
                let i = below(3);
                let words = ["canon", "camera:nik", "\"PHONE 1\""];
                (words[i].into(), Box::new(move |p| p.camera == Some(i)))
            }
            1 => {
                let i = below(4);
                let words = ["holi", "keyword:dog", "keyword:\"red car\"", "ubung"];
                let fits = move |p: &Plain| p.keywords.contains(&i);
                (words[i].into(), Box::new(fits))
            }
            2 => {
                let (i, country) = (below(3), below(2) == 0);
                let (town, land, _) = PLACES[i];
                let name = if country { land } else { town };
                (name.into(), Box::new(move |p| p.place == Some(i)))
            }
            // Seldom, because it looks at the names of all towns.
            3 if below(10) == 0 => {
                let i = below(3);
                let text = format!("near:{},{}km", PLACES[i].0, 50 + below(300));
                (text, Box::new(move |p| p.place == Some(i)))
            }
            4 => {
                let n = below(6);
                let fits = move |p: &Plain| compare(p.stars as f64, n as f64);
                (typed("stars", n), Box::new(fits))
            }
            5 => {
                let n = [600, 800, 4000, 8990][below(4)];
                let fits = move |p: &Plain| compare(p.size.0.into(), n as f64);
                (typed("width", n), Box::new(fits))
            }
            6 => {
                let n = [800, 2000, 5990][below(3)];
                let fits = move |p: &Plain| compare(p.size.1.into(), n as f64);
                (typed("height", n), Box::new(fits))
            }
            7 => {
                let n = below(30);
                let fits = move |p: &Plain| {
                    let mb = p.bytes as f64 / 1e6;
                    // Without an operator it is rounded.
                    compare(if op == ":" { mb.round() } else { mb }, n as f64)
                };
                (typed("mb", n), Box::new(fits))
            }
            8 => {
                let (from, to) = (below(24) as i64, below(24) as i64);
                let fits = move |p: &Plain| {
                    // Hour by hour, over midnight if need be.
                    let hours = (0..24).map(|i| (from + i) % 24);
                    let mut within = hours.take((to - from).rem_euclid(24) as usize + 1);
                    p.taken.is_some_and(|t| within.any(|hour| hour == t.3))
                };
                (format!("hour:{from}..{to}"), Box::new(fits))
            }
            9 => {
                let i = below(7);
                let fits = move |p: &Plain| p.taken.is_some() && p.weekday == i;
                (WEEKDAYS[i].into(), Box::new(fits))
            }
            10 => {
                let i = below(12);
                let fits = move |p: &Plain| p.taken.is_some_and(|t| t.1 == i as i64 + 1);
                (MONTHS[i][..3].into(), Box::new(fits))
            }
            11..=13 => {
                // As exact as it was typed.
                let exact = 1 + below(3);
                let day = [
                    2020 + below(6) as i64,
                    1 + below(12) as i64,
                    1 + below(28) as i64,
                ];
                let text = [
                    format!("{}", day[0]),
                    format!("{}-{:02}", day[0], day[1]),
                    format!("{}-{:02}-{:02}", day[0], day[1], day[2]),
                ];
                let forms = ["", "before:", "until:", "after:", "since:", "date:"];
                let form = forms[below(6)];
                let fits = move |p: &Plain| {
                    let Some((year, month, date, _)) = p.taken else {
                        return false;
                    };
                    let order = [year, month, date][..exact].cmp(&day[..exact]);
                    match form {
                        "before:" => order.is_lt(),
                        "until:" => order.is_le(),
                        "after:" => order.is_gt(),
                        "since:" => order.is_ge(),
                        _ => order.is_eq(),
                    }
                };
                (format!("{form}{}", text[exact - 1]), Box::new(fits))
            }
            14 => {
                let (from, to) = (2020 + below(6) as i64, 2020 + below(6) as i64);
                let fits = move |p: &Plain| p.taken.is_some_and(|t| (from..=to).contains(&t.0));
                (format!("{from}..{to}"), Box::new(fits))
            }
            _ => {
                let ratio = |p: &Plain| match p.size {
                    (0, _) | (_, 0) => 1.0,
                    (width, height) => width as f64 / height as f64,
                };
                // Not the last one, "onthisday": it depends on how many others there are.
                let fits: Fits = match IS[below(IS.len() - 1)] {
                    "picked" => return ("is:picked".into(), Box::new(|p| p.flag == Some(0))),
                    "rejected" => return ("is:rejected".into(), Box::new(|p| p.flag == Some(1))),
                    "unrated" => return ("is:unrated".into(), Box::new(|p| p.stars == 0)),
                    "untagged" => {
                        return ("is:untagged".into(), Box::new(|p| p.keywords.is_empty()))
                    }
                    "portrait" => return ("is:portrait".into(), Box::new(move |p| ratio(p) < 1.0)),
                    "landscape" => {
                        return ("is:landscape".into(), Box::new(move |p| ratio(p) > 1.0))
                    }
                    "panorama" => return ("is:panorama".into(), Box::new(move |p| ratio(p) > 2.0)),
                    "video" => return ("is:video".into(), Box::new(|_| false)),
                    "photo" => return ("is:photo".into(), Box::new(|_| true)),
                    "damaged" => return ("is:damaged".into(), Box::new(|p| p.damaged)),
                    "unlocated" => return ("is:unlocated".into(), Box::new(|p| p.place.is_none())),
                    "guessed" => return ("is:guessed".into(), Box::new(|_| false)),
                    "edited" => return ("is:edited".into(), Box::new(|_| false)),
                    "noted" => return ("is:noted".into(), Box::new(|_| false)),
                    "captioned" => return ("is:captioned".into(), Box::new(|_| false)),
                    "undated" => return ("is:undated".into(), Box::new(|p| p.taken.is_none())),
                    _ => Box::new(|_| true),
                };
                ("is:ungrouped".into(), fits)
            }
        }
    }

    /// Words with `or`, `not` and brackets, as a user would type them.
    fn random_query(rng: &mut Rng, depth: usize) -> (String, Fits) {
        let mut any: Vec<Vec<Fits>> = Vec::new();
        let mut text = String::new();
        for i in 0..1 + rng.below(3) {
            if i > 0 {
                text += [" or ", ", ", " | ", ",", "|", " OR "][rng.below(6) as usize];
            }
            let mut all: Vec<Fits> = Vec::new();
            for j in 0..1 + rng.below(3) {
                if j > 0 {
                    text += [" ", " and ", "  "][rng.below(3) as usize];
                }
                let not = rng.below(3) == 0;
                if not {
                    text += ["-", "!", "not ", "NOT "][rng.below(4) as usize];
                }
                let (inside, fits) = if depth > 0 && rng.below(4) == 0 {
                    let (inside, fits) = random_query(rng, depth - 1);
                    (format!("({inside})"), fits)
                } else {
                    random_word(rng)
                };
                text += &inside;
                all.push(Box::new(move |p| fits(p) != not));
            }
            any.push(all);
        }
        let fits = move |p: &Plain| any.iter().any(|all| all.iter().all(|fits| fits(p)));
        (text, Box::new(fits))
    }

    #[test]
    fn random_queries_find_what_looking_at_each_photo_finds() {
        let mut rng = Rng(5);
        let photos = random_photos(&mut rng, 300);
        let snapshot = as_library(&photos);
        let facts = Facts {
            snapshot: &snapshot,
            words: &Default::default(),
            places: &Vec::new(),
            searches: &Searches::new(),
            spots: &Default::default(),
            today: TODAY,
        };
        let mut useful = 0;
        for depth in [0, 1, 2] {
            for _ in 0..500 {
                let (text, fits) = random_query(&mut rng, depth);
                let words = tokens(&text);
                let words = words.iter().filter(|t| matches!(t, Token::Term(_)));
                if words.count() > MOST_TERMS {
                    continue;
                }
                let found = find(facts, &Default::default, &text).rows;
                let expected: Vec<bool> = photos.iter().map(&fits).collect();
                let wrong = (0..photos.len()).find(|row| found[*row] != expected[*row]);
                assert_eq!(wrong, None, "{text}");
                useful += (expected.contains(&true) && expected.contains(&false)) as usize;
            }
        }
        assert!(useful > 750, "{useful}");
    }

    /// Pieces of searches in any order, as somebody has them who edits one.
    fn odd_text(rng: &mut Rng) -> String {
        const PIECES: [&str; 46] = [
            "rome",
            "berlin",
            "Anna",
            "may",
            "canon",
            "\"",
            "\"anna may\"",
            ":",
            "::",
            "(",
            ")",
            "|",
            "or",
            "OR",
            "and",
            "-",
            "!",
            "not",
            " ",
            " ",
            " ",
            "  ",
            "camera:",
            "person:",
            "near:",
            "is:",
            "stars:",
            "date:",
            "2019",
            "2019-13-45",
            "2019..",
            "..",
            "..2023",
            "99999999999999999999",
            "-0",
            ">=",
            "<",
            "=",
            "★",
            "★★★★★★",
            "É",
            "ß",
            "\u{200d}",
            "💚",
            "\t\n",
            "12mp",
        ];
        let count = 1 + rng.below(9);
        let mut out = String::new();
        for _ in 0..count {
            out += PIECES[rng.below(PIECES.len() as u64) as usize];
            out += ["", " "][rng.below(2) as usize];
        }
        out
    }

    #[test]
    fn any_text_can_be_searched_for_and_completed() {
        for text in [
            "berlin & canon",
            "berlin / canon",
            "berlin + : canon",
            "= berlin canon &",
        ] {
            assert_eq!(rows(text), [2], "{text}");
        }
        let mut rng = Rng(11);
        let mut completed = 0;
        for _ in 0..if cfg!(debug_assertions) { 300 } else { 200_000 } {
            let text = odd_text(&mut rng);
            let found = run(&text);
            assert_eq!(found.rows.len(), 4, "{text:?}");
            for Hint {
                filter,
                name,
                count,
                ..
            } in &found.hints
            {
                let whole = complete(&text, filter, name);
                let rows = run(&whole).rows;
                assert!(*count > 0, "{text:?} {name}");
                // Together with others it can be too much.
                if text.chars().all(|c| c.is_alphanumeric())
                    || ["is:", "near:", "camera:", "person:"].contains(&&*text)
                {
                    assert!(rows.contains(&true), "{text:?} {whole:?}");
                    completed += 1;
                }
            }
            // What it finds is not what "not" of it finds, if it is one term.
            if text.chars().all(char::is_alphanumeric)
                && !["or", "OR", "and", "not"].contains(&&*text)
            {
                let other = run(&format!("-{text}")).rows;
                let both = found.rows.iter().zip(&other).all(|(a, b)| a != b);
                assert!(both, "{text:?}");
            }
        }
        assert!(completed > 10, "{completed}");
    }

    #[test]
    fn unfinished_and_odd_text_does_no_harm() {
        for text in [
            "-", "rome or", "(rome", "rome)", "\"rome", "camera:", "rome -", "()", "rome (",
        ] {
            let expected: &[usize] = match text {
                "-" | "()" => &[0, 1, 2, 3],
                "camera:" => &[0, 1, 2],
                _ => &[0],
            };
            assert_eq!(rows(text), expected, "{text}");
        }
        let long = "(".repeat(10_000) + &"-rome ".repeat(1000) + &")".repeat(10_000);
        rows(&long);
        for text in [
            "★★★★★★★★★",
            "é:É",
            "..",
            "stars:x",
            "mp:..",
            "9999-99-99",
            "near:,",
            "\"\"",
            "İ",
        ] {
            rows(text);
        }
    }

    #[test]
    fn a_word_is_offered_for_every_filter_that_it_fits() {
        let mut library = library();
        let mut devices = library.devices.to_vec();
        devices[1].name = "Canon IXUS".into();
        library.devices = Arc::new(devices);
        library.photos = {
            let mut photos = (*library.photos).clone();
            photos.captions = Arc::new([(PhotoId(1), "At the canal".into())].into());
            Arc::new(photos)
        };
        let hints = run_in(&library, "can").hints;
        let found: Vec<(&str, &str, u32, bool)> = hints
            .iter()
            .map(|h| (h.filter.as_str(), h.name.as_str(), h.count, h.all))
            .collect();
        // One of each filter first, then the other camera and all cameras at once.
        assert_eq!(
            found,
            [
                ("camera", "Canon EOS R5", 2, false),
                ("caption", "can", 1, false),
                ("camera", "Canon IXUS", 1, false),
                ("camera", "can", 3, true),
            ]
        );
        for hint in hints {
            let text = complete("can", &hint.filter, &hint.name);
            let rows = run_in(&library, &text).rows;
            let count = rows.iter().filter(|found| **found).count();
            assert_eq!(count as u32, hint.count, "{text}");
        }
        assert!(run("20")
            .hints
            .iter()
            .any(|h| h.filter == "year" && h.name == "2019"));
    }

    #[test]
    fn suggests_names_for_the_last_word() {
        let found = |text: &str| -> Vec<(String, String, u32)> {
            let hints = run(text).hints.into_iter();
            hints.map(|h| (h.filter, h.name, h.count)).collect()
        };
        let one = |filter: &str, name: &str, count| (filter.into(), name.into(), count);
        assert!(found("canon ger").contains(&one("place", "Germany", 1)));
        assert!(found("hol")
            .iter()
            .any(|h| h.1 == "Holiday" && !h.0.is_empty()));
        // The first of each filter before the second of any.
        assert_eq!(found("ca")[0], one("camera", "Canon EOS R5", 2));
        assert!(run("germany ").hints.is_empty(), "it is complete");
        // What there is for a filter, before anything is typed.
        let names = |text: &str| -> Vec<String> {
            run(text).hints.into_iter().map(|hint| hint.name).collect()
        };
        assert_eq!(names("rome camera:")[0], "Canon EOS R5");
        assert_eq!(names("person:"), ["Anna May"]);
        assert_eq!(names("country:")[0], "Germany");
        assert_eq!(names("is:pic"), ["picked"]);
        assert_eq!(names("is:por"), ["portrait"]);
        assert!(names("camera:a").iter().all(|name| name != "Anna May"));
        assert!(names("nothing:").is_empty() && names(":").is_empty());
        assert_eq!(
            complete("canon ger", "country", "Germany"),
            "canon country:Germany "
        );
        // A filter that was typed stays as it is.
        assert_eq!(complete("town:ger", "place", "Germany"), "town:Germany ");
        assert_eq!(
            complete("-camera:ca", "camera", "Canon EOS R5"),
            "-camera:\"Canon EOS R5\" "
        );
        assert_eq!(complete("ro", "", "Rome"), "Rome ");
    }

    #[test]
    fn mistakes_are_counted() {
        for (typed, word, count) in [
            ("rome", "rome", 0),
            ("rom", "rome", 0),
            ("hollid", "holiday", 1),
            ("holdiay", "holiday", 1),
            ("oliday", "holiday", 1),
            ("barcalonna", "barcelona", 2),
            ("abc", "", 3),
            ("", "abc", 0),
        ] {
            assert_eq!(mistakes(typed, word), count, "{typed} for {word}");
        }
        assert!(!nearly_same("cat", "car") && !nearly_same("2023", "2024"));
        assert!(nearly_same("barcalonna", "barcelona") && !nearly_same("paris", "perth"));
    }

    #[test]
    fn dates_have_the_right_days() {
        for (text, day) in [
            ("1970-01-01", 0),
            ("2024-06-03", 19_877),
            ("2000-02-29", 11_016),
            ("2023-12-31", 19_722),
        ] {
            assert_eq!(date(text), Some((day * DAY, (day + 1) * DAY)));
        }
        assert_eq!(date("2023-12").unwrap().1, date("2024").unwrap().0);
        for wrong in [
            "24",
            "2024-13",
            "2024-6",
            "2024-01-32",
            "2023-02-29",
            "2024-04-31",
            "2024-",
            "20 4",
            "+024",
        ] {
            assert_eq!(date(wrong), None, "{wrong}");
        }
    }

    /// Run with: cargo test --release -p memories-engine -- --ignored --nocapture
    #[test]
    #[ignore = "measurement"]
    fn measure_a_million_photos() {
        let mut snapshot = library();
        let photos = Arc::make_mut(&mut snapshot.photos);
        const COUNT: usize = 1_000_000;
        fn grow<T: Copy>(column: &mut memories_catalog::Column<T>) {
            let old = column.to_vec();
            *column = old.into_iter().cycle().take(1_000_000).collect();
        }
        photos.id = (1..=COUNT as u64).map(PhotoId).collect();
        grow(&mut photos.folder);
        grow(&mut photos.taken);
        grow(&mut photos.device);
        grow(&mut photos.location);
        grow(&mut photos.width);
        grow(&mut photos.height);
        grow(&mut photos.file_size);
        grow(&mut photos.condition);
        let facts = Facts {
            snapshot: &snapshot,
            words: &Default::default(),
            places: &Vec::new(),
            searches: &Searches::new(),
            spots: &Default::default(),
            today: TODAY,
        };
        for text in [
            "rome",
            "berlin 2023 mp>20",
            "(berlin or rome) -canon ★★★",
            "berlln",
        ] {
            let start = std::time::Instant::now();
            let found = find(facts, &Default::default, text).rows;
            let count = found.iter().filter(|found| **found).count();
            println!("{text}: {count} photos in {:?}", start.elapsed());
        }
    }
}
