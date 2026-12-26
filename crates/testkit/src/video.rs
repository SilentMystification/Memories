//! Containers of videos as cameras and phones write them. Only those of AVI files have
//! pictures in them.

/// A box of an MP4 file.
pub fn boxed(name: &[u8; 4], inside: &[u8]) -> Vec<u8> {
    let length = inside.len() as u32 + 8;
    [&length.to_be_bytes(), name.as_slice(), inside].concat()
}

/// Whose way of writing down when and with what a video was taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Maker {
    /// Date in world time, with the place and the version of the system.
    Android,
    Samsung,
    Apple,
    Sony,
    GoPro,
    Nikon,
}

impl Maker {
    pub const ALL: [Self; 6] = [
        Self::Android,
        Self::Samsung,
        Self::Apple,
        Self::Sony,
        Self::GoPro,
        Self::Nikon,
    ];
}

#[derive(Clone, Debug)]
pub struct Mp4 {
    pub maker: Maker,
    /// As stored, before turning.
    pub width: u16,
    pub height: u16,
    /// Clockwise.
    pub rotation: u16,
    /// Milliseconds.
    pub duration: u32,
    /// Bytes between the beginning and the headers, or behind those.
    pub pictures: usize,
    /// The headers come after the pictures, as nearly everyone writes them.
    pub headers_last: bool,
}

impl Default for Mp4 {
    fn default() -> Self {
        Self {
            maker: Maker::Android,
            width: 640,
            height: 360,
            rotation: 0,
            duration: 12_500,
            pictures: 200_000,
            headers_last: true,
        }
    }
}

/// 2024-06-03 12:30:05, counted from 1904.
const TAKEN: u32 = 1_717_417_805 + 2_082_844_800;

/// An old kind of text with its length and language.
fn text(text: &str) -> Vec<u8> {
    let length = text.len() as u16;
    [
        &length.to_be_bytes(),
        [0x15, 0xC7].as_slice(),
        text.as_bytes(),
    ]
    .concat()
}

/// Names and their values, as Apple and Android write them.
fn list(entries: &[(&str, &str)]) -> Vec<u8> {
    let mut keys = [0u32.to_be_bytes(), (entries.len() as u32).to_be_bytes()].concat();
    let mut values = Vec::new();
    for (i, (key, value)) in entries.iter().enumerate() {
        keys.extend(boxed(b"mdta", key.as_bytes()));
        let value = [&[0, 0, 0, 1, 0, 0, 0, 0], value.as_bytes()].concat();
        let number = (i as u32 + 1).to_be_bytes();
        values.extend(boxed(&number, &boxed(b"data", &value)));
    }
    let handler = [&[0; 8], b"mdta".as_slice(), &[0; 13]].concat();
    let inside = [
        boxed(b"hdlr", &handler),
        boxed(b"keys", &keys),
        boxed(b"ilst", &values),
    ];
    boxed(b"meta", &inside.concat())
}

