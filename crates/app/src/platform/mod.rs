//! What differs between computers and phones: where photos are, how to get
//! access to them, and what a window is.

#[cfg_attr(target_os = "android", path = "android.rs")]
#[cfg_attr(target_os = "ios", path = "ios.rs")]
#[cfg_attr(
    not(any(target_os = "android", target_os = "ios")),
    path = "desktop.rs"
)]
mod system;

pub use system::*;

/// Says what the app does while it starts. On phones the first lines are always
/// written, because there is no other way to look inside. On computers, set
/// `MEMORIES_LOG` to see them.
pub fn note(text: impl FnOnce() -> String) {
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    const LINES: u32 = 60;
    static WRITTEN: AtomicU32 = AtomicU32::new(0);
    let wanted = ONE_WINDOW || std::env::var_os("MEMORIES_LOG").is_some();
    if wanted && WRITTEN.fetch_add(1, Relaxed) < LINES {
        log(&text());
    }
}
