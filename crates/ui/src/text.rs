//! Text in any language with the fonts of the system, rasterized into small textures as it is
//! needed.
//!
//! Simple text goes letter by letter. Everything else is cut into pieces of one direction, one
//! script and one font, and shaped, so that letters join, marks sit where they belong, and
//! several characters can be one picture. If no font that is loaded has a character, the
//! program looks through all fonts of the system on another thread: see [`More`].

use crate::shape::Shapes;
use crate::theme::{rgb, Color};
use crate::Rect;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::{Arc, OnceLock};
use swash::scale::image::Content;
use swash::scale::{Render, ScaleContext, Source, StrikeWith};
use swash::shape::{Direction, ShapeContext};
use swash::text::cluster::{CharCluster, Emoji, Parser, Status, Token};
use swash::text::{Codepoint, Script};
use swash::zeno::{Angle, Format, Transform};
use swash::{tag_from_bytes, CacheKey, FontRef};
use unicode_bidi::BidiInfo;
use unicode_segmentation::UnicodeSegmentation;

/// Side of the square texture for letters, one byte per pixel.
pub const ATLAS: u32 = 1024;
/// The same for emoji, which have colors and so four bytes.
pub const PICTURES: u32 = 512;

/// Preferred interface fonts of each system, then common ones.
const FAMILIES: [&str; 10] = [
    "Segoe UI",
    "SF Pro Text",
    "Helvetica Neue",
    "Inter",
    "Roboto",
    "Noto Sans",
    "Ubuntu",
    "Liberation Sans",
    "DejaVu Sans",
    "Arial",
];
/// Preferred among those that have the characters that the interface font lacks.
const FALLBACKS: [&str; 20] = [
    "Apple Color Emoji",
    "Segoe UI Emoji",
    "Noto Color Emoji",
    "Segoe UI",
    "Noto Sans CJK SC",
    "Microsoft YaHei",
    "PingFang SC",
    "Hiragino Sans",
    "Yu Gothic",
    "Malgun Gothic",
    "Apple SD Gothic Neo",
    "Nirmala UI",
    "Leelawadee UI",
    "Ebrima",
    "Gadugi",
    "Myanmar Text",
    "Segoe UI Symbol",
    "Segoe UI Historic",
    "Arial Unicode MS",
    "DejaVu Sans",
];
/// They have a box for everything.
const USELESS: [&str; 4] = ["lastresort", "last resort", "adobe blank", "fallback"];
/// Loaded for one search. More scripts at once are not on any screen.
const MOST_AT_ONCE: usize = 12;
/// Lines whose layout is remembered. Then all are made again as they are needed.
const MOST_LINES: usize = 4000;

/// Places of fonts that are not in the list of [`Fonts`].
const BOLD: u16 = u16::MAX;
const ITALIC: u16 = u16::MAX - 1;
/// The star that is drawn here, because few fonts have it.
const STAR: u16 = u16::MAX - 2;
/// Of stars, wherever they are. Readable on dark and on light ground.
const GOLD: Color = rgb(0xF2B01E);

#[derive(Clone)]
struct Font {
    data: Arc<[u8]>,
    index: u32,
    offset: u32,
    key: CacheKey,
    /// It has pictures in color.
    colorful: bool,
}

impl Font {
    fn new(data: &[u8], index: u32) -> Option<Self> {
        let font = FontRef::from_index(data, index as usize)?;
        Some(Self {
            index,
            offset: font.offset,
            key: font.key,
            colorful: is_colorful(&font),
            data: data.into(),
        })
    }

    fn as_ref(&self) -> FontRef<'_> {
        FontRef {
            data: &self.data,
            offset: self.offset,
            key: self.key,
        }
    }
}

fn is_colorful(font: &FontRef) -> bool {
    let table = |name: &[u8; 4]| font.table(tag_from_bytes(name));
    // The newer form of colored outlines has no layers in the old place, and is not drawn.
    let layers = table(b"COLR").and_then(|colr| colr.get(2..4));
    table(b"CBDT").is_some()
        || table(b"sbix").is_some()
        || layers.is_some_and(|count| count != [0, 0])
}

fn has_outlines(font: &FontRef) -> bool {
    let names = [b"glyf", b"CFF ", b"CFF2"];
    let mut all = names
        .into_iter()
        .map(|name| font.table(tag_from_bytes(name)));
    all.any(|table| table.is_some())
}

/// How a piece of text looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Style {
    #[default]
    Regular,
    Bold,
    Italic,
}

/// A character that no loaded font has, and whether a picture in color is wanted.
pub type Missing = (char, bool);

/// What a search in all fonts of the system has found.
#[derive(Debug)]
pub struct More {
    fonts: Vec<Font>,
    asked: Vec<Missing>,
}

/// The fonts of the system. They are listed once, which reads the disk.
fn system() -> &'static fontdb::Database {
    static ALL: OnceLock<fontdb::Database> = OnceLock::new();
    ALL.get_or_init(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        if cfg!(target_os = "android") {
            db.load_fonts_dir("/system/fonts");
        }
        db
    })
}

impl More {
    /// Whether it has pictures in color.
    pub fn is_colorful(&self) -> bool {
        self.fonts.iter().any(|font| font.colorful)
    }

