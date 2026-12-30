//! Shows the photos of a window one after the other, by itself. Each window has its own: a
//! group in each of several windows gives a different show on each screen.
//!
//! The next photo comes only once it is loaded, so nobody sees one that becomes sharp.

use crate::appear::ease;
use crate::icons::Icon;
use crate::shape::Effect;
use crate::widgets::{Id, Widgets, TARGET};
use crate::Rect;
use memories_engine::{PhotoId, Scene};

pub const BACK: Id = crate::widgets::Id(4300);
pub const PAUSE: Id = crate::widgets::Id(4301);
pub const NEXT: Id = crate::widgets::Id(4302);
pub const SHUFFLE: Id = crate::widgets::Id(4303);
pub const SLOWER: Id = crate::widgets::Id(4304);
pub const FASTER: Id = crate::widgets::Id(4305);
pub const CLOSE: Id = crate::widgets::Id(4306);
pub const FULL: Id = crate::widgets::Id(4307);

/// Seconds for each photo that can be chosen.
pub const SECONDS: [u16; 10] = [2, 3, 5, 7, 10, 15, 20, 30, 60, 300];
/// Seconds for a change, but never more than half of what a photo has.
const CHANGE: f64 = 1.2;
/// Seconds to appear and to disappear.
const OPENING: f64 = 0.35;
/// A photo that is not loaded by then is left out.
const PATIENCE: f64 = 12.0;
/// Seconds until the controls are out of the way.
const IDLE: f64 = 2.5;

/// What is shown: the photos of the whole window, or some of them.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    All,
    /// A group by its lasting name. Photos that get into it later are shown too.
    Group(u64),
    /// Those that were chosen.
    Some(Vec<PhotoId>),
}

/// What the photos on the screen are drawn with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slide {
    pub photo: PhotoId,
    pub opacity: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wish {
    Close,
    Fullscreen,
    /// Of the settings: seconds for each photo, and random order.
    Pace(u16, bool),
}

/// What was pressed in the controls at the bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Step(bool),
    /// To begin or to pause.
    Play,
    Wish(Wish),
}

/// The controls at the bottom, of a slideshow and of a window that was opened for a photo.
pub struct Strip {
    pub opacity: f32,
    pub playing: bool,
    pub shuffled: bool,
    pub seconds: u16,
    /// There is no other photo to go to.
    pub alone: bool,
}

/// How much room they need above the lower edge of the window, in logical pixels.
pub const STRIP: f32 = TARGET + 12.0;

/// Seconds until these controls are out of the way, for a window with a photo.
pub fn strip_wanted(idle: f64) -> bool {
    idle < IDLE
}

pub fn draw_strip(ui: &mut Widgets, area: Rect, strip: Strip) -> Option<Press> {
    if strip.opacity == 0.0 {
        return None;
    }
    let mut press = None;
    let s = ui.scale;
    let (gap, target) = (6.0 * s, TARGET * s);
    // Without the times, if there is no room.
    let clock = 64.0 * s;
    let all = 8.0 * target + 10.0 * gap + clock;
    let few = 6.0 * target + 7.0 * gap;
    let roomy = area.w >= all;
    let width = match (strip.alone, roomy) {
        (true, _) => 2.0 * target + 3.0 * gap,
        (_, true) => all,
        _ => few,
    };
    let rect = Rect::new(
        area.x + (area.w - width) / 2.0,
        area.y + area.h - target - 2.0 * gap,
        width,
        target + 2.0 * gap,
    );
    ui.shapes.effect(Effect {
        origin: rect.center(),
        scale: 1.0,
        opacity: strip.opacity,
        turn: 0.0,
    });
    ui.surface(rect, 16.0);
    let mut x = rect.x + gap;
    let mut place = |wide: f32| {
        let rect = Rect::new(x, rect.y + gap, wide, target);
        x += wide + gap;
        rect
    };
    if !strip.alone {
        let back = ui.called("Previous photo");
        if back.plain_button(BACK, place(target), Icon::Left) {
            press = Some(Press::Step(false));
        }
        let (icon, name) = match strip.playing {
            true => (Icon::Pause, "Pause"),
            false => (Icon::Play, "Slideshow from here"),
        };
        if ui.called(name).plain_button(PAUSE, place(target), icon) {
            press = Some(Press::Play);
        }
        let next = ui.called("Next photo");
        if next.plain_button(NEXT, place(target), Icon::Right) {
            press = Some(Press::Step(true));
        }
        let shuffled = strip.shuffled;
        let pace = |seconds, shuffled| Some(Press::Wish(Wish::Pace(seconds, shuffled)));
        if ui.switch_button(SHUFFLE, place(target), Icon::Shuffle, shuffled) {
            press = pace(strip.seconds, !shuffled);
        }
        if roomy {
            let now = SECONDS.iter().position(|n| *n >= strip.seconds);
            let now = now.unwrap_or(SECONDS.len() - 1);
            let faster = ui.called("Faster");
            if faster.plain_button(FASTER, place(target), Icon::Minus) && now > 0 {
                press = pace(SECONDS[now - 1], shuffled);
            }
            let middle = place(clock);
            let text = match strip.seconds {
                60.. => format!("{} min", strip.seconds / 60),
                seconds => format!("{seconds} s"),
            };
            let wide = ui.text.width(&text, 14.0 * s);
            let [cx, cy] = middle.center();
            ui.label(&text, cx - wide / 2.0, cy, clock, 14.0, 0.9);
            let slower = ui.called("Slower");
            let more = now + 1 < SECONDS.len();
            if slower.plain_button(SLOWER, place(target), Icon::Plus) && more {
                press = pace(SECONDS[now + 1], shuffled);
            }
        }
    }
    let full = ui.called("Full screen");
    if full.plain_button(FULL, place(target), Icon::ShowAll) {
        press = Some(Press::Wish(Wish::Fullscreen));
    }
    let close = ui.called("Close");
    if close.plain_button(CLOSE, place(target), Icon::Close) {
        press = Some(Press::Wish(Wish::Close));
    }
    ui.shapes.effect(Effect::NONE);
    press
}

