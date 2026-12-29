//! Windows, macOS and Linux.

use memories_engine::Album;
use memories_gpu::block_on;
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::window::{Window, WindowAttributes};

/// Whether every view has to share the only window.
pub const ONE_WINDOW: bool = false;

/// The system has windows to choose folders and files.
pub const HAS_DIALOGS: bool = true;

/// Only for where there are none.
pub fn storage() -> Vec<PathBuf> {
    Vec::new()
}

/// Only Android asks for them.
pub fn ask_for_cards() -> bool {
    false
}

/// `screen` is the size of the screen in logical pixels, if it is known.
pub fn window_attributes(screen: Option<LogicalSize<f64>>) -> WindowAttributes {
    Window::default_attributes()
        .with_inner_size(first_size(screen))
        .with_min_inner_size(LogicalSize::new(320.0, 320.0))
}

/// A laptop often has fewer logical pixels than a large window, which would then
/// reach below the edge of its screen.
fn first_size(screen: Option<LogicalSize<f64>>) -> LogicalSize<f64> {
    let (mut width, mut height) = (1280.0, 800.0);
    if let Some(screen) = screen.filter(|s| s.width > 0.0 && s.height > 0.0) {
        // Room for the title and the bar of the system.
        width = f64::min(width, screen.width * 0.94);
        height = f64::min(height, screen.height * 0.82);
    }
    LogicalSize::new(width.max(320.0), height.max(320.0))
}

/// How much of the window is beyond the edges of all screens: left, top, right,
/// bottom.
pub fn off_screen(window: &Window) -> [f32; 4] {
    // Some systems keep it to themselves.
    let Ok(at) = window.inner_position() else {
        return [0.0; 4];
    };
    let size = window.inner_size();
    let screens = window.available_monitors().map(|screen| {
        let (at, size) = (screen.position(), screen.size());
        [at.x, at.y, size.width as i32, size.height as i32]
    });
    let window = [at.x, at.y, size.width as i32, size.height as i32];
    beyond(window, screens)
}

/// Rectangles are left, top, width and height.
fn beyond([x, y, w, h]: [i32; 4], screens: impl Iterator<Item = [i32; 4]>) -> [f32; 4] {
    let mut seen: Option<[i32; 4]> = None;
    for [left, top, width, height] in screens {
        let part = [
            left.max(x),
            top.max(y),
            (left + width).min(x + w),
            (top + height).min(y + h),
        ];
        if part[0] >= part[2] || part[1] >= part[3] {
            continue;
        }
        // A window can be on several.
        let all = seen.unwrap_or(part);
        seen = Some([
            all[0].min(part[0]),
            all[1].min(part[1]),
            all[2].max(part[2]),
            all[3].max(part[3]),
        ]);
    }
    let [left, top, right, bottom] = seen.unwrap_or([x, y, x + w, y + h]);
    [left - x, top - y, x + w - right, y + h - bottom].map(|side| side as f32)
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
    let dialog = rfd::AsyncFileDialog::new()
        .set_title("Choose a photo folder")
        .set_parent(window);
    pass_on(dialog.pick_folder(), done);
}

/// The same for single photos and videos. `done` is called for each of them.
pub fn pick_files(window: &Window, done: impl Fn(PathBuf) + Send + 'static) {
    let dialog = rfd::AsyncFileDialog::new()
        .set_title("Choose photos and videos")
        .set_parent(window);
    let chosen = dialog.pick_files();
    std::thread::spawn(move || {
        let chosen = block_on(chosen).unwrap_or_default();
        chosen.iter().for_each(|file| done(file.path().to_owned()));
    });
}

/// The same for a catalog of Lightroom.
pub fn pick_lightroom(window: &Window, done: impl FnOnce(PathBuf) + Send + 'static) {
    let dialog = rfd::AsyncFileDialog::new()
        .set_title("Choose a Lightroom catalog")
        .add_filter("Lightroom catalog", &["lrcat"])
        .set_parent(window);
    pass_on(dialog.pick_file(), done);
}

/// The same for a backup of the library.
pub fn pick_backup(window: &Window, done: impl FnOnce(PathBuf) + Send + 'static) {
    let dialog = rfd::AsyncFileDialog::new()
        .set_title("Choose a backup")
        .add_filter("Backup of Memories", &["db"])
        .set_parent(window);
    pass_on(dialog.pick_file(), done);
}

/// Waits for a dialog in another thread. It is created before, as macOS requires.
fn pass_on(
    dialog: impl Future<Output = Option<rfd::FileHandle>> + Send + 'static,
    done: impl FnOnce(PathBuf) + Send + 'static,
) {
    std::thread::spawn(move || {
        if let Some(chosen) = block_on(dialog) {
            done(chosen.path().to_owned());
        }
    });
}