    /// Fonts for as many of these characters as possible, as few as possible. Looks into every
    /// font, so do it off the UI thread.
    pub fn find(asked: Vec<Missing>) -> Self {
        let db = system();
        // For each font which of the characters it has.
        let has = |face: &fontdb::FaceInfo| {
            db.with_face_data(face.id, |data, index| {
                let font = FontRef::from_index(data, index as usize)?;
                let (map, colorful) = (font.charmap(), is_colorful(&font));
                let drawn = colorful || has_outlines(&font);
                let each = asked.iter().map(|(c, picture)| {
                    // One without color is still better than a box.
                    let there = drawn && map.map(*c) != 0;
                    there as u32 * if *picture == colorful { 4 } else { 1 }
                });
                Some(each.collect::<Vec<u32>>())
            })?
        };
        let rank = |face: &fontdb::FaceInfo| {
            let name = face.families.first().map_or("", |(name, _)| name.as_str());
            let low = name.to_lowercase();
            if USELESS.iter().any(|useless| low.contains(useless)) {
                return None;
            }
            let known = FALLBACKS.iter().position(|known| *known == name);
            let plain = low.contains("sans") || low.contains(" ui") || low.contains("gothic");
            let place = known.unwrap_or(if plain { 40 } else { 60 });
            // Made of large pixels, and last of all because it has nearly everything.
            let pixels = low.contains("unifont") as usize * 200;
            let odd = pixels
                + face.monospaced as usize * 10
                + (face.style != fontdb::Style::Normal) as usize * 40
                + (face.weight.0.abs_diff(400) / 100) as usize * 8;
            Some(place + odd)
        };
        let mut all: Vec<_> = db
            .faces()
            .filter_map(|face| Some((face.id, rank(face)?, has(face)?)))
            .filter(|(.., has)| has.iter().any(|has| *has > 0))
            .collect();
        let mut fonts = Vec::new();
        while fonts.len() < MOST_AT_ONCE {
            // One script after the other, so that each gets a font that suits it. Otherwise
            // one that has a little of everything would win.
            let open = |n: &usize| all.iter().any(|(.., has)| has[*n] > 0);
            let Some(first) = (0..asked.len()).find(open) else {
                break;
            };
            let kind = |n: usize| (asked[n].0.script(), asked[n].1);
            let value = |has: &[u32]| {
                let own = has
                    .iter()
                    .enumerate()
                    .filter(|(n, _)| kind(*n) == kind(first));
                own.map(|(_, has)| has).sum::<u32>()
            };
            let best = all
                .iter()
                .max_by_key(|(_, rank, has)| (value(has), std::cmp::Reverse(*rank)));
            let Some((id, _, has)) = best.filter(|(.., has)| value(has) > 0).cloned() else {
                break;
            };
            fonts.extend(db.with_face_data(id, Font::new).flatten());
            // What is found needs no other font.
            for (.., others) in &mut all {
                for (other, own) in others.iter_mut().zip(&has) {
                    if *own > 0 {
                        *other = 0;
                    }
                }
            }
        }
        Self { fonts, asked }
    }
}

/// Finding and loading them reads the disk, so do it off the UI thread.
#[derive(Default)]
pub struct Fonts {
    /// The interface font, then those for characters it lacks.
    fonts: Vec<Font>,
    /// Of the family of the first one, if it has them.
    bold: Option<Font>,
    italic: Option<Font>,
    /// What was asked for.
    pub(crate) family: String,
    /// All families that can show text, for the user to choose from.
    pub(crate) families: Vec<String>,
}

impl Fonts {
    /// `family` is what the user chose, or empty for the usual font of the system.
    pub fn load(family: &str) -> Self {
        let db = system();
        fn find(db: &fontdb::Database, family: fontdb::Family) -> Option<fontdb::ID> {
            db.query(&fontdb::Query {
                families: &[family],
                ..Default::default()
            })
        }
        let named = |name: &&str| find(db, fontdb::Family::Name(name));
        let chosen = (!family.is_empty()).then_some(family);
        let main = chosen
            .iter()
            .chain(&FAMILIES)
            .find_map(named)
            .or_else(|| find(db, fontdb::Family::SansSerif))
            .or_else(|| db.faces().next().map(|face| face.id));
        let load = |id| db.with_face_data(id, Font::new).flatten();
        let family_of = |id| db.face(id)?.families.first().map(|(name, _)| name.clone());
        let own = main.and_then(family_of);
        let styled = |weight, style| {
            let id = db.query(&fontdb::Query {
                families: &[fontdb::Family::Name(own.as_deref()?)],
                weight,
                style,
                ..Default::default()
            })?;
            // The closest one is found, which can be the plain one.
            let face = db.face(id)?;
            let fits = match style {
                fontdb::Style::Normal => face.weight >= fontdb::Weight::SEMIBOLD,
                _ => face.style != fontdb::Style::Normal,
            };
            fits.then(|| load(id)).flatten()
        };
        let bold = styled(fontdb::Weight::BOLD, fontdb::Style::Normal);
        let italic = styled(fontdb::Weight::NORMAL, fontdb::Style::Italic);
        let readable = |face: &&fontdb::FaceInfo| {
            let letters = |data: &[u8], index: u32| {
                let map = FontRef::from_index(data, index as usize)?.charmap();
                Some("Aaz09".chars().all(|c| map.map(c) != 0))
            };
            // Vertical variants of others begin with an @.
            !face.families.iter().any(|(name, _)| name.starts_with('@'))
                && db.with_face_data(face.id, letters).flatten() == Some(true)
        };
        let faces = db
            .faces()
            .filter(|face| face.style == fontdb::Style::Normal);
        let names = faces.filter(readable).filter_map(|face| family_of(face.id));
        let mut families: Vec<String> = names.collect();
        families.sort_by_key(|name| name.to_lowercase());
        families.dedup();
        Self {
            fonts: main.and_then(load).into_iter().collect(),
            bold,
            italic,
            family: family.to_owned(),
            families,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.fonts.is_empty()
    }

    fn get(&self, slot: u16) -> Option<&Font> {
        match slot {
            BOLD => self.bold.as_ref(),
            ITALIC => self.italic.as_ref(),
            _ => self.fonts.get(slot as usize),
        }
    }

    fn own(&self, style: Style) -> Option<u16> {
        match style {
            Style::Bold if self.bold.is_some() => Some(BOLD),
            Style::Italic if self.italic.is_some() => Some(ITALIC),
            _ => None,
        }
    }

    /// The fonts to try, the best first. Emoji come from one with colors if possible.
    fn order(&self, style: Style, picture: bool) -> impl Iterator<Item = u16> + '_ {
        let count = self.fonts.len() as u16;
        let colorful = move |slot: &u16| picture && self.fonts[*slot as usize].colorful;
        let first = (0..count).filter(colorful);
        let own = self.own(style);
        first
            .chain(own)
            .chain((0..count).filter(move |slot| !colorful(slot)))
    }

