//! MTS of AVCHD cameras: packets of 188 bytes, often with four more before each.

use crate::h264::{camera_notes, size, units};
use crate::source::{at, text, Source, MOST};
use crate::{time, Info, Taken};
use std::io::{Read, Seek, SeekFrom};

pub(crate) const PACKET: usize = 188;
/// The first pictures are in here.
pub(crate) const HEAD: usize = 2 << 20;
/// Has a time of the last pictures.
pub(crate) const TAIL: usize = 1 << 20;
/// Of a stream that is put together again.
const STREAM: usize = 256 << 10;

pub(crate) const H264: u8 = 0x1B;
/// Dolby Digital, for which many copies of Windows 11 have no decoder.
const DOLBY: u8 = 0x81;
/// Packets of this stream are skipped by everybody.
const NOTHING: u16 = 0x1FFF;

/// Where the first packet starts, and how far it is from one to the next.
pub fn layout<R: Read + Seek>(file: &mut Source<R>) -> Option<[usize; 2]> {
    let head = file.up_to(0, 4 + 5 * (PACKET + 4));
    let fits =
        |&[start, step]: &[usize; 2]| (0..5).all(|i| head.get(start + i * step) == Some(&0x47));
    [[0, PACKET], [4, PACKET + 4]].into_iter().find(fits)
}

pub(crate) struct Packet<'a> {
    pub stream: u16,
    /// Something new begins here.
    pub start: bool,
    pub data: &'a [u8],
}

pub(crate) fn packets(data: &[u8], [start, step]: [usize; 2]) -> impl Iterator<Item = Packet<'_>> {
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

/// The stream with the list of all streams of the first program.
fn programs(packet: &Packet) -> Option<u16> {
    let programs = table(packet)?.get(8..)?.as_chunks::<4>().0.iter();
    let mut programs = programs.map(|p| [[p[0], p[1]], [p[2], p[3]]].map(u16::from_be_bytes));
    let [_, list] = programs.find(|[program, _]| *program != 0)?;
    Some(list & 0x1FFF)
}

/// What such a list says about each stream, and where. The first byte is its type.
fn streams(table: &[u8]) -> impl Iterator<Item = (usize, &[u8])> {
    let about = at(table, 10).map_or(usize::MAX, |[high, low]: [u8; 2]| {
        12 + ((high as usize & 0x0F) << 8 | low as usize)
    });
    let mut next = about;
    std::iter::from_fn(move || {
        let start = next;
        let [_, _, _, high, low] = at(table, start)?;
        next = start + 5 + ((high as usize & 0x0F) << 8 | low as usize);
        Some((start, table.get(start..next)?))
    })
}

/// Of a stream in such a list.
fn number(stream: &[u8]) -> u16 {
    u16::from_be_bytes([stream[1], stream[2]]) & 0x1FFF
}

/// Number and type of the stream with the pictures.
pub(crate) fn video(data: &[u8], layout: [usize; 2]) -> Option<(u16, u8)> {
    let mut list = None;
    for packet in packets(data, layout).filter(|packet| packet.start) {
        if packet.stream == 0 && list.is_none() {
            list = Some(programs(&packet)?);
        } else if Some(packet.stream) == list {
            // MPEG-2, H.264, H.265 and VC-1.
            let pictures = |stream: &&[u8]| [0x02, H264, 0x24, 0xEA].contains(&stream[0]);
            let mut all = streams(table(&packet)?).map(|(_, stream)| stream);
            return all.find(pictures).map(|stream| (number(stream), stream[0]));
        }
    }
    None
}

