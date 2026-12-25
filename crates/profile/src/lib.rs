//! Records how long parts of the program take, on all threads, to find out what is slow.
//!
//! ```
//! let _scope = memories_profile::scope("layout");
//! ```
//! measures until the end of the block. While nothing is recorded that costs one look
//! at an atomic number, so scopes can stay in the code. A recording is written as a
//! trace, which <https://ui.perfetto.dev> and `chrome://tracing` show on a time line,
//! and as a table to read.
//!
//! Names are fixed texts in the code and the only addition is a number, so a recording
//! never contains names of files, places or people.

use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Instant;

/// Scopes kept per thread, about 20 MB. What comes later is only counted.
const MOST: usize = 1 << 19;

static ON: AtomicBool = AtomicBool::new(false);
/// When the recording began, in nanoseconds since [`epoch`].
static BEGAN: AtomicU64 = AtomicU64::new(0);
static THREADS: Mutex<Vec<Arc<Thread>>> = Mutex::new(Vec::new());

struct Thread {
    name: String,
    /// Only its own thread adds to it, so nobody waits, except while it is collected.
    spans: Mutex<Spans>,
}

#[derive(Default)]
struct Spans {
    list: Vec<Span>,
    lost: u64,
}

/// Times are in nanoseconds since [`epoch`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Span {
    name: &'static str,
    start: u64,
    took: u64,
    /// How many things were worked on, if that was told.
    count: Option<u32>,
}

