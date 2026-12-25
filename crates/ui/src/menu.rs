//! What can be done with a photo or group. Opened by a right click, a long press
//! or the menu key.

use crate::shape::Effect;
use crate::theme::{alpha, LABELS};
use crate::widgets::{Id, Widgets, TARGET};
use crate::{Point, Rect};
use memories_engine::{Criterion, Scene};

pub struct Menu {
    at: Point,
    /// Where it was drawn.
    pub area: Rect,
    /// Indices into the scene that the entries were made for.
    pub photo: Option<usize>,
    pub group: Option<u32>,
    /// How many photos are chosen, if this is about all of them.
    many: usize,
    entries: Vec<Entry>,
    /// Asked once whether this value should really be deleted.
    sure: Option<u32>,
    /// Offers new windows besides new tabs.
    windows: bool,
    /// 0 is hidden, 1 completely open.
    shown: f32,
    closing: bool,
}

/// A line of the menu.
enum Entry {
    Button(Id, String, Choice),
    /// Of a photo, and how many it has.
    Stars(usize, u8),
    Colors(usize, Option<u8>),
    /// Picked or rejected.
    Flags(usize, Option<bool>),
}

/// Holds indices into the scene that the menu was opened for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Photo(usize),
    PhotoWindow(usize),
    PhotoTab(usize),
    Details(usize),
    /// All files that show the same picture.
    Copies(usize),
    Group(u32),
    GroupWindow(u32),
    GroupTab(u32),
    /// Give a value to a photo, or to all photos of a group.
    AssignPhoto(usize),
    AssignGroup(u32),
    /// Take a value from a photo.
    Unassign(usize, u32),
    /// Choose keywords of a photo, or of a group.
    TagPhoto(usize),
    TagGroup(u32),
    /// Everything that has this keyword.
    Keyword(u32),
    Rename(u32),
    Delete(u32),
    /// Picked, rejected, or neither of them.
    Flag(usize, Option<bool>),
    /// All photos of the same burst.
    Burst(usize),
    /// 0 takes them away.
    Stars(usize, u8),
    Color(usize, Option<u8>),
}

/// Identifiers of the entries.
const PHOTO: Id = 910;
const PHOTO_WINDOW: Id = 911;
const DETAILS: Id = 912;
const GROUP: Id = 913;
const GROUP_WINDOW: Id = 914;
const COPIES: Id = 915;
const ASSIGN_PHOTO: Id = 916;
const ASSIGN_GROUP: Id = 917;
const RENAME: Id = 918;
const DELETE: Id = 919;
const PHOTO_TAB: Id = 908;
const GROUP_TAB: Id = 909;
/// One for each level of groups.
const UNASSIGN: Id = 920;
const STARS: Id = 930;
const COLORS: Id = 940;
const TAG_PHOTO: Id = 950;
const TAG_GROUP: Id = 951;
const PICK: Id = 952;
const REJECT: Id = 953;
const BURST: Id = 954;
/// One for each keyword of the photo, then of the group.
const KEYWORDS: Id = 960;
const GROUP_KEYWORDS: Id = 970;
/// More of them are only in the details, or the menu would fill the window.
const MOST_KEYWORDS: usize = 4;
/// Logical pixels.
const WIDTH: f32 = 300.0;
const GAP: f32 = 6.0;
/// Seconds to open completely, and to close.
const OPENING: f64 = 0.22;
const CLOSING: f64 = 0.13;
/// Size when it starts to appear.
const SMALLEST: f32 = 0.8;

/// Fast at first, then settling gently.
pub fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

impl Menu {
    /// For the photo and the group at a place. `None` if there is neither.
    pub fn new(
        at: Point,
        scene: &Scene,
        photo: Option<usize>,
        group: Option<u32>,
        many: usize,
        windows: bool,
    ) -> Option<Self> {
        let entries = Self::entries(scene, photo, group, many, windows);
        (!entries.is_empty()).then_some(Self {
            at,
            area: Rect::default(),
            photo,
            group,
            many,
            entries,
            sure: None,
            windows,
            shown: 0.0,
            closing: false,
        })
    }

    /// The library has changed, and the photo and group have new indices.
    pub fn renew(&mut self, scene: &Scene, photo: Option<usize>, group: Option<u32>) {
        self.entries = Self::entries(scene, photo, group, self.many, self.windows);
        (self.photo, self.group) = (photo, group);
    }

