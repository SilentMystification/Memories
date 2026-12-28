//! Shows what was merged into a group and which photos came from where, and lets the user
//! change that: other origins for photos, another name, or two groups again. Everything is
//! only tried here, until the user saves it.

use crate::appear::Fade;
use crate::photos::Place;
use crate::review::{date, version_color};
use crate::theme::alpha;
use crate::widgets::{Id, Widgets, TARGET};
use crate::{icons::Icon, Rect};
use memories_engine::{Fields, PhotoId, Scene, Step, Union, Value};
use std::collections::HashSet;
use std::sync::Arc;

/// Seconds to appear, and then for the pictures.
const OPENING: f64 = 0.2;
const PICTURES: f64 = 0.15;

pub const CLOSE: Id = crate::widgets::Id(1750);
pub const BACK: Id = crate::widgets::Id(1751);
pub const NEXT: Id = crate::widgets::Id(1752);
pub const SEPARATE: Id = crate::widgets::Id(1753);
pub const LEAD: Id = crate::widgets::Id(1754);
pub const UNDO: Id = crate::widgets::Id(1755);
pub const REMOVE: Id = crate::widgets::Id(1757);
pub const SAVE: Id = crate::widgets::Id(1756);
const PAGE_BACK: Id = crate::widgets::Id(1758);
const PAGE_NEXT: Id = crate::widgets::Id(1759);
const NONE: Id = crate::widgets::Id(1760);
const BRANCH_BACK: Id = crate::widgets::Id(1761);
const BRANCH_NEXT: Id = crate::widgets::Id(1762);
/// One for each group in the tree that is visible.
pub const BRANCHES: Id = crate::widgets::Id(1770);
const MOST_BRANCHES: usize = 29;
/// One for each photo that is visible.
pub const PHOTOS: Id = crate::widgets::Id(1800);
const MOST_PHOTOS: usize = 90;

/// Logical pixels.
const PADDING: f32 = 12.0;
const GAP: f32 = 8.0;
const ROW: f32 = 56.0;
/// Of the tree, if it is beside the photos.
const TREE: f32 = 320.0;
/// One step of the tree.
const STEP: f32 = 22.0;
const PHOTO: f32 = 116.0;
const WIDEST: f32 = 300.0;

/// What the user does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Close,
    /// Another group into which something was merged.
    Turn(bool),
    /// Look at one line of the tree.
    Branch(usize),
    /// More of the tree.
    Branches(bool),
    Page(bool),
    Choose(usize),
    ChooseNone,
    /// The chosen photos came from the group that is shown in this line.
    Put(usize),
    /// The chosen photos do not belong to any of them.
    Remove,
    Separate,
    Lead,
    /// Takes back the last change that is not saved.
    Undo,
    Save,
}

/// What the window does then.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    /// Ask before anything is saved.
    Save,
    /// Ask before changes are lost.
    Leave,
}

/// A line of the tree.
struct Branch {
    /// `None` for the group itself.
    id: Option<u32>,
    name: String,
    note: String,
    depth: usize,
    photos: Vec<PhotoId>,
}

pub struct Merges {
    /// The group, and all that something was merged into.
    value: u32,
    all: Vec<u32>,
    name: String,
    count: usize,
    branches: Vec<Branch>,
    at: usize,
    /// The first photo and the first line that are visible, and how many fit.
    first: usize,
    fitting: usize,
    first_branch: usize,
    fitting_branches: usize,
    chosen: HashSet<PhotoId>,
    /// What was changed here and is not saved.
    steps: Vec<Step>,
    /// How everything would be with that.
    draft: Arc<Fields>,
    /// The engine was told to save, and the library was this one then.
    saving: Option<Arc<Fields>>,
    pub places: Vec<Place>,
    fade: Fade,
    pictures: f32,
}

/// The groups that something was merged into, by name.
fn merged(fields: &Fields) -> Vec<&Value> {
    let values = fields.values.iter();
    let mut out: Vec<&Value> = values.filter(|value| !value.unions.is_empty()).collect();
    out.sort_by_cached_key(|value| value.name.to_lowercase());
    out
}

pub fn count(scene: &Scene) -> usize {
    let values = scene.snapshot.fields.values.iter();
    values.filter(|value| !value.unions.is_empty()).count()
}

/// The first one, if there is any.
pub fn first(scene: &Scene) -> Option<u32> {
    merged(&scene.snapshot.fields).first().map(|value| value.id)
}

