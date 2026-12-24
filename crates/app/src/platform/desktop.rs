//! Windows, macOS and Linux.

use memories_engine::Album;
use memories_gpu::block_on;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex, OnceLock};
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
}
