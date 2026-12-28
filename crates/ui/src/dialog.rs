//! Tells the user something and asks how to go on. All questions of the app are made of
//! this: a title, some texts, switches, and buttons of which each has an answer. It fades
//! in and out like everything else that comes and goes.

use crate::appear::Fade;
use crate::icons::Icon;
use crate::picker::Answer;
use crate::prompts::{Prompt, Skip};
use crate::shape::Effect;
use crate::widgets::{Id, Widgets, TARGET};
use crate::Rect;

/// Logical pixels.
const WIDTH: f32 = 440.0;
const PADDING: f32 = 12.0;
const GAP: f32 = 6.0;
const LINE: f32 = 20.0;
const TEXT: f32 = 14.0;
/// Lines of one text. Longer ones end with dots.
const MOST_LINES: usize = 6;
/// Seconds to appear.
const OPENING: f64 = 0.2;
/// Seconds that a button is held down for something that cannot be undone.
pub const HOLD: f64 = 5.0;
/// How dark it gets behind it.
const VEIL: f32 = 0.35;

const CLOSE: Id = crate::widgets::Id(3000);
/// Two boxes below the buttons.
const SKIP: Id = crate::widgets::Id(3005);
const BUTTONS: Id = crate::widgets::Id(3010);
const SWITCHES: Id = crate::widgets::Id(3030);

/// One of the ways to go on.
#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    pub label: String,
    pub answer: Answer,
    /// It cannot be pressed now. A text of the dialog should say why.
    pub blocked: bool,
    /// It has to be held down for [`HOLD`] seconds.
    pub held: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Switch {
    pub label: String,
    pub note: String,
    pub on: bool,
}

/// What a dialog shows. There is always a button that changes nothing.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub title: String,
    pub texts: Vec<String>,
    /// Stands out, for example why something is not possible.
    pub warning: Option<String>,
    pub switches: Vec<Switch>,
    /// The first one changes nothing, and Enter alone presses it.
    buttons: Vec<Button>,
    /// If the user can switch the question off.
    pub prompt: Option<Prompt>,
}

impl Ask {
    /// `cancel` is the button that changes nothing, such as "Cancel" or "Keep".
    pub fn new(title: &str, cancel: &str) -> Self {
        let ask = Self {
            title: title.into(),
            texts: Vec::new(),
            warning: None,
            switches: Vec::new(),
            buttons: Vec::new(),
            prompt: None,
        };
        ask.button(cancel, Answer::Nothing)
    }

    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.texts.push(text.into());
        self
    }

    pub fn switch(mut self, label: &str, note: &str, on: bool) -> Self {
        self.switches.push(Switch {
            label: label.into(),
            note: note.into(),
            on,
        });
        self
    }

    pub fn button(mut self, label: &str, answer: Answer) -> Self {
        self.buttons.push(Button {
            label: label.into(),
            answer,
            blocked: false,
            held: false,
        });
        self
    }

    /// The last button has to be held down.
    pub fn hold(mut self) -> Self {
        if let Some(button) = self.buttons[1..].last_mut() {
            button.held = true;
        }
        self
    }

    /// What happens if the user does not want to be asked.
    pub fn usual(&self) -> Answer {
        let last = self.buttons.last();
        last.map_or(Answer::Nothing, |button| button.answer.clone())
    }

    /// The last button cannot be pressed, for this reason. The first one always can.
    pub fn blocked(mut self, why: Option<String>) -> Self {
        if let Some(button) = self.buttons[1..].last_mut() {
            button.blocked = why.is_some();
        }
        self.warning = why;
        self
    }

    /// Something to know that does not stand in the way.
    pub fn warn(mut self, text: Option<String>) -> Self {
        self.warning = self.warning.or(text);
        self
    }

    pub fn unless(mut self, prompt: Prompt) -> Self {
        self.prompt = Some(prompt);
        self
    }
}

pub struct Dialog {
    ask: Ask,
    selected: usize,
    /// Ticked below the buttons.
    skip: Option<Skip>,
    fade: Fade,
    /// How long a button is held down already.
    held: f64,
    /// It is held by a pointer, or was started with a key and goes on until another one.
    holding: bool,
    keyed: bool,
}

impl Dialog {
    pub fn new(ask: Ask) -> Self {
        Self {
            ask,
            selected: 0,
            skip: None,
            fade: Fade::new(OPENING),
            held: 0.0,
            holding: false,
            keyed: false,
        }
    }

