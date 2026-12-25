//! Finds photos by words: `rome 2019..2022 ★★★★ (iphone or canon) -rejected`.
//!
//! - Words next to each other all have to fit. `or`, `not` or a minus, and brackets
//!   work as expected. Several words in quotes belong together.
//! - A word fits the beginning of a word in the name of a group, keyword, color, camera,
//!   folder or place, and file names if it has a digit in it. If nothing fits, names with
//!   one or two wrong letters do. `camera:`, `folder:`, `file:`, `place:` and the name of any
//!   field of the user, such as `keyword:`, look only there.
//! - Dates: `2023`, `2023-05`, `2023-05-17`, `may`, `monday`, `weekend`, ranges such as
//!   `2019..2022-05`, `before:2020`, `after:2020-05`, and `hour:18..21`.
//! - Numbers: `stars`, `mp` (megapixels), `mb`, `width` and `height` with `:`, `>`, `<`,
//!   `>=`, `<=` or a range. `★★★` means at least so many.
//! - `near:rome` is within 30 km, and `near:rome,100` within 100 km.
//! - `is:` one of [`IS`].

use crate::things::Facts;
use memories_catalog::{fields, Condition, NO_DATE, NO_LOCATION};
use memories_cluster::{Criterion, Level};
use memories_core::PhotoId;
use std::collections::{HashMap, HashSet};

/// Gives the paths of all photos. Reads the disk, so only if they are needed.
pub(crate) type Files<'a> = &'a dyn Fn() -> Vec<(PhotoId, String)>;

pub const IS: [&str; 11] = [
    "picked",
    "rejected",
    "unrated",
    "untagged",
    "ungrouped",
    "portrait",
    "landscape",
    "panorama",
    "damaged",
    "unlocated",
    "undated",
];

/// More brackets than this inside each other are ignored.
const DEEPEST: usize = 20;
/// More words than this are ignored. Each needs a look at every photo.
const MOST_TERMS: usize = 40;
/// Names suggested for the last word.
const MOST_HINTS: usize = 5;
const NEAR_KM: f64 = 30.0;
const DAY: i64 = 86_400;

#[derive(Clone, Debug, PartialEq)]
enum Query {
    All(Vec<Query>),
    Any(Vec<Query>),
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Number {
    Stars,
    Megapixels,
    Megabytes,
    Width,
    Height,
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
fn plain(text: &str) -> String {
    let lower = text.to_lowercase();
    let mut out = String::with_capacity(lower.len());
    for letter in lower.chars() {
        out.push(match letter {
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
            '\u{307}' => continue,
            other => other,
        });
    }
    out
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

/// Days since 1970 of a day in the Gregorian calendar.
fn days(year: i64, month: i64, day: i64) -> i64 {
    // Years are counted from March.
    let y = year - (month <= 2) as i64;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    y * 365 + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) + of_year - 719_468
}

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
            let day = days(year, month, day);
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

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Open,
    Close,
    Or,
    Not,
    Term(Term),
}

/// Splits `camera:"EOS R5"` into what is before the quotes, inside, and after.
fn tokens(text: &str) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::new();
    let mut last_number: Option<u8> = None;
    let mut rest = text.trim_start();
    while let Some(first) = rest.chars().next() {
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
        let ends = |c: char| c.is_whitespace() || matches!(c, '"' | '(' | ')' | '|');
        let end = rest.find(ends).unwrap_or(rest.len());
        let (before, after) = rest.split_at(end);
        let quoted = after.strip_prefix('"').map(|inside| {
            // While it is still being typed there is no second quote.
            let end = inside.find('"').unwrap_or(inside.len());
            (&inside[..end], inside.get(end + 1..).unwrap_or(""))
        });
        let number = last_number.take();
        match quoted {
            Some((inside, after)) if before.is_empty() || before.ends_with(':') => {
                let scope = before.trim_end_matches(':');
                if !inside.trim().is_empty() {
                    out.push(Token::Term(term(scope, inside.trim(), true)));
                }
                rest = after.trim_start();
                continue;
            }
            Some((_, _)) if before.is_empty() => {}
            _ => {}
        }
        rest = after.trim_start();
        let or = before.ends_with(',');
        let before = before.trim_end_matches(',');
        match (before.to_lowercase().as_str(), number) {
            ("or", _) => out.push(Token::Or),
            ("and", _) => {}
            ("not", _) => out.push(Token::Not),
            // "4 stars" is one thing.
            ("star" | "stars", Some(count)) => {
                out.pop();
                out.push(Token::Term(Term::Number(Number::Stars, count.into(), 5.0)));
            }
            (word, _) => {
                last_number = word.parse().ok().filter(|count| (0..=5).contains(count));
                let at = word.find([':', '<', '>', '=']).filter(|at| *at > 0);
                let (scope, value) = match at {
                    Some(at) => (&word[..at], word[at..].trim_start_matches(':')),
                    None => ("", word),
                };
                // "camera:" while the rest is still being typed.
                if !value.is_empty() {
                    out.push(Token::Term(term(scope, value, false)));
                }
            }
        }
        if or {
            out.push(Token::Or);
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
                return Term::Number(Number::Stars, count.min(5) as f64, 5.0);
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
        "is" => {
            if let Some(known) = IS.into_iter().find(|known| *known == value) {
                return Term::Is(known);
            }
        }
        _ => {}
    }
    word(scope, value, phrase)
}

struct Parser {
    tokens: std::iter::Peekable<std::vec::IntoIter<Token>>,
}

impl Parser {
    fn any(&mut self, depth: usize) -> Query {
        let mut all = vec![self.all(depth)];
        while self.tokens.next_if_eq(&Token::Or).is_some() {
            all.push(self.all(depth));
        }
        // "rome or" while the rest is still being typed.
        all.retain(|part| *part != Query::All(Vec::new()));
        match all.len() {
            0 => Query::All(Vec::new()),
            1 => all.remove(0),
            _ => Query::Any(all),
        }
    }

