//! System fonts, rasterized into a small atlas as characters are needed.

use crate::shape::Shapes;
use crate::theme::Color;
use crate::Rect;
use std::collections::HashMap;
use swash::scale::{Render, ScaleContext, Source};
use swash::zeno::{Angle, Format, Transform};
use swash::{CacheKey, FontRef};

/// Side of the square atlas, one byte per pixel.
pub const ATLAS: u32 = 1024;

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
/// Asked for characters the interface font lacks.
const FALLBACKS: [&str; 8] = [
    "Noto Sans CJK SC",
    "Microsoft YaHei",
    "PingFang SC",
    "Hiragino Sans",
    "Yu Gothic",
    "Malgun Gothic",
    "Arial Unicode MS",
    "DejaVu Sans",
];

struct Font {
    data: Vec<u8>,
    index: u32,
    offset: u32,
    key: CacheKey,
}

impl Font {
    fn as_ref(&self) -> FontRef<'_> {
        FontRef {
            data: &self.data,
            offset: self.offset,
            key: self.key,
        }
    }
}

/// How a piece of text looks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Style {
    #[default]
    Regular,
    Bold,
    Italic,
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
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        if cfg!(target_os = "android") {
            db.load_fonts_dir("/system/fonts");
        }
        fn find(db: &fontdb::Database, family: fontdb::Family) -> Option<fontdb::ID> {
            db.query(&fontdb::Query {
                families: &[family],
                ..Default::default()
            })
        }
        let named = |name: &&str| find(&db, fontdb::Family::Name(name));
        let chosen = (!family.is_empty()).then_some(family);
        let main = chosen
            .iter()
            .chain(&FAMILIES)
            .find_map(named)
            .or_else(|| find(&db, fontdb::Family::SansSerif))
            .or_else(|| db.faces().next().map(|face| face.id));
        let mut ids: Vec<fontdb::ID> = main.into_iter().collect();
        for name in FALLBACKS {
            ids.extend(named(&name).filter(|id| !ids.contains(id)));
        }
        let load = |id| {
            db.with_face_data(id, |data, index| {
                let font = FontRef::from_index(data, index as usize)?;
                Some(Font {
                    index,
                    offset: font.offset,
                    key: font.key,
                    data: data.to_vec(),
                })
            })?
        };
        let family_of = |id| db.face(id)?.families.first().map(|(name, _)| name.clone());
        let main = ids.first().copied().and_then(family_of);
        let styled = |weight, style| {
            let id = db.query(&fontdb::Query {
                families: &[fontdb::Family::Name(main.as_deref()?)],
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
            fonts: ids.into_iter().filter_map(load).collect(),
            bold,
            italic,
            family: family.to_owned(),
            families,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.fonts.is_empty()
    }

    /// Font and glyph for a character. The first font shows a box if none has it.
    /// The last value tells whether the font has the style itself.
    fn find(&self, c: char, style: Style) -> Option<(FontRef<'_>, u16, bool)> {
        let own = match style {
            Style::Regular => None,
            Style::Bold => self.bold.as_ref(),
            Style::Italic => self.italic.as_ref(),
        };
        let glyph = |font: &Font| match font.as_ref().charmap().map(c) {
            0 => None,
            glyph => Some(glyph),
        };
        if let Some((font, id)) = own.and_then(|font| Some((font, glyph(font)?))) {
            return Some((font.as_ref(), id, true));
        }
        let plain = style == Style::Regular;
        let mut fonts = self.fonts.iter();
        let found = fonts.find_map(|font| Some((font.as_ref(), glyph(font)?, plain)));
        found.or_else(|| Some((self.fonts.first()?.as_ref(), 0, plain)))
    }
}

impl std::fmt::Debug for Fonts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list()
            .entries(self.fonts.iter().map(|x| x.index))
            .finish()
    }
}

#[derive(Clone, Copy)]
struct Glyph {
    advance: f32,
    /// Offset from the pen position, and size. Empty for spaces.
    rect: Rect,
    atlas: [f32; 4],
}

#[derive(Default)]
pub struct Text {
    fonts: Fonts,
    context: ScaleContext,
    glyphs: HashMap<(char, u32, Style), Glyph>,
    pub pixels: Vec<u8>,
    /// The atlas changed and must be uploaded.
    pub changed: bool,
    /// Next free position, and the height of the current row.
    pen: [u32; 2],
    row: u32,
    full: bool,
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

impl Text {
    pub fn set_fonts(&mut self, fonts: Fonts) {
        self.fonts = fonts;
        self.reset();
    }

    fn reset(&mut self) {
        self.glyphs.clear();
        self.pixels = vec![0; (ATLAS * ATLAS) as usize];
        self.pen = [1, 1];
        self.row = 0;
        self.full = false;
        self.changed = true;
    }

    /// Call between frames, because it invalidates shapes already made.
    pub fn begin_frame(&mut self) {
        if self.full {
            self.reset();
        }
    }

