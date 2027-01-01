//! A trip on the map: its way, and its photos in the order of time. The map follows them.

use super::*;
use memories_engine::{place_name, story, time_text, Finest, Stop};

const PICTURE: Id = crate::widgets::Id(4410);
const BACK: Id = crate::widgets::Id(4411);
const PLAY: Id = crate::widgets::Id(4412);
const NEXT: Id = crate::widgets::Id(4413);
const ALL_HERE: Id = crate::widgets::Id(4414);
/// The map is not closer than this, in pixels for the width of the world: there are no streets.
const CLOSEST_STOP: f64 = 2e5;
/// How fast the map follows, per second. Slower than what the user does with it.
pub(super) const PACE: f64 = 3.0;
/// The photo is beside the map from this width on, if the window is wider than high.
const BESIDE: f32 = 700.0;
const DOT: f32 = 6.0;

pub(super) struct Story {
    /// The trip.
    value: u32,
    name: String,
    stops: Vec<Stop>,
    stop: usize,
    /// Of those that are shown of the stop.
    photo: usize,
    playing: bool,
    seconds: f64,
    /// For how long the photo was there.
    seen: f64,
    /// What the stop is called, which takes a search.
    place: String,
}

impl Story {
    fn read(&mut self, scene: &Scene) {
        let value = scene.snapshot.fields.value(self.value);
        let photos = value.map(|value| value.photos.clone()).unwrap_or_default();
        let current = self.current();
        self.stops = story(scene, &photos);
        let shown = |stop: &Stop| stop.shown.iter().position(|photo| Some(*photo) == current);
        let all = self.stops.iter().enumerate();
        let there = all.filter_map(|(i, stop)| Some((i, shown(stop)?))).next();
        (self.stop, self.photo) = there.unwrap_or_default();
        self.name_place();
    }

    fn name_place(&mut self) {
        let stop = self.stops.get(self.stop);
        let name = stop.and_then(|stop| place_name(stop.place, Finest::City));
        self.place = name.unwrap_or_else(|| "Unknown place".into());
    }

    fn current(&self) -> Option<PhotoId> {
        let stop = self.stops.get(self.stop)?;
        stop.shown.get(self.photo).copied()
    }

    /// The stop and the photo after the current one, or before it. `None` at the ends.
    fn beside(&self, forward: bool) -> Option<(usize, usize)> {
        let stop = self.stops.get(self.stop)?;
        match forward {
            true if self.photo + 1 < stop.shown.len() => Some((self.stop, self.photo + 1)),
            true => Some((self.stop + 1, 0)).filter(|(next, _)| *next < self.stops.len()),
            false if self.photo > 0 => Some((self.stop, self.photo - 1)),
            false => {
                let before = self.stop.checked_sub(1)?;
                Some((before, self.stops[before].shown.len().saturating_sub(1)))
            }
        }
    }
}

impl Atlas {
    /// The map with the way of a trip instead of all photos.
    pub fn of_trip(
        scene: &Scene,
        value: u32,
        seconds: u16,
        (size, scale): ([f32; 2], f32),
    ) -> Option<Self> {
        let trip = scene.snapshot.fields.value(value)?;
        let mut own = Story {
            value,
            name: trip.name.clone(),
            stops: Vec::new(),
            stop: 0,
            photo: 0,
            playing: true,
            seconds: seconds.max(1) as f64,
            seen: 0.0,
            place: String::new(),
        };
        own.read(scene);
        if own.stops.is_empty() {
            return None;
        }
        let mut out = Self::new(None, size, scale);
        out.story = Some(own);
        // It begins with all of the way.
        if let Some((center, zoom)) = out.view_of(0..usize::MAX) {
            (out.center, out.zoom) = (center, zoom);
            out.settle();
        }
        Some(out)
    }

    /// The trip whose story is told.
    pub fn trip(&self) -> Option<u32> {
        self.story.as_ref().map(|own| own.value)
    }

    /// It goes on by itself after a while.
    pub fn is_playing(&self) -> bool {
        self.story.as_ref().is_some_and(|own| own.playing) && self.is_open()
    }

    /// For tests: the number of the stop, and the photo.
    pub fn told(&self) -> Option<(usize, PhotoId)> {
        let own = self.story.as_ref()?;
        Some((own.stop, own.current()?))
    }

    /// What is left for the map, for the photo and for the card below it.
    fn parts(&self) -> [Rect; 3] {
        let s = self.scale;
        let [w, h] = self.size;
        let margin = MARGIN * s;
        let high = 2.0 * margin + 46.0 * s + TARGET * s;
        let top = 2.0 * margin + TARGET * s;
        if w > h && w >= BESIDE * s {
            let left = (0.5 * w).max(w - 620.0 * s);
            let wide = w - left - margin;
            let card = Rect::new(left, h - margin - high, wide, high);
            let photo = Rect::new(left, top, wide, (card.y - margin - top).max(0.0));
            [Rect::new(0.0, top, left, h - top), photo, card]
        } else {
            let wide = (w - 2.0 * margin).min(CARD * s);
            let left = (w - wide) / 2.0;
            let card = Rect::new(left, h - margin - high, wide, high);
            let middle = top + 0.4 * (card.y - top).max(0.0);
            let photo = Rect::new(left, middle, wide, (card.y - margin - middle).max(0.0));
            [Rect::new(0.0, top, w, (middle - top).max(1.0)), photo, card]
        }
    }

