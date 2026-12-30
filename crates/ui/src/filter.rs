//! Finds parts of a page, such as the settings, by words. Nobody has to list what there is: the
//! page is drawn as always, and each part without the words is taken away again. So whatever is
//! added to a page is found as well.

use crate::icons::Icon;
use crate::text::{erase_last, erase_word};
use crate::theme::alpha;
use crate::widgets::{Drawn, Id, Widgets};
use crate::Rect;

const LONGEST: usize = 80;

/// The text box for the words.
#[derive(Default)]
pub struct Filter {
    text: String,
    /// All of the text is selected, so that the next letter replaces it.
    all: bool,
    /// Keys go here.
    pub active: bool,
    /// The keyboard of the system is to be shown again.
    summon: bool,
}

impl Filter {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn typed(&mut self, text: &str) {
        self.active = true;
        if std::mem::take(&mut self.all) {
            self.text.clear();
        }
        let room = LONGEST.saturating_sub(self.text.chars().count());
        let letters = text.chars().filter(|c| !c.is_control());
        self.text.extend(letters.take(room));
    }

    pub fn erase(&mut self, word: bool) {
        match (std::mem::take(&mut self.all), word) {
            (true, _) => self.text.clear(),
            (_, true) => erase_word(&mut self.text),
            (_, false) => erase_last(&mut self.text),
        }
    }

    pub fn select(&mut self, all: bool) {
        self.all = all && !self.text.is_empty();
    }

    /// In small letters. Without any, everything is shown.
    pub fn words(&self) -> Vec<String> {
        let words = self.text.split_whitespace();
        words.map(str::to_lowercase).collect()
    }

    pub fn take_summon(&mut self) -> bool {
        std::mem::take(&mut self.summon)
    }

    pub fn draw(&mut self, ui: &mut Widgets, [field, empty]: [Id; 2], rect: Rect, hint: &str) {
        let (s, theme) = (ui.scale, ui.theme);
        let empties = Rect::new(rect.x + rect.w - rect.h, rect.y, rect.h, rect.h);
        let mut tapped = rect;
        if !self.text.is_empty() {
            tapped.w -= rect.h;
        }
        if ui.target(field, tapped).0 {
            self.summon = self.active;
            self.active = true;
            self.all = false;
        }
        let line = if self.active { 1.5 * s } else { s.max(1.0) };
        let edge = match self.active {
            true => theme.accent,
            false => alpha(theme.ink, 0.3),
        };
        let back = alpha(theme.ink, 0.06);
        ui.shapes.bordered(rect, 10.0 * s, back, line, edge);
        let (size, middle, left) = (16.0 * s, rect.center()[1], rect.x + 12.0 * s);
        let room = tapped.x + tapped.w - left - 8.0 * s;
        // The end stays visible, because that is where letters are added.
        let shown = ui.text.last_part(&self.text, size, room);
        let end = ui.text.width(shown, size);
        if shown.is_empty() {
            ui.label(hint, left + 4.0 * s, middle, room, 15.0, 0.5);
        }
        if self.all {
            let back = Rect::new(left - 3.0 * s, middle - 13.0 * s, end + 6.0 * s, 26.0 * s);
            ui.shapes.rounded(back, 4.0 * s, alpha(theme.accent, 0.35));
        }
        ui.text
            .draw(ui.shapes, shown, left, middle, size, theme.ink);
        if self.active {
            let line = Rect::new(left + end + s, middle - 10.0 * s, 2.0 * s, 20.0 * s);
            ui.shapes.rounded(line, s, theme.accent);
        }
        if !self.text.is_empty() {
            let button = ui.called("Clear the search");
            if button.plain_button(empty, empties, Icon::Close) {
                self.clear();
            }
        }
    }
}

/// The parts of a page while it is drawn from top to bottom.
pub struct Parts {
    words: Vec<String>,
    begin: Option<(Drawn, f32)>,
    /// How many are shown.
    pub shown: usize,
}

impl Parts {
    pub fn new(ui: &mut Widgets, words: Vec<String>) -> Self {
        ui.look_for(words.clone());
        Self {
            words,
            begin: None,
            shown: 0,
        }
    }

    /// Another part begins here. The one before goes away if it does not have all words.
    pub fn next(&mut self, ui: &mut Widgets, y: &mut f32) {
        self.end(ui, y);
        self.begin = Some((ui.drawn(), *y));
    }

    pub fn end(&mut self, ui: &mut Widgets, y: &mut f32) {
        let Some((before, top)) = self.begin.take() else {
            return;
        };
        let texts = ui.texts_since(&before).to_lowercase();
        if self.words.iter().all(|word| texts.contains(word)) {
            self.shown += 1;
        } else {
            ui.back_to(&before);
            *y = top;
        }
    }
}
