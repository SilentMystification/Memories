//! AVI: chunks with a name of four letters and a length, and lists of them.

use crate::source::{at, le32, text, Source, MOST};
use crate::{time, Info, Taken};
use std::io::{Read, Seek};

/// The pictures come after no more than this many headers.
const MOST_CHUNKS: u32 = 1024;
/// A picture is looked for in no more than this many, which are sounds and pictures.
const MOST_PARTS: u32 = 20_000;

#[derive(Default)]
struct Found {
    size: [u32; 2],
    streams: u32,
    /// Number of the stream with the pictures.
    video: Option<u32>,
    /// Pictures are as many as `rate` for each `scale` seconds.
    rate: u32,
    scale: u32,
    pictures: u32,
    is_jpeg: bool,
    taken: Option<i64>,
    /// Where the pictures and sounds are.
    movie: Option<[u64; 2]>,
}

impl Found {
    fn milliseconds(&self) -> u32 {
        let seconds = self.pictures as u64 * self.scale as u64;
        let ms = seconds.saturating_mul(1000).checked_div(self.rate.into());
        ms.map_or(0, |ms| ms.min(u32::MAX.into()) as u32)
    }
}

pub fn read<R: Read + Seek>(file: &mut Source<R>) -> Option<Info> {
    let found = headers(file)?;
    let [width, height] = found.size;
    Some(Info {
        width,
        height,
        duration: found.milliseconds(),
        taken: found.taken.map(Taken::Local),
        first_frame: picture(file, &found, 0),
        ..Default::default()
    })
}

pub fn frame<R: Read + Seek>(file: &mut Source<R>, after: u32) -> Option<Vec<u8>> {
    let found = headers(file)?;
    let number = after as u64 * found.rate as u64 / (found.scale.max(1) as u64 * 1000);
    let last = found.pictures.saturating_sub(1);
    picture(file, &found, number.min(last.into()) as u32)
}

fn headers<R: Read + Seek>(file: &mut Source<R>) -> Option<Found> {
    if !file.up_to(0, 12).ends_with(b"AVI ") {
        return None;
    }
    let mut found = Found::default();
    let mut left = MOST_CHUNKS;
    // Files larger than this format allows go on in others of these. The first is enough.
    let end = file.length;
    walk(file, 12, end, 0, &mut left, &mut found);
    found.video.is_some().then_some(found)
}

fn walk<R: Read + Seek>(
    file: &mut Source<R>,
    mut start: u64,
    end: u64,
    depth: u32,
    left: &mut u32,
    found: &mut Found,
) {
    while start + 8 <= end && *left > 0 {
        *left -= 1;
        let Some(head) = file.exactly::<8>(start) else {
            return;
        };
        let length = le32(&head, 4).unwrap_or(0) as u64;
        let inside = start + 8;
        let stop = (inside + length).min(end);
        let name = [head[0], head[1], head[2], head[3]];
        if name == *b"LIST" {
            match &file.up_to(inside, 4)[..] {
                b"movi" if found.movie.is_none() => found.movie = Some([inside + 4, stop]),
                b"hdrl" | b"strl" | b"INFO" if depth < 3 => {
                    walk(file, inside + 4, stop, depth + 1, left, found);
                }
                _ => {}
            }
        } else if name == *b"RIFF" {
            return;
        } else {
            let data = file.up_to(inside, (stop - inside).min(256) as usize);
            let _ = take(&name, &data, found);
        }
        start = inside + length + length % 2;
    }
}

fn take(name: &[u8; 4], data: &[u8], found: &mut Found) -> Option<()> {
    match name {
        b"avih" => {
            // Also there if a stream does not say it.
            (found.scale, found.rate) = (le32(data, 0)?, 1_000_000);
            found.pictures = le32(data, 16)?;
            found.size = [le32(data, 32)?, le32(data, 36)?];
        }
        b"strh" => {
            found.streams += 1;
            // Cameras for 3D have two. The first is that of the left eye.
            if at::<4>(data, 0)? == *b"vids" && found.video.is_none() {
                found.video = Some(found.streams - 1);
                found.is_jpeg = at::<4>(data, 4)?.eq_ignore_ascii_case(b"mjpg");
                let [scale, rate, _, pictures] = [20, 24, 28, 32].map(|i| le32(data, i));
                if let (Some(scale @ 1..), Some(rate @ 1..)) = (scale, rate) {
                    (found.scale, found.rate) = (scale, rate);
                }
                found.pictures = pictures.filter(|n| *n > 0).unwrap_or(found.pictures);
            }
        }
        b"strf" if found.video.is_some_and(|video| video + 1 == found.streams) => {
            found.is_jpeg |= at::<4>(data, 16)?.eq_ignore_ascii_case(b"mjpg");
            // Upside down if the height is negative.
            let height = le32(data, 8)? as i32;
            found.size = [le32(data, 4)?, height.unsigned_abs()];
        }
        b"IDIT" | b"ICRD" => {
            let text = text(data)?;
            let time = time::of_c(&text).or_else(|| Some(time::written(&text)?.0));
            found.taken = found.taken.or(time);
        }
        _ => {}
    }
    Some(())
}

