//! Which files are open right now, for the next start.
//!
//! A panic can be caught. A decoder of the system that reads memory which is not its own takes
//! the whole program down, and the system may end one that needs too much memory. After such an
//! end, the files that were open then are suspects:
//!
//! 1. From then on, suspects are opened one at a time, so that the next end has one cause only.
//! 2. One that is read without a failure is no longer a suspect.
//! 3. One that was open at two ends in a row is left out, and the user is told.
//!
//! A file that has changed, a new version of the program and a wish of the user end that.
//!
//! The notes are written over each other in one small file. They are not synced: that costs some
//! microseconds for a photo, and the system keeps what a dead process has written. Only a power
//! cut loses them, and that is the fault of no file.

use memories_log::{debug, warn};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, UNIX_EPOCH};

const RUNNING: &str = "running.bin";
const SUSPECTS: &str = "suspects.txt";
/// Of one note. A longer path is not noted.
const SLOT: usize = 2048;
/// Before the first note.
const HEAD: usize = 16;
/// An end before this counts as one at the start.
const SETTLED: Duration = Duration::from_secs(120);
/// Stands for everything that can be done with a file.
const ANY: &str = "*";
/// So many ends for one file, and it is left out.
const LEFT_OUT: u32 = 2;
/// Others do not wait for a suspect for longer.
const ALONE: Duration = Duration::from_secs(30);

/// What the first byte says. Nothing of it means that no process died.
const STARTING: u8 = b'S';
const SETTLED_DOWN: u8 = b'R';
/// Phones end programs that nobody looks at. That says nothing.
const BEHIND: u8 = b'B';

/// What happened before this start.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Past {
    /// The last process did not get to its end.
    pub died: bool,
    /// So many in a row ended soon after they had started.
    pub early: u32,
    /// Files that are left out from now on.
    pub left_out: Vec<PathBuf>,
}

/// What was done with a file, and the file.
type Key = (String, String);

#[derive(Clone, Debug, PartialEq, Eq)]
struct Suspect {
    ends: u32,
    /// Its size and when it was changed.
    was: (u64, u64),
}

#[derive(Default)]
struct State {
    file: Option<File>,
    taken: Vec<bool>,
    suspects: HashMap<Key, Suspect>,
    /// The suspect that is open, and how many times.
    alone: Option<(Key, usize)>,
    state: u8,
    early: u32,
}

/// One for each library that is open.
pub struct Journal {
    folder: PathBuf,
    version: String,
    state: Mutex<State>,
    let_go: Condvar,
    /// Ends the thread that notes that the start is over.
    settle: Mutex<Option<Sender<()>>>,
    tell: Mutex<Option<Tell>>,
}

/// Is told of a file that is left out from now on.
type Tell = Box<dyn Fn(PathBuf) + Send>;

impl std::fmt::Debug for Journal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Journal({})", self.folder.display())
    }
}

/// A file is open for as long as this is there.
#[derive(Debug)]
pub struct Inside {
    journal: Arc<Journal>,
    slot: Option<usize>,
    suspect: Option<Key>,
    /// If it was noted.
    key: Option<Key>,
}

fn seen(path: &str) -> (u64, u64) {
    let about = fs::metadata(path).ok();
    about.map_or((0, 0), |about| {
        let at = about.modified().ok();
        let at = at.and_then(|at| at.duration_since(UNIX_EPOCH).ok());
        (about.len(), at.unwrap_or_default().as_secs())
    })
}

/// The first byte and the notes of the file.
fn read_running(bytes: &[u8]) -> (u8, Vec<Key>) {
    let Some(head) = bytes.first() else {
        return (0, Vec::new());
    };
    let slots = bytes.get(HEAD..).unwrap_or_default().chunks(SLOT);
    let notes = slots.filter_map(|slot| {
        let length = u16::from_le_bytes([*slot.first()?, *slot.get(1)?]) as usize;
        let text = std::str::from_utf8(slot.get(2..2 + length)?).ok()?;
        let (step, path) = text.split_once('\0')?;
        Some((step.to_owned(), path.to_owned()))
    });
    (*head, notes.collect())
}

