//! All shortcuts, on a panel that slides in from the left.

use crate::appear::Drawer;
use crate::icons::Icon;
use crate::theme::alpha;
use crate::widgets::{Id, Widgets, TARGET};
use crate::Rect;

/// Logical pixels.
const WIDTH: f32 = 400.0;
const PADDING: f32 = 20.0;
const GAP: f32 = 8.0;
const ROW: f32 = 34.0;
const CLOSE: Id = crate::widgets::Id(1111);

type Rows = &'static [(&'static [&'static str], &'static str)];

/// What `key` and `tab_key` in the app's `window.rs` know, and what the mouse does.
pub const SHORTCUTS: [(&str, Rows); 11] = [
    (
        "Look around",
        &[
            (&["Wheel", "+", "-", "Ctrl +", "Ctrl -"], "Zoom"),
            (&["Ctrl 0"], "Fill the window with a photo"),
            (&["Drag", "Arrows"], "Move"),
            (&["Home"], "Show everything"),
            (&["V"], "Grid or cloud"),
            (&["H"], "Colors of labels or groups"),
            (&["Alt drag"], "Turn the view, as two fingers do"),
            (&["Esc"], "Back out, close what is open"),
            (&["F", "F11"], "Full screen"),
        ],
    ),
    (
        "Find",
        &[
            (&["~", "/", "Ctrl F"], "Search, filter and group"),
            (&["T"], "Bar with all months, or none"),
            (&["←", "→"], "Another month, with Tab on the bar"),
            (&["+", "-"], "More or fewer months there"),
            (&["D"], "Find duplicates"),
        ],
    ),
    (
        "Photos",
        &[
            (&["Click"], "Select a photo"),
            (
                &["Double click"],
                "Enlarge it, and again to fill the window",
            ),
            (&["Enter"], "Open it in the whole window"),
            (&["←", "→"], "Next photo while one is open"),
            (&["Right click", "M"], "Menu"),
            (
                &["Middle drag"],
                "Move the view, also while you choose photos",
            ),
            (&["0 to 5"], "Stars"),
            (&["6 to 9"], "Color"),
            (&["P"], "Pick, and on to the next one"),
            (&["X"], "Reject, and on to the next one"),
            (&["E"], "3D picture: left, right, 3D"),
            (&["Shift ←", "Shift →"], "Tilt it in 3D"),
            (&["Space"], "Play or pause a video"),
            (&["K"], "Tags"),
            (&["G"], "Add to a group, with Ctrl to several"),
            (&["F2"], "Rename a group you made"),
        ],
    ),
    (
        "Many photos",
        &[
            (&["S"], "Choose photos by drawing or clicking, or stop"),
            (&["Ctrl click"], "Choose one more, or not"),
            (&["Shift click"], "Choose all from the last one to this one"),
            (&["Shift drag"], "Add photos"),
            (&["Ctrl drag"], "Take photos away"),
            (&["Ctrl A"], "Choose all, also of a text"),
            (&["Ctrl Shift I"], "Choose the others instead"),
            (&["Esc"], "Choose none"),
        ],
    ),
    (
        "Change photos",
        &[
            (&["R", "Shift R"], "Turn right, or left"),
            (&["C"], "Crop, straighten, colors"),
            (&["Space"], "Before and after, while you change one"),
            (&["B"], "The original of a changed photo, and back"),
            (&["Enter", "Esc"], "Done, or cancel"),
            (&["Ctrl C"], "Copy the file, to paste it elsewhere"),
            (&["Ctrl Shift C"], "Copy it as a JPEG file"),
            (&["Ctrl V"], "Paste the changes copied in the menu"),
        ],
    ),
    (
        "Sort photos",
        &[
            (&["F8", "Q"], "Go through the photos, or all chosen ones"),
            (&["P", "↑"], "Pick, and on to the next"),
            (&["X", "↓"], "Reject, and on to the next"),
            (
                &["1", "–", "5"],
                "Stars, or into the group with this number",
            ),
            (&["Tab"], "To the buttons, such as from stars to groups"),
            (&["G"], "Into another group"),
            (&["←", "→"], "Another photo"),
            (&["Enter"], "Its real pixels, or all of it"),
            (&["Ctrl Z"], "Undo, and back to that photo"),
        ],
    ),
    (
        "Map",
        &[
            (&["F6", "W"], "Show where the photos were taken"),
            (&["←", "→"], "Another place"),
            (&["Enter"], "Show its photos"),
            (&["+", "-"], "Closer, or further away"),
            (&["Home"], "All places"),
            (&["Esc"], "Back"),
        ],
    ),
    (
        "Slideshow",
        &[
            (
                &["F5", "A"],
                "Begin, with the chosen photo or all chosen ones",
            ),
            (&["Space"], "Pause, and go on"),
            (&["←", "→"], "Another photo"),
            (&["F11"], "Full screen"),
            (&["Esc"], "End it"),
        ],
    ),
    (
        "Possible duplicates",
        &[
            (&["↑"], "The same picture"),
            (&["↓"], "Different pictures"),
            (&["←", "→"], "Another pair"),
            (&["Esc"], "Close it"),
        ],
    ),
    (
        "Remove duplicates",
        &[
            (&["←", "→"], "Another picture"),
            (&["1 to 9"], "Whether a file stays"),
            (&["Enter"], "The others can go, and on to the next one"),
            (&["Del"], "Move them, after a question"),
            (&["Esc"], "Close it"),
        ],
    ),
    (
        "Program",
        &[
            (&["F1"], "This list"),
            (&["Tab", "Shift Tab"], "Next control, Enter presses it"),
            (&["Ctrl Z"], "Undo"),
            (&["Ctrl Y"], "Redo"),
            (&[","], "Settings"),
            (&["Ctrl I"], "Import a folder"),
            (&["O"], "Show a folder where it is"),
            (&["F7"], "People, with Facial Recognition"),
            (&["F9"], "All groups"),
            (&["J"], "Trips"),
            (&["Ctrl R"], "Look for new and changed files"),
            (&["Ctrl Tab"], "Next tab"),
            (&["Ctrl W"], "Close the tab"),
            (&["F3"], "Debug overlay"),
            (&["F4"], "A random photo"),
            (&["Shift F4"], "Back to the random photo before"),
            (&["Shift F3"], "Record the speed, and save it"),
        ],
    ),
];

