//! The one place that shows what is being worked on, at the bottom left. It is there while there
//! is something to do, and unfolds upwards to one line for each job.
//!
//! As a photo comes to fill the window it steps back, and the mouse brings it back. Closer than
//! that it is gone, and stays gone.

use crate::appear::ease;
use crate::icons::{self, Icon};
use crate::shape::Effect;
use crate::theme::alpha;
use crate::widgets::{Id, Widgets, TARGET};
use crate::{Point, Rect};

/// Unfolds it, or folds it up.
pub const WORKERS: Id = crate::widgets::Id(1520);

/// Logical pixels.
pub const WIDTH: f32 = 340.0;
/// Of the sign that something goes on.
const SPOKES: usize = 10;
const ROW: f32 = 44.0;
const PADDING: f32 = 12.0;
/// Seconds in which it comes and goes, unfolds, and steps back.
const FADES: f64 = 0.35;
const UNFOLDS: f64 = 0.2;
const STEPS_BACK: f64 = 0.18;
/// Work that is over sooner than after so many seconds is not mentioned.
const BEGINS: f64 = 1.0;
/// A job without news for so many seconds is over. Most are done in many small parts, and it
/// would come and go with each of them.
const LINGERS: f64 = 3.0;
/// How much of it can be seen up close.
const FAINT: f32 = 0.15;
/// It steps back while the photo grows between these shares of the size at which it fills the
/// window, and is gone above the last.
const STEPS: [f32; 2] = [0.5, 0.95];
const BEYOND: f32 = 1.03;

struct Job {
    /// What it is, for as long as it runs.
    key: u64,
    title: String,
    /// How much is left, or which file it is at.
    note: String,
    /// From 0 to 1, if that is known, and how far its bar is drawn.
    done: Option<f32>,
    bar: f32,
    /// The user waits for it, so it moves.
    lively: bool,
    /// Seconds since it began, and until it counts as over.
    age: f64,
    left: f64,
    /// How old it was at the last news: how long it really ran, without what it lingers.
    ran: f64,
}

impl Job {
    fn is_worth_it(&self) -> bool {
        self.left > 0.0 && self.ran >= BEGINS
    }
}

#[derive(Default)]
pub struct Workers {
    jobs: Vec<Job>,
    unfolded: bool,
    /// All from 0 to 1: whether it is there, how far it is unfolded, and how much of it can be
    /// seen where the user is.
    shown: f32,
    lifted: f32,
    clear: f32,
    sight: f32,
    /// Where it was drawn.
    rect: Option<Rect>,
    /// Of the icon.
    angle: f32,
}

fn towards(value: &mut f32, goal: f32, seconds: f64, lasts: f64) {
    let step = (seconds / lasts) as f32;
    *value += (goal - *value).clamp(-step, step);
}

/// How much can be seen of it while the photo that is looked at has this share of the size at
/// which it fills the window. `None` closer than that, where not even the mouse brings it back.
pub fn sight(of_fit: f32) -> Option<f32> {
    let [from, to] = STEPS;
    let near = ((of_fit - from) / (to - from)).clamp(0.0, 1.0);
    (of_fit <= BEYOND).then_some(1.0 - (1.0 - FAINT) * near * near * (3.0 - 2.0 * near))
}

impl Workers {
    /// What a job does now. To be repeated for as long as it runs.
    pub fn tell(&mut self, key: u64, title: &str, note: &str, done: Option<f32>, lively: bool) {
        let known = self.jobs.iter().position(|job| job.key == key);
        let at = known.unwrap_or_else(|| {
            self.jobs.push(Job {
                key,
                title: String::new(),
                note: String::new(),
                done,
                bar: done.unwrap_or(0.0),
                lively,
                age: 0.0,
                left: 0.0,
                ran: 0.0,
            });
            // Always in the same order.
            self.jobs.sort_by_key(|job| job.key);
            let new = self.jobs.iter().position(|job| job.key == key);
            new.unwrap_or_default()
        });
        let job = &mut self.jobs[at];
        if job.title != title {
            job.title = title.to_owned();
        }
        if job.note != note {
            job.note = note.to_owned();
        }
        (job.done, job.lively, job.left) = (done, lively, LINGERS);
        job.ran = job.age;
    }

