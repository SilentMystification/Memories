//! The only place that writes logs, to the console and to a file, each from its own
//! level on.
//!
//! ```
//! use memories_log::{debug, warn};
//! debug!("{} files in {:?}", 12, std::time::Duration::from_millis(3));
//! warn!("no thumbnail: {}", "why");
//! ```
//!
//! While both are off, a line costs one look at an atomic number. Its text is not even
//! made, and there is no thread, no memory and no file. While one is on, the thread that
//! has something to say makes the text and puts it into a queue. It never waits: if the
//! queue is full, the line is counted and lost. A thread of its own does the rest, for
//! many lines at once.
//!
//! The macros are those of the crate `log`, which `wgpu` uses too, so what it says about
//! the GPU arrives here as well.
//!
//! A crash is written to the file even if everything is off.
//!
//! **Never log** coordinates of photos or words that the user searches for: people send
//! logs to others. Names of files are allowed.

mod console;
mod file;

pub use log::{debug, error, info, log_enabled, trace, warn, Level, LevelFilter};

use file::LogFile;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering::Relaxed};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::thread::Thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Lines that can wait. More than ten times of what the app says at its busiest.
const WAITING: usize = 16_384;
/// Lines are collected for so long. Nobody has to wake the writer meanwhile.
const GATHER: Duration = Duration::from_millis(50);
/// Without a line for so long, the writer sleeps until there is one.
const QUIET: u32 = 20;
/// Longest wait for the writer when the program ends.
const PATIENCE: Duration = Duration::from_secs(2);
/// Longest text of one line, in bytes.
const LONGEST: usize = 4000;

pub const FILE: &str = "log.txt";

/// Each writes what is at least as important as its level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Levels {
    pub console: LevelFilter,
    pub file: LevelFilter,
}

impl Levels {
    pub const OFF: Self = Self {
        console: LevelFilter::Off,
        file: LevelFilter::Off,
    };
}

impl Default for Levels {
    fn default() -> Self {
        Self::OFF
    }
}

/// From the least to the most that is written.
pub const ALL: [LevelFilter; 6] = [
    LevelFilter::Off,
    LevelFilter::Error,
    LevelFilter::Warn,
    LevelFilter::Info,
    LevelFilter::Debug,
    LevelFilter::Trace,
];

static CONSOLE: AtomicU8 = AtomicU8::new(0);
static TO_FILE: AtomicU8 = AtomicU8::new(0);
static LOST: AtomicU64 = AtomicU64::new(0);
static SETUP: OnceLock<Setup> = OnceLock::new();
static QUEUE: OnceLock<SyncSender<Message>> = OnceLock::new();
/// Always at the top of a file, also after a crash without a log.
static FACTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct Setup {
    file: Option<PathBuf>,
}

enum Message {
    Line(Line),
    /// Answers when everything before it is written.
    Flush(SyncSender<()>),
}

struct Line {
    at: SystemTime,
    level: Level,
    /// Its name is only looked up by the writer.
    thread: Thread,
    target: String,
    text: String,
    console: bool,
    file: bool,
}

/// Call once, from the thread of the user interface. `file` is made when there is
/// something to write.
pub fn init(file: Option<PathBuf>) {
    // Nothing goes on after a crash of this one.
    let main = std::thread::current().id();
    if SETUP.set(Setup { file }).is_err() || log::set_logger(&Logger).is_err() {
        return;
    }
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        crash(info.to_string());
        // Workers survive a photo that cannot be read. Then there is time.
        if std::thread::current().id() == main {
            flush();
        }
        usual(info);
    }));
}

/// To the file, whatever the levels are.
fn crash(text: String) {
    send(Line {
        at: SystemTime::now(),
        level: Level::Error,
        thread: std::thread::current(),
        target: "crash".into(),
        text,
        // Computers tell the console anyway.
        console: cfg!(any(target_os = "android", target_os = "ios")),
        file: true,
    });
}

