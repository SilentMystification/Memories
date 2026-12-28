//! Asks about pairs of photos that may be the same picture, one pair at a time, with what is
//! different between them as a negative. Nothing happens to any file.

use crate::appear::Fade;
use crate::overlay::bytes;
use crate::photos::Place;
use crate::renderer::{original_texture, PhotoQuad, Renderer, Shrinker, BARE};
use crate::review::date;
use crate::theme::alpha;
use crate::video::write;
use crate::widgets::{Id, Widgets, TARGET};
use crate::{icons::Icon, Rect};
use memories_engine::{Compared, PhotoId, Scene, NO_DATE};
use memories_gpu::{wgpu, Gpu};
use std::sync::Arc;

/// Seconds to appear, and then for the pictures.
const OPENING: f64 = 0.2;
const PICTURES: f64 = 0.15;

const CLOSE: Id = crate::widgets::Id(1440);
const BACK: Id = crate::widgets::Id(1441);
const NEXT: Id = crate::widgets::Id(1442);
const SAME: Id = crate::widgets::Id(1443);
const DIFFERENT: Id = crate::widgets::Id(1444);

/// Logical pixels.
const PADDING: f32 = 12.0;
const GAP: f32 = 8.0;
/// Of the text below a picture.
const TEXT: f32 = 58.0;
const WIDEST: f32 = 460.0;

/// What the user does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Close,
    /// Another pair.
    Turn(bool),
    /// Whether both are the same picture.
    Tell(bool),
}

struct Question {
    photos: [PhotoId; 2],
    likely: u8,
    answer: Option<bool>,
}

/// The negative on the GPU.
struct Negative {
    texture: wgpu::Texture,
    images: Option<(u32, wgpu::BindGroup)>,
}

pub struct Resolving {
    /// Those that the user has not decided about yet, the most likely ones first.
    questions: Vec<Question>,
    /// Behind the last one is the end.
    at: usize,
    /// Of the pair that is shown, once it is there.
    compared: Option<Arc<Compared>>,
    asked: Option<[PhotoId; 2]>,
    negative: Option<Negative>,
    /// Where the negative belongs, as of the last frame.
    place: Rect,
    /// Where the photos belong.
    pub places: Vec<Place>,
    fade: Fade,
    pictures: f32,
}

/// How many pairs the user could decide about.
pub fn open_questions(scene: &Scene) -> usize {
    questions(scene).count()
}

fn questions(scene: &Scene) -> impl Iterator<Item = Question> + '_ {
    let photos = &scene.snapshot.photos;
    let there = |photo| {
        photos
            .position(photo)
            .is_some_and(|row| !photos.missing[row])
    };
    let open = photos.pairs.iter().filter(|(_, pair)| pair.same.is_none());
    let open = open.filter(move |((a, b), _)| there(*a) && there(*b));
    open.map(|((a, b), pair)| Question {
        photos: [*a, *b],
        likely: pair.likely,
        answer: None,
    })
}

impl Resolving {
    pub fn new(scene: &Scene) -> Self {
        let mut questions: Vec<Question> = questions(scene).collect();
        questions.sort_by_key(|question| std::cmp::Reverse(question.likely));
        Self {
            questions,
            at: 0,
            compared: None,
            asked: None,
            negative: None,
            place: Rect::new(0.0, 0.0, 0.0, 0.0),
            places: Vec::new(),
            fade: Fade::new(OPENING),
            pictures: 0.0,
        }
    }

    pub fn close(&mut self) {
        self.fade.close();
    }

    pub fn is_open(&self) -> bool {
        self.fade.is_open()
    }

    pub fn is_gone(&self) -> bool {
        self.fade.is_gone()
    }

    /// Nothing behind it can be seen.
    pub fn covers(&self) -> bool {
        self.fade.is_open() && self.fade.shown() == 1.0
    }

    pub fn shown(&self) -> f32 {
        self.fade.shown()
    }

    pub fn pictures(&self) -> f32 {
        self.pictures
    }

    /// Returns whether it is still moving.
    pub fn update(&mut self, seconds: f64) -> bool {
        let moving = self.fade.update(seconds);
        let goal = self.covers() as u32 as f32;
        let step = (seconds / PICTURES) as f32;
        self.pictures = (self.pictures + step).min(goal);
        moving || self.pictures != goal
    }

    /// The two photos that the engine should compare now, once for each time they come.
    pub fn wish(&mut self) -> Option<[PhotoId; 2]> {
        let now = self.questions.get(self.at)?.photos;
        (self.asked.replace(now) != Some(now)).then_some(now)
    }

    /// The engine has compared two photos.
    pub fn compared(&mut self, compared: &Arc<Compared>, gpu: &Gpu, shrinker: &Shrinker) {
        let now = self.questions.get(self.at).map(|question| question.photos);
        if now != Some(compared.photos) {
            return;
        }
        self.compared = Some(compared.clone());
        self.negative = compared.negative.as_ref().map(|image| {
            let texture = original_texture(gpu, image.width, image.height, 1);
            write(gpu, &texture, &image.pixels);
            shrinker.run(gpu, &texture);
            Negative {
                texture,
                images: None,
            }
        });
    }

