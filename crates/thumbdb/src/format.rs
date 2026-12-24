//! Byte layout of index and pack records. All numbers are little-endian.

use memories_core::{thumb::bc1_bytes, PhotoId, ThumbSize};

pub const VERSION: u32 = 1;
pub const FILE_HEADER: usize = 16;
pub const INDEX_MAGIC: &[u8; 8] = b"MEMTHIDX";
pub const PACK_MAGIC: &[u8; 8] = b"MEMTHPAK";

pub const INDEX_RECORD: usize = 88;
pub const PACK_RECORD: usize = 48;
const PACK_RECORD_MAGIC: u32 = 0x3152_544D; // "MTR1"
/// Checksum after each image.
pub const CHECKSUM: usize = 4;
/// An 8 px BC1 image is at most 2x2 blocks.
pub const TINY: usize = 32;

/// Largest size kept in the small packs.
const SMALL_MAX_PX: u32 = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Small,
    Large,
}

impl Kind {
    pub const ALL: [Self; 2] = [Self::Small, Self::Large];

    pub fn of(size: ThumbSize) -> Self {
        if size.px() <= SMALL_MAX_PX {
            Self::Small
        } else {
            Self::Large
        }
    }
}

/// Position of a record. `u32` offsets limit packs to 4 GiB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Location {
    pub pack: u32,
    pub offset: u32,
}

impl Location {
    /// Used when a photo has no large sizes.
    pub const NONE: Self = Self {
        pack: u32::MAX,
        offset: u32::MAX,
    };
}

/// What is known about a stored photo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Meta {
    pub photo: PhotoId,
    /// Increases with every write. The highest one is current.
    pub sequence: u64,
    pub source_key: u64,
    /// Size of the original, from which every thumbnail size follows.
    pub width: u32,
    pub height: u32,
    pub max: ThumbSize,
}

/// Sizes stored for a photo, smallest first. Photos are never upscaled, so
/// sizes beyond the first that holds the whole photo would be duplicates.
pub fn stored_sizes(width: u32, height: u32, max: ThumbSize) -> impl Iterator<Item = ThumbSize> {
    let longest = width.max(height);
    max.ladder()
        .filter(move |&size| size == ThumbSize::MIN || size.px() / 2 < longest)
}

/// Bytes of BC1 data for one size of a photo.
pub fn level_len(width: u32, height: u32, size: ThumbSize) -> usize {
    let (w, h) = size.fit(width, height);
    bc1_bytes(w, h) as usize
}

impl Meta {
    pub fn sizes(&self, kind: Kind) -> impl Iterator<Item = ThumbSize> + '_ {
        stored_sizes(self.width, self.height, self.max).filter(move |&s| Kind::of(s) == kind)
    }

    pub fn level_len(&self, size: ThumbSize) -> usize {
        level_len(self.width, self.height, size)
    }

    /// Offset of a size within its pack record.
    pub fn level_offset(&self, size: ThumbSize) -> usize {
        let before = self.sizes(Kind::of(size)).take_while(|&s| s < size);
        PACK_RECORD + before.map(|s| self.level_len(s) + CHECKSUM).sum::<usize>()
    }

    /// Bytes after the record header. Zero if there is nothing of this kind.
    pub fn payload_len(&self, kind: Kind) -> usize {
        self.sizes(kind).map(|s| self.level_len(s) + CHECKSUM).sum()
    }

    /// Covers the identity too, so a wrong pointer is not mistaken for data.
    pub fn level_checksum(&self, size: ThumbSize, bytes: &[u8]) -> u32 {
        let mut hash = crc32fast::Hasher::new();
        hash.update(&self.photo.0.to_le_bytes());
        hash.update(&self.sequence.to_le_bytes());
        hash.update(&size.px().to_le_bytes());
        hash.update(bytes);
        hash.finalize()
    }

    fn encode(&self, out: &mut Vec<u8>) {
        out.extend(self.photo.0.to_le_bytes());
        out.extend(self.sequence.to_le_bytes());
        out.extend(self.source_key.to_le_bytes());
        out.extend(self.width.to_le_bytes());
        out.extend(self.height.to_le_bytes());
        out.extend(self.max.px().to_le_bytes());
    }

    fn decode(r: &mut Fields) -> Option<Self> {
        let meta = Self {
            photo: PhotoId(r.u64()),
            sequence: r.u64(),
            source_key: r.u64(),
            width: r.u32(),
            height: r.u32(),
            max: ThumbSize::new(r.u32())?,
        };
        (meta.width > 0 && meta.height > 0).then_some(meta)
    }
}

/// Reads consecutive numbers from a slice whose length was already checked.
struct Fields<'a>(&'a [u8]);

impl<'a> Fields<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        head
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn u64(&mut self) -> u64 {
        u64::from_le_bytes(self.take(8).try_into().unwrap())
    }
}

fn seal(out: &mut Vec<u8>, start: usize) {
    let checksum = crc32fast::hash(&out[start..]);
    out.extend(checksum.to_le_bytes());
}

