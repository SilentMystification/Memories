//! Windows, macOS and Linux.

use memories_engine::Album;
use memories_gpu::block_on;
use std::future::Future;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::window::{Window, WindowAttributes};

/// Whether every view has to share the only window.
pub const ONE_WINDOW: bool = false;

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

/// The same for a catalog of Lightroom.
pub fn pick_lightroom(window: &Window, done: impl FnOnce(PathBuf) + Send + 'static) {
    let dialog = rfd::AsyncFileDialog::new()
        .set_title("Choose a Lightroom catalog")
        .add_filter("Lightroom catalog", &["lrcat"])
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

static LOG: OnceLock<Mutex<Sender<String>>> = OnceLock::new();

/// Goes to `log.txt` beside the library, and to the terminal if `MEMORIES_LOG` is
/// set.
pub fn log(message: &str) {
    if std::env::var_os("MEMORIES_LOG").is_some() {
        eprintln!("{message}");
    }
    if let Some(Ok(log)) = LOG.get().map(Mutex::lock) {
        let _ = log.send(message.to_owned());
    }
}

/// Starts a new log. Programs without a terminal could not say otherwise why they
/// ended.
pub fn keep_log(data_dir: &Path) {
    let file = data_dir.join("log.txt");
    if LOG.set(Mutex::new(write_log(file.clone()))).is_err() {
        return;
    }
    log(&format!(
        "Memories {} on {} {}",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // Not through the thread, because the process may end right after this.
        append(&file, &info.to_string());
        usual(info);
    }));
}

/// Writes what it is sent, on a thread of its own, so that nobody waits for the
/// drive.
fn write_log(file: PathBuf) -> Sender<String> {
    let (sender, lines) = channel::<String>();
    std::thread::spawn(move || {
        let _ = file.parent().map(std::fs::create_dir_all);
        let _ = std::fs::write(&file, "");
        lines.iter().for_each(|line| append(&file, &line));
    });
    sender
}

fn append(file: &Path, line: &str) {
    let file = std::fs::OpenOptions::new().append(true).open(file);
    let _ = file.and_then(|mut file| writeln!(file, "{line}"));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_start_has_a_new_log() {
        let dir = tempfile::tempdir().unwrap();
        // The folder does not exist before the first start.
        let file = dir.path().join("new").join("log.txt");
        for start in ["first", "second"] {
            let log = write_log(file.clone());
            log.send(start.into()).unwrap();
            log.send("more".into()).unwrap();
            let wanted = format!("{start}\nmore\n");
            let begin = std::time::Instant::now();
            while std::fs::read_to_string(&file).unwrap_or_default() != wanted {
                assert!(begin.elapsed().as_secs() < 20, "not written: {wanted}");
                std::thread::yield_now();
            }
        }
    }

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
