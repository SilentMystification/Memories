//! Looks at what photos show, if the user has turned that on, and finds photos by it: "a cat"
//! also finds photos where no word says so. Everything happens on this computer.

use memories_catalog::Sights;
use memories_codec::image::Image;
use memories_core::PhotoId;
use memories_looking::{normalized, Looker, Model};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Photos are looked at in this size along the longest side. The model sees a smaller square.
pub(crate) const LONGEST: u32 = 448;
/// The numbers of a photo are stored as bytes, times this.
const SCALE: f32 = 500.0;
/// Words that are asked for are kept, up to so many.
const MOST_ASKED: usize = 100;
/// Photos in each block but the last. One that is added copies one block.
const BLOCK: usize = 4096;

/// Loads the model from the folder of the models. Tests have their own.
pub type OpenLooker = Arc<dyn Fn(&Model, &Path) -> Result<Box<dyn Looker>, String> + Send + Sync>;

pub(crate) fn real_looker() -> OpenLooker {
    Arc::new(|model, folder| {
        for part in model.parts {
            let wanted = memories_online::Wanted {
                hash: part.hash,
                bytes: part.bytes,
            };
            // It is what the program was made for, or nobody knows what it does.
            if !memories_online::is_wanted(&folder.join(part.file), wanted) {
                return Err("the model is not there".into());
            }
            memories_scheduler::alive();
        }
        memories_looking::open(model, folder).map_err(|error| error.to_string())
    })
}

/// Where the files of this model are.
pub(crate) fn there(folder: &Path, model: &Model) -> bool {
    model
        .parts
        .iter()
        .all(|part| folder.join(part.file).exists())
}

/// The numbers of many photos, one after the other in one piece of memory.
#[derive(Clone, Default)]
struct Block {
    photos: Vec<PhotoId>,
    /// [`Looks::width`] for each photo. All zero for one that could not be looked at.
    numbers: Vec<i8>,
}

/// What was seen so far, and the model that can tell what words are like it.
#[derive(Clone, Default)]
pub struct Looks {
    looker: Option<Arc<dyn Looker>>,
    /// Numbers of each photo, or 0 while no photo has any.
    width: usize,
    blocks: Vec<Arc<Block>>,
    /// The numbers of words that were asked for, without those of any photo at all.
    asked: Arc<Mutex<HashMap<String, Arc<[f32]>>>>,
    /// The photos that show the words, as long as no photo is added.
    found: Arc<Mutex<HashMap<String, Arc<Vec<PhotoId>>>>>,
}

impl std::fmt::Debug for Looks {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Looks({} photos)", self.seen())
    }
}

impl Looks {
    pub fn seen(&self) -> usize {
        let last = self.blocks.last();
        last.map_or(0, |last| {
            (self.blocks.len() - 1) * BLOCK + last.photos.len()
        })
    }

    /// Puts the numbers of a photo in a row: that of its older ones, or the next.
    fn put(&mut self, row: usize, photo: PhotoId, numbers: &[u8]) {
        if self.width == 0 && !numbers.is_empty() {
            // Those before could not be looked at.
            self.width = numbers.len();
            for block in &mut self.blocks {
                let block = Arc::make_mut(block);
                block.numbers = vec![0; block.photos.len() * self.width];
            }
        }
        let width = self.width;
        if row / BLOCK == self.blocks.len() {
            self.blocks.push(Arc::default());
        }
        let block = Arc::make_mut(&mut self.blocks[row / BLOCK]);
        let at = row % BLOCK;
        if at == block.photos.len() {
            block.photos.push(photo);
            block.numbers.resize(block.photos.len() * width, 0);
        }
        let own = &mut block.numbers[at * width..(at + 1) * width];
        if numbers.len() == width {
            own.iter_mut().zip(numbers).for_each(|(a, &b)| *a = b as i8);
        } else {
            own.fill(0);
        }
    }

    /// What has to be in the numbers of a photo that shows this. `None` if there is no model.
    fn asked(&self, words: &str) -> Option<Arc<[f32]>> {
        let looker = self.looker.as_ref()?;
        let mut asked = self.asked.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = asked.get(words) {
            return Some(known.clone());
        }
        let (wanted, any) = (looker.words(words).ok()?, looker.words("a photo").ok()?);
        let apart: Arc<[f32]> = wanted.iter().zip(&any).map(|(a, b)| a - b).collect();
        if asked.len() >= MOST_ASKED {
            asked.clear();
        }
        asked.insert(words.to_owned(), apart.clone());
        Some(apart)
    }