pub struct Show {
    pub source: Source,
    /// In the order of the show.
    list: Vec<PhotoId>,
    at: usize,
    /// The one before, and how far the change is, from 0 to 1.
    before: Option<(PhotoId, f64)>,
    /// Seconds that the photo has been there completely, and that the next one is late.
    seen: f64,
    late: f64,
    pub seconds: u16,
    pub shuffled: bool,
    pub paused: bool,
    /// Whether this one began a video.
    pub started: bool,
    idle: f64,
    controls: f32,
    shown: f32,
    open: bool,
    random: u64,
}

/// The photos of this scene by date, with or without those that were rejected.
pub fn photos_of(scene: &Scene, source: &Source, all: bool) -> Vec<PhotoId> {
    let mut rows: Vec<(i64, PhotoId)> = Vec::new();
    let photos = &scene.snapshot.photos;
    let mut add = |index: usize| {
        let photo = scene.photo_id(index);
        let rejected = scene.marks.get(&photo).and_then(|mark| mark.picked) == Some(false);
        let row = scene.layout.photos[index].row as usize;
        if (all || !rejected) && photos.width[row] > 0 && photos.height[row] > 0 {
            rows.push((photos.taken[row], photo));
        }
    };
    match source {
        Source::All => (0..scene.layout.photos.len()).for_each(&mut add),
        Source::Group(name) => {
            let group = scene.layout.groups.iter().find(|group| group.name == *name);
            let range = group.map_or(0..0, |group| group.photos.clone());
            range.for_each(|index| add(index as usize));
        }
        Source::Some(chosen) => {
            let all = 0..scene.layout.photos.len();
            all.filter(|index| chosen.contains(&scene.photo_id(*index)))
                .for_each(&mut add);
        }
    }
    rows.sort_unstable();
    // One can be in several groups.
    rows.dedup();
    rows.into_iter().map(|(_, photo)| photo).collect()
}

impl Show {
    pub fn new(source: Source, seconds: u16, shuffled: bool, random: u64) -> Self {
        Self {
            source,
            list: Vec::new(),
            at: 0,
            before: None,
            seen: 0.0,
            late: 0.0,
            seconds,
            shuffled,
            paused: false,
            started: false,
            idle: 0.0,
            controls: 1.0,
            shown: 0.0,
            open: true,
            random: random | 1,
        }
    }

    fn next_random(&mut self, below: usize) -> usize {
        // Xorshift. Nothing depends on how good it is.
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        (self.random % below.max(1) as u64) as usize
    }

    fn photos(&self, scene: &Scene) -> Vec<PhotoId> {
        photos_of(scene, &self.source, false)
    }

