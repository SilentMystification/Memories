//! Pack files and positional file access.

use crate::format::{file_header, read_file_header, Kind, FILE_HEADER, PACK_MAGIC};
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// Where thumbnails are appended and read from any place.
pub trait Pack: Send + Sync {
    fn read(&self, buffer: &mut [u8], offset: u64) -> io::Result<()>;
    /// Returns once it would survive a power loss.
    fn append(&self, bytes: &[u8]) -> io::Result<()>;
}

impl Pack for File {
    fn read(&self, buffer: &mut [u8], offset: u64) -> io::Result<()> {
        read_at(self, buffer, offset)
    }

    fn append(&self, bytes: &[u8]) -> io::Result<()> {
        let mut file = self;
        io::Write::write_all(&mut file, bytes)?;
        self.sync_data()
    }
}

/// For a database without files.
impl Pack for Mutex<Vec<u8>> {
    fn read(&self, buffer: &mut [u8], offset: u64) -> io::Result<()> {
        let bytes = self.lock().unwrap_or_else(PoisonError::into_inner);
        let part = bytes
            .get(offset as usize..)
            .and_then(|b| b.get(..buffer.len()));
        buffer.copy_from_slice(part.ok_or(io::ErrorKind::UnexpectedEof)?);
        Ok(())
    }

    fn append(&self, bytes: &[u8]) -> io::Result<()> {
        self.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(bytes);
        Ok(())
    }
}

#[cfg(unix)]
pub fn read_at(file: &File, buffer: &mut [u8], offset: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, buffer, offset)
}

#[cfg(windows)]
pub fn read_at(file: &File, mut buffer: &mut [u8], mut offset: u64) -> io::Result<()> {
    while !buffer.is_empty() {
        match std::os::windows::fs::FileExt::seek_read(file, buffer, offset) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => {
                buffer = &mut buffer[n..];
                offset += n as u64;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

/// Makes newly created or renamed files survive a power loss.
pub fn sync_dir(dir: &Path) -> io::Result<()> {
    // Windows cannot open directories this way and does not need it.
    if cfg!(unix) {
        File::open(dir)?.sync_all()?;
    }
    Ok(())
}

pub fn pack_path(dir: &Path, kind: Kind, pack: u32) -> PathBuf {
    let name = match kind {
        Kind::Small => "small",
        Kind::Large => "large",
    };
    dir.join(format!("{name}-{pack:05}.pack"))
}

/// Numbers of all pack files in the directory, ascending.
pub fn list_packs(dir: &Path, kind: Kind) -> io::Result<Vec<u32>> {
    let prefix = match kind {
        Kind::Small => "small-",
        Kind::Large => "large-",
    };
    let mut packs = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let name = entry?.file_name();
        let number: Option<u32> = name
            .to_str()
            .and_then(|n| n.strip_prefix(prefix)?.strip_suffix(".pack"))
            .and_then(|n| n.parse().ok());
        packs.extend(number);
    }
    packs.sort_unstable();
    Ok(packs)
}

/// Appending needs `write` so that a new file can get its header.
pub fn open_pack(dir: &Path, kind: Kind, pack: u32) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .append(true)
        .open(pack_path(dir, kind, pack))
}

pub fn create_pack(dir: &Path, kind: Kind, pack: u32) -> io::Result<File> {
    let mut file = OpenOptions::new()
        .read(true)
        .append(true)
        .create_new(true)
        .open(pack_path(dir, kind, pack))?;
    io::Write::write_all(&mut file, &file_header(PACK_MAGIC))?;
    Ok(file)
}

pub fn has_pack_header(file: &File) -> bool {
    let mut header = [0; FILE_HEADER];
    read_at(file, &mut header, 0).is_ok() && read_file_header(&header, PACK_MAGIC).is_some()
}