    fn is_working(&self) -> bool {
        self.jobs.iter().any(Job::is_worth_it)
    }

    /// `sight` is how much may be seen of it, as [`sight`] says.
    pub fn update(
        &mut self,
        seconds: f64,
        sight: Option<f32>,
        mouse: Option<Point>,
        turning: bool,
    ) {
        for job in &mut self.jobs {
            job.left -= seconds;
            job.age += seconds;
            let goal = job.done.unwrap_or(0.0);
            job.bar += (goal - job.bar) * (1.0 - (-seconds / 0.15).exp()) as f32;
            if (goal - job.bar).abs() < 0.002 {
                job.bar = goal;
            }
        }
        let working = self.is_working();
        // The last ones stay until nothing can be seen any more.
        if working || self.shown == 0.0 {
            self.jobs.retain(|job| job.left > 0.0);
        }
        self.unfolded &= working || self.shown > 0.0;
        towards(&mut self.shown, working as u32 as f32, seconds, FADES);
        towards(
            &mut self.lifted,
            self.unfolded as u32 as f32,
            seconds,
            UNFOLDS,
        );
        let over = self.rect.zip(mouse).is_some_and(|(r, at)| r.contains(at));
        self.sight = sight.map_or(0.0, |sight| if over { 1.0 } else { sight });
        towards(&mut self.clear, self.sight, seconds, STEPS_BACK);
        if turning && working {
            // One turn in a little more than a second.
            self.angle = (self.angle + seconds as f32 * 5.5) % std::f32::consts::TAU;
        }
    }

    /// The next frame is needed at once.
    pub fn is_moving(&self) -> bool {
        let there = self.shown > 0.0;
        self.shown != self.is_working() as u32 as f32
            || self.lifted != self.unfolded as u32 as f32
            || there && self.clear != self.sight
            || there
                && self
                    .jobs
                    .iter()
                    .any(|job| job.bar != job.done.unwrap_or(0.0))
    }

    /// Frames are needed for slow movement, or to see that a job has ended.
    pub fn is_waiting(&self, turning: bool) -> bool {
        // It is about to appear, or to go.
        let changes = |job: &Job| job.ran < BEGINS || job.left < LINGERS - 0.5;
        let there = |job: &Job| changes(job) || job.lively && turning;
        self.jobs.iter().any(|job| job.left > 0.0 && there(job))
    }

    /// Where it was drawn, for tests.
    pub fn rect(&self) -> Option<Rect> {
        self.rect
    }

    /// Titles, notes and how much is done, for tests.
    pub fn jobs(&self) -> Vec<(&str, &str, Option<f32>)> {
        let jobs = self.jobs.iter().filter(|job| job.is_worth_it());
        jobs.map(|job| (job.title.as_str(), job.note.as_str(), job.done))
            .collect()
    }

    /// How much of it can be seen, from 0 to 1.
    pub fn opacity(&self) -> f32 {
        ease(self.shown) * self.clear
    }

    /// Lines around a middle, the brightest of which goes around with the others fading behind it.
    fn draw_spokes(&self, ui: &mut Widgets, [x, y]: Point, r: f32) {
        let head = self.angle / std::f32::consts::TAU;
        for spoke in 0..SPOKES {
            let place = spoke as f32 / SPOKES as f32;
            // How long ago the brightest was here, as a part of a turn.
            let behind = (head - place).rem_euclid(1.0);
            let bright = 0.12 + 0.88 * (1.0 - behind).powi(2);
            let (sin, cos) = (place * std::f32::consts::TAU).sin_cos();
            let at = |r: f32| [x + r * sin, y - r * cos];
            let color = alpha(ui.theme.accent, bright);
            ui.shapes.line(at(0.5 * r), at(r), 0.19 * r, color);
        }
    }

