//! How things come and go: dialogs and menus that fade, and panels at the side of the
//! window.

/// Fast at first, then settling gently.
pub fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// Something that appears when it is made, and stays until it has faded out.
pub struct Fade {
    /// 0 is hidden, 1 completely there.
    shown: f32,
    closing: bool,
    /// Seconds to appear.
    opening: f64,
}

/// Seconds to disappear.
const CLOSING: f64 = 0.13;

impl Fade {
    pub fn new(opening: f64) -> Self {
        Self {
            shown: 0.0,
            closing: false,
            opening,
        }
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
            (1.0, seconds / self.opening)
        };
        self.shown = (self.shown + step as f32).clamp(0.0, 1.0);
        self.shown != goal
    }

    /// 0 to 1, moving gently.
    pub fn shown(&self) -> f32 {
        ease(self.shown)
    }

    /// The same for a part that starts later than the rest. With all others it is
    /// complete, and it goes together with them.
    pub fn shown_after(&self, delay: f32) -> f32 {
        let delay = if self.closing { 0.0 } else { delay };
        ease((self.shown - delay) / (1.0 - delay))
    }
}

/// A panel at the side of the window, which can be longer than the window.
#[derive(Default)]
pub struct Drawer {
    pub open: bool,
    /// 0 is hidden, 1 fully visible.
    shown: f32,
    pub scroll: Scroll,
}

impl Drawer {
    /// Returns whether it is still moving.
    pub fn update(&mut self, seconds: f64) -> bool {
        let goal = self.open as u32 as f32;
        let step = 1.0 - (-seconds / 0.06).exp() as f32;
        self.shown += (goal - self.shown) * step;
        if (goal - self.shown).abs() < 0.003 {
            self.shown = goal;
        }
        if !self.open {
            self.scroll.stop();
        }
        let coasting = self.scroll.update(seconds);
        coasting || self.shown != goal
    }

    pub fn shown(&self) -> f32 {
        self.shown
    }

    pub fn is_visible(&self) -> bool {
        self.shown > 0.0
    }

    pub fn scroll_by(&mut self, pixels: f32) {
        self.scroll.scroll_by(pixels);
    }

    pub fn start(&mut self, top: f32) -> f32 {
        self.scroll.start(top)
    }

    pub fn end(&mut self, y: f32, window: f32) {
        self.scroll.end(y, window);
    }
}

/// How long a flicked list takes to lose most of its speed, in seconds.
const GLIDE: f32 = 0.32;
/// Below this many pixels per second a list counts as at rest.
const RESTING: f32 = 30.0;

/// Where a list is scrolled to. It goes on for a while after it is flicked.
#[derive(Default)]
pub struct Scroll {
    at: f32,
    /// Highest useful value of `at`.
    overflow: f32,
    /// Pixels per second.
    speed: f32,
}

impl Scroll {
    pub fn scroll_by(&mut self, pixels: f32) {
        self.speed = 0.0;
        self.shift(pixels);
    }

    fn shift(&mut self, pixels: f32) {
        self.at = (self.at + pixels).clamp(0.0, self.overflow);
    }

    /// Goes on at this many pixels per second, slower and slower.
    pub fn fling(&mut self, speed: f32) {
        self.speed = speed;
    }

    /// Holds it, and tells whether it was still going.
    pub fn stop(&mut self) -> bool {
        std::mem::take(&mut self.speed).abs() >= RESTING
    }

    /// Returns whether it is still going.
    pub fn update(&mut self, seconds: f64) -> bool {
        if self.speed == 0.0 {
            return false;
        }
        // The exact distance, however many frames it is divided into.
        let slower = (-seconds as f32 / GLIDE).exp();
        self.shift(self.speed * GLIDE * (1.0 - slower));
        self.speed *= slower;
        let ended =
            self.speed < 0.0 && self.at <= 0.0 || self.speed > 0.0 && self.at >= self.overflow;
        if ended || self.speed.abs() < RESTING {
            self.speed = 0.0;
        }
        self.speed != 0.0
    }

    pub fn is_coasting(&self) -> bool {
        self.speed != 0.0
    }

    /// Back to the beginning.
    pub fn rewind(&mut self) {
        (self.at, self.speed) = (0.0, 0.0);
    }

    /// Where the content begins that would be at `top` if nothing was scrolled.
    pub fn start(&mut self, top: f32) -> f32 {
        self.at = self.at.clamp(0.0, self.overflow);
        top - self.at
    }

    /// Tells the height of the content before it is drawn, and how high the window is.
    pub fn fit(&mut self, content: f32, window: f32) {
        // Not for what rounding leaves.
        let over = content - window;
        self.overflow = if over > 0.5 { over } else { 0.0 };
    }

    /// Whether there is more than fits.
    pub fn can_move(&self) -> bool {
        self.overflow > 0.0
    }

    /// Moves as little as it takes to show this part.
    pub fn show(&mut self, from: f32, to: f32, window: f32) {
        self.speed = 0.0;
        self.at = self.at.min(from).max(to - window);
    }

    /// Which part of the content is visible, from 0 to 1.
    pub fn part(&self, content: f32, window: f32) -> (f32, f32) {
        (self.at / content, (self.at + window) / content)
    }

    /// Tells where the content ended, and how high the window is.
    pub fn end(&mut self, y: f32, window: f32) {
        self.overflow = (y + self.at - window).max(0.0);
    }
}
