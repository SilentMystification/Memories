//! MP4, MOV and 3GP: boxes in boxes, each with its length and a name of four letters.

use crate::source::{at, be16, be32, be64, find, text, Source};
use crate::{time, Info, Taken};
use std::io::{Read, Seek};

/// No real file has nearly as many that are looked at.
const MOST_BOXES: u32 = 4096;
/// The deepest one that is needed is `moov/trak/mdia/minf/stbl/stsd`.
const DEEPEST: u32 = 8;
/// Enough for all that is read as a whole.
const PAYLOAD: usize = 64 << 10;
/// From 1904, where these files start to count, to 1970.
const SINCE_1904: i64 = 2_082_844_800;

#[derive(Default)]
struct Found {
    /// Milliseconds.
    duration: Option<u64>,
    /// Units per second in which lengths are given.
    scale: u32,
    tracks: Vec<Track>,
    /// Seconds since 1970, as `mvhd` has them.
    created: Option<i64>,
    /// With what the clock showed there, which is better.
    local: Option<i64>,
    /// In world time, by its own words.
    world: Option<i64>,
    /// The clock of this camera only knows the time where it is.
    clock_is_local: bool,
    make: Option<String>,
    model: Option<String>,
    location: Option<[i32; 2]>,
    /// Names of the entries of a list, in `moov/meta`.
    keys: Vec<String>,
}

#[derive(Default)]
struct Track {
    is_video: bool,
    size: [u32; 2],
    /// Pixels as they are stored.
    stored: [u32; 2],
    rotation: u16,
}

pub fn read<R: Read + Seek>(file: &mut Source<R>) -> Option<Info> {
    let mut found = Found::default();
    let mut left = MOST_BOXES;
    let end = file.length;
    walk(file, 0, end, &[], &mut left, &mut found);
    let video = found.tracks.iter().find(|track| track.is_video)?;
    let [mut width, mut height] = match video.size {
        [0, _] | [_, 0] => video.stored,
        size => size,
    };
    if video.rotation % 180 != 0 {
        (width, height) = (height, width);
    }
    let taken = match (found.local, found.world, found.created) {
        (Some(local), ..) => Some(Taken::Local(local)),
        (_, Some(world), _) => Some(Taken::World(world)),
        (.., Some(created)) if found.clock_is_local => Some(Taken::Local(created)),
        (.., Some(created)) => Some(Taken::World(created)),
        _ => None,
    };
    Some(Info {
        width,
        height,
        rotation: video.rotation,
        duration: found
            .duration
            .map_or(0, |ms| ms.min(u32::MAX as u64) as u32),
        taken,
        make: found.make,
        model: found.model,
        location: found.location,
        first_frame: None,
    })
}

/// Looks at all boxes between two places. `path` has the names of those around them.
fn walk<R: Read + Seek>(
    file: &mut Source<R>,
    mut start: u64,
    end: u64,
    path: &[[u8; 4]],
    left: &mut u32,
    found: &mut Found,
) {
    while start.checked_add(8).is_some_and(|after| after <= end) {
        let Some(rest) = left.checked_sub(1) else {
            return;
        };
        *left = rest;
        let Some(head) = file.exactly::<8>(start) else {
            return;
        };
        let name = [head[4], head[5], head[6], head[7]];
        let (mut inside, length) = match be32(&head, 0).unwrap_or(0) {
            // Up to the end.
            0 => (start + 8, end - start),
            1 => match file.exactly::<8>(start + 8) {
                Some(length) => (start + 16, u64::from_be_bytes(length)),
                None => return,
            },
            length => (start + 8, length as u64),
        };
        let Some(after) = start.checked_add(length).filter(|after| *after >= inside) else {
            return;
        };
        // One that was cut off can still have what is needed at its beginning.
        let stop = after.min(end);
        if stop < inside {
            return;
        }
        let deeper = match (&name, path) {
            (b"moov", []) => true,
            // Of a whole file, a track or, by Sony, beside all of them.
            (b"udta", [_] | [_, _]) | (b"trak" | b"mvex", [_]) => true,
            (b"mdia", [_, _]) | (b"minf", [.., _]) | (b"stbl", [.., _]) => true,
            (b"meta", [] | [_] | [_, _]) => {
                // QuickTime leaves out four bytes that others have.
                let plain = file.up_to(inside + 4, 4) == *b"hdlr";
                inside += if plain { 0 } else { 4 };
                true
            }
            (b"ilst", [.., _]) => true,
            (_, [.., list]) => list == b"ilst",
            _ => false,
        };
        if name == *b"trak" && path.len() == 1 {
            found.tracks.push(Track::default());
        }
        if deeper && path.len() < DEEPEST as usize {
            let mut path = path.to_vec();
            path.push(name);
            walk(file, inside, stop, &path, left, found);
        } else if wanted(&name, path) {
            let data = file.up_to(inside, (stop - inside).min(PAYLOAD as u64) as usize);
            take(&name, &data, path, found);
        }
        start = after;
    }
}

