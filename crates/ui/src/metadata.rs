//! "Edit metadata": everything that the user can say about photos, in one window. Each
//! line shows what one or all of them have, and a tap on it asks for something else with
//! the same picker as everywhere. What differs between the photos is said to.

use std::collections::{BTreeSet, HashMap};

use memories_engine::{fields, PhotoId, Snapshot};

use crate::appear::Fade;
use crate::icons::Icon;
use crate::shape::Effect;
use crate::text::Style;
use crate::theme::alpha;
use crate::widgets::{Id, Widgets, TARGET};
use crate::Rect;

/// Logical pixels.
const WIDTH: f32 = 440.0;
const PADDING: f32 = 12.0;
const GAP: f32 = 6.0;
const ROW: f32 = 56.0;
/// Seconds to appear.
const OPENING: f64 = 0.2;
/// How dark it gets behind it.
const VEIL: f32 = 0.35;
const VARIES: &str = "Varies within selection…";

pub const CLOSE: Id = crate::widgets::Id(3300);
/// One for each of [`Line::ALL`].
const LINES: Id = crate::widgets::Id(3301);

/// What the user can say about photos.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Taken,
    Place,
    Device,
    Lens,
    Status,
    Note,
    Keywords,
}

impl Line {
    const ALL: [Line; 7] = [
        Self::Taken,
        Self::Place,
        Self::Device,
        Self::Lens,
        Self::Status,
        Self::Note,
        Self::Keywords,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Taken => "Date taken",
            Self::Place => "Place",
            Self::Device => "Device",
            Self::Lens => "Lens",
            Self::Status => "Status",
            Self::Note => "Note",
            Self::Keywords => "Tags",
        }
    }
}

/// What all the photos have in one line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shown {
    Same(String),
    /// None of them has anything.
    Nothing,
    Varies,
}

/// The same text if all photos give it, and nothing if none gives one.
fn uniform(mut all: impl Iterator<Item = Option<String>>) -> Shown {
    let Some(first) = all.next() else {
        return Shown::Nothing;
    };
    match all.all(|next| next == first) {
        false => Shown::Varies,
        true => first.map_or(Shown::Nothing, Shown::Same),
    }
}

/// The values of a field that each of the photos has, by their names.
fn values_of(snapshot: &Snapshot, photos: &[PhotoId], field: u32) -> HashMap<PhotoId, Vec<u32>> {
    let mut of: HashMap<PhotoId, Vec<u32>> = photos.iter().map(|p| (*p, Vec::new())).collect();
    for value in snapshot.fields.values_of(field) {
        for photo in value.photos.iter() {
            if let Some(own) = of.get_mut(photo) {
                own.push(value.id);
            }
        }
    }
    of
}

/// What the photos have of a field, by the names of its values.
fn of_field(snapshot: &Snapshot, photos: &[PhotoId], field: Option<u32>) -> Shown {
    let Some(field) = field else {
        return Shown::Nothing;
    };
    let of = values_of(snapshot, photos, field);
    let name = |id: &u32| snapshot.fields.value(*id).map(|v| v.name.as_str());
    uniform(photos.iter().map(|photo| {
        let names: BTreeSet<&str> = of[photo].iter().filter_map(name).collect();
        let names: Vec<&str> = names.into_iter().collect();
        (!names.is_empty()).then(|| names.join(", "))
    }))
}

fn shown(snapshot: &Snapshot, photos: &[PhotoId], line: Line) -> Shown {
    let known = &snapshot.photos;
    let rows = || photos.iter().filter_map(|photo| known.position(*photo));
    let by_name = |name: &str| {
        let mut all = snapshot.fields.fields.iter();
        all.find(|field| field.name == name).map(|field| field.id)
    };
    match line {
        Line::Taken => uniform(rows().map(|row| {
            let taken = known.taken[row];
            (taken != memories_engine::NO_DATE).then(|| memories_engine::time_text(taken))
        })),
        Line::Place => uniform(rows().map(|row| place_of(known, row))),
        Line::Device => {
            // The name that the user has given says more than that of the model.
            let field = by_name(fields::DEVICE_NAME);
            let given = field.map(|field| values_of(snapshot, photos, field));
            uniform(photos.iter().filter_map(|photo| {
                let row = known.position(*photo)?;
                let own = given.as_ref().and_then(|of| of[photo].first());
                let own = own.and_then(|id| snapshot.fields.value(*id));
                let name = own.map(|value| value.name.as_str());
                let model = || snapshot.device_name(known.device[row]);
                Some(name.or_else(model).map(str::to_owned))
            }))
        }
        Line::Lens => uniform(rows().map(|row| {
            let lens = snapshot.lenses.iter().find(|l| l.id == known.lens[row]);
            lens.map(|lens| lens.name.clone())
        })),
        Line::Status => of_field(snapshot, photos, snapshot.fields.status()),
        Line::Note => uniform(
            photos
                .iter()
                .map(|photo| known.notes.get(photo).map(|note| note.to_string())),
        ),
        Line::Keywords => of_field(snapshot, photos, snapshot.fields.keywords()),
    }
}