    /// Takes over what has changed. The photo that is shown stays, if it is still there.
    pub fn follow(&mut self, scene: &Scene) {
        let now = self.photos(scene);
        let current = self.current();
        if self.shuffled {
            let there: std::collections::HashSet<PhotoId> = now.iter().copied().collect();
            let known: std::collections::HashSet<PhotoId> = self.list.iter().copied().collect();
            let done = self.list[..self.at.min(self.list.len())].iter();
            let gone = done.filter(|photo| !there.contains(photo)).count();
            self.list.retain(|photo| there.contains(photo));
            self.at = self.at.saturating_sub(gone);
            for photo in now.into_iter().filter(|photo| !known.contains(photo)) {
                // Somewhere among those that are still to come.
                let from = (self.at + 1).min(self.list.len());
                let place = from + self.next_random(self.list.len() + 1 - from);
                self.list.insert(place, photo);
            }
        } else {
            self.list = now;
            let place = current.and_then(|photo| self.list.iter().position(|p| *p == photo));
            self.at = place.unwrap_or(self.at);
        }
        self.at = self.at.min(self.list.len().saturating_sub(1));
    }

    /// Begins with this photo.
    pub fn begin(&mut self, scene: &Scene, first: Option<PhotoId>) {
        self.list = self.photos(scene);
        if self.shuffled {
            self.shuffle();
        }
        if let Some(place) = first.and_then(|photo| self.list.iter().position(|p| *p == photo)) {
            match self.shuffled {
                true => self.list.swap(0, place),
                false => self.at = place,
            }
        }
    }

