//! Changes one photo: turned, flipped, straightened, cut, and its colors. In front of
//! everything but a question. The file stays as it is: see [`memories_engine::Edit`].
//!
//! The photo is drawn by the GPU with every change at once. What is applied to thumbnails and
//! exports later has the same formulas, in `core` and `codec`.

use crate::appear::Fade;
use crate::icons::Icon;
use crate::renderer::{original_texture, PhotoQuad, Renderer, Shrinker};
use crate::theme::{alpha, Theme};
use crate::versions::seen;
use crate::video::write;
use crate::widgets::{Held, Id, Widgets, TARGET};
use crate::{Point, Rect};
use memories_engine::{Edit, Flip, KnownLens, Lens, Light, NoLens, Original, PhotoId};
use memories_gpu::{wgpu, Gpu};

pub const TABS: Id = crate::widgets::Id(4000);
/// Turn left, turn right, flip sideways, flip over.
pub const TURNS: Id = crate::widgets::Id(4010);
pub const ANGLE: Id = crate::widgets::Id(4020);
pub const SHAPES: Id = crate::widgets::Id(4030);
/// In the order of the sliders for colors.
pub const COLORS: Id = crate::widgets::Id(4040);
pub const GRAY: Id = crate::widgets::Id(4050);
/// The sliders for the lens.
pub const GLASS: Id = crate::widgets::Id(4052);
pub const KNOWN: Id = crate::widgets::Id(4054);
pub const MORE: Id = crate::widgets::Id(4051);
pub const RESET: Id = crate::widgets::Id(4060);
pub const COMPARE: Id = crate::widgets::Id(4061);
pub const CANCEL: Id = crate::widgets::Id(4062);
pub const DONE: Id = crate::widgets::Id(4063);
/// Below a changed photo that is shown as it is in its file.
pub const SHOW_EDITED: Id = crate::widgets::Id(4064);
/// Corners from the top left, clockwise, then the sides from the top, then the inside.
pub const HANDLES: Id = crate::widgets::Id(4070);
const INSIDE: usize = 8;

/// Controls that are dragged in any direction.
pub fn is_free(id: Id) -> bool {
    (HANDLES..=HANDLES + INSIDE as u64).contains(&id)
}

/// Logical pixels.
const PANEL: f32 = 340.0;
const GAP: f32 = 6.0;
const ROW: f32 = TARGET + GAP;
const PADDING: f32 = 10.0;
/// Of the photo to the edges, so that corners can be held.
const MARGIN: f32 = 28.0;
/// Seconds to appear, and for the photo to follow.
const OPENING: f64 = 0.2;
const FOLLOWING: f64 = 0.07;
/// Longest wait for the changed photo behind the editor, in seconds.
const PATIENCE: f64 = 3.0;
/// Hundredths of a degree that the slider reaches to each side, and one step of a key.
const MOST_ANGLE: f32 = 1500.0;
const NUDGE_ANGLE: f32 = 10.0;
/// Smallest crop, as a share of the photo.
const SMALLEST: f32 = 0.05;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Crop,
    Colors,
    Lens,
}

/// Which shape a crop keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Original,
    Square,
    /// 4:3.
    Classic,
    /// 16:9.
    Wide,
    Free,
}

impl Shape {
    const ALL: [(Shape, &'static str); 5] = [
        (Shape::Original, "Original"),
        (Shape::Square, "Square"),
        (Shape::Classic, "4:3"),
        (Shape::Wide, "16:9"),
        (Shape::Free, "Free"),
    ];
}

/// What the user has decided.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Verdict {
    Cancel,
    Done(Edit),
}

enum Row {
    Turns,
    Angle,
    Shapes,
    Number(usize),
    /// What is known about the lens.
    Known,
    Lens(usize),
    Gray,
    More(usize, usize),
}

/// Of the sliders for the lens.
const LENS: [&str; 2] = ["Bent lines", "Dark corners"];

fn lens_number(lens: &mut Lens, index: usize) -> &mut i8 {
    match index {
        0 => &mut lens.bend,
        _ => &mut lens.corners,
    }
}

const NAMES: [&str; 6] = [
    "Brightness",
    "Contrast",
    "Highlights",
    "Shadows",
    "Warmth",
    "Saturation",
];

fn number(light: &mut Light, index: usize) -> &mut i8 {
    match index {
        0 => &mut light.brightness,
        1 => &mut light.contrast,
        2 => &mut light.highlights,
        3 => &mut light.shadows,
        4 => &mut light.warmth,
        _ => &mut light.saturation,
    }
}

struct Picture {
    texture: wgpu::Texture,
    orientation: u32,
    images: Option<(u32, wgpu::BindGroup)>,
}

