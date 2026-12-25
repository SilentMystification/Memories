//! Reading whole photo files, read-only.

use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::ops::{Deref, Range};
use std::path::{Path, PathBuf};

/// Photo files larger than this are not opened.
const MAX_FILE: u64 = 1 << 30;
/// Direct access needs offsets, lengths and memory aligned to this.
const ALIGN: usize = 4096;

/// Contents of a file.
pub(crate) struct FileBytes {
    memory: Vec<u8>,
    /// The file within `memory`, which may start before it for alignment.
    file: Range<usize>,
}

impl Deref for FileBytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.memory[self.file.clone()]
    }
}

/// For photos that are read once, during an import. Bypasses the file cache of
/// the system where possible: that is faster on quick drives, and importing
/// terabytes does not push everything else out of memory.
pub(crate) fn read_once(path: &Path) -> Option<FileBytes> {
    // Network drives and some file systems do not support this.
    read_direct(path).or_else(|_| read_cached(path)).ok()
}

/// For photos that may be opened again soon.
pub(crate) fn read_cached(path: &Path) -> io::Result<FileBytes> {
    let file = File::open(path)?;
    let mut memory = Vec::with_capacity(checked_length(&file)?);
    file.take(MAX_FILE).read_to_end(&mut memory)?;
    let file = 0..memory.len();
    Ok(FileBytes { memory, file })
}

/// Without links, and with the letters as on the disk. Unchanged if there is nothing.
pub(crate) fn real_path(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_owned())
}

fn checked_length(file: &File) -> io::Result<usize> {
    let length = file.metadata()?.len();
    if length > MAX_FILE {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    Ok(length as usize)
}

fn read_direct(path: &Path) -> io::Result<FileBytes> {
    let mut options = OpenOptions::new();
    options.read(true);
    if !bypass_cache(&mut options) {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let mut file = options.open(path)?;
    let length = checked_length(&file)?;
    // One aligned block more, so that the last read can find the end.
    let room = length.next_multiple_of(ALIGN) + ALIGN;
    let mut memory = vec![0; room + ALIGN];
    let start = memory.as_ptr().align_offset(ALIGN);
    let buffer = &mut memory[start..start + room];
    let mut filled = 0;
    while filled < room {
        match file.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
        if filled % ALIGN != 0 {
            // Only the end of a file is not a whole block.
            break;
        }
    }
    if filled != length {
        // It is being written right now, or the drive behaves unusually.
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(FileBytes {
        memory,
        file: start..start + length,
    })
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
fn bypass_cache(options: &mut OpenOptions) -> bool {
    use std::os::unix::fs::OpenOptionsExt;
    const O_DIRECT: i32 = if cfg!(target_arch = "x86_64") {
        0x4000
    } else {
        0x1_0000
    };
    options.custom_flags(O_DIRECT);
    true
}

#[cfg(windows)]
fn bypass_cache(options: &mut OpenOptions) -> bool {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_FLAG_NO_BUFFERING: u32 = 0x2000_0000;
    options.custom_flags(FILE_FLAG_NO_BUFFERING);
    true
}

#[cfg(not(any(
    windows,
    all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
)))]
fn bypass_cache(_: &mut OpenOptions) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_testkit::Rng;

    #[test]
    fn both_ways_read_the_same() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("file");
        let mut rng = Rng(1);
        for length in [0, 1, 4095, 4096, 4097, 8192, 1 << 20, 3_000_001] {
            let bytes: Vec<u8> = (0..length).map(|_| rng.next_u64() as u8).collect();
            std::fs::write(&path, &bytes).unwrap();
            assert!(*read_cached(&path).unwrap() == bytes[..], "{length}");
            assert!(*read_once(&path).unwrap() == bytes[..], "{length}");
            match read_direct(&path) {
                Ok(direct) => assert!(*direct == bytes[..], "{length}"),
                Err(error) => eprintln!("no direct access here: {error}"),
            }
        }
        assert!(read_once(&dir.path().join("missing")).is_none());
    }
}
