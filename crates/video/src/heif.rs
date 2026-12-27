//! What a HEIC file consists of, for handing it to the video decoder of a graphics card: the
//! pictures it is made of, their settings, and where they go. Only the usual kinds, as phones
//! and cameras write them. All others are `None`, and our decoder on the processor does them.

use crate::h265::{self, Settings, Vui};
use std::collections::HashMap;
use std::ops::Range;

/// Pictures in one file. Phones have fewer than 200.
const MOST_TILES: usize = 4096;
/// Longest side, as in all decoders of graphics cards.
const MOST_SIDE: u32 = 1 << 16;
const MOST_PIXELS: u64 = 400_000_000;

/// A photo of one or more pictures beside each other.
#[derive(Clone, Debug, PartialEq)]
pub struct Heif {
    /// Before it is turned.
    pub width: u32,
    pub height: u32,
    pub columns: u32,
    pub rows: u32,
    /// Of each picture, as far as it is shown.
    pub tile: [u32; 2],
    pub settings: Settings,
    pub colors: Colors,
    /// Quarter turns against the clock.
    pub turns: u8,
    /// For each picture, row by row: its slices in the file.
    pub tiles: Vec<Vec<Range<usize>>>,
}

/// How brightness and two colors become red, green and blue.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    /// Red from the second color, green from both, and blue from the first.
    pub red: f32,
    pub green: [f32; 2],
    pub blue: f32,
    pub full: bool,
}

impl Colors {
    /// `matrix` is a number of the standard.
    pub fn new(matrix: u16, full: bool) -> Option<Self> {
        let [kr, kb]: [f32; 2] = match matrix {
            1 => [0.2126, 0.0722],
            4 => [0.30, 0.11],
            // Unknown counts as this.
            2 | 5 | 6 => [0.299, 0.114],
            7 => [0.212, 0.087],
            9 | 10 => [0.2627, 0.0593],
            _ => return None,
        };
        let kg = 1.0 - kr - kb;
        Some(Self {
            red: 2.0 * (1.0 - kr),
            green: [-2.0 * kb * (1.0 - kb) / kg, -2.0 * kr * (1.0 - kr) / kg],
            blue: 2.0 * (1.0 - kb),
            full,
        })
    }

    /// Converts a row. `both` has the two colors in turn, for every other pixel.
    pub fn row(&self, light: &[u8], both: &[u8], out: &mut [u8]) {
        let [offset, bright, strong] = match self.full {
            true => [0.0, 1.0, 1.0],
            // As the library that most programs use does it.
            false => [16.0, 1.1689, 1.1429],
        };
        let clip = |v: f32| ((v + 0.5) as i32).clamp(0, 255) as u8;
        let pairs = light.chunks(2).zip(both.as_chunks::<2>().0);
        for (out, (light, both)) in out.chunks_mut(8).zip(pairs) {
            let [cb, cr] = both.map(|c| (c as f32 - 128.0) * strong);
            let add = [
                self.red * cr,
                self.green[0] * cb + self.green[1] * cr,
                self.blue * cb,
            ];
            for (out, light) in out.as_chunks_mut::<4>().0.iter_mut().zip(light) {
                let y = (*light as f32 - offset) * bright;
                *out = [clip(y + add[0]), clip(y + add[1]), clip(y + add[2]), 255];
            }
        }
    }
}

/// A decoded photo, as graphics cards give it: brightness for each pixel, and after that both
/// colors in turn for every other one. Not turned yet.
#[derive(Clone, Debug, PartialEq)]
pub struct Planes {
    pub width: u32,
    pub height: u32,
    /// Bytes from one row to the next, and rows of brightness that are there.
    pub stride: usize,
    pub lines: usize,
    pub data: Vec<u8>,
    pub colors: Colors,
    /// See [`Heif::turns`].
    pub turns: u8,
}

