//! A new version that does not get as far as showing the library, two times in a row, gives its
//! place back to the version before, together with the library as that one left it. Not on
//! phones, where the system installs programs.

use crate::window::Library;
use memories_engine::update;
use memories_log::{error, warn};
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

/// What the user is told once. Read before there is a window.
static NEWS: Mutex<Option<String>> = Mutex::new(None);

fn program() -> Option<PathBuf> {
    crate::program().filter(|_| !cfg!(any(target_os = "android", target_os = "ios")))
}

/// Once the library is ours, so that a second window does not count as a start. Returns whether
/// the version before has its place again and has to be started.
pub fn begin(library: &Library) -> bool {
    let Some(program) = program().filter(|_| library.held.is_some()) else {
        return false;
    };
    if let Some((version, true)) = update::refused(&program) {
        let text = format!(
            "Memories {version} stopped at the start two times. You have the version from before \
             again, and your library is as it was. Memories does not offer {version} again"
        );
        *NEWS.lock().unwrap_or_else(PoisonError::into_inner) = Some(text);
    }
    let Some(noted) = update::begin(&program, memories_ui::version()) else {
        return false;
    };
    error!(
        "{} did not start, so {} comes back",
        noted.version, noted.before
    );
    let back = memories_engine::back_to_format(&library.folder, noted.format)
        .and_then(|()| update::go_back(&program, &noted).map_err(|error| error.to_string()));
    if let Err(error) = &back {
        warn!("the version before cannot come back: {error}");
    }
    back.is_ok()
}

/// The library shows. Does not wait for the disk.
pub fn shown() {
    std::thread::spawn(|| passed(true));
}

/// The program ends in order, maybe before the library showed.
pub fn ended() {
    passed(false);
}

fn passed(shown: bool) {
    if let Some(program) = program() {
        update::passed(&program, shown);
    }
}

pub fn news() -> Option<String> {
    NEWS.lock().unwrap_or_else(PoisonError::into_inner).take()
}
