//! The user interface, drawn entirely by the GPU.
//!
//! Touch and mouse with keyboard are equal: every action works with either,
//! nothing needs hovering, and everything tappable is at least
//! [`widgets::TARGET`] in size. This crate knows nothing about windows; see the
//! `app` crate for that.

mod appear;
mod arrivals;
mod atlas;
mod badges;
mod bring;
mod browser;
pub mod camera;
mod choosing;
mod commands;
mod counted;
mod dialog;
mod editor;
mod emblem;
mod filter;
mod finder;
mod frame;
pub mod gesture;
mod groups;
mod help;
mod icons;
#[cfg(test)]
mod ids;
mod importing;
mod legend;
mod library;
mod menu;
mod merges;
mod metadata;
mod motion;
mod notices;
mod originals;
mod overlay;
mod panel;
mod people;
mod photos;
mod picker;
mod pointing;
mod promise;
mod prompts;
mod renderer;
mod resolve;
mod review;
pub mod screens;
mod shape;
mod shared;
mod slideshow;
mod sorting;
mod start;
mod stereo;
mod stops;
mod terms;
mod text;
pub mod theme;
mod timeline;
mod toolbar;
mod trips;
mod typing;
mod versions;
mod video;
mod viewer;
mod welcome;
pub mod widgets;
pub mod workers;

#[doc(hidden)]
pub use commands::{key_for, repeats};
pub use gesture::{Input, Key, PointerKind};
pub use notices::{Kind, Notice, SystemNotice};
#[doc(hidden)]
pub use photos::Layer;
pub use shared::{Absence, Shared};
#[doc(hidden)]
pub use start::{Stage, StartScreen};
pub use stereo::Mode as StereoMode;
pub use text::{Fonts, Missing, More};
pub use toolbar::BUTTONS as TOOLBAR;
pub use typing::LONGEST_REST;
pub use viewer::{Action, Next, Viewer};

static VERSION: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

/// Such as 0.2.3 for a release. GitHub makes the last number. The program says it once at the
/// start with [`set_version`], so that nothing here is compiled again for each commit.
pub fn version() -> &'static str {
    VERSION.get().unwrap_or(&env!("CARGO_PKG_VERSION"))
}

pub fn set_version(version: &'static str) {
    let _ = VERSION.set(version);
}

/// Position in physical pixels from the top left.
pub type Point = [f32; 2];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, [x, y]: Point) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }

    pub fn overlaps(&self, other: &Self) -> bool {
        self.x < other.x + other.w
            && other.x < self.x + self.w
            && self.y < other.y + other.h
            && other.y < self.y + self.h
    }

    pub fn center(&self) -> Point {
        [self.x + self.w / 2.0, self.y + self.h / 2.0]
    }

    /// Smaller by `by` on every side.
    pub fn inset(&self, by: f32) -> Self {
        Self::new(
            self.x + by,
            self.y + by,
            (self.w - 2.0 * by).max(0.0),
            (self.h - 2.0 * by).max(0.0),
        )
    }

    /// The part of it that is inside of the view.
    pub fn within(&self, view: Option<Self>) -> Self {
        let Some(view) = view else {
            return *self;
        };
        let (x, y) = (self.x.max(view.x), self.y.max(view.y));
        let right = (self.x + self.w).min(view.x + view.w);
        let low = (self.y + self.h).min(view.y + view.h);
        Self::new(x, y, (right - x).max(0.0), (low - y).max(0.0))
    }

    /// Moved up until it is above all of these that are in its way.
    pub fn above(mut self, others: &[Self], scale: f32) -> Self {
        // Each one moves it up at most once.
        for _ in others {
            let around = self.inset(-4.0 * scale);
            if let Some(other) = others.iter().find(|other| other.overlaps(&around)) {
                self.y = other.y - 4.5 * scale - self.h;
            }
        }
        self
    }
}