impl Planes {
    /// Of the photo as it is shown.
    pub fn size(&self) -> [u32; 2] {
        match self.turns % 2 {
            0 => [self.width, self.height],
            _ => [self.height, self.width],
        }
    }

    /// Whether everything that is asked for is there.
    pub fn is_whole(&self) -> bool {
        let (width, height) = (self.width as usize, self.height as usize);
        self.stride >= width.next_multiple_of(2)
            && self.lines >= height
            && self.data.len() >= self.stride * (self.lines + height.div_ceil(2))
    }

    /// Pixels of a row from `from` on, which is an even number, with four bytes for each.
    fn part(&self, y: usize, from: usize, out: &mut [u8]) {
        let count = out.len() / 4;
        let light = &self.data[y * self.stride + from..][..count];
        let both = &self.data[(self.lines + y / 2) * self.stride + from..];
        self.colors
            .row(light, &both[..count.next_multiple_of(2)], out);
    }

    /// Writes whole rows of the photo as it is shown, from this one on. So that several
    /// threads can share it. Only if it [`Planes::is_whole`].
    pub fn rows(&self, first: usize, out: &mut [u8]) {
        let (width, height) = (self.width as usize, self.height as usize);
        let [shown, _] = self.size().map(|side| side as usize);
        let count = out.len() / (shown * 4);
        match self.turns {
            0 | 2 => {
                for (row, out) in out.chunks_exact_mut(shown * 4).enumerate() {
                    if self.turns == 0 {
                        self.part(first + row, 0, out);
                    } else {
                        self.part(height - 1 - first - row, 0, out);
                        out.as_chunks_mut::<4>().0.reverse();
                    }
                }
            }
            turns => {
                // Each row is a column of what was stored. Many at once, because memory is
                // read in rows.
                let column = |row: usize| match turns {
                    1 => width - 1 - row,
                    _ => row,
                };
                let ends = [column(first), column(first + count - 1)];
                let from = ends[0].min(ends[1]) & !1;
                let mut line = vec![0; (ends[0].max(ends[1]) + 1 - from) * 4];
                for y in 0..height {
                    self.part(y, from, &mut line);
                    let x = if turns == 1 { y } else { height - 1 - y };
                    for (row, out) in out.chunks_exact_mut(shown * 4).enumerate() {
                        let at = (column(first + row) - from) * 4;
                        out[x * 4..][..4].copy_from_slice(&line[at..][..4]);
                    }
                }
            }
        }
    }
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let out = self.data.get(self.at..self.at.checked_add(count)?)?;
        self.at += count;
        Some(out)
    }

    fn number(&mut self, bytes: usize) -> Option<u64> {
        Some(self.take(bytes)?.iter().fold(0, |n, b| n << 8 | *b as u64))
    }

    fn short(&mut self) -> Option<u32> {
        Some(self.number(2)? as u32)
    }

    fn long(&mut self) -> Option<u32> {
        Some(self.number(4)? as u32)
    }
}

/// Kind and content of the boxes in one, with where they begin.
fn boxes(data: &[u8]) -> impl Iterator<Item = ([u8; 4], Range<usize>)> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        let mut head = Reader::new(data.get(at..)?);
        let (size, kind) = (head.long()?, head.take(4)?);
        let size = match size {
            0 => data.len() - at,
            1 => usize::try_from(head.number(8)?).ok()?,
            size => size as usize,
        };
        let end = at.checked_add(size).filter(|end| *end <= data.len())?;
        let content = at + head.at..end;
        if content.start > content.end || size < 8 {
            return None;
        }
        at = end;
        Some((kind.try_into().ok()?, content))
    })
}

fn find(data: &[u8], kind: &[u8; 4]) -> Option<Range<usize>> {
    boxes(data).find(|(own, _)| own == kind).map(|(_, at)| at)
}