    fn all(&mut self, depth: usize) -> Query {
        let mut parts = Vec::new();
        let mut not = false;
        while let Some(token) = self.tokens.peek() {
            let part = match token {
                Token::Or => break,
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

fn parse(text: &str) -> Query {
    let mut tokens = tokens(text);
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

/// Photos that were found, by row, and names for the last word with their photos.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Found {
    pub rows: Vec<bool>,
    pub hints: Vec<(String, u32)>,
}

struct Search<'a> {
    facts: Facts<'a>,
    files: Files<'a>,
    /// Keys of the places of all photos, at each level.
    places: Option<Vec<Vec<Option<i64>>>>,
    paths: Option<Vec<String>>,
}

/// Finds all photos if nothing was typed.
pub(crate) fn find(facts: Facts, files: Files, text: &str) -> Found {
    let mut search = Search {
        facts,
        files,
        places: None,
        paths: None,
    };
    let query = parse(text);
    let rows = search.run(&query);
    // Not after a space, because then the word is complete.
    let typing = !text.ends_with(char::is_whitespace);
    let hints = match last(&query).filter(|_| typing) {
        Some(word) => search.hints(word),
        None => Vec::new(),
    };
    Found { rows, hints }
}

fn last(query: &Query) -> Option<&Word> {
    match query {
        Query::All(parts) | Query::Any(parts) => last(parts.last()?),
        Query::Not(part) => last(part),
        Query::Term(Term::Word(word)) if !word.phrase => Some(word),
        Query::Term(_) => None,
    }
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
                for part in parts {
                    let part = self.run(part);
                    out.iter_mut().zip(part).for_each(|(a, b)| *a &= b);
                }
                out
            }
            Query::Any(parts) => {
                let mut out = vec![false; count];
                for part in parts {
                    let part = self.run(part);
                    out.iter_mut().zip(part).for_each(|(a, b)| *a |= b);
                }
                out
            }
            Query::Not(part) => {
                let mut out = self.run(part);
                out.iter_mut().for_each(|found| *found = !*found);
                out
            }
            Query::Term(term) => self.term(term),
        }
    }

    fn rows(&self, fits: impl Fn(usize) -> bool) -> Vec<bool> {
        (0..self.count()).map(fits).collect()
    }

