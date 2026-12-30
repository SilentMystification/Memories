//! All groups of the user in one list: what they are called, how they look and what is inside of
//! what. Each can be changed here, also those that are not on the screen now.

use crate::appear::{Fade, Scroll};
use crate::counted::counted;
use crate::emblem::{self, EMBLEMS};
use crate::filter::Filter;
use crate::icons::Icon;
use crate::menu::Choice;
use crate::theme::{alpha, GROUP_COLORS};
use crate::widgets::{Id, Widgets, TARGET};
use crate::{Point, Rect};
use memories_engine::{fields, group_path, groups_around, Scene, Value};
use std::collections::HashSet;

/// Seconds to appear.
const OPENING: f64 = 0.2;

pub const CLOSE: Id = crate::widgets::Id(6000);
const FIELD: Id = crate::widgets::Id(6001);
const CLEAR: Id = crate::widgets::Id(6002);
pub const RENAME: Id = crate::widgets::Id(6003);
const NEST: Id = crate::widgets::Id(6004);
const MERGE: Id = crate::widgets::Id(6005);
const MERGED: Id = crate::widgets::Id(6006);
pub const DELETE: Id = crate::widgets::Id(6007);
pub const TRIP: Id = crate::widgets::Id(6008);
/// The color that follows from the number of the group, and then one for each other color.
pub const COLORS: Id = crate::widgets::Id(6010);
/// One for each of [`EMBLEMS`].
pub const EMBLEM: Id = crate::widgets::Id(6030);
/// With the number of the group.
pub const ROWS: Id = crate::widgets::Id(1 << 42);
pub const EYES: Id = crate::widgets::Id(1 << 43);

/// Logical pixels.
const PADDING: f32 = 12.0;
const GAP: f32 = 8.0;
const ROW: f32 = 56.0;
/// One step further inside.
const STEP: f32 = 20.0;
/// Steps that can be seen. Deeper ones are not moved any further.
const DEEPEST: usize = 6;
const WIDEST: f32 = 760.0;
const BUTTON: f32 = 220.0;
const HEADING: f32 = 26.0;

/// What the user does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Close,
    /// Shows what can be done with a group, or hides that.
    Open(u32),
    /// Shows its photos.
    Show(u32),
    /// As in the menu of a group.
    Do(Choice),
}

struct Row {
    value: Value,
    note: String,
    depth: usize,
}

pub struct GroupsView {
    rows: Vec<Row>,
    /// What can be done with this one is shown.
    open: Option<u32>,
    /// It has just been opened, and is to be seen.
    reveal: bool,
    pub filter: Filter,
    pub list: Scroll,
    /// Where the list was drawn.
    area: Rect,
    fade: Fade,
}

impl GroupsView {
    pub fn new(scene: &Scene, open: Option<u32>) -> Self {
        let mut out = Self {
            rows: Vec::new(),
            open,
            reveal: open.is_some(),
            filter: Filter::default(),
            list: Scroll::default(),
            area: Rect::default(),
            fade: Fade::new(OPENING),
        };
        out.renew(scene);
        out
    }

