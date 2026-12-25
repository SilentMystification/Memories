//! 8 px images of the whole library, arranged as rows of a texture atlas.

use memories_core::PhotoId;
use memories_thumbdb::Reader;
use std::collections::BTreeSet;

/// Images per line. A line is 4096 pixels wide and 8 high.
pub const TINY_LINE: u32 = 512;
/// BC1 data of one line: two rows of 1024 blocks.
pub const TINY_LINE_BYTES: usize = 2 * ROW;
const ROW: usize = TINY_LINE as usize * 2 * 8;
/// Shown until an image is ready: one flat gray block.
const EMPTY: [u8; 8] = [0x8E, 0x73, 0x8E, 0x73, 0, 0, 0, 0];
/// Lines sent in one event.
const CHUNK: usize = 64;

/// Consecutive lines of the atlas. Photo slot `s` is image `s % TINY_LINE` of
/// line `s / TINY_LINE`.
#[derive(Clone, Debug)]
pub struct TinyLines {
    /// Matches [`crate::Scene::epoch`]. Lines of other epochs do not mix.
    pub epoch: u32,
    pub first: u32,
    pub bytes: Vec<u8>,
}

#[derive(Default)]
pub(crate) struct TinyAtlas {
    epoch: u32,
    bytes: Vec<u8>,
    /// Photos in slots `0..filled` have been looked up.
    filled: usize,
    changed: BTreeSet<u32>,
}

impl TinyAtlas {
    /// Adds slots for photos not covered yet. `photos` is indexed by slot.
    pub fn extend(&mut self, epoch: u32, photos: &[PhotoId], reader: &Reader) {
        if epoch != self.epoch {
            *self = Self {
                epoch,
                ..Default::default()
            };
        }
        let lines = photos.len().div_ceil(TINY_LINE as usize);
        while self.bytes.len() < lines * TINY_LINE_BYTES {
            self.changed
                .insert((self.bytes.len() / TINY_LINE_BYTES) as u32);
            self.bytes.extend(EMPTY.repeat(TINY_LINE_BYTES / 8));
        }
        for (slot, &photo) in photos.iter().enumerate().skip(self.filled) {
            self.set(slot, photo, reader);
        }
        self.filled = self.filled.max(photos.len());
    }

    /// Copies the stored image of a photo into its slot.
    pub fn set(&mut self, slot: usize, photo: PhotoId, reader: &Reader) {
        let Some(thumb) = reader.tiny(photo) else {
            return;
        };
        let line = slot / TINY_LINE as usize;
        let left = slot % TINY_LINE as usize * 16;
        let row_bytes = thumb.width.div_ceil(4) as usize * 8;
        for (row, blocks) in thumb.bc1.chunks(row_bytes).enumerate() {
            let at = line * TINY_LINE_BYTES + row * ROW + left;
            self.bytes[at..at + blocks.len()].copy_from_slice(blocks);
        }
        self.changed.insert(line as u32);
    }

    /// Everything that changed since the last call.
    pub fn take_changes(&mut self) -> Vec<TinyLines> {
        let mut out: Vec<TinyLines> = Vec::new();
        for line in std::mem::take(&mut self.changed) {
            let bytes = &self.bytes[line as usize * TINY_LINE_BYTES..][..TINY_LINE_BYTES];
            match out.last_mut() {
                Some(last)
                    if last.bytes.len() < CHUNK * TINY_LINE_BYTES
                        && last.first + (last.bytes.len() / TINY_LINE_BYTES) as u32 == line =>
                {
                    last.bytes.extend(bytes)
                }
                _ => out.push(TinyLines {
                    epoch: self.epoch,
                    first: line,
                    bytes: bytes.to_vec(),
                }),
            }
        }
        out
    }
}
