//! The app itself: windows, input, and what differs between systems. A library,
//! because Android starts it that way.

#![cfg_attr(test, allow(clippy::disallowed_methods))]

#[cfg_attr(any(target_os = "android", target_os = "ios"), allow(dead_code))]
mod awake;
mod messages;
mod place;
mod platform;
mod returning;
mod screenshot;
mod span;
mod system;
mod trial;
mod watch;
mod window;

use memories_log::{LevelFilter, Levels};
use memories_ui::Key;
use place::Place;
use std::ffi::OsStr;
use std::path::PathBuf;

const HELP: &str = "\
memories [OPTIONS] [FOLDER...]

Folders given here are added to the library.

  --drop PATH         Add a file or folder as if it was dropped onto the window
  --data-dir DIR      Keep the library somewhere else
  --one-window        Behave as on a phone, where there is only one window
  --log LEVEL         Log on the console: off, error, warn, info, debug, trace
  --log-file LEVEL    The same for log.txt in the folder of the library
  --profile FILE      Record the speed from the start to the end of the program,
                      for ui.perfetto.dev
  --screenshot FILE   Draw one PNG without a window, then quit
  --size WxH          Size of the screenshot (default 1280x800)
  --search TEXT       Type this into the search before the screenshot
  --keys LIST         Keys to press before the screenshot, separated by commas:
                      enter, escape, home, plus, minus, left, right, up, down,
                      tab, menu, settings, duplicates, debug, search, help,
                      select, eyes, tilt-left, tilt-right, map
";

#[derive(Debug, Default)]
struct Arguments {
    folders: Vec<PathBuf>,
    dropped: Vec<PathBuf>,
    data_dir: Option<PathBuf>,
    screenshot: Option<PathBuf>,
    profile: Option<PathBuf>,
    log: Levels,
    size: Option<[u32; 2]>,
    keys: Vec<Key>,
    search: String,
    one_window: bool,
}

fn key(name: &str) -> Option<Key> {
    Some(match name {
        "enter" => Key::Enter,
        "escape" => Key::Escape,
        "home" => Key::Home,
        "plus" => Key::Plus,
        "minus" => Key::Minus,
        "left" => Key::Left,
        "right" => Key::Right,
        "up" => Key::Up,
        "down" => Key::Down,
        "tab" => Key::Tab(false),
        "eyes" => Key::Eyes,
        "tilt-left" => Key::Tilt(false),
        "tilt-right" => Key::Tilt(true),
        "menu" => Key::Menu,
        "settings" => Key::Settings,
        "duplicates" => Key::FindDuplicates,
        "delete" => Key::Remove,
        "debug" => Key::Debug,
        "search" => Key::Search,
        "help" => Key::Help,
        "select" => Key::Select,
        "timeline" => Key::Timeline,
        "grid" => Key::Grid,
        "group-colors" => Key::GroupColors,
        "groups" => Key::Groups,
        "trips" => Key::Trips,
        "map" => Key::Map,
        _ => return None,
    })
}

fn level(name: &OsStr) -> Result<LevelFilter, String> {
    let name = name.to_string_lossy();
    name.parse().map_err(|_| format!("unknown level {name}"))
}

fn parse(mut arguments: impl Iterator<Item = std::ffi::OsString>) -> Result<Arguments, String> {
    let mut out = Arguments::default();
    while let Some(argument) = arguments.next() {
        let name = argument.to_string_lossy().into_owned();
        let mut value = || arguments.next().ok_or(format!("{name} needs a value"));
        match name.as_str() {
            "--help" | "-h" => return Err(HELP.into()),
            "--data-dir" => out.data_dir = Some(value()?.into()),
            "--drop" => {
                let path = std::path::absolute(value()?).map_err(|e| e.to_string())?;
                out.dropped.push(path);
            }
            "--log" => out.log.console = level(&value()?)?,
            "--log-file" => out.log.file = level(&value()?)?,
            "--profile" => out.profile = Some(value()?.into()),
            "--screenshot" => out.screenshot = Some(value()?.into()),
            "--size" => {
                let text = value()?.to_string_lossy().into_owned();
                let size = text
                    .split_once('x')
                    .and_then(|(w, h)| Some([w.parse().ok()?, h.parse().ok()?]))
                    .filter(|size| size.iter().all(|side| (1..=8192).contains(side)));
                out.size = Some(size.ok_or("--size must look like 1280x800")?);
            }
            "--search" => out.search = value()?.to_string_lossy().into_owned(),
            "--one-window" => out.one_window = true,
            "--keys" => {
                for name in value()?.to_string_lossy().split(',') {
                    out.keys
                        .push(key(name).ok_or(format!("unknown key {name}"))?);
                }
            }
            _ if name.starts_with("--") => return Err(format!("unknown option {name}\n\n{HELP}")),
            _ => {
                // The library stores absolute paths.
                let path = std::path::absolute(&argument).map_err(|e| e.to_string())?;
                out.folders.push(path);
            }
        }
    }
    Ok(out)
}

/// Where each system keeps data of applications.
fn default_data_dir() -> Option<PathBuf> {
    let variable = |name| {
        std::env::var_os(name)
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
    };
    if cfg!(windows) {
        Some(variable("LOCALAPPDATA")?.join("Memories"))
    } else if cfg!(any(target_os = "macos", target_os = "ios")) {
        Some(variable("HOME")?.join("Library/Application Support/Memories"))
    } else {
        let data =
            variable("XDG_DATA_HOME").or_else(|| Some(variable("HOME")?.join(".local/share")))?;
        Some(data.join("memories"))
    }
}