    fn glyph(&mut self, c: char, size: u32, style: Style) -> Option<Glyph> {
        let key = (c, size, style);
        if let Some(glyph) = self.glyphs.get(&key) {
            return Some(*glyph);
        }
        if c == '★' {
            // Few fonts have it.
            let (side, pixels) = star(size);
            let glyph = Glyph {
                advance: size as f32,
                rect: Rect::default(),
                atlas: [0.0; 4],
            };
            let corner = [0.0, -0.85 * size as f32];
            return Some(self.keep(key, glyph, corner, [side, side], &pixels));
        }
        let (font, id, real) = self.fonts.find(c, style)?;
        let advance = font.glyph_metrics(&[]).scale(size as f32).advance_width(id);
        let mut scaler = self.context.builder(font).size(size as f32).build();
        let mut render = Render::new(&[Source::Outline]);
        render.format(Format::Alpha);
        match style {
            Style::Bold if !real => {
                render.embolden(size as f32 * 0.03);
            }
            Style::Italic if !real => {
                let lean = Transform::skew(Angle::from_degrees(12.0), Angle::ZERO);
                render.transform(Some(lean));
            }
            _ => {}
        }
        let image = render.render(&mut scaler, id);
        let glyph = Glyph {
            advance,
            rect: Rect::default(),
            atlas: [0.0; 4],
        };
        let Some(image) = image.filter(|i| i.placement.width > 0) else {
            self.glyphs.insert(key, glyph);
            return Some(glyph);
        };
        let placement = image.placement;
        let corner = [placement.left as f32, -placement.top as f32];
        let sides = [placement.width, placement.height];
        Some(self.keep(key, glyph, corner, sides, &image.data))
    }

    /// Copies a glyph into the atlas. `corner` is its top left from the pen.
    fn keep(
        &mut self,
        key: (char, u32, Style),
        mut glyph: Glyph,
        corner: [f32; 2],
        [w, h]: [u32; 2],
        data: &[u8],
    ) -> Glyph {
        if self.pen[0] + w + 1 > ATLAS {
            self.pen = [1, self.pen[1] + self.row + 1];
            self.row = 0;
        }
        if self.pen[1] + h + 1 > ATLAS || w + 2 > ATLAS {
            // Start over next frame. This character is missing until then.
            self.full = true;
            return glyph;
        }
        let [x, y] = self.pen;
        for (i, line) in data.chunks_exact(w as usize).enumerate() {
            let at = ((y + i as u32) * ATLAS + x) as usize;
            self.pixels[at..at + w as usize].copy_from_slice(line);
        }
        self.pen[0] += w + 1;
        self.row = self.row.max(h);
        self.changed = true;
        glyph.rect = Rect::new(corner[0], corner[1], w as f32, h as f32);
        glyph.atlas = [x as f32, y as f32, w as f32, h as f32];
        self.glyphs.insert(key, glyph);
        glyph
    }

    /// Families for the user to choose from.
    pub fn families(&self) -> &[String] {
        &self.fonts.families
    }

    pub fn width(&mut self, text: &str, size: f32) -> f32 {
        self.styled_width(text, size, Style::Regular)
    }

    pub fn styled_width(&mut self, text: &str, size: f32, style: Style) -> f32 {
        let size = size.round().max(1.0) as u32;
        text.chars()
            .filter_map(|c| self.glyph(c, size, style))
            .map(|glyph| glyph.advance)
            .sum()
    }

    /// Splits text into at most `lines` lines, shortening the last one.
    pub fn wrapped(&mut self, text: &str, size: f32, width: f32, lines: usize) -> Vec<String> {
        let mut out = Vec::new();
        let mut rest = text.trim();
        while !rest.is_empty() {
            if out.len() + 1 >= lines {
                out.push(self.fitted(rest, size, width));
                break;
            }
            let mut left = width;
            let mut end = rest.len();
            let mut space = None;
            for (i, c) in rest.char_indices() {
                left -= self.width(c.encode_utf8(&mut [0; 4]), size);
                if c.is_whitespace() {
                    space = Some(i);
                } else if left < 0.0 {
                    // A long path has no spaces and breaks anywhere.
                    end = space.unwrap_or(i.max(c.len_utf8()));
                    break;
                }
            }
            let (line, next) = rest.split_at(end);
            out.push(line.trim_end().to_owned());
            rest = next.trim_start();
        }
        out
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
        let mut pen = on(x);
        // Lowercase letters look centered when the baseline is this far below.
        let baseline = on(y + size as f32 * 0.35);
        for c in text.chars() {
            let Some(glyph) = self.glyph(c, size, style) else {
                continue;
            };
            if glyph.rect.w > 0.0 {
                let rect = Rect::new(
                    on(pen + glyph.rect.x),
                    baseline + glyph.rect.y,
                    glyph.rect.w,
                    glyph.rect.h,
                );
                shapes.glyph(rect, glyph.atlas, color, moving);
            }
            pen += glyph.advance;
        }
    }

    /// Cuts text that is too wide and ends it with an ellipsis.
    pub fn fitted(&mut self, text: &str, size: f32, width: f32) -> String {
        if self.width(text, size) <= width {
            return text.to_owned();
        }
        let mut left = width - self.width("…", size);
        let mut out = String::new();
        for c in text.chars() {
            left -= self.width(c.encode_utf8(&mut [0; 4]), size);
            if left < 0.0 {
                break;
            }
            out.push(c);
        }
        out + "…"
    }
}