    /// Font and glyph for a character.
    fn find(&self, c: char, style: Style) -> Option<(u16, u16)> {
        self.order(style, false).find_map(|slot| {
            let id = self.get(slot)?.as_ref().charmap().map(c);
            (id != 0).then_some((slot, id))
        })
    }
}

impl std::fmt::Debug for Font {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "font {} of {} bytes", self.index, self.data.len())
    }
}

impl std::fmt::Debug for Fonts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(&self.fonts).finish()
    }
}

/// What a glyph is made from. `style` only if it has to be imitated.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct GlyphKey {
    slot: u16,
    id: u16,
    size: u32,
    style: Style,
}

#[derive(Clone, Copy, Default)]
struct Glyph {
    /// Offset from the pen position, and size. Empty for spaces.
    rect: Rect,
    atlas: [f32; 4],
    colorful: bool,
}

/// A glyph in a line, from its start on the base line.
#[derive(Clone, Copy, Debug)]
struct Placed {
    slot: u16,
    id: u16,
    at: [f32; 2],
}

/// Text that is ready to be drawn.
#[derive(Debug, Default)]
struct Line {
    glyphs: Vec<Placed>,
    width: f32,
}

/// A texture that is filled from the top, row by row.
struct Page {
    side: u32,
    /// Bytes per pixel.
    bytes: u32,
    pixels: Vec<u8>,
    /// Next free position, and the height of the current row.
    pen: [u32; 2],
    row: u32,
    /// It changed and must be uploaded.
    changed: bool,
}

impl Page {
    fn new(side: u32, bytes: u32) -> Self {
        Self {
            side,
            bytes,
            pixels: Vec::new(),
            pen: [1; 2],
            row: 0,
            changed: false,
        }
    }

    fn clear(&mut self) {
        self.pixels = vec![0; (self.side * self.side * self.bytes) as usize];
        (self.pen, self.row, self.changed) = ([1; 2], 0, true);
    }

    /// Copies a glyph and returns where it is, or `None` if there is no room.
    fn keep(&mut self, [w, h]: [u32; 2], data: &[u8]) -> Option<[f32; 4]> {
        let side = self.side;
        if self.pen[0] + w + 1 > side {
            self.pen = [1, self.pen[1] + self.row + 1];
            self.row = 0;
        }
        let line = (w * self.bytes) as usize;
        let whole = self.pixels.len() == (side * side * self.bytes) as usize;
        if !whole || self.pen[1] + h + 1 > side || w + 2 > side || data.len() < line * h as usize {
            return None;
        }
        let [x, y] = self.pen;
        for (i, from) in data.chunks_exact(line).take(h as usize).enumerate() {
            let at = (((y + i as u32) * side + x) * self.bytes) as usize;
            self.pixels[at..at + line].copy_from_slice(from);
        }
        self.pen[0] += w + 1;
        self.row = self.row.max(h);
        self.changed = true;
        Some([x, y, w, h].map(|v| v as f32))
    }
}

type Known<T> = HashMap<String, T>;

pub struct Text {
    fonts: Fonts,
    context: ScaleContext,
    shaper: ShapeContext,
    glyphs: HashMap<GlyphKey, Glyph>,
    lines: HashMap<(u32, Style), Known<Arc<Line>>>,
    /// Text that was cut, by its size and the width in bits.
    cut: HashMap<(u32, u32), Known<String>>,
    /// Text in several lines, by its size, the width in bits and the most lines.
    wraps: HashMap<(u32, u32, usize), Known<Vec<String>>>,
    remembered: usize,
    letters: Page,
    pictures: Page,
    full: bool,
    /// No font has been asked for these yet, and these were asked for before.
    missing: Vec<Missing>,
    asked: HashSet<Missing>,
    /// Those that no font of the system has.
    unknown: HashSet<char>,
}

impl Default for Text {
    fn default() -> Self {
        Self {
            fonts: Fonts::default(),
            context: ScaleContext::new(),
            shaper: ShapeContext::new(),
            glyphs: HashMap::new(),
            lines: HashMap::new(),
            cut: HashMap::new(),
            wraps: HashMap::new(),
            remembered: 0,
            letters: Page::new(ATLAS, 1),
            pictures: Page::new(PICTURES, 4),
            full: false,
            missing: Vec::new(),
            asked: HashSet::new(),
            unknown: HashSet::new(),
        }
    }
}

/// Has no shape of its own, so no font has to have it.
fn is_invisible(c: char) -> bool {
    c.is_control()
        || matches!(c as u32,
            0xAD | 0x61C | 0x180B..=0x180F | 0x200B..=0x200F | 0x2028..=0x202E
            | 0x2060..=0x206F | 0xFE00..=0xFE0F | 0xFEFF | 0xE0000..=0xE0FFF)
}