pub struct Editor {
    pub photo: PhotoId,
    /// Size of all of it, upright.
    whole: (u32, u32),
    /// Before the user began, and now.
    first: Edit,
    pub edit: Edit,
    /// The crop that the user has chosen. Straightening may need a smaller one.
    chosen: [u16; 4],
    shape: Shape,
    /// 3:4 and not 4:3.
    standing: bool,
    pub tab: Tab,
    page: usize,
    picture: Option<Picture>,
    /// The name of the lens and what it does, once somebody has looked.
    lens: Option<(Option<String>, Result<KnownLens, NoLens>)>,
    /// The file cannot be read.
    pub failed: bool,
    comparing: bool,
    /// Only looks at the file as it is, and changes nothing.
    pub only_original: bool,
    /// The handle that is held, and the crop before it was moved.
    held: Option<(usize, [u16; 4])>,
    fade: Fade,
    /// Seconds since the user was done. It closes when the photo behind it has changed.
    leaving: Option<f64>,
    /// Pixels of the window per pixel of the photo, and where the middle of the photo is.
    /// It follows where these should be.
    view: Option<[f32; 3]>,
    goal: [f32; 3],
    /// How dark it is around the crop.
    veil: f32,
    /// Where the photo has room.
    area: Rect,
}

impl Editor {
    pub fn new(photo: PhotoId, whole: (u32, u32), edit: Edit) -> Self {
        let (w, h) = edit.frame(whole);
        Self {
            photo,
            whole,
            first: edit,
            edit,
            chosen: edit.crop,
            shape: Shape::Free,
            standing: h > w,
            tab: Tab::Crop,
            page: 0,
            picture: None,
            lens: None,
            failed: false,
            comparing: false,
            only_original: false,
            held: None,
            fade: Fade::new(OPENING),
            leaving: None,
            view: None,
            goal: [1.0, 0.0, 0.0],
            veil: 0.0,
            area: Rect::default(),
        }
    }

    pub fn lens_found(&mut self, name: Option<String>, known: Result<KnownLens, NoLens>) {
        self.lens = Some((name, known));
    }

    /// All of the photo has arrived.
    pub fn arrived(&mut self, gpu: &Gpu, shrinker: &Shrinker, original: Option<&Original>) {
        let Some(original) = original else {
            self.failed = true;
            return;
        };
        let (width, height) = (original.width, original.height);
        let whole = original.rgba.len() == width as usize * height as usize * 4;
        let limit = gpu.device.limits().max_texture_dimension_2d;
        if !whole || width.max(height) > limit || width.min(height) == 0 {
            self.failed = true;
            return;
        }
        let texture = original_texture(gpu, width, height, 1);
        write(gpu, &texture, &original.rgba);
        shrinker.run(gpu, &texture);
        self.picture = Some(Picture {
            texture,
            orientation: original.orientation.into(),
            images: None,
        });
    }

    pub fn is_open(&self) -> bool {
        self.fade.is_open() && self.leaving.is_none()
    }

    pub fn is_gone(&self) -> bool {
        self.fade.is_gone()
    }

    pub fn is_changed(&self) -> bool {
        self.edit != self.first
    }

    pub fn is_ready(&self) -> bool {
        self.picture.is_some()
    }

    pub fn shown(&self) -> f32 {
        self.fade.shown()
    }

    pub fn covers(&self) -> bool {
        self.shown() == 1.0
    }

    pub fn close(&mut self) {
        self.fade.close();
    }

    /// The user is done. It stays until the photo behind it looks the same.
    pub fn leave(&mut self) {
        self.leaving = Some(0.0);
    }

    /// `ready` if the photo behind it has changed. Returns whether anything moves.
    pub fn update(&mut self, seconds: f64, ready: bool) -> bool {
        let mut busy = self.fade.update(seconds);
        if let Some(waited) = &mut self.leaving {
            *waited += seconds;
            busy = true;
            if ready || *waited > PATIENCE {
                self.fade.close();
            }
        }
        let step = 1.0 - (-seconds / FOLLOWING).exp() as f32;
        let goal = self.goal;
        let size = self.whole.0.max(self.whole.1) as f32;
        let view = self.view.get_or_insert(goal);
        // In pixels of the window, at the edge of the photo.
        let far = ((view[0] - goal[0]).abs() * size)
            .max((view[1] - goal[1]).abs())
            .max((view[2] - goal[2]).abs());
        if far < 0.3 {
            *view = goal;
        } else {
            view.iter_mut()
                .zip(goal)
                .for_each(|(now, goal)| *now += (goal - *now) * step);
            busy = true;
        }
        let veil = if self.is_cropping() { 0.62 } else { 1.0 };
        self.veil += (veil - self.veil) * step;
        if (veil - self.veil).abs() < 0.005 {
            self.veil = veil;
        } else {
            busy = true;
        }
        busy
    }

    fn is_cropping(&self) -> bool {
        self.tab == Tab::Crop && !self.comparing && self.leaving.is_none()
    }

    /// What is drawn now.
    fn current(&self) -> Edit {
        if self.comparing {
            Edit::default()
        } else {
            self.edit
        }
    }

    pub fn turn(&mut self, clockwise: bool) {
        self.change(|edit| edit.turned(clockwise));
        self.standing = !self.standing;
    }