    fn show(&mut self, index: usize) {
        self.at = index.min(self.questions.len());
        (self.compared, self.asked, self.negative) = (None, None, None);
    }

    /// Returns what the engine should remember.
    pub fn act(&mut self, act: Act) -> Option<([PhotoId; 2], bool)> {
        match act {
            Act::Close => self.close(),
            Act::Turn(true) if self.at < self.questions.len() => self.show(self.at + 1),
            Act::Turn(true) => {}
            Act::Turn(false) => self.show(self.at.saturating_sub(1)),
            Act::Tell(same) => {
                let question = self.questions.get_mut(self.at)?;
                question.answer = Some(same);
                let photos = question.photos;
                self.show(self.at + 1);
                return Some((photos, same));
            }
        }
        None
    }

    /// The negative, in its place.
    pub fn quad(&self) -> Option<PhotoQuad> {
        let texture = &self.negative.as_ref()?.texture;
        let (w, h) = (texture.width() as f32, texture.height() as f32);
        let scale = (self.place.w / w).min(self.place.h / h);
        Some(PhotoQuad {
            center: self.place.center(),
            size: [w * scale, h * scale],
            uv: [0.0, 0.0, 1.0, 1.0],
            bounds: [0.0, 0.0, 1.0, 1.0],
            alpha: self.pictures,
            turn: BARE | 1,
            ..Default::default()
        })
    }

    /// Call before [`Resolving::images`], after the quads were uploaded.
    pub fn bind(&mut self, gpu: &Gpu, renderer: &Renderer) {
        if let Some(negative) = &mut self.negative {
            let made = negative.images.as_ref().map(|(made, _)| *made);
            if made != Some(renderer.generation) {
                let group = renderer.image_group(gpu, &negative.texture, None);
                negative.images = Some((renderer.generation, group));
            }
        }
    }

    pub fn images(&self) -> Option<&wgpu::BindGroup> {
        Some(&self.negative.as_ref()?.images.as_ref()?.1)
    }

    pub fn draw(
        &mut self,
        ui: &mut Widgets,
        scene: &Scene,
        window: Rect,
        inside: Rect,
    ) -> Option<Act> {
        self.places.clear();
        ui.surface(window, 0.0);
        ui.steady = true;
        let window_scale = ui.scale;
        // Everything has to be there, so all of it is smaller in a tiny window.
        let tall = inside.h > inside.w * 1.2;
        let rows = if tall { 2.0 } else { 1.0 };
        let least = 2.0 * PADDING + 2.0 * (TARGET + GAP) + rows * (TEXT + 60.0);
        ui.scale = ui.scale.min(inside.h / least).min(inside.w / 320.0);
        let s = ui.scale;
        let (padding, gap, target) = (PADDING * s, GAP * s, TARGET * s);
        let (left, right) = (inside.x + padding, inside.x + inside.w - padding);
        let top = inside.y + padding;
        let mut act = None;

        let close = Rect::new(right - target, top, target, target);
        if ui.icon_button(CLOSE, close, Icon::Close) {
            act = Some(Act::Close);
        }
        let count = self.questions.len();
        let mut x = left;
        for (id, label, next) in [(BACK, "←", false), (NEXT, "→", true)] {
            let possible = if next { self.at < count } else { self.at > 0 };
            if possible {
                let rect = Rect::new(x, top, target, target);
                if ui.button(id, rect, None, label, false) {
                    act = Some(Act::Turn(next));
                }
            }
            // They stay where they are, or one would press the wrong one.
            x += target + gap;
        }
        let (title, note) = self.heading();
        let middle = top + target / 2.0;
        ui.two_lines(x + 4.0 * s, middle, close.x - x - 2.0 * gap, &title, &note);

        let bottom = inside.y + inside.h - padding;
        let area = Rect::new(left, top + target + gap, right - left, 0.0);
        if let Some(question) = self.questions.get(self.at) {
            let answer = question.answer;
            let width = ((area.w - gap) / 2.0).min(WIDEST * s);
            let start = area.x + (area.w - 2.0 * width - gap) / 2.0;
            for (i, (id, label, same)) in [
                (DIFFERENT, "Different", false),
                (SAME, "The same picture", true),
            ]
            .into_iter()
            .enumerate()
            {
                let at = start + i as f32 * (width + gap);
                let rect = Rect::new(at, bottom - target, width, target);
                if ui.button(id, rect, None, label, answer == Some(same)) {
                    act = Some(Act::Tell(same));
                }
            }
            let high = bottom - target - gap - area.y;
            self.draw_pictures(ui, scene, Rect { h: high, ..area }, tall);
        } else {
            let text = match count {
                0 => "There is nothing to decide. \"Find duplicates\" looks for more.",
                _ => "That was all. Photos that are the same picture are shown as one now. No file was changed.",
            };
            let mut y = area.y + 24.0 * s;
            for line in ui.text.wrapped(text, 16.0 * s, area.w, 6) {
                ui.label(&line, area.x, y, area.w, 16.0, 0.95);
                y += 22.0 * s;
            }
        }
        ui.steady = false;
        ui.scale = window_scale;
        act
    }