/// One recorded 2024-06-03 12:30:05 in a time zone two hours ahead of world time, at 52.5
/// north and 13.4 east where the maker writes that.
pub fn mp4(spec: &Mp4) -> Vec<u8> {
    let local = matches!(spec.maker, Maker::GoPro | Maker::Nikon);
    let created = if local { TAKEN } else { TAKEN - 2 * 3600 };
    let number = |n: u32| n.to_be_bytes();
    let mut movie = Vec::new();
    for n in [0, created, created, 1000, spec.duration] {
        movie.extend(number(n));
    }
    movie.resize(100, 0);

    let (one, minus) = (0x1_0000, 0xFFFF_0000);
    let [a, b, c, d] = match spec.rotation {
        90 => [0, one, minus, 0],
        180 => [minus, 0, 0, minus],
        270 => [0, minus, one, 0],
        _ => [one, 0, 0, one],
    };
    let track = |kind: &[u8; 4], [width, height]: [u16; 2]| {
        let mut head = Vec::new();
        for n in [7, created, created, 1, 0, spec.duration, 0, 0, 0, 0] {
            head.extend(number(n));
        }
        for n in [a, b, 0, c, d, 0, 0, 0, 0x4000_0000] {
            head.extend(number(n));
        }
        head.extend(number((width as u32) << 16));
        head.extend(number((height as u32) << 16));
        let name: &[u8] = match spec.maker {
            Maker::GoPro => b"\x0bGoPro AVC  ",
            _ => b"VideoHandler\0",
        };
        let handler = [&[0; 8], kind.as_slice(), &[0; 12], name].concat();
        let mut entry = vec![0; 78];
        entry[24..26].copy_from_slice(&width.to_be_bytes());
        entry[26..28].copy_from_slice(&height.to_be_bytes());
        let entries = [&number(0), &number(1), &boxed(b"avc1", &entry)[..]].concat();
        let table = boxed(b"stbl", &boxed(b"stsd", &entries));
        let media = [boxed(b"hdlr", &handler), boxed(b"minf", &table)].concat();
        let inside = [boxed(b"tkhd", &head), boxed(b"mdia", &media)].concat();
        boxed(b"trak", &inside)
    };
    let mut inside = vec![
        boxed(b"mvhd", &movie),
        // The sound comes first in some.
        track(b"soun", [0, 0]),
        track(b"vide", [spec.width, spec.height]),
    ];
    let mut beside = Vec::new();
    match spec.maker {
        Maker::Android => {
            let place = boxed(b"\xA9xyz", &text("+52.5000+013.4000/"));
            inside.push(boxed(b"udta", &place));
            inside.push(list(&[("com.android.version", "14")]));
        }
        Maker::Samsung => {
            let model = [
                &[0; 8],
                b"\0\0\0\x0esaut\0\0\0\0\0\0\0\x10mdlnSM-G986U\0".as_slice(),
            ];
            let place = boxed(b"\xA9xyz", &text("+52.5000+013.4000/"));
            inside.push(boxed(
                b"udta",
                &[boxed(b"smta", &model.concat()), place].concat(),
            ));
        }
        Maker::Apple => inside.push(list(&[
            (
                "com.apple.quicktime.location.ISO6709",
                "+52.5000+013.4000+034.100/",
            ),
            ("com.apple.quicktime.make", "Apple"),
            ("com.apple.quicktime.model", "iPhone 13"),
            (
                "com.apple.quicktime.creationdate",
                "2024-06-03T12:30:05+0200",
            ),
        ])),
        Maker::Sony => {
            let xml = "\0\0\0\0<?xml version=\"1.0\"?>\n<NonRealTimeMeta xmlns=\"x\">\n\
                <CreationDate value=\"2024-06-03T12:30:05+02:00\"/>\n\
                <Device manufacturer=\"Sony\" modelName=\"ILCE-7M4\" serialNo=\"1\"/>";
            let handler = [&[0; 8], b"nrtm".as_slice(), &[0; 13]].concat();
            beside.extend([0; 4]);
            beside.extend(boxed(b"hdlr", &handler));
            beside.extend(boxed(b"xml ", xml.as_bytes()));
            beside = boxed(b"meta", &beside);
        }
        Maker::GoPro => {
            let notes = b"DEVC\0\x01\0\x20MINFc\x01\0\x0eHERO9 Black\0\0\0\0\0";
            inside.push(boxed(b"udta", &boxed(b"GPMF", notes)));
        }
        Maker::Nikon => {
            let mut notes = Vec::new();
            for (tag, text) in [
                (1u32, "NIKON CORPORATION\0"),
                (2, "NIKON D3200\0"),
                (0x12, "2024:06:03 12:30:05\0"),
            ] {
                notes.extend(tag.to_be_bytes());
                notes.extend([0, 2]);
                notes.extend((text.len() as u16).to_be_bytes());
                notes.extend(text.as_bytes());
            }
            inside.push(boxed(b"udta", &boxed(b"NCDT", &boxed(b"NCTG", &notes))));
        }
    }
    let headers = boxed(b"moov", &inside.concat());
    let start = boxed(b"ftyp", b"mp42\0\0\0\0isommp42");
    let pictures = boxed(b"mdat", &vec![0xA5; spec.pictures]);
    match spec.headers_last {
        true => [start, pictures, headers, beside].concat(),
        false => [start, headers, pictures, beside].concat(),
    }
}

/// An AVI file with a JPEG for each picture, shown for as many milliseconds, and silence.
pub fn avi(pictures: &[Vec<u8>], [width, height]: [u32; 2], each: u32) -> Vec<u8> {
    let chunk = |name: &[u8; 4], inside: &[u8]| {
        let mut out = name.to_vec();
        out.extend((inside.len() as u32).to_le_bytes());
        out.extend(inside);
        out.resize(out.len().next_multiple_of(2), 0);
        out
    };
    let chunks = |kind: &[u8; 4], all: &[Vec<u8>]| {
        chunk(b"LIST", &[kind.as_slice(), &all.concat()].concat())
    };
    let numbers = |all: &[u32]| -> Vec<u8> { all.iter().flat_map(|n| n.to_le_bytes()).collect() };
    let count = pictures.len() as u32;
    let main = numbers(&[
        each * 1000,
        0,
        0,
        0x10,
        count,
        0,
        2,
        0,
        width,
        height,
        0,
        0,
        0,
        0,
    ]);
    let stream = |kind: &[u8; 8], [scale, rate, length]: [u32; 3]| {
        let head = [
            kind.as_slice(),
            &numbers(&[0, 0, 0, scale, rate, 0, length, 0, 0, 0, 0, 0]),
        ];
        chunk(b"strh", &head.concat())
    };
    let format = [
        numbers(&[40, width, height, 0x18_0001]),
        b"MJPG".to_vec(),
        numbers(&[width * height * 3, 0, 0, 0, 0]),
    ];
    let sound = numbers(&[0x1_0001, 8000, 16_000, 0x10_0002]);
    let headers = [
        chunk(b"avih", &main),
        chunks(
            b"strl",
            &[stream(b"audsnone", [1, 8000, 0]), chunk(b"strf", &sound)],
        ),
        chunks(
            b"strl",
            &[
                stream(b"vidsmjpg", [each, 1000, count]),
                chunk(b"strf", &format.concat()),
            ],
        ),
    ];
    let mut parts = Vec::new();
    for picture in pictures {
        parts.push(chunk(b"00wb", &vec![0; 16 * each as usize]));
        parts.push(chunk(b"01dc", picture));
    }
    let inside = [chunks(b"hdrl", &headers), chunks(b"movi", &parts)].concat();
    chunk(b"RIFF", &[b"AVI ".as_slice(), &inside].concat())
}