fn wanted(name: &[u8; 4], path: &[[u8; 4]]) -> bool {
    const HEADERS: [&[u8; 4]; 6] = [b"mvhd", b"mehd", b"tkhd", b"hdlr", b"stsd", b"keys"];
    match path.last() {
        None => false,
        Some(b"udta") => true,
        Some(b"meta") => name == b"xml " || name == b"keys",
        Some(_) => HEADERS.contains(&name) || name == b"data",
    }
}

fn take(name: &[u8; 4], data: &[u8], path: &[[u8; 4]], found: &mut Found) {
    // Nothing in a damaged one is worth more than what there is already.
    let _ = match name {
        b"mvhd" => movie(data, found),
        b"mehd" => fragments(data, found),
        b"tkhd" => track(data, found),
        b"hdlr" if path.last() == Some(b"mdia") => handler(data, found),
        b"stsd" => stored(data, found),
        b"keys" => keys(data, found),
        b"data" => entry(data, path, found),
        b"xml " => sony(data, found),
        _ => user_data(name, data, found),
    };
}

fn movie(data: &[u8], found: &mut Found) -> Option<()> {
    let long = data.first()? == &1;
    let (created, scale, duration) = if long {
        (be64(data, 4)?, be32(data, 20)?, be64(data, 24)?)
    } else {
        let duration = be32(data, 16)?;
        let known = duration != u32::MAX;
        (
            be32(data, 4)?.into(),
            be32(data, 12)?,
            if known { duration.into() } else { 0 },
        )
    };
    // Some count from 1970, which is wrong, but nothing was recorded before that.
    let since_1904 = i64::try_from(created).ok().filter(|created| *created > 0);
    found.created = since_1904.map(|created| match created - SINCE_1904 {
        early if early < 0 => created,
        right => right,
    });
    if scale > 0 && duration > 0 && duration != u64::MAX {
        found.duration =
            Some((duration as u128 * 1000 / scale as u128).min(u64::MAX.into()) as u64);
    }
    found.scale = scale;
    Some(())
}

/// The length of a file that was written in pieces.
fn fragments(data: &[u8], found: &mut Found) -> Option<()> {
    let long = data.first()? == &1;
    let duration = if long {
        be64(data, 4)?
    } else {
        be32(data, 4)?.into()
    };
    if found.duration.is_none() && found.scale > 0 {
        let ms = duration as u128 * 1000 / found.scale as u128;
        found.duration = Some(ms.min(u64::MAX.into()) as u64);
    }
    Some(())
}

fn track(data: &[u8], found: &mut Found) -> Option<()> {
    let track = found.tracks.last_mut()?;
    let matrix = if data.first()? == &1 { 52 } else { 40 };
    let part = |i: usize| be32(data, matrix + 4 * i).map(|part| (part as i32).signum());
    track.rotation = match (part(0)?, part(1)?, part(3)?, part(4)?) {
        (0, 1, -1, 0) => 90,
        (-1, 0, 0, -1) => 180,
        (0, -1, 1, 0) => 270,
        _ => 0,
    };
    // With 16 bits after the point.
    track.size = [
        be32(data, matrix + 36)? >> 16,
        be32(data, matrix + 40)? >> 16,
    ];
    Some(())
}