    pub fn flip(&mut self, flip: Flip) {
        self.change(|edit| edit.flipped(flip));
    }

    fn change(&mut self, change: impl Fn(Edit) -> Edit) {
        let crop = self.chosen;
        let chosen = change(Edit { crop, ..self.edit });
        self.edit = change(self.edit);
        self.chosen = chosen.crop;
        // It is another place in the window, and nothing to follow.
        self.view = None;
    }

    /// Shows a changed photo as it is in its file, without any of the changes.
    pub fn original(photo: PhotoId, whole: (u32, u32), edit: Edit) -> Self {
        let mut own = Self::new(photo, whole, edit);
        own.comparing = true;
        own.only_original = true;
        own
    }

    pub fn compare(&mut self, on: bool) {
        self.comparing = on;
    }

    pub fn is_comparing(&self) -> bool {
        self.comparing
    }

    pub fn reset(&mut self) {
        self.edit = Edit::default();
        self.chosen = self.edit.crop;
        self.shape = Shape::Original;
        self.standing = self.whole.1 > self.whole.0;
        self.view = None;
    }

    /// Straightened by hundredths of a degree.
    pub fn straighten(&mut self, angle: i16) {
        let crop = self.chosen;
        self.edit = Edit {
            angle,
            crop,
            ..self.edit
        }
        .fitted(self.whole);
    }

    /// The same shape once more lays it on its other side.
    pub fn choose(&mut self, shape: Shape) {
        if shape == self.shape && matches!(shape, Shape::Classic | Shape::Wide) {
            self.standing = !self.standing;
        }
        self.shape = shape;
        if let Some(ratio) = self.ratio() {
            self.edit = self.edit.with_shape(self.whole, ratio);
            // Without the angle there is more room.
            let straight = Edit {
                angle: 0,
                ..self.edit
            };
            self.chosen = straight.with_shape(self.whole, ratio).crop;
        }
    }

    /// Width by height that the crop has to keep.
    fn ratio(&self) -> Option<f32> {
        let long = match self.shape {
            Shape::Free => return None,
            Shape::Original => {
                let (w, h) = self.edit.frame(self.whole);
                return Some(w.max(1) as f32 / h.max(1) as f32);
            }
            Shape::Square => 1.0,
            Shape::Classic => 4.0 / 3.0,
            Shape::Wide => 16.0 / 9.0,
        };
        Some(if self.standing { 1.0 / long } else { long })
    }

    /// Moves a handle of the crop by a part of the photo, from where the crop was.
    fn drag(&mut self, handle: usize, from: [u16; 4], [dx, dy]: [f32; 2]) {
        let whole = FULL;
        let old = from.map(|side| side as f32 / whole);
        let (w, h) = self.edit.frame(self.whole);
        // Of the frame, as its sides count from 0 to 1.
        let ratio = self.ratio().map(|ratio| ratio * h as f32 / w as f32);
        let make = |x: f32, y: f32| -> [f32; 4] {
            let [l, t, r, b] = old;
            if handle == INSIDE {
                let x = x.clamp(-l, 1.0 - r);
                let y = y.clamp(-t, 1.0 - b);
                return [l + x, t + y, r + x, b + y];
            }
            // Which sides move with it.
            let (left, top, right, bottom) = match handle {
                0 => (true, true, false, false),
                1 => (false, true, true, false),
                2 => (false, false, true, true),
                3 => (true, false, false, true),
                4 => (false, true, false, false),
                5 => (false, false, true, false),
                6 => (false, false, false, true),
                _ => (true, false, false, false),
            };
            let mut new = old;
            if left {
                new[0] = (l + x).clamp(0.0, r - SMALLEST);
            }
            if right {
                new[2] = (r + x).clamp(l + SMALLEST, 1.0);
            }
            if top {
                new[1] = (t + y).clamp(0.0, b - SMALLEST);
            }
            if bottom {
                new[3] = (b + y).clamp(t + SMALLEST, 1.0);
            }
            if let Some(ratio) = ratio {
                // The larger of both sides, as far as there is room, from the other corner.
                let room = (
                    if left { r } else { 1.0 - l },
                    if top { b } else { 1.0 - t },
                );
                let wide = (new[2] - new[0]).max((new[3] - new[1]) * ratio);
                let wide = wide.min(room.0).min(room.1 * ratio);
                let high = wide / ratio;
                match left {
                    true => new[0] = r - wide,
                    false => new[2] = l + wide,
                }
                match top {
                    true => new[1] = b - high,
                    false => new[3] = t + high,
                }
            }
            new
        };
        let (edit, size) = (self.edit, self.whole);
        let store = |sides: [f32; 4]| Edit {
            crop: sides.map(|side| (side.clamp(0.0, 1.0) * whole).round() as u16),
            ..edit
        };
        // As far as the straightened photo goes.
        let reach = |make: &dyn Fn(f32) -> [f32; 4]| {
            let (mut low, mut high) = (0.0, 1.0);
            if store(make(1.0)).is_inside(size) {
                return 1.0;
            }
            for _ in 0..14 {
                let middle = (low + high) / 2.0;
                match store(make(middle)).is_inside(size) {
                    true => low = middle,
                    false => high = middle,
                }
            }
            low
        };
        let sides = if ratio.is_some() && handle != INSIDE {
            let share = reach(&|share| make(dx * share, dy * share));
            make(dx * share, dy * share)
        } else {
            // One after the other, so that it slides along an edge.
            let across = dx * reach(&|share| make(dx * share, 0.0));
            let down = dy * reach(&|share| make(across, dy * share));
            make(across, down)
        };
        let new = store(sides);
        if new.is_inside(size) && new.crop[0] < new.crop[2] && new.crop[1] < new.crop[3] {
            self.edit = new;
            self.chosen = new.crop;
        }
    }

