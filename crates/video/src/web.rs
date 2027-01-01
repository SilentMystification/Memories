//! Videos of the old web: FLV and OGV.

use crate::source::{at, be32, find, Source};
use crate::{time, Info, Taken};
use std::io::{Read, Seek};

pub fn is_flv(head: &[u8]) -> bool {
    head.starts_with(b"FLV\x01")
}

/// The numbers and texts that programs write at the start.
pub fn read_flv<R: Read + Seek>(file: &mut Source<R>) -> Option<Info> {
    let head = file.up_to(0, 256 << 10);
    let notes = &head[find(&head, b"onMetaData")?..];
    let value = |name: &str| {
        let name = [&(name.len() as u16).to_be_bytes()[..], name.as_bytes()].concat();
        notes.get(find(notes, &name)? + name.len()..)
    };
    let number = |name| {
        let value = value(name)?.strip_prefix(&[0])?;
        at(value, 0).map(f64::from_be_bytes)
    };
    let text = value("creationdate").or_else(|| value("creation_time"));
    let text = text.and_then(|text| {
        let length = u16::from_be_bytes(at(text.strip_prefix(&[2])?, 0)?) as usize;
        text.get(3..3 + length)
    });
    Some(Info {
        width: number("width")? as u32,
        height: number("height")? as u32,
        duration: (number("duration").unwrap_or(0.0) * 1000.0) as u32,
        taken: text.and_then(date),
        ..Default::default()
    })
}

fn date(text: &[u8]) -> Option<Taken> {
    let text = std::str::from_utf8(text).ok()?;
    let (seconds, _) = time::written(text)?;
    Some(match text.trim().ends_with('Z') {
        true => Taken::World(seconds),
        false => Taken::Local(seconds),
    })
}

pub fn is_ogg(head: &[u8]) -> bool {
    head.starts_with(b"OggS")
}

/// Only Theora, which nearly all of them have.
pub fn read_ogg<R: Read + Seek>(file: &mut Source<R>) -> Option<Info> {
    let head = file.up_to(0, 64 << 10);
    let start = find(&head, b"\x80theora")?;
    let about = head.get(start + 7..start + 42)?;
    let number = |at: usize| be32(about, at);
    let (rate, scale) = (number(15)? as u64, number(19)? as u64);
    let shift = (number(31)? >> 5 & 31) as u64;
    // The stream has a number, which is in front of each page.
    let page = head[..start]
        .windows(4)
        .rposition(|bytes| bytes == b"OggS")?;
    let stream: [u8; 4] = at(&head, page + 14)?;
    let tail = file.up_to(file.length.saturating_sub(256 << 10), 256 << 10);
    let pages = tail.windows(18);
    let pages = pages.filter(|page| page.starts_with(b"OggS") && page[14..] == stream);
    let places = pages.filter_map(|page| at(page, 6).map(u64::from_le_bytes));
    let last = places.filter(|place| *place != u64::MAX).last();
    // The last whole picture, and how many came after it.
    let pictures = last.map_or(0, |last| (last >> shift) + (last & ((1 << shift) - 1)));
    let length = pictures.saturating_mul(1000).saturating_mul(scale);
    Some(Info {
        width: number(7)? >> 8,
        height: number(10)? >> 8,
        duration: length.checked_div(rate).unwrap_or(0).min(u32::MAX.into()) as u32,
        ..Default::default()
    })
}
