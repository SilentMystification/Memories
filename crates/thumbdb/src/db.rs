use crate::files::{
    create_pack, has_pack_header, list_packs, open_pack, pack_path, read_at, sync_dir, OnDisk, Pack,
};
use crate::format::*;
use crate::read::{Contents, Entry, Reader};
use crate::Error;
use memories_core::{PhotoId, ThumbSize};
use memories_log::trace;
use memories_profile::scope;
use std::collections::HashMap;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

#[derive(Clone, Debug)]
pub struct Options {
    /// A new pack is started beyond this size. At most 4 GiB.
    pub pack_bytes: u64,
    /// `put` commits by itself once this much is waiting.
    pub buffer_bytes: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            pack_bytes: u32::MAX as u64,
            buffer_bytes: 32 << 20,
        }
    }
}

/// What opening had to repair.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Recovery {
    /// Bytes of an unfinished write removed from the end of the index.
    pub index_tail_bytes: u64,
    /// Damaged index records skipped.
    pub damaged_records: usize,
    /// Photos whose pixels are gone although the index lists them.
    pub missing_pixels: usize,
    /// The index was lost and has been rebuilt from the packs.
    pub rebuilt: bool,
}

/// Records of the index that are read at a time.
const RECORDS_READ: usize = 4096;

/// The pack receiving new records of one kind.
#[derive(Default)]
struct Tail {
    /// Pack number, file and length. `None` starts a new pack on the next write.
    current: Option<(u32, Arc<dyn Pack>, u64)>,
    next_pack: u32,
}

/// The single writer. Use [`ThumbDb::reader`] to read, from any thread.
pub struct ThumbDb {
    /// `None` if everything is only in memory.
    dir: Option<PathBuf>,
    options: Options,
    index: Option<File>,
    index_len: u64,
    contents: Arc<RwLock<Contents>>,
    tails: [Tail; 2],
    next_sequence: u64,
    pending: Vec<Pending>,
    pending_bytes: usize,
    recovery: Recovery,
    broken: bool,
    /// Held while open, so two processes never append to the same files.
    _lock: Option<File>,
}

enum Pending {
    Store {
        meta: Meta,
        tiny: [u8; TINY],
        /// Complete pack records, by `Kind`.
        records: [Vec<u8>; 2],
    },
    Remove(PhotoId, u64),
}

/// Everything learned from the files on disk.
struct Loaded {
    index: File,
    index_len: u64,
    recovery: Recovery,
}