/// Always looks the same, whatever is beside it, and goes from left to right.
fn is_simple(c: char) -> bool {
    match c as u32 {
        0x20..=0x7E | 0xA0..=0xAC | 0xAE..=0x2FF => true,
        0x370..=0x482 | 0x48A..=0x52F | 0x1E00..=0x1FFF => true,
        0x2010..=0x2027 | 0x2030..=0x205E | 0x20A0..=0x20CF => true,
        0x2100..=0x2BFF => !c.is_emoji(),
        0x3001..=0x3029 | 0x3041..=0x3096 | 0x309B..=0x312F | 0x31A0..=0x9FFF => true,
        0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFF01..=0xFFDC | 0x20000..=0x323AF => true,
        _ => false,
    }
}

/// Coverage of a five-pointed star in a square, and the side of that square.
fn star(size: u32) -> (u32, Vec<u8>) {
    const FINE: u32 = 4;
    let inside = |x: f32, y: f32| {
        // The angle within one of ten equal wedges, from a tip to a notch.
        let wedge = std::f32::consts::PI / 5.0;
        let angle = x.atan2(-y).rem_euclid(2.0 * wedge);
        let angle = angle.min(2.0 * wedge - angle);
        // Along the straight edge between the two.
        let (tip, notch) = (0.5f32, 0.215f32);
        let edge = tip * notch * wedge.sin();
        let edge = edge / (notch * (wedge - angle).sin() + tip * angle.sin());
        x.hypot(y) <= edge
    };
    let pixels = (0..size * size).map(|i| {
        let (column, line) = (i % size, i / size);
        let samples = (0..FINE * FINE).filter(|n| {
            let at = |whole: u32, part: u32| {
                (whole as f32 + (part as f32 + 0.5) / FINE as f32) / size as f32
            };
            let (x, y) = (at(column, n % FINE), at(line, n / FINE));
            inside(x - 0.5, y - 0.54)
        });
        (samples.count() as u32 * 255 / (FINE * FINE)) as u8
    });
    (size, pixels.collect())
}

/// Characters of one script and one font.
struct Part {
    slot: u16,
    script: Script,
    clusters: Vec<CharCluster>,
}

impl Text {
    pub fn set_fonts(&mut self, fonts: Fonts) {
        self.fonts = fonts;
        self.asked.clear();
        self.unknown.clear();
        self.missing.clear();
        self.reset();
    }

    /// Characters to look for now with [`More::find`], away from the UI thread.
    pub fn take_missing(&mut self) -> Option<Vec<Missing>> {
        (!self.missing.is_empty()).then(|| std::mem::take(&mut self.missing))
    }

    /// Takes what was found. What still has no font is shown as a box from now on.
    pub fn add_fonts(&mut self, more: More) {
        let room = STAR as usize - self.fonts.fonts.len();
        self.fonts.fonts.extend(more.fonts.into_iter().take(room));
        for (c, _) in more.asked {
            if self.fonts.find(c, Style::Regular).is_none() {
                self.unknown.insert(c);
            }
        }
        self.forget_lines();
    }

    fn forget_lines(&mut self) {
        self.lines.clear();
        self.cut.clear();
        self.wraps.clear();
        self.remembered = 0;
    }

    fn reset(&mut self) {
        self.glyphs.clear();
        self.forget_lines();
        self.letters.clear();
        self.pictures.clear();
        self.full = false;
    }

    /// Call between frames, because it invalidates shapes already made.
    pub fn begin_frame(&mut self) {
        if self.full {
            self.reset();
        }
    }

    /// The textures that changed since the last call: letters, and pictures in color.
    pub fn take_changes(&mut self) -> [Option<&[u8]>; 2] {
        [&mut self.letters, &mut self.pictures]
            .map(|page| std::mem::take(&mut page.changed).then_some(&page.pixels[..]))
    }

    fn miss(&mut self, c: char, picture: bool) {
        if !is_invisible(c) && self.asked.insert((c, picture)) {
            self.missing.push((c, picture));
        }
    }

    fn glyph(&mut self, key: GlyphKey) -> Glyph {
        if let Some(glyph) = self.glyphs.get(&key) {
            return *glyph;
        }
        let GlyphKey {
            slot,
            id,
            size,
            style,
        } = key;
        if slot == STAR {
            let (side, pixels) = star(size);
            let corner = [0.0, -0.85 * size as f32];
            return self.keep(key, corner, [side; 2], &pixels, false);
        }
        let Some(font) = self.fonts.get(slot) else {
            return Glyph::default();
        };
        let scaler = self.context.builder(font.as_ref());
        let mut scaler = scaler.size(size as f32).build();
        let mut render = Render::new(&[
            Source::ColorOutline(0),
            Source::ColorBitmap(StrikeWith::BestFit),
            Source::Outline,
        ]);
        render.format(Format::Alpha);
        match style {
            Style::Bold => {
                render.embolden(size as f32 * 0.03);
            }
            Style::Italic => {
                let lean = Transform::skew(Angle::from_degrees(12.0), Angle::ZERO);
                render.transform(Some(lean));
            }
            Style::Regular => {}
        }
        let image = render.render(&mut scaler, id);
        let Some(image) = image.filter(|i| i.placement.width > 0 && i.placement.height > 0) else {
            self.glyphs.insert(key, Glyph::default());
            return Glyph::default();
        };
        let placement = image.placement;
        let corner = [placement.left as f32, -placement.top as f32];
        let sides = [placement.width, placement.height];
        let colorful = image.content == Content::Color;
        self.keep(key, corner, sides, &image.data, colorful)
    }