    /// Draws it with its lower left corner at `corner`.
    pub fn draw(&mut self, ui: &mut Widgets, corner: Point, room: [f32; 2]) -> Option<Rect> {
        if self.shown == 0.0 {
            self.rect = None;
            return None;
        }
        let s = ui.scale;
        let (head, row, padding) = (TARGET * s, ROW * s, PADDING * s);
        let width = (WIDTH * s).min(room[0]);
        if width < 3.0 * head {
            self.rect = None;
            return None;
        }
        let most = ((room[1] - head) / row).floor().max(0.0) as usize;
        let jobs: Vec<&Job> = self.jobs.iter().filter(|job| job.ran >= BEGINS).collect();
        let count = jobs.len().min(most);
        let lifted = ease(self.lifted) * (count as f32 * row + padding);
        let rect = Rect::new(corner[0], corner[1] - head - lifted, width, head + lifted);
        self.rect = Some(rect);
        let opacity = self.opacity();
        if opacity == 0.0 {
            // The photo is there, and gets what is done to it.
            return None;
        }
        let inert = std::mem::replace(&mut ui.inert, opacity < 0.5 * FAINT);
        ui.shapes.effect(Effect {
            opacity,
            ..Effect::NONE
        });
        ui.surface(rect, 14.0);
        let header = Rect::new(rect.x, rect.y + lifted, width, head);
        let (clicked, reaction) = ui.target(WORKERS, header);
        let highlight = 0.09 * reaction.clamp(0.0, 2.0);
        ui.shapes
            .rounded(header, 14.0 * s, alpha(ui.theme.ink, highlight));
        let ink = ui.theme.ink;
        let middle = [header.x + 22.0 * s, header.center()[1]];
        self.draw_spokes(ui, middle, 9.0 * s);
        let left = header.x + 42.0 * s;
        let inside = width - (42.0 + 40.0) * s;
        let title = match &jobs[..] {
            [job] => job.title.clone(),
            jobs => format!("{} tasks are running", jobs.len()),
        };
        let known: Vec<f32> = jobs
            .iter()
            .filter(|job| job.done.is_some())
            .map(|job| job.bar)
            .collect();
        let title_y = header.y + if known.is_empty() { 24.0 } else { 19.0 } * s;
        ui.label(&title, left, title_y, inside, 14.0, 1.0);
        let bar = |ui: &mut Widgets, y: f32, [x, w]: [f32; 2], part: f32| {
            let all = Rect::new(x, y, w, 3.0 * s);
            ui.shapes.rounded(all, 1.5 * s, alpha(ink, 0.15));
            let filled = Rect {
                w: w * part.clamp(0.0, 1.0),
                ..all
            };
            ui.shapes.rounded(filled, 1.5 * s, ui.theme.accent);
        };
        if !known.is_empty() {
            let part = known.iter().sum::<f32>() / known.len() as f32;
            bar(ui, header.y + 33.0 * s, [left, inside], part);
        }
        let turn = std::f32::consts::PI * ease(self.lifted);
        let arrow = [header.x + width - 22.0 * s, header.center()[1]];
        icons::draw(ui.shapes, Icon::Up, arrow, 6.0 * s, turn, alpha(ink, 0.8));
        if lifted > 0.0 {
            let list = Rect::new(rect.x, rect.y, width, lifted);
            ui.shapes.clip(Some(list));
            let (x, w) = (rect.x + padding, width - 2.0 * padding);
            for (i, job) in jobs.iter().take(count).enumerate() {
                let y = rect.y + padding + i as f32 * row;
                ui.label(&job.title, x, y + 7.0 * s, w, 13.0, 1.0);
                let note = match job.note.is_empty() {
                    true => "Going on",
                    false => &job.note,
                };
                ui.label(note, x, y + 22.0 * s, w, 11.5, 0.7);
                if job.done.is_some() {
                    bar(ui, y + 32.0 * s, [x, w], job.bar);
                }
            }
            ui.shapes.clip(None);
        }
        ui.shapes.effect(Effect::NONE);
        ui.inert = inert;
        self.unfolded ^= clicked;
        Some(rect)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(workers: &mut Workers, seconds: f64, sight: f32, mouse: Option<Point>) {
        for _ in 0..(seconds * 50.0) as u32 {
            workers.update(0.02, Some(sight), mouse, true);
        }
    }

    #[test]
    fn a_job_that_is_soon_over_never_shows() {
        let mut workers = Workers::default();
        for _ in 0..10 {
            workers.tell(1, "Making a backup", "", None, true);
            workers.update(0.02, Some(1.0), None, true);
        }
        for _ in 0..300 {
            workers.update(0.02, Some(1.0), None, true);
            assert!(workers.opacity() == 0.0 && workers.jobs().is_empty());
        }
    }

    #[test]
    fn it_comes_with_work_and_goes_after_it() {
        let mut workers = Workers::default();
        run(&mut workers, 1.0, 1.0, None);
        assert!(workers.opacity() == 0.0 && !workers.is_moving() && !workers.is_waiting(true));
        for _ in 0..100 {
            workers.tell(1, "Looking for faces", "3 of 10 photos", Some(0.3), false);
            workers.update(0.02, Some(1.0), None, true);
        }
        assert_eq!(workers.opacity(), 1.0);
        assert!(
            !workers.is_moving() && !workers.is_waiting(true),
            "nothing moves"
        );
        run(&mut workers, 2.0, 1.0, None);
        assert!(workers.opacity() == 1.0 && workers.is_waiting(true));
        run(&mut workers, 2.0, 1.0, None);
        assert!(workers.opacity() == 0.0 && workers.jobs().is_empty());
        assert!(!workers.is_moving() && !workers.is_waiting(true));
    }

    #[test]
    fn many_small_parts_do_not_make_it_come_and_go() {
        let mut workers = Workers::default();
        // Something short is not mentioned.
        workers.tell(1, "Work", "", None, true);
        for _ in 0..40 {
            workers.update(0.02, Some(1.0), None, true);
            assert_eq!(workers.opacity(), 0.0);
        }
        run(&mut workers, 5.0, 1.0, None);
        // Ten thousand parts with breaks between them are one job that is there all the time.
        let (mut comes, mut before) = (0, 0.0);
        for part in 0..10_000 {
            if part % 100 < 20 {
                workers.tell(1, "Work", &format!("{part}"), None, true);
            }
            workers.update(0.02, Some(1.0), None, true);
            comes += (before == 0.0 && workers.opacity() > 0.0) as u32;
            before = workers.opacity();
            assert!(workers.jobs().len() <= 1);
            assert!(part < 150 || before == 1.0, "{part}: {before}");
        }
        assert_eq!(comes, 1);
    }

    #[test]
    fn it_steps_back_and_the_mouse_brings_it_back() {
        assert!(sight(0.2) == Some(1.0) && sight(1.2).is_none());
        assert!((sight(1.0).unwrap() - FAINT).abs() < 1e-6);
        assert!((FAINT..1.0).contains(&sight(0.7).unwrap()));
        let mut workers = Workers::default();
        let mut see = |sight: Option<f32>, mouse: Option<Point>| {
            for _ in 0..100 {
                workers.tell(1, "Work", "", None, true);
                workers.rect = Some(Rect::new(10.0, 500.0, 300.0, 48.0));
                workers.update(0.02, sight, mouse, true);
            }
            workers.opacity()
        };
        let over = Some([20.0, 510.0]);
        assert_eq!(see(Some(1.0), None), 1.0);
        assert!((see(Some(FAINT), None) - FAINT).abs() < 1e-6);
        assert_eq!(see(Some(FAINT), over), 1.0);
        assert!((see(Some(FAINT), Some([20.0, 100.0])) - FAINT).abs() < 1e-6);
        assert_eq!(see(None, None), 0.0);
        assert_eq!(see(None, over), 0.0);
    }

    #[test]
    fn jobs_are_told_apart() {
        let mut workers = Workers::default();
        for i in 0..100 {
            workers.tell(1, "One", "", Some(i as f32 / 100.0), true);
            workers.tell(2, "Two", "", None, false);
            workers.update(0.02, Some(1.0), None, true);
        }
        let names: Vec<_> = workers.jobs().iter().map(|job| job.0).collect();
        assert_eq!(names, ["One", "Two"]);
        for _ in 0..200 {
            workers.tell(2, "Two", "", None, false);
            workers.update(0.02, Some(1.0), None, true);
        }
        assert_eq!(workers.jobs(), [("Two", "", None)]);
    }
}