impl ThumbDb {
    /// Opens or creates a database in `dir`, which must hold nothing else.
    pub fn open(dir: &Path, options: Options) -> Result<Self, Error> {
        assert!(options.pack_bytes <= u32::MAX as u64);
        std::fs::create_dir_all(dir)?;
        let lock = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("lock"))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(Error::InUse),
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }

        let mut next_sequence = 0;
        let mut contents = Contents::default();
        let take = |record: IndexRecord| {
            let (photo, sequence) = match &record {
                IndexRecord::Stored { meta, .. } => (meta.photo, meta.sequence),
                IndexRecord::Removed { photo, sequence } => (*photo, *sequence),
            };
            next_sequence = next_sequence.max(sequence.saturating_add(1));
            match record {
                IndexRecord::Stored {
                    meta,
                    small,
                    large,
                    tiny,
                } => {
                    let entry = Entry {
                        meta,
                        small,
                        large,
                        tiny,
                    };
                    contents.entries.insert(photo, entry);
                }
                IndexRecord::Removed { .. } => {
                    contents.entries.remove(&photo);
                }
            }
        };
        let Loaded {
            index,
            index_len,
            mut recovery,
        } = load(dir, take)?;

        // Check every entry against the real pack lengths.
        let mut lengths: [HashMap<u32, u64>; 2] = Default::default();
        let mut tails: [Tail; 2] = Default::default();
        for kind in Kind::ALL {
            for pack in list_packs(dir, kind)? {
                tails[kind as usize].next_pack = pack.saturating_add(1);
                let file = match open_pack(dir, kind, pack) {
                    Ok(file) => file,
                    Err(error) if error.kind() == ErrorKind::NotFound => continue,
                    Err(error) => return Err(error.into()),
                };
                lengths[kind as usize].insert(pack, file.metadata()?.len());
                contents
                    .packs(kind)
                    .insert(pack, Arc::new(OnDisk::from(file)));
            }
        }
        let mut used: [HashMap<u32, u64>; 2] = Default::default();
        let before = contents.entries.len();
        contents.entries.retain(|entry| {
            Kind::ALL.into_iter().all(|kind| {
                let payload = entry.meta.payload_len(kind);
                if payload == 0 {
                    return true;
                }
                let location = entry.location(kind);
                let end = location.offset as u64 + (PACK_RECORD + payload) as u64;
                let last = used[kind as usize].entry(location.pack).or_default();
                *last = end.max(*last);
                lengths[kind as usize]
                    .get(&location.pack)
                    .is_some_and(|&length| end <= length)
            })
        });
        recovery.missing_pixels = before - contents.entries.len();

        // Continue the newest pack only if it ends exactly where the index says.
        // Otherwise it holds an unfinished write, and a new pack is started.
        for kind in Kind::ALL {
            let tail = &mut tails[kind as usize];
            let Some(newest) = tail.next_pack.checked_sub(1) else {
                continue;
            };
            let length = lengths[kind as usize].get(&newest);
            if length.is_some() && length == used[kind as usize].get(&newest) {
                let file = contents.packs(kind)[&newest].clone();
                tail.current = Some((newest, file, length.copied().unwrap_or(0)));
            }
        }

        Ok(Self {
            dir: Some(dir.to_owned()),
            options,
            index: Some(index),
            index_len,
            contents: Arc::new(RwLock::new(contents)),
            tails,
            next_sequence,
            pending: Vec::new(),
            pending_bytes: 0,
            recovery,
            broken: false,
            _lock: Some(lock),
        })
    }

    /// Without any file, and with what another one has now. Neither sees what is written to the
    /// other from now on.
    pub fn in_memory(like: Option<&Reader>) -> Self {
        let contents = like.map_or_else(Contents::default, |like| {
            like.0
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        });
        // Those of the other one get nothing more from here.
        let next = |packs: &HashMap<u32, Arc<dyn Pack>>| Tail {
            current: None,
            next_pack: packs.keys().max().map_or(0, |last| last + 1),
        };
        let tails = [next(&contents.small), next(&contents.large)];
        Self {
            dir: None,
            options: Options::default(),
            index: None,
            index_len: 0,
            contents: Arc::new(RwLock::new(contents)),
            tails,
            next_sequence: 1 << 32,
            pending: Vec::new(),
            pending_bytes: 0,
            recovery: Recovery::default(),
            broken: false,
            _lock: None,
        }
    }

    pub fn recovery(&self) -> Recovery {
        self.recovery
    }

    pub fn reader(&self) -> Reader {
        Reader(self.contents.clone())
    }

    /// Adds or replaces a photo's thumbnails. `levels` holds BC1 data for each
    /// of [`stored_sizes`], smallest first. `source_key` identifies the version
    /// of the photo file. Readers see the photo after the next commit.
    pub fn put(
        &mut self,
        photo: PhotoId,
        source_key: u64,
        (width, height): (u32, u32),
        max: ThumbSize,
        levels: &[&[u8]],
    ) -> Result<(), Error> {
        if width == 0 || height == 0 {
            return Err(Error::InvalidInput("empty photo"));
        }
        let expected = stored_sizes(width, height, max).map(|s| level_len(width, height, s));
        if !expected.eq(levels.iter().map(|level| level.len())) {
            return Err(Error::InvalidInput("sizes do not match the photo"));
        }
        let meta = Meta {
            photo,
            sequence: self.take_sequence(),
            source_key,
            width,
            height,
            max,
        };
        let mut tiny = [0; TINY];
        tiny[..levels[0].len()].copy_from_slice(levels[0]);
        let mut images = levels.iter();
        let records = Kind::ALL.map(|kind| {
            let payload = meta.payload_len(kind);
            let mut record = Vec::new();
            if payload > 0 {
                record.reserve_exact(PACK_RECORD + payload);
                encode_pack_record(&meta, kind, &mut record);
                for (size, image) in meta.sizes(kind).zip(images.by_ref()) {
                    record.extend(*image);
                    record.extend(meta.level_checksum(size, image).to_le_bytes());
                }
            }
            record
        });
        self.pending_bytes += records.iter().map(Vec::len).sum::<usize>();
        self.pending.push(Pending::Store {
            meta,
            tiny,
            records,
        });
        if self.pending_bytes >= self.options.buffer_bytes {
            self.commit()?;
        }
        Ok(())
    }

    /// Forgets a photo from the next commit on. Its pixels stay in the pack.
    pub fn remove(&mut self, photo: PhotoId) {
        let sequence = self.take_sequence();
        self.pending.push(Pending::Remove(photo, sequence));
    }

    fn take_sequence(&mut self) -> u64 {
        self.next_sequence += 1;
        self.next_sequence - 1
    }

    /// Writes everything waiting and makes it durable. After an error the
    /// photos of this commit are missing and can be put again.
    pub fn commit(&mut self) -> Result<(), Error> {
        if self.broken {
            // The disk may be back, or have space again.
            let cut = self.index.as_mut().map(|index| cut(index, self.index_len));
            if cut.is_some_and(|cut| cut.is_err()) {
                return Err(Error::Broken);
            }
            self.broken = false;
        }
        let pending = std::mem::take(&mut self.pending);
        self.pending_bytes = 0;
        if pending.is_empty() {
            return Ok(());
        }
        let _scope = scope("thumbnails: commit").of(pending.len());
        trace!("{} photos written", pending.len());
        let mut locations = vec![[Location::NONE; 2]; pending.len()];
        for kind in Kind::ALL {
            let written = self.write_packs(kind, &pending, &mut locations);
            if written.is_err() {
                // The end of this pack is unknown now. Leave it behind.
                self.tails[kind as usize].current = None;
            }
            written?;
        }

        let mut bytes = Vec::with_capacity(pending.len() * INDEX_RECORD);
        for (item, &[small, large]) in pending.iter().zip(&locations) {
            let record = match item {
                Pending::Store { meta, tiny, .. } => IndexRecord::Stored {
                    meta: *meta,
                    small,
                    large,
                    tiny: *tiny,
                },
                Pending::Remove(photo, sequence) => IndexRecord::Removed {
                    photo: *photo,
                    sequence: *sequence,
                },
            };
            record.encode(&mut bytes);
        }
        if let Some(index) = &mut self.index {
            let written = index.write_all(&bytes).and_then(|()| index.sync_data());
            if let Err(error) = written {
                // Part of a record would misalign all later ones.
                self.broken = cut(index, self.index_len).is_err();
                return Err(error.into());
            }
        }
        self.index_len += bytes.len() as u64;

        let mut contents = self
            .contents
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        for kind in Kind::ALL {
            // Packs filled within this commit were added by `write_packs`.
            if let Some((pack, file, _)) = &self.tails[kind as usize].current {
                contents.packs(kind).insert(*pack, file.clone());
            }
        }
        for (item, [small, large]) in pending.into_iter().zip(locations) {
            match item {
                Pending::Store { meta, tiny, .. } => {
                    let entry = Entry {
                        meta,
                        small,
                        large,
                        tiny,
                    };
                    contents.entries.insert(meta.photo, entry);
                }
                Pending::Remove(photo, _) => {
                    contents.entries.remove(&photo);
                }
            }
        }
        Ok(())
    }

    /// Appends all records of one kind, one large write per pack, and syncs.
    fn write_packs(
        &mut self,
        kind: Kind,
        pending: &[Pending],
        locations: &mut [[Location; 2]],
    ) -> Result<(), Error> {
        let mut buffer = Vec::new();
        for (item, location) in pending.iter().zip(locations) {
            let Pending::Store { records, .. } = item else {
                continue;
            };
            let record = &records[kind as usize];
            if record.is_empty() {
                continue;
            }
            let full = self.tails[kind as usize]
                .current
                .as_ref()
                .is_some_and(|(_, _, length)| {
                    let used = length + buffer.len() as u64;
                    used > FILE_HEADER as u64
                        && used + record.len() as u64 > self.options.pack_bytes
                });
            if full {
                self.flush(kind, &mut buffer)?;
                self.tails[kind as usize].current = None;
            }
            let tail = &mut self.tails[kind as usize];
            if tail.current.is_none() {
                let pack = tail.next_pack;
                // Never reuse the number, even if creating it fails half way.
                tail.next_pack += 1;
                let file: Arc<dyn Pack> = match &self.dir {
                    Some(dir) => {
                        let file = create_pack(dir, kind, pack)?;
                        sync_dir(dir)?;
                        Arc::new(OnDisk::from(file))
                    }
                    None => Arc::new(Mutex::new(file_header(PACK_MAGIC))),
                };
                self.contents
                    .write()
                    .unwrap_or_else(PoisonError::into_inner)
                    .packs(kind)
                    .insert(pack, file.clone());
                tail.current = Some((pack, file, FILE_HEADER as u64));
            }
            let (pack, _, length) = tail.current.as_ref().expect("opened above");
            location[kind as usize] = Location {
                pack: *pack,
                offset: (length + buffer.len() as u64) as u32,
            };
            buffer.extend(record);
        }
        self.flush(kind, &mut buffer)
    }

    fn flush(&mut self, kind: Kind, buffer: &mut Vec<u8>) -> Result<(), Error> {
        if buffer.is_empty() {
            return Ok(());
        }
        let (_, file, length) = self.tails[kind as usize]
            .current
            .as_mut()
            .expect("a pack is open while its buffer is not empty");
        file.append(buffer)?;
        *length += buffer.len() as u64;
        buffer.clear();
        Ok(())
    }
}

