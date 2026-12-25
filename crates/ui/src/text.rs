//! System fonts, rasterized into a small atlas as characters are needed.

use crate::shape::Shapes;
use crate::theme::Color;
use crate::Rect;
use std::collections::HashMap;
use swash::scale::{Render, ScaleContext, Source};
use swash::zeno::Format;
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

/// Loaded once. Finding them reads the disk, so do it off the UI thread.
#[derive(Default)]
pub struct Fonts(Vec<Font>);

impl Fonts {
    pub fn load() -> Self {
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
        let main = FAMILIES
            .iter()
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
        Self(ids.into_iter().filter_map(load).collect())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Font and glyph for a character. The first font shows a box if none has it.
    fn find(&self, c: char) -> Option<(usize, u16)> {
        let glyph = |(i, font): (usize, &Font)| match font.as_ref().charmap().map(c) {
            0 => None,
            glyph => Some((i, glyph)),
        };
        let found = self.0.iter().enumerate().find_map(glyph);
        found.or((!self.0.is_empty()).then_some((0, 0)))
    }
}

impl std::fmt::Debug for Fonts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list()
            .entries(self.0.iter().map(|x| x.index))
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
    glyphs: HashMap<(char, u32), Glyph>,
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

    fn glyph(&mut self, c: char, size: u32) -> Option<Glyph> {
        if let Some(glyph) = self.glyphs.get(&(c, size)) {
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
            return Some(self.keep(c, size, glyph, corner, [side, side], &pixels));
        }
        let (font, id) = self.fonts.find(c)?;
        let font = self.fonts.0[font].as_ref();
        let advance = font.glyph_metrics(&[]).scale(size as f32).advance_width(id);
        let mut scaler = self.context.builder(font).size(size as f32).build();
        let image = Render::new(&[Source::Outline])
            .format(Format::Alpha)
            .render(&mut scaler, id);
        let glyph = Glyph {
            advance,
            rect: Rect::default(),
            atlas: [0.0; 4],
        };
        let Some(image) = image.filter(|i| i.placement.width > 0) else {
            self.glyphs.insert((c, size), glyph);
            return Some(glyph);
        };
        let placement = image.placement;
        let corner = [placement.left as f32, -placement.top as f32];
        let sides = [placement.width, placement.height];
        Some(self.keep(c, size, glyph, corner, sides, &image.data))
    }

    /// Copies a glyph into the atlas. `corner` is its top left from the pen.
    fn keep(
        &mut self,
        c: char,
        size: u32,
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
        self.glyphs.insert((c, size), glyph);
        glyph
    }

    pub fn width(&mut self, text: &str, size: f32) -> f32 {
        let size = size.round().max(1.0) as u32;
        text.chars()
            .filter_map(|c| self.glyph(c, size))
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
        let size = size.round().max(1.0) as u32;
        let mut pen = x.round();
        // Lowercase letters look centered when the baseline is this far below.
        let baseline = (y + size as f32 * 0.35).round();
        for c in text.chars() {
            let Some(glyph) = self.glyph(c, size) else {
                continue;
            };
            if glyph.rect.w > 0.0 {
                let rect = Rect::new(
                    (pen + glyph.rect.x).round(),
                    baseline + glyph.rect.y,
                    glyph.rect.w,
                    glyph.rect.h,
                );
                shapes.glyph(rect, glyph.atlas, color);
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