    fn entries(
        scene: &Scene,
        photo: Option<usize>,
        group: Option<u32>,
        many: usize,
        windows: bool,
    ) -> Vec<Entry> {
        let mut entries = Vec::new();
        let mut add = |id, label: &str, choice| {
            entries.push(Entry::Button(id, label.to_owned(), choice));
        };
        let photos = format!("{many} photos");
        let what = if many > 1 { &photos } else { "photo" };
        if let Some(index) = photo.filter(|_| many > 1) {
            let choice = Choice::PhotoTab(index);
            add(PHOTO_TAB, &format!("{photos} in new tab"), choice);
            if windows {
                let choice = Choice::PhotoWindow(index);
                add(PHOTO_WINDOW, &format!("{photos} in new window"), choice);
            }
        } else if let Some(index) = photo {
            add(PHOTO, "Open photo", Choice::Photo(index));
            add(PHOTO_TAB, "Photo in new tab", Choice::PhotoTab(index));
            if windows {
                let choice = Choice::PhotoWindow(index);
                add(PHOTO_WINDOW, "Photo in new window", choice);
            }
            add(DETAILS, "Photo details", Choice::Details(index));
            let copies = scene.copies.get(index).copied().unwrap_or(1);
            if copies > 1 {
                let kind = if scene.is_identical(index) {
                    "identical files"
                } else {
                    "versions"
                };
                let label = format!("Show {copies} {kind}");
                add(COPIES, &label, Choice::Copies(index));
            }
            if let Some(burst) = scene.photo_at(index).and_then(|id| scene.bursts.get(&id)) {
                let label = format!("Show {} shots", burst.len());
                add(BURST, &label, Choice::Burst(index));
            }
        }
        if let Some(index) = photo {
            let choice = Choice::AssignPhoto(index);
            add(ASSIGN_PHOTO, &format!("Add {what} to group…"), choice);
            let label = format!("Keywords of {what}…");
            add(TAG_PHOTO, &label, Choice::TagPhoto(index));
            // Only the groups it is in here, which the user sees.
            let around = values_around(scene, index).into_iter();
            for (level, value) in around.filter(|_| many < 2).enumerate() {
                let name = scene.snapshot.fields.value(value).map(|v| v.name.as_str());
                let label = format!("Remove from {}", name.unwrap_or_default());
                let id = UNASSIGN + level as Id;
                add(id, &label, Choice::Unassign(index, value));
            }
            if index < scene.layout.photos.len() {
                let keywords = scene.keywords(index).into_iter().filter(|_| many < 2);
                for (id, value) in (KEYWORDS..).zip(keywords.take(MOST_KEYWORDS)) {
                    let label = format!("# {}", value.name);
                    entries.push(Entry::Button(id, label, Choice::Keyword(value.id)));
                }
                let mark = scene.marks.get(&scene.photo_id(index));
                let mark = mark.copied().unwrap_or_default();
                entries.push(Entry::Flags(index, mark.picked));
                entries.push(Entry::Stars(index, mark.stars));
                entries.push(Entry::Colors(index, mark.color));
            }
        }
        if let Some(index) = group.filter(|_| many < 2) {
            let mut add = |id, label: String, choice| {
                entries.push(Entry::Button(id, label, choice));
            };
            let name = &scene.labels[index as usize];
            add(GROUP, format!("Show {name}"), Choice::Group(index));
            let choice = Choice::GroupTab(index);
            add(GROUP_TAB, format!("{name} in new tab"), choice);
            if windows {
                let choice = Choice::GroupWindow(index);
                add(GROUP_WINDOW, format!("{name} in new window"), choice);
            }
            let choice = Choice::AssignGroup(index);
            add(ASSIGN_GROUP, format!("Add {name} to group…"), choice);
            if scene.thing(index).is_some() {
                let label = format!("Keywords of {name}…");
                add(TAG_GROUP, label, Choice::TagGroup(index));
                let keywords = scene.keywords_of(index).into_iter().take(MOST_KEYWORDS);
                for (id, value) in (GROUP_KEYWORDS..).zip(keywords) {
                    add(id, format!("# {}", value.name), Choice::Keyword(value.id));
                }
            }
            if let Some(value) = own_value(scene, index) {
                add(RENAME, format!("Rename {name}…"), Choice::Rename(value));
                add(
                    DELETE,
                    format!("Delete group {name}"),
                    Choice::Delete(value),
                );
            }
        }
        entries
    }

    pub fn close(&mut self) {
        self.closing = true;
    }

    pub fn is_open(&self) -> bool {
        !self.closing
    }

    /// It has closed and can be dropped.
    pub fn is_gone(&self) -> bool {
        self.closing && self.shown == 0.0
    }