/// Not in append mode: Windows does not let such files be shortened. Whoever
/// opens or shortens the index leaves its position at the end.
fn open_index(path: &Path) -> std::io::Result<File> {
    OpenOptions::new().read(true).write(true).open(path)
}

fn cut(file: &mut File, length: u64) -> std::io::Result<()> {
    file.set_len(length)?;
    file.seek(SeekFrom::Start(length))?;
    Ok(())
}

/// Passes on all records, in the order in which they were written.
fn load(dir: &Path, mut take: impl FnMut(IndexRecord)) -> Result<Loaded, Error> {
    let path = dir.join("index");
    let mut file = match open_index(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return rebuild(dir, take),
        Err(error) => return Err(error.into()),
    };
    let mut header = Vec::new();
    (&mut file)
        .take(FILE_HEADER as u64)
        .read_to_end(&mut header)?;
    match read_file_header(&header, INDEX_MAGIC) {
        Some(version) if version > VERSION => return Err(Error::NewerFormat(version)),
        Some(_) => {}
        None => {
            drop(file);
            return rebuild(dir, take);
        }
    }
    // In parts, because it can be larger than what is kept of it.
    let mut recovery = Recovery::default();
    let mut part = Vec::new();
    let (mut length, mut index_len) = (FILE_HEADER as u64, FILE_HEADER as u64);
    let mut bad = 0;
    loop {
        part.clear();
        let read = (INDEX_RECORD * RECORDS_READ) as u64;
        (&mut file).take(read).read_to_end(&mut part)?;
        if part.is_empty() {
            break;
        }
        for bytes in part.chunks(INDEX_RECORD) {
            length += bytes.len() as u64;
            match IndexRecord::decode(bytes) {
                None => bad += 1,
                Some(record) => {
                    // Damage at the very end is an unfinished write. Anywhere else, skip
                    // it.
                    recovery.damaged_records += std::mem::take(&mut bad);
                    index_len = length;
                    take(record);
                }
            }
        }
    }
    recovery.index_tail_bytes = length - index_len;
    if recovery.index_tail_bytes > 0 {
        cut(&mut file, index_len)?;
        file.sync_data()?;
    }
    Ok(Loaded {
        index: file,
        index_len,
        recovery,
    })
}

