//! Goes through many photos quickly, one at a time and as large as possible: each decision
//! goes on to the next photo at once. Everything can be done with keys, and with buttons and
//! swipes just the same.

use crate::appear::Fade;
use crate::icons::Icon;
use crate::photos::Place;
use crate::shape::Effect;
use crate::slideshow::{photos_of, Source};
use crate::widgets::{Id, Widgets, TARGET};
use crate::{Point, Rect};
use memories_engine::{fields, PhotoId, Scene};
use std::collections::HashSet;

pub const CLOSE: Id = crate::widgets::Id(4500);
const BACK: Id = crate::widgets::Id(4501);
const NEXT: Id = crate::widgets::Id(4502);
const PICK: Id = crate::widgets::Id(4503);
const REJECT: Id = crate::widgets::Id(4504);
/// Between stars and groups.
const NUMBERS: Id = crate::widgets::Id(4505);
const NEW_GROUP: Id = crate::widgets::Id(4506);
const SKIP: Id = crate::widgets::Id(4507);
const SHOW_PICKED: Id = crate::widgets::Id(4508);
const SHOW_REJECTED: Id = crate::widgets::Id(4509);
const AGAIN: Id = crate::widgets::Id(4510);
/// One for each number.
const TARGETS: Id = crate::widgets::Id(4520);

const OPENING: f64 = 0.2;
/// Seconds for a photo to go away.
const LEAVING: f64 = 0.16;
/// Logical pixels.
const MARGIN: f32 = 12.0;
const GAP: f32 = 8.0;
const GROUP: f32 = 150.0;
/// Below this height, the photo is behind the controls, or nothing would be left of it.
const TALL: f32 = 420.0;
/// Logical pixels per second that count as a swipe.
const SWIPE: f32 = 500.0;
pub const MOST_GROUPS: usize = 9;

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Close,
    Flag(PhotoId, bool),
    Stars(PhotoId, u8),
    /// Into a group with this name.
    Group(PhotoId, String),
    /// Asks for a group.
    AskGroup(PhotoId),
    Undo,
    /// These photos in a tab.
    Show(Vec<PhotoId>, String),
}

pub struct Sorter {
    fade: Fade,
    pub source: Source,
    list: Vec<PhotoId>,
    at: usize,
    /// All have been seen.
    finished: bool,
    /// Photos with a decision are passed over.
    skip: bool,
    /// Decided here. The scene hears of it a little later.
    decided: HashSet<PhotoId>,
    /// Numbers are groups, and not stars.
    by_group: bool,
    /// The groups with their numbers from 1.
    groups: Vec<String>,
    /// Where decisions were made, to go back there.
    history: Vec<PhotoId>,
    picked: usize,
    rejected: usize,
    /// The photo before, how far it has gone, and to where.
    leaving: Option<(PhotoId, f64, Point)>,
    /// 1 is all of the photo.
    zoom: f32,
    /// Where the middle of the photo is, from that of its area, in pixels.
    offset: Point,
}

impl Sorter {
    pub fn new(source: Source, scene: &Scene, first: Option<PhotoId>) -> Self {
        let known = &scene.snapshot.fields;
        let mut groups: Vec<_> = known.values_of(fields::GROUP).into_iter().collect();
        // The newest ones are the most likely to be wanted.
        groups.sort_by_key(|value| std::cmp::Reverse(value.id));
        let mut groups: Vec<String> = groups
            .iter()
            .take(MOST_GROUPS)
            .map(|value| value.name.clone())
            .collect();
        groups.reverse();
        let mut out = Self {
            fade: Fade::new(OPENING),
            source,
            list: Vec::new(),
            at: 0,
            finished: false,
            skip: false,
            decided: HashSet::new(),
            by_group: false,
            groups,
            history: Vec::new(),
            picked: 0,
            rejected: 0,
            leaving: None,
            zoom: 1.0,
            offset: [0.0; 2],
        };
        out.follow(scene);
        if let Some(place) = first.and_then(|first| out.list.iter().position(|p| *p == first)) {
            out.at = place;
        }
        out
    }

