use crate::files::Pack;
use crate::format::{Kind, Location, Meta, CHECKSUM, TINY};
use crate::table::Table;
use crate::Error;
use memories_core::{PhotoId, ThumbSize};
use std::collections::HashMap;
use std::sync::{Arc, PoisonError, RwLock};

/// Nearby thumbnails are read together when the gap costs less than a seek.
const MAX_GAP: u64 = 64 << 10;
/// The head of a hard disk needs about 10 ms to another place, and reads more than this meanwhile.
const MAX_GAP_WITH_HEAD: u64 = 1 << 20;
const MAX_READ: u64 = 4 << 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Thumb {
    /// Of the photo that it was made from, as given to `ThumbDb::put`.
    pub source_key: u64,
    /// Smaller than requested if the photo has no larger size.
    pub size: ThumbSize,
    pub width: u32,
    pub height: u32,
    pub bc1: Vec<u8>,
}

/// What is stored for a photo, without reading its pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    /// Fingerprint of the photo file the thumbnails were made from.
    pub source_key: u64,
    pub width: u32,
    pub height: u32,
    pub max: ThumbSize,
}

#[derive(Clone, Debug)]
pub(crate) struct Entry {
    pub meta: Meta,
    pub small: Location,
    pub large: Location,
    pub tiny: [u8; TINY],
}