/// Recreates the index from the record headers in the packs.
fn rebuild(dir: &Path, take: impl FnMut(IndexRecord)) -> Result<Loaded, Error> {
    type Found = (Meta, Location, [u8; TINY]);
    let mut found: [HashMap<(PhotoId, u64), Found>; 2] = Default::default();
    let mut had_packs = false;
    for kind in Kind::ALL {
        for pack in list_packs(dir, kind)? {
            had_packs = true;
            let file = File::open(pack_path(dir, kind, pack))?;
            if !has_pack_header(&file) {
                continue;
            }
            let length = file.metadata()?.len();
            let mut offset = FILE_HEADER as u64;
            while offset < length && offset <= u32::MAX as u64 {
                // The header and, in small packs, the 8 px image behind it.
                let mut head = vec![0; (PACK_RECORD + TINY).min((length - offset) as usize)];
                read_at(&file, &mut head, offset)?;
                let Some(meta) = decode_pack_record(&head, kind) else {
                    // Without a length there is no way to find the next record.
                    break;
                };
                let end = offset + (PACK_RECORD + meta.payload_len(kind)) as u64;
                if end > length {
                    break;
                }
                let mut tiny = [0; TINY];
                if kind == Kind::Small {
                    let bytes = &head[PACK_RECORD..][..meta.level_len(ThumbSize::MIN)];
                    tiny[..bytes.len()].copy_from_slice(bytes);
                }
                let location = Location {
                    pack,
                    offset: offset as u32,
                };
                found[kind as usize].insert((meta.photo, meta.sequence), (meta, location, tiny));
                offset = end;
            }
        }
    }

    let [small, large] = found;
    let mut newest: HashMap<PhotoId, IndexRecord> = HashMap::new();
    for (key, (meta, small, tiny)) in small {
        let large = if meta.payload_len(Kind::Large) == 0 {
            Location::NONE
        } else {
            match large.get(&key) {
                Some((other, location, _)) if *other == meta => *location,
                _ => continue,
            }
        };
        let older = |r: &IndexRecord| matches!(r, IndexRecord::Stored { meta: m, .. } if m.sequence < meta.sequence);
        if newest.get(&meta.photo).is_none_or(older) {
            let record = IndexRecord::Stored {
                meta,
                small,
                large,
                tiny,
            };
            newest.insert(meta.photo, record);
        }
    }
    let mut records: Vec<IndexRecord> = newest.into_values().collect();
    records.sort_by_key(|record| match record {
        IndexRecord::Stored { meta, .. } => meta.sequence,
        IndexRecord::Removed { sequence, .. } => *sequence,
    });

    let mut bytes = file_header(INDEX_MAGIC);
    for record in &records {
        record.encode(&mut bytes);
    }
    let temporary = dir.join("index.new");
    let mut file = File::create(&temporary)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&temporary, dir.join("index"))?;
    sync_dir(dir)?;
    records.into_iter().for_each(take);
    let mut index = open_index(&dir.join("index"))?;
    index.seek(SeekFrom::End(0))?;
    Ok(Loaded {
        index,
        index_len: bytes.len() as u64,
        recovery: Recovery {
            rebuilt: had_packs,
            ..Default::default()
        },
    })
}
