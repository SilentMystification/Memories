//! 8 px images of the whole library, arranged as rows of a texture atlas.

use memories_catalog::Column;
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

/// Which lines have to be sent. The images themselves are only put together for that: they
/// are in the thumbnail database already, and then on the GPU.
#[derive(Default)]
pub(crate) struct TinyAtlas {
    epoch: u32,
    /// Slots that have been sent, or will be.
    filled: usize,
    changed: BTreeSet<u32>,
}

impl TinyAtlas {
    /// Adds slots for photos not covered yet.
    pub fn extend(&mut self, epoch: u32, photos: usize) {
        if epoch != self.epoch {
            *self = Self {
                epoch,
                ..Default::default()
            };
        }
        if photos > self.filled {
            let line = |slot: usize| (slot / TINY_LINE as usize) as u32;
            self.changed.extend(line(self.filled)..=line(photos - 1));
            self.filled = photos;
        }
    }

    /// The image of the photo in this slot is new.
    pub fn renew(&mut self, slot: usize) {
        if slot < self.filled {
            self.changed.insert((slot / TINY_LINE as usize) as u32);
        }
    }

    /// Everything that changed since the last call. `photos` is indexed by slot, and has
    /// at least as many as were added.
    pub fn take_changes(&mut self, photos: &Column<PhotoId>, reader: &Reader) -> Vec<TinyLines> {
        let mut out: Vec<TinyLines> = Vec::new();
        for line in std::mem::take(&mut self.changed) {
            let bytes = draw(line, photos, reader);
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
                    bytes,
                }),
            }
        }
        out
    }
}

fn draw(line: u32, photos: &Column<PhotoId>, reader: &Reader) -> Vec<u8> {
    let mut bytes = EMPTY.repeat(TINY_LINE_BYTES / 8);
    let first = line as usize * TINY_LINE as usize;
    for place in 0..TINY_LINE as usize {
        let Some(photo) = photos.get(first + place) else {
            break;
        };
        let Some(thumb) = reader.tiny(*photo) else {
            continue;
        };
        let row_bytes = thumb.width.div_ceil(4) as usize * 8;
        for (row, blocks) in thumb.bc1.chunks(row_bytes).enumerate() {
            let at = row * ROW + place * 16;
            bytes[at..at + blocks.len()].copy_from_slice(blocks);
        }
    }
    bytes
}