    /// Returns whether it is still moving.
    pub fn update(&mut self, seconds: f64) -> bool {
        let (goal, step) = if self.closing {
            (0.0, -seconds / CLOSING)
        } else {
            (1.0, seconds / OPENING)
        };
        self.shown = (self.shown + step as f32).clamp(0.0, 1.0);
        self.shown != goal
    }

    /// Returns what was chosen. Entries can be chosen from the first moment, at
    /// the place where they will be.
    pub fn draw(&mut self, ui: &mut Widgets, inside: Rect) -> Option<Choice> {
        let Rect { w, h, .. } = inside;
        let s = ui.scale;
        let (gap, row) = (GAP * s, TARGET * s);
        let count = self.entries.len();
        // Beside each other if they do not fit below each other.
        let fitting = ((h - gap) / (row + gap)).floor().max(1.0) as usize;
        let columns = count.div_ceil(fitting).max(1);
        let lines = count.div_ceil(columns);
        let width = (WIDTH * s * columns as f32).min(w);
        let column = (width - gap) / columns as f32;
        let height = lines as f32 * (row + gap) + gap;
        // Beside the pointer, but always completely inside the window.
        let area = Rect::new(
            self.at[0].min(inside.x + w - width).max(inside.x),
            self.at[1].min(inside.y + h - height).max(inside.y),
            width,
            height,
        );
        self.area = area;
        ui.inert = self.closing;
        // Out of the point that was pressed.
        let effect = Effect {
            origin: self.at,
            scale: SMALLEST + (1.0 - SMALLEST) * ease(self.shown),
            opacity: ease(self.shown),
        };
        ui.shapes.effect(effect);
        ui.surface(area, 16.0);
        let mut chosen = None;
        for (i, entry) in self.entries.iter().enumerate() {
            // One entry after the other, all within the opening time.
            let delay = if self.closing {
                0.0
            } else {
                0.4 * i as f32 / count as f32
            };
            let own = ease((self.shown - delay) / (1.0 - delay));
            ui.shapes.effect(Effect {
                opacity: effect.opacity * own,
                ..effect
            });
            let x = area.x + gap + (i / lines) as f32 * column;
            let y = area.y + gap + (i % lines) as f32 * (row + gap);
            let rect = Rect::new(x, y, column - gap, row);
            match entry {
                Entry::Button(id, label, choice) => {
                    let asked =
                        matches!(choice, Choice::Delete(value) if self.sure == Some(*value));
                    let label = if asked {
                        "Really? The photos stay"
                    } else {
                        label
                    };
                    if ui.button(*id, rect, None, label, asked) {
                        chosen = Some(*choice);
                    }
                }
                Entry::Stars(photo, stars) => {
                    let chosen_star = marks(ui, STARS, rect, area, |ui, n, at| {
                        let on = n < *stars as usize;
                        let ink = ui.theme.ink;
                        let color = if on {
                            ui.theme.accent
                        } else {
                            alpha(ink, 0.25)
                        };
                        let size = 24.0 * s;
                        let x = at[0] - size / 2.0;
                        ui.text.draw(ui.shapes, "★", x, at[1], size, color);
                    });
                    // The same number again takes them away.
                    let count = chosen_star.map(|n| n as u8 + 1);
                    let count = count.map(|n| if n == *stars { 0 } else { n });
                    chosen = chosen.or(count.map(|n| Choice::Stars(*photo, n)));
                }
                Entry::Flags(photo, flag) => {
                    let half = (rect.w - gap) / 2.0;
                    // As with stars, in a narrow column.
                    let wide = half.max(row);
                    let last = area.x + area.w - wide;
                    for (n, (id, own, name)) in
                        [(PICK, true, "✓ Pick"), (REJECT, false, "✕ Reject")]
                            .into_iter()
                            .enumerate()
                    {
                        let x = (rect.x + n as f32 * (half + gap)).min(last);
                        let part = Rect::new(x, rect.y, wide, rect.h);
                        let given = *flag == Some(own);
                        if ui.button(id, part, None, name, given) {
                            // The same again takes it away.
                            chosen = Some(Choice::Flag(*photo, (!given).then_some(own)));
                        }
                    }
                }
                Entry::Colors(photo, color) => {
                    let current = color.map(usize::from);
                    let found = marks(ui, COLORS, rect, area, |ui, n, at| {
                        let line = if current == Some(n) { 3.0 * s } else { 0.0 };
                        let ink = ui.theme.ink;
                        ui.shapes.circle(at, 12.0 * s, LABELS[n], line, ink);
                    });
                    let found = found.map(|n| (Some(n) != current).then_some(n as u8));
                    chosen = chosen.or(found.map(|color| Choice::Color(*photo, color)));
                }
            }
        }
        ui.shapes.effect(Effect::NONE);
        ui.inert = false;
        if let Some(Choice::Delete(value)) = chosen {
            if self.sure != Some(value) {
                self.sure = Some(value);
                return None;
            }
        }
        chosen
    }
}