/// Where photos are copied to unless the user chooses another place.
pub fn usual_library() -> PathBuf {
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    let pictures = std::env::var_os("XDG_PICTURES_DIR").map(PathBuf::from);
    let home = std::env::var_os(home).map(|home| PathBuf::from(home).join("Pictures"));
    pictures.or(home).unwrap_or_default().join("Memories")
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

/// Puts a text where other programs can paste it.
pub fn copy(text: String) -> Result<(), String> {
    with_clipboard(|clipboard| clipboard.set_text(text))
}

/// The same with files. Only their names are there: whoever pastes them copies them then.
pub fn copy_files(files: &[PathBuf]) -> Result<(), String> {
    with_clipboard(|clipboard| clipboard.set().file_list(files))
}

fn with_clipboard(
    put: impl FnOnce(&mut arboard::Clipboard) -> Result<(), arboard::Error>,
) -> Result<(), String> {
    use std::cell::RefCell;
    thread_local! {
        // On Linux, the text is there only for as long as this is.
        static CLIPBOARD: RefCell<Option<arboard::Clipboard>> = const { RefCell::new(None) };
    }
    CLIPBOARD.with_borrow_mut(|kept| {
        if kept.is_none() {
            *kept = Some(arboard::Clipboard::new().map_err(|error| error.to_string())?);
        }
        let Some(clipboard) = kept else {
            return Err("there is none".into());
        };
        put(clipboard).map_err(|error| error.to_string())
    })
}

/// Opens a file in the program that the user has for it. Does not wait for that.
pub fn open_file(path: &std::path::Path) {
    // Without a shell, which would read signs in the name.
    let program = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    if let Err(error) = std::process::Command::new(program).arg(path).spawn() {
        memories_log::warn!("no program opens the file: {error}");
    }
}

/// Opens the folder of a file, with the file marked where the system can do that.
pub fn show_file(path: &std::path::Path) {
    let mut command;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // It reads its own line, in which the quotes belong around the path only. No name of a
        // file can have one.
        let path = path.to_string_lossy().replace('/', "\\");
        command = std::process::Command::new("explorer.exe");
        command.raw_arg(format!("/select,\"{path}\""));
    }
    #[cfg(target_os = "macos")]
    {
        command = std::process::Command::new("open");
        command.arg("-R").arg(path);
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        // No way that all file browsers know marks a file.
        command = std::process::Command::new("xdg-open");
        command.arg(path.parent().unwrap_or(path));
    }
    if let Err(error) = command.spawn() {
        memories_log::warn!("the folder does not open: {error}");
    }
}

/// Tells the user why the app cannot run.
pub fn explain(message: &str) {
    eprintln!("{message}");
    // The app has no terminal there, so nothing at all would be seen.
    #[cfg(all(windows, not(debug_assertions)))]
    rfd::MessageDialog::new()
        .set_title("Memories")
        .set_description(message)
        .show();
}

/// Call before looking for a GPU.
pub fn prepare_gpu() {}

/// Asks the system not to switch the screen off, or lets it again. If that is not possible,
/// the screen is dark after a while.
#[cfg(windows)]
pub fn keep_awake(on: bool) {
    #[link(name = "kernel32")]
    extern "system" {
        fn SetThreadExecutionState(flags: u32) -> u32;
    }
    const CONTINUOUS: u32 = 0x8000_0000;
    const SYSTEM: u32 = 1;
    const DISPLAY: u32 = 2;
    let flags = if on { SYSTEM | DISPLAY } else { 0 };
    // SAFETY: it takes a number, and has no other conditions.
    unsafe { SetThreadExecutionState(CONTINUOUS | flags) };
}

/// The same by a small program of the system, which ends with this one.
#[cfg(not(windows))]
pub fn keep_awake(on: bool) {
    use std::process::{Child, Command, Stdio};
    use std::sync::{Mutex, PoisonError};
    static HELPER: Mutex<Option<Child>> = Mutex::new(None);
    let mut helper = HELPER.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(mut old) = helper.take() {
        let _ = old.kill();
        let _ = old.wait();
    }
    if !on {
        return;
    }
    let own = std::process::id().to_string();
    let mut command = if cfg!(target_os = "macos") {
        let mut command = Command::new("caffeinate");
        command.args(["-d", "-i", "-w", &own]);
        command
    } else {
        let mut command = Command::new("systemd-inhibit");
        command.args([
            "--what=idle",
            "--who=Memories",
            "--why=Slideshow or long work",
        ]);
        // Ends when this program does, however that happens.
        command.args(["tail", "--pid", &own, "-f", "/dev/null"]);
        command
    };
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    match command.spawn() {
        Ok(child) => *helper = Some(child),
        Err(error) => memories_log::info!("the screen may switch itself off: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_window_fits_the_screen() {
        let size = |w, h| {
            let size = first_size(Some(LogicalSize::new(w, h)));
            (size.width as i32, size.height as i32)
        };
        assert_eq!(size(2560.0, 1440.0), (1280, 800));
        // 1920 x 1080 at 150%, as many laptops have it.
        assert_eq!(size(1280.0, 720.0), (1203, 590));
        assert_eq!(size(0.0, 0.0), (1280, 800));
        assert_eq!(first_size(None), LogicalSize::new(1280.0, 800.0));
    }

    #[test]
    fn finds_what_is_beyond_the_screens() {
        let one = [0, 0, 1920, 1080];
        let two = [1920, 0, 1920, 1200];
        let beyond = |window, screens: &[[i32; 4]]| super::beyond(window, screens.iter().copied());
        assert_eq!(beyond([100, 100, 800, 600], &[one]), [0.0; 4]);
        assert_eq!(beyond([0, 30, 1920, 1200], &[one]), [0.0, 0.0, 0.0, 150.0]);
        assert_eq!(beyond([-50, -20, 800, 600], &[one]), [50.0, 20.0, 0.0, 0.0]);
        // From one screen to the next is not beyond.
        assert_eq!(beyond([1500, 100, 800, 600], &[one, two]), [0.0; 4]);
        assert_eq!(
            beyond([1500, 100, 800, 600], &[one]),
            [0.0, 0.0, 380.0, 0.0]
        );
        // Nowhere to be seen, or nothing is known.
        assert_eq!(beyond([5000, 0, 800, 600], &[one]), [0.0; 4]);
        assert_eq!(beyond([0, 0, 800, 600], &[]), [0.0; 4]);
    }
}