fn handler(data: &[u8], found: &mut Found) -> Option<()> {
    let track = found.tracks.last_mut()?;
    track.is_video = at::<4>(data, 8)? == *b"vide";
    found.clock_is_local |= find(&data[..data.len().min(64)], b"GoPro").is_some();
    Some(())
}

fn stored(data: &[u8], found: &mut Found) -> Option<()> {
    let track = found.tracks.last_mut()?;
    track.stored = [be16(data, 40)?.into(), be16(data, 42)?.into()];
    Some(())
}

/// Names of what follows in `ilst`.
fn keys(data: &[u8], found: &mut Found) -> Option<()> {
    let mut at = 8;
    found.keys.clear();
    while found.keys.len() < 256 {
        let length = be32(data, at)? as usize;
        let name = data.get(at + 8..at.checked_add(length)?)?;
        found.keys.push(String::from_utf8_lossy(name).into_owned());
        at += length.max(8);
    }
    Some(())
}

/// A value in `ilst`: its type, its language and what it says.
fn entry(data: &[u8], path: &[[u8; 4]], found: &mut Found) -> Option<()> {
    let value = text(data.get(8..)?)?;
    let name = path.last()?;
    let key = (u32::from_be_bytes(*name) as usize)
        .checked_sub(1)
        .and_then(|i| found.keys.get(i));
    match key.map(String::as_str) {
        Some("com.apple.quicktime.creationdate") => date(&value, found),
        Some("com.apple.quicktime.make" | "com.android.manufacturer") => {
            found.make = Some(value);
        }
        Some("com.apple.quicktime.model" | "com.android.model") => found.model = Some(value),
        Some("com.apple.quicktime.location.ISO6709") => {
            found.location = place(&value).or(found.location);
        }
        Some(_) => {}
        None if name == b"\xA9day" => date(&value, found),
        None => {}
    }
    Some(())
}

fn date(value: &str, found: &mut Found) {
    match time::written(value) {
        Some((time, true)) => found.local = Some(time),
        Some((time, false)) if value.trim_end().ends_with('Z') => {
            found.world.get_or_insert(time);
        }
        Some((time, false)) => {
            found.local.get_or_insert(time);
        }
        None => {}
    }
}

/// What makers of cameras and phones write.
fn user_data(name: &[u8; 4], data: &[u8], found: &mut Found) -> Option<()> {
    // Its length and language come first.
    let written = || {
        let length = be16(data, 0)? as usize;
        text(data.get(4..4 + length.min(data.len().checked_sub(4)?))?)
    };
    match name {
        b"\xA9xyz" => found.location = place(&written()?).or(found.location),
        b"\xA9day" => date(&written()?, found),
        b"\xA9mak" => found.make = written(),
        b"\xA9mod" => found.model = written(),
        // Of the standard for phones. Longitude is first, with 16 bits after the point.
        b"loci" => {
            let rest = data.get(6..)?;
            let after = rest.iter().position(|byte| *byte == 0)? + 2;
            let part = |i| Some(be32(rest, after + i)? as i32 as f64 / 65536.0);
            found.location = known([part(4)?, part(0)?]).or(found.location);
        }
        // Samsung has a list of its own in here.
        b"smta" => {
            let model = text(data.get(find(data, b"mdln")? + 4..)?)?;
            found.make.get_or_insert("samsung".into());
            found.model.get_or_insert(model);
        }
        b"GPMF" => {
            found.clock_is_local = true;
            let name = find(data, b"MINF")?;
            // Its type, the size of one and how many there are.
            let [_, size, high, low] = at(data, name + 4)?;
            let length = size as usize * u16::from_be_bytes([high, low]) as usize;
            let model = data.get(name + 8..name + 8 + length.min(64))?;
            found.make = Some("GoPro".into());
            found.model = text(model);
        }
        b"NCDT" => nikon(data, found)?,
        _ => {}
    }
    Some(())
}