    /// The view with these stops in the part that is for the map.
    pub(super) fn view_of(&self, stops: Range<usize>) -> Option<([f64; 2], f64)> {
        let own = self.story.as_ref()?;
        let stops = own.stops.get(stops.start..stops.end.min(own.stops.len()))?;
        let first = stops.first()?.at;
        let (mut least, mut most) = (first, first);
        for stop in stops {
            for i in 0..2 {
                least[i] = least[i].min(stop.at[i]);
                most[i] = most[i].max(stop.at[i]);
            }
        }
        let s = self.scale as f64;
        let [map, ..] = self.parts();
        let side = |size: f32, i: usize| {
            let room = (size as f64 - 70.0 * s).max(0.5 * size as f64);
            room / (most[i] - least[i]).max(1e-9)
        };
        let zoom = side(map.w, 0).min(side(map.h, 1)).min(CLOSEST_STOP * s);
        // Within the limits now, because what is beside the middle depends on it.
        let zoom = zoom.max(self.farthest());
        let [x, y] = map.center();
        let aside = [x - self.size[0] / 2.0, y - self.size[1] / 2.0];
        let center = [0, 1].map(|i| (least[i] + most[i]) / 2.0 - aside[i] as f64 / zoom);
        Some((center, zoom))
    }

    /// To where the story is, with the stops before and after it.
    fn follow(&mut self) {
        let Some(own) = &self.story else { return };
        let around = own.stop.saturating_sub(1)..own.stop + 2;
        self.fly(self.view_of(around));
    }

    /// Takes over what has changed in the trip.
    pub(super) fn read_story(&mut self, scene: &Scene) {
        if let Some(own) = &mut self.story {
            own.read(scene);
        }
    }

    pub(super) fn go_to(&mut self, stop: usize, photo: usize) {
        let Some(own) = &mut self.story else { return };
        let moved = own.stop != stop;
        (own.stop, own.photo, own.seen) = (stop, photo, 0.0);
        if moved {
            own.name_place();
            self.follow();
        }
    }

    /// To the next photo or the one before. The end stays, and after it comes the beginning.
    pub fn step(&mut self, forward: bool) {
        let Some(own) = &self.story else { return };
        match own.beside(forward) {
            Some((stop, photo)) => self.go_to(stop, photo),
            None if forward => self.go_to(0, 0),
            None => {}
        }
    }

    pub fn play(&mut self) {
        let Some(own) = &mut self.story else { return };
        own.playing = !own.playing;
        own.seen = 0.0;
        if own.playing && own.beside(true).is_none() {
            self.go_to(0, 0);
        }
    }

    pub(super) fn tell(&mut self, seconds: f64) {
        // First the whole way, then the map goes to the first stop.
        let arrived = self.arrived >= 1.0;
        let still = self.goal.is_none();
        let Some(own) = &mut self.story else { return };
        if !arrived || !own.playing || !still {
            return;
        }
        let before = own.seen;
        own.seen += seconds;
        if own.seen >= own.seconds {
            match own.beside(true) {
                Some((stop, photo)) => self.go_to(stop, photo),
                None => own.playing = false,
            }
        } else if before == 0.0 && own.stop == 0 && own.photo == 0 {
            self.follow();
        }
    }

    /// The photo that is shown, and the next one to have it ready.
    pub(super) fn arrange_story(&mut self, scene: &Scene) {
        let Some(own) = &self.story else { return };
        let photos = &scene.snapshot.photos;
        let [_, area, _] = self.parts();
        let place = |photo: PhotoId| {
            let row = photos.position(photo)?;
            let pixels = (photos.width[row].max(1), photos.height[row].max(1));
            let (w, h) = (pixels.0 as f32, pixels.1 as f32);
            let fit = (area.w / w).min(area.h / h);
            let [x, y] = area.center();
            let (w, h) = (w * fit, h * fit);
            let rect = Rect::new(x - w / 2.0, y - h / 2.0, w, h);
            Some(Place {
                photo,
                pixels,
                rect,
                part: None,
            })
        };
        let next = own
            .beside(true)
            .map(|(stop, photo)| own.stops[stop].shown[photo]);
        let shown = self.arrived();
        let all = [(own.current(), shown), (next, 0.0)];
        let all = all
            .into_iter()
            .filter_map(|(photo, opacity)| Some((place(photo?)?, opacity)));
        self.slides = all.collect();
    }