thread_local! {
    static OWN: OnceCell<Arc<Thread>> = const { OnceCell::new() };
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn now() -> u64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

/// Measures from its creation until it is dropped.
#[must_use = "it measures until it is dropped"]
pub struct Scope {
    name: &'static str,
    start: Option<u64>,
    count: Option<u32>,
}

/// Measures the rest of the block: `let _scope = scope("name");`
#[inline]
pub fn scope(name: &'static str) -> Scope {
    Scope {
        name,
        start: ON.load(Relaxed).then(now),
        count: None,
    }
}

impl Scope {
    /// Also notes how many things it is about, such as photos.
    pub fn of(mut self, count: usize) -> Self {
        self.count = Some(count.try_into().unwrap_or(u32::MAX));
        self
    }
}

impl Drop for Scope {
    #[inline]
    fn drop(&mut self) {
        if let Some(start) = self.start {
            let took = now() - start;
            keep(Span {
                name: self.name,
                start,
                took,
                count: self.count,
            });
        }
    }
}

#[cold]
fn keep(span: Span) {
    if !is_on() {
        return;
    }
    // Fails only while the thread ends.
    let _ = OWN.try_with(|own| {
        let thread = own.get_or_init(|| {
            let name = std::thread::current().name().unwrap_or("other").to_owned();
            let spans = Mutex::default();
            let thread = Arc::new(Thread { name, spans });
            lock(&THREADS).push(thread.clone());
            thread
        });
        let mut spans = lock(&thread.spans);
        if spans.list.len() < MOST {
            spans.list.push(span);
        } else {
            spans.lost += 1;
        }
    });
}

pub fn is_on() -> bool {
    ON.load(Relaxed)
}

/// Starts to record. Changes nothing if it does so already.
pub fn start() {
    if !is_on() {
        BEGAN.store(now(), Relaxed);
        ON.store(true, Relaxed);
    }
}

/// Stops recording. What was recorded waits for [`collect`]. Scopes that have not ended
/// are not part of it.
pub fn stop() {
    ON.store(false, Relaxed);
}

/// Takes what was recorded since the last start. Not for the UI thread.
pub fn collect() -> Recording {
    let began = BEGAN.load(Relaxed);
    let mut recording = Recording::default();
    lock(&THREADS).retain(|thread| {
        let Spans { mut list, lost } = std::mem::take(&mut *lock(&thread.spans));
        // The end of an earlier recording.
        list.retain(|span| span.start >= began);
        list.iter_mut().for_each(|span| span.start -= began);
        list.sort_by_key(|span| (span.start, u64::MAX - span.took));
        recording.lost += lost;
        if !list.is_empty() {
            recording.threads.push((thread.name.clone(), list));
        }
        // The thread itself has the other one.
        Arc::strong_count(thread) > 1
    });
    recording.threads.sort_by(|a, b| a.0.cmp(&b.0));
    recording
}

/// What all threads did.
#[derive(Default)]
pub struct Recording {
    threads: Vec<(String, Vec<Span>)>,
    lost: u64,
}

impl Recording {
    pub fn is_empty(&self) -> bool {
        self.threads.is_empty()
    }

    /// Writes the trace and the table into `folder`, with the next free number, and
    /// returns the path of the trace. The table has the same name and ends with `.txt`.
    pub fn save_into(&self, folder: &Path) -> io::Result<PathBuf> {
        std::fs::create_dir_all(folder)?;
        for number in 1.. {
            let path = folder.join(format!("profile-{number}.json"));
            let made = std::fs::File::options()
                .write(true)
                .create_new(true)
                .open(&path);
            match made {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                made => self.write_both(made?, &path)?,
            }
            return Ok(path);
        }
        unreachable!("there is always another number")
    }

    /// Writes the trace to `path`, replacing it, and the table beside it.
    pub fn save_as(&self, path: &Path) -> io::Result<()> {
        self.write_both(std::fs::File::create(path)?, path)
    }

    fn write_both(&self, trace: std::fs::File, path: &Path) -> io::Result<()> {
        let mut out = BufWriter::new(trace);
        self.write_trace(&mut out)?;
        out.flush()?;
        std::fs::write(path.with_extension("txt"), self.table())
    }

    /// In the "Trace Event Format" of Chrome: one complete event per scope, with times in
    /// microseconds.
    fn write_trace(&self, out: &mut impl Write) -> io::Result<()> {
        write!(out, "{{\"displayTimeUnit\":\"ms\",\"traceEvents\":[")?;
        let mut comma = "";
        for (id, (name, spans)) in self.threads.iter().enumerate() {
            let name = plain(name);
            write!(out, "{comma}\n{{\"name\":\"thread_name\",\"ph\":\"M\",\"pid\":1,\"tid\":{id},\"args\":{{\"name\":\"{name}\"}}}}")?;
            comma = ",";
            for span in spans {
                let (name, start) = (plain(span.name), span.start as f64 / 1e3);
                let took = span.took as f64 / 1e3;
                write!(out, ",\n{{\"name\":\"{name}\",\"ph\":\"X\",\"pid\":1,\"tid\":{id},\"ts\":{start:.3},\"dur\":{took:.3}")?;
                if let Some(count) = span.count {
                    write!(out, ",\"args\":{{\"count\":{count}}}")?;
                }
                write!(out, "}}")?;
            }
        }
        writeln!(out, "\n]}}")
    }

    /// One line for each name, those that took the most time in total first.
    pub fn table(&self) -> String {
        struct Row {
            own: u64,
            took: Vec<u64>,
        }
        let mut rows: BTreeMap<&str, Row> = BTreeMap::new();
        for (_, spans) in &self.threads {
            let own = own_times(spans);
            for (span, own) in spans.iter().zip(own) {
                let row = rows.entry(span.name).or_insert(Row {
                    own: 0,
                    took: Vec::new(),
                });
                row.own += own;
                row.took.push(span.took);
            }
        }
        let mut rows: Vec<_> = rows.into_iter().collect();
        let total = |row: &Row| row.took.iter().sum::<u64>();
        rows.sort_by_key(|(_, row)| std::cmp::Reverse(total(row)));
        let mut text = String::from(
            "Milliseconds. \"own\" is without the scopes inside. Threads run side by side, \
             so totals can exceed the time that passed.\n\n",
        );
        let head = ["name", "count", "total", "own", "mean", "95%", "longest"];
        let [name, count, all, own, mean, most, longest] = head;
        let _ = writeln!(
            text,
            "{name:<24}{count:>9}{all:>12}{own:>12}{mean:>10}{most:>10}{longest:>10}"
        );
        for (name, mut row) in rows {
            let (total, count) = (total(&row), row.took.len());
            row.took.sort_unstable();
            let ms = |nanos: u64| nanos as f64 / 1e6;
            let _ = writeln!(
                text,
                "{name:<24}{count:>9}{:>12.1}{:>12.1}{:>10.3}{:>10.3}{:>10.3}",
                ms(total),
                ms(row.own),
                ms(total) / count as f64,
                ms(row.took[(count * 95).div_ceil(100) - 1]),
                ms(row.took[count - 1]),
            );
        }
        if self.lost > 0 {
            let _ = writeln!(text, "\n{} later scopes had no room.", self.lost);
        }
        text
    }
}

/// The time of each scope of one thread without those directly inside it. They are in
/// the order of their start, and outer ones come before inner ones.
fn own_times(spans: &[Span]) -> Vec<u64> {
    let mut own: Vec<u64> = spans.iter().map(|span| span.took).collect();
    let mut open: Vec<usize> = Vec::new();
    for (index, span) in spans.iter().enumerate() {
        let ended = |outer: &usize| spans[*outer].start + spans[*outer].took <= span.start;
        while open.pop_if(|outer| ended(outer)).is_some() {}
        if let Some(&outer) = open.last() {
            own[outer] = own[outer].saturating_sub(span.took);
        }
        open.push(index);
    }
    own
}

/// Without anything that has a meaning in JSON.
fn plain(name: &str) -> String {
    let allowed = |c: &char| c.is_alphanumeric() || " -_:/.".contains(*c);
    name.chars().filter(allowed).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn span(name: &'static str, start: u64, took: u64) -> Span {
        Span {
            name,
            start,
            took,
            count: None,
        }
    }

    /// One test, because there is one recorder for the whole process.
    #[test]
    fn records_all_threads_only_while_it_is_on() {
        drop(scope("before"));
        start();
        {
            let _outer = scope("outer").of(3);
            let _inner = scope("inner");
            std::thread::sleep(Duration::from_millis(2));
        }
        let other = std::thread::Builder::new().name("wor\"ker-1".into());
        let other = other.spawn(|| drop(scope("elsewhere"))).unwrap();
        other.join().unwrap();
        let unfinished = scope("unfinished");
        stop();
        drop(unfinished);
        drop(scope("after"));

        let recording = collect();
        let names: Vec<Vec<&str>> = recording
            .threads
            .iter()
            .map(|(_, spans)| spans.iter().map(|span| span.name).collect())
            .collect();
        assert_eq!(names.len(), 2);
        assert!(names.contains(&vec!["outer", "inner"]), "{names:?}");
        assert!(names.contains(&vec!["elsewhere"]), "{names:?}");
        assert!(collect().is_empty(), "it was taken");

        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("profiles");
        let first = recording.save_into(&folder).unwrap();
        let second = recording.save_into(&folder).unwrap();
        assert_ne!(first, second, "nothing is replaced");
        let trace = std::fs::read_to_string(&first).unwrap();
        assert!(trace.contains("\"name\":\"worker-1\""), "{trace}");
        assert!(trace.contains("\"count\":3"), "{trace}");
        assert_eq!(trace.matches("\"ph\":\"X\"").count(), 3);
        let table = std::fs::read_to_string(first.with_extension("txt")).unwrap();
        assert!(table.contains("elsewhere"), "{table}");

        // The next one starts empty.
        start();
        drop(scope("again"));
        stop();
        let [(_, spans)] = &collect().threads[..] else {
            panic!("one thread");
        };
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].name, "again");
    }

    #[test]
    fn own_time_leaves_out_what_is_inside() {
        let spans = [
            span("frame", 0, 100),
            span("plan", 10, 50),
            span("upload", 20, 30),
            span("render", 60, 40),
            span("frame", 100, 10),
        ];
        assert_eq!(own_times(&spans), [10, 20, 30, 40, 10]);
        let recording = Recording {
            threads: vec![("main".into(), spans.to_vec())],
            lost: 7,
        };
        let table = recording.table();
        let names: Vec<_> = table.lines().skip(3).map(|l| l.split(' ').next()).collect();
        let expected = ["frame", "plan", "render", "upload", "", "7"].map(Some);
        assert_eq!(names, expected, "{table}");
    }

    #[test]
    #[ignore = "measurement"]
    fn measure_a_scope() {
        for on in [false, true] {
            if on {
                start();
            }
            let started = Instant::now();
            (0..500_000).for_each(|_| drop(std::hint::black_box(scope("x"))));
            println!("on: {on}, {:?} each", started.elapsed() / 500_000);
        }
        stop();
        collect();
    }
}
