//! Entries by photo. The numbers of photos are close together, so a page for each range of
//! them needs less than half the memory of a hash table with single photos.

use crate::read::Entry;
use memories_core::PhotoId;
use std::collections::HashMap;

const PAGE: u64 = 1024;

#[derive(Clone, Default)]
struct Page {
    /// Empty places are `None`. As long as the last photo needs.
    entries: Vec<Option<Entry>>,
    count: usize,
}

#[derive(Clone, Default)]
pub(crate) struct Table {
    pages: HashMap<u64, Page>,
    len: usize,
}

impl Table {
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn get(&self, photo: &PhotoId) -> Option<&Entry> {
        let page = self.pages.get(&(photo.0 / PAGE))?;
        page.entries.get((photo.0 % PAGE) as usize)?.as_ref()
    }

    pub fn insert(&mut self, photo: PhotoId, entry: Entry) {
        let page = self.pages.entry(photo.0 / PAGE).or_default();
        let at = (photo.0 % PAGE) as usize;
        if page.entries.len() <= at {
            // Photos arrive in the order of their numbers, so the page will be full.
            page.entries
                .reserve_exact(PAGE as usize - page.entries.len());
            page.entries.resize(at + 1, None);
        }
        if page.entries[at].replace(entry).is_none() {
            page.count += 1;
            self.len += 1;
        }
    }

    pub fn remove(&mut self, photo: &PhotoId) {
        let number = photo.0 / PAGE;
        let Some(page) = self.pages.get_mut(&number) else {
            return;
        };
        let place = page.entries.get_mut((photo.0 % PAGE) as usize);
        if place.and_then(Option::take).is_some() {
            page.count -= 1;
            self.len -= 1;
            if page.count == 0 {
                self.pages.remove(&number);
            }
        }
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&Entry) -> bool) {
        let all = self
            .pages
            .values()
            .flat_map(|page| page.entries.iter().flatten());
        let gone: Vec<PhotoId> = all
            .filter(|entry| !keep(entry))
            .map(|entry| entry.meta.photo)
            .collect();
        gone.iter().for_each(|photo| self.remove(photo));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::{Location, Meta, TINY};
    use memories_core::ThumbSize;

    #[test]
    fn is_like_a_map() {
        let entry = |photo: u64, sequence| Entry {
            meta: Meta {
                photo: PhotoId(photo),
                sequence,
                source_key: 0,
                width: 1,
                height: 1,
                max: ThumbSize::MIN,
            },
            small: Location::NONE,
            large: Location::NONE,
            tiny: [0; TINY],
        };
        let mut table = Table::default();
        let numbers = [5, 1, 1023, 1024, 700_000, u64::MAX, 5];
        for (sequence, photo) in numbers.into_iter().enumerate() {
            table.insert(PhotoId(photo), entry(photo, sequence as u64));
        }
        assert_eq!(table.len(), 6);
        assert_eq!(table.get(&PhotoId(5)).unwrap().meta.sequence, 6);
        for other in [0, 2, 1025, 9999] {
            assert!(table.get(&PhotoId(other)).is_none());
            table.remove(&PhotoId(other));
        }
        table.remove(&PhotoId(1024));
        table.retain(|entry| entry.meta.photo.0 != 1);
        assert_eq!((table.len(), table.pages.len()), (4, 3));
        assert!(table.get(&PhotoId(1)).is_none() && table.get(&PhotoId(1023)).is_some());
    }
}
