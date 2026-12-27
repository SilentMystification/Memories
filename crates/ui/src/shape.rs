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
    /// Kind, corner radius or half line width, border width, softness. Sectors:
    /// kind, angle of the middle, half the angle between the sides, softness.
    pub params: [f32; 4],
    /// Nothing is drawn outside: left, top, right, bottom.
    pub clip: [f32; 4],
    /// All of it is turned around this point, by this angle, clockwise in radians.
    pub turn: [f32; 4],
}

const BOX: f32 = 0.0;
const GLYPH: f32 = 1.0;
const LINE: f32 = 2.0;
const SECTOR: f32 = 3.0;
const PICTURE: f32 = 4.0;

const EVERYWHERE: [f32; 4] = [-1e9, -1e9, 1e9, 1e9];

/// How shapes are changed while something appears or disappears.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Effect {
    /// Stays in place while the rest is scaled around it.
    pub origin: Point,
    pub scale: f32,
    pub opacity: f32,
    /// Around `origin`, clockwise in radians.
    pub turn: f32,
}

impl Effect {
    pub const NONE: Self = Self {
        origin: [0.0; 2],
        scale: 1.0,
        opacity: 1.0,
        turn: 0.0,
    };
}

pub struct Shapes {
    pub list: Vec<Shape>,
    clip: [f32; 4],
    effect: Effect,
}

impl Default for Shapes {
    fn default() -> Self {
        Self {
            list: Vec::new(),
            clip: EVERYWHERE,
            effect: Effect::NONE,
        }
    }
}

impl Shapes {
    pub fn clear(&mut self) {
        self.list.clear();
        self.clip = EVERYWHERE;
        self.effect = Effect::NONE;
    }

    /// Changes what is added from now on.
    pub fn effect(&mut self, effect: Effect) {
        self.effect = effect;
    }

    /// Limits what is added from now on.
    pub fn clip(&mut self, rect: Option<Rect>) {
        self.clip = rect.map_or(EVERYWHERE, |r| [r.x, r.y, r.x + r.w, r.y + r.h]);
    }

    fn add(&mut self, rect: [f32; 4], color: Color, extra: [f32; 4], params: [f32; 4]) {
        let (mut rect, mut color, mut extra, mut params) = (rect, color, extra, params);
        if self.effect != Effect::NONE {
            let Effect {
                origin: [x, y],
                scale,
                opacity,
                ..
            } = self.effect;
            let kind = params[0];
            rect[0] = x + (rect[0] - x) * scale;
            rect[1] = y + (rect[1] - y) * scale;
            if kind == LINE {
                rect[2] = x + (rect[2] - x) * scale;
                rect[3] = y + (rect[3] - y) * scale;
            } else {
                rect[2] *= scale;
                rect[3] *= scale;
            }
            // Angles stay.
            if kind != SECTOR {
                params[1] *= scale;
            }
            color[3] *= opacity;
            if kind == BOX {
                extra[3] *= opacity;
            }
        }
        self.list.push(Shape {
            rect,
            color,
            extra,
            params,
            clip: self.clip,
            turn: [
                self.effect.origin[0],
                self.effect.origin[1],
                self.effect.turn,
                0.0,
            ],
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
    pub fn shadow(&mut self, r: Rect, radius: f32, blur: f32, color: Color) {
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

    /// A slice of a disc. `from` and `to` are shares of a whole turn, clockwise
    /// from the top, with `from <= to <= from + 1`.
    pub fn sector(&mut self, [x, y]: Point, r: f32, from: f32, to: f32, color: Color) {
        if to <= from {
            return;
        }
        let half_turn = std::f32::consts::PI;
        self.add(
            [x - r, y - r, 2.0 * r, 2.0 * r],
            color,
            [0.0; 4],
            [
                SECTOR,
                (from + to) * half_turn,
                (to - from) * half_turn,
                1.0,
            ],
        );
    }

    /// `moving` ones can be between two pixels.
    /// Pictures have their own colors, and only take the opacity of this one.
    pub fn glyph(
        &mut self,
        rect: Rect,
        atlas: [f32; 4],
        color: Color,
        moving: bool,
        picture: bool,
    ) {
        let kind = if picture { PICTURE } else { GLYPH };
        self.add(
            [rect.x, rect.y, rect.w, rect.h],
            color,
            atlas,
            [kind, moving as u32 as f32, 0.0, 1.0],
        );
    }
}

impl Shape {
    /// A letter that may be between two pixels.
    pub fn is_moving_letter(&self) -> bool {
        self.params[..2] == [GLYPH, 1.0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_scale_and_fade_only_what_follows() {
        let mut shapes = Shapes::default();
        let (rect, ink) = (Rect::new(20.0, 10.0, 40.0, 8.0), [1.0, 1.0, 1.0, 0.8]);
        shapes.rounded(rect, 4.0, ink);
        shapes.effect(Effect {
            origin: [20.0, 0.0],
            scale: 0.5,
            opacity: 0.5,
            turn: 0.1,
        });
        shapes.rounded(rect, 4.0, ink);
        shapes.line([20.0, 0.0], [40.0, 20.0], 2.0, ink);
        shapes.sector([40.0, 20.0], 10.0, 0.0, 0.5, ink);
        shapes.effect(Effect::NONE);
        shapes.rounded(rect, 4.0, ink);
        let [plain, small, line, slice, after] = &shapes.list[..] else {
            panic!("five shapes");
        };
        assert_eq!(small.rect, [20.0, 5.0, 20.0, 4.0]);
        assert_eq!((small.params[1], small.color[3]), (2.0, 0.4));
        assert_eq!(line.rect, [20.0, 0.0, 30.0, 10.0]);
        assert_eq!(slice.rect, [25.0, 5.0, 10.0, 10.0]);
        let quarter = std::f32::consts::FRAC_PI_2;
        assert_eq!(slice.params[1..3], [quarter, quarter], "angles stay");
        assert_eq!((small.turn, line.turn), ([20.0, 0.0, 0.1, 0.0], small.turn));
        assert_eq!(plain, after);
    }
}
