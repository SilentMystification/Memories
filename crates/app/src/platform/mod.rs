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

/// Ends the program at once. Usually, Windows first asks each library to end, and that of a
/// driver that is stuck would never do it.
pub fn end(code: u8) -> ! {
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        // SAFETY: no conditions. Nothing of this process runs after it.
        let _ = unsafe { TerminateProcess(GetCurrentProcess(), code.into()) };
    }
    std::process::exit(code.into())
}