/// One suspect in each line. A path can have any character but these two in some systems.
fn line((step, path): &Key, suspect: &Suspect) -> String {
    let path = path.replace('\\', "\\\\").replace('\n', "\\n");
    let Suspect { ends, was } = suspect;
    format!("{ends}\t{}\t{}\t{step}\t{path}\n", was.0, was.1)
}

fn parse(line: &str) -> Option<(Key, Suspect)> {
    let mut parts = line.splitn(5, '\t');
    let ends = parts.next()?.parse().ok()?;
    let was = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    let step = parts.next()?.to_owned();
    let mut path = String::new();
    let mut letters = parts.next()?.chars();
    while let Some(letter) = letters.next() {
        path.push(match letter {
            '\\' => match letters.next()? {
                'n' => '\n',
                other => other,
            },
            other => other,
        });
    }
    Some(((step, path), Suspect { ends, was }))
}

impl Journal {
    /// Call when no other process has the library open. Looks at what the last one left.
    pub fn open(folder: &Path, version: &str) -> (Arc<Self>, Past) {
        let mut past = Past::default();
        let mut state = State {
            state: STARTING,
            ..Default::default()
        };
        let text = fs::read_to_string(folder.join(SUSPECTS)).unwrap_or_default();
        let mut lines = text.lines();
        let mut head = lines.next().unwrap_or_default().split('\t');
        // A new version may have better decoders.
        if head.next() == Some(version) {
            past.early = head.next().and_then(|n| n.parse().ok()).unwrap_or(0);
            state.suspects = lines.filter_map(parse).collect();
        }
        let running = fs::read(folder.join(RUNNING)).unwrap_or_default();
        let (how, notes) = read_running(&running);
        past.died = matches!(how, STARTING | SETTLED_DOWN);
        past.early = if how == STARTING { past.early + 1 } else { 0 };
        for key in notes.into_iter().filter(|_| past.died) {
            let was = seen(&key.1);
            let new = Suspect { ends: 0, was };
            let suspect = state.suspects.entry(key.clone()).or_insert(new.clone());
            if suspect.was != was {
                *suspect = new;
            }
            suspect.ends += 1;
            warn!("the program ended while it did this: {} {}", key.0, key.1);
            if suspect.ends == LEFT_OUT {
                past.left_out.push(key.1.into());
            }
        }
        past.left_out.sort();
        past.left_out.dedup();
        state.early = past.early;
        let journal = Self {
            folder: folder.to_owned(),
            version: version.to_owned(),
            state: Mutex::new(state),
            let_go: Condvar::new(),
            settle: Mutex::default(),
            tell: Mutex::default(),
        };
        {
            let mut state = journal.lock();
            journal.keep(&state);
            let made = File::create(folder.join(RUNNING)).and_then(|mut file| {
                file.write_all(&[STARTING; 1])?;
                Ok(file)
            });
            match made {
                Ok(file) => state.file = Some(file),
                Err(error) => debug!("nothing would be known about a crash: {error}"),
            }
        }
        let journal = Arc::new(journal);
        journal.settle_later();
        (journal, past)
    }

    /// Who is told of files that are left out because a decoder crashed.
    pub fn tell(&self, tell: impl Fn(PathBuf) + Send + 'static) {
        *self.tell.lock().unwrap_or_else(PoisonError::into_inner) = Some(Box::new(tell));
    }

