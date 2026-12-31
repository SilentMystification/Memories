//! A bar at the bottom with the number of photos of each month, to go to any time, and the
//! buttons for the views of the calendar.

use crate::appear::ease;
use crate::counted::counted;
use crate::icons::Icon;
use crate::theme::alpha;
use crate::widgets::{Id, Widgets, TARGET};
use crate::{Point, Rect};
use memories_engine::{month_start, Criterion, Period, Scene, Timeline};

pub const BAR: Id = crate::widgets::Id(1600);
const EARLIER: Id = crate::widgets::Id(1601);
const LATER: Id = crate::widgets::Id(1602);
const ONLY: Id = crate::widgets::Id(1603);
const CLEAR: Id = crate::widgets::Id(1604);

/// One for each view of the calendar.
pub(crate) const PERIODS: [(Id, Period, &str); 4] = [
    (crate::widgets::Id(1605), Period::Year, "Year"),
    (crate::widgets::Id(1606), Period::Month, "Month"),
    (crate::widgets::Id(1607), Period::Week, "Week"),
    (crate::widgets::Id(1608), Period::Day, "Day"),
];

/// Logical pixels. The columns are above the years, and what is marked above both.
const COLUMNS: f32 = 38.0;
const YEARS: f32 = 18.0;
const ROW: f32 = 52.0;
/// The buttons above them, and how wide each is at most.
const VIEWS: f32 = TARGET + 10.0;
/// Its height while nothing is marked.
pub const HEIGHT: f32 = VIEWS + COLUMNS + YEARS + 2.0 * MARGIN;
const WIDEST: f32 = 96.0;
const MARGIN: f32 = 8.0;
const PADDING: f32 = 12.0;
/// Least width of a column. Several months share one if there are too many of them.
const THINNEST: f32 = 3.0;
/// How far from the end of what is marked a finger still takes hold of it.
const GRIP: f32 = 24.0;
/// From this size of the window on, the bar is there unless the user hides it.
const USUAL: [f32; 2] = [700.0, 480.0];
/// Seconds to appear, and for the other photos to fade.
const APPEARING: f64 = 0.25;
/// How far photos that are not marked fade.
const FADED: f32 = 0.86;
/// Photos looked at to find out where the marked ones are. More would not change much.
const SAMPLE: usize = 4000;

/// What the user did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    /// Other months are marked. Show where their photos are.
    Marked,
    /// Show only the marked ones.
    Only,
    /// Show the calendar like this, or no longer if that is so already.
    Show(Period),
}

/// What a finger that slides over the bar moves.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grabbed {
    /// The mark as a whole, which is one month then.
    All,
    /// One end. The other one stays here.
    End(i64),
}

#[derive(Default)]
pub(crate) struct Bar {
    /// Whether it should be seen.
    pub open: bool,
    shown: f32,
    /// First and last month, as in [`memories_engine::Timeline::first`].
    marked: Option<[i64; 2]>,
    /// The last ones that were marked, while the others come back.
    before: [i64; 2],
    strength: f32,
    grabbed: Option<Grabbed>,
}

/// Whether a window of this logical size shows the bar by itself.
pub(crate) fn fits([w, h]: [f32; 2]) -> bool {
    w >= USUAL[0] && h >= USUAL[1]
}

impl Bar {
    /// Returns whether something still moves.
    pub fn update(&mut self, seconds: f64) -> bool {
        let step = (seconds / APPEARING) as f32;
        let goals = [self.open, self.marked.is_some()].map(|on| on as u32 as f32);
        for (now, goal) in [&mut self.shown, &mut self.strength].into_iter().zip(goals) {
            *now += (goal - *now).clamp(-step, step);
        }
        [self.shown, self.strength] != goals
    }

    pub fn is_marked(&self) -> bool {
        self.marked.is_some()
    }

    pub fn clear(&mut self) {
        (self.marked, self.grabbed) = (None, None);
    }

    /// The seconds from the first marked month to the end of the last one.
    pub fn span(&self) -> Option<[i64; 2]> {
        self.marked
            .map(|[from, to]| [month_start(from), month_start(to + 1)])
    }

    /// For the search, such as `2019-05..2019-08`.
    pub fn word(&self) -> Option<String> {
        let [from, to] = self.marked?;
        let name = |month| Criterion::Month.date_label(month);
        Some(if from == to {
            name(from)?
        } else {
            format!("{}..{}", name(from)?, name(to)?)
        })
    }