/// When pictures are shown, in 1/90000 s.
pub(crate) fn shown(packet: &Packet) -> Option<u64> {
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

/// Hides the sound in Dolby Digital. A player that cannot decode it may refuse the whole video
/// otherwise. All else stays where it is, so nothing else has to know.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub struct Hidden {
    layout: [usize; 2],
    /// The one with the list of all streams.
    list: u16,
    sound: Vec<u16>,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl Hidden {
    /// What is hidden, for people.
    pub const NAME: &str = "Dolby Digital";

    /// `None` if there is no such sound in it.
    pub fn find<R: Read + Seek>(file: &mut Source<R>) -> Option<Self> {
        let layout = layout(file)?;
        let head = file.up_to(0, HEAD);
        let mut list = None;
        for packet in packets(&head, layout).filter(|packet| packet.start) {
            if packet.stream == 0 && list.is_none() {
                list = programs(&packet);
            } else if Some(packet.stream) == list {
                let table = table(&packet)?;
                let all = streams(table).filter(|(_, stream)| stream[0] == DOLBY);
                let sound: Vec<u16> = all.map(|(_, stream)| number(stream)).collect();
                return (!sound.is_empty()).then_some(Self {
                    layout,
                    list: packet.stream,
                    sound,
                });
            }
        }
        None
    }

    /// The first stream of sound that is hidden.
    pub(crate) fn first(&self) -> (u16, [usize; 2]) {
        (self.sound[0], self.layout)
    }

    /// Changes whole packets, the first of which begins with `data`.
    fn hide(&self, data: &mut [u8]) {
        let [start, step] = self.layout;
        for packet in data.chunks_exact_mut(step) {
            let packet = &mut packet[start..start + PACKET];
            if packet[0] != 0x47 {
                continue;
            }
            let stream = (packet[1] as u16 & 0x1F) << 8 | packet[2] as u16;
            if self.sound.contains(&stream) {
                let [high, low] = NOTHING.to_be_bytes();
                (packet[1], packet[2], packet[3]) = (high, low, 0x10);
            } else if stream == self.list && packet[1] & 0x40 != 0 {
                // One that cannot be read stays as it is.
                let _ = Self::shorten(packet);
            }
        }
    }

    /// Takes the sound out of the list of streams.
    fn shorten(packet: &mut [u8]) -> Option<()> {
        let skip = match packet[3] & 0x30 {
            0x10 => 0,
            0x30 => 1 + packet[4] as usize,
            _ => return None,
        };
        let inside = 4 + skip;
        let begin = inside + 1 + *packet.get(inside)? as usize;
        let old = {
            let packet = Packet {
                stream: 0,
                start: true,
                data: packet.get(inside..)?,
            };
            table(&packet)?.to_vec()
        };
        // A checksum follows it.
        if old.first() != Some(&2) || begin + old.len() + 4 > PACKET {
            return None;
        }
        let first = streams(&old).next()?.0;
        let mut new = old[..first].to_vec();
        for (_, stream) in streams(&old).filter(|(_, stream)| stream[0] != DOLBY) {
            new.extend(stream);
        }
        let length = new.len() - 3 + 4;
        new[1] = new[1] & 0xF0 | (length >> 8) as u8;
        new[2] = length as u8;
        let sum = checksum(&new);
        new.extend(sum.to_be_bytes());
        packet[begin..].fill(0xFF);
        packet[begin..begin + new.len()].copy_from_slice(&new);
        Some(())
    }
}

/// As the format says: without turning bits around.
fn checksum(data: &[u8]) -> u32 {
    data.iter().fold(!0, |sum, byte| {
        (0..8).fold(sum ^ (*byte as u32) << 24, |sum, _| {
            sum << 1 ^ if sum >> 31 == 1 { 0x04C1_1DB7 } else { 0 }
        })
    })
}

/// A file in which something is hidden.
#[cfg_attr(not(windows), allow(dead_code))]
pub struct Without<R> {
    file: R,
    hidden: Hidden,
    at: u64,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl<R: Read + Seek> Without<R> {
    pub fn new(file: R, hidden: Hidden) -> Self {
        let at = 0;
        Self { file, hidden, at }
    }
}

impl<R: Read + Seek> Read for Without<R> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let step = self.hidden.layout[1] as u64;
        // Only whole packets can be changed.
        let first = self.at / step * step;
        let before = (self.at - first) as usize;
        let count = (before + out.len().min(MOST)).next_multiple_of(step as usize);
        self.file.seek(SeekFrom::Start(first))?;
        let mut data = Vec::new();
        (&mut self.file).take(count as u64).read_to_end(&mut data)?;
        self.hidden.hide(&mut data);
        let data = data.get(before..).unwrap_or_default();
        let count = data.len().min(out.len());
        out[..count].copy_from_slice(&data[..count]);
        self.at += count as u64;
        Ok(count)
    }
}