    /// Where the photo should be, so that the crop or all of it fills its room.
    fn aim(&mut self) {
        let edit = self.current();
        let (w, h) = edit.frame(self.whole);
        let (w, h) = (w.max(1) as f32, h.max(1) as f32);
        let [x, y] = self.area.center();
        let room = [self.area.w.max(1.0), self.area.h.max(1.0)];
        if self.is_cropping() {
            let (sin, cos) = (edit.angle as f32 / 100.0).to_radians().sin_cos();
            let wide = w * cos.abs() + h * sin.abs();
            let high = w * sin.abs() + h * cos.abs();
            let scale = (room[0] / wide).min(room[1] / high);
            self.goal = [scale, x, y];
        } else {
            let [l, t, r, b] = edit.crop.map(|side| side as f32 / FULL);
            let (wide, high) = ((r - l) * w, (b - t) * h);
            let scale = (room[0] / wide.max(1.0)).min(room[1] / high.max(1.0));
            let middle = [((l + r) / 2.0 - 0.5) * w, ((t + b) / 2.0 - 0.5) * h];
            self.goal = [scale, x - middle[0] * scale, y - middle[1] * scale];
        }
    }

    /// The crop in the window.
    pub fn crop_rect(&self) -> Rect {
        let edit = self.current();
        let (w, h) = edit.frame(self.whole);
        let [scale, x, y] = self.view.unwrap_or(self.goal);
        let (w, h) = (w as f32 * scale, h as f32 * scale);
        let [l, t, r, b] = edit.crop.map(|side| side as f32 / FULL - 0.5);
        Rect::new(x + l * w, y + t * h, (r - l) * w, (b - t) * h)
    }

    /// All of the photo with its colors.
    pub fn quad(&self) -> Option<PhotoQuad> {
        let picture = self.picture.as_ref()?;
        let edit = self.current();
        let frame = Edit {
            turns: edit.turns,
            mirrored: edit.mirrored,
            ..Default::default()
        };
        let (turn, _) = seen(&frame, &Edit::default(), picture.orientation);
        let (w, h) = edit.frame(self.whole);
        let [scale, x, y] = self.view.unwrap_or(self.goal);
        let light = edit.light;
        let part = |number: i8| number as f32 / 100.0;
        Some(PhotoQuad {
            center: [x, y],
            size: [w as f32 * scale, h as f32 * scale],
            uv: [
                part(light.warmth),
                part(light.brightness),
                part(light.contrast),
                light.colorful(),
            ],
            bounds: [
                part(light.shadows),
                part(light.highlights),
                part(edit.lens.bend),
                part(edit.lens.corners),
            ],
            layer: 0,
            alpha: self.shown(),
            turn,
            angle: (edit.angle as f32 / 100.0).to_radians(),
        })
    }

    /// Numbers for the shader, right after [`Editor::quad`]. Never drawn.
    pub fn numbers(&self) -> PhotoQuad {
        let edit = if self.comparing {
            Edit::default()
        } else {
            self.edit
        };
        let [a, b, c] = edit.lens.known.bend();
        let [d, e, f] = edit.lens.known.corners();
        let [red, red_1, red_2, blue, blue_1, blue_2] = edit.lens.known.edges();
        let zoom = edit
            .lens
            .zoom(self.whole.0 as f32 / self.whole.1.max(1) as f32);
        PhotoQuad {
            uv: [a, b, c, zoom],
            bounds: [d, e, f, 0.0],
            // The other places are free as well.
            center: [red, red_1],
            size: [red_2, blue],
            alpha: blue_1,
            angle: blue_2,
            ..Default::default()
        }
    }

    /// Call before [`Editor::images`], after the quads were uploaded.
    pub fn bind(&mut self, gpu: &Gpu, renderer: &Renderer) {
        if let Some(picture) = &mut self.picture {
            let made = picture.images.as_ref().map(|(made, _)| *made);
            if made != Some(renderer.generation) {
                let group = renderer.image_group(gpu, &picture.texture, None);
                picture.images = Some((renderer.generation, group));
            }
        }
    }

    pub fn images(&self) -> Option<&wgpu::BindGroup> {
        Some(&self.picture.as_ref()?.images.as_ref()?.1)
    }