    /// Height that it takes at the bottom now, in pixels.
    pub fn height(&self, scale: f32) -> f32 {
        let row = ROW * ease(self.strength);
        ((HEIGHT + row) * ease(self.shown) * scale).round()
    }

    /// First and last of the marked months as the photos have them, and how far all others
    /// have faded.
    pub fn globals(&self, timeline: &Timeline) -> [f32; 4] {
        let [from, to] = self.before.map(|month| timeline.number_of(month) as f32);
        [from, to, FADED * ease(self.strength), 0.0]
    }

    /// Marks one more month at the end, or one less.
    pub fn widen(&mut self, by: i64, timeline: &Timeline) -> bool {
        let last = timeline.first + timeline.counts.len() as i64 - 1;
        let Some([from, to]) = self.marked else {
            return false;
        };
        self.mark([from, (to + by).min(last).max(from)])
    }

    fn mark(&mut self, new: [i64; 2]) -> bool {
        let changed = self.marked != Some(new);
        (self.marked, self.before) = (Some(new), new);
        changed
    }

    /// Another month with photos, or the same number of months one further.
    fn step(&mut self, by: i64, timeline: &Timeline) -> bool {
        let count = timeline.counts.len() as i64;
        let has = |month: &i64| timeline.counts[*month as usize] > 0;
        // All photos can be gone while the bar is still there.
        if count == 0 {
            return false;
        }
        let Some([from, to]) = self.marked else {
            // The latest one is where people begin.
            return self.mark([timeline.first + count - 1; 2]);
        };
        let new = if from == to {
            let now = (from - timeline.first).clamp(0, count - 1);
            let next = if by < 0 {
                (0..now).rev().find(has)
            } else {
                (now + 1..count).find(has)
            };
            [timeline.first + next.unwrap_or(now); 2]
        } else {
            let end = timeline.first + count - 1;
            let by = by.signum();
            if from + by < timeline.first || to + by > end {
                [from, to]
            } else {
                [from + by, to + by]
            }
        };
        self.mark(new)
    }

    /// `area` is the strip at the bottom of the window that [`Bar::height`] asks for.
    pub fn draw(
        &mut self,
        ui: &mut Widgets,
        area: Rect,
        scene: &Scene,
        shown: Option<Period>,
    ) -> Option<Act> {
        let timeline = &scene.timeline;
        let count = timeline.counts.len();
        if self.shown == 0.0 || count == 0 || area.w <= 2.0 * PADDING * ui.scale {
            return None;
        }
        // The library may have changed since.
        let end = timeline.first + count as i64 - 1;
        if let Some([from, to]) = self.marked {
            if from > end || to < timeline.first {
                self.clear();
            } else {
                self.mark([from.max(timeline.first), to.min(end)]);
            }
        }
        let s = ui.scale;
        ui.inert = !self.open;
        let margin = MARGIN * s;
        let row = ROW * s * ease(self.strength);
        let back = Rect::new(
            area.x,
            area.y + margin / 2.0,
            area.w,
            (VIEWS + COLUMNS + YEARS) * s + margin + row,
        );
        ui.surface(back, 14.0);
        let mut act = None;
        // Its place is there before it is, or its parts would stick out of it.
        if self.strength > 0.0 {
            let inert = std::mem::replace(&mut ui.inert, !self.open || self.strength < 1.0);
            let line = Rect::new(back.x, back.y + 2.0 * s, back.w, TARGET * s);
            act = self.draw_marked(ui, line, scene);
            ui.inert = inert;
        }
        let line = Rect::new(back.x, back.y + row + 6.0 * s, back.w, TARGET * s);
        act = draw_periods(ui, line, shown).or(act);
        let bar = Rect::new(
            back.x + PADDING * s,
            back.y + row + VIEWS * s + margin / 2.0,
            back.w - 2.0 * PADDING * s,
            (COLUMNS + YEARS) * s,
        );
        let changed = self.answer(ui, bar, timeline);
        self.draw_columns(ui, bar, timeline);
        ui.inert = false;
        match changed {
            Some(changed) => Some(changed),
            None => act,
        }
    }