    /// The library has changed.
    pub fn renew(&mut self, scene: &Scene) {
        let all = &scene.snapshot.fields;
        let around = groups_around(all, fields::GROUP);
        let values = all.values_of(fields::GROUP);
        let outer: HashSet<u32> = around.values().copied().collect();
        // By the names from the outside, so that each one follows the group that it is in.
        let place = |id: u32| values.iter().position(|value| value.id == id);
        let mut rows: Vec<(Vec<Option<usize>>, Row)> = Vec::new();
        for value in &values {
            let path = group_path(&around, value.id);
            let photos = counted(scene.grouped.count(value.id) as usize, "photo");
            let inside = around.values().filter(|id| **id == value.id).count();
            let note = match outer.contains(&value.id) {
                true => format!("{photos}, {} inside", counted(inside, "group")),
                false => photos,
            };
            let row = Row {
                value: (*value).clone(),
                note,
                depth: path.len() - 1,
            };
            rows.push((path.into_iter().map(place).collect(), row));
        }
        rows.sort_by(|(a, _), (b, _)| a.cmp(b));
        self.rows = rows.into_iter().map(|(_, row)| row).collect();
        let there = |id: &u32| values.iter().any(|value| value.id == *id);
        self.open = self.open.filter(there);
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

    /// Returns whether it is still moving.
    pub fn update(&mut self, seconds: f64) -> bool {
        let moving = self.fade.update(seconds);
        self.list.update(seconds) || moving
    }

    pub fn contains(&self, at: Point) -> bool {
        self.is_open() && self.area.contains(at)
    }

    /// Shows what can be done with a group, or hides that.
    pub fn open(&mut self, value: u32) {
        self.open = (self.open != Some(value)).then_some(value);
        self.reveal = self.open.is_some();
    }

    pub fn draw(&mut self, ui: &mut Widgets, window: Rect, inside: Rect) -> Option<Act> {
        ui.surface(window, 0.0);
        ui.steady = true;
        let s = ui.scale;
        let (padding, gap, target) = (PADDING * s, GAP * s, TARGET * s);
        let width = (inside.w - 2.0 * padding).min(WIDEST * s);
        let left = inside.x + (inside.w - width) / 2.0;
        let mut y = inside.y + padding;
        let mut act = None;

        let close = Rect::new(left + width - target, y, target, target);
        if ui.icon_button(CLOSE, close, Icon::Close) {
            act = Some(Act::Close);
        }
        let note = match self.rows.len() {
            0 => String::new(),
            count => counted(count, "group"),
        };
        let room = width - target - gap;
        ui.two_lines(left + 4.0 * s, y + target / 2.0, room, "Groups", &note);
        y += target + gap;
        let field = Rect::new(left, y, width, target);
        self.filter
            .draw(ui, [FIELD, CLEAR], field, "Search Groups...");
        y += target + gap;

        let area = Rect::new(left, y, width, (inside.y + inside.h - y).max(0.0));
        self.area = area;
        ui.clip(Some(area));
        let top = self.list.start(area.y);
        let mut y = top;
        let words = self.filter.words();
        let mut revealed = None;
        let mut shown = 0;
        for row in &self.rows {
            let name = row.value.name.to_lowercase();
            if !words.iter().all(|word| name.contains(word)) {
                continue;
            }
            shown += 1;
            let begin = y;
            let open = self.open == Some(row.value.id);
            // Those out of sight only take their room. There can be thousands.
            if y + ROW * s >= area.y && y <= area.y + area.h {
                // What is found is in no order of inside and outside.
                let depth = if words.is_empty() { row.depth } else { 0 };
                let step = depth.min(DEEPEST) as f32 * STEP * s;
                let rect = Rect::new(left + step, y, width - step, ROW * s);
                act = act.or(draw_row(ui, row, rect, open));
            }
            y += ROW * s;
            if open {
                y += gap;
                let part = Rect::new(left + gap, y, width - 2.0 * gap, 0.0);
                let found;
                (found, y) = draw_details(ui, &row.value, self.rows.len(), part);
                act = act.or(found);
                y += gap;
                revealed = Some((begin - top, y - top));
            }
            y += 4.0 * s;
        }
        if shown == 0 {
            let text = match words.is_empty() {
                true => "There are no groups yet. Choose photos, and press the button \"Add to group\" in their menu",
                false => "No group has this name",
            };
            for line in ui.text.wrapped(text, 15.0 * s, width - 2.0 * gap, 4) {
                ui.label(&line, left + gap, y + 14.0 * s, width, 15.0, 0.75);
                y += 22.0 * s;
            }
        }
        y += padding;
        ui.clip(None);
        self.list.fit(y - top, area.h);
        if let Some((from, to)) = revealed.filter(|_| std::mem::take(&mut self.reveal)) {
            // Its name counts more than the end of what is below it.
            self.list.show(from, to.min(from + area.h), area.h);
        }
        ui.steady = false;
        act
    }
}

fn draw_row(ui: &mut Widgets, row: &Row, rect: Rect, open: bool) -> Option<Act> {
    let (s, id) = (ui.scale, row.value.id);
    let target = TARGET * s;
    let mut act = None;
    let line = Rect {
        w: rect.w - target - 4.0 * s,
        ..rect
    };
    let (clicked, reaction) = ui.target(ROWS + id as u64, line);
    let on = if open { 0.08 } else { 0.04 };
    let back = alpha(ui.theme.ink, on + 0.06 * reaction.max(0.0));
    ui.shapes.rounded(rect, 12.0 * s, back);
    let middle = rect.center()[1];
    let r = 17.0 * s;
    let disc = [rect.x + 12.0 * s + r, middle];
    emblem::draw(ui.shapes, &row.value, disc, r);
    let x = disc[0] + r + 12.0 * s;
    let room = line.x + line.w - x;
    ui.two_lines(x, middle, room, &row.value.name, &row.note);
    if clicked {
        act = Some(Act::Open(id));
    }
    let eye = Rect::new(
        rect.x + rect.w - target,
        middle - target / 2.0,
        target,
        target,
    );
    let button = ui.called("Show its photos");
    if button.plain_button(EYES + id as u64, eye, Icon::Eye) {
        act = Some(Act::Show(id));
    }
    act
}

/// Everything that can be done with a group. Returns where it ends.
fn draw_details(ui: &mut Widgets, value: &Value, count: usize, area: Rect) -> (Option<Act>, f32) {
    let (s, id) = (ui.scale, value.id);
    let (gap, target) = (GAP * s, TARGET * s);
    let mut y = area.y;
    let mut act = None;
    let mut buttons = vec![
        (RENAME, "Rename…", Choice::Rename(id)),
        (NEST, "Put into another one…", Choice::Nest(id)),
    ];
    let label = match value.trip {
        Some(_) => "Clocks and places…",
        None => "Make a trip of it…",
    };
    buttons.push((TRIP, label, Choice::Trips(Some(id))));
    if count > 1 {
        buttons.push((MERGE, "Merge into another one…", Choice::MergeGroup(id)));
    }
    if !value.unions.is_empty() {
        buttons.push((MERGED, "What was merged…", Choice::Merges(id)));
    }
    buttons.push((DELETE, "Delete", Choice::Delete(id)));
    let columns = ((area.w + gap) / (BUTTON * s + gap)).floor().max(1.0) as usize;
    let wide = (area.w + gap) / columns as f32 - gap;
    for (i, (button, label, choice)) in buttons.iter().enumerate() {
        let rect = Rect::new(
            area.x + (i % columns) as f32 * (wide + gap),
            y + (i / columns) as f32 * (target + gap),
            wide,
            target,
        );
        if ui.button(*button, rect, None, label, false) {
            act = Some(Act::Do(*choice));
        }
    }
    y += buttons.len().div_ceil(columns) as f32 * (target + gap);

    let own = emblem::emblem(value);
    let ink = ui.theme.ink;
    y = heading(ui, "Color", area.x, y);
    // The first one is what it has by itself.
    let by_itself = Value {
        color: 0,
        ..value.clone()
    };
    let found;
    (found, y) = cells(
        ui,
        COLORS,
        GROUP_COLORS.len() + 1,
        Rect { y, ..area },
        |ui, n, at| {
            let color = match n.checked_sub(1) {
                None => emblem::color(&by_itself).unwrap_or(ink),
                Some(n) => GROUP_COLORS[n],
            };
            ring(ui, at, value.color as usize == n);
            match n {
                0 => emblem::draw_with(ui.shapes, own, color, at, 15.0 * s),
                _ => ui.shapes.circle(at, 15.0 * s, color, 0.0, color),
            }
        },
    );
    act = act.or(found.map(|n| Act::Do(Choice::ColorGroup(id, n as u8))));

    y = heading(ui, "Emblem", area.x, y);
    let color = emblem::color(value).unwrap_or(ink);
    let found;
    (found, y) = cells(
        ui,
        EMBLEM,
        EMBLEMS.len(),
        Rect { y, ..area },
        |ui, n, at| {
            ring(ui, at, n == own);
            emblem::draw_with(ui.shapes, n, color, at, 15.0 * s);
        },
    );
    act = act.or(found.map(|n| Act::Do(Choice::EmblemGroup(id, n as u8 + 1))));
    (act, y)
}

fn heading(ui: &mut Widgets, text: &str, x: f32, y: f32) -> f32 {
    let s = ui.scale;
    ui.label(text, x + 4.0 * s, y + 13.0 * s, 200.0 * s, 13.0, 0.7);
    y + HEADING * s
}

/// Around what is chosen.
fn ring(ui: &mut Widgets, at: Point, chosen: bool) {
    if chosen {
        let (s, accent) = (ui.scale, ui.theme.accent);
        ui.shapes.circle(at, 21.0 * s, [0.0; 4], 2.5 * s, accent);
    }
}

/// Small targets beside each other, in as many lines as they need. Returns the one that was
/// tapped, and where they end.
fn cells(
    ui: &mut Widgets,
    first: Id,
    count: usize,
    area: Rect,
    draw: impl Fn(&mut Widgets, usize, Point),
) -> (Option<usize>, f32) {
    let side = TARGET * ui.scale;
    let columns = (area.w / side).floor().max(1.0) as usize;
    let mut tapped = None;
    for n in 0..count {
        let rect = Rect::new(
            area.x + (n % columns) as f32 * side,
            area.y + (n / columns) as f32 * side,
            side,
            side,
        );
        let (clicked, reaction) = ui.target(first + n as u64, rect);
        let back = alpha(ui.theme.ink, 0.1 * reaction.max(0.0));
        ui.shapes.rounded(rect, 12.0 * ui.scale, back);
        draw(ui, n, rect.center());
        if clicked {
            tapped = Some(n);
        }
    }
    let lines = count.div_ceil(columns) as f32;
    (tapped, area.y + lines * side + 6.0 * ui.scale)
}