    /// Something that it tells has changed. What the user has switched stays.
    pub fn renew(&mut self, mut ask: Ask) {
        for (new, old) in ask.switches.iter_mut().zip(&self.ask.switches) {
            new.on = old.on;
        }
        self.ask = ask;
        if self.button().is_none() {
            self.selected = 0;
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

    /// Returns whether it is still moving.
    pub fn update(&mut self, seconds: f64) -> bool {
        let counts = self.is_open() && (self.holding || self.keyed);
        self.held = if counts { self.held + seconds } else { 0.0 };
        self.fade.update(seconds) || counts
    }

    /// Starts to hold the button that has to be, for those who use keys. Returns whether there
    /// is one that is chosen. Every other key lets go of it.
    pub fn hold(&mut self, start: bool) -> bool {
        let held = self.button().is_some_and(|button| button.held);
        self.keyed = start && held;
        held
    }

    /// The same for the button that has the focus.
    pub fn select_focused(&mut self, id: Option<Id>) {
        let index = id.and_then(|id| id.0.checked_sub(BUTTONS.0));
        let index = index.map(|index| index as usize);
        if let Some(index) = index.filter(|index| *index < self.ask.buttons.len()) {
            self.selected = index;
        }
    }

    /// What was ticked below the buttons.
    pub fn take_skip(&mut self) -> Option<(Prompt, Skip)> {
        self.ask.prompt.zip(self.skip.take())
    }

    /// Whether one of the buttons has such an answer.
    pub fn offers(&self, answer: impl Fn(&Answer) -> bool) -> bool {
        self.ask.buttons.iter().any(|button| answer(&button.answer))
    }

    pub fn switches(&self) -> Vec<bool> {
        self.ask.switches.iter().map(|switch| switch.on).collect()
    }

    fn button(&self) -> Option<&Button> {
        let button = self.ask.buttons.get(self.selected)?;
        (!button.blocked).then_some(button)
    }

    /// Moves the selection to the next button that can be pressed.
    pub fn select(&mut self, down: bool) {
        let count = self.ask.buttons.len().max(1);
        let step = if down { 1 } else { count - 1 };
        for _ in 0..count {
            self.selected = (self.selected + step) % count;
            if self.button().is_some() {
                break;
            }
        }
    }

    /// What the Enter key stands for.
    pub fn answer(&self) -> Option<Answer> {
        self.button().map(|button| button.answer.clone())
    }

    /// Returns what was chosen by tapping. `window` is all of it, and `inside` the part
    /// that nothing covers.
    pub fn draw(&mut self, ui: &mut Widgets, window: Rect, inside: Rect) -> Option<Answer> {
        let shown = self.fade.shown();
        ui.inert = !self.fade.is_open();
        ui.veil(window, VEIL * shown);
        // All of it has to be there, so it gets smaller in a tiny window.
        let whole = ui.scale;
        let (mut width, mut lines) = self.layout(ui, inside);
        let height = self.height(&lines) * ui.scale;
        if height > inside.h {
            ui.scale *= (inside.h / height).max(0.05);
            (width, lines) = self.layout(ui, inside);
            // Narrower text can need more lines.
            ui.scale *= (inside.h / (self.height(&lines) * ui.scale)).min(1.0);
        }
        let s = ui.scale;
        let (gap, row, padding) = (GAP * s, TARGET * s, PADDING * s);
        let height = self.height(&lines) * s;
        let area = Rect::new(
            inside.x + (inside.w - width) / 2.0,
            inside.y + ((inside.h - height) * 0.3).max(0.0),
            width,
            height,
        );
        ui.shapes.effect(Effect {
            origin: [area.x + width / 2.0, area.y],
            scale: 0.9 + 0.1 * shown,
            opacity: shown,
            turn: 0.0,
        });
        // Nothing shines through, or it could not be read well.
        let color = ui.theme.surface;
        ui.shapes.rounded(area, 16.0 * s, color);
        ui.surface(area, 16.0);
        let (left, inner) = (area.x + padding, width - 2.0 * padding);
        let mut y = area.y + padding / 2.0;
        ui.label(&self.ask.title, left, y + row / 2.0, inner - row, 16.0, 1.0);
        let close = Rect::new(area.x + width - padding / 2.0 - row, y, row, row);
        if ui.icon_button(CLOSE, close, Icon::Close) {
            self.close();
        }
        y += row;
        for (line, strong) in &lines {
            if let Some(line) = line {
                let middle = y + LINE * s / 2.0;
                match strong {
                    true => {
                        let color = ui.theme.caution;
                        ui.text.draw(ui.shapes, line, left, middle, TEXT * s, color);
                    }
                    false => ui.label(line, left, middle, inner + s, TEXT, 0.9),
                }
                y += LINE * s;
            } else {
                y += gap;
            }
        }
        y += gap;
        for (i, switch) in self.ask.switches.iter_mut().enumerate() {
            let rect = Rect::new(left, y, inner, row);
            if ui.toggle(
                SWITCHES + i as u64,
                rect,
                &switch.label,
                &switch.note,
                switch.on,
            ) {
                switch.on = !switch.on;
            }
            y += row + gap;
        }
        let mut answer = None;
        self.holding = false;
        for (i, button) in self.ask.buttons.iter().enumerate() {
            let rect = Rect::new(left, y, inner, row);
            if button.held {
                let id = BUTTONS + i as u64;
                self.holding = ui.interaction.pressed == Some(id);
                let share = (self.held / HOLD).min(1.0);
                let label = match share > 0.0 {
                    true => format!("{:.1} of {HOLD:.0} seconds", self.held.min(HOLD)),
                    false => format!("{}: hold for {HOLD:.0} seconds", button.label),
                };
                ui.held_button(id, rect, &label, share as f32, i == self.selected);
                if share == 1.0 {
                    answer = Some(button.answer.clone());
                }
            } else if button.blocked {
                ui.blocked_button(rect, &button.label);
            } else if ui.button(
                BUTTONS + i as u64,
                rect,
                None,
                &button.label,
                i == self.selected,
            ) {
                answer = Some(button.answer.clone());
            }
            y += row + gap;
        }
        if self.ask.prompt.is_some() {
            let texts = ["Don't show again this session", "Don't ever show again"];
            for (i, skip) in [Skip::Session, Skip::Ever].into_iter().enumerate() {
                let rect = Rect::new(left, y, inner, row);
                let on = self.skip == Some(skip);
                if ui.checkbox(SKIP + i as u64, rect, texts[i], on) {
                    self.skip = (!on).then_some(skip);
                }
                y += row;
            }
        }
        ui.shapes.effect(Effect::NONE);
        ui.inert = false;
        ui.scale = whole;
        answer
    }

    /// The width in physical pixels, and the lines of all texts: `None` is a gap, and
    /// `true` is for the warning.
    fn layout(&self, ui: &mut Widgets, inside: Rect) -> (f32, Vec<(Option<String>, bool)>) {
        let s = ui.scale;
        let width = (WIDTH * s).min(inside.w - PADDING * s);
        let inner = (width - 2.0 * PADDING * s).max(1.0);
        let mut out = Vec::new();
        let texts = self.ask.texts.iter().map(|text| (text, false));
        let warning = self.ask.warning.iter().map(|text| (text, true));
        for (text, strong) in texts.chain(warning).filter(|(text, _)| !text.is_empty()) {
            if !out.is_empty() {
                out.push((None, false));
            }
            let lines = ui.text.wrapped(text, TEXT * s, inner, MOST_LINES);
            out.extend(lines.into_iter().map(|line| (Some(line), strong)));
        }
        (width, out)
    }

    /// In logical pixels.
    fn height(&self, lines: &[(Option<String>, bool)]) -> f32 {
        let of_line = |(line, _): &(Option<String>, bool)| if line.is_some() { LINE } else { GAP };
        let texts: f32 = lines.iter().map(of_line).sum();
        let rows = (self.ask.switches.len() + self.ask.buttons.len()) as f32;
        let boxes = if self.ask.prompt.is_some() {
            2.0 * TARGET
        } else {
            0.0
        };
        PADDING / 2.0 + TARGET + texts + GAP + rows * (TARGET + GAP) + boxes + PADDING - GAP
    }
}

/// Darker behind a dialog, and nothing there can be reached.
impl Widgets<'_> {
    pub(crate) fn veil(&mut self, window: Rect, strength: f32) {
        self.shapes.rounded(window, 0.0, self.theme.veil(strength));
        self.block(window);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dialog(blocked: Option<&str>) -> Dialog {
        let ask = Ask::new("Title", "No")
            .switch("One", "", false)
            .button("Yes", Answer::Delete(1))
            .blocked(blocked.map(str::to_owned));
        Dialog::new(ask)
    }

    #[test]
    fn a_button_is_held_with_a_key_until_another_one() {
        let ask = Ask::new("Title", "No")
            .button("Yes", Answer::Delete(1))
            .hold();
        let mut dialog = Dialog::new(ask);
        assert!(!dialog.hold(true), "the one that changes nothing is chosen");
        dialog.select(true);
        assert!(dialog.hold(true));
        assert!(dialog.update(HOLD - 1.0) && dialog.held > HOLD - 1.1);
        dialog.hold(false);
        dialog.update(0.1);
        assert_eq!(dialog.held, 0.0, "it begins anew");
    }

    #[test]
    fn enter_alone_changes_nothing() {
        let mut dialog = dialog(None);
        assert_eq!(dialog.answer(), Some(Answer::Nothing));
        dialog.select(true);
        assert_eq!(dialog.answer(), Some(Answer::Delete(1)));
    }

    #[test]
    fn a_blocked_button_cannot_be_chosen() {
        let mut dialog = dialog(Some("The disk is full"));
        dialog.select(true);
        assert_eq!(dialog.answer(), Some(Answer::Nothing));
        // While it is chosen, it gets blocked.
        let mut dialog = self::dialog(None);
        dialog.select(true);
        dialog.ask.switches[0].on = true;
        dialog.renew(self::dialog(Some("The disk is full")).ask);
        assert_eq!(dialog.answer(), Some(Answer::Nothing));
        assert_eq!(dialog.switches(), [true], "the choice of the user stays");
    }
}