    /// Copies a glyph into its texture. `corner` is its top left from the pen.
    fn keep(
        &mut self,
        key: GlyphKey,
        [x, y]: [f32; 2],
        sides: [u32; 2],
        data: &[u8],
        colorful: bool,
    ) -> Glyph {
        let page = if colorful {
            &mut self.pictures
        } else {
            &mut self.letters
        };
        let Some(atlas) = page.keep(sides, data) else {
            // Start over next frame. This character is missing until then.
            self.full = true;
            return Glyph::default();
        };
        let glyph = Glyph {
            rect: Rect::new(x, y, sides[0] as f32, sides[1] as f32),
            atlas,
            colorful,
        };
        self.glyphs.insert(key, glyph);
        glyph
    }

    /// Families for the user to choose from.
    pub fn families(&self) -> &[String] {
        &self.fonts.families
    }

    fn line(&mut self, text: &str, size: u32, style: Style) -> Arc<Line> {
        let known = self.lines.get(&(size, style)).and_then(|l| l.get(text));
        if let Some(line) = known {
            return line.clone();
        }
        let line = Arc::new(self.lay_out(text, size, style));
        self.remember();
        let lines = self.lines.entry((size, style)).or_default();
        lines.insert(text.to_owned(), line.clone());
        line
    }

    fn remember(&mut self) {
        self.remembered += 1;
        if self.remembered > MOST_LINES {
            self.forget_lines();
        }
    }

    fn lay_out(&mut self, text: &str, size: u32, style: Style) -> Line {
        let mut line = Line::default();
        if text.chars().all(is_simple) {
            for c in text.chars() {
                self.add_simple(&mut line, c, size, style);
            }
            return line;
        }
        let info = BidiInfo::new(text, None);
        for paragraph in &info.paragraphs {
            let (levels, runs) = info.visual_runs(paragraph, paragraph.range.clone());
            for run in runs {
                let backwards = levels[run.start].is_rtl();
                self.add_run(&mut line, text, run, backwards, size, style);
            }
        }
        line
    }

    fn add_simple(&mut self, line: &mut Line, c: char, size: u32, style: Style) {
        let at = [line.width, 0.0];
        if c == '★' {
            let (slot, id) = (STAR, 0);
            line.glyphs.push(Placed { slot, id, at });
            line.width += size as f32;
            return;
        }
        let Some((slot, id)) = self.fonts.find(c, style) else {
            return self.add_unknown(line, c, false, size);
        };
        line.glyphs.push(Placed { slot, id, at });
        line.width += self.advance(slot, id, size);
    }

    fn advance(&self, slot: u16, id: u16, size: u32) -> f32 {
        let font = self.fonts.get(slot);
        font.map_or(0.0, |font| {
            let metrics = font.as_ref().glyph_metrics(&[]).scale(size as f32);
            metrics.advance_width(id)
        })
    }

    /// Leaves a gap while a font is looked for, and shows a box if there is none.
    fn add_unknown(&mut self, line: &mut Line, c: char, picture: bool, size: u32) {
        self.miss(c, picture);
        if is_invisible(c) || self.fonts.is_empty() {
            return;
        }
        if !self.unknown.contains(&c) {
            line.width += size as f32 * 0.6;
            return;
        }
        let at = [line.width, 0.0];
        line.glyphs.push(Placed { slot: 0, id: 0, at });
        line.width += self.advance(0, 0, size);
    }

    /// Text of one direction.
    fn add_run(
        &mut self,
        line: &mut Line,
        text: &str,
        run: Range<usize>,
        backwards: bool,
        size: u32,
        style: Style,
    ) {
        let real = |script: Script| !matches!(script, Script::Common | Script::Inherited);
        let chars: Vec<(usize, char)> = text[run.clone()]
            .char_indices()
            .map(|(i, c)| (run.start + i, c))
            .collect();
        // Spaces and signs belong to what is before them, or to the first letters.
        let first = chars.iter().map(|(_, c)| c.script()).find(|s| real(*s));
        let mut script = first.unwrap_or(Script::Latin);
        let mut parts: Vec<Part> = Vec::new();
        let mut from = 0;
        while from < chars.len() {
            let own = chars[from].1.script();
            if real(own) {
                script = own;
            }
            let rest = chars[from..].iter();
            let same = |(_, c): &&(usize, char)| !real(c.script()) || c.script() == script;
            let end = from + rest.take_while(same).count().max(1);
            self.add_parts(&mut parts, &chars[from..end], script, style);
            from = end;
        }
        if backwards {
            parts.reverse();
        }
        for part in parts {
            self.add_part(line, text, part, backwards, size);
        }
    }

