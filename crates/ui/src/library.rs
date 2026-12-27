//! The library in numbers, at the bottom of the window while all of it can be seen.

use crate::appear::ease;
use crate::overlay::bytes;
use crate::shape::Effect;
use crate::text::Style;
use crate::theme::alpha;
use crate::widgets::Widgets;
use crate::Rect;
use memories_engine::Numbers;

/// Seconds to fade in, and out.
const FADING: f64 = 0.4;
/// Logical pixels.
const ROW: f32 = 46.0;
const GAP: f32 = 26.0;
const PADDING: f32 = 18.0;
const VALUE: f32 = 18.0;
const NAME: f32 = 12.0;

#[derive(Default)]
pub(crate) struct Library {
    /// Whether it should be seen.
    pub open: bool,
    /// 0 is hidden, 1 completely visible.
    shown: f32,
    /// What it takes at the bottom of the window once it is visible.
    rect: Rect,
}

impl Library {
    /// Returns whether it still fades.
    pub fn update(&mut self, seconds: f64) -> bool {
        let goal = self.open as u32 as f32;
        let step = (seconds / FADING) as f32;
        self.shown += (goal - self.shown).clamp(-step, step);
        self.shown != goal
    }

    /// Opacity.
    pub fn shown(&self) -> f32 {
        ease(self.shown)
    }

    /// Where it was drawn in the last frame, or nothing.
    pub fn rect(&self) -> Rect {
        self.rect
    }

    /// How far something above the bottom has to move up to stay clear, if it reaches
    /// from `left` to `right`.
    pub fn lift(&self, [left, right]: [f32; 2], gap: f32) -> f32 {
        let beside = right <= self.rect.x || left >= self.rect.x + self.rect.w;
        if beside {
            0.0
        } else {
            (self.rect.h + gap) * self.shown()
        }
    }

    /// Draws it at the bottom of `area`, in the middle.
    pub fn draw(&mut self, ui: &mut Widgets, area: Rect, numbers: &Numbers) {
        self.rect = Rect::default();
        if self.shown == 0.0 || numbers.photos + numbers.videos == 0 {
            return;
        }
        let s = ui.scale;
        let items = items(numbers);
        let widths: Vec<f32> = items
            .iter()
            .map(|(value, name)| {
                let value = ui.text.styled_width(value, VALUE * s, Style::Bold);
                value.max(ui.text.width(name, NAME * s)).ceil()
            })
            .collect();
        let (gap, padding, height) = (GAP * s, PADDING * s, ROW * s);
        let rows = rows(&widths, gap, area.w - 2.0 * padding);
        let across = |row: &std::ops::Range<usize>| {
            let gaps = (row.len() - 1) as f32 * gap;
            widths[row.clone()].iter().sum::<f32>() + gaps
        };
        let widest = rows.iter().map(across).fold(0.0, f32::max);
        let width = (widest + 2.0 * padding).min(area.w);
        let rect = Rect::new(
            (area.x + (area.w - width) / 2.0).round(),
            area.y + area.h - rows.len() as f32 * height - 10.0 * s,
            width,
            rows.len() as f32 * height + 10.0 * s,
        );
        self.rect = rect;
        ui.shapes.effect(Effect {
            origin: rect.center(),
            scale: 1.0,
            opacity: self.shown(),
            turn: 0.0,
        });
        // Nothing can be done with it, so touching it reaches the photos.
        let inert = std::mem::replace(&mut ui.inert, true);
        ui.surface(rect, 12.0);
        let ink = ui.theme.ink;
        for (i, row) in rows.into_iter().enumerate() {
            let y = rect.y + 5.0 * s + i as f32 * height;
            let mut x = rect.center()[0] - across(&row) / 2.0;
            for item in row {
                let ((value, name), width) = (&items[item], widths[item]);
                let middle = x + width / 2.0;
                for (text, size, down, style, opacity) in [
                    (&**value, VALUE, 16.0, Style::Bold, 1.0),
                    (*name, NAME, 35.0, Style::Regular, 0.7),
                ] {
                    let wide = ui.text.styled_width(text, size * s, style);
                    let at = [middle - wide / 2.0, y + down * s];
                    let color = alpha(ink, opacity);
                    ui.text
                        .draw_styled(ui.shapes, text, at, size * s, color, style, false);
                }
                x += width + gap;
            }
        }
        ui.inert = inert;
        ui.shapes.effect(Effect::NONE);
    }
}

/// Values with their names. What everyone asks first comes first.
fn items(numbers: &Numbers) -> Vec<(String, &'static str)> {
    let mut out = vec![(count(numbers.photos), "Photos")];
    if numbers.videos > 0 {
        out.push((count(numbers.videos), "Videos"));
    }
    out.extend([
        (count(numbers.copies), "Duplicates"),
        (bytes(numbers.size), "Library size"),
        (bytes(numbers.copies_size), "In duplicates"),
        (count(numbers.devices.into()), "Devices"),
        (count(numbers.days.into()), "Days with photos"),
    ]);
    if let Some([first, last]) = numbers.years {
        let years = match first == last {
            true => first.to_string(),
            false => format!("{first} \u{2013} {last}"),
        };
        out.push((years, "Years"));
    }
    if numbers.rated > 0 {
        out.push((count(numbers.rated), "With stars"));
    }
    out
}

/// With commas between thousands.
fn count(number: u64) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// Divides items into as few rows as fit, and into rows of about the same length.
fn rows(widths: &[f32], gap: f32, room: f32) -> Vec<std::ops::Range<usize>> {
    let divide = |each: usize| -> Vec<std::ops::Range<usize>> {
        let starts = (0..widths.len()).step_by(each);
        starts.map(|i| i..(i + each).min(widths.len())).collect()
    };
    let fits = |row: &std::ops::Range<usize>| {
        widths[row.clone()].iter().sum::<f32>() + (row.len() - 1) as f32 * gap <= room
    };
    (1..=widths.len())
        .map(|count| divide(widths.len().div_ceil(count)))
        .find(|rows| rows.iter().all(fits))
        .unwrap_or_else(|| divide(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_easy_to_read() {
        let texts = [0, 999, 1000, 31_959, 1_234_567].map(count);
        assert_eq!(texts, ["0", "999", "1,000", "31,959", "1,234,567"]);
        let mut numbers = Numbers {
            photos: 12_345,
            size: 582 << 30,
            years: Some([2018, 2026]),
            ..Default::default()
        };
        let all = items(&numbers);
        assert_eq!(all.len(), 7);
        assert_eq!(all[0], ("12,345".into(), "Photos"));
        assert_eq!(all[2], ("582 GB".into(), "Library size"));
        assert_eq!(all[6], ("2018 \u{2013} 2026".into(), "Years"));
        numbers.years = Some([2026, 2026]);
        numbers.rated = 3;
        let all = items(&numbers);
        assert_eq!(
            all[6..],
            [("2026".into(), "Years"), ("3".into(), "With stars")]
        );
        numbers.videos = 2250;
        assert_eq!(items(&numbers)[1], ("2,250".into(), "Videos"));
    }

    #[test]
    fn narrow_windows_get_more_rows() {
        let widths = [50.0; 8];
        assert_eq!(rows(&widths, 10.0, 1000.0).len(), 1);
        assert_eq!(rows(&widths, 10.0, 300.0), [0..4, 4..8]);
        assert_eq!(rows(&widths, 10.0, 200.0), [0..3, 3..6, 6..8]);
        // It has to be somewhere.
        assert_eq!(rows(&widths, 10.0, 10.0).len(), 8);
    }
}