impl Entry {
    pub fn location(&self, kind: Kind) -> Location {
        match kind {
            Kind::Small => self.small,
            Kind::Large => self.large,
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct Contents {
    pub entries: Table,
    pub small: HashMap<u32, Arc<dyn Pack>>,
    pub large: HashMap<u32, Arc<dyn Pack>>,
    /// They are on a disk with moving parts.
    pub has_head: bool,
}

impl Contents {
    pub fn packs(&mut self, kind: Kind) -> &mut HashMap<u32, Arc<dyn Pack>> {
        match kind {
            Kind::Small => &mut self.small,
            Kind::Large => &mut self.large,
        }
    }

    fn pack(&self, kind: Kind, pack: u32) -> Option<&Arc<dyn Pack>> {
        match kind {
            Kind::Small => self.small.get(&pack),
            Kind::Large => self.large.get(&pack),
        }
    }
}

/// Reads thumbnails. Cheap to clone and usable from any number of threads while
/// the database is being written. Reads the disk, so not for the UI thread.
#[derive(Clone)]
pub struct Reader(pub(crate) Arc<RwLock<Contents>>);

/// One image to read, with everything needed after the lock is released.
struct Wanted {
    index: usize,
    file: Arc<dyn Pack>,
    key: (bool, u32),
    offset: u64,
    meta: Meta,
    size: ThumbSize,
}

impl Wanted {
    fn end(&self) -> u64 {
        self.offset + (self.meta.level_len(self.size) + CHECKSUM) as u64
    }
}

impl Reader {
    fn contents(&self) -> std::sync::RwLockReadGuard<'_, Contents> {
        self.0.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// The files are on a hard disk, where many small reads take long.
    pub fn on_hard_disk(&self) {
        let contents = self.0.write();
        contents.unwrap_or_else(PoisonError::into_inner).has_head = true;
    }

    pub fn len(&self) -> usize {
        self.contents().entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn info(&self, photo: PhotoId) -> Option<Info> {
        self.contents().entries.get(&photo).map(|entry| Info {
            source_key: entry.meta.source_key,
            width: entry.meta.width,
            height: entry.meta.height,
            max: entry.meta.max,
        })
    }

    /// The 8 px image, from memory.
    pub fn tiny(&self, photo: PhotoId) -> Option<Thumb> {
        let contents = self.contents();
        let entry = contents.entries.get(&photo)?;
        let (width, height) = ThumbSize::MIN.fit(entry.meta.width, entry.meta.height);
        Some(Thumb {
            source_key: entry.meta.source_key,
            size: ThumbSize::MIN,
            width,
            height,
            bc1: entry.tiny[..entry.meta.level_len(ThumbSize::MIN)].to_vec(),
        })
    }

    pub fn read(&self, photo: PhotoId, size: ThumbSize) -> Result<Option<Thumb>, Error> {
        self.read_many(&[(photo, size)]).pop().expect("one result")
    }

    /// Reads many thumbnails with few, large disk reads. Results are in request
    /// order; `Ok(None)` means nothing is stored for that photo.
    pub fn read_many(&self, wanted: &[(PhotoId, ThumbSize)]) -> Vec<Result<Option<Thumb>, Error>> {
        let mut results: Vec<Result<Option<Thumb>, Error>> =
            wanted.iter().map(|_| Ok(None)).collect();
        let mut reads = Vec::new();
        let mut gap = MAX_GAP;
        {
            let contents = self.contents();
            if contents.has_head {
                gap = MAX_GAP_WITH_HEAD;
            }
            for (index, (photo, size)) in wanted.iter().enumerate() {
                let Some(entry) = contents.entries.get(photo) else {
                    continue;
                };
                let meta = entry.meta;
                let best = |kind| meta.sizes(kind).filter(|s| s <= size).last();
                let Some(size) = best(Kind::Large).or_else(|| best(Kind::Small)) else {
                    continue;
                };
                let kind = Kind::of(size);
                let location = entry.location(kind);
                let Some(file) = contents.pack(kind, location.pack) else {
                    results[index] = Err(Error::Corrupt);
                    continue;
                };
                reads.push(Wanted {
                    index,
                    file: file.clone(),
                    key: (kind == Kind::Large, location.pack),
                    offset: location.offset as u64 + meta.level_offset(size) as u64,
                    meta,
                    size,
                });
            }
        }
        reads.sort_by_key(|r| (r.key, r.offset));

        let mut rest = reads.as_slice();
        while let Some(first) = rest.first() {
            let mut end = first.end();
            let count = 1 + rest[1..]
                .iter()
                .take_while(|next| {
                    let near = next.key == first.key
                        && next.offset <= end + gap
                        && next.end() - first.offset <= MAX_READ;
                    if near {
                        end = end.max(next.end());
                    }
                    near
                })
                .count();
            let (group, others) = rest.split_at(count);
            rest = others;
            let mut buffer = vec![0; (end - first.offset) as usize];
            let read = first.file.read(&mut buffer, first.offset);
            for item in group {
                results[item.index] = match &read {
                    Ok(()) => {
                        let start = (item.offset - first.offset) as usize;
                        extract(item, &buffer[start..]).map(Some)
                    }
                    // A truncated pack must not hide its intact neighbours.
                    Err(_) if count > 1 => read_alone(item).map(Some),
                    Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
                        Err(Error::Corrupt)
                    }
                    Err(error) => Err(Error::Io(std::io::Error::new(
                        error.kind(),
                        error.to_string(),
                    ))),
                };
            }
        }
        results
    }
}

fn read_alone(item: &Wanted) -> Result<Thumb, Error> {
    let mut buffer = vec![0; (item.end() - item.offset) as usize];
    match item.file.read(&mut buffer, item.offset) {
        Ok(()) => extract(item, &buffer),
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => Err(Error::Corrupt),
        Err(error) => Err(Error::Io(error)),
    }
}

fn extract(item: &Wanted, buffer: &[u8]) -> Result<Thumb, Error> {
    let (bc1, rest) = buffer.split_at(item.meta.level_len(item.size));
    let expected = u32::from_le_bytes(rest[..CHECKSUM].try_into().unwrap());
    if item.meta.level_checksum(item.size, bc1) != expected {
        return Err(Error::Corrupt);
    }
    let (width, height) = item.size.fit(item.meta.width, item.meta.height);
    Ok(Thumb {
        source_key: item.meta.source_key,
        size: item.size,
        width,
        height,
        bc1: bc1.to_vec(),
    })
}