    /// Chooses a font for each cluster of characters.
    fn add_parts(
        &mut self,
        parts: &mut Vec<Part>,
        chars: &[(usize, char)],
        script: Script,
        style: Style,
    ) {
        // Between a number and its key, this only says that a picture is meant.
        let needless = |i: usize| chars[i].1 == '\u{FE0F}' && i > 0 && chars[i - 1].1.is_ascii();
        let chars = (0..chars.len())
            .filter(|i| !needless(*i))
            .map(|i| &chars[i]);
        let tokens = chars.map(|(offset, ch)| Token {
            ch: *ch,
            offset: *offset as u32,
            len: ch.len_utf8() as u8,
            info: ch.properties().into(),
            data: 0,
        });
        let mut parser = Parser::new(script, tokens);
        let mut cluster = CharCluster::new();
        while parser.next(&mut cluster) {
            let flag = |c: char| ('\u{1F1E6}'..='\u{1F1FF}').contains(&c);
            let key = cluster.chars().iter().any(|c| c.ch == '\u{20E3}');
            let picture = match cluster.info().emoji() {
                // A number on a key.
                _ if key => true,
                Emoji::Color => true,
                // Such as a copyright sign, which is a letter unless it says otherwise.
                Emoji::Default => cluster.chars().iter().any(|c| c.ch as u32 >= 0x2300),
                Emoji::Text => false,
                Emoji::None => cluster.chars().first().is_some_and(|c| flag(c.ch)),
            };
            let (mut chosen, mut complete, mut colorful) = (None, false, false);
            for slot in self.fonts.order(style, picture) {
                let Some(font) = self.fonts.get(slot) else {
                    continue;
                };
                let map = font.as_ref().charmap();
                let status = cluster.map(|c| map.map(c));
                if status != Status::Discard {
                    (chosen, colorful) = (Some(slot), font.colorful);
                }
                if status == Status::Complete {
                    complete = true;
                    break;
                }
            }
            if !complete || picture && !colorful {
                for c in cluster.chars() {
                    self.miss(c.ch, picture);
                }
            }
            // The first font has the box, and a gap instead of it is made later.
            let slot = chosen.unwrap_or(0);
            match parts.last_mut() {
                Some(last) if last.slot == slot && last.script == script => {
                    last.clusters.push(cluster);
                }
                _ => parts.push(Part {
                    slot,
                    script,
                    clusters: vec![cluster],
                }),
            }
        }
    }

    fn add_part(&mut self, line: &mut Line, text: &str, part: Part, backwards: bool, size: u32) {
        let Some(font) = self.fonts.get(part.slot) else {
            return;
        };
        let direction = match backwards {
            true => Direction::RightToLeft,
            false => Direction::LeftToRight,
        };
        let mut shaper = self
            .shaper
            .builder(font.as_ref())
            .script(part.script)
            .direction(direction)
            .size(size as f32)
            .build();
        for cluster in &part.clusters {
            shaper.add_cluster(cluster);
        }
        type Shaped = (Range<usize>, Vec<(u16, f32, f32, f32)>);
        let mut shaped: Vec<Shaped> = Vec::new();
        shaper.shape_with(|cluster| {
            let glyphs = cluster.glyphs.iter();
            let glyphs = glyphs.map(|g| (g.id, g.x, g.y, g.advance));
            shaped.push((cluster.source.to_range(), glyphs.collect()));
        });
        if backwards {
            // Later characters are further left.
            shaped.sort_by_key(|(source, _)| std::cmp::Reverse(source.start));
        }
        for (source, glyphs) in shaped {
            // A gap or a box for what this font does not have at all.
            let unknown = glyphs.iter().any(|(id, ..)| *id == 0);
            if unknown {
                let chars = text.get(source).unwrap_or_default().chars();
                if let Some(c) = chars.clone().find(|c| !is_invisible(*c)) {
                    let picture = self.asked.contains(&(c, true));
                    self.add_unknown(line, c, picture, size);
                }
                continue;
            }
            let start = line.width;
            for (n, (id, x, y, advance)) in glyphs.into_iter().enumerate() {
                // A mark that the font has no place for. It is drawn to fit at the left of its
                // letter, which is behind it in this direction.
                let loose = backwards && n > 0 && advance == 0.0 && x == 0.0;
                let from = if loose { start } else { line.width };
                line.glyphs.push(Placed {
                    slot: part.slot,
                    id,
                    at: [from + x, -y],
                });
                line.width += advance;
            }
        }
    }

    pub fn width(&mut self, text: &str, size: f32) -> f32 {
        self.styled_width(text, size, Style::Regular)
    }

    pub fn styled_width(&mut self, text: &str, size: f32, style: Style) -> f32 {
        self.line(text, size.round().max(1.0) as u32, style).width
    }

    /// The length in bytes of as much of the text as fits. Never cuts what is one sign for
    /// people.
    fn fitting(&mut self, text: &str, size: f32, width: f32) -> usize {
        let size = size.round().max(1.0) as u32;
        let mut ends: Vec<usize> = text.grapheme_indices(true).map(|(i, _)| i).collect();
        ends.push(text.len());
        let (mut fits, mut not) = (0, ends.len());
        while not - fits > 1 {
            let middle = (fits + not) / 2;
            if self
                .lay_out(&text[..ends[middle]], size, Style::Regular)
                .width
                <= width
            {
                fits = middle;
            } else {
                not = middle;
            }
        }
        ends[fits]
    }

    /// Splits text into at most `lines` lines, shortening the last one.
    pub fn wrapped(&mut self, text: &str, size: f32, width: f32, lines: usize) -> Vec<String> {
        // To find where a line ends takes many tries, and cards and panels ask in each frame.
        let key = (size.round().max(1.0) as u32, width.to_bits(), lines);
        if let Some(known) = self.wraps.get(&key).and_then(|known| known.get(text)) {
            return known.clone();
        }
        let made = self.wrap(text, size, width, lines);
        self.remember();
        let known = self.wraps.entry(key).or_default();
        known.insert(text.to_owned(), made.clone());
        made
    }

    fn wrap(&mut self, text: &str, size: f32, width: f32, lines: usize) -> Vec<String> {
        let mut out = Vec::new();
        let mut rest = text.trim();
        while !rest.is_empty() {
            if out.len() + 1 >= lines || self.width(rest, size) <= width {
                out.push(self.fitted(rest, size, width));
                break;
            }
            let fits = self.fitting(rest, size, width);
            let ends_there = rest[fits..].starts_with(char::is_whitespace);
            // A long path has no spaces and breaks anywhere.
            let one = rest.graphemes(true).next().map_or(0, str::len);
            let end = match rest[..fits].rfind(char::is_whitespace) {
                Some(space) if !ends_there => space,
                _ => fits.max(one),
            };
            let (line, next) = rest.split_at(end);
            out.push(line.trim_end().to_owned());
            rest = next.trim_start();
        }
        out
    }