    /// For libraries without a folder.
    pub fn none() -> Arc<Self> {
        Arc::new(Self {
            folder: PathBuf::new(),
            version: String::new(),
            state: Mutex::default(),
            let_go: Condvar::new(),
            settle: Mutex::default(),
            tell: Mutex::default(),
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn settle_later(self: &Arc<Self>) {
        let (stop, stopped) = channel::<()>();
        let journal = Arc::downgrade(self);
        let thread = std::thread::Builder::new().name("journal".into());
        let started = thread.spawn(move || {
            if stopped.recv_timeout(SETTLED) != Err(RecvTimeoutError::Timeout) {
                return;
            }
            if let Some(journal) = journal.upgrade() {
                journal.settled();
            }
        });
        if started.is_ok() {
            *self.settle.lock().unwrap_or_else(PoisonError::into_inner) = Some(stop);
        }
    }

    fn settled(&self) {
        let mut state = self.lock();
        if state.state == STARTING {
            self.say(&mut state, SETTLED_DOWN);
        }
    }

    fn say(&self, state: &mut State, how: u8) {
        state.state = how;
        if let Some(file) = &mut state.file {
            let _ = file
                .seek(SeekFrom::Start(0))
                .and_then(|_| file.write_all(&[how]));
        }
    }

    /// Whether the program is behind others, on a phone.
    pub fn set_behind(&self, behind: bool) {
        let mut state = self.lock();
        self.say(&mut state, if behind { BEHIND } else { SETTLED_DOWN });
    }

    /// Writes down the suspects.
    fn keep(&self, state: &State) {
        let file = self.folder.join(SUSPECTS);
        if state.suspects.is_empty() && state.early == 0 {
            let _ = fs::remove_file(file);
            return;
        }
        let all = state.suspects.iter();
        let all: String = all.map(|(key, suspect)| line(key, suspect)).collect();
        let text = format!("{}\t{}\n{all}", self.version, state.early);
        if let Err(error) = crate::whole::replace(&file, text.as_bytes()) {
            debug!("files that end the program are not remembered: {error}");
        }
    }

    /// Before a file is read for this purpose. `None` if it has taken the program down twice,
    /// and has to be left out. Can wait, but only after such an end.
    pub fn enter(self: &Arc<Self>, step: &str, path: &Path) -> Option<Inside> {
        let mut inside = Inside {
            journal: self.clone(),
            slot: None,
            suspect: None,
            key: None,
        };
        // What crashed before was another one.
        crate::fall::take_note();
        let mut state = self.lock();
        let Some(path) = path.to_str().filter(|_| state.file.is_some()) else {
            return Some(inside);
        };
        if !state.suspects.is_empty() {
            // One that has crashed is left out for every purpose.
            let keys = [ANY, step].map(|step| (step.to_owned(), path.to_owned()));
            let key = keys
                .into_iter()
                .find(|key| state.suspects.contains_key(key));
            let known = key.and_then(|key| Some((state.suspects.get(&key)?, key)));
            if let Some((suspect, key)) = known {
                if suspect.was != seen(path) {
                    state.suspects.remove(&key);
                    self.keep(&state);
                } else if suspect.ends >= LEFT_OUT {
                    return None;
                } else {
                    state = self.wait(state, &key);
                    inside.suspect = Some(key);
                }
            }
        }
        inside.slot = note(&mut state, step, path);
        inside.key = Some((step.to_owned(), path.to_owned()));
        Some(inside)
    }

    /// Until no other suspect is open.
    fn wait<'a>(&self, mut state: MutexGuard<'a, State>, key: &Key) -> MutexGuard<'a, State> {
        let started = Instant::now();
        while state.alone.as_ref().is_some_and(|(other, _)| other != key) {
            let Some(left) = ALONE.checked_sub(started.elapsed()) else {
                return state;
            };
            let waited = self.let_go.wait_timeout(state, left);
            state = waited.unwrap_or_else(PoisonError::into_inner).0;
        }
        let times = state.alone.take().map_or(0, |(_, times)| times);
        state.alone = Some((key.clone(), times + 1));
        state
    }

    /// Everything gets another chance.
    pub fn forgive(&self) {
        let mut state = self.lock();
        state.suspects.clear();
        state.early = 0;
        self.keep(&state);
    }

    /// The program ends in order, or the library is closed. What still runs does not count.
    pub fn close(&self) {
        drop(
            self.settle
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take(),
        );
        let mut state = self.lock();
        if state.file.take().is_none() {
            return;
        }
        state.early = 0;
        self.keep(&state);
        let _ = fs::remove_file(self.folder.join(RUNNING));
    }
}

/// Puts it into a free place of the file.
fn note(state: &mut State, step: &str, path: &str) -> Option<usize> {
    let length = step.len() + 1 + path.len();
    if length + 2 > SLOT {
        return None;
    }
    let slot = state.taken.iter().position(|taken| !taken);
    let slot = slot.unwrap_or_else(|| {
        state.taken.push(false);
        state.taken.len() - 1
    });
    let mut bytes = Vec::with_capacity(length + 2);
    bytes.extend((length as u16).to_le_bytes());
    bytes.extend(step.as_bytes());
    bytes.push(0);
    bytes.extend(path.as_bytes());
    let file = state.file.as_mut()?;
    let at = (HEAD + slot * SLOT) as u64;
    let written = file.seek(SeekFrom::Start(at));
    written.and_then(|_| file.write_all(&bytes)).ok()?;
    state.taken[slot] = true;
    Some(slot)
}

impl Drop for Inside {
    fn drop(&mut self) {
        if self.slot.is_none() && self.suspect.is_none() {
            return;
        }
        let mut state = self.journal.lock();
        if let Some(slot) = self.slot {
            if let Some(file) = &mut state.file {
                let at = (HEAD + slot * SLOT) as u64;
                let _ = file
                    .seek(SeekFrom::Start(at))
                    .and_then(|_| file.write_all(&[0; 2]));
            }
            state.taken[slot] = false;
        }
        // A crash that was contained says more than an end of the program, and once is enough.
        let crashed = self.key.take().filter(|_| crate::fall::take_note());
        let innocent = crashed.is_none();
        if let Some(key) = crashed {
            let was = seen(&key.1);
            let path = PathBuf::from(&key.1);
            let ends = LEFT_OUT;
            let key = (ANY.to_owned(), key.1);
            state.suspects.insert(key, Suspect { ends, was });
            self.journal.keep(&state);
            let tell = self.journal.tell.lock();
            if let Some(tell) = &*tell.unwrap_or_else(PoisonError::into_inner) {
                tell(path);
            }
        }
        let Some(key) = &self.suspect else { return };
        // The program is still there, so this one is innocent.
        if innocent && state.file.is_some() && state.suspects.remove(key).is_some() {
            self.journal.keep(&state);
        }
        if let Some((_, times)) = state.alone.as_mut().filter(|(other, _)| other == key) {
            *times -= 1;
            if *times == 0 {
                state.alone = None;
            }
        }
        self.journal.let_go.notify_all();
    }
}

#[cfg(test)]
fn notes(folder: &Path) -> (u8, Vec<Key>) {
    read_running(&fs::read(folder.join(RUNNING)).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering::SeqCst};

    /// A process that dies leaves the file, and what it has open.
    fn die(journal: &Arc<Journal>, open: &[(&str, &Path)]) {
        for (step, path) in open {
            std::mem::forget(journal.enter(step, path).unwrap());
        }
    }

    fn files(folder: &Path, names: &[&str]) -> Vec<PathBuf> {
        let all = names.iter().map(|name| folder.join(name));
        all.inspect(|file| fs::write(file, "photo").unwrap())
            .collect()
    }

    #[test]
    fn a_file_that_ends_the_program_twice_is_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        // Windows allows no such names.
        let odd = match cfg!(windows) {
            true => ["a b.jpg", "é.jpg", "d.jpg"],
            false => ["a\nb.jpg", "é\\c.jpg", "d.jpg"],
        };
        let all = files(folder, &odd);
        let start = || Journal::open(folder, "1");

        let (first, past) = start();
        assert_eq!(past, Past::default());
        die(&first, &[("view", &all[0]), ("view", &all[1])]);
        drop(first.enter("view", &all[2]).unwrap());
        assert_eq!(notes(folder).1.len(), 2);

        let (second, past) = start();
        assert!(past.died && past.left_out.is_empty());
        assert_eq!(past.early, 1);
        // Innocent.
        drop(second.enter("view", &all[1]).unwrap());
        die(&second, &[("view", &all[0]), ("view", &all[2])]);

        let (third, past) = start();
        assert_eq!(past.left_out, [all[0].clone()]);
        assert_eq!(past.early, 2);
        assert!(third.enter("view", &all[0]).is_none());
        assert!(third.enter("check", &all[0]).is_some(), "another step");
        assert!(third.enter("view", &all[2]).is_some());
        third.close();

        // It is told once, and left out for as long as it is the same.
        let (fourth, past) = start();
        assert_eq!(past, Past::default());
        assert!(fourth.enter("view", &all[0]).is_none());
        fs::write(&all[0], "another photo").unwrap();
        assert!(fourth.enter("view", &all[0]).is_some());
        fourth.close();
        assert!(!folder.join(RUNNING).exists() && !folder.join(SUSPECTS).exists());
    }