    pub fn is_open(&self) -> bool {
        self.fade.is_open()
    }

    pub fn is_gone(&self) -> bool {
        self.fade.is_gone()
    }

    pub fn close(&mut self) {
        self.fade.close();
    }

    pub fn covers(&self) -> bool {
        self.fade.shown() == 1.0
    }

    pub fn shown(&self) -> f32 {
        self.fade.shown()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn current(&self) -> Option<PhotoId> {
        self.list.get(self.at).copied().filter(|_| !self.finished)
    }

    /// Takes over what has changed in the library.
    pub fn follow(&mut self, scene: &Scene) {
        let current = self.list.get(self.at).copied();
        self.list = photos_of(scene, &self.source, true);
        let place = current.and_then(|photo| self.list.iter().position(|p| *p == photo));
        self.at = place
            .unwrap_or(self.at)
            .min(self.list.len().saturating_sub(1));
        let flag = |photo: &PhotoId| scene.marks.get(photo).and_then(|mark| mark.picked);
        let count = |own: bool| self.list.iter().filter(|p| flag(p) == Some(own)).count();
        (self.picked, self.rejected) = (count(true), count(false));
    }

    fn is_decided(&self, scene: &Scene, photo: PhotoId) -> bool {
        let mark = scene.marks.get(&photo);
        self.decided.contains(&photo)
            || mark.is_some_and(|mark| mark.picked.is_some() || mark.stars > 0)
    }

    /// The next one in this direction, `None` at the end.
    fn beside(&self, scene: &Scene, forward: bool) -> Option<usize> {
        let mut at = self.at;
        loop {
            at = match forward {
                true => at + 1,
                false => at.checked_sub(1)?,
            };
            let photo = *self.list.get(at)?;
            if !self.skip || !self.is_decided(scene, photo) {
                return Some(at);
            }
        }
    }

    /// Those to load now, so that they are there when their turn comes.
    pub fn coming(&self, scene: &Scene) -> Vec<PhotoId> {
        let next = self.beside(scene, true);
        let after = next.and_then(|next| self.list.get(next + 1)).copied();
        let next = next.map(|at| self.list[at]);
        next.into_iter().chain(after).collect()
    }

    fn go(&mut self, to: usize, way: Point) {
        self.leaving = self.current().map(|photo| (photo, 0.0, way));
        self.at = to;
        (self.zoom, self.offset) = (1.0, [0.0; 2]);
    }

    pub fn turn(&mut self, scene: &Scene, forward: bool) {
        if self.finished {
            if !forward {
                self.finished = false;
            }
            return;
        }
        match self.beside(scene, forward) {
            Some(to) => self.go(to, [if forward { -1.0 } else { 1.0 }, 0.0]),
            None if forward => {
                self.go(self.at, [-1.0, 0.0]);
                self.finished = true;
            }
            None => {}
        }
    }

    /// After a decision about the current photo.
    pub fn decide(&mut self, scene: &Scene, way: Point) {
        let Some(photo) = self.current() else { return };
        self.decided.insert(photo);
        self.history.push(photo);
        self.turn(scene, true);
        if let Some((_, _, to)) = &mut self.leaving {
            *to = way;
        }
    }

    /// Back to where the last decision was made.
    pub fn undo(&mut self) -> Option<Act> {
        let photo = self.history.pop()?;
        self.decided.remove(&photo);
        self.finished = false;
        if let Some(to) = self.list.iter().position(|other| *other == photo) {
            self.go(to, [1.0, 0.0]);
        }
        Some(Act::Undo)
    }

    /// A group that was chosen by its name. It gets a number if there is one left.
    pub fn grouped(&mut self, scene: &Scene, name: &str) {
        if !self.groups.iter().any(|group| group == name) {
            if self.groups.len() == MOST_GROUPS {
                self.groups.remove(0);
            }
            self.groups.push(name.to_owned());
        }
        self.by_group = true;
        self.decide(scene, [0.0, -1.0]);
    }

    pub fn flag(&self, picked: bool) -> Option<Act> {
        Some(Act::Flag(self.current()?, picked))
    }

    pub fn number(&self, number: u8) -> Option<Act> {
        let photo = self.current()?;
        match number {
            0 => (!self.by_group).then_some(Act::Stars(photo, 0)),
            _ if self.by_group => {
                let group = self.groups.get(number as usize - 1)?;
                Some(Act::Group(photo, group.clone()))
            }
            1..=5 => Some(Act::Stars(photo, number)),
            _ => None,
        }
    }

    pub fn escape(&mut self) -> Option<Act> {
        if self.zoom > 1.0 {
            self.show_all();
            return None;
        }
        Some(Act::Close)
    }

    pub fn show_all(&mut self) {
        (self.zoom, self.offset) = (1.0, [0.0; 2]);
    }

    /// Returns whether something moves.
    pub fn update(&mut self, seconds: f64, moves: bool) -> bool {
        let mut busy = self.fade.update(seconds);
        if let Some((_, t, _)) = &mut self.leaving {
            *t += seconds / LEAVING;
            if *t >= 1.0 || !moves {
                self.leaving = None;
            }
            busy = true;
        }
        busy
    }

    /// Where the photo has room.
    fn area(&self, inside: Rect, s: f32) -> Rect {
        if inside.h < TALL * s {
            return inside;
        }
        let (above, below) = ((TARGET + 2.0 * GAP) * s, (2.0 * TARGET + 3.5 * GAP) * s);
        Rect::new(
            inside.x,
            inside.y + above,
            inside.w,
            inside.h - above - below,
        )
    }

    /// Where a photo of this size is, as large as it is now.
    fn rect(&self, pixels: (u32, u32), inside: Rect, s: f32, zoom: f32) -> Rect {
        let area = self.area(inside, s);
        let (w, h) = (pixels.0.max(1) as f32, pixels.1.max(1) as f32);
        // One that is smaller than the window stays as sharp as it is.
        let fit = (area.w / w).min(area.h / h).min(1.0) * zoom;
        let [x, y] = area.center();
        let (w, h) = (w * fit, h * fit);
        Rect::new(x - w / 2.0, y - h / 2.0, w, h)
    }

    /// What is drawn, with how strongly, and what to load.
    pub fn places(&self, scene: &Scene, inside: Rect, s: f32, moves: bool) -> Vec<(Place, f32)> {
        let photos = &scene.snapshot.photos;
        let shown = self.fade.shown();
        let place = |photo: PhotoId, zoom: f32, [dx, dy]: Point| {
            let row = photos.position(photo)?;
            let pixels = (photos.width[row], photos.height[row]);
            let mut rect = self.rect(pixels, inside, s, zoom);
            (rect.x, rect.y) = (rect.x + dx, rect.y + dy);
            Some(Place {
                photo,
                pixels,
                rect,
                part: None,
            })
        };
        let mut out = Vec::new();
        let current = self.current();
        let now = current.and_then(|photo| place(photo, self.zoom, self.offset));
        out.extend(now.map(|place| (place, shown)));
        if let Some((photo, t, way)) = self.leaving.filter(|(photo, ..)| Some(*photo) != current) {
            let far = if moves {
                0.35 * t as f32 * inside.w.min(inside.h)
            } else {
                0.0
            };
            let gone = place(photo, 1.0, way.map(|v| v * far));
            out.extend(gone.map(|place| (place, shown * (1.0 - t as f32))));
        }
        let coming = self.coming(scene).into_iter();
        out.extend(coming.filter_map(|photo| Some((place(photo, 1.0, [0.0; 2])?, 0.0))));
        out
    }

    /// Closer to what is at this place. Below 1, all of the photo stays in view.
    pub fn zoom_by(&mut self, scene: &Scene, inside: Rect, s: f32, at: Point, factor: f32) {
        let photos = &scene.snapshot.photos;
        let Some(row) = self.current().and_then(|photo| photos.position(photo)) else {
            return;
        };
        let pixels = (photos.width[row], photos.height[row]);
        let fit = self.rect(pixels, inside, s, 1.0);
        // Until each pixel of the photo is two in the window.
        let most = (2.0 * pixels.0.max(1) as f32 / fit.w.max(1.0)).max(1.0);
        let before = self.zoom;
        self.zoom = (self.zoom * factor).clamp(1.0, most);
        let ratio = self.zoom / before;
        let middle = fit.center();
        for i in 0..2 {
            let from = at[i] - middle[i];
            self.offset[i] = from - (from - self.offset[i]) * ratio;
        }
        self.keep_in(fit, inside);
    }

    /// To the pixels of the photo, or back to all of it.
    pub fn toggle_zoom(&mut self, scene: &Scene, inside: Rect, s: f32, at: Option<Point>) {
        if self.zoom > 1.0 {
            return self.show_all();
        }
        let photos = &scene.snapshot.photos;
        let row = self.current().and_then(|photo| photos.position(photo));
        let Some(row) = row else { return };
        let pixels = (photos.width[row], photos.height[row]);
        let fit = self.rect(pixels, inside, s, 1.0);
        let real = pixels.0 as f32 / fit.w.max(1.0);
        self.zoom_by(scene, inside, s, at.unwrap_or(fit.center()), real);
    }

    fn keep_in(&mut self, fit: Rect, inside: Rect) {
        for (i, (size, room)) in [(fit.w, inside.w), (fit.h, inside.h)]
            .into_iter()
            .enumerate()
        {
            let most = ((size * self.zoom - room) / 2.0).max(0.0);
            self.offset[i] = self.offset[i].clamp(-most, most);
        }
    }

    pub fn pan(&mut self, scene: &Scene, inside: Rect, s: f32, [dx, dy]: Point) {
        if self.zoom > 1.0 {
            self.offset = [self.offset[0] + dx, self.offset[1] + dy];
            self.zoom_by(scene, inside, s, [0.0; 2], 1.0);
        }
    }

    /// Up picks, down rejects, and sideways is only another photo.
    pub fn swipe(&mut self, scene: &Scene, [vx, vy]: Point, s: f32) -> Option<Act> {
        if self.zoom > 1.0 || vx.hypot(vy) < SWIPE * s {
            return None;
        }
        if vx.abs() > 1.5 * vy.abs() {
            self.turn(scene, vx < 0.0);
            return None;
        }
        (vy.abs() > 1.5 * vx.abs()).then(|| self.flag(vy < 0.0))?
    }

    fn with_flag(&self, scene: &Scene, own: bool) -> Vec<PhotoId> {
        let flag = |photo: &PhotoId| scene.marks.get(photo).and_then(|mark| mark.picked);
        let all = self.list.iter().filter(|photo| flag(photo) == Some(own));
        all.copied().collect()
    }

    pub fn draw(&mut self, ui: &mut Widgets, scene: &Scene, inside: Rect) -> Option<Act> {
        let s = ui.scale;
        ui.shapes.effect(Effect {
            origin: inside.center(),
            scale: 1.0,
            opacity: self.fade.shown(),
            turn: 0.0,
        });
        let (margin, gap, target) = (MARGIN * s, GAP * s, TARGET * s);
        let mut act = None;
        let right = inside.x + inside.w - margin - target;
        let top = inside.y + gap;
        if ui.icon_button(CLOSE, Rect::new(right, top, target, target), Icon::Close) {
            act = Some(Act::Close);
        }
        self.draw_title(
            ui,
            Rect::new(
                inside.x + margin,
                top,
                right - gap - inside.x - margin,
                target,
            ),
        );
        let act = if self.finished || self.list.is_empty() {
            self.draw_end(ui, scene, inside)
        } else {
            self.draw_buttons(ui, scene, inside)
        }
        .or(act);
        ui.shapes.effect(Effect::NONE);
        act
    }

    fn draw_title(&self, ui: &mut Widgets, area: Rect) {
        let s = ui.scale;
        let title = match self.current() {
            Some(_) => format!("{} of {}", self.at + 1, self.list.len()),
            None => format!("{} photos", self.list.len()),
        };
        let note = format!("{} picked, {} rejected", self.picked, self.rejected);
        let title = ui.text.fitted(&title, 15.0 * s, area.w - 24.0 * s);
        let note = ui.text.fitted(&note, 12.0 * s, area.w - 24.0 * s);
        let wide = ui.text.width(&title, 15.0 * s);
        let wide = wide.max(ui.text.width(&note, 12.0 * s)) + 24.0 * s;
        ui.surface(Rect::new(area.x, area.y, wide, area.h), 14.0);
        let x = area.x + 12.0 * s;
        ui.label(&title, x, area.y + 0.34 * area.h, wide, 15.0, 0.95);
        ui.label(&note, x, area.y + 0.72 * area.h, wide, 12.0, 0.6);
    }

    fn draw_buttons(&mut self, ui: &mut Widgets, scene: &Scene, inside: Rect) -> Option<Act> {
        let s = ui.scale;
        let photo = self.current()?;
        let mark = scene.marks.get(&photo).copied().unwrap_or_default();
        let (margin, gap, target) = (MARGIN * s, GAP * s, TARGET * s);
        let mut act = None;
        let row = |up: f32| inside.y + inside.h - gap - target - up * (target + gap);
        let room = inside.w - 2.0 * margin;

        // The decisions, in the middle.
        let wide = ((room - 2.0 * target - 3.0 * gap) / 2.0).clamp(target, 170.0 * s);
        let all = 2.0 * target + 2.0 * wide + 3.0 * gap;
        let mut x = inside.x + (inside.w - all) / 2.0;
        let mut place = |width: f32| {
            let rect = Rect::new(x, row(0.0), width, target);
            x += width + gap;
            rect
        };
        if ui
            .called("Previous photo")
            .icon_button(BACK, place(target), Icon::Left)
        {
            self.turn(scene, false);
        }
        let names = if wide > 100.0 * s {
            ["✕ Reject", "✓ Pick"]
        } else {
            ["✕", "✓"]
        };
        let on = |own: bool| mark.picked == Some(own);
        let (reject, pick) = (place(wide), place(wide));
        for (id, rect, own, name) in [
            (REJECT, reject, false, names[0]),
            (PICK, pick, true, names[1]),
        ] {
            ui.surface(rect, 12.0);
            if ui.button(id, rect, None, name, on(own)) {
                act = self.flag(own);
            }
        }
        if ui
            .called("Next photo")
            .icon_button(NEXT, place(target), Icon::Right)
        {
            self.turn(scene, true);
        }

        // The numbers above, as many as there is room for.
        let label = if self.by_group { "Stars" } else { "Groups" };
        let switch = 76.0 * s;
        let free = room - switch - gap;
        let mut x = inside.x + margin;
        if self.by_group {
            let count = self.groups.len();
            let fitting = ((free - target) / (target + gap)).max(0.0) as usize;
            let count = count.min(fitting);
            let each = ((free - target - gap * count as f32) / count.max(1) as f32)
                .min(GROUP * s)
                .max(target);
            let used = count as f32 * (each + gap) + target + gap + switch;
            x += (room - used).max(0.0) / 2.0;
            for n in 0..count {
                let rect = Rect::new(x, row(1.0), each, target);
                let name = &self.groups[n];
                let text = if each > 80.0 * s {
                    format!("{} {name}", n + 1)
                } else {
                    (n + 1).to_string()
                };
                let value = scene.snapshot.fields.values_of(fields::GROUP);
                let inside = value
                    .iter()
                    .any(|value| value.name == *name && value.photos.binary_search(&photo).is_ok());
                ui.surface(rect, 12.0);
                if ui.button(TARGETS + n as u64, rect, None, &text, inside) {
                    act = self.number(n as u8 + 1);
                }
                x += each + gap;
            }
            if ui.called("New group").icon_button(
                NEW_GROUP,
                Rect::new(x, row(1.0), target, target),
                Icon::Plus,
            ) {
                act = Some(Act::AskGroup(photo));
            }
            x += target + gap;
        } else {
            // Closer to each other before one is left out.
            let step = (free / 5.0).clamp(target + 2.0 * s, target + gap);
            let count = (free / step + 0.001) as usize;
            let count = count.min(5);
            let used = count as f32 * step + switch;
            x += (room - used).max(0.0) / 2.0;
            for n in 0..count {
                let rect = Rect::new(x, row(1.0), target, target);
                ui.surface(rect, 12.0);
                let given = mark.stars as usize > n;
                if ui.button(TARGETS + n as u64, rect, None, "★", given) {
                    act = self.number(n as u8 + 1);
                }
                x += step;
            }
        }
        let rect = Rect::new(x, row(1.0), switch, target);
        ui.surface(rect, 12.0);
        if ui.button(NUMBERS, rect, None, label, false) {
            self.by_group = !self.by_group;
        }
        act
    }

    fn draw_end(&mut self, ui: &mut Widgets, scene: &Scene, inside: Rect) -> Option<Act> {
        let s = ui.scale;
        let (margin, gap, target) = (MARGIN * s, GAP * s, TARGET * s);
        let width = (360.0 * s).min(inside.w - 2.0 * margin);
        let open = self.list.len() - self.picked - self.rejected;
        let mut buttons = Vec::new();
        if self.picked > 0 {
            buttons.push((SHOW_PICKED, format!("Show the {} picked", self.picked)));
        }
        if self.rejected > 0 {
            buttons.push((
                SHOW_REJECTED,
                format!("Show the {} rejected", self.rejected),
            ));
        }
        if open > 0 {
            buttons.push((SKIP, format!("Go through the other {open}")));
        } else if !self.list.is_empty() {
            buttons.push((AGAIN, "Go through all again".into()));
        }
        // In a low window the last ones are left out, and the photos are found by a search.
        let above = target + 2.0 * gap;
        let fitting = (inside.h - above - 2.0 * margin - 40.0 * s) / (target + gap);
        buttons.truncate(fitting.max(0.0) as usize);
        let height = 2.0 * margin + 34.0 * s + buttons.len() as f32 * (target + gap);
        let y = (inside.y + (inside.h - height) / 2.0).max(inside.y + above);
        let rect = Rect::new(inside.x + (inside.w - width) / 2.0, y, width, height);
        if rect.y + rect.h > inside.y + inside.h {
            return None;
        }
        ui.surface(rect, 16.0);
        let inner = width - 2.0 * margin;
        let x = rect.x + margin;
        let title = match self.list.is_empty() {
            true => "There are no photos here",
            false => "That was the last one",
        };
        ui.label(title, x, rect.y + margin + 12.0 * s, inner, 18.0, 0.95);
        let mut y = rect.y + margin + 34.0 * s + gap;
        let mut act = None;
        for (id, label) in buttons {
            if ui.button(
                id,
                Rect::new(x, y, inner, target),
                None,
                &label,
                id == SHOW_PICKED,
            ) {
                match id {
                    SHOW_PICKED => {
                        act = Some(Act::Show(self.with_flag(scene, true), "Picked".into()));
                    }
                    SHOW_REJECTED => {
                        act = Some(Act::Show(self.with_flag(scene, false), "Rejected".into()));
                    }
                    _ => self.again(scene, id == SKIP),
                }
            }
            y += target + gap;
        }
        act
    }

    /// From the start, without those that are decided if `skip`.
    fn again(&mut self, scene: &Scene, skip: bool) {
        (self.finished, self.skip, self.at) = (false, skip, 0);
        self.leaving = None;
        if !skip {
            self.decided.clear();
        } else if self
            .list
            .first()
            .is_some_and(|p| self.is_decided(scene, *p))
        {
            match self.beside(scene, true) {
                Some(to) => self.at = to,
                None => self.finished = true,
            }
        }
    }
}