impl<R: Read + Seek> Seek for Without<R> {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.at = match to {
            SeekFrom::Current(by) => self.at.checked_add_signed(by).ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::InvalidInput, "before the beginning")
            })?,
            other => self.file.seek(other)?,
        };
        Ok(self.at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Made with ffmpeg: interlaced H.264 and Dolby Digital in packets of 192 bytes.
    const CAMERA: &[u8] = include_bytes!("../tests/data/camera.mts");

    #[test]
    fn dolby_is_hidden_and_all_else_stays() {
        let source = |data| Source::new(std::io::Cursor::new(data)).unwrap();
        let hidden = Hidden::find(&mut source(CAMERA.to_vec())).unwrap();
        assert_eq!((hidden.list, &hidden.sound[..]), (0x0100, &[0x1100][..]));
        let mut all = Vec::new();
        let mut file = Without::new(std::io::Cursor::new(CAMERA), hidden.clone());
        file.read_to_end(&mut all).unwrap();
        assert_eq!(all.len(), CAMERA.len());
        let layout = hidden.layout;
        let kinds = |data: &[u8]| {
            let list = packets(data, layout).find(|p| p.stream == 0x0100 && p.start);
            let list = list.unwrap();
            let kinds: Vec<u8> = streams(table(&list).unwrap()).map(|(_, s)| s[0]).collect();
            // The checksum of a whole table with its checksum is zero.
            let [high, low] = at(list.data, 2).unwrap();
            let length = 3 + ((high as usize & 0x0F) << 8 | low as usize);
            assert_eq!(checksum(&list.data[1..1 + length]), 0);
            kinds
        };
        assert_eq!(
            (kinds(CAMERA), kinds(&all)),
            (vec![H264, DOLBY], vec![H264])
        );
        assert_eq!(video(&all, layout), video(CAMERA, layout));
        assert!(
            Hidden::find(&mut source(all.clone())).is_none(),
            "it is gone"
        );
        for (old, new) in CAMERA.chunks(192).zip(all.chunks(192)) {
            let stream = (old[5] as u16 & 0x1F) << 8 | old[6] as u16;
            match stream {
                0x1100 => assert_eq!(new[5..8], [0x1F, 0xFF, 0x10]),
                0x0100 => {}
                _ => assert_eq!(old, new),
            }
        }
        // The same wherever one begins to read.
        for (at, count) in [(0, 1), (1, 700), (191, 2), (5000, 192), (all.len() - 7, 99)] {
            file.seek(SeekFrom::Start(at as u64)).unwrap();
            let mut part = vec![0; count];
            let got = file.read(&mut part).unwrap();
            assert_eq!(got, count.min(all.len() - at));
            assert_eq!(part[..got], all[at..at + got]);
        }
        assert_eq!(file.seek(SeekFrom::End(0)).unwrap(), all.len() as u64);
        assert_eq!(file.read(&mut [0; 9]).unwrap(), 0);
    }

    #[test]
    fn damaged_lists_do_no_harm() {
        let hidden = Hidden {
            layout: [4, 192],
            list: 0x0100,
            sound: vec![0x1100],
        };
        let mut random = 7u32;
        let place = CAMERA
            .chunks(192)
            .position(|p| p[5] & 0x1F == 1 && p[6] == 0)
            .unwrap();
        for _ in 0..20_000 {
            let mut packet = CAMERA[place * 192..][..192].to_vec();
            for _ in 0..3 {
                random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                packet[7 + (random >> 8) as usize % 40] = (random >> 24) as u8;
            }
            hidden.hide(&mut packet);
            assert_eq!(packet.len(), 192);
        }
    }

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