    /// Everything above the photo.
    pub fn draw(&mut self, ui: &mut Widgets, window: Rect, inside: Rect) -> Option<Verdict> {
        let s = ui.scale;
        ui.block(window);
        if self.only_original {
            let button = TARGET * s;
            let height = button + 2.0 * PADDING * s;
            let photo = Rect::new(inside.x, inside.y, inside.w, inside.h - height);
            self.area = photo.inset((MARGIN * s).min(photo.w.min(photo.h) * 0.2));
            self.aim();
            if self.view.is_none() {
                self.view = Some(self.goal);
            }
            self.draw_crop(ui, window);
            let width = (PANEL * s).min(inside.w);
            let x = inside.x + (inside.w - width) / 2.0;
            let place = Rect::new(x, inside.y + inside.h - height + PADDING * s, width, button);
            let back = ui.button(SHOW_EDITED, place, None, "Original. Show edited", true);
            return back.then_some(Verdict::Cancel);
        }
        let beside = inside.w > inside.h && inside.w >= 640.0 * s;
        let padding = PADDING * s;
        let rows = self.rows();
        let row = ROW * s;
        // Tabs and the last row are always there.
        let most = match beside {
            true => inside.h - 2.0 * padding,
            false => (inside.h * 0.66).max(4.0 * row) - 2.0 * padding,
        };
        let room = ((most + GAP * s) / row).floor().max(4.0) as usize - 2;
        let count = rows.len().min(room);
        let height = (count + 2) as f32 * row - GAP * s + 2.0 * padding;
        let panel = match beside {
            true => {
                let width = PANEL * s;
                Rect::new(inside.x + inside.w - width, inside.y, width, inside.h)
            }
            false => {
                let y = inside.y + inside.h - height;
                Rect::new(inside.x, y, inside.w, height)
            }
        };
        let photo = match beside {
            true => Rect::new(inside.x, inside.y, inside.w - panel.w, inside.h),
            false => Rect::new(inside.x, inside.y, inside.w, inside.h - height),
        };
        let margin = (MARGIN * s).min(photo.w.min(photo.h) * 0.2);
        self.area = photo.inset(margin);
        self.aim();
        if self.view.is_none() {
            self.view = Some(self.goal);
        }
        self.draw_crop(ui, window);

        // All the way to the edges of the window.
        let back = match beside {
            true => Rect::new(panel.x, window.y, window.x + window.w - panel.x, window.h),
            false => Rect::new(window.x, panel.y, window.w, window.y + window.h - panel.y),
        };
        ui.surface(back, 0.0);
        let left = panel.x + padding;
        let width = panel.w - 2.0 * padding;
        let mut y = panel.y + padding;
        let mut line = || {
            let rect = Rect::new(left, y, width, TARGET * s);
            y += row;
            rect
        };
        let tabs = [
            (Tab::Crop, "Crop"),
            (Tab::Colors, "Colors"),
            (Tab::Lens, "Lens"),
        ];
        let place = line();
        for (i, (tab, label)) in tabs.into_iter().enumerate() {
            let rect = part(place, i, 3, s);
            if ui.button(TABS + i as u64, rect, None, label, self.tab == tab) {
                (self.tab, self.page) = (tab, 0);
            }
        }
        let rows = match rows.len() > room {
            false => rows,
            true => {
                let each = (room - 1).max(1);
                let pages = rows.len().div_ceil(each);
                self.page %= pages;
                let some = rows.into_iter().skip(self.page * each).take(each);
                some.chain([Row::More(self.page + 1, pages)]).collect()
            }
        };
        for kind in rows {
            self.draw_row(ui, line(), kind);
        }
        let last = match beside {
            true => Rect::new(
                left,
                panel.y + panel.h - padding - TARGET * s,
                width,
                TARGET * s,
            ),
            false => line(),
        };
        self.draw_end(ui, last)
    }

    fn rows(&self) -> Vec<Row> {
        match self.tab {
            Tab::Crop => vec![Row::Turns, Row::Angle, Row::Shapes],
            Tab::Colors => (0..NAMES.len())
                .map(Row::Number)
                .chain([Row::Gray])
                .collect(),
            Tab::Lens => {
                let sliders = (0..LENS.len()).map(Row::Lens);
                [Row::Known].into_iter().chain(sliders).collect()
            }
        }
    }

