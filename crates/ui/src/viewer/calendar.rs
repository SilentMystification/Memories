//! The library as a calendar: cells for months, days or hours, with the photos of each. It is
//! scrolled and zoomed as the grid is, see `grid.rs`.

use super::*;
use crate::timeline::{month_name, short_month};
use memories_engine::calendar::{date, weekday};
use memories_engine::{CellKind, Period, NO_KEY};

const DAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

fn day_name(day: i64) -> &'static str {
    DAYS[weekday(day) as usize]
}

/// Such as "3 – 9 Jun 2024", with no more than is needed.
fn week_title(monday: i64) -> String {
    let ((y, m, d), (last_y, last_m, last_d)) = (date(monday), date(monday + 6));
    let end = format!("{last_d} {} {last_y}", short_month(last_m - 1));
    match (y == last_y, m == last_m) {
        (true, true) => format!("{d} \u{2013} {end}"),
        (true, false) => format!("{d} {} \u{2013} {end}", short_month(m - 1)),
        _ => format!("{d} {} {y} \u{2013} {end}", short_month(m - 1)),
    }
}

/// Above a page of the calendar.
fn title(period: Period, key: i64) -> String {
    match period {
        Period::Year => key.to_string(),
        Period::Month => month_name(key),
        Period::Week => week_title(key),
        Period::Day => {
            let (year, month, day) = date(key);
            format!("{} {day} {} {year}", day_name(key), short_month(month - 1))
        }
    }
}

/// In a cell.
fn cell_name(period: Period, key: i64) -> String {
    match period {
        Period::Year => short_month(key).to_owned(),
        Period::Month => date(key).2.to_string(),
        Period::Week => format!("{} {}", day_name(key), date(key).2),
        Period::Day => format!("{:02}:00", key.rem_euclid(24)),
    }
}

impl Viewer {
    /// What the calendar shows, if there is one.
    pub(super) fn period(&self) -> Option<Period> {
        let calendar = self.scene.layout.shape?.calendar?;
        (!self.is_single()).then_some(calendar.period)
    }

    /// Whether a group is a cell of the calendar, whose name is drawn with it.
    pub(super) fn is_cell(&self, group: u32) -> bool {
        self.period().is_some() && self.scene.layout.groups[group as usize].depth == 2
    }

    /// The name of a group as it is written among the photos.
    pub(super) fn name_of(&self, group: u32) -> String {
        let own = &self.scene.layout.groups[group as usize];
        match (self.period(), own.depth) {
            (Some(period), 1) if own.key != NO_KEY => title(period, own.key),
            (Some(period), 2) if own.key != NO_KEY => cell_name(period, own.key),
            _ => self.scene.labels[group as usize].clone(),
        }
    }

    /// All cells in the window, also those without photos.
    pub(super) fn draw_cells(&mut self, shared: &mut Shared) {
        let Some(period) = self.period() else {
            return;
        };
        let theme = shared.theme();
        let more = if theme.is_light() { 2.2 } else { 1.0 };
        let (s, zoom) = (self.scale, self.camera.view.zoom);
        let scene = self.scene.clone();
        let cells = &scene.layout.cells;
        // An open photo is what is looked at.
        let strength = 1.0 - self.neutral();
        if strength <= 0.0 {
            return;
        }
        let [w, h] = self.size;
        // Of a turned view, a part further away can be in the window as well.
        let reach = w.hypot(h) as f64 / 2.0 / zoom;
        let middle = self.camera.to_canvas([w / 2.0, h / 2.0])[1];
        let first = cells.partition_point(|cell| cell.center[1] + cell.half[1] < middle - reach);
        for cell in &cells[first..] {
            if cell.center[1] - cell.half[1] > middle + reach {
                break;
            }
            let [x, y] = cell.center;
            let half = cell.half.map(|half| (half * zoom) as f32);
            let at = self.camera.to_window(x, y);
            let rect = Rect::new(
                at[0] - half[0],
                at[1] - half[1],
                2.0 * half[0],
                2.0 * half[1],
            );
            let high = (cell.name * zoom) as f32;
            let size = (high * 0.6).min(18.0 * s);
            let today = cell.kind == CellKind::Date
                && match period {
                    Period::Month | Period::Week => cell.key == scene.today,
                    Period::Year | Period::Day => false,
                };
            let name = match cell.kind {
                CellKind::Weekday => DAYS[cell.key as usize % 7].to_owned(),
                CellKind::Date => cell_name(period, cell.key),
            };
            if cell.kind == CellKind::Date {
                let line = match today {
                    true => alpha(theme.accent, 0.9 * strength),
                    false => alpha(theme.ink, 0.1 * more * strength),
                };
                let fill = if cell.group.is_some() { 0.03 } else { 0.0 };
                let fill = alpha(theme.ink, fill * more * strength);
                self.shapes
                    .bordered(rect, (6.0 * s).min(half[0] / 4.0), fill, s.max(1.0), line);
            }
            // The number of photos is only there if both fit.
            let room = rect.w - 10.0 * s;
            let shown = if cell.group.is_some() { 0.9 } else { 0.45 };
            let ink = if today { theme.accent } else { theme.ink };
            let line = rect.y + high / 2.0;
            let text = &mut shared.text;
            let name_wide = text.styled_width(&name, size, Style::Bold);
            if name_wide <= rect.w {
                let left = match name_wide <= room {
                    true => rect.x + 5.0 * s,
                    false => rect.x + (rect.w - name_wide) / 2.0,
                };
                let color = alpha(ink, shown * strength);
                text.draw_styled(
                    &mut self.shapes,
                    &name,
                    [left, line],
                    size,
                    color,
                    Style::Bold,
                    true,
                );
            }
            let Some(group) = cell.group else { continue };
            let count = scene.layout.groups[group as usize].count.to_string();
            let small = size * 0.85;
            let wide = text.styled_width(&count, small, Style::Italic);
            if name_wide + wide + 8.0 * s <= room {
                let at = [rect.x + rect.w - 5.0 * s - wide, line];
                let color = alpha(theme.ink, 0.6 * strength);
                text.draw_styled(
                    &mut self.shapes,
                    &count,
                    at,
                    small,
                    color,
                    Style::Italic,
                    true,
                );
            }
        }
    }

    /// Shows the library by years, months, weeks or days, or no longer if that is so already.
    pub(super) fn choose_period(&mut self, shared: &mut Shared, period: Period) {
        let mut new = shared.preferences.clone();
        new.calendar = (new.calendar != Some(period)).then_some(period);
        shared.set_preferences(new);
        self.shape_grid(shared);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_and_cells_have_short_names() {
        // Monday, June 3, 2024.
        let day = 19_877;
        assert_eq!(title(Period::Year, 2024), "2024");
        assert_eq!(title(Period::Month, 2024 * 12 + 5), "Jun 2024");
        assert_eq!(title(Period::Week, day), "3 \u{2013} 9 Jun 2024");
        assert_eq!(title(Period::Week, day - 7), "27 May \u{2013} 2 Jun 2024");
        let new_year = "30 Dec 2024 \u{2013} 5 Jan 2025";
        assert_eq!(title(Period::Week, day + 30 * 7), new_year);
        assert_eq!(title(Period::Day, day), "Mon 3 Jun 2024");
        assert_eq!(cell_name(Period::Year, 2024 * 12), "Jan");
        assert_eq!(cell_name(Period::Month, day), "3");
        assert_eq!(cell_name(Period::Week, day + 6), "Sun 9");
        assert_eq!(cell_name(Period::Day, day * 24 + 7), "07:00");
    }
}