/// The town, or what is guessed.
pub fn place_of(photos: &memories_engine::Columns, row: usize) -> Option<String> {
    use memories_engine::{place_name, Finest};
    let at = photos.location[row];
    match photos.guessed.get(&photos.id[row]) {
        Some(finest) => Some(format!("Probably {}", place_name(at, *finest)?)),
        None => place_name(at, Finest::City),
    }
}

fn text_of(shown: &Shown) -> &str {
    match shown {
        Shown::Same(value) => value,
        Shown::Nothing => "None",
        Shown::Varies => VARIES,
    }
}

pub struct Metadata {
    /// The one that the menu was opened on, which stands for all of them.
    pub photo: PhotoId,
    photos: Vec<PhotoId>,
    /// What the lines were read from, to read them again only after a change.
    read: Option<u64>,
    lines: Vec<Shown>,
    fade: Fade,
}

impl Metadata {
    pub fn new(photo: PhotoId, photos: Vec<PhotoId>) -> Self {
        Self {
            photo,
            photos,
            read: None,
            lines: Vec::new(),
            fade: Fade::new(OPENING),
        }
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

    pub fn update(&mut self, seconds: f64) -> bool {
        self.fade.update(seconds)
    }

    /// For tests: what the lines show, in their order.
    pub fn texts(&self) -> Vec<&str> {
        self.lines.iter().map(text_of).collect()
    }

    /// Returns the line that was pressed.
    pub fn draw(
        &mut self,
        ui: &mut Widgets,
        window: Rect,
        inside: Rect,
        snapshot: &Snapshot,
    ) -> Option<Line> {
        if self.read != Some(snapshot.version) {
            let lines = Line::ALL.map(|line| shown(snapshot, &self.photos, line));
            self.lines = lines.into();
            self.read = Some(snapshot.version);
        }
        let visible = self.fade.shown();
        ui.inert = !self.fade.is_open();
        ui.veil(window, VEIL * visible);
        // All of it has to be there, so it gets smaller in a tiny window.
        let whole = ui.scale;
        let height = 2.0 * PADDING + TARGET + Line::ALL.len() as f32 * (ROW + GAP);
        ui.scale *= (inside.h / (height * ui.scale)).min(1.0);
        let s = ui.scale;
        let (gap, row, padding) = (GAP * s, TARGET * s, PADDING * s);
        let (width, height) = ((WIDTH * s).min(inside.w), height * s);
        let area = Rect::new(
            inside.x + (inside.w - width) / 2.0,
            inside.y + ((inside.h - height) * 0.3).max(0.0),
            width,
            height,
        );
        ui.shapes.effect(Effect {
            origin: [area.x + width / 2.0, area.y],
            scale: 0.9 + 0.1 * visible,
            opacity: visible,
            turn: 0.0,
        });
        let color = ui.theme.surface;
        ui.shapes.rounded(area, 16.0 * s, color);
        ui.surface(area, 16.0);
        let (left, inner) = (area.x + padding, width - 2.0 * padding);
        let mut y = area.y + padding;
        let title = match self.photos.len() {
            1 => "Edit metadata".to_owned(),
            count => format!("Edit metadata of {count} photos"),
        };
        ui.label(&title, left, y + row / 2.0, inner - row, 16.0, 1.0);
        let close = Rect::new(area.x + width - padding / 2.0 - row, y, row, row);
        if ui.icon_button(CLOSE, close, Icon::Close) {
            self.close();
        }
        y += row + gap;
        let mut pressed = None;
        for (i, (line, value)) in Line::ALL.iter().zip(&self.lines).enumerate() {
            let rect = Rect::new(left, y, inner, ROW * s);
            let id = LINES + i as u64;
            if ui.called(line.name()).choice(id, rect, "", "") {
                pressed = Some(*line);
            }
            let (x, middle) = (rect.x + 14.0 * s, rect.center()[1]);
            let wide = rect.w - 28.0 * s;
            ui.label(line.name(), x, middle - 11.0 * s, wide, 12.0, 0.7);
            let size = 15.0 * s;
            let (style, ink) = match value {
                Shown::Same(_) => (None, 1.0),
                Shown::Nothing => (None, 0.45),
                Shown::Varies => (Some(Style::Italic), 0.55),
            };
            // A note can have several lines.
            let one_line = text_of(value)
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let text = ui.text.fitted(&one_line, size, wide);
            let at = [x, middle + 9.0 * s];
            let color = alpha(ui.theme.ink, ink);
            match style {
                Some(style) => ui
                    .text
                    .draw_styled(ui.shapes, &text, at, size, color, style, false),
                None => ui.text.draw(ui.shapes, &text, at[0], at[1], size, color),
            }
            y += ROW * s + gap;
        }
        ui.shapes.effect(Effect::NONE);
        ui.scale = whole;
        ui.inert = false;
        pressed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_differs_is_told_from_what_is_the_same_or_missing() {
        let of = |all: &[Option<&str>]| uniform(all.iter().map(|one| one.map(str::to_owned)));
        assert_eq!(of(&[Some("a"), Some("a")]), Shown::Same("a".into()));
        assert_eq!(of(&[Some("a"), Some("b")]), Shown::Varies);
        assert_eq!(of(&[Some("a"), None]), Shown::Varies);
        assert_eq!(of(&[None, None]), Shown::Nothing);
    }
}