    #[test]
    fn a_wish_and_a_new_version_give_another_chance() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        let all = files(folder, &["a"]);
        let twice = || {
            die(&Journal::open(folder, "1").0, &[("view", &all[0])]);
            die(&Journal::open(folder, "1").0, &[("view", &all[0])]);
        };
        twice();
        let (journal, _) = Journal::open(folder, "1");
        assert!(journal.enter("view", &all[0]).is_none());
        journal.forgive();
        assert!(journal.enter("view", &all[0]).is_some());
        journal.close();
        twice();
        let (journal, past) = Journal::open(folder, "2");
        assert!(past.left_out.is_empty());
        assert!(journal.enter("view", &all[0]).is_some());
    }

    #[test]
    fn suspects_are_opened_one_at_a_time() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        let all = files(folder, &["a", "b"]);
        let (journal, _) = Journal::open(folder, "1");
        die(&journal, &[("view", &all[0]), ("view", &all[1])]);
        let (journal, _) = Journal::open(folder, "1");
        let first = journal.enter("view", &all[0]).unwrap();
        let again = journal.enter("view", &all[0]).unwrap();
        let ended = Arc::new(AtomicBool::new(false));
        let (theirs, file, seen) = (journal.clone(), all[1].clone(), ended.clone());
        let other = std::thread::spawn(move || {
            let inside = theirs.enter("view", &file).unwrap();
            assert!(seen.load(SeqCst), "it waits");
            drop(inside);
        });
        drop(again);
        std::thread::yield_now();
        ended.store(true, SeqCst);
        drop(first);
        other.join().unwrap();
        assert!(!folder.join(SUSPECTS).exists() || journal.lock().suspects.is_empty());
    }

    #[test]
    fn some_ends_say_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        let all = files(folder, &["a"]);
        // A phone has ended it.
        let (journal, _) = Journal::open(folder, "1");
        die(&journal, &[("view", &all[0])]);
        journal.set_behind(true);
        let (journal, past) = Journal::open(folder, "1");
        assert_eq!(past, Past::default());
        // It ran for long.
        journal.settled();
        let (journal, past) = Journal::open(folder, "1");
        assert!(past.died && past.early == 0);
        // Something still runs when the program ends in order.
        let inside = journal.enter("view", &all[0]);
        journal.close();
        drop(inside);
        assert_eq!(Journal::open(folder, "1").1, Past::default());
        // Files of others, and none at all.
        fs::write(folder.join(RUNNING), [b'S', 1, 2, 3]).unwrap();
        fs::write(folder.join(SUSPECTS), "1\tx\nhello\n").unwrap();
        assert!(Journal::open(folder, "1").1.died);
        let (nowhere, _) = Journal::open(&folder.join("none"), "1");
        assert!(nowhere.enter("view", &all[0]).is_some());
        assert!(Journal::none().enter("view", &all[0]).is_some());
    }
}
