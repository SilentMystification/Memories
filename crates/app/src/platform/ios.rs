//! iPhone and iPad.
//!
//! The app reads its own folder, which the Files app shows as "On My iPhone >
//! Memories". The library of the Photos app is not made of files and is not
//! read yet.

use std::path::PathBuf;
use winit::dpi::PhysicalSize;
use winit::window::{Window, WindowAttributes};

pub const ONE_WINDOW: bool = true;

pub fn window_attributes() -> WindowAttributes {
    // Any size given here would be taken literally.
    Window::default_attributes()
}

pub fn drawable_size(window: &Window) -> PhysicalSize<u32> {
    window.outer_size()
}

pub fn insets(window: &Window) -> [f32; 4] {
    let (all, inner) = (window.outer_size(), window.inner_size());
    let (Ok(outer), Ok(inside)) = (window.outer_position(), window.inner_position()) else {
        return [0.0; 4];
    };
    let (left, top) = (inside.x - outer.x, inside.y - outer.y);
    [
        left,
        top,
        all.width as i32 - inner.width as i32 - left,
        all.height as i32 - inner.height as i32 - top,
    ]
    .map(|side| side.max(0) as f32)
}

pub fn pick_folder(_: &Window, _: impl FnOnce(PathBuf) + Send + 'static) {}

pub fn photo_folders() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    home.map(|home| home.join("Documents"))
        .into_iter()
        .collect()
}

pub fn ask_for_photos() -> bool {
    true
}

pub fn may_read_photos() -> bool {
    true
}
