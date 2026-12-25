//! The terminal, or what a system has instead.

use log::Level;

/// Text for [`write`]. Android wants the level of each line.
#[cfg(target_os = "android")]
pub fn add(out: &mut String, level: Level, line: &str) {
    out.push(char::from(b'0' + level as u8));
    out.push_str(line);
    out.push('\0');
}

/// Shown by `adb logcat -s Memories`.
#[cfg(target_os = "android")]
pub fn write(lines: &str) {
    #[link(name = "log")]
    unsafe extern "C" {
        fn __android_log_write(
            priority: i32,
            tag: *const std::ffi::c_char,
            text: *const std::ffi::c_char,
        ) -> i32;
    }
    for line in lines.split_inclusive('\0') {
        let mut letters = line.chars();
        // From 6 for errors to 2 for the least important ones.
        let level = letters.next().and_then(|c| c.to_digit(10)).unwrap_or(1);
        if let Ok(text) = std::ffi::CStr::from_bytes_with_nul(letters.as_str().as_bytes()) {
            // SAFETY: both are strings that end with zero and outlive the call.
            unsafe { __android_log_write(7 - level as i32, c"Memories".as_ptr(), text.as_ptr()) };
        }
    }
}

#[cfg(not(target_os = "android"))]
pub fn add(out: &mut String, level: Level, line: &str) {
    use std::io::IsTerminal as _;
    let color = match level {
        _ if !std::io::stderr().is_terminal() => None,
        Level::Error => Some("\x1b[31m"),
        Level::Warn => Some("\x1b[33m"),
        Level::Info => None,
        Level::Debug | Level::Trace => Some("\x1b[2m"),
    };
    match color {
        Some(color) => {
            out.push_str(color);
            out.push_str(line.trim_end());
            out.push_str("\x1b[0m\n");
        }
        None => out.push_str(line),
    }
}

/// All at once. Nobody may be listening.
#[cfg(not(target_os = "android"))]
pub fn write(lines: &str) {
    use std::io::Write as _;
    let _ = std::io::stderr().write_all(lines.as_bytes());
}

#[cfg(not(windows))]
pub fn show(_: bool) {}

/// Released programs for Windows have no console. This takes that of the terminal from
/// which the app was started, or opens a window for one. Closing that window ends the
/// app, which its title says.
#[cfg(windows)]
pub fn show(on: bool) {
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use windows::core::w;
    use windows::Win32::System::Console::{
        AllocConsole, AttachConsole, FreeConsole, GetConsoleWindow, SetConsoleTitleW,
        ATTACH_PARENT_PROCESS,
    };
    static OURS: AtomicBool = AtomicBool::new(false);
    // SAFETY: these only change which console this process has.
    unsafe {
        if !on {
            if OURS.swap(false, Relaxed) {
                let _ = FreeConsole();
            }
        } else if GetConsoleWindow().is_invalid()
            && AttachConsole(ATTACH_PARENT_PROCESS).is_err()
            && AllocConsole().is_ok()
        {
            OURS.store(true, Relaxed);
            let _ = SetConsoleTitleW(w!("Memories: log. Closing this window ends Memories"));
        }
    }
}