    /// The photos that show what the words say.
    pub fn showing(&self, words: &str) -> Arc<Vec<PhotoId>> {
        let found = || self.found.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = found().get(words) {
            return known.clone();
        }
        let (Some(looker), Some(apart)) = (&self.looker, self.asked(words)) else {
            return Arc::default();
        };
        let photos = Arc::new(self.like(&apart, looker.margin() * SCALE));
        let mut found = found();
        if found.len() >= MOST_ASKED {
            found.clear();
        }
        found.insert(words.to_owned(), photos.clone());
        photos
    }

    /// The photos whose numbers give more than `least` with these. In whole numbers, which is
    /// several times as fast.
    fn like(&self, apart: &[f32], least: f32) -> Vec<PhotoId> {
        let largest = apart.iter().fold(0f32, |most, a| most.max(a.abs()));
        if apart.len() != self.width || largest == 0.0 {
            return Vec::new();
        }
        // So large that the sum of 4096 of them still fits.
        let scale = 4000.0 / largest;
        let apart: Vec<i16> = apart.iter().map(|a| (a * scale).round() as i16).collect();
        let least = (least * scale).floor() as i32;
        // The user waits, and a million photos are half a gigabyte.
        let crew = memories_scheduler::Crew::take(2);
        let threads = crew.as_ref().map_or(1, |crew| crew.threads());
        let found = memories_scheduler::each(threads, &self.blocks, |block| {
            let mut out = Vec::new();
            let each = block.photos.iter().zip(block.numbers.chunks(self.width));
            for (&photo, numbers) in each {
                let like: i32 = (apart.iter().zip(numbers))
                    .map(|(&a, &n)| a as i32 * n as i32)
                    .sum();
                if like > least && numbers.iter().any(|&n| n != 0) {
                    out.push(photo);
                }
            }
            out
        });
        found.concat()
    }
}

fn packed(numbers: &[f32]) -> Vec<i8> {
    let numbers = normalized(numbers.to_vec());
    numbers.iter().map(|n| (n * SCALE) as i8).collect()
}

/// Shared by everyone who looks, and who searches.
#[derive(Default)]
pub(crate) struct Gallery {
    inner: Mutex<Inner>,
    /// Held while everything is loaded or deleted, or one would undo the other.
    whole: Mutex<()>,
}

#[derive(Default)]
struct Inner {
    /// While the user wants photos to be looked at.
    looker: Option<Arc<dyn Looker>>,
    store: Option<Arc<Sights>>,
    /// The key that the file of each photo had when it was looked at, and its row in `looks`.
    seen: HashMap<PhotoId, (u64, u32)>,
    looks: Arc<Looks>,
    /// Not in `looks` yet, because copying a block takes a moment.
    new: Vec<(u32, PhotoId, Vec<u8>)>,
}

impl Gallery {
    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Loads what was seen before, of photos that are still there. Without a model nothing can
    /// be searched, and nothing is loaded.
    pub fn open(
        &self,
        library: &Path,
        looker: Option<Box<dyn Looker>>,
        is_there: &dyn Fn(PhotoId) -> bool,
    ) -> Result<(), String> {
        let _whole = self.whole.lock().unwrap_or_else(PoisonError::into_inner);
        self.close();
        let Some(looker) = looker.map(Arc::<dyn Looker>::from) else {
            return Ok(());
        };
        let text = |error: memories_catalog::Error| error.to_string();
        let store = Sights::of(library, looker.id()).map_err(text)?;
        let mut looks = Looks {
            looker: Some(looker.clone()),
            ..Looks::default()
        };
        let mut seen = HashMap::new();
        let mut gone = HashSet::new();
        store
            .each(|photo, key, numbers| {
                if is_there(photo) {
                    let row = seen.len();
                    seen.insert(photo, (key, row as u32));
                    looks.put(row, photo, numbers);
                } else {
                    gone.insert(photo);
                }
            })
            .map_err(text)?;
        if !gone.is_empty() {
            store.remove(&gone).map_err(text)?;
        }
        *self.inner() = Inner {
            looker: Some(looker),
            store: Some(Arc::new(store)),
            seen,
            looks: Arc::new(looks),
            new: Vec::new(),
        };
        Ok(())
    }

    /// Nothing is looked at or searched any more.
    pub fn close(&self) {
        *self.inner() = Inner::default();
    }

    pub fn looker(&self) -> Option<Arc<dyn Looker>> {
        self.inner().looker.clone()
    }

    pub fn has_seen(&self, photo: PhotoId, source_key: u64) -> bool {
        let inner = self.inner();
        let known = inner.seen.get(&photo);
        known.is_some_and(|(key, _)| *key == source_key)
    }