/// An MTS file of a camera by Sony with 1920x1080 pixels that says it was recorded
/// 2024-06-03 12:30:05 and is `seconds` long.
pub fn mts(seconds: u32) -> Vec<u8> {
    const SET: [u8; 62] = [
        0x67, 0x64, 0x00, 0x2A, 0xAD, 0x88, 0x11, 0x21, 0x48, 0x20, 0x44, 0x48, 0x43, 0x15, 0x1E,
        0x4C, 0x2A, 0x4C, 0x9D, 0x6A, 0x52, 0x20, 0x92, 0x34, 0x9D, 0x24, 0x73, 0x32, 0x13, 0x94,
        0x84, 0x26, 0x52, 0x8E, 0xFE, 0x21, 0x7B, 0x25, 0x5D, 0x7A, 0xEB, 0x55, 0x31, 0xA4, 0xD7,
        0x5E, 0xBE, 0xBF, 0x5F, 0xD7, 0xEB, 0xEB, 0xFD, 0x7F, 0x4C, 0x07, 0x80, 0x22, 0x7E, 0x5C,
        0x04, 0x40,
    ];
    let packet = |stream: u16, start: bool, inside: &[u8]| {
        let [high, low] = stream.to_be_bytes();
        let mut out = vec![0, 0, 0, 0, 0x47, high | (start as u8) << 6, low];
        // Filled up in front of what is in it.
        let room = 184 - inside.len();
        out.push(if room > 0 { 0x30 } else { 0x10 });
        if room > 0 {
            out.push(room as u8 - 1);
            out.resize(8 + room, 0xFF);
        }
        out.extend(inside);
        out
    };
    let programs = [0, 0, 0xB0, 13, 0, 1, 0xC1, 0, 0, 0, 1, 0xE1, 0, 0, 0, 0, 0];
    let streams = [
        0, 2, 0xB0, 23, 0, 1, 0xC1, 0, 0, 0xF0, 1, 0xF0, 0, // The sound, then the pictures.
        0x81, 0xF1, 0, 0xF0, 0, 0x1B, 0xF0, 0x11, 0xF0, 0, 0, 0, 0, 0,
    ];
    let picture = |second: u32, inside: &[u8]| {
        let time = 126_000 + second as u64 * 90_000;
        let shown = [
            0x21 | (time >> 29) as u8 & 0x0E,
            (time >> 22) as u8,
            (time >> 14) as u8 | 1,
            (time >> 7) as u8,
            (time << 1) as u8 | 1,
        ];
        [
            &[0, 0, 1, 0xE0, 0, 0, 0x80, 0x80, 5],
            shown.as_slice(),
            inside,
        ]
        .concat()
    };
    let mut notes = b"\0\0\x01\x06\x05\x40MDPM\x06".to_vec();
    for note in [
        *b"\x18\x40\x20\x24\x06",
        *b"\x19\x03\x12\x30\x05",
        *b"\xE0\x01\x08\0\x03",
        *b"\xE4DSC-",
        *b"\xE5WX22",
        *b"\xE60\0\0\x03",
    ] {
        notes.extend(note);
    }
    // The 3 above is not part of the note: it keeps zeros from looking like a beginning.
    notes.push(0);
    let mut out = [packet(0, true, &programs), packet(0x100, true, &streams)].concat();
    out.extend(packet(
        0x1011,
        true,
        &picture(0, &[&[0, 0, 1][..], &SET].concat()),
    ));
    out.extend(packet(
        0x1011,
        false,
        &[&notes[..], &[0, 0, 1, 0x65]].concat(),
    ));
    for second in 1..=seconds {
        out.extend(packet(
            0x1011,
            true,
            &picture(second, &[0, 0, 1, 0x41, 9, 9]),
        ));
        out.extend(packet(0x1100, false, &[0; 184]));
    }
    out
}
