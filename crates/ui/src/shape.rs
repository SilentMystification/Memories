//! Flat shapes and text, drawn in order with a single draw call.

use crate::theme::Color;
use crate::{Point, Rect};

/// Matches `Shape` in ui.wgsl.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct Shape {
    /// Left, top, width, height. For lines: both end points.
    pub rect: [f32; 4],
    pub color: Color,
    /// Glyphs: position and size in the atlas. Boxes: border color.
    pub extra: [f32; 4],
    /// Kind, corner radius or half line width, border width, softness.
    pub params: [f32; 4],
    /// Nothing is drawn outside: left, top, right, bottom.
    pub clip: [f32; 4],
}

const BOX: f32 = 0.0;
const GLYPH: f32 = 1.0;
const LINE: f32 = 2.0;

const EVERYWHERE: [f32; 4] = [-1e9, -1e9, 1e9, 1e9];

pub struct Shapes {
    pub list: Vec<Shape>,
    clip: [f32; 4],
}

impl Default for Shapes {
    fn default() -> Self {
        Self {
            list: Vec::new(),
            clip: EVERYWHERE,
        }
    }
}

impl Shapes {
    pub fn clear(&mut self) {
        self.list.clear();
        self.clip = EVERYWHERE;
    }

    /// Limits what is added from now on.
    pub fn clip(&mut self, rect: Option<Rect>) {
        self.clip = rect.map_or(EVERYWHERE, |r| [r.x, r.y, r.x + r.w, r.y + r.h]);
    }

    fn add(&mut self, rect: [f32; 4], color: Color, extra: [f32; 4], params: [f32; 4]) {
        self.list.push(Shape {
            rect,
            color,
            extra,
            params,
            clip: self.clip,
        });
    }

    pub fn rounded(&mut self, r: Rect, radius: f32, color: Color) {
        self.bordered(r, radius, color, 0.0, color);
    }

    pub fn bordered(&mut self, r: Rect, radius: f32, fill: Color, width: f32, border: Color) {
        let radius = radius.min(r.w / 2.0).min(r.h / 2.0);
        self.add(
            [r.x, r.y, r.w, r.h],
            fill,
            border,
            [BOX, radius, width, 1.0],
        );
    }

    /// A soft shadow around a box.
    pub fn shadow(&mut self, r: Rect, radius: f32, blur: f32) {
        let color = [0.0, 0.0, 0.0, 0.35];
        let grown = r.inset(-blur / 2.0);
        self.add(
            [grown.x, grown.y + blur / 4.0, grown.w, grown.h],
            color,
            color,
            [BOX, radius + blur / 2.0, 0.0, blur],
        );
    }

    pub fn circle(&mut self, [x, y]: Point, r: f32, fill: Color, width: f32, border: Color) {
        self.bordered(
            Rect::new(x - r, y - r, 2.0 * r, 2.0 * r),
            r,
            fill,
            width,
            border,
        );
    }

    /// With round ends.
    pub fn line(&mut self, a: Point, b: Point, width: f32, color: Color) {
        self.add(
            [a[0], a[1], b[0], b[1]],
            color,
            [0.0; 4],
            [LINE, width / 2.0, 0.0, 1.0],
        );
    }

    pub fn glyph(&mut self, rect: Rect, atlas: [f32; 4], color: Color) {
        self.add(
            [rect.x, rect.y, rect.w, rect.h],
            color,
            atlas,
            [GLYPH, 0.0, 0.0, 1.0],
        );
    }
}