    /// Keeps what this model saw, unless the user has changed their mind since.
    pub fn put(
        &self,
        looker: &Arc<dyn Looker>,
        photo: PhotoId,
        source_key: u64,
        image: Option<&Image>,
    ) -> Result<(), String> {
        let numbers = match image {
            Some(image) => looker
                .picture(image.width as usize, image.height as usize, &image.rgb)
                .map_err(|error| error.to_string())?,
            None => Vec::new(),
        };
        let numbers = packed(&numbers);
        let mut inner = self.inner();
        let same = |now: &Arc<dyn Looker>| Arc::ptr_eq(now, looker);
        if !inner.looker.as_ref().is_some_and(same) {
            return Ok(());
        }
        let seen = (photo, source_key, numbers);
        if let Some(store) = &inner.store {
            store.put(&seen).map_err(|error| error.to_string())?;
        }
        let next = inner.seen.len() as u32;
        let known = inner.seen.entry(photo).or_insert((source_key, next));
        known.0 = source_key;
        let row = known.1;
        let numbers = seen.2.iter().map(|&n| n as u8).collect();
        inner.new.push((row, photo, numbers));
        Ok(())
    }

    /// Everything until now.
    pub fn looks(&self) -> Arc<Looks> {
        let mut inner = self.inner();
        if !inner.new.is_empty() {
            let new = std::mem::take(&mut inner.new);
            let looks = Arc::make_mut(&mut inner.looks);
            // What was found holds only for the photos of before.
            looks.found = Default::default();
            for (row, photo, numbers) in new {
                looks.put(row as usize, photo, &numbers);
            }
        }
        inner.looks.clone()
    }

    pub fn forget(&self, library: &Path) -> Result<(), memories_catalog::Error> {
        let _whole = self.whole.lock().unwrap_or_else(PoisonError::into_inner);
        *self.inner() = Inner::default();
        Sights::forget(library)
    }
}

/// The folder of the models, which is the one of those for faces.
pub(crate) fn folder(library: &Path) -> PathBuf {
    library.join(crate::people::MODELS_FOLDER)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sees how red and how blue a picture is.
    struct Colored;

    impl Looker for Colored {
        fn id(&self) -> &str {
            "colored"
        }

        fn picture(
            &self,
            _: usize,
            _: usize,
            rgb: &[u8],
        ) -> Result<Vec<f32>, memories_looking::Error> {
            Ok(vec![rgb[0] as f32, rgb[2] as f32])
        }

        fn words(&self, words: &str) -> Result<Vec<f32>, memories_looking::Error> {
            Ok(match words {
                "red" => vec![1.0, 0.0],
                "blue" => vec![0.0, 1.0],
                _ => vec![0.7, 0.7],
            })
        }

        fn margin(&self) -> f32 {
            0.0
        }
    }

    #[test]
    fn what_was_found_is_kept_until_a_photo_is_added_or_changed() {
        let dir = tempfile::tempdir().unwrap();
        let gallery = Gallery::default();
        let open = |gallery: &Gallery| {
            gallery
                .open(dir.path(), Some(Box::new(Colored)), &|_| true)
                .unwrap()
        };
        open(&gallery);
        let looker = gallery.looker().unwrap();
        let put = |photo: u64, key: u64, color: Option<[u8; 3]>| {
            let image = color.map(|rgb| Image {
                width: 1,
                height: 1,
                rgb: rgb.to_vec(),
            });
            gallery
                .put(&looker, PhotoId(photo), key, image.as_ref())
                .unwrap();
        };
        // One that cannot be looked at, before any that can.
        put(1, 1, None);
        for photo in 2..BLOCK as u64 + 10 {
            put(photo, 1, Some([200, 0, 0]));
        }
        let looks = gallery.looks();
        let red = looks.showing("red");
        assert_eq!(red.len(), BLOCK + 8);
        assert!(Arc::ptr_eq(&red, &gallery.looks().showing("red")));
        assert_eq!(looks.showing("blue").len(), 0);
        put(2, 2, Some([0, 0, 200]));
        let after = gallery.looks();
        assert_eq!(after.seen(), BLOCK + 9);
        assert_eq!(after.showing("blue")[..], [PhotoId(2)]);
        assert_eq!(after.showing("red").len(), BLOCK + 7);
        // What somebody holds stays as it was.
        assert_eq!(looks.showing("blue").len(), 0);
        // From the disk again.
        let again = Gallery::default();
        open(&again);
        assert!(again.has_seen(PhotoId(2), 2));
        assert_eq!(again.looks().seen(), BLOCK + 9);
        assert_eq!(again.looks().showing("blue")[..], [PhotoId(2)]);
    }
}