    fn draw_row(&mut self, ui: &mut Widgets, rect: Rect, row: Row) {
        let s = ui.scale;
        match row {
            Row::Turns => {
                let icons = [
                    Icon::TurnLeft,
                    Icon::TurnRight,
                    Icon::FlipSideways,
                    Icon::FlipOver,
                ];
                for (i, icon) in icons.into_iter().enumerate() {
                    let id = TURNS + i as u64;
                    if ui.icon_field(id, part(rect, i, 4, s), icon) {
                        match i {
                            0 | 1 => self.turn(i == 1),
                            2 => self.flip(Flip::Sideways),
                            _ => self.flip(Flip::Over),
                        }
                    }
                }
            }
            Row::Angle => {
                let value = self.edit.angle as f32;
                let shown = format!("{:.1}°", value / 100.0);
                let new = slider(
                    ui,
                    ANGLE,
                    rect,
                    ("Straighten", &shown),
                    value / MOST_ANGLE,
                    NUDGE_ANGLE / MOST_ANGLE,
                );
                if let Some(new) = new {
                    // In tenths of a degree.
                    self.straighten((new * MOST_ANGLE / 10.0).round() as i16 * 10);
                }
            }
            Row::Shapes => {
                // The short names need no more than a finger does.
                let least = [0.0, 0.0, TARGET, TARGET, TARGET].map(|side| side * s);
                let gaps = 4.0 * GAP * s;
                let long = (rect.w - gaps - 3.0 * TARGET * s) / 2.0;
                let equal = (rect.w - gaps) / 5.0;
                let mut x = rect.x;
                for (i, (shape, label)) in Shape::ALL.into_iter().enumerate() {
                    let id = SHAPES + i as u64;
                    let wide = match least[i] > 0.0 {
                        true => least[i].max(equal - 14.0 * s),
                        false => long.min(equal + 21.0 * s),
                    };
                    let place = Rect::new(x, rect.y, wide, rect.h);
                    x += wide + GAP * s;
                    let on = self.shape == shape;
                    if ui.button(id, place, None, label, on) {
                        self.choose(shape);
                    }
                }
            }
            Row::Known => {
                let on = !self.edit.lens.known.is_none();
                let label = "Correct this lens";
                let (name, known) = match &self.lens {
                    Some((name, known)) => (name.as_deref(), Some(*known)),
                    None => (None, None),
                };
                let credit;
                let note = match (name, known) {
                    (_, None) => "Looking it up…",
                    (_, Some(Err(NoLens::Already))) => "The file did it already",
                    (None, _) => "The file does not name it",
                    (Some(name), Some(Ok(_))) => {
                        credit = format!("{name}  ·  Lensfun, CC BY-SA 3.0");
                        &credit
                    }
                    (Some(_), Some(Err(NoLens::Unknown))) => "Nobody has measured it",
                };
                let new = known.and_then(Result::ok);
                // What was chosen once can always be taken away.
                if on || new.is_some() {
                    if ui.toggle(KNOWN, rect, label, note, on) {
                        let new = new.filter(|_| !on);
                        self.edit.lens.known = new.unwrap_or_default();
                    }
                } else {
                    ui.blocked_choice(rect, label, note);
                }
            }
            Row::Lens(i) => {
                let value = *lens_number(&mut self.edit.lens, i);
                let shown = format!("{value:+}").replace("+0", "0");
                let id = GLASS + i as u64;
                let labels = (LENS[i], shown.as_str());
                if let Some(new) = slider(ui, id, rect, labels, value as f32 / 100.0, 0.01) {
                    *lens_number(&mut self.edit.lens, i) = (new * 100.0).round() as i8;
                }
            }
            Row::Number(i) => {
                let value = *number(&mut self.edit.light, i);
                let shown = format!("{value:+}").replace("+0", "0");
                let id = COLORS + i as u64;
                let labels = (NAMES[i], shown.as_str());
                if let Some(new) = slider(ui, id, rect, labels, value as f32 / 100.0, 0.01) {
                    *number(&mut self.edit.light, i) = (new * 100.0).round() as i8;
                }
            }
            Row::Gray => {
                let on = self.edit.light.gray;
                if ui.toggle(GRAY, rect, "Black and white", "", on) {
                    self.edit.light.gray = !on;
                }
            }
            Row::More(page, pages) => {
                let label = format!("More ({page} of {pages})");
                if ui.button(MORE, rect, None, &label, false) {
                    self.page += 1;
                }
            }
        }
    }

    fn draw_end(&mut self, ui: &mut Widgets, rect: Rect) -> Option<Verdict> {
        let s = ui.scale;
        let changed = !self.edit.is_none();
        let place = part(rect, 0, 4, s);
        if !changed {
            ui.blocked_button(place, "Reset");
        } else if ui.button(RESET, place, None, "Reset", false) {
            self.reset();
        }
        let place = part(rect, 1, 4, s);
        // While it is held, or until the next tap.
        if !changed {
            self.comparing = false;
            ui.blocked_button(place, "Before");
        } else if ui.button(COMPARE, place, None, "Before", self.comparing) {
            self.comparing = !self.comparing;
        }
        if ui.button(CANCEL, part(rect, 2, 4, s), None, "Cancel", false) {
            return Some(Verdict::Cancel);
        }
        ui.button(DONE, part(rect, 3, 4, s), None, "Done", true)
            .then_some(Verdict::Done(self.edit))
    }