/// Five small targets in a row. Returns the one that was tapped.
fn marks(
    ui: &mut Widgets,
    first: Id,
    rect: Rect,
    inside: Rect,
    draw: impl Fn(&mut Widgets, usize, Point),
) -> Option<usize> {
    let side = TARGET * ui.scale;
    let step = (rect.w / 5.0).min(side * 1.2);
    let left = rect.x + (rect.w - 5.0 * step) / 2.0;
    let mut tapped = None;
    for n in 0..5 {
        let wide = step.max(side);
        // In a narrow column they reach into each other, but not out of the menu.
        let x = (left + n as f32 * step).min(inside.x + inside.w - wide);
        let place = Rect::new(x, rect.y, wide, side);
        let (clicked, reaction) = ui.target(first + n as Id, place);
        let (moved, highlight) = ui.alive(place, reaction);
        let ink = alpha(ui.theme.ink, highlight);
        let back = Rect::new(
            moved.center()[0] - step / 2.0,
            moved.center()[1] - side / 2.0,
            step,
            side,
        );
        ui.shapes.rounded(back, 10.0 * ui.scale, ink);
        draw(ui, n, back.center());
        if clicked {
            tapped = Some(n);
        }
    }
    tapped
}

/// The value that a group stands for, if it was made by the user.
pub fn own_value(scene: &Scene, group: u32) -> Option<u32> {
    let value = value_of(scene, group)?;
    let fields = &scene.snapshot.fields;
    let field = fields.field(fields.value(value)?.field)?;
    (!field.exclusive).then_some(value)
}

fn value_of(scene: &Scene, group: u32) -> Option<u32> {
    let group = scene.layout.groups.get(group as usize)?;
    let level = (group.depth as usize).checked_sub(1)?;
    let Criterion::Field(_) = scene.criteria.get(level)? else {
        return None;
    };
    let value = u32::try_from(group.key).ok()?;
    scene.snapshot.fields.value(value).map(|value| value.id)
}

/// The group made by the user that is this one, or the closest around it.
pub fn own_group(scene: &Scene, group: u32) -> Option<u32> {
    let mut next = (!scene.duplicates).then_some(group);
    while let Some(index) = next {
        if own_value(scene, index).is_some() {
            return next;
        }
        let parent = scene.layout.groups.get(index as usize)?.parent;
        next = Some(parent).filter(|parent| (*parent as usize) < scene.layout.groups.len());
    }
    None
}

/// Values of the groups that a photo is shown in, the innermost first.
fn values_around(scene: &Scene, photo: usize) -> Vec<u32> {
    let mut out = Vec::new();
    let mut group = scene.base.get(photo).map(|photo| photo.group);
    // Duplicates are grouped by something else.
    while let Some(index) = group.filter(|_| !scene.duplicates) {
        out.extend(own_value(scene, index));
        let parent = scene.layout.groups.get(index as usize).map(|g| g.parent);
        group = parent.filter(|parent| (*parent as usize) < scene.layout.groups.len());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_and_closes_in_small_steps() {
        let scene = Scene::default();
        assert!(Menu::new([0.0; 2], &scene, None, None, 0, true).is_none());
        let mut menu = Menu::new([0.0; 2], &scene, Some(0), None, 0, true).unwrap();
        let run = |menu: &mut Menu| {
            let mut frames = 0;
            let mut last = ease(menu.shown);
            loop {
                let moving = menu.update(1.0 / 60.0);
                frames += 1;
                let now = ease(menu.shown);
                assert!((now - last).abs() < 0.35, "jumps from {last} to {now}");
                last = now;
                if !moving {
                    return frames;
                }
            }
        };
        let opening = run(&mut menu);
        assert!((10..=16).contains(&opening), "{opening} frames");
        assert!(menu.is_open() && menu.shown == 1.0);
        menu.close();
        assert!(!menu.is_open() && !menu.is_gone());
        let closing = run(&mut menu);
        assert!((5..=opening).contains(&closing), "{closing} frames");
        assert!(menu.is_gone());

        // Closed half way: it turns around from where it is.
        let mut menu = Menu::new([0.0; 2], &scene, Some(0), None, 0, true).unwrap();
        menu.update(0.1);
        let half = menu.shown;
        menu.close();
        menu.update(0.001);
        assert!((menu.shown - half).abs() < 0.02);
    }
}
