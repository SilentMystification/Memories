//! Notifications of the operating system.
//!
//! Each system is used through what it brings along. On Windows and macOS a
//! program needs to be installed to have a name of its own there, so the title
//! says where the notification comes from.

use memories_ui::SystemNotice;
use std::sync::mpsc::{channel, Sender};

/// Shows notifications one after the other, on a thread of its own because the
/// system may take its time.
pub struct SystemNotices(Sender<SystemNotice>);

impl SystemNotices {
    /// `failed` is called on another thread with a message for the user.
    pub fn start(failed: impl Fn(String) + Send + 'static) -> Self {
        let (sender, notices) = channel::<SystemNotice>();
        std::thread::spawn(move || {
            for notice in notices {
                if let Err(error) = show(&notice) {
                    failed(format!("System notifications do not work here: {error}"));
                }
            }
        });
        Self(sender)
    }

    pub fn show(&self, notice: SystemNotice) {
        let _ = self.0.send(notice);
    }
}

#[cfg(windows)]
fn show(notice: &SystemNotice) -> Result<(), String> {
    use tauri_winrt_notification::Toast;
    Toast::new(Toast::POWERSHELL_APP_ID)
        .title(&format!("Memories: {}", notice.title))
        .text1(&notice.note)
        .sound(None)
        .show()
        .map_err(|error| error.to_string())
}

/// They need a part written in Java or Swift there, which does not exist yet.
/// The settings do not offer them.
#[cfg(any(target_os = "android", target_os = "ios"))]
fn show(_: &SystemNotice) -> Result<(), String> {
    Err("not on this system".into())
}

#[cfg(not(any(windows, target_os = "android", target_os = "ios")))]
fn show(notice: &SystemNotice) -> Result<(), String> {
    let mut command = command(notice);
    let name = command.get_program().to_string_lossy().into_owned();
    let output = command
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => format!("{name} is not installed"),
            _ => format!("{name}: {error}"),
        })?;
    if output.status.success() {
        return Ok(());
    }
    let message = String::from_utf8_lossy(&output.stderr);
    Err(format!("{name}: {}", message.trim()))
}

/// The text is passed as arguments, so nothing in it, such as the name of a
/// folder, is taken for a script or an option.
#[cfg(target_os = "macos")]
fn command(notice: &SystemNotice) -> std::process::Command {
    let mut command = std::process::Command::new("/usr/bin/osascript");
    let script = [
        "on run argv",
        "display notification (item 2 of argv) with title (item 1 of argv)",
        "end run",
    ];
    for line in script {
        command.args(["-e", line]);
    }
    command.arg("--");
    command.arg(format!("Memories: {}", notice.title));
    command.arg(&notice.note);
    command
}

#[cfg(all(
    unix,
    not(any(target_os = "macos", target_os = "android", target_os = "ios"))
))]
fn command(notice: &SystemNotice) -> std::process::Command {
    let mut command = std::process::Command::new("notify-send");
    command.args(["--app-name=Memories", "--icon=image-x-generic", "--"]);
    // The note may contain markup, the title may not.
    let note = notice.note.replace('&', "&amp;").replace('<', "&lt;");
    command.args([&notice.title, &note]);
    command
}

#[cfg(all(test, unix, not(any(target_os = "android", target_os = "ios"))))]
mod tests {
    use super::*;

    #[test]
    fn text_is_never_taken_for_an_option_or_markup() {
        let command = command(&SystemNotice {
            title: "--help".into(),
            note: "\"; <b>a & b".into(),
        });
        let arguments: Vec<_> = command.get_args().map(|a| a.to_string_lossy()).collect();
        let end = arguments.iter().position(|a| a == "--").unwrap();
        assert_eq!(arguments.len(), end + 3);
        assert!(arguments[end + 1].ends_with("--help"));
        if cfg!(target_os = "macos") {
            assert_eq!(arguments[end + 2], "\"; <b>a & b");
        } else {
            assert_eq!(arguments[end + 2], "\"; &lt;b>a &amp; b");
        }
    }
}