    /// The name of what is marked, and what can be done with it.
    fn draw_marked(&mut self, ui: &mut Widgets, line: Rect, scene: &Scene) -> Option<Act> {
        let (s, target) = (ui.scale, TARGET * ui.scale);
        let timeline = &scene.timeline;
        let [from, to] = self.before;
        let mut act = None;
        ui.shapes.effect(crate::shape::Effect {
            opacity: ease(self.strength),
            ..crate::shape::Effect::NONE
        });
        let button = |x: f32| Rect::new(x, line.y, target, target);
        let right = line.x + line.w - 4.0 * s;
        if ui
            .called("Earlier")
            .plain_button(EARLIER, button(line.x + 4.0 * s), Icon::Left)
            && self.step(-1, timeline)
        {
            act = Some(Act::Marked);
        }
        let later = line.x + 4.0 * s + target;
        if ui
            .called("Later")
            .plain_button(LATER, button(later), Icon::Right)
            && self.step(1, timeline)
        {
            act = Some(Act::Marked);
        }
        if ui
            .called("Mark no time")
            .plain_button(CLEAR, button(right - target), Icon::Close)
        {
            self.clear();
        }
        let left = later + target + 6.0 * s;
        let room = right - target - left;
        let (label, wide) = if room > 330.0 * s {
            ("Show only these", 150.0 * s)
        } else {
            ("Only these", 100.0 * s)
        };
        if ui.button(
            ONLY,
            Rect::new(right - target - 6.0 * s - wide, line.y, wide, target),
            None,
            label,
            true,
        ) {
            act = Some(Act::Only);
        }
        let place = |month: i64| (month - timeline.first).max(0) as usize;
        let photos = timeline.sum(place(from)..=place(to));
        let here = scene.taken_in([month_start(from), month_start(to + 1)]);
        let note = match photos {
            _ if here.is_empty() && photos > 0 => format!("{photos} photos, none shown now"),
            _ => counted(photos, "photo"),
        };
        let name = if from == to {
            month_name(from)
        } else {
            format!("{} \u{2013} {}", month_name(from), month_name(to))
        };
        let middle = line.center()[1];
        ui.two_lines(
            left,
            middle,
            (room - wide - 12.0 * s).max(1.0),
            &name,
            &note,
        );
        ui.shapes.effect(crate::shape::Effect::NONE);
        act
    }

    /// What the pointer and the keys do to the columns.
    fn answer(&mut self, ui: &mut Widgets, bar: Rect, timeline: &Timeline) -> Option<Act> {
        let held = ui.track(BAR, bar);
        let count = timeline.counts.len();
        let month = |at: Point| {
            let share = ((at[0] - bar.x) / bar.w).clamp(0.0, 1.0);
            timeline.first + ((share * count as f32) as i64).min(count as i64 - 1)
        };
        // A finger is wider than a month.
        let nearest = |month: i64| {
            let from = month - timeline.first;
            let has = |place: &i64| timeline.counts.get(*place as usize).is_some_and(|n| *n > 0);
            let away = (0..count as i64).flat_map(|away| [from + away, from - away]);
            timeline.first + away.filter(|place| *place >= 0).find(has).unwrap_or(from)
        };
        if held.nudge != 0 {
            return self
                .step(held.nudge.into(), timeline)
                .then_some(Act::Marked);
        }
        let Some(at) = held.at else {
            self.grabbed = None;
            // The Enter key.
            return (held.clicked && self.is_marked()).then_some(Act::Only);
        };
        if held.dragged && self.grabbed.is_none() {
            let wide = bar.w / count as f32;
            let edge = |place: i64| bar.x + (place - timeline.first) as f32 * wide;
            let near = |x: f32| (held.began[0] - x).abs() <= GRIP * ui.scale;
            let ends = self.marked.map(|[from, to]| (from, to));
            self.grabbed = Some(match ends {
                Some((from, to)) => {
                    let (first, last) = (near(edge(from)), near(edge(to + 1)));
                    let left = at[0] < held.began[0];
                    match (first, last) {
                        (true, true) if left => Grabbed::End(to),
                        (true, true) => Grabbed::End(from),
                        (true, false) => Grabbed::End(to),
                        (false, true) => Grabbed::End(from),
                        _ => Grabbed::All,
                    }
                }
                None => Grabbed::All,
            });
        }
        let at = month(at);
        let changed = match self.grabbed {
            Some(Grabbed::End(other)) => self.mark([at.min(other), at.max(other)]),
            _ => self.mark([nearest(at); 2]),
        };
        if held.clicked {
            self.grabbed = None;
        }
        // A tap on the same month goes back there.
        (changed || held.clicked).then_some(Act::Marked)
    }