    fn term(&mut self, term: &Term) -> Vec<bool> {
        let photos = &self.facts.snapshot.photos;
        match term {
            Term::Word(word) => {
                let found = self.word(word, false);
                if found.contains(&true) {
                    found
                } else {
                    self.word(word, true)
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
                self.rows(|row| near(photos.location[row]))
            }
            Term::Is(kind) => self.is(kind),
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
        let without = |field: &dyn Fn(u32) -> bool| {
            let mut out = vec![true; self.count()];
            for value in snapshot.fields.values.iter().filter(|v| field(v.field)) {
                self.facts
                    .rows(value)
                    .for_each(|row| out[row as usize] = false);
            }
            out
        };
        let shape = |row: usize| photos.width[row] as f64 / photos.height[row].max(1) as f64;
        match kind {
            "picked" => flagged(fields::PICKED),
            "rejected" => flagged(fields::REJECTED),
            "unrated" => without(&|field| field == fields::RATING),
            "ungrouped" => without(&|field| field == fields::GROUP),
            // Neither a keyword nor a field that the user made, such as Person.
            "untagged" => {
                without(&|field| field > fields::COLOR && Some(field) != snapshot.fields.flags())
            }
            "portrait" => self.rows(|row| shape(row) < 0.98),
            "landscape" => self.rows(|row| shape(row) > 1.02),
            "panorama" => self.rows(|row| !(0.5..=2.0).contains(&shape(row))),
            "damaged" => self.rows(|row| photos.condition[row] >= Condition::Damaged),
            "unlocated" => self.rows(|row| photos.location[row] == NO_LOCATION),
            _ => self.rows(|row| photos.taken[row] == NO_DATE),
        }
    }

    fn place_keys(&mut self) -> &[Vec<Option<i64>>] {
        let photos = &self.facts.snapshot.photos;
        self.places.get_or_insert_with(|| {
            let keys = |level| {
                let locations = photos.location.iter().copied();
                memories_places::keys(locations, level).collect()
            };
            Level::ALL.map(keys).into()
        })
    }

    /// `nearly` accepts names with small mistakes.
    fn word(&mut self, word: &Word, nearly: bool) -> Vec<bool> {
        let snapshot = self.facts.snapshot;
        let photos = &snapshot.photos;
        let mut out = vec![false; self.count()];
        let scope = word.scope.as_str();
        let any = scope.is_empty();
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
            for (out, device) in out.iter_mut().zip(&photos.device) {
                *out |= devices.contains(device);
            }
        }
        if any || scope == "folder" {
            let folders = snapshot.folders.iter();
            let folders = folders.filter(|f| word.fits(&f.path.to_string_lossy(), nearly));
            let folders: HashSet<_> = folders.map(|folder| folder.id).collect();
            for (out, folder) in out.iter_mut().zip(&photos.folder) {
                *out |= folders.contains(folder);
            }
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
        // There are far fewer places than photos.
        let mut known: HashMap<i64, bool> = HashMap::new();
        for level in levels {
            for (key, out) in self.place_keys()[level].iter().zip(&mut out) {
                let Some(key) = key.filter(|_| !*out) else {
                    continue;
                };
                let name = || memories_places::name(key).is_some_and(|n| word.fits(n, nearly));
                *out = *known.entry(key).or_insert_with(name);
            }
        }
        // Folders inside those of the library are only in the paths.
        let paths = ["file", "folder", "path"].contains(&scope);
        let numbered = any && word.text.contains(|c: char| c.is_ascii_digit() || c == '_');
        if !nearly && (paths || numbered && word.taken.is_none()) {
            let files = self.files;
            let paths = self.paths.get_or_insert_with(|| {
                let mut paths = vec![String::new(); photos.len()];
                for (photo, path) in files() {
                    if let Some(row) = photos.position(photo) {
                        paths[row] = path;
                    }
                }
                paths
            });
            for (out, path) in out.iter_mut().zip(paths) {
                let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
                *out = *out
                    || match scope {
                        "folder" => word.fits(folder, false),
                        "path" => word.fits(path, false),
                        // "1234" for IMG_1234.
                        _ => plain(name).contains(&word.text),
                    };
            }
        }
        out
    }

    /// Complete names for a word that is being typed, the most frequent first.
    fn hints(&mut self, word: &Word) -> Vec<(String, u32)> {
        if word.text.chars().count() < 2 {
            return Vec::new();
        }
        let snapshot = self.facts.snapshot;
        let mut names: HashMap<String, u32> = HashMap::new();
        let any = word.scope.is_empty();
        if any
            || snapshot
                .fields
                .fields
                .iter()
                .any(|f| plain(&f.name) == word.scope)
        {
            for value in snapshot
                .fields
                .values
                .iter()
                .filter(|v| word.fits(&v.name, false))
            {
                let mut rows: Vec<u32> = self.facts.rows(value).collect();
                rows.sort_unstable();
                rows.dedup();
                *names.entry(value.name.clone()).or_default() += rows.len() as u32;
            }
        }
        if any || word.scope == "camera" {
            let mut counts: HashMap<u32, u32> = HashMap::new();
            let devices = snapshot.photos.device.iter();
            devices.for_each(|device| *counts.entry(*device).or_default() += 1);
            for device in snapshot
                .devices
                .iter()
                .filter(|d| word.fits(&d.name, false))
            {
                let count = counts.get(&device.id).copied().unwrap_or(0);
                *names.entry(device.name.clone()).or_default() += count;
            }
        }
        if any || word.scope == "place" {
            for keys in self.place_keys() {
                let mut counts: HashMap<i64, u32> = HashMap::new();
                let keys = keys.iter().flatten();
                keys.for_each(|key| *counts.entry(*key).or_default() += 1);
                for (key, count) in counts {
                    if let Some(name) = memories_places::name(key).filter(|n| word.fits(n, false)) {
                        // The same city has photos at several levels.
                        let known = names.entry(name.to_owned()).or_default();
                        *known = count.max(*known);
                    }
                }
            }
        }
        let mut names: Vec<_> = names.into_iter().filter(|(_, count)| *count > 0).collect();
        names.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        names.truncate(MOST_HINTS);
        names
    }
}

/// Replaces the word that is being typed by a complete name.
pub fn complete(text: &str, name: &str) -> String {
    let start = text
        .char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace() || matches!(c, ':' | '(' | '|' | '-' | '!'))
        .map_or(0, |(at, c)| at + c.len_utf8());
    let quoted = name.contains(|c: char| !c.is_alphanumeric());
    let name = name.replace('"', " ");
    if quoted {
        format!("{}\"{name}\" ", &text[..start])
    } else {
        format!("{}{name} ", &text[..start])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::things::Searches;
    use crate::trips::Trips;
    use memories_catalog::{Columns, Device, Field, Fields, Folder, Snapshot, Value};
    use memories_core::FolderId;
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
                fingerprint: vec![0; 4].into(),
                picture: vec![0; 4].into(),
                condition: vec![Condition::Unknown; 4].into(),
                missing: vec![false; 4].into(),
            }),
            fields: Arc::new(Fields {
                fields: vec![
                    field(1, "Group"),
                    field(2, "Rating"),
                    field(4, "Keyword"),
                    field(5, "Flag"),
                    field(6, "Person"),
                ],
                values: vec![
                    value(1, 2, "★", &[3]),
                    value(4, 2, "★★★★", &[1]),
                    value(20, 4, "Holiday", &[1]),
                    value(21, 5, "Picked", &[2]),
                    value(22, 6, "Anna May", &[3]),
                ],
            }),
            ..Default::default()
        }
    }

    fn run(text: &str) -> Found {
        let snapshot = library();
        let files = || {
            let names = ["2019/Trip/IMG_1234.jpg", "b.jpg", "c.jpg", "Scans/old.jpg"];
            let ids = (1..).map(PhotoId);
            ids.zip(names.map(str::to_owned)).collect()
        };
        let facts = Facts {
            snapshot: &snapshot,
            places: &Vec::new(),
            searches: &Searches::new(),
            trips: &Trips::default(),
            spots: &Default::default(),
        };
        find(facts, &files, text)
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
            ("★★", &[0]),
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

    #[test]
    fn unfinished_and_odd_text_does_no_harm() {
        for text in [
            "-", "rome or", "(rome", "rome)", "\"rome", "camera:", "rome -", "()", "rome (",
        ] {
            let expected: &[usize] = match text {
                "-" | "camera:" | "()" => &[0, 1, 2, 3],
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
    fn suggests_names_for_the_last_word() {
        assert_eq!(run("canon ger").hints, [("Germany".to_owned(), 2)]);
        assert_eq!(run("hol").hints, [("Holiday".to_owned(), 1)]);
        assert_eq!(run("ca").hints[0], ("Canon EOS R5".to_owned(), 2));
        assert!(run("germany ").hints.is_empty(), "it is complete");
        assert_eq!(complete("canon ger", "Germany"), "canon Germany ");
        assert_eq!(
            complete("-camera:ca", "Canon EOS R5"),
            "-camera:\"Canon EOS R5\" "
        );
        assert_eq!(complete("ro", "Rome"), "Rome ");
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
        ] {
            assert_eq!(date(text), Some((day * DAY, (day + 1) * DAY)));
        }
        assert_eq!(date("2023-12").unwrap().1, date("2024").unwrap().0);
        for wrong in [
            "24",
            "2024-13",
            "2024-6",
            "2024-01-32",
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
            places: &Vec::new(),
            searches: &Searches::new(),
            trips: &Trips::default(),
            spots: &Default::default(),
        };
        for text in [
            "rome",
            "berlin 2023 mp>20",
            "(berlin or rome) -canon ★★★",
            "berlln",
        ] {
            let start = std::time::Instant::now();
            let found = find(facts, &Vec::new, text).rows;
            let count = found.iter().filter(|found| **found).count();
            println!("{text}: {count} photos in {:?}", start.elapsed());
        }
    }
}
