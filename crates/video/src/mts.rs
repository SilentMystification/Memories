//! MTS of AVCHD cameras: packets of 188 bytes, often with four more before each.

use crate::h264::{camera_notes, size, units};
use crate::source::{at, text, Source};
use crate::{time, Info, Taken};
use std::io::{Read, Seek};

const PACKET: usize = 188;
/// The first pictures are in here.
const HEAD: usize = 2 << 20;
/// Has a time of the last pictures.
const TAIL: usize = 1 << 20;
/// Of a stream that is put together again.
const STREAM: usize = 256 << 10;

const H264: u8 = 0x1B;

/// Where the first packet starts, and how far it is from one to the next.
pub fn layout<R: Read + Seek>(file: &mut Source<R>) -> Option<[usize; 2]> {
    let head = file.up_to(0, 4 + 5 * (PACKET + 4));
    let fits =
        |&[start, step]: &[usize; 2]| (0..5).all(|i| head.get(start + i * step) == Some(&0x47));
    [[0, PACKET], [4, PACKET + 4]].into_iter().find(fits)
}

struct Packet<'a> {
    stream: u16,
    /// Something new begins here.
    start: bool,
    data: &'a [u8],
}

fn packets(data: &[u8], [start, step]: [usize; 2]) -> impl Iterator<Item = Packet<'_>> {
    data.chunks_exact(step).filter_map(move |packet| {
        let packet = &packet[start..start + PACKET];
        let [sync, high, low, flags] = at(packet, 0)?;
        if sync != 0x47 || flags & 0x10 == 0 {
            return None;
        }
        let skip = if flags & 0x20 == 0 {
            0
        } else {
            1 + packet[4] as usize
        };
        Some(Packet {
            stream: (high as u16 & 0x1F) << 8 | low as u16,
            start: high & 0x40 != 0,
            data: packet.get(4 + skip..)?,
        })
    })
}

/// A table that fits into one packet.
fn table<'a>(packet: &Packet<'a>) -> Option<&'a [u8]> {
    let skip = 1 + *packet.data.first()? as usize;
    let table = packet.data.get(skip..)?;
    let [high, low] = at(table, 1)?;
    let length = (high as usize & 0x0F) << 8 | low as usize;
    // A checksum is at its end.
    table.get(..(3 + length).min(table.len()).checked_sub(4)?)
}

/// Number and type of the stream with the pictures.
fn video(data: &[u8], layout: [usize; 2]) -> Option<(u16, u8)> {
    let mut list = None;
    for packet in packets(data, layout).filter(|packet| packet.start) {
        if packet.stream == 0 && list.is_none() {
            let table = table(&packet)?;
            let programs = table.get(8..)?.as_chunks::<4>().0.iter();
            let first = programs
                .map(|p| {
                    [
                        u16::from_be_bytes([p[0], p[1]]),
                        u16::from_be_bytes([p[2], p[3]]),
                    ]
                })
                .find(|[program, _]| *program != 0);
            list = first.map(|[_, stream]| stream & 0x1FFF);
        } else if Some(packet.stream) == list {
            let table = table(&packet)?;
            let mut at = 12 + (table.get(10..12)?[0] as usize & 0x0F) * 256 + table[11] as usize;
            while let Some(&[kind, a, b, c, d]) = table.get(at..at + 5) {
                // MPEG-2, H.264, H.265 and VC-1.
                if [0x02, H264, 0x24, 0xEA].contains(&kind) {
                    return Some((u16::from_be_bytes([a, b]) & 0x1FFF, kind));
                }
                at += 5 + (c as usize & 0x0F) * 256 + d as usize;
            }
            return None;
        }
    }
    None
}

/// When pictures are shown, in 1/90000 s.
fn shown(packet: &Packet) -> Option<u64> {
    let head = at::<14>(packet.data, 0).filter(|_| packet.start)?;
    if head[..3] != [0, 0, 1] || head[7] & 0x80 == 0 {
        return None;
    }
    let [a, b, c, d, e] = [head[9], head[10], head[11], head[12], head[13]].map(u64::from);
    Some((a >> 1 & 7) << 30 | b << 22 | (c >> 1) << 15 | d << 7 | e >> 1)
}