    fn draw_columns(&self, ui: &mut Widgets, bar: Rect, timeline: &Timeline) {
        let s = ui.scale;
        let count = timeline.counts.len();
        let wide = bar.w / count as f32;
        let ink = ui.theme.ink;
        let accent = ui.theme.accent;
        let foot = bar.y + COLUMNS * s;
        let together = [1, 2, 3, 4, 6, 12]
            .into_iter()
            .find(|months| *months as f32 * wide >= THINNEST * s)
            .unwrap_or((THINNEST * s / wide).ceil() as usize);
        // Columns begin with a year.
        let shift = timeline.first.rem_euclid(together as i64) as usize;
        let columns: Vec<([usize; 2], u64)> = (0..(count + shift).div_ceil(together))
            .map(|i| {
                let from = (i * together).saturating_sub(shift);
                let to = ((i + 1) * together - shift).min(count);
                ([from, to], timeline.sum(from..=to - 1))
            })
            .collect();
        let most = columns.iter().map(|(_, n)| *n).max().unwrap_or(0).max(1);
        let x = |place: usize| bar.x + place as f32 * wide;
        let marked = self.marked.map(|m| m.map(|month| month - timeline.first));
        if let Some([from, to]) = marked {
            let (left, right) = (x(from as usize), x(to as usize + 1));
            let band = Rect::new(left, bar.y, (right - left).max(2.0 * s), COLUMNS * s);
            ui.shapes.rounded(band, 3.0 * s, alpha(accent, 0.22));
        }
        for ([from, to], photos) in columns.into_iter().filter(|(_, n)| *n > 0) {
            // The root, so that a wedding does not flatten all the years around it.
            let height = (photos as f32 / most as f32).sqrt() * (COLUMNS - 4.0) * s;
            let height = height.max(2.0 * s);
            let on = marked.is_some_and(|[a, b]| from as i64 <= b && to as i64 > a);
            let color = match (on, marked) {
                (true, _) => accent,
                (false, Some(_)) => alpha(ink, 0.3),
                (false, None) => alpha(ink, 0.6),
            };
            let gap = if (to - from) as f32 * wide >= 4.0 * s {
                s
            } else {
                0.0
            };
            let column = Rect::new(x(from), foot - height, x(to) - x(from) - gap, height);
            ui.shapes.rounded(column, 1.5 * s, color);
        }
        ui.shapes.rounded(
            Rect::new(bar.x, foot, bar.w, s.max(1.0)),
            0.0,
            alpha(ink, 0.25),
        );
        // Both ends can be moved.
        for place in marked.iter().flat_map(|[a, b]| [*a, *b + 1]) {
            let at = x(place as usize);
            let line = Rect::new(
                at - 1.5 * s,
                bar.y - 2.0 * s,
                3.0 * s,
                COLUMNS * s + 4.0 * s,
            );
            ui.shapes.rounded(line, 1.5 * s, accent);
            let knob = [at, bar.y + COLUMNS * s / 2.0];
            ui.shapes
                .circle(knob, 5.0 * s, accent, 1.5 * s, ui.theme.surface);
        }
        // Not more years than fit.
        let room = 46.0 * s;
        let step = [1, 2, 5, 10, 20, 50, 100]
            .into_iter()
            .find(|years| *years as f32 * 12.0 * wide >= room)
            .unwrap_or(100);
        let middle = foot + YEARS * s / 2.0 + s;
        let last = timeline.first + count as i64 - 1;
        let mut end = f32::MIN;
        // The first year is only partly there, but the first thing people look for.
        for year in timeline.first.div_euclid(12)..=last.div_euclid(12) {
            let start = (year * 12 - timeline.first).max(0) as usize;
            let first = year * 12 <= timeline.first;
            if !first && year % step != 0 {
                continue;
            }
            let text = year.to_string();
            let width = ui.text.width(&text, 12.0 * s);
            let next = (year.div_euclid(step) + 1) * step * 12 - timeline.first;
            let squeezed = first && next < count as i64 && next as f32 * wide < width + 8.0 * s;
            let left = x(start).min(bar.x + bar.w - width);
            if squeezed || left < end {
                continue;
            }
            if !first {
                let tick = Rect::new(x(start), foot, s.max(1.0), 5.0 * s);
                ui.shapes.rounded(tick, 0.0, alpha(ink, 0.5));
            }
            ui.label(&text, left, middle, width + 1.0, 12.0, 0.75);
            end = left + width + 6.0 * s;
        }
    }
}