fn photos_text(count: usize) -> String {
    match count {
        1 => "1 photo".into(),
        count => format!("{count} photos"),
    }
}

impl Merges {
    pub fn new(scene: &Scene, value: u32) -> Self {
        let mut out = Self {
            value,
            all: Vec::new(),
            name: String::new(),
            count: 0,
            branches: Vec::new(),
            at: 0,
            first: 0,
            fitting: 1,
            first_branch: 0,
            fitting_branches: 1,
            chosen: HashSet::new(),
            steps: Vec::new(),
            draft: scene.snapshot.fields.clone(),
            saving: None,
            places: Vec::new(),
            fade: Fade::new(OPENING),
            pictures: 0.0,
        };
        out.renew(scene);
        // That is what one wants to know.
        out.at = 1.min(out.branches.len().saturating_sub(1));
        out
    }

    /// The library has changed.
    pub fn renew(&mut self, scene: &Scene) {
        let saved = &scene.snapshot.fields;
        // Until it is saved, it looks as if it was.
        let done = |then: &mut Arc<Fields>| !Arc::ptr_eq(then, saved);
        if self.saving.take_if(done).is_some() {
            self.steps.clear();
        }
        let mut draft = (**saved).clone();
        // The library can have changed so that one is no longer possible.
        self.steps.retain(|step| draft.apply(step).is_ok());
        self.draft = Arc::new(draft);
        self.all = merged(&self.draft).iter().map(|value| value.id).collect();
        if !self.all.contains(&self.value) {
            self.all.push(self.value);
        }
        let shown = self.branches.get(self.at).map(|branch| branch.id);
        self.branches.clear();
        let fields = self.draft.clone();
        let Some(value) = fields.value(self.value) else {
            (self.name, self.count) = (String::new(), 0);
            self.chosen.clear();
            return;
        };
        let photos = &scene.snapshot.photos;
        // Of several versions of a photo, only the one that is shown everywhere.
        let versions = scene.versions.iter();
        let hidden = versions.flat_map(|(best, all)| all.iter().filter(move |one| *one != best));
        let hidden: HashSet<PhotoId> = hidden.copied().collect();
        let visible = |all: &[PhotoId]| -> Vec<PhotoId> {
            let there =
                |photo: &&PhotoId| photos.position(**photo).is_some() && !hidden.contains(photo);
            all.iter().filter(there).copied().collect()
        };
        let now = visible(&value.photos);
        (self.name, self.count) = (value.name.clone(), now.len());
        let own = visible(&value.own_photos());
        self.branches.push(Branch {
            id: None,
            name: value.name.clone(),
            note: format!("Its own: {}", photos_text(own.len())),
            depth: 0,
            photos: own,
        });
        // The latest first, as all lists of what was done.
        let mut open: Vec<(&Union, usize)> = value.unions.iter().map(|union| (union, 1)).collect();
        while let Some((union, depth)) = open.pop() {
            let left = visible(&union.photos);
            let left: Vec<PhotoId> = left
                .into_iter()
                .filter(|photo| now.binary_search(photo).is_ok())
                .collect();
            let shared = |photo: &&PhotoId| union.shared.binary_search(photo).is_ok();
            let both = left.iter().filter(shared).count();
            let mut note = photos_text(left.len());
            if both > 0 {
                note += &format!(", {both} in both");
            }
            self.branches.push(Branch {
                id: Some(union.id),
                name: union.name.clone(),
                note: format!("{note}  ·  {}", date(union.at)),
                depth,
                photos: left,
            });
            open.extend(union.inner.iter().map(|inner| (inner, depth + 1)));
        }
        let place = |id| self.branches.iter().position(|branch| branch.id == id);
        self.at = shown.and_then(place).unwrap_or(0);
        self.chosen.retain(|photo| now.binary_search(photo).is_ok());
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

    fn show(&mut self, branch: usize) {
        if branch < self.branches.len() {
            (self.at, self.first) = (branch, 0);
        }
    }

    pub fn act(&mut self, act: Act, scene: &Scene) -> Option<Order> {
        let branch = self.branches.get(self.at);
        // What was merged into one before belongs to that one.
        let id = branch.filter(|own| own.depth == 1).and_then(|own| own.id);
        let chosen = || {
            let mut photos: Vec<PhotoId> = self.chosen.iter().copied().collect();
            photos.sort_unstable();
            photos
        };
        let step = match act {
            Act::Close if self.is_changed() => return Some(Order::Leave),
            Act::Close => {
                self.close();
                return None;
            }
            Act::Save => return self.is_changed().then_some(Order::Save),
            Act::Turn(next) => {
                let now = self.all.iter().position(|id| *id == self.value);
                let to = match (now, next) {
                    (Some(now), true) => now + 1,
                    (Some(now), false) => now.checked_sub(1)?,
                    (None, _) => 0,
                };
                self.value = *self.all.get(to)?;
                self.chosen.clear();
                self.branches.clear();
                self.renew(scene);
                self.first_branch = 0;
                self.show(1);
                return None;
            }
            Act::Branch(branch) => {
                self.show(branch);
                return None;
            }
            Act::Branches(next) => {
                let first = match next {
                    true => self.first_branch + self.fitting_branches,
                    false => self.first_branch.saturating_sub(self.fitting_branches),
                };
                if first < self.branches.len() {
                    self.first_branch = first;
                }
                return None;
            }
            Act::Page(next) => {
                let first = match next {
                    true => self.first + self.fitting,
                    false => self.first.saturating_sub(self.fitting),
                };
                if first < branch?.photos.len() {
                    self.first = first;
                }
                return None;
            }
            Act::Choose(index) => {
                let photo = *branch?.photos.get(index)?;
                if !self.chosen.remove(&photo) {
                    self.chosen.insert(photo);
                }
                return None;
            }
            Act::ChooseNone => {
                self.chosen.clear();
                return None;
            }
            Act::Put(to) => {
                let to = self.branches.get(to).filter(|to| to.depth < 2)?;
                (!self.chosen.is_empty()).then(|| Step::Attribute(self.value, chosen(), to.id))?
            }
            Act::Remove => {
                let photos = chosen();
                (!photos.is_empty()).then_some(Step::Take(self.value, photos))?
            }
            Act::Separate => Step::Separate(id?),
            Act::Lead => Step::Lead(id?),
            Act::Undo => {
                self.steps.pop()?;
                self.renew(scene);
                return None;
            }
        };
        self.chosen.clear();
        self.steps.push(step);
        self.renew(scene);
        None
    }

    /// Something is not saved yet.
    pub fn is_changed(&self) -> bool {
        self.saving.is_none() && !self.steps.is_empty()
    }

    /// It could not be saved.
    pub fn refused(&mut self, scene: &Scene) {
        self.saving = None;
        self.renew(scene);
    }

    /// The user has agreed. What the engine should do.
    pub fn save(&mut self, scene: &Scene) -> Vec<Step> {
        self.saving = Some(scene.snapshot.fields.clone());
        self.steps.clone()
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
        let least = 2.0 * PADDING + 4.0 * (TARGET + GAP) + 3.0 * (ROW + GAP) + PHOTO;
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
        let mut x = left;
        let now = self.all.iter().position(|id| *id == self.value);
        if self.all.len() > 1 {
            for (id, label, next) in [(BACK, "←", false), (NEXT, "→", true)] {
                let possible = match next {
                    true => now.is_none_or(|now| now + 1 < self.all.len()),
                    false => now.is_some_and(|now| now > 0),
                };
                let rect = Rect::new(x, top, target, target);
                if possible && ui.button(id, rect, None, label, false) {
                    act = Some(Act::Turn(next));
                }
                // They stay where they are, or one would press the wrong one.
                x += target + gap;
            }
        }
        let others = self.branches.len().saturating_sub(1);
        let title = match self.name.as_str() {
            "" => "This group is gone".to_owned(),
            name => format!("What is in {name}"),
        };
        let note = match others {
            0 => "Nothing is merged into it".into(),
            1 => format!("{}, with one merged group", photos_text(self.count)),
            _ => format!("{}, with {others} merged groups", photos_text(self.count)),
        };
        let note = match self.is_changed() {
            true => format!("{note}  ·  Not saved yet"),
            false => note,
        };
        let middle = top + target / 2.0;
        ui.two_lines(x + 4.0 * s, middle, close.x - x - 2.0 * gap, &title, &note);

        // From below.
        let buttons = self.buttons();
        let columns = if inside.w < 700.0 * s { 2 } else { 4 };
        let columns = columns.min(buttons.len()).max(1);
        let width = ((right - left + gap) / columns as f32 - gap).min(WIDEST * s);
        let rows = buttons.len().div_ceil(columns) as f32;
        let end = inside.y + inside.h - padding;
        let start = end - rows * (target + gap) + gap;
        for (i, (id, label, main, what)) in buttons.iter().enumerate() {
            let rect = Rect::new(
                left + (i % columns) as f32 * (width + gap),
                start + (i / columns) as f32 * (target + gap),
                width,
                target,
            );
            if ui.button(*id, rect, None, label, *main) {
                act = Some(*what);
            }
        }

        let area = Rect::new(
            left,
            top + target + gap,
            right - left,
            start - top - target - 2.0 * gap,
        );
        let wide = area.w > (TREE + 300.0) * s;
        let (tree, photos) = if wide {
            let tree = Rect {
                w: TREE * s,
                ..area
            };
            let x = area.x + tree.w + 2.0 * gap;
            let w = area.x + area.w - x;
            (tree, Rect { x, w, ..area })
        } else {
            let rows = self.branches.len().max(1) as f32;
            let high = (rows * (ROW + GAP) * s - gap).min(area.h * 0.45);
            let y = area.y + high + gap;
            let rest = Rect::new(area.x, y, area.w, area.y + area.h - y);
            (Rect { h: high, ..area }, rest)
        };
        act = self.draw_tree(ui, tree).or(act);
        act = self.draw_photos(ui, scene, photos).or(act);
        ui.steady = false;
        ui.scale = window_scale;
        act
    }

    fn buttons(&self) -> Vec<(Id, String, bool, Act)> {
        let mut out = Vec::new();
        let branch = self.branches.get(self.at);
        if !self.chosen.is_empty() {
            let photos = photos_text(self.chosen.len());
            let label = format!("Take {photos} out");
            out.push((REMOVE, label, false, Act::Remove));
            out.push((NONE, "Choose none".into(), false, Act::ChooseNone));
        } else if let Some(branch) = branch.filter(|own| own.depth == 1) {
            let label = format!("Separate {}", branch.name);
            out.push((SEPARATE, label, false, Act::Separate));
            let label = format!("Use the name {}", branch.name);
            out.push((LEAD, label, false, Act::Lead));
        }
        if self.is_changed() {
            out.push((UNDO, "Undo".into(), false, Act::Undo));
            out.push((SAVE, "Save changes…".into(), true, Act::Save));
        }
        out
    }

    /// The group with all that became part of it, connected by lines.
    fn draw_tree(&mut self, ui: &mut Widgets, area: Rect) -> Option<Act> {
        let s = ui.scale;
        let (gap, row, target) = (GAP * s, ROW * s, TARGET * s);
        let count = self.branches.len();
        let mut act = None;
        let fits = |high: f32| (((high + gap) / (row + gap)) as usize).clamp(1, MOST_BRANCHES);
        let paged = fits(area.h) < count;
        let high = if paged { area.h - target - gap } else { area.h };
        let fitting = fits(high);
        self.fitting_branches = fitting;
        self.first_branch = self.first_branch / fitting * fitting;
        let shown = self.first_branch..count.min(self.first_branch + fitting);
        let middle = |i: usize| area.y + (i - shown.start) as f32 * (row + gap) + row / 2.0;
        let line_at = |depth: usize| area.x + (depth as f32 + 0.35) * STEP * s;
        // Lines below everything, from each one up to the one that it became part of.
        for i in shown.clone().filter(|i| self.branches[*i].depth > 0) {
            let depth = self.branches[i].depth;
            let above = (0..i).rev().find(|j| self.branches[*j].depth < depth);
            let from = match above {
                Some(j) if j >= shown.start => middle(j) + row / 2.0,
                _ => area.y,
            };
            let (x, y) = (line_at(depth - 1), middle(i));
            let color = version_color(depth - 1, ui.theme);
            let thick = 3.0 * s;
            let down = Rect::new(x - thick / 2.0, from, thick, y - from + thick / 2.0);
            ui.shapes.rounded(down, 0.0, color);
            let across = Rect::new(x, y - thick / 2.0, line_at(depth) - x, thick);
            ui.shapes.rounded(across, 0.0, color);
        }
        for i in shown.clone() {
            let branch = &self.branches[i];
            let x = area.x + branch.depth as f32 * STEP * s;
            let rect = Rect::new(x, middle(i) - row / 2.0, area.x + area.w - x, row);
            // While photos are chosen, this is where they can go.
            let putting = !self.chosen.is_empty() && i != self.at && branch.depth < 2;

            let (clicked, reaction) = ui.target(BRANCHES + (i - shown.start) as u64, rect);
            let theme = ui.theme;
            ui.shapes.rounded(rect, 10.0 * s, theme.surface);
            let fill = alpha(theme.ink, 0.06 + 0.06 * reaction.max(0.0));
            let color = match i == self.at {
                true => theme.accent,
                false => version_color(branch.depth.saturating_sub(1), theme),
            };
            let line = if i == self.at { 3.0 } else { 1.5 } * s;
            ui.shapes.bordered(rect, 10.0 * s, fill, line, color);
            let note = match (putting, branch.id) {
                (true, None) => format!("Put {} here", photos_text(self.chosen.len())),
                (true, _) => format!("{} came from here", photos_text(self.chosen.len())),
                _ => branch.note.clone(),
            };
            let (x, width) = (rect.x + 12.0 * s, rect.w - 24.0 * s);
            ui.two_lines(x, middle(i), width, &branch.name, &note);
            if clicked {
                act = Some(if putting { Act::Put(i) } else { Act::Branch(i) });
            }
        }
        if paged {
            let y = area.y + area.h - target;
            for (id, icon, next, x) in [
                (BRANCH_BACK, Icon::Up, false, area.x),
                (BRANCH_NEXT, Icon::Down, true, area.x + target + gap),
            ] {
                if ui.icon_button(id, Rect::new(x, y, target, target), icon) {
                    act = Some(Act::Branches(next));
                }
            }
            let x = area.x + 2.0 * (target + gap);
            let text = format!("{} to {} of {count}", shown.start + 1, shown.end);
            let width = area.x + area.w - x;
            ui.label(&text, x, y + target / 2.0, width, 14.0, 0.7);
        }
        act
    }

    fn draw_photos(&mut self, ui: &mut Widgets, scene: &Scene, area: Rect) -> Option<Act> {
        let branch = self.branches.get(self.at)?;
        let s = ui.scale;
        let (gap, target) = (GAP * s, TARGET * s);
        let count = branch.photos.len();
        let mut act = None;
        let columns = (((area.w + gap) / (PHOTO * s + gap)) as usize).max(2);
        let size = (area.w + gap) / columns as f32 - gap;
        let high = area.h - target - gap;
        let rows = (((high + gap) / (size + gap)) as usize).max(1);
        // In a low window, one row that is less high.
        let tall = size.min(high);
        self.fitting = (columns * rows).min(MOST_PHOTOS);
        self.first = self.first / self.fitting * self.fitting;
        let shown = self.first..count.min(self.first + self.fitting);
        for (i, index) in shown.clone().enumerate() {
            let photo = branch.photos[index];
            let card = Rect::new(
                area.x + (i % columns) as f32 * (size + gap),
                area.y + (i / columns) as f32 * (tall + gap),
                size,
                tall,
            );
            let (clicked, reaction) = ui.target(PHOTOS + i as u64, card);
            let chosen = self.chosen.contains(&photo);
            let theme = ui.theme;
            let fill = alpha(theme.ink, 0.05 + 0.06 * reaction.max(0.0));
            let (line, color) = match chosen {
                true => (4.0 * s, theme.accent),
                false => (0.0, theme.accent),
            };
            ui.shapes.bordered(card, 10.0 * s, fill, line, color);
            let photos = &scene.snapshot.photos;
            let row = photos.position(photo);
            self.places.push(Place {
                photo,
                pixels: row.map_or((0, 0), |row| (photos.width[row], photos.height[row])),
                rect: card.inset(7.0 * s),
                part: None,
            });
            if clicked {
                act = Some(Act::Choose(index));
            }
        }
        let y = area.y + area.h - target;
        let mut end = area.x + area.w;
        if count > self.fitting {
            for (id, icon, next) in [(PAGE_NEXT, Icon::Down, true), (PAGE_BACK, Icon::Up, false)] {
                end -= target;
                if ui.icon_button(id, Rect::new(end, y, target, target), icon) {
                    act = Some(Act::Page(next));
                }
                end -= gap;
            }
        }
        let hint = match (branch.depth, self.chosen.is_empty()) {
            _ if count == 0 => "None of its photos is in the group any more",
            (2.., true) => "To separate this one, first separate the group that it is in",
            (_, true) => "Press photos to say that they came from another group",
            (_, false) => "Now press the group that they came from",
        };
        let text = match count > self.fitting {
            true => format!("{} to {} of {count}  ·  {hint}", shown.start + 1, shown.end),
            false => hint.to_owned(),
        };
        ui.label(&text, area.x, y + target / 2.0, end - area.x, 14.0, 0.75);
        act
    }
}
