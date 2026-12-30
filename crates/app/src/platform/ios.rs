//! iPhone and iPad.
//!
//! The app reads the library of the Photos app, which is not made of files, and
//! its own folder, which the Files app shows as "On My iPhone > Memories".

#[path = "ios_photos.rs"]
mod photos;

use memories_engine::Album;
use std::path::PathBuf;
use std::sync::Arc;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::window::{Window, WindowAttributes};

pub const ONE_WINDOW: bool = true;

pub const HAS_DIALOGS: bool = true;

pub fn storage() -> Vec<PathBuf> {
    Vec::new()
}

/// Only Android asks for them.
pub fn ask_for_cards() -> bool {
    false
}

pub fn window_attributes(_: Option<LogicalSize<f64>>) -> WindowAttributes {
    // Any size given here would be taken literally.
    Window::default_attributes()
}

pub fn drawable_size(window: &Window) -> PhysicalSize<u32> {
    window.outer_size()
}

/// A window is always all of the screen here.
pub fn off_screen(_: &Window) -> [f32; 4] {
    [0.0; 4]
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

/// Other apps cannot be asked yet.
pub fn open_file(_: &std::path::Path) {}

/// In the browser. Called on the main thread, as all of the window is.
pub fn open_page(address: &str) {
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    let address = objc2_foundation::NSString::from_str(address);
    let none: *mut AnyObject = std::ptr::null_mut();
    // SAFETY: the methods have these arguments and results. The options are an empty
    // dictionary, and nobody has to be told when it is done.
    unsafe {
        let url: *mut AnyObject = msg_send![class!(NSURL), URLWithString: &*address];
        if url.is_null() {
            return;
        }
        let app: *mut AnyObject = msg_send![class!(UIApplication), sharedApplication];
        let options: *mut AnyObject = msg_send![class!(NSDictionary), dictionary];
        let done: *mut objc2::ffi::objc_object = none.cast();
        let _: () = msg_send![app, openURL: url, options: options, completionHandler: done];
    }
}

/// The menu does not offer it here.
pub fn show_file(_: &std::path::Path) {}

/// The menu does not offer it here.
pub fn copy(_: String) -> Result<(), String> {
    Err("not on this device".into())
}

pub fn paste() -> Result<String, String> {
    Err("not on this device".into())
}

pub fn copy_files(_: &[std::path::PathBuf]) -> Result<(), String> {
    Err("not on this device".into())
}

/// Nothing is copied on phones.
pub fn usual_library() -> PathBuf {
    PathBuf::new()
}

pub fn pick_folder(_: &Window, _: impl FnOnce(PathBuf) + Send + 'static) {}

pub fn pick_files(_: &Window, _: impl Fn(PathBuf) + Send + 'static) {}

pub fn pick_lightroom(_: &Window, _: impl FnOnce(PathBuf) + Send + 'static) {}

pub fn pick_backup(_: &Window, _: impl FnOnce(PathBuf) + Send + 'static) {}

pub fn photo_folders() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let own = home.map(|home| home.join("Documents"));
    [PathBuf::from(photos::ROOT)]
        .into_iter()
        .chain(own)
        .collect()
}

pub fn ask_for_photos(answered: impl Fn() + Send + 'static) -> bool {
    photos::ask(answered)
}

pub fn may_read_photos() -> bool {
    photos::is_answered()
}

pub fn album() -> Option<Arc<dyn Album>> {
    Some(Arc::new(photos::Library))
}

/// Call before looking for a GPU.
///
/// wgpu tries out indirect command buffers when it starts. The simulator does not
/// have them, and ends the app if they are asked for. Here it says that there is
/// no memory for one, so that wgpu does without. Devices are not affected.
pub fn prepare_gpu() {
    #[cfg(target_abi = "sim")]
    {
        use objc2::runtime::{AnyObject, Imp, Sel};
        extern "C-unwind" fn nothing(
            _: *mut AnyObject,
            _: Sel,
            _: *mut AnyObject,
            _: usize,
            _: usize,
        ) -> *mut AnyObject {
            std::ptr::null_mut()
        }
        let Some(device) = objc2_metal::MTLCreateSystemDefaultDevice() else {
            return;
        };
        let device: &AnyObject = device.as_ref();
        let name = objc2::sel!(newIndirectCommandBufferWithDescriptor:maxCommandCount:options:);
        if let Some(method) = device.class().instance_method(name) {
            // SAFETY: the function has the arguments and the result of the method,
            // which may return nil.
            unsafe {
                let nothing: Imp = std::mem::transmute(nothing as *const ());
                method.set_implementation(nothing);
            }
        }
    }
}

/// Asks the system not to switch the screen off, or lets it again.
pub fn keep_awake(on: bool) {
    // The events of windows come on that thread.
    if let Some(main) = objc2::MainThreadMarker::new() {
        objc2_ui_kit::UIApplication::sharedApplication(main).setIdleTimerDisabled(on);
    }
}