/// Where the parts of an item are in the file.
fn places(
    iloc: &[u8],
    idat: &Range<usize>,
    length: usize,
) -> Option<HashMap<u32, Vec<Range<usize>>>> {
    let mut data = Reader::new(iloc);
    let version = data.number(4)? >> 24;
    let sizes = data.short()? as usize;
    let [offset, size, base, index] = [sizes >> 12, sizes >> 8 & 15, sizes >> 4 & 15, sizes & 15];
    let index = if version > 0 { index } else { 0 };
    let id = |data: &mut Reader| {
        if version < 2 {
            data.short()
        } else {
            data.long()
        }
    };
    let count = id(&mut data)?;
    let mut out = HashMap::new();
    for _ in 0..count {
        let item = id(&mut data)?;
        let method = if version > 0 { data.short()? & 15 } else { 0 };
        data.short()?;
        let base = data.number(base)?;
        let mut parts = Vec::new();
        for _ in 0..data.short()? {
            data.number(index)?;
            let start = usize::try_from(base.checked_add(data.number(offset)?)?).ok()?;
            let size = usize::try_from(data.number(size)?).ok()?;
            // In the file, or in a box of its own for small things.
            let start = match method {
                0 => start,
                1 => start.checked_add(idat.start)?,
                _ => return None,
            };
            let end = start.checked_add(size).filter(|end| *end <= length)?;
            parts.push(start..end);
        }
        out.insert(item, parts);
    }
    Some(out)
}

/// Kinds of items.
fn kinds(iinf: &[u8]) -> Option<HashMap<u32, [u8; 4]>> {
    let mut data = Reader::new(iinf);
    let skip = if data.number(4)? >> 24 == 0 { 2 } else { 4 };
    data.take(skip)?;
    let rest = &iinf[data.at..];
    let mut out = HashMap::new();
    for (kind, at) in boxes(rest) {
        let mut entry = Reader::new(&rest[at]);
        let version = entry.number(4)? >> 24;
        if &kind != b"infe" || version < 2 {
            continue;
        }
        let id = if version == 2 {
            entry.short()?
        } else {
            entry.long()?
        };
        entry.short()?;
        out.insert(id, entry.take(4)?.try_into().ok()?);
    }
    Some(out)
}

/// The numbers of the properties of an item, from 1.
fn properties(ipma: &[u8], wanted: u32) -> Option<Vec<usize>> {
    let mut data = Reader::new(ipma);
    let head = data.long()?;
    let (long_ids, wide) = (head >> 24 > 0, head & 1 == 1);
    for _ in 0..data.long()? {
        let id = if long_ids {
            data.long()?
        } else {
            data.short()?
        };
        let mut all = Vec::new();
        for _ in 0..data.number(1)? {
            // The highest bit says that it matters.
            all.push(match wide {
                true => data.short()? & 0x7FFF,
                false => data.number(1)? as u32 & 0x7F,
            } as usize);
        }
        if id == wanted {
            return Some(all);
        }
    }
    None
}

/// The pictures that another one is made of.
fn parts(iref: &[u8], wanted: u32) -> Option<Vec<u32>> {
    let mut data = Reader::new(iref);
    let long = data.number(4)? >> 24 > 0;
    let rest = &iref[data.at..];
    for (kind, at) in boxes(rest) {
        let mut entry = Reader::new(&rest[at]);
        let id = |entry: &mut Reader| if long { entry.long() } else { entry.short() };
        if &kind == b"dimg" && id(&mut entry)? == wanted {
            let count = entry.short()?;
            return (0..count).map(|_| id(&mut entry)).collect();
        }
    }
    None
}

/// What the properties of an item say.
#[derive(Default)]
struct About {
    size: Option<[u32; 2]>,
    coder: Option<Range<usize>>,
    nclx: Option<(u16, bool)>,
    turns: u8,
}

