//! Where the time goes when photos are copied from one folder to another one.
//!
//! cargo run --release -p memories-testkit --example copy_speed -- FROM_DIR TO_DIR
//!
//! Makes files of its own in a new folder inside of each, and deletes them at the end. Give two
//! folders on the drives in question.

#![allow(clippy::disallowed_methods)]

use memories_testkit::Rng;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::{Duration, Instant};

const PART: usize = 1 << 20;

fn make(path: &Path, size: usize, seed: u64) -> io::Result<()> {
    let mut rng = Rng(seed);
    let mut data = vec![0u8; size];
    for chunk in data.as_chunks_mut::<8>().0 {
        *chunk = rng.next_u64().to_le_bytes();
    }
    let mut file = File::create(path)?;
    file.write_all(&data)?;
    file.sync_all()
}

/// So that a file is read from the drive, and not from memory.
fn forget(path: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_NO_BUFFERING: u32 = 0x2000_0000;
        let mut options = File::options();
        let _ = options
            .read(true)
            .custom_flags(FILE_FLAG_NO_BUFFERING)
            .open(path);
    }
    #[cfg(not(windows))]
    let _ = path;
}

fn same(a: &Path, b: &Path) -> io::Result<bool> {
    let (mut a, mut b) = (File::open(a)?, File::open(b)?);
    let (mut left, mut right) = (vec![0; PART / 4], vec![0; PART / 4]);
    loop {
        let count = a.read(&mut left)?;
        if count == 0 {
            return Ok(b.read(&mut right)? == 0);
        }
        b.read_exact(&mut right[..count])?;
        if left[..count] != right[..count] {
            return Ok(false);
        }
    }
}

/// How long copying, flushing and comparing take.
fn copy(from: &Path, to: &Path) -> io::Result<[Duration; 3]> {
    let begun = Instant::now();
    fs::copy(from, to)?;
    let copied = begun.elapsed();
    File::options()
        .read(true)
        .write(true)
        .open(to)?
        .sync_all()?;
    let flushed = begun.elapsed();
    assert!(same(from, to)?);
    Ok([copied, flushed - copied, begun.elapsed() - flushed])
}

fn measure(from: &Path, to: &Path, count: usize, size: usize) -> io::Result<()> {
    println!("{count} files of {} KB:", size >> 10);
    let name = |i: usize| format!("{i}.bin");
    for i in 0..count {
        make(&from.join(name(i)), size, i as u64 + 1)?;
    }
    for threads in [1, 2, 4, 8, 1] {
        (0..count).for_each(|i| forget(&from.join(name(i))));
        let next = AtomicUsize::new(0);
        let begun = Instant::now();
        let work = || -> io::Result<[Duration; 3]> {
            let mut all = [Duration::ZERO; 3];
            while let Some(i) = Some(next.fetch_add(1, Relaxed)).filter(|i| *i < count) {
                let times = copy(&from.join(name(i)), &to.join(name(i)))?;
                all.iter_mut()
                    .zip(times)
                    .for_each(|(all, time)| *all += time);
            }
            Ok(all)
        };
        let times = std::thread::scope(|scope| {
            let all: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
            let all = all.into_iter().map(|one| one.join().unwrap());
            all.collect::<io::Result<Vec<_>>>()
        })?;
        let whole = begun.elapsed().as_secs_f64();
        let each = |i: usize| {
            let sum: Duration = times.iter().map(|own| own[i]).sum();
            sum.as_secs_f64() * 1e3 / count as f64
        };
        println!(
            "  {threads} at a time: {:6.0} files/s, {:5.0} MB/s. Each: copy {:.1} ms, flush {:.1} ms, compare {:.1} ms",
            count as f64 / whole,
            (count * size) as f64 / 1e6 / whole,
            each(0),
            each(1),
            each(2)
        );
        for i in 0..count {
            fs::remove_file(to.join(name(i)))?;
        }
    }
    for i in 0..count {
        fs::remove_file(from.join(name(i)))?;
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let mut places = std::env::args().skip(1).map(PathBuf::from);
    let (Some(from), Some(to)) = (places.next(), places.next()) else {
        eprintln!("usage: copy_speed FROM_DIR TO_DIR");
        std::process::exit(2);
    };
    let (from, to) = (from.join("memories-copy-from"), to.join("memories-copy-to"));
    // Nothing that is there already is touched.
    fs::create_dir(&from)?;
    let made = fs::create_dir(&to);
    let result = made.and_then(|()| {
        let result = measure(&from, &to, 1000, 200 << 10);
        let result = result.and_then(|()| measure(&from, &to, 150, 8 << 20));
        let _ = fs::remove_dir_all(&to);
        result
    });
    let _ = fs::remove_dir_all(&from);
    result
}