/// The file of this program, as it was called at the start: a new version renames it. On Android
/// it is where a new version is downloaded to, because the system installs it. On iOS nothing is
/// done with it.
fn program() -> Option<PathBuf> {
    static FILE: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    if cfg!(target_os = "ios") {
        return Some(PathBuf::new());
    }
    #[cfg(target_os = "android")]
    let file = platform::package;
    #[cfg(not(target_os = "android"))]
    let file = || std::env::current_exe().ok();
    FILE.get_or_init(file).clone()
}

fn run() -> Result<(), String> {
    let mut arguments = parse(std::env::args_os().skip(1))?;
    if let Some(name) = std::env::var_os("MEMORIES_LOG").filter(|_| arguments.log == Levels::OFF) {
        // It used to be `1`.
        arguments.log.console = level(&name).unwrap_or(LevelFilter::Info);
    }
    let Some(file) = arguments.profile.clone() else {
        return open(arguments);
    };
    memories_profile::start();
    let result = open(arguments);
    // Shift+F3 may have ended and saved it.
    if memories_profile::is_on() {
        memories_profile::stop();
        let saved = memories_profile::collect().save_as(&file);
        saved.map_err(|error| format!("cannot write {}: {error}", file.display()))?;
    }
    result
}

fn open(arguments: Arguments) -> Result<(), String> {
    memories_ui::set_version(env!("MEMORIES_BUILD"));
    let usual = default_data_dir();
    let chosen = arguments.data_dir.clone().or_else(|| usual.clone());
    let chosen = chosen.ok_or("no place to keep the library; use --data-dir")?;
    // Phones have only one place, and a folder that was named is meant.
    let phone = cfg!(any(target_os = "android", target_os = "ios"));
    let usual = usual.filter(|_| arguments.data_dir.is_none() && !phone);
    let found = usual.as_deref().map(place::find);
    let missing = matches!(found, Some(Place::Missing(_)));
    let data_dir = match found {
        Some(Place::Open(path) | Place::Missing(path)) => path,
        None => chosen,
    };
    // Beside the usual library if the chosen one is missing.
    let logs = usual.as_deref().filter(|_| missing).unwrap_or(&data_dir);
    memories_log::init(Some(logs.join(memories_log::FILE)));
    memories_log::set_levels(arguments.log);
    memories_log::fact(format!(
        "Memories {} on {} {}",
        memories_ui::version(),
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    let result = match &arguments.screenshot {
        Some(_) if missing => Err(format!("there is no library in {}", data_dir.display())),
        // It reads and writes the library like the window does.
        Some(_) if place::claim(&data_dir).is_err() => {
            Err(format!("{} is open already", data_dir.display()))
        }
        Some(file) => screenshot::run(
            data_dir,
            arguments.folders,
            arguments.dropped,
            file,
            arguments.size.unwrap_or([1280, 800]),
            (&arguments.search, &arguments.keys),
        ),
        None => {
            let library = claimed(data_dir, missing, usual);
            if returning::begin(&library) {
                // The version before opens it.
                drop(library);
                window::start_again()
            } else {
                window::run(
                    library,
                    arguments.folders,
                    arguments.dropped,
                    arguments.one_window,
                )
            }
        }
    };
    memories_log::flush();
    result
}

/// Takes the library for this program, if no other has it.
fn claimed(folder: PathBuf, missing: bool, usual: Option<PathBuf>) -> window::Library {
    let mut claim = None;
    if !missing {
        // A program that starts itself again may still hold it for a moment.
        for _ in 0..15 {
            claim = Some(place::claim(&folder));
            if claim.as_ref().is_some_and(Result::is_ok) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    window::Library {
        folder,
        missing,
        busy: claim.as_ref().is_some_and(Result::is_err),
        held: claim.and_then(Result::ok).map(std::sync::Arc::new),
        usual,
    }
}

/// Runs the app. Ends the process if that fails.
pub fn main() {
    memories_faults::fall::needed();
    let ended = memories_faults::catch("the program", run).unwrap_or_else(|fault| {
        Err(format!(
            "Memories has to stop because of an error. What you changed is saved. {fault}"
        ))
    });
    if let Err(message) = ended {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        platform::explain(&message);
        memories_log::last_words(&message);
        platform::end(1);
    }
    platform::end(0)
}

/// Without enough memory, a decoder ends, and not the program.
#[global_allocator]
static MEMORY: memories_faults::fall::Memory = memories_faults::fall::Memory;

#[cfg(test)]
mod tests {
    use super::*;

    fn arguments(list: &[&str]) -> Result<Arguments, String> {
        parse(list.iter().map(|s| s.into()))
    }

    #[test]
    fn parses_arguments() {
        let a = arguments(&["--size", "300x200", "--keys", "enter,tab,debug", "photos"]).unwrap();
        assert_eq!(a.size, Some([300, 200]));
        assert_eq!(a.keys, [Key::Enter, Key::Tab(false), Key::Debug]);
        assert!(a.folders[0].is_absolute() && a.folders[0].ends_with("photos"));
        let a = arguments(&["--search", "has(person)"]).unwrap();
        assert_eq!(a.search, "has(person)");
        let a = arguments(&["--profile", "speed.json"]).unwrap();
        assert_eq!(a.profile, Some("speed.json".into()));
        let a = arguments(&["--log", "warn", "--log-file", "TRACE"]).unwrap();
        let (console, file) = (LevelFilter::Warn, LevelFilter::Trace);
        assert_eq!(a.log, Levels { console, file });
        for bad in [
            &["--size"][..],
            &["--profile"],
            &["--log", "loud"],
            &["--size", "0x9"],
            &["--keys", "what"],
            &["--wat"],
        ] {
            assert!(arguments(bad).is_err(), "{bad:?}");
        }
    }
}