    fn draw_crop(&mut self, ui: &mut Widgets, window: Rect) {
        let s = ui.scale;
        let Theme { outside, .. } = *ui.theme;
        // Whole pixels, or the parts around it would show where they meet.
        let crop = self.crop_rect();
        let [x, y, right, below] =
            [crop.x, crop.y, crop.x + crop.w, crop.y + crop.h].map(f32::round);
        let crop = Rect::new(x, y, right - x, below - y);
        let (right, below) = (crop.x + crop.w, crop.y + crop.h);
        let veil = alpha(outside, self.veil);
        let end = [window.x + window.w, window.y + window.h];
        for rect in [
            Rect::new(window.x, window.y, window.w, crop.y - window.y),
            Rect::new(window.x, below, window.w, end[1] - below),
            Rect::new(window.x, crop.y, crop.x - window.x, crop.h),
            Rect::new(right, crop.y, end[0] - right, crop.h),
        ] {
            if rect.w > 0.0 && rect.h > 0.0 {
                ui.shapes.rounded(rect, 0.0, veil);
            }
        }
        if self.picture.is_none() {
            let text = match self.failed {
                true => "This photo cannot be opened now",
                false => "Opening the photo…",
            };
            let [x, y] = self.area.center();
            let width = ui.text.width(text, 15.0 * s).min(self.area.w);
            ui.label(text, x - width / 2.0, y, width, 15.0, 0.8);
            return;
        }
        if !self.is_cropping() {
            self.held = None;
            return;
        }
        // Light with a dark edge, for any photo.
        let light = [1.0, 1.0, 1.0, 0.9];
        let dark = [0.0, 0.0, 0.0, 0.35];
        ui.shapes
            .bordered(crop.inset(-s), 0.0, [0.0; 4], 3.0 * s, dark);
        ui.shapes.bordered(crop, 0.0, [0.0; 4], 1.5 * s, light);
        if self.held.is_some() || ui.interaction.pressed == Some(ANGLE) {
            for i in 1..3 {
                let (x, y) = (
                    crop.x + crop.w * i as f32 / 3.0,
                    crop.y + crop.h * i as f32 / 3.0,
                );
                let thin = [1.0, 1.0, 1.0, 0.45];
                ui.shapes.line([x, crop.y], [x, below], s, thin);
                ui.shapes.line([crop.x, y], [right, y], s, thin);
            }
        }
        let target = TARGET * s;
        let around = |[x, y]: Point| Rect::new(x - target / 2.0, y - target / 2.0, target, target);
        let [mx, my] = crop.center();
        let corners = [
            [crop.x, crop.y],
            [right, crop.y],
            [right, below],
            [crop.x, below],
        ];
        let sides = [[mx, crop.y], [right, my], [mx, below], [crop.x, my]];
        let free = self.shape == Shape::Free;
        // The inside first, because handles are above it.
        let middle = Rect::new(
            crop.x.min(mx - target / 2.0),
            crop.y.min(my - target / 2.0),
            crop.w.max(target),
            crop.h.max(target),
        );
        let mut moved = self.handle(ui, INSIDE, middle);
        // Handles on the sides only where they do not meet.
        let wide = [crop.w, crop.h, crop.w, crop.h];
        for (i, at) in sides.into_iter().enumerate() {
            if free && wide[i] > 3.0 * target {
                let long = 12.0 * s;
                let (a, b) = match i % 2 {
                    0 => ([at[0] - long, at[1]], [at[0] + long, at[1]]),
                    _ => ([at[0], at[1] - long], [at[0], at[1] + long]),
                };
                ui.shapes.line(a, b, 4.0 * s, light);
                moved = self.handle(ui, 4 + i, around(at)).or(moved);
            }
        }
        for (i, at) in corners.into_iter().enumerate() {
            ui.shapes.circle(at, 7.0 * s, light, 1.5 * s, dark);
            moved = self.handle(ui, i, around(at)).or(moved);
        }
        match moved {
            None => self.held = None,
            Some((handle, by)) => {
                let from = match self.held {
                    Some((held, from)) if held == handle => from,
                    _ => self.edit.crop,
                };
                self.held = Some((handle, from));
                self.drag(handle, from, by);
            }
        }
    }

    /// How far a handle was moved from where it was, as a part of the photo.
    fn handle(&self, ui: &mut Widgets, index: usize, rect: Rect) -> Option<(usize, [f32; 2])> {
        let held: Held = ui.track(HANDLES + index as u64, rect);
        let (w, h) = self.edit.frame(self.whole);
        let scale = self.view.unwrap_or(self.goal)[0].max(1e-6);
        if held.nudge != 0 {
            // With the arrow keys: outwards or inwards along the photo.
            let by = held.nudge as f32 * 0.005;
            return Some((index, [by, if index < 4 { by } else { 0.0 }]));
        }
        let at = held.at.filter(|_| held.dragged)?;
        let by = [at[0] - held.began[0], at[1] - held.began[1]];
        Some((
            index,
            [
                by[0] / scale / w.max(1) as f32,
                by[1] / scale / h.max(1) as f32,
            ],
        ))
    }
}

const FULL: f32 = u16::MAX as f32;