/// Where the pictures of a video are, in their order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frames {
    pub width: u32,
    pub height: u32,
    /// Place in the file and length. One can be there several times in a row.
    pub places: Vec<(u64, u32)>,
    /// So many pictures are shown in so many seconds.
    pub rate: u32,
    pub scale: u32,
    /// There is sound as well, which is not read.
    pub has_sound: bool,
}

impl Frames {
    /// Milliseconds until a picture is shown, or until the end.
    pub fn time(&self, number: usize) -> u32 {
        let ms = number as u64 * 1000 * self.scale as u64 / self.rate.max(1) as u64;
        ms.min(u32::MAX as u64) as u32
    }

    /// The picture that is shown at this time.
    pub fn at(&self, milliseconds: u32) -> usize {
        let per = self.scale.max(1) as u64 * 1000;
        let number = milliseconds as u64 * self.rate as u64 / per;
        (number as usize).min(self.places.len().saturating_sub(1))
    }
}

/// Hours of video. Files with more are damaged, or too large for this format.
const MOST_FRAMES: usize = 1 << 20;

pub fn frames<R: Read + Seek>(file: &mut Source<R>) -> Option<Frames> {
    let found = headers(file)?;
    let video = found.video.filter(|video| found.is_jpeg && *video < 100)?;
    let [mut start, end] = found.movie?;
    let digits = [b'0' + (video / 10) as u8, b'0' + (video % 10) as u8];
    let mut places: Vec<(u64, u32)> = Vec::new();
    let mut has_sound = false;
    // Each step goes on by eight bytes or more, so this ends.
    while places.len() < MOST_FRAMES && start + 8 <= end {
        let Some(head) = file.exactly::<8>(start) else {
            break;
        };
        let length = le32(&head, 4)?;
        if head.starts_with(b"LIST") {
            start += 12;
            continue;
        }
        if head[..2] == digits && matches!(&head[2..4], b"dc" | b"db") {
            let place = match length {
                0 => places.last().copied(),
                _ => (length as usize <= MOST).then_some((start + 8, length)),
            };
            places.extend(place);
        }
        has_sound |= &head[2..4] == b"wb";
        start += 8 + length as u64 + length as u64 % 2;
    }
    let [width, height] = found.size;
    let (rate, scale) = (found.rate, found.scale);
    let usable = !places.is_empty() && rate > 0 && scale > 0 && width > 0 && height > 0;
    usable.then_some(Frames {
        width,
        height,
        places,
        rate,
        scale,
        has_sound,
    })
}

/// A picture by its number, or the last one that there is before.
fn picture<R: Read + Seek>(file: &mut Source<R>, found: &Found, number: u32) -> Option<Vec<u8>> {
    let video = found.video.filter(|video| found.is_jpeg && *video < 100)?;
    let [mut start, end] = found.movie?;
    let digits = [b'0' + (video / 10) as u8, b'0' + (video % 10) as u8];
    let mut last = None;
    let mut count = 0;
    for _ in 0..MOST_PARTS {
        let Some(head) = (start + 8 <= end)
            .then(|| file.exactly::<8>(start))
            .flatten()
        else {
            break;
        };
        let length = le32(&head, 4)? as u64;
        // Some put what belongs together into a list of its own.
        if head.starts_with(b"LIST") {
            start += 12;
            continue;
        }
        // One of no length stands for the same picture again.
        if head[..2] == digits && matches!(&head[2..4], b"dc" | b"db") {
            if length > 0 {
                last = Some((start + 8, length));
            }
            if count >= number && last.is_some() {
                break;
            }
            count += 1;
        }
        start += 8 + length + length % 2;
    }
    let (at, length) = last.filter(|(_, length)| *length <= MOST as u64)?;
    let data = file.up_to(at, length as usize);
    (data.len() as u64 == length && data.starts_with(&[0xFF, 0xD8])).then_some(data)
}