/// The views of the calendar, beside each other. The one that is shown stands out.
fn draw_periods(ui: &mut Widgets, line: Rect, shown: Option<Period>) -> Option<Act> {
    let (s, count) = (ui.scale, PERIODS.len() as f32);
    let (side, gap) = (6.0 * s, 6.0 * s);
    let wide = ((line.w - 2.0 * side + gap) / count - gap).min(WIDEST * s);
    let mut act = None;
    for (i, (id, period, name)) in PERIODS.into_iter().enumerate() {
        let x = line.x + side + i as f32 * (wide + gap);
        let rect = Rect::new(x, line.y, wide, line.h);
        if ui.button(id, rect, None, name, shown == Some(period)) {
            act = Some(Act::Show(period));
        }
    }
    act
}

/// Such as "May". Counted from any January.
pub(crate) fn short_month(month: i64) -> &'static str {
    const NAMES: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    NAMES[month.rem_euclid(12) as usize]
}

/// Such as "May 2019".
pub(crate) fn month_name(month: i64) -> String {
    format!("{} {}", short_month(month), month.div_euclid(12))
}

/// Whether a word of the search is a date or a span of them.
pub(crate) fn is_dates(word: &str) -> bool {
    word.len() >= 4
        && word.starts_with(|c: char| c.is_ascii_digit() || c == '.')
        && word.contains(|c: char| c.is_ascii_digit())
        && word
            .chars()
            .all(|c| c.is_ascii_digit() || c == '-' || c == '.')
        && word.split("..").all(|date| {
            let long = |(i, part): (usize, &str)| part.len() == if i == 0 { 4 } else { 2 };
            date.is_empty() || date.split('-').enumerate().all(long)
        })
}

/// What to fly to for some photos.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Goal {
    Group(u32),
    /// Center and size of an area, in canvas units.
    Area([f64; 2], [f64; 2]),
}

/// Where some photos are: a group, if they are all of it, or else the area around them.
pub(crate) fn goal(
    scene: &Scene,
    places: &[u32],
    position: impl Fn(usize) -> [f64; 2],
) -> Option<Goal> {
    let (first, last) = (*places.iter().min()?, *places.iter().max()?);
    let layout = &scene.layout;
    let mut group = 0;
    loop {
        let inside = |child: &u32| {
            let photos = &layout.groups[*child as usize].photos;
            photos.start <= first && last < photos.end
        };
        match layout.children(group).find(inside) {
            Some(child) => group = child,
            None => break,
        }
    }
    if layout.groups.get(group as usize)?.photos.len() == places.len() {
        return Some(Goal::Group(group));
    }
    let (mut low, mut high) = ([f64::MAX; 2], [f64::MIN; 2]);
    for place in places.iter().step_by(places.len().div_ceil(SAMPLE)) {
        let at = position(*place as usize);
        for i in 0..2 {
            low[i] = low[i].min(at[i]);
            high[i] = high[i].max(at[i]);
        }
    }
    let center = [0, 1].map(|i| (low[i] + high[i]) / 2.0);
    // With some of what is around, so that one knows where they are.
    let size = [0, 1].map(|i| (high[i] - low[i] + 2.0).max(5.0));
    Some(Goal::Area(center, size))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some() -> Timeline {
        let mut timeline = Timeline::default();
        timeline.first = 2019 * 12 + 4;
        timeline.counts = vec![3, 0, 0, 5, 1];
        timeline
    }

    #[test]
    fn without_photos_there_is_nowhere_to_go() {
        let empty = Timeline::default();
        let mut bar = Bar::default();
        assert!(!bar.step(-1, &empty) && !bar.widen(1, &empty));
        // All photos go while months are marked.
        assert!(bar.step(-1, &some()));
        assert!(!bar.step(-1, &empty) && !bar.step(1, &empty));
    }

    #[test]
    fn dates_are_told_from_other_words() {
        for word in [
            "2019",
            "2019-05",
            "2019-05..2019-08",
            "2019..",
            "..2019-05-03",
        ] {
            assert!(is_dates(word), "{word}");
        }
        for word in [
            "1234567",
            "..",
            "rome",
            "2019-5",
            "-2019",
            "4..8",
            "20190503_1",
        ] {
            assert!(!is_dates(word), "{word}");
        }
    }
}