pub fn read<R: Read + Seek>(file: &mut Source<R>) -> Option<Info> {
    let layout = layout(file)?;
    let head = file.up_to(0, HEAD);
    let (stream, kind) = video(&head, layout)?;
    let of_video = |packet: &Packet| packet.stream == stream;
    let first = packets(&head, layout)
        .filter(of_video)
        .find_map(|p| shown(&p));
    let step = layout[1] as u64;
    let tail = file.length.saturating_sub(TAIL as u64).div_ceil(step) * step;
    let tail = file.up_to(tail, TAIL);
    let last = packets(&tail, layout)
        .filter(of_video)
        .filter_map(|p| shown(&p))
        .last();
    // It starts again from zero after a day.
    let length = first
        .zip(last)
        .map(|(a, b)| b.wrapping_sub(a) & ((1 << 33) - 1));

    let mut out = Info {
        // Nearly all of them. Only read for the usual kind of stream.
        width: 1920,
        height: 1080,
        duration: length.map_or(0, |length| (length / 90) as u32),
        ..Default::default()
    };
    if kind != H264 {
        return Some(out);
    }
    let mut whole = Vec::new();
    let mut begun = false;
    for packet in packets(&head, layout).filter(of_video) {
        begun |= packet.start;
        if begun && whole.len() < STREAM {
            whole.extend_from_slice(packet.data);
        }
    }
    let (mut has_size, mut has_notes) = (false, false);
    for unit in units(&whole) {
        match unit.first().map(|first| first & 0x1F) {
            Some(7) if !has_size => {
                if let Some([width, height]) = size(&unit[1..]) {
                    (out.width, out.height, has_size) = (width, height, true);
                }
            }
            Some(6) if !has_notes => {
                if let Some(notes) = camera_notes(&unit) {
                    note(notes, &mut out);
                    has_notes = true;
                }
            }
            _ => {}
        }
        if has_size && has_notes {
            break;
        }
    }
    Some(out)
}

/// Two digits in one byte.
fn digits(byte: u8) -> Option<i64> {
    let (high, low) = (byte >> 4, byte & 15);
    (high < 10 && low < 10).then_some((high * 10 + low).into())
}

fn note(notes: &[u8], out: &mut Info) {
    let field = |tag: u8| {
        notes
            .as_chunks::<5>()
            .0
            .iter()
            .find(|note| note[0] == tag)
            .map(|n| &n[1..])
    };
    let time = || {
        let (day, hour) = (field(0x18)?, field(0x19)?);
        let parts = [day[1], day[2], day[3], hour[0], hour[1], hour[2], hour[3]];
        let [century, year, month, day, hour, minute, second] = parts.map(digits);
        time::seconds([
            century? * 100 + year?,
            month?,
            day?,
            hour?,
            minute?,
            second?,
        ])
    };
    out.taken = time().map(Taken::Local);
    out.make = field(0xE0).and_then(|make| match [make[0], make[1]] {
        // As in their photos.
        [0x01, 0x03] => Some("Panasonic".into()),
        [0x01, 0x08] => Some("SONY".into()),
        [0x10, 0x11] => Some("Canon".into()),
        [0x11, 0x04] => Some("JVC".into()),
        _ => None,
    });
    let model: Vec<u8> = (0xE4..=0xE6).filter_map(field).flatten().copied().collect();
    out.model = text(&model);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_of_cameras() {
        let mut notes = Vec::new();
        for (tag, value) in [
            (0x18, *b"\x40\x20\x24\x06"),
            (0x19, *b"\x03\x12\x30\x05"),
            (0xE0, *b"\x01\x08\x00\x00"),
            (0xE4, *b"DSC-"),
            (0xE5, *b"WX22"),
            (0xE6, *b"0\0\0\0"),
        ] {
            notes.push(tag);
            notes.extend(value);
        }
        let mut out = Info::default();
        note(&notes, &mut out);
        assert_eq!(out.taken, Some(Taken::Local(19_877 * 86_400 + 45_005)));
        assert_eq!(out.make.as_deref(), Some("SONY"));
        assert_eq!(out.model.as_deref(), Some("DSC-WX220"));
        assert_eq!(digits(0x1A), None);
    }
}
