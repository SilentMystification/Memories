//! Compares ways to read and write a drive, for the access patterns the app has.
//!
//! cargo run --release -p memories-testkit --example disk_speed -- DIR [GIGABYTES]
//!
//! Creates one file in DIR, which is deleted at the end. "direct" bypasses the
//! file cache of the system. Normal reads are only meaningful if that cache is
//! cold: on Linux, run as root so that this program can empty it. On Windows,
//! opening a file for direct access empties its cache.

#![allow(clippy::disallowed_methods)]

use memories_testkit::Rng;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

/// Direct access needs offsets, lengths and memory aligned to this.
const ALIGN: usize = 4096;
/// Longest time for one measurement.
const LIMIT: Duration = Duration::from_millis(1500);

#[cfg(target_os = "linux")]
fn direct(options: &mut OpenOptions) -> bool {
    use std::os::unix::fs::OpenOptionsExt;
    let o_direct = if cfg!(target_arch = "x86_64") {
        0x4000
    } else {
        0x1_0000
    };
    options.custom_flags(o_direct);
    true
}

#[cfg(windows)]
fn direct(options: &mut OpenOptions) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_FLAG_NO_BUFFERING: u32 = 0x2000_0000;
    options.custom_flags(FILE_FLAG_NO_BUFFERING);
    true
}

#[cfg(not(any(target_os = "linux", windows)))]
fn direct(_: &mut OpenOptions) -> bool {
    false
}

#[cfg(unix)]
fn read_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, buffer, offset)
}

#[cfg(windows)]
fn read_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(file, buffer, offset)
}

/// The aligned part of a buffer allocated with room to spare.
fn aligned(memory: &mut [u8], length: usize) -> &mut [u8] {
    let skip = memory.as_ptr().align_offset(ALIGN);
    &mut memory[skip..skip + length]
}

fn empty_cache(path: &Path) -> bool {
    if cfg!(target_os = "linux") {
        std::fs::write("/proc/sys/vm/drop_caches", "3").is_ok()
    } else if cfg!(windows) {
        let mut options = OpenOptions::new();
        direct(options.read(true));
        options.open(path).is_ok()
    } else {
        false
    }
}

/// Reads random blocks with several threads. Returns MB/s and reads per second.
fn reads(
    path: &Path,
    size: u64,
    block: usize,
    threads: usize,
    bypass: bool,
) -> io::Result<[f64; 2]> {
    let mut options = OpenOptions::new();
    options.read(true);
    if bypass && !direct(&mut options) {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let blocks = size / block as u64;
    // Every block at most once, so that nothing is read from memory.
    let mut order: Vec<u64> = (0..blocks).collect();
    let mut rng = Rng(9);
    for i in (1..order.len()).rev() {
        order.swap(i, rng.below(i as u64 + 1) as usize);
    }
    let next = AtomicUsize::new(0);
    let start = Instant::now();
    let done: Vec<io::Result<usize>> = std::thread::scope(|scope| {
        let work = || {
            // Windows does all with one handle one after the other.
            let file = options.open(path)?;
            let mut memory = vec![0; block + ALIGN];
            let buffer = aligned(&mut memory, block);
            let mut done = 0;
            while start.elapsed() < LIMIT {
                let Some(index) = order.get(next.fetch_add(1, Relaxed)) else {
                    break;
                };
                let mut filled = 0;
                while filled < block {
                    let offset = index * block as u64 + filled as u64;
                    match read_at(&file, &mut buffer[filled..], offset)? {
                        0 => return Err(io::ErrorKind::UnexpectedEof.into()),
                        n => filled += n,
                    }
                }
                done += 1;
            }
            Ok(done)
        };
        let handles: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let seconds = start.elapsed().as_secs_f64();
    let count = done.into_iter().sum::<io::Result<usize>>()? as f64;
    Ok([count * block as f64 / 1e6 / seconds, count / seconds])
}

/// Writes the file from start to end, flushing it to the drive once.
fn write(path: &Path, size: u64, block: usize, bypass: bool) -> io::Result<f64> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    if bypass && !direct(&mut options) {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let mut memory = vec![0; block + ALIGN];
    let buffer = aligned(&mut memory, block);
    // Incompressible, because some drives compress.
    let mut rng = Rng(4);
    for chunk in buffer.as_chunks_mut::<8>().0 {
        *chunk = rng.next_u64().to_le_bytes();
    }
    let mut file = options.open(path)?;
    let start = Instant::now();
    for _ in 0..size / block as u64 {
        file.write_all(buffer)?;
    }
    file.sync_data()?;
    Ok(size as f64 / 1e6 / start.elapsed().as_secs_f64())
}

fn main() -> io::Result<()> {
    let mut arguments = std::env::args().skip(1);
    let Some(dir) = arguments.next() else {
        eprintln!("usage: disk_speed DIR [GIGABYTES]");
        std::process::exit(2);
    };
    let gigabytes: u64 = arguments.next().and_then(|n| n.parse().ok()).unwrap_or(4);
    let size = gigabytes.max(1) << 30;
    let path = Path::new(&dir).join("memories-disk-speed.tmp");
    if path.exists() {
        return Err(io::Error::other(format!(
            "{} exists already",
            path.display()
        )));
    }
    let result = measure(&path, size);
    let _ = std::fs::remove_file(&path);
    result
}

fn measure(path: &Path, size: u64) -> io::Result<()> {
    for (name, block) in [("1 MB", 1 << 20), ("32 MB", 32 << 20)] {
        for bypass in [false, true] {
            let mode = if bypass { "direct" } else { "normal" };
            match write(path, size, block, bypass) {
                Ok(speed) => println!("write {name:>6} blocks, {mode}: {speed:7.0} MB/s"),
                Err(error) => println!("write {name:>6} blocks, {mode}: {error}"),
            }
        }
    }
    if !empty_cache(path) {
        println!("The file cache cannot be emptied here: normal reads look too fast.");
    }
    for (name, block) in [
        ("whole photos, 5 MB", 5 << 20),
        ("photo headers, 128 KB", 128 << 10),
        ("thumbnails, 4 KB", 4 << 10),
    ] {
        println!("\n{name:24} {:>20} {:>20}", "normal", "direct");
        for threads in [1, 2, 4, 8, 16, 32, 64] {
            print!("  {threads:2} at a time          ");
            for bypass in [false, true] {
                empty_cache(path);
                match reads(path, size, block, threads, bypass) {
                    Ok([speed, count]) => print!(" {speed:6.0} MB/s {count:7.0}/s"),
                    Err(error) => print!(" {error:>20}"),
                }
            }
            println!();
        }
    }
    Ok(())
}