fn about(ipco: &[u8], numbers: &[usize]) -> Option<About> {
    let all: Vec<_> = boxes(ipco).collect();
    let mut out = About::default();
    for number in numbers.iter().filter(|number| **number > 0) {
        let (kind, at) = all.get(number - 1)?;
        let content = &ipco[at.clone()];
        let mut data = Reader::new(content);
        match kind {
            b"ispe" => {
                data.long()?;
                out.size = Some([data.long()?, data.long()?]);
            }
            b"hvcC" => out.coder = Some(at.clone()),
            b"colr" if content.starts_with(b"nclx") => {
                data.take(8)?;
                let matrix = data.short()? as u16;
                out.nclx = Some((matrix, data.number(1)? >> 7 == 1));
            }
            b"irot" => out.turns = data.number(1)? as u8 & 3,
            // Hardly anybody mirrors photos or cuts them like this.
            b"imir" | b"clap" => return None,
            _ => {}
        }
    }
    Some(out)
}

impl Heif {
    pub fn read(file: &[u8]) -> Option<Self> {
        let meta = find(file, b"meta")?;
        // Its own numbers come before what is in it.
        let meta = meta.start + 4..meta.end;
        let inside = file.get(meta.clone())?;
        let part = |kind| find(inside, kind).map(|at| &inside[at]);
        let idat =
            find(inside, b"idat").map_or(0..0, |at| at.start + meta.start..at.end + meta.start);
        let mut pitm = Reader::new(part(b"pitm")?);
        let primary = match pitm.number(4)? >> 24 {
            0 => pitm.short()?,
            _ => pitm.long()?,
        };
        let kinds = kinds(part(b"iinf")?)?;
        let places = places(part(b"iloc")?, &idat, file.len())?;
        let iprp = part(b"iprp")?;
        let ipco = &iprp[find(iprp, b"ipco")?];
        let ipma = &iprp[find(iprp, b"ipma")?];
        let about = |item| about(ipco, &properties(ipma, item)?);

        let whole = about(primary)?;
        let (columns, rows, size, tiles) = match kinds.get(&primary)? {
            b"hvc1" => (1, 1, whole.size?, vec![primary]),
            b"grid" => {
                let [at] = &places.get(&primary)?[..] else {
                    return None;
                };
                let mut grid = Reader::new(&file[at.clone()]);
                grid.number(1)?;
                let bytes = if grid.number(1)? & 1 == 1 { 4 } else { 2 };
                let (rows, columns) = (grid.number(1)? as u32 + 1, grid.number(1)? as u32 + 1);
                let size = [grid.number(bytes)? as u32, grid.number(bytes)? as u32];
                (columns, rows, size, parts(part(b"iref")?, primary)?)
            }
            _ => return None,
        };
        let [width, height] = size;
        if tiles.len() != (columns * rows) as usize
            || tiles.len() > MOST_TILES
            || width.max(height) > MOST_SIDE
            || width as u64 * height as u64 > MOST_PIXELS
            || width.min(height) == 0
        {
            return None;
        }
        let first = about(*tiles.first()?)?;
        let coder = &ipco[first.coder.clone()?];
        let tile = first.size?;
        let (settings, vui, length) = settings(coder)?;
        // As many as needed, and no more than there are.
        if settings.shown != tile
            || (tile[0] as u64 * columns as u64) < width as u64
            || (tile[1] as u64 * rows as u64) < height as u64
            || columns * rows > 1 && (tile[0] % 2 != 0 || tile[1] % 2 != 0)
        {
            return None;
        }
        let nclx = first.nclx.or(whole.nclx);
        let (matrix, full) = nclx.unwrap_or((vui.matrix, vui.full));
        let mut slices = Vec::with_capacity(tiles.len());
        for item in &tiles {
            let own = about(*item)?;
            let same = own.coder.map(|at| &ipco[at]) == Some(coder);
            let still = columns * rows == 1 || own.turns == 0;
            if kinds.get(item) != Some(b"hvc1") || own.size != Some(tile) || !same || !still {
                return None;
            }
            let [at] = &places.get(item)?[..] else {
                return None;
            };
            slices.push(units(file, at.clone(), length)?);
        }
        Some(Self {
            width,
            height,
            columns,
            rows,
            tile,
            settings,
            colors: Colors::new(matrix, full)?,
            turns: whole.turns,
            tiles: slices,
        })
    }

