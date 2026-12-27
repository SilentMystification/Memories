//! Looks at what photos show, if the user has turned that on, and finds photos by it: "a cat"
//! also finds photos where no word says so. Everything happens on this computer.

use memories_catalog::Sights;
use memories_codec::image::Image;
use memories_core::PhotoId;
use memories_looking::{normalized, Looker, Model};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Photos are looked at in this size along the longest side. The model sees a smaller square.
pub(crate) const LONGEST: u32 = 448;
/// The numbers of a photo are stored as bytes, times this.
const SCALE: f32 = 500.0;
/// Words that are asked for are kept, up to so many.
const MOST_ASKED: usize = 100;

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

/// What was seen so far, and the model that can tell what words are like it.
#[derive(Clone, Default)]
pub struct Looks {
    looker: Option<Arc<dyn Looker>>,
    photos: HashMap<PhotoId, Arc<[i8]>>,
    /// The numbers of words that were asked for, without those of any photo at all.
    asked: Arc<Mutex<HashMap<String, Arc<[f32]>>>>,
}

impl std::fmt::Debug for Looks {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Looks({} photos)", self.photos.len())
    }
}

impl Looks {
    pub fn seen(&self) -> usize {
        self.photos.len()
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
    pub fn showing(&self, words: &str) -> Vec<PhotoId> {
        let (Some(looker), Some(apart)) = (&self.looker, self.asked(words)) else {
            return Vec::new();
        };
        let least = looker.margin() * SCALE;
        let shows = |numbers: &[i8]| {
            let like: f32 = apart.iter().zip(numbers).map(|(a, &n)| a * n as f32).sum();
            numbers.len() == apart.len() && like > least
        };
        let found = self.photos.iter().filter(|(_, numbers)| shows(numbers));
        found.map(|(photo, _)| *photo).collect()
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
    /// The key that the file of each photo had when it was looked at.
    seen: HashMap<PhotoId, u64>,
    looks: Arc<Looks>,
    /// Not in `looks` yet, because copying all of them takes a moment.
    new: Vec<(PhotoId, Arc<[i8]>)>,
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
        let path = library.join(Sights::FILE);
        self.close();
        let Some(looker) = looker.map(Arc::<dyn Looker>::from) else {
            return Ok(());
        };
        let text = |error: memories_catalog::Error| error.to_string();
        let store = Sights::open(&path, Some(looker.id())).map_err(text)?;
        let (all, gone): (Vec<_>, Vec<_>) = store
            .all()
            .map_err(text)?
            .into_iter()
            .partition(|(photo, ..)| is_there(*photo));
        if !gone.is_empty() {
            let gone = gone.into_iter().map(|(photo, ..)| photo).collect();
            store.remove(&gone).map_err(text)?;
        }
        let mut looks = Looks {
            looker: Some(looker.clone()),
            ..Looks::default()
        };
        let mut seen = HashMap::with_capacity(all.len());
        for (photo, key, numbers) in all {
            seen.insert(photo, key);
            looks.photos.insert(photo, numbers.into());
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
        self.inner().seen.get(&photo) == Some(&source_key)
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
        inner.seen.insert(photo, source_key);
        inner.new.push((photo, seen.2.into()));
        Ok(())
    }

    /// Everything until now.
    pub fn looks(&self) -> Arc<Looks> {
        let mut inner = self.inner();
        if !inner.new.is_empty() {
            let new = std::mem::take(&mut inner.new);
            Arc::make_mut(&mut inner.looks).photos.extend(new);
        }
        inner.looks.clone()
    }

    pub fn forget(&self, library: &Path) -> Result<(), memories_catalog::Error> {
        let _whole = self.whole.lock().unwrap_or_else(PoisonError::into_inner);
        *self.inner() = Inner::default();
        Sights::forget(&library.join(Sights::FILE))
    }
}

/// The folder of the models, which is the one of those for faces.
pub(crate) fn folder(library: &Path) -> PathBuf {
    library.join(crate::people::MODELS_FOLDER)
}