/// Why the program ends now. Also without a log.
pub fn last_words(text: &str) {
    crash(text.to_owned());
    flush();
}

/// Changes what is written, from now on.
pub fn set_levels(levels: Levels) {
    let before = CONSOLE.swap(levels.console as u8, Relaxed);
    TO_FILE.store(levels.file as u8, Relaxed);
    if (before > 0) != (levels.console > LevelFilter::Off) && SETUP.get().is_some() {
        console::show(before == 0);
    }
    // This is the number that the macros look at.
    log::set_max_level(levels.console.max(levels.file));
}

pub fn levels() -> Levels {
    let level = |number: &AtomicU8| ALL[number.load(Relaxed) as usize % ALL.len()];
    Levels {
        console: level(&CONSOLE),
        file: level(&TO_FILE),
    }
}

/// Where the file is, or would be.
pub fn path() -> Option<PathBuf> {
    SETUP.get()?.file.clone()
}

/// Something that explains all other lines, such as the version or the GPU. Kept for the
/// top of the file.
pub fn fact(text: String) {
    info!("{text}");
    let mut facts = FACTS.lock().unwrap_or_else(PoisonError::into_inner);
    if !facts.contains(&text) {
        facts.push(text);
    }
}

/// Waits until everything is written, but not forever. Only for when the program ends.
pub fn flush() {
    let Some(queue) = QUEUE.get() else { return };
    let (done, wait) = sync_channel(1);
    let mut message = Message::Flush(done);
    for _ in 0..PATIENCE.as_millis() / 10 {
        match queue.try_send(message) {
            Ok(()) => {
                let _ = wait.recv_timeout(PATIENCE);
                return;
            }
            Err(TrySendError::Full(back)) => message = back,
            Err(TrySendError::Disconnected(_)) => return,
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Never waits.
fn send(line: Line) {
    let queue = QUEUE.get_or_init(|| {
        let (queue, lines) = sync_channel(WAITING);
        let writer = std::thread::Builder::new().name("log".into());
        // Without a thread, all lines are lost. That is not worth a crash.
        let _ = writer.spawn(move || write(&lines));
        queue
    });
    if queue.try_send(Message::Line(line)).is_err() {
        LOST.fetch_add(1, Relaxed);
    }
}

struct Logger;

/// How important a line is here. Other crates talk a lot about themselves: `wgpu` has
/// several lines for each frame, which are left out.
fn importance(level: Level, target: &str) -> Option<Level> {
    match level {
        _ if target.starts_with("memories") => Some(level),
        Level::Error | Level::Warn => Some(level),
        Level::Info => Some(Level::Debug),
        Level::Debug => Some(Level::Trace),
        Level::Trace => None,
    }
}

impl log::Log for Logger {
    fn enabled(&self, about: &log::Metadata) -> bool {
        let Levels { console, file } = levels();
        importance(about.level(), about.target()).is_some_and(|level| level <= console.max(file))
    }

    fn log(&self, record: &log::Record) {
        let Some(level) = importance(record.level(), record.target()) else {
            return;
        };
        let Levels { console, file } = levels();
        let (console, file) = (level <= console, level <= file);
        if console || file {
            send(Line {
                at: SystemTime::now(),
                level,
                thread: std::thread::current(),
                target: record.target().to_owned(),
                text: record.args().to_string(),
                console,
                file,
            });
        }
    }

    fn flush(&self) {
        flush();
    }
}

/// The thread that writes.
fn write(lines: &Receiver<Message>) {
    let mut file = SETUP
        .get()
        .and_then(|setup| setup.file.clone())
        .map(LogFile::new);
    let (mut to_console, mut to_file) = (String::new(), String::new());
    let mut quiet = 0;
    loop {
        let first = if quiet < QUIET {
            match lines.recv_timeout(Duration::ZERO) {
                Ok(first) => Some(first),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match lines.recv() {
                Ok(first) => Some(first),
                Err(_) => return,
            }
        };
        quiet = if first.is_some() { 0 } else { quiet + 1 };
        let mut waiting = Vec::new();
        // Not endlessly, if others are faster.
        for message in first.into_iter().chain(lines.try_iter()).take(WAITING) {
            match message {
                Message::Line(line) => {
                    let start = to_file.len();
                    put(&mut to_file, &line);
                    if line.console {
                        console::add(&mut to_console, line.level, &to_file[start..]);
                    }
                    if !line.file {
                        to_file.truncate(start);
                    }
                }
                Message::Flush(done) => waiting.push(done),
            }
        }
        let lost = LOST.swap(0, Relaxed);
        if lost > 0 {
            let start = to_file.len();
            let _ = writeln!(to_file, "{lost} lines are missing here: too many at once");
            console::add(&mut to_console, Level::Warn, &to_file[start..]);
        }
        if !to_console.is_empty() {
            console::write(&to_console);
            to_console.clear();
        }
        if !to_file.is_empty() {
            if let Some(file) = &mut file {
                file.write(&to_file);
            }
            to_file.clear();
        }
        for done in waiting {
            let _ = done.try_send(());
        }
        std::thread::sleep(GATHER);
    }
}

/// Year, month and day in the Gregorian calendar, from days since 1970.
fn date(days: i64) -> [i64; 3] {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day = days.rem_euclid(146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let (day, month) = (day - (153 * month + 2) / 5 + 1, (month + 2) % 12 + 1);
    [year + era * 400 + (month <= 2) as i64, month, day]
}

fn put(out: &mut String, line: &Line) {
    let since = line.at.duration_since(UNIX_EPOCH).unwrap_or_default();
    let seconds = since.as_secs();
    let [year, month, day] = date((seconds / 86_400) as i64);
    let (hour, minute, second) = (seconds / 3600 % 24, seconds / 60 % 60, seconds % 60);
    let millis = since.subsec_millis();
    let _ =
        write!(
        out,
        "{year}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}.{millis:03}Z {:<5} [{}] {}: ",
        line.level,
        line.thread.name().unwrap_or("other"),
        line.target.strip_prefix("memories_").unwrap_or(&line.target),
    );
    for (count, letter) in line.text.trim_end().chars().enumerate() {
        match letter {
            _ if count >= LONGEST => {
                out.push('…');
                break;
            }
            '\n' => out.push_str("\n    "),
            // Names of files could do things to a terminal.
            letter if letter.is_control() => out.push('\u{FFFD}'),
            letter => out.push(letter),
        }
    }
    out.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_the_calendar() {
        assert_eq!(date(0), [1970, 1, 1]);
        assert_eq!(date(19_782), [2024, 2, 29]);
        assert_eq!(date(19_783), [2024, 3, 1]);
        assert_eq!(date(20_818), [2026, 12, 31]);
        assert_eq!(date(20_819), [2027, 1, 1]);
    }

    #[test]
    fn a_line_cannot_look_like_others() {
        let line = Line {
            at: UNIX_EPOCH + Duration::from_millis(86_400_000 + 3_723_004),
            level: Level::Warn,
            thread: std::thread::current(),
            target: "memories_engine::work".into(),
            text: "one\ntwo \x1b[31m\n".into(),
            console: true,
            file: true,
        };
        let mut out = String::new();
        put(&mut out, &line);
        let (start, end) = out.split_once("] ").unwrap();
        assert!(
            start.starts_with("1970-01-02 01:02:03.004Z WARN  ["),
            "{out}"
        );
        assert_eq!(end, "engine::work: one\n    two \u{FFFD}[31m\n");
    }

    #[test]
    fn other_crates_are_less_important() {
        let [ours, theirs] = ["memories_ui::viewer", "wgpu_core::device"];
        assert_eq!(importance(Level::Trace, ours), Some(Level::Trace));
        assert_eq!(importance(Level::Error, theirs), Some(Level::Error));
        assert_eq!(importance(Level::Info, theirs), Some(Level::Debug));
        assert_eq!(importance(Level::Trace, theirs), None);
    }
}
