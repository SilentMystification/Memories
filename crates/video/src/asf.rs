//! WMV and ASF: objects with an identifier of 16 bytes and a length.

use crate::source::{at, le32, Source};
use crate::{Info, Taken};
use std::io::{Read, Seek};

const HEADER: [u8; 16] = *b"\x30\x26\xB2\x75\x8E\x66\xCF\x11\xA6\xD9\x00\xAA\x00\x62\xCE\x6C";
const FILE: [u8; 16] = *b"\xA1\xDC\xAB\x8C\x47\xA9\xCF\x11\x8E\xE4\x00\xC0\x0C\x20\x53\x65";
const STREAM: [u8; 16] = *b"\x91\x07\xDC\xB7\xB7\xA9\xCF\x11\x8E\xE6\x00\xC0\x0C\x20\x53\x65";
const VIDEO: [u8; 16] = *b"\xC0\xEF\x19\xBC\x4D\x5B\xCF\x11\xA8\xFD\x00\x80\x5F\x5C\x44\x2B";
/// Seconds from 1601 to 1970.
const START: i64 = 11_644_473_600;

pub fn is(head: &[u8]) -> bool {
    HEADER.starts_with(&head[..head.len().min(12)]) && head.len() >= 12
}

fn le64(data: &[u8], place: usize) -> Option<u64> {
    at(data, place).map(u64::from_le_bytes)
}

pub fn read<R: Read + Seek>(file: &mut Source<R>) -> Option<Info> {
    let size = le64(&file.up_to(0, 30), 16)?;
    let header = file.up_to(0, size.min(4 << 20) as usize);
    let mut out = Info::default();
    let mut rest = header.get(30..)?;
    while let Some(size) = le64(rest, 16) {
        let size = (size as usize).clamp(24, rest.len());
        let (object, next) = rest.split_at(size);
        rest = next;
        match at(object, 0)? {
            FILE => {
                // In parts of 100 nanoseconds, and milliseconds that are only for buffering.
                let (made, length) = (le64(object, 48)?, le64(object, 64)?);
                let before = le64(object, 80)?;
                let length = (length / 10_000).saturating_sub(before);
                out.duration = length.min(u32::MAX.into()) as u32;
                let seconds = (made / 10_000_000) as i64 - START;
                out.taken = Some(Taken::World(seconds)).filter(|_| seconds > 0);
            }
            STREAM if at(object, 24) == Some(VIDEO) && out.width == 0 => {
                // After two identifiers and five numbers.
                (out.width, out.height) = (le32(object, 78)?, le32(object, 82)?);
            }
            _ => {}
        }
    }
    Some(out)
}