    /// The end of a text that is too long, for a field in which somebody types.
    pub fn last_part<'a>(&mut self, text: &'a str, size: f32, width: f32) -> &'a str {
        let mut rest = text;
        while !rest.is_empty() && self.width(rest, size) > width {
            let one = rest.graphemes(true).next().map_or(rest.len(), str::len);
            rest = &rest[one..];
        }
        rest
    }

    /// Draws one line from the left, vertically centered on `y`.
    pub fn draw(
        &mut self,
        shapes: &mut Shapes,
        text: &str,
        x: f32,
        y: f32,
        size: f32,
        color: Color,
    ) {
        self.draw_styled(shapes, text, [x, y], size, color, Style::Regular, false);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_styled(
        &mut self,
        shapes: &mut Shapes,
        text: &str,
        [x, y]: [f32; 2],
        size: f32,
        color: Color,
        style: Style,
        moving: bool,
    ) {
        let size = size.round().max(1.0) as u32;
        // Letters are sharpest on whole pixels, but would jump from one to the next.
        let on = |at: f32| if moving { at } else { at.round() };
        let start = on(x);
        // Lowercase letters look centered when the baseline is this far below.
        let baseline = on(y + size as f32 * 0.35);
        let line = self.line(text, size, style);
        for placed in &line.glyphs {
            let own = matches!(placed.slot, BOLD | ITALIC | STAR);
            let glyph = self.glyph(GlyphKey {
                slot: placed.slot,
                id: placed.id,
                size,
                style: if own { Style::Regular } else { style },
            });
            if glyph.rect.w > 0.0 {
                let rect = Rect::new(
                    on(start + placed.at[0] + glyph.rect.x),
                    on(baseline + placed.at[1] + glyph.rect.y),
                    glyph.rect.w,
                    glyph.rect.h,
                );
                // One that is only a place for a star is dim, and golden as well.
                let color = match placed.slot {
                    STAR => [GOLD[0], GOLD[1], GOLD[2], color[3]],
                    _ => color,
                };
                shapes.glyph(rect, glyph.atlas, color, moving, glyph.colorful);
            }
        }
    }

    /// Cuts text that is too wide and ends it with an ellipsis.
    pub fn fitted(&mut self, text: &str, size: f32, width: f32) -> String {
        if self.width(text, size) <= width {
            return text.to_owned();
        }
        let key = (size.round().max(1.0) as u32, width.to_bits());
        if let Some(cut) = self.cut.get(&key).and_then(|cut| cut.get(text)) {
            return cut.clone();
        }
        let left = width - self.width("…", size);
        let cut = format!("{}…", &text[..self.fitting(text, size, left)]);
        self.remember();
        let known = self.cut.entry(key).or_default();
        known.insert(text.to_owned(), cut.clone());
        cut
    }
}

/// Takes the last sign away, as people see it: a picture of several characters goes at once,
/// but an accent goes before its letter.
pub fn erase_last(text: &mut String) {
    let last = text.graphemes(true).next_back().unwrap_or_default();
    let picture = last.chars().any(|c| c as u32 >= 0x1F000 || c == '\u{20E3}');
    if picture {
        text.truncate(text.len() - last.len());
    } else {
        text.pop();
    }
}

