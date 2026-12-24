//! Windows, macOS and Linux.

use memories_engine::Album;
use memories_gpu::block_on;
use std::path::PathBuf;
use std::sync::Arc;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::window::{Window, WindowAttributes};

/// Whether every view has to share the only window.
pub const ONE_WINDOW: bool = false;

pub fn window_attributes() -> WindowAttributes {
    Window::default_attributes()
        .with_inner_size(LogicalSize::new(1280.0, 800.0))
        .with_min_inner_size(LogicalSize::new(320.0, 320.0))
}

/// Size of everything that can be drawn to.
pub fn drawable_size(window: &Window) -> PhysicalSize<u32> {
    window.inner_size()
}

/// What the system covers of that: left, top, right, bottom.
pub fn insets(_: &Window) -> [f32; 4] {
    [0.0; 4]
}

/// Asks the user for a folder and passes it on, from another thread.
pub fn pick_folder(window: &Window, done: impl FnOnce(PathBuf) + Send + 'static) {
    // Created here, as macOS requires, but awaited elsewhere.
    let dialog = rfd::AsyncFileDialog::new()
        .set_title("Choose a photo folder")
        .set_parent(window)
        .pick_folder();
    std::thread::spawn(move || {
        if let Some(folder) = block_on(dialog) {
            done(folder.path().to_owned());
        }
    });
}

/// Folders that belong into every library. The user chooses them here.
pub fn photo_folders() -> Vec<PathBuf> {
    Vec::new()
}

/// Asks for access to the photos. Returns whether it is there already. If not,
/// `answered` is called when the user has decided, on systems that tell.
pub fn ask_for_photos(_: impl Fn() + Send + 'static) -> bool {
    true
}

pub fn may_read_photos() -> bool {
    true
}

/// Photos that are not files.
pub fn album() -> Option<Arc<dyn Album>> {
    None
}

pub fn log(message: &str) {
    eprintln!("{message}");
}

/// Call before looking for a GPU.
pub fn prepare_gpu() {}