    /// The way between the stops, below the photo.
    pub(super) fn draw_way(&self, ui: &mut Widgets) {
        let Some(own) = &self.story else { return };
        let (s, shown) = (self.scale, self.arrived());
        let points: Vec<Point> = own
            .stops
            .iter()
            .map(|stop| self.on_screen(stop.at))
            .collect();
        let theme = ui.theme;
        for (i, two) in points.windows(2).enumerate() {
            // What is still to come is faint.
            let (color, width) = match i < own.stop {
                true => (alpha(theme.accent, 0.9 * shown), 3.0 * s),
                false => (alpha(theme.ink, 0.35 * shown), 2.0 * s),
            };
            ui.shapes.line(two[0], two[1], width, color);
        }
        let mut dot = |i: usize, size: f32| {
            let color = match i <= own.stop {
                true => alpha(theme.accent, shown),
                false => alpha(theme.ink, 0.6 * shown),
            };
            let border = alpha(theme.surface, shown);
            ui.shapes
                .circle(points[i], size * s, color, 1.5 * s, border);
        };
        (0..points.len()).for_each(|i| dot(i, DOT));
        // Above all others.
        if own.stop < points.len() {
            dot(own.stop, 1.7 * DOT);
        }
    }

    /// Of a stop that is there.
    pub(super) fn stop_at(&self, at: Point) -> Option<usize> {
        let own = self.story.as_ref()?;
        let far = |i: &usize| {
            let [x, y] = self.on_screen(own.stops[*i].at);
            (x - at[0]).hypot(y - at[1])
        };
        let near = (0..own.stops.len()).filter(|i| far(i) <= TARGET * self.scale / 2.0);
        near.min_by(|a, b| far(a).total_cmp(&far(b)))
    }

    /// The name of the trip, in place of the number of photos on the map.
    pub(super) fn story_title(&self) -> Option<(String, String)> {
        let own = self.story.as_ref()?;
        let count: usize = own.stops.iter().map(|stop| stop.photos.len()).sum();
        let (photos, stops) = (counted(count, "photo"), counted(own.stops.len(), "stop"));
        Some((
            own.name.clone(),
            format!("{photos}, {stops}. Map: {CREDIT}"),
        ))
    }

    pub(super) fn draw_story(&mut self, ui: &mut Widgets) -> Option<Act> {
        let s = self.scale;
        let [_, _, card] = self.parts();
        let picture = self.slides.first().map(|(place, _)| place.rect);
        let own = self.story.as_ref()?;
        let stop = own.stops.get(own.stop)?;
        let photo = own.current()?;
        let mut act = None;
        if let Some(rect) = picture {
            let around = rect.inset(-1.5 * s);
            let color = alpha(ui.theme.ink, 0.7);
            ui.shapes
                .bordered(around, 6.0 * s, [0.0; 4], 1.5 * s, color);
            if ui.target(PICTURE, rect).0 {
                act = Some(Act::Open(photo));
            }
        }
        ui.surface(card, 16.0);
        let (margin, gap, target) = (MARGIN * s, GAP * s, TARGET * s);
        let (x, inner) = (card.x + margin, card.w - 2.0 * margin);
        let guess = if stop.guessed { " (guessed)" } else { "" };
        let title = format!("{}{guess}", own.place);
        ui.label(&title, x, card.y + margin + 9.0 * s, inner, 16.0, 0.95);
        let taken = self.asked.as_ref().and_then(|scene| {
            let photos = &scene.snapshot.photos;
            photos.position(photo).map(|row| photos.taken[row])
        });
        let when = time_text(taken.unwrap_or(stop.times.0));
        let note = format!("{when}  ·  Stop {} of {}", own.stop + 1, own.stops.len());
        ui.label(&note, x, card.y + margin + 30.0 * s, inner, 13.0, 0.65);
        let y = card.y + card.h - margin - target;
        let icon = |i: usize| Rect::new(x + i as f32 * (target + gap), y, target, target);
        let play = if own.playing { Icon::Pause } else { Icon::Play };
        let name = if own.playing { "Pause" } else { "Play" };
        let back = ui
            .called("Photo before")
            .icon_button(BACK, icon(0), Icon::Left);
        let toggle = ui.called(name).icon_button(PLAY, icon(1), play);
        let next = ui
            .called("Next photo")
            .icon_button(NEXT, icon(2), Icon::Right);
        let left = icon(3).x;
        let rect = Rect::new(left, y, (x + inner - left).max(0.0), target);
        let label = format!("Show all {} here", stop.photos.len());
        if stop.photos.len() > 1 && ui.button(ALL_HERE, rect, None, &label, false) {
            act = Some(Act::Show(stop.photos.clone(), title));
        }
        if back || next {
            self.step(next);
        }
        if toggle {
            self.play();
        }
        act
    }
}
