//! The boxes of which HEIC and AVIF files consist. Only finds things in bytes that are there.

use std::collections::HashMap;
use std::ops::Range;

#[derive(Clone)]
pub struct Reader<'a> {
    pub data: &'a [u8],
    pub at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    pub fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let out = self.data.get(self.at..self.at.checked_add(count)?)?;
        self.at += count;
        Some(out)
    }

    pub fn number(&mut self, bytes: usize) -> Option<u64> {
        Some(self.take(bytes)?.iter().fold(0, |n, b| n << 8 | *b as u64))
    }

    pub fn short(&mut self) -> Option<u32> {
        Some(self.number(2)? as u32)
    }

    pub fn long(&mut self) -> Option<u32> {
        Some(self.number(4)? as u32)
    }
}

/// Kind and content of the boxes in one, with where they begin.
pub fn boxes(data: &[u8]) -> impl Iterator<Item = ([u8; 4], Range<usize>)> + '_ {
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

pub fn find(data: &[u8], kind: &[u8; 4]) -> Option<Range<usize>> {
    boxes(data).find(|(own, _)| own == kind).map(|(_, at)| at)
}

/// What a HEIC or AVIF file says about the pictures in it.
pub struct Meta<'a> {
    /// Properties, and which of them each picture has. See [`properties`].
    pub ipco: &'a [u8],
    pub ipma: &'a [u8],
    /// See [`references`].
    pub iref: Option<&'a [u8]>,
    pub kinds: HashMap<u32, [u8; 4]>,
    pub places: HashMap<u32, Vec<Range<usize>>>,
    /// The picture to show.
    pub primary: u32,
}

impl<'a> Meta<'a> {
    pub fn read(file: &'a [u8]) -> Option<Self> {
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
        let iprp = part(b"iprp")?;
        Some(Self {
            ipco: &iprp[find(iprp, b"ipco")?],
            ipma: &iprp[find(iprp, b"ipma")?],
            iref: part(b"iref"),
            kinds: kinds(part(b"iinf")?)?,
            places: places(part(b"iloc")?, &idat, file.len())?,
            primary,
        })
    }
}

/// Where the parts of an item are in the file.
pub fn places(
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
pub fn kinds(iinf: &[u8]) -> Option<HashMap<u32, [u8; 4]>> {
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
pub fn properties(ipma: &[u8], wanted: u32) -> Option<Vec<usize>> {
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

/// An item says something about others: how, which one does, and about which.
pub type Reference = ([u8; 4], u32, Vec<u32>);

pub fn references(iref: &[u8]) -> Option<Vec<Reference>> {
    let mut data = Reader::new(iref);
    let long = data.number(4)? >> 24 > 0;
    let rest = &iref[data.at..];
    let all = boxes(rest).map(|(kind, at)| {
        let mut entry = Reader::new(&rest[at]);
        let id = |entry: &mut Reader| if long { entry.long() } else { entry.short() };
        let from = id(&mut entry)?;
        let count = entry.short()?;
        let others: Option<_> = (0..count).map(|_| id(&mut entry)).collect();
        Some((kind, from, others?))
    });
    all.collect()
}

/// The pictures that another one is made of.
pub fn parts(iref: &[u8], wanted: u32) -> Option<Vec<u32>> {
    let mut all = references(iref)?.into_iter();
    all.find(|(kind, from, _)| kind == b"dimg" && *from == wanted)
        .map(|(_, _, others)| others)
}

/// How a picture is put together from others.
pub struct Grid {
    pub columns: u32,
    pub rows: u32,
    pub size: [u32; 2],
}

impl Grid {
    pub fn read(data: &[u8]) -> Option<Self> {
        let mut grid = Reader::new(data);
        grid.number(1)?;
        let bytes = if grid.number(1)? & 1 == 1 { 4 } else { 2 };
        let (rows, columns) = (grid.number(1)? as u32 + 1, grid.number(1)? as u32 + 1);
        let size = [grid.number(bytes)? as u32, grid.number(bytes)? as u32];
        Some(Self {
            columns,
            rows,
            size,
        })
    }
}