/// Nikon: a list of numbers with their type, count and value.
fn nikon(data: &[u8], found: &mut Found) -> Option<()> {
    let mut place = find(data, b"NCTG")? + 4;
    for _ in 0..256 {
        let tag = be32(data, place)?;
        let kind = be16(data, place + 4)?;
        let size = [1, 1, 1, 2, 4, 8, 1, 1, 2, 4, 8];
        let length = be16(data, place + 6)? as usize * size.get(kind as usize)?;
        let value = data.get(place + 8..place + 8 + length)?;
        match tag {
            1 => found.make = text(value),
            2 => found.model = text(value),
            // When it was recorded comes after when it was digitized, and is better.
            0x11 | 0x12 => {
                let time = text(value).and_then(|value| time::written(&value));
                found.local = time.map(|(time, _)| time).or(found.local);
            }
            _ => {}
        }
        place += 8 + length;
    }
    Some(())
}

/// Sony: a document in XML. Only two things in it are of interest.
fn sony(data: &[u8], found: &mut Found) -> Option<()> {
    let text = String::from_utf8_lossy(data);
    let value = |element: &str, name: &str| {
        let from = text.find(&format!("<{element} "))?;
        let element = &text[from..];
        let element = &element[..element.find('>')?];
        let from = element.find(&format!(" {name}=\""))? + name.len() + 3;
        let value = &element[from..];
        Some(
            value[..value.find('"')?]
                .chars()
                .take(64)
                .collect::<String>(),
        )
    };
    if let Some(value) = value("CreationDate", "value") {
        date(&value, found);
    }
    // Their photos write it in capital letters.
    found.make = value("Device", "manufacturer").map(|make| match &*make {
        "Sony" => "SONY".into(),
        _ => make,
    });
    found.model = value("Device", "modelName");
    Some(())
}

/// Latitude and longitude in the form `+52.4997+013.4034/`, or in degrees and minutes.
fn place(text: &str) -> Option<[i32; 2]> {
    let text = text.trim();
    let signs = |c: char| c == '+' || c == '-';
    let mut starts = text.match_indices(signs).map(|(i, _)| i);
    let first = starts.next()?;
    let second = starts.next()?;
    let end = starts
        .next()
        .or_else(|| text.find('/'))
        .unwrap_or(text.len());
    let degrees = |part: &str, digits: usize| {
        let (sign, number) = part.split_at_checked(1)?;
        let value: f64 = number.parse().ok()?;
        let whole = number.find('.').unwrap_or(number.len());
        let value = match whole.checked_sub(digits) {
            Some(2) => (value / 100.0).floor() + value % 100.0 / 60.0,
            Some(4) => {
                let minutes = (value / 100.0).floor();
                (minutes / 100.0).floor() + minutes % 100.0 / 60.0 + value % 100.0 / 3600.0
            }
            _ => value,
        };
        Some(if sign == "-" { -value } else { value })
    };
    known([
        degrees(text.get(first..second)?, 2)?,
        degrees(text.get(second..end.max(second))?, 3)?,
    ])
}

/// Devices that do not know it write zeros.
fn known([latitude, longitude]: [f64; 2]) -> Option<[i32; 2]> {
    let fits = latitude.abs() <= 90.0 && longitude.abs() <= 180.0;
    let place = [latitude, longitude].map(|part| (part * 1e6).round() as i32);
    (fits && place != [0, 0]).then_some(place)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_in_many_forms() {
        for (text, expected) in [
            ("+52.4997+013.4034/", Some([52_499_700, 13_403_400])),
            ("-33.8568-070.5000+012.3/", Some([-33_856_800, -70_500_000])),
            ("+5230.0+01324.0/", Some([52_500_000, 13_400_000])),
            ("+523000+0132400/", Some([52_500_000, 13_400_000])),
            ("+00.0000+000.0000/", None),
            ("+95.0000+013.4034/", None),
            ("+52.4997", None),
            ("+-", None),
            ("+1+/", None),
            ("", None),
            ("é+é+é", None),
        ] {
            assert_eq!(place(text), expected, "{text}");
        }
    }
}