    fn shuffle(&mut self) {
        for i in (1..self.list.len()).rev() {
            let other = self.next_random(i + 1);
            self.list.swap(i, other);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn current(&self) -> Option<PhotoId> {
        self.list.get(self.at).copied()
    }

    /// The one that comes next, to load it.
    pub fn coming(&self) -> Option<PhotoId> {
        let next = (self.at + 1) % self.list.len().max(1);
        self.list.get(next).copied().filter(|_| self.list.len() > 1)
    }

    pub fn slides(&self) -> Vec<Slide> {
        let mut out = Vec::new();
        let Some(photo) = self.current() else {
            return out;
        };
        match self.before {
            Some((before, t)) => {
                // The old one goes to black before the new one comes from there: they rarely
                // have the same shape, and one would be seen beside the other.
                let old = (1.0 - 2.0 * t as f32).clamp(0.0, 1.0);
                let new = (2.0 * t as f32 - 1.0).clamp(0.0, 1.0);
                out.push(Slide {
                    photo: before,
                    opacity: ease(old),
                });
                out.push(Slide {
                    photo,
                    opacity: ease(new),
                });
            }
            None => out.push(Slide {
                photo,
                opacity: 1.0,
            }),
        }
        out
    }

    /// The video has come to its end, so the next one may come.
    pub fn film_ended(&mut self) {
        self.seen = self.seen.max(self.seconds as f64);
    }

    /// Nothing but photos is wanted on the screen now.
    pub fn is_quiet(&self) -> bool {
        self.covers() && self.controls == 0.0
    }

    pub fn step(&mut self, forward: bool) {
        let count = self.list.len();
        if count < 2 {
            return;
        }
        let before = self.current();
        self.at = match forward {
            true => self.at + 1,
            false => self.at + count - 1,
        } % count;
        if self.at == 0 && forward && self.shuffled {
            // Another order for each round, but not the same photo twice.
            self.shuffle();
            if self.current() == before {
                self.list.swap(0, count - 1);
            }
        }
        self.before = before.map(|photo| (photo, 0.0));
        (self.seen, self.late, self.started) = (0.0, 0.0, false);
    }

    /// The user has moved the mouse or touched something.
    pub fn stir(&mut self) {
        self.idle = 0.0;
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn is_gone(&self) -> bool {
        !self.open && self.shown == 0.0
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    pub fn shown(&self) -> f32 {
        ease(self.shown)
    }

    pub fn covers(&self) -> bool {
        self.shown == 1.0
    }

    /// `here` and `ready` say whether the current and the next photo are loaded, and `film`
    /// whether a video plays that has not ended.
    pub fn update(&mut self, seconds: f64, here: bool, ready: bool, film: bool) {
        let goal = self.open as u32 as f32;
        let step = (seconds / OPENING) as f32;
        self.shown += (goal - self.shown).clamp(-step, step);
        self.idle += seconds;
        let goal = (self.idle < IDLE || self.paused) as u32 as f32;
        self.controls += (goal - self.controls).clamp(-step, step);
        if let Some((_, t)) = &mut self.before {
            let whole = CHANGE.min(self.seconds as f64 / 2.0);
            // A new photo that is not there yet does not begin to appear.
            if here || self.late > PATIENCE {
                *t += seconds / whole;
            } else {
                self.late += seconds;
            }
            if *t >= 1.0 {
                self.before = None;
                self.late = 0.0;
            }
            return;
        }
        if self.paused || !self.open || film {
            return;
        }
        self.seen += seconds;
        if self.seen < self.seconds as f64 {
            return;
        }
        self.late += seconds;
        if ready || self.late > PATIENCE {
            self.step(true);
        }
    }

    /// Whether something moves now. Otherwise the picture stands still until the next change.
    pub fn is_busy(&self) -> bool {
        let settled = self.shown == self.open as u32 as f32;
        let controls =
            self.controls == 0.0 && self.idle >= IDLE || self.paused && self.controls == 1.0;
        self.before.is_some() || !settled || !controls || self.late > 0.0
    }

    /// The controls at the bottom, which are only there while they are wanted.
    pub fn draw(&mut self, ui: &mut Widgets, area: Rect) -> Option<Wish> {
        ui.inert |= !self.open;
        let pressed = draw_strip(
            ui,
            area,
            Strip {
                opacity: self.controls * self.shown(),
                playing: !self.paused,
                shuffled: self.shuffled,
                seconds: self.seconds,
                alone: false,
            },
        );
        if ui.interaction.pressed.is_some() || ui.interaction.focus.is_some() {
            self.idle = 0.0;
        }
        match pressed? {
            Press::Step(forward) => self.step(forward),
            Press::Play => self.paused = !self.paused,
            Press::Wish(wish) => return Some(wish),
        }
        None
    }

    /// Another pace or order, from now on.
    pub fn set_pace(&mut self, scene: &Scene, seconds: u16, shuffled: bool) {
        self.seconds = seconds;
        if shuffled != self.shuffled {
            self.shuffled = shuffled;
            let current = self.current();
            self.at = 0;
            self.begin(scene, current);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn show(count: u64, shuffled: bool) -> Show {
        let mut show = Show::new(Source::All, 5, shuffled, 7);
        show.list = (1..=count).map(PhotoId).collect();
        if shuffled {
            show.shuffle();
        }
        show
    }

    /// Seconds until another photo is there.
    fn until_next(show: &mut Show, ready: bool) -> f64 {
        let before = show.current();
        let mut time = 0.0;
        while show.current() == before {
            show.update(0.05, true, ready, false);
            time += 0.05;
            assert!(time < 100.0);
        }
        time
    }

    #[test]
    fn photos_follow_each_other_in_time() {
        let mut own = show(3, false);
        assert!((until_next(&mut own, true) - 5.0).abs() < 0.11);
        assert_eq!(own.slides().len(), 2, "both during the change");
        let mut both = Vec::new();
        while own.before.is_some() {
            assert!(both.len() < 1000);
            both.push(own.slides().iter().map(|slide| slide.opacity).collect());
            own.update(0.05, true, true, false);
        }
        let seen = |i: usize| both.iter().any(|two: &Vec<f32>| two[i] > 0.5);
        assert!(seen(0) && seen(1));
        assert!(
            both.iter().all(|two| two[0] == 0.0 || two[1] == 0.0),
            "never together"
        );
        // The change is over, so it is the time of the photo alone.
        assert!((until_next(&mut own, true) - 5.0).abs() < 0.11);
        until_next(&mut own, true);
        assert_eq!(own.current(), Some(PhotoId(1)), "from the start again");
        // One that is not loaded is waited for, but not forever.
        let late = until_next(&mut own, false);
        assert!((17.0..20.0).contains(&late), "{late}");
        own.paused = true;
        for _ in 0..1000 {
            own.update(0.05, true, true, false);
        }
        assert_eq!(own.current(), Some(PhotoId(2)));
        assert!(!own.is_busy());
        own.step(false);
        assert_eq!(own.current(), Some(PhotoId(1)));
    }

    #[test]
    fn a_video_plays_to_its_end() {
        let mut own = show(2, false);
        for _ in 0..400 {
            own.update(0.05, true, true, true);
        }
        assert_eq!(own.current(), Some(PhotoId(1)));
        until_next(&mut own, true);
    }

    #[test]
    fn in_random_order_each_photo_comes_once_in_a_round() {
        let mut own = show(20, true);
        let mut last = None;
        for _ in 0..5 {
            let mut round = Vec::new();
            for _ in 0..20 {
                assert_ne!(own.current(), last, "never twice after each other");
                last = own.current();
                round.extend(last);
                own.step(true);
            }
            assert!(!round.is_sorted());
            round.sort();
            round.dedup();
            assert_eq!(round.len(), 20);
        }
        let mut alone = show(1, true);
        alone.step(true);
        assert_eq!((alone.current(), alone.coming()), (Some(PhotoId(1)), None));
        let mut none = show(0, false);
        none.step(true);
        none.update(9.0, false, false, false);
        assert!(none.slides().is_empty());
    }
}
