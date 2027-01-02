//! Gives files that were changed at random to what reads them. Few in the usual tests, and many
//! with `MEMORIES_CHAOS=100`, which GitHub does each night. What fails is the same each time for
//! a seed, and the file is kept in the folder `bad-files` of the temporary files, or in the one
//! that `MEMORIES_BAD_FILES` says. It belongs into a test once it is repaired.

use crate::Rng;
use std::path::PathBuf;

/// How many times more than in the usual tests.
pub fn times() -> u64 {
    let times = std::env::var("MEMORIES_CHAOS").ok();
    times.and_then(|times| times.parse().ok()).unwrap_or(1)
}

/// Where the search begins, so that each night looks at other files.
fn first_seed() -> u64 {
    let seed = std::env::var("MEMORIES_SEED").ok();
    seed.and_then(|seed| seed.parse().ok()).unwrap_or(1)
}

/// The file with some changes of the kinds that find mistakes: other bytes, sizes that are
/// much too large, a missing end, and parts that are missing or there twice.
pub fn damaged(file: &[u8], rng: &mut Rng) -> Vec<u8> {
    let mut out = file.to_vec();
    for _ in 0..1 + rng.below(4) {
        if out.is_empty() {
            return out;
        }
        // What describes the file is mostly at the beginning.
        let end = match rng.below(3) {
            0 => out.len() as u64,
            1 => (out.len() as u64).min(1024),
            _ => (out.len() as u64).min(128),
        };
        let at = rng.below(end) as usize;
        let count = (1 + rng.below(64) as usize).min(out.len() - at);
        match rng.below(8) {
            0 | 1 => out[at] = rng.next_u64() as u8,
            2 => out[at] ^= 1 << rng.below(8),
            3 | 4 => {
                let value = [0, 1, 0x7F, 0x80, 0xFF][rng.below(5) as usize];
                let size = [1, 2, 4, 8][rng.below(4) as usize];
                out[at..].iter_mut().take(size).for_each(|own| *own = value);
            }
            5 => out.truncate(at),
            6 => drop(out.drain(at..at + count)),
            _ => {
                let part = out[at..at + count].to_vec();
                out.splice(at..at, part);
            }
        }
    }
    out
}

/// Keeps the file that is read now if that fails.
struct Kept<'a> {
    name: &'a str,
    seed: u64,
    file: &'a [u8],
}

impl Kept<'_> {
    fn keep(&self, name: &str) -> PathBuf {
        let folder = std::env::var_os("MEMORIES_BAD_FILES").map(PathBuf::from);
        let folder = folder.unwrap_or_else(|| std::env::temp_dir().join("bad-files"));
        let path = folder.join(name);
        let _ = std::fs::create_dir_all(&folder);
        #[allow(clippy::disallowed_methods)]
        let _ = std::fs::write(&path, self.file);
        path
    }
}

impl Drop for Kept<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let path = self.keep(&format!("{}-{}", self.seed, self.name));
            eprintln!("seed {} of {}: {}", self.seed, self.name, path.display());
        }
    }
}

/// Has `read` look at each sample with changes, `rounds` times or many more at night. It fails
/// if `read` does.
pub fn search(samples: &[(&str, Vec<u8>)], rounds: u64, read: impl Fn(&str, &[u8]) + Sync) {
    const LANES: usize = 4;
    let (first, many) = (first_seed(), times() > 1);
    std::thread::scope(|scope| {
        for lane in 0..LANES {
            let read = &read;
            scope.spawn(move || {
                for (name, sample) in samples.iter().skip(lane).step_by(LANES) {
                    read(name, sample);
                    for seed in first..first + rounds * times() {
                        let file = damaged(sample, &mut Rng(seed));
                        let kept = Kept {
                            name,
                            seed,
                            file: &file,
                        };
                        if many {
                            // Also if the whole process ends.
                            kept.keep(&format!("reading-{lane}-{name}"));
                        }
                        read(name, &file);
                    }
                }
            });
        }
    });
}
