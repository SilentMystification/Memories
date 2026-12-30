//! Tells which color is which group, for the groups of the photos that are shown.

use crate::appear::Scroll;
use crate::emblem;
use crate::icons::Icon;
use crate::theme::alpha;
use crate::widgets::{Id, Widgets, TARGET};
use crate::{Point, Rect};
use memories_engine::Scene;

pub const KEY: Id = crate::widgets::Id(6100);
pub const MANAGE: Id = crate::widgets::Id(6101);
/// With the number of the group.
pub const ROWS: Id = crate::widgets::Id(1 << 44);

/// Logical pixels.
const WIDTH: f32 = 260.0;
const LEAST: f32 = 150.0;
const PADDING: f32 = 6.0;
/// Of the height that there is, so that photos stay visible.
const SHARE: f32 = 0.7;

/// What the user does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// Opens or closes it.
    Toggle,
    /// Shows only this group.
    Show(u32),
    /// Opens the list of all groups.
    Manage,
}

#[derive(Default)]
pub struct Legend {
    pub open: bool,
    pub list: Scroll,
    area: Rect,
}

impl Legend {
    pub fn contains(&self, at: Point) -> bool {
        self.area.contains(at)
    }

    /// It is not there now.
    pub fn hide(&mut self) {
        self.area = Rect::default();
    }

    /// `button` is the place of its button. The list is above it with `above`, and at its left
    /// otherwise, inside of `inside`.
    pub fn draw(
        &mut self,
        ui: &mut Widgets,
        scene: &Scene,
        button: Rect,
        above: bool,
        inside: Rect,
    ) -> Option<Act> {
        self.hide();
        let s = ui.scale;
        let mut act = None;
        if ui.icon_button(KEY, button, Icon::Key) {
            act = Some(Act::Toggle);
        }
        if !self.open {
            return act;
        }
        ui.outline(button);
        let (padding, target) = (PADDING * s, TARGET * s);
        let gap = 8.0 * s;
        let (right, bottom) = match above {
            true => (button.x + button.w, button.y - gap),
            false => (button.x - gap, button.y + button.h),
        };
        let width = (WIDTH * s).min(right - inside.x - gap);
        let known = &scene.snapshot.fields;
        let groups = scene.colored.iter();
        let groups = groups.filter_map(|(id, count)| Some((known.value(*id)?, *count)));
        let groups: Vec<_> = groups.collect();
        let content = groups.len() as f32 * target;
        let least = 2.0 * target + 3.0 * padding;
        let most = ((bottom - inside.y) * SHARE).max(least);
        let height = (content + target + 3.0 * padding).min(most);
        if width < LEAST * s || bottom - height < inside.y {
            return act;
        }
        let area = Rect::new(right - width, bottom - height, width, height);
        self.area = area;
        ui.surface(area, 14.0);
        let list = Rect::new(
            area.x + padding,
            area.y + padding,
            width - 2.0 * padding,
            height - target - 3.0 * padding,
        );
        ui.clip(Some(list));
        ui.steady = true;
        self.list.fit(content, list.h);
        let mut y = self.list.start(list.y);
        for (value, count) in groups {
            let rect = Rect::new(list.x, y, list.w, target);
            y += target;
            if rect.y + rect.h < list.y || rect.y > list.y + list.h {
                continue;
            }
            let (clicked, reaction) = ui.target(ROWS + value.id as u64, rect);
            let back = alpha(ui.theme.ink, 0.08 * reaction.max(0.0));
            ui.shapes.rounded(rect, 10.0 * s, back);
            let middle = rect.center()[1];
            let r = 13.0 * s;
            emblem::draw(ui.shapes, value, [rect.x + 8.0 * s + r, middle], r);
            let count = count.to_string();
            let wide = ui.text.width(&count, 13.0 * s);
            let end = rect.x + rect.w - 8.0 * s - wide;
            let x = rect.x + 16.0 * s + 2.0 * r;
            ui.label(&value.name, x, middle, end - x - gap, 15.0, 1.0);
            ui.label(&count, end, middle, wide + 1.0, 13.0, 0.7);
            if clicked {
                act = Some(Act::Show(value.id));
            }
        }
        ui.clip(None);
        let all = Rect::new(list.x, area.y + height - padding - target, list.w, target);
        if ui.button(MANAGE, all, None, "All groups…", false) {
            act = Some(Act::Manage);
        }
        ui.steady = false;
        act
    }
}
