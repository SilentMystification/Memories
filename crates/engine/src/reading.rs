//! Reads the text in photos, if the user has turned that on, and finds photos by it.
//! Everything happens on this computer.

use crate::people::MODELS_FOLDER;
use crate::FaceModelNews;
use memories_catalog::{Pages, TextLine};
use memories_codec::image::Image;
use memories_core::{Edit, PhotoId};
use memories_reading::{Cards, Paddle, Picture, Reader, MODEL};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Photos are read in this size, along the longest side. Lines are looked for in a smaller
/// one, and read in this one.
pub(crate) const LONGEST: u32 = 3200;

/// Opens the model in this file. Graphics cards may help. Tests have their own.
pub type OpenReader = Arc<dyn Fn(&Path, &Cards) -> Result<Box<dyn Reader>, String> + Send + Sync>;

pub(crate) fn real_reader() -> OpenReader {
    Arc::new(|file, cards| {
        let wanted = memories_online::Wanted {
            hash: MODEL.hash,
            bytes: MODEL.bytes,
        };
        // It is what the program was made for, or nobody knows what it does.
        if !memories_online::is_wanted(file, wanted) {
            return Err("the model is not there".into());
        }
        let reader = Paddle::open(file, cards).map_err(|error| error.to_string())?;
        Ok(Box::new(reader))
    })
}

pub(crate) fn file_in(library: &Path) -> PathBuf {
    library.join(MODELS_FOLDER).join(MODEL.file)
}

/// What a photo says.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub lines: Vec<TextLine>,
    /// All of it for the search: small letters, without accents, one space between lines.
    plain: String,
}

impl Page {
    pub fn new(lines: Vec<TextLine>) -> Self {
        let all: Vec<String> = lines.iter().map(|line| folded(&line.text)).collect();
        Self {
            plain: all.join(" "),
            lines,
        }
    }

    /// As one would type it from the photo.
    pub fn text(&self) -> String {
        let lines: Vec<&str> = self.lines.iter().map(|line| line.text.as_str()).collect();
        lines.join("\n")
    }

    pub(crate) fn plain(&self) -> &str {
        &self.plain
    }
}

/// Letters as the search compares them. Japanese and Chinese texts often have wide forms of
/// Latin letters and numbers.
pub(crate) fn folded(text: &str) -> String {
    let narrow = text.chars().map(|c| match c {
        '！'..='～' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
        '\u{3000}' => ' ',
        other => other,
    });
    crate::search::plain(&narrow.collect::<String>())
}

/// Whether letters are written without spaces between words.
fn is_dense(text: &str) -> bool {
    text.chars().any(|c| c >= '\u{2E80}')
}

/// Whether a text that is [`folded`] has a word, or something that is written there. Words
/// count from their beginning. Long ones count inside of others as well, because a space can
/// be missing in what was read.
pub(crate) fn has(plain: &str, wanted: &str, phrase: bool) -> bool {
    const LONG: usize = 6;
    let wanted = wanted.trim();
    if wanted.is_empty() {
        return false;
    }
    if phrase || is_dense(wanted) || wanted.chars().count() >= LONG {
        return plain.contains(wanted);
    }
    plain.match_indices(wanted).any(|(at, _)| {
        let mut before = plain[..at].chars().rev();
        match before.next() {
            None => true,
            // The end of 1,249 is no number of its own.
            Some('.' | ',') if wanted.starts_with(|c: char| c.is_ascii_digit()) => {
                !before.next().is_some_and(|c| c.is_ascii_digit())
            }
            Some(c) => !c.is_alphanumeric(),
        }
    })
}

/// What was read so far.
#[derive(Clone, Debug, Default)]
pub struct Words {
    /// Of photos that say something.
    pub pages: HashMap<PhotoId, Arc<Page>>,
    /// Photos that were read, also those without text.
    pub read: usize,
}

/// Shared by everyone who reads, and who shows what was read.
#[derive(Default)]
pub(crate) struct Desk {
    inner: Mutex<Inner>,
    /// Held while everything is loaded or deleted, or one would undo the other.
    whole: Mutex<()>,
}

#[derive(Default)]
struct Inner {
    /// While the user wants photos to be read.
    reader: Option<Arc<dyn Reader>>,
    store: Option<Arc<Pages>>,
    /// The key that the file of each photo had when it was read.
    seen: HashMap<PhotoId, u64>,
    words: Arc<Words>,
    /// Not in `words` yet, because copying all of them takes a moment.
    new: Vec<(PhotoId, Option<Arc<Page>>)>,
}

impl Desk {
    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Loads what was read before, of photos that are still there. Without a reader, that is
    /// all.
    pub fn open(
        &self,
        library: &Path,
        reader: Option<Box<dyn Reader>>,
        is_there: &dyn Fn(PhotoId) -> bool,
    ) -> Result<(), String> {
        let _whole = self.whole.lock().unwrap_or_else(PoisonError::into_inner);
        let path = library.join(Pages::FILE);
        self.close();
        if reader.is_none() && !path.exists() {
            return Ok(());
        }
        let text = |error: memories_catalog::Error| error.to_string();
        let store = Pages::open(&path, reader.as_ref().map(|reader| reader.id())).map_err(text)?;
        let (all, gone): (Vec<_>, Vec<_>) = store
            .all()
            .map_err(text)?
            .into_iter()
            .partition(|(photo, ..)| is_there(*photo));
        if !gone.is_empty() {
            let gone = gone.into_iter().map(|(photo, ..)| photo).collect();
            store.remove(&gone).map_err(text)?;
        }
        let mut words = Words {
            read: all.len(),
            ..Words::default()
        };
        let mut seen = HashMap::with_capacity(all.len());
        for (photo, key, lines) in all {
            seen.insert(photo, key);
            if !lines.is_empty() {
                words.pages.insert(photo, Arc::new(Page::new(lines)));
            }
        }
        *self.inner() = Inner {
            reader: reader.map(Arc::from),
            store: Some(Arc::new(store)),
            seen,
            words: Arc::new(words),
            new: Vec::new(),
        };
        Ok(())
    }