/// One of several equal parts of a row.
fn part(rect: Rect, index: usize, count: usize, scale: f32) -> Rect {
    let gap = GAP * scale;
    let width = (rect.w - gap * (count - 1) as f32) / count as f32;
    Rect::new(rect.x + index as f32 * (width + gap), rect.y, width, rect.h)
}

/// A name, a line from -1 to 1 with 0 in the middle, and the number. Returns the new value if
/// the user has changed it.
fn slider(
    ui: &mut Widgets,
    id: Id,
    rect: Rect,
    (label, shown): (&str, &str),
    value: f32,
    nudge: f32,
) -> Option<f32> {
    let s = ui.scale;
    let held = ui.track(id, rect);
    let ink = ui.theme.ink;
    let back = alpha(ink, 0.04 + 0.05 * held.reaction);
    ui.shapes.rounded(rect, 12.0 * s, back);
    let middle = rect.y + 15.0 * s;
    let number = ui.text.width(shown, 12.0 * s);
    let side = 12.0 * s;
    let right = rect.x + rect.w - side - number;
    ui.label(shown, right, middle, number + s, 12.0, 0.8);
    let room = right - rect.x - 2.0 * side;
    ui.label(label, rect.x + side, middle, room, 13.0, 0.9);

    let knob = 9.0 * s;
    let (left, length) = (rect.x + side + knob, rect.w - 2.0 * (side + knob));
    let y = rect.y + 33.0 * s;
    let place = |value: f32| left + (value.clamp(-1.0, 1.0) + 1.0) / 2.0 * length;
    let mut new = None;
    if let Some(at) = held.at {
        let share = ((at[0] - left) / length).clamp(0.0, 1.0) * 2.0 - 1.0;
        // Zero is easy to find again.
        new = Some(if share.abs() < 0.03 { 0.0 } else { share });
    }
    if held.nudge != 0 {
        new = Some((value + held.nudge as f32 * nudge).clamp(-1.0, 1.0));
    }
    let now = place(new.unwrap_or(value));
    let zero = place(0.0);
    let track = |from: f32, to: f32| Rect::new(from, y - 2.0 * s, to - from, 4.0 * s);
    let (faint, accent) = (alpha(ink, 0.25), ui.theme.accent);
    ui.shapes
        .rounded(track(left, left + length), 2.0 * s, faint);
    ui.shapes
        .rounded(track(zero.min(now), zero.max(now)), 2.0 * s, accent);
    ui.shapes.circle([zero, y], 2.5 * s, accent, 0.0, accent);
    let edge = ui.theme.surface;
    ui.shapes
        .circle([now, y], knob + held.reaction * s, accent, 2.0 * s, edge);
    new
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (u32, u32) = (6000, 4000);

    fn editor() -> Editor {
        Editor::new(PhotoId(1), SIZE, Edit::default())
    }

    #[test]
    fn a_shape_is_kept_while_a_corner_moves() {
        let mut own = editor();
        own.choose(Shape::Square);
        assert_eq!(own.edit.size(SIZE), (4000, 4000));
        let from = own.edit.crop;
        own.drag(0, from, [0.2, 0.0]);
        let (w, h) = own.edit.size(SIZE);
        assert!(w.abs_diff(h) < 3 && w <= 4000, "{w} x {h}");
        own.drag(2, own.edit.crop, [-0.2, -0.3]);
        let (w, h) = own.edit.size(SIZE);
        assert!(w.abs_diff(h) < 3 && w < 3500, "{w} x {h}");
        // The same once more lays it on its other side.
        own.choose(Shape::Wide);
        let (w, h) = own.edit.size(SIZE);
        assert!((w as f32 / h as f32 - 16.0 / 9.0).abs() < 0.01);
        own.choose(Shape::Wide);
        let (w, h) = own.edit.size(SIZE);
        assert!((h as f32 / w as f32 - 16.0 / 9.0).abs() < 0.01);
    }

    #[test]
    fn a_crop_never_leaves_the_photo() {
        let mut own = editor();
        for angle in [0, 700, -1500] {
            own.straighten(angle);
            assert!(own.edit.is_inside(SIZE));
            for handle in 0..=INSIDE {
                for by in [[0.4, 0.1], [-0.6, 0.6], [0.0, -3.0], [2.0, 2.0]] {
                    own.drag(handle, own.edit.crop, by);
                    let [l, t, r, b] = own.edit.crop;
                    assert!(own.edit.is_inside(SIZE) && l < r && t < b);
                }
            }
        }
    }

    #[test]
    fn straightening_back_gives_the_crop_back() {
        let mut own = editor();
        own.drag(0, own.edit.crop, [0.1, 0.1]);
        let before = own.edit;
        own.straighten(900);
        assert_ne!(own.edit.crop, before.crop);
        own.straighten(0);
        assert_eq!(own.edit, before);
        // Turned in between as well.
        own.straighten(900);
        own.turn(true);
        own.straighten(0);
        assert_eq!(own.edit, before.turned(true));
        own.reset();
        assert!(own.edit.is_none() && own.is_changed() == !own.first.is_none());
    }
}