#[derive(Default)]
pub struct Help {
    pub drawer: Drawer,
    /// Parts of the window that the system covers: left, top, right, bottom.
    pub insets: [f32; 4],
    /// Other screens are beside it, which it leaves free.
    pub apart: bool,
}

impl Help {
    pub fn is_open(&self) -> bool {
        self.drawer.open
    }

    pub fn rect(&self, [w, h]: [f32; 2], scale: f32) -> Rect {
        if self.apart {
            let width = WIDTH * scale;
            let x = self.insets[0] + width * (self.drawer.shown() - 1.0);
            return Rect::new(x, 0.0, width, h);
        }
        let width = (WIDTH * scale + self.insets[0]).min(w);
        Rect::new(width * (self.drawer.shown() - 1.0), 0.0, width, h)
    }

    pub fn draw(&mut self, ui: &mut Widgets, window: [f32; 2]) {
        let s = ui.scale;
        let panel = self.rect(window, s);
        ui.surface(panel, 0.0);
        let [beside, above, _, below] = self.insets;
        let beside = if self.apart { 0.0 } else { beside };
        let (gap, target) = (GAP * s, TARGET * s);
        let left = panel.x + beside + PADDING * s;
        let width = panel.w - beside - 2.0 * PADDING * s;
        let middle = above + gap + target / 2.0;
        ui.label("Shortcuts", left, middle, width, 20.0, 1.0);
        let close = Rect::new(left + width - target, above + gap, target, target);
        // Not while it slides in, when it would be outside the window.
        if close.x >= 0.0 && ui.icon_button(CLOSE, close, Icon::Close) {
            self.drawer.open = false;
        }

        let top = above + target + 2.0 * gap;
        ui.clip(Some(Rect::new(panel.x, top, panel.w, window[1] - top)));
        let mut y = self.drawer.start(top);
        for (heading, rows) in SHORTCUTS {
            y += 10.0 * s;
            ui.label(heading, left, y + 10.0 * s, width, 13.0, 0.7);
            y += 26.0 * s;
            for (keys, what) in rows {
                let middle = y + ROW * s / 2.0;
                let mut x = left;
                for key in *keys {
                    let wide = ui.text.width(key, 13.0 * s) + 16.0 * s;
                    let cap = Rect::new(x, middle - 12.0 * s, wide.max(26.0 * s), 24.0 * s);
                    let (fill, line) = (alpha(ui.theme.ink, 0.1), alpha(ui.theme.ink, 0.3));
                    ui.shapes.bordered(cap, 6.0 * s, fill, s.max(1.0), line);
                    let inside = (cap.w - wide) / 2.0 + 8.0 * s;
                    ui.label(key, x + inside, middle, wide, 13.0, 1.0);
                    x += cap.w + 5.0 * s;
                }
                // Below each other, whatever the keys are, as far as they allow it.
                let at = (left + 150.0 * s).max(x + 5.0 * s);
                let room = (left + width - at).max(1.0);
                if ui.text.width(what, 14.0 * s) > room {
                    // On a line of its own in a narrow window.
                    y += 0.8 * ROW * s;
                    ui.label(what, left, middle + 0.8 * ROW * s, width, 14.0, 0.95);
                } else {
                    ui.label(what, at, middle, room, 14.0, 0.95);
                }
                y += ROW * s;
            }
        }
        y += 2.0 * gap + below;
        self.drawer.end(y, window[1]);
        ui.clip(None);
    }
}
