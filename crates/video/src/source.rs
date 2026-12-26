//! Reading small parts of files that can be large and damaged.

use std::io::{Read, Seek, SeekFrom};

/// Nothing larger is ever read at once.
pub const MOST: usize = 16 << 20;

pub struct Source<R> {
    file: R,
    pub length: u64,
}

impl<R: Read + Seek> Source<R> {
    pub fn new(mut file: R) -> Option<Self> {
        let length = file.seek(SeekFrom::End(0)).ok()?;
        Some(Self { file, length })
    }

    /// As much as there is, up to `count` bytes. Memory is only taken for what is there.
    pub fn up_to(&mut self, at: u64, count: usize) -> Vec<u8> {
        let mut out = Vec::new();
        let count = count.min(MOST) as u64;
        if at < self.length && self.file.seek(SeekFrom::Start(at)).is_ok() {
            let _ = (&mut self.file).take(count).read_to_end(&mut out);
        }
        out
    }

    pub fn exactly<const N: usize>(&mut self, at: u64) -> Option<[u8; N]> {
        self.up_to(at, N).try_into().ok()
    }
}

/// Bytes at a place, if they are there.
pub fn at<const N: usize>(data: &[u8], at: usize) -> Option<[u8; N]> {
    data.get(at..at.checked_add(N)?)?.try_into().ok()
}

pub fn be16(data: &[u8], place: usize) -> Option<u16> {
    at(data, place).map(u16::from_be_bytes)
}

pub fn be32(data: &[u8], place: usize) -> Option<u32> {
    at(data, place).map(u32::from_be_bytes)
}

pub fn be64(data: &[u8], place: usize) -> Option<u64> {
    at(data, place).map(u64::from_be_bytes)
}

pub fn le32(data: &[u8], place: usize) -> Option<u32> {
    at(data, place).map(u32::from_le_bytes)
}

/// Where something is in there.
pub fn find(data: &[u8], what: &[u8]) -> Option<usize> {
    data.windows(what.len()).position(|part| part == what)
}

/// A name for people: up to the first zero, without what cannot be shown.
pub fn text(data: &[u8]) -> Option<String> {
    let data = data.split(|byte| *byte == 0).next()?;
    let text = String::from_utf8_lossy(&data[..data.len().min(256)]);
    let text: String = text.chars().filter(|c| !c.is_control()).take(64).collect();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}