    fn heading(&self) -> (String, String) {
        let title = "Possible duplicates".to_owned();
        let count = self.questions.len();
        let Some(question) = self.questions.get(self.at) else {
            let same = |same| {
                self.questions
                    .iter()
                    .filter(move |q| q.answer == Some(same))
            };
            let note = match count {
                0 => String::new(),
                _ => format!(
                    "{} the same  ·  {} different",
                    same(true).count(),
                    same(false).count()
                ),
            };
            return (title, note);
        };
        let mut note = vec![format!("{} % likely the same", question.likely)];
        if let Some(seen) = &self.compared {
            let all = [
                (seen.turned, "turned"),
                (seen.mirrored, "mirrored"),
                (seen.cropped, "cropped"),
                (seen.adjusted, "other colors"),
            ];
            note.extend(
                all.iter()
                    .filter(|(is, _)| *is)
                    .map(|(_, what)| (*what).to_owned()),
            );
        }
        let title = match count {
            1 => title,
            _ => format!("Pair {} of {count}", self.at + 1),
        };
        (title, note.join("  ·  "))
    }

    /// Both photos and the negative, beside each other or with the negative below.
    fn draw_pictures(&mut self, ui: &mut Widgets, scene: &Scene, area: Rect, tall: bool) {
        let s = ui.scale;
        let gap = GAP * s;
        let (columns, rows) = if tall { (2, 2) } else { (3, 1) };
        let width = (area.w + gap) / columns as f32 - gap;
        let height = (area.h + gap) / rows as f32 - gap;
        let photos = self.questions[self.at].photos;
        for i in 0..3 {
            let (column, row) = (i % columns, i / columns);
            // The negative is as large as there is room for.
            let wide = if tall && i == 2 { area.w } else { width };
            let card = Rect::new(
                area.x + column as f32 * (width + gap),
                area.y + row as f32 * (height + gap),
                wide,
                height,
            );
            ui.shapes.rounded(card, 12.0 * s, alpha(ui.theme.ink, 0.05));
            let inner = card.inset(8.0 * s);
            let picture = Rect {
                h: (inner.h - TEXT * s).max(1.0),
                ..inner
            };
            let lines = match photos.get(i) {
                Some(photo) => {
                    let (pixels, lines) = about(scene, *photo, self.compared.as_deref(), i);
                    self.places.push(Place {
                        photo: *photo,
                        pixels,
                        rect: picture,
                        part: None,
                    });
                    lines
                }
                None => {
                    self.place = picture;
                    let there = self.compared.as_ref().map(|seen| seen.negative.is_some());
                    match there {
                        None => ["Comparing…".into(), String::new(), String::new()],
                        Some(false) => [
                            "They cannot be compared".into(),
                            "One has no thumbnail yet".into(),
                            String::new(),
                        ],
                        Some(true) => [
                            "The difference".into(),
                            "White where both are the same,".into(),
                            "dark where they are not".into(),
                        ],
                    }
                }
            };
            let mut y = picture.y + picture.h + 14.0 * s;
            for (n, line) in lines.iter().enumerate() {
                let (size, strength) = if n == 0 { (14.0, 1.0) } else { (12.0, 0.8) };
                ui.label(line, inner.x, y, inner.w, size, strength);
                y += 18.0 * s;
            }
        }
    }
}

/// The size of a photo, and what tells it from another: its name, its file, and when and with
/// which camera it was taken.
fn about(
    scene: &Scene,
    photo: PhotoId,
    compared: Option<&Compared>,
    which: usize,
) -> ((u32, u32), [String; 3]) {
    let photos = &scene.snapshot.photos;
    let Some(row) = photos.position(photo) else {
        return ((0, 0), Default::default());
    };
    let name = compared.and_then(|seen| seen.names[which].clone());
    let (w, h) = photos.whole(row);
    let kind = photos.kinds[row][0].name().unwrap_or_default();
    let file = format!("{kind}  ·  {w} × {h}  ·  {}", bytes(photos.file_size[row]));
    let taken = match photos.taken[row] {
        NO_DATE => "No date".into(),
        taken => date(taken),
    };
    let camera = scene.snapshot.device_name(photos.device[row]);
    let taken = format!("{taken}  ·  {}", camera.unwrap_or("No camera"));
    let pixels = (photos.width[row], photos.height[row]);
    (pixels, [name.unwrap_or_default(), file, taken])
}