/// Takes the last word away, and the spaces after it.
pub fn erase_word(text: &mut String) {
    let word = text.trim_end();
    let after = |at: usize| at + word[at..].chars().next().map_or(0, char::len_utf8);
    let start = word.rfind(char::is_whitespace).map_or(0, after);
    // In `camera:sony`, first what is looked for, and then where.
    let filter = word[start..].find(':').map(|at| start + at + 1);
    let start = filter.filter(|at| *at < word.len()).unwrap_or(start);
    text.truncate(start);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_goes_at_once() {
        let after = |text: &str| {
            let mut text = text.to_owned();
            let mut all = Vec::new();
            while !text.is_empty() {
                erase_word(&mut text);
                all.push(text.clone());
            }
            all
        };
        assert_eq!(
            after("near:rome,50km  sommer \u{3000}日本 "),
            [
                "near:rome,50km  sommer \u{3000}",
                "near:rome,50km  ",
                "near:",
                "",
            ]
        );
        // What is looked for, and where, one after the other.
        assert_eq!(after("text:ramen"), ["text:", ""]);
        // In quotes as well.
        assert_eq!(
            after("camera:\"Sony A7 IV\" ramen"),
            [
                "camera:\"Sony A7 IV\" ",
                "camera:\"Sony A7 ",
                "camera:\"Sony ",
                "camera:",
                "",
            ]
        );
        let mut none = String::new();
        erase_word(&mut none);
        assert_eq!(none, "");
    }

    /// With everything that the texts need, as far as this computer has it.
    fn text(samples: &[&str]) -> Text {
        let mut text = Text::default();
        text.set_fonts(Fonts::load(""));
        for sample in samples {
            text.width(sample, 20.0);
        }
        if let Some(missing) = text.take_missing() {
            text.add_fonts(More::find(missing));
        }
        text
    }

    #[test]
    fn letters_are_searched_for_in_all_fonts_once() {
        let mut text = Text::default();
        text.set_fonts(Fonts::load(""));
        assert!(text.width("Café Ελλάδα Москва", 20.0) > 100.0);
        // Nobody has this one, which is not assigned.
        let odd = "\u{0378}";
        assert!(text.width(odd, 20.0) > 0.0, "a gap at first");
        assert_eq!(text.take_missing(), Some(vec![('\u{0378}', false)]));
        text.width(odd, 21.0);
        assert_eq!(text.take_missing(), None, "asked only once");
        text.add_fonts(More::find(vec![('\u{0378}', false)]));
        assert_eq!(text.line(odd, 20, Style::Regular).glyphs.len(), 1, "a box");
        assert_eq!(text.take_missing(), None);
        // What has no shape needs no font.
        assert_eq!(text.width("\u{200B}\u{FE0F}", 20.0), 0.0);
        assert_eq!(text.take_missing(), None);
    }

    #[test]
    fn hebrew_and_arabic_go_from_right_to_left() {
        let mut text = text(&["שלום", "سلام"]);
        for word in ["שלום", "سلام"] {
            if text.unknown.contains(&word.chars().next().unwrap()) {
                eprintln!("SKIPPED: no font for {word}");
                continue;
            }
            let first: String = word.chars().take(1).collect();
            let id = |text: &mut Text, s: &str| text.line(s, 20, Style::Regular).glyphs[0].id;
            let alone = id(&mut text, &first);
            let line = text.line(word, 20, Style::Regular);
            assert!(line.glyphs.is_sorted_by(|a, b| a.at[0] <= b.at[0]));
            if first == "ש" {
                assert_eq!(
                    line.glyphs.last().unwrap().id,
                    alone,
                    "the first is on the right"
                );
            } else {
                let last = line.glyphs.last().unwrap().id;
                assert_ne!(last, alone, "it is joined with its neighbor");
            }
            // Numbers and Latin inside go the other way.
            let mixed = text.line(&format!("{word} 12"), 20, Style::Regular);
            let digits = text.line("12", 20, Style::Regular);
            let ids: Vec<u16> = mixed.glyphs.iter().map(|g| g.id).collect();
            let two: Vec<u16> = digits.glyphs.iter().map(|g| g.id).collect();
            assert!(ids.starts_with(&two) || ids.windows(2).any(|ids| ids == two));
        }
    }

    #[test]
    fn several_characters_can_be_one_picture() {
        let family = "👨‍👩‍👧";
        let mut text = text(&[family, "🇩🇪", "👍🏽", "1️⃣", "❤️"]);
        if text.unknown.contains(&'👨') {
            return eprintln!("SKIPPED: no font for emoji");
        }
        let one = text.width("👨", 20.0);
        for picture in [family, "🇩🇪", "👍🏽", "1️⃣", "❤️"] {
            let line = text.line(picture, 20, Style::Regular);
            // The font of Windows has no flags and shows their two letters.
            let most = if picture == "🇩🇪" { 2 } else { 1 };
            let count = line.glyphs.len();
            assert!((1..=most).contains(&count), "{picture}: {count}");
            // Pictures of one font can have different widths, but none is as wide as two.
            let width = line.width / one;
            assert!((0.4..1.7).contains(&width), "{picture}: {width}");
        }
        // Never cut in the middle.
        let three = family.repeat(3);
        let text_width = text.width(family, 20.0);
        let cut = text.fitted(&three, 20.0, 2.6 * text_width);
        assert!(cut == "…" || cut == format!("{family}…") || cut == format!("{family}{family}…"));
        let mut typed = format!("a{family}");
        erase_last(&mut typed);
        assert_eq!(typed, "a");
        let mut accent = "e\u{301}".to_owned();
        erase_last(&mut accent);
        assert_eq!(accent, "e");
        erase_last(&mut String::new());
    }

    #[test]
    fn text_is_cut_and_wrapped_where_it_fits() {
        let mut text = text(&[]);
        let long = "One two three four five";
        let width = text.width("One two", 20.0) + 1.0;
        let lines = text.wrapped(long, 20.0, width, 9);
        assert_eq!(lines[0], "One two");
        assert_eq!(lines.join(" "), long);
        assert!(lines.iter().all(|line| text.width(line, 20.0) <= width));
        assert_eq!(
            text.wrapped(long, 20.0, width, 9),
            lines,
            "as it is remembered"
        );
        let two = text.wrapped(long, 20.0, width, 2);
        assert!(two.len() == 2 && two[1].ends_with('…'));
        let path = "C:/without/any/space/in/it";
        assert_eq!(text.wrapped(path, 20.0, width, 99).concat(), path);
        assert!(text.wrapped(path, 20.0, 1.0, 99).len() == path.len());
        assert_eq!(text.fitted(long, 20.0, 1.0), "…");
        assert!(long.ends_with(text.last_part(long, 20.0, width)));
    }

    /// Names of files can be anything.
    #[test]
    fn strange_text_does_no_harm() {
        let mut text = text(&["कि", "ไทย", "မြန်မာ"]);
        let mut random = 5u64;
        for _ in 0..3000 {
            let word: String = (0..12)
                .filter_map(|_| {
                    random ^= random << 13;
                    random ^= random >> 7;
                    random ^= random << 17;
                    let most = [0x900, 0x3000, 0x20000, 0x110000][(random >> 40) as usize % 4];
                    char::from_u32((random >> 8) as u32 % most)
                })
                .collect();
            let width = text.width(&word, 14.0);
            assert!(width.is_finite());
            text.fitted(&word, 14.0, width / 2.0);
            text.wrapped(&word, 14.0, 30.0, 3);
        }
        text.width(&"\u{202E}אa\u{301}".repeat(500), 14.0);
    }
}