    /// Of the photo as it is shown.
    pub fn upright(&self) -> [u32; 2] {
        match self.turns % 2 {
            0 => [self.width, self.height],
            _ => [self.height, self.width],
        }
    }
}

/// Reads the settings of the pictures, and how many bytes the length of each part has.
fn settings(coder: &[u8]) -> Option<(Settings, Vui, usize)> {
    let mut data = Reader::new(coder);
    data.take(21)?;
    let length = (data.number(1)? & 3) as usize + 1;
    let (mut sequence, mut picture) = (None, None);
    for _ in 0..data.number(1)? {
        let kind = data.number(1)? & 63;
        for _ in 0..data.short()? {
            let size = data.short()? as usize;
            let unit = data.take(size)?;
            match kind {
                33 => sequence = sequence.or(Some(unit)),
                34 => picture = picture.or(Some(unit)),
                _ => {}
            }
        }
    }
    let (settings, vui) = h265::read(sequence?, picture?)?;
    Some((settings, vui, length))
}

/// The slices of one picture.
fn units(file: &[u8], at: Range<usize>, length: usize) -> Option<Vec<Range<usize>>> {
    let mut data = Reader::new(&file[at.clone()]);
    let mut out = Vec::new();
    while data.at < data.data.len() {
        let size = usize::try_from(data.number(length)?).ok()?;
        let start = at.start + data.at;
        let unit = data.take(size)?;
        let kind = unit.first()? >> 1 & 63;
        match kind {
            // Pictures that stand alone. Others would need the ones before.
            16..=21 => out.push(start..start + size),
            0..=31 => return None,
            _ => {}
        }
    }
    (!out.is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TILES: &[u8] = include_bytes!("../../codec/tests/data/tiles.heic");
    /// With a color for each pixel, which no card does.
    const OTHER: &[u8] = include_bytes!("../../codec/tests/data/photo.heic");

    #[test]
    fn finds_the_pictures_of_a_photo() {
        let heif = Heif::read(TILES).unwrap();
        assert_eq!([heif.width, heif.height], [231, 151]);
        assert_eq!([heif.columns, heif.rows], [4, 3]);
        assert_eq!((heif.tile, heif.settings.coded), ([64, 64], [64, 64]));
        assert_eq!(heif.tiles.len(), 12);
        // As ffmpeg says it for the same file.
        let settings = &heif.settings;
        assert_eq!((settings.log2_max_poc_lsb, settings.init_qp), (8, 26));
        assert_eq!((settings.cu_qp_delta, settings.sao), (Some(1), true));
        assert!(settings.sign_data_hiding && !settings.entropy_coding_sync);
        assert!(heif.colors.full);
        let length = |at: &Vec<Range<usize>>| at.iter().map(|at| at.len()).sum::<usize>();
        assert!(heif.tiles.iter().all(|tile| length(tile) > 100));
        assert_eq!(Heif::read(OTHER), None);
    }

    /// Anything can be in a file.
    #[test]
    fn damaged_files_do_no_harm() {
        for end in 0..TILES.len().min(3000) {
            Heif::read(&TILES[..end]);
        }
        let head = TILES.len().min(2500);
        for at in 0..head {
            for value in [0, 1, 0x7F, 0xFF] {
                let mut file = TILES.to_vec();
                file[at] = value;
                if let Some(heif) = Heif::read(&file) {
                    let all = heif.tiles.iter().flatten();
                    assert!(all.clone().all(|at| at.end <= file.len()), "{at}");
                    crate::dxva::picture(&heif.settings, 19, 0);
                }
            }
        }
    }
}