    /// Nothing is read any more. What is known stays.
    pub fn close(&self) {
        self.inner().reader = None;
    }

    pub fn reader(&self) -> Option<Arc<dyn Reader>> {
        self.inner().reader.clone()
    }

    pub fn has_read(&self, photo: PhotoId, source_key: u64) -> bool {
        self.inner().seen.get(&photo) == Some(&source_key)
    }

    /// Keeps what was read by this reader, unless the user has changed their mind since.
    pub fn put(
        &self,
        reader: &Arc<dyn Reader>,
        photo: PhotoId,
        source_key: u64,
        lines: Vec<TextLine>,
    ) -> Result<(), memories_catalog::Error> {
        let mut inner = self.inner();
        if !inner
            .reader
            .as_ref()
            .is_some_and(|now| Arc::ptr_eq(now, reader))
        {
            return Ok(());
        }
        let read = (photo, source_key, lines);
        if let Some(store) = &inner.store {
            store.put(&read)?;
        }
        let page = (!read.2.is_empty()).then(|| Arc::new(Page::new(read.2)));
        inner.seen.insert(photo, source_key);
        inner.new.push((photo, page));
        Ok(())
    }

    /// Everything until now.
    pub fn words(&self) -> Arc<Words> {
        let mut inner = self.inner();
        if !inner.new.is_empty() {
            let new = std::mem::take(&mut inner.new);
            let read = inner.seen.len();
            let words = Arc::make_mut(&mut inner.words);
            for (photo, page) in new {
                match page {
                    Some(page) => words.pages.insert(photo, page),
                    None => words.pages.remove(&photo),
                };
            }
            words.read = read;
        }
        inner.words.clone()
    }

    pub fn forget(&self, library: &Path) -> Result<(), memories_catalog::Error> {
        let _whole = self.whole.lock().unwrap_or_else(PoisonError::into_inner);
        *self.inner() = Inner::default();
        Pages::forget(&library.join(Pages::FILE))
    }
}

/// Reads an upright photo.
pub(crate) fn read(reader: &dyn Reader, image: &Image) -> Result<Vec<TextLine>, String> {
    let (width, height) = (image.width as usize, image.height as usize);
    let picture = Picture::new(width, height, &image.rgb).ok_or("no picture")?;
    let lines = reader.read(picture).map_err(|error| error.to_string())?;
    let size = [width as f32, height as f32];
    let part = |corner: [f32; 2]| {
        [0, 1].map(|c| ((corner[c] / size[c]).clamp(0.0, 1.0) * 65_535.0).round() as u16)
    };
    let lines = lines.into_iter().map(|line| TextLine {
        corners: line.corners.map(part),
        text: line.text,
    });
    Ok(lines.collect())
}

/// Where a place of the file is in the photo as it is shown, as parts of its sides. Outside of
/// 0 to 1 if it was cut off.
pub(crate) fn shown_at(edit: &Edit, whole: (u32, u32), at: [u16; 2]) -> [f32; 2] {
    let [a, b, c, d, e, f] = edit.to_photo((whole.0 as f32, whole.1 as f32));
    let [x, y] = at.map(|side| side as f32 / 65_535.0);
    let (x, y) = (x - c, y - f);
    let whole = a * e - b * d;
    if whole.abs() < 1e-9 {
        return [-1.0; 2];
    }
    [(e * x - b * y) / whole, (a * y - d * x) / whole]
}

/// News about the model.
pub type TextModelNews = FaceModelNews;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_found_as_they_are_written() {
        let line = |text: &str| TextLine {
            corners: Default::default(),
            text: text.into(),
        };
        let page = Page::new(vec![
            line("Grand Hôtel Ｒｉｖｅｒ"),
            line("本日のおすすめラーメン"),
            line("Totalamount 1,249.50"),
        ]);
        let found = |wanted: &str| has(page.plain(), &folded(wanted), false);
        for wanted in [
            "hotel",
            "GRAND",
            "riv",
            "ラーメン",
            "おすすめ",
            "amount",
            "1,249",
        ] {
            assert!(found(wanted), "{wanted}");
        }
        for wanted in ["otel", "and", "", " ", "ramen", "249"] {
            assert!(!found(wanted), "{wanted}");
        }
        // Over the end of a line.
        assert!(has(page.plain(), "hotel river", true));
        assert_eq!(page.text().lines().count(), 3);
    }

    #[test]
    fn places_follow_what_the_user_changed() {
        let close = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() + (a[1] - b[1]).abs() < 1e-3;
        let whole = (3000, 2000);
        let at = [16_384, 0];
        assert!(close(shown_at(&Edit::default(), whole, at), [0.25, 0.0]));
        // What was at the top is at the right after a turn.
        let turned = Edit::default().turned(true);
        assert!(close(shown_at(&turned, whole, at), [1.0, 0.25]));
        let cut = Edit {
            crop: [32_768, 0, u16::MAX, u16::MAX],
            ..Edit::default()
        };
        assert!(shown_at(&cut, whole, at)[0] < 0.0);
        assert!(close(shown_at(&cut, whole, [49_152, 0]), [0.5, 0.0]));
    }
}