/// Returns the contents without the trailing checksum, if it matches.
pub fn unseal(bytes: &[u8]) -> Option<&[u8]> {
    let (body, checksum) = bytes.split_last_chunk::<4>()?;
    (crc32fast::hash(body) == u32::from_le_bytes(*checksum)).then_some(body)
}

pub fn file_header(magic: &[u8; 8]) -> Vec<u8> {
    let mut out = magic.to_vec();
    out.extend(VERSION.to_le_bytes());
    seal(&mut out, 0);
    debug_assert_eq!(out.len(), FILE_HEADER);
    out
}

/// Format version, if the header is intact.
pub fn read_file_header(bytes: &[u8], magic: &[u8; 8]) -> Option<u32> {
    let version = unseal(bytes.get(..FILE_HEADER)?)?.strip_prefix(magic)?;
    Some(Fields(version).u32())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IndexRecord {
    Stored {
        meta: Meta,
        small: Location,
        large: Location,
        tiny: [u8; TINY],
    },
    Removed {
        photo: PhotoId,
        sequence: u64,
    },
}

// The largest-size field of a removed photo, which no stored photo can have.
const REMOVED: u32 = 0;

impl IndexRecord {
    pub fn encode(&self, out: &mut Vec<u8>) {
        let start = out.len();
        match self {
            Self::Stored {
                meta,
                small,
                large,
                tiny,
            } => {
                meta.encode(out);
                for location in [small, large] {
                    out.extend(location.pack.to_le_bytes());
                    out.extend(location.offset.to_le_bytes());
                }
                out.extend(tiny);
            }
            Self::Removed { photo, sequence } => {
                out.extend(photo.0.to_le_bytes());
                out.extend(sequence.to_le_bytes());
                out.extend([0; 16]);
                out.extend(REMOVED.to_le_bytes());
                out.resize(start + INDEX_RECORD - CHECKSUM, 0);
            }
        }
        seal(out, start);
        debug_assert_eq!(out.len() - start, INDEX_RECORD);
    }

    /// `None` if the record is damaged.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let body = unseal(bytes)?;
        if body.len() != INDEX_RECORD - CHECKSUM {
            return None;
        }
        let mut r = Fields(body);
        if Fields(&body[32..]).u32() == REMOVED {
            return Some(Self::Removed {
                photo: PhotoId(r.u64()),
                sequence: r.u64(),
            });
        }
        let meta = Meta::decode(&mut r)?;
        let mut location = || Location {
            pack: r.u32(),
            offset: r.u32(),
        };
        let (small, large) = (location(), location());
        Some(Self::Stored {
            meta,
            small,
            large,
            tiny: r.take(TINY).try_into().unwrap(),
        })
    }
}

/// Header of a pack record. Only needed to rebuild a lost index.
pub fn encode_pack_record(meta: &Meta, kind: Kind, out: &mut Vec<u8>) {
    let start = out.len();
    out.extend(PACK_RECORD_MAGIC.to_le_bytes());
    meta.encode(out);
    out.extend((kind as u32).to_le_bytes());
    seal(out, start);
    debug_assert_eq!(out.len() - start, PACK_RECORD);
}

pub fn decode_pack_record(bytes: &[u8], kind: Kind) -> Option<Meta> {
    let mut r = Fields(unseal(bytes.get(..PACK_RECORD)?)?);
    if r.u32() != PACK_RECORD_MAGIC {
        return None;
    }
    let meta = Meta::decode(&mut r)?;
    (r.u32() == kind as u32).then_some(meta)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(px: u32) -> ThumbSize {
        ThumbSize::new(px).unwrap()
    }

    #[test]
    fn stores_no_duplicates_of_small_photos() {
        let sizes =
            |w, h| -> Vec<u32> { stored_sizes(w, h, size(512)).map(ThumbSize::px).collect() };
        assert_eq!(sizes(6000, 4000), [8, 16, 32, 64, 128, 256, 512]);
        assert_eq!(sizes(20, 10), [8, 16, 32]);
        assert_eq!(sizes(32, 10), [8, 16, 32]);
        assert_eq!(sizes(1, 1), [8]);
    }

    #[test]
    fn records_survive_a_round_trip_and_detect_damage() {
        let meta = Meta {
            photo: PhotoId(7),
            sequence: 9,
            source_key: 11,
            width: 6000,
            height: 4000,
            max: size(512),
        };
        let stored = IndexRecord::Stored {
            meta,
            small: Location { pack: 1, offset: 2 },
            large: Location::NONE,
            tiny: [5; TINY],
        };
        let removed = IndexRecord::Removed {
            photo: PhotoId(7),
            sequence: 10,
        };
        for record in [stored, removed] {
            let mut bytes = Vec::new();
            record.encode(&mut bytes);
            assert_eq!(IndexRecord::decode(&bytes), Some(record));
            for i in 0..bytes.len() {
                let mut damaged = bytes.clone();
                damaged[i] ^= 1;
                assert_eq!(IndexRecord::decode(&damaged), None);
            }
        }
        let mut bytes = Vec::new();
        encode_pack_record(&meta, Kind::Large, &mut bytes);
        assert_eq!(decode_pack_record(&bytes, Kind::Large), Some(meta));
        assert_eq!(decode_pack_record(&bytes, Kind::Small), None);
    }
}
