//! Reads what the user said about photos from a catalog of Lightroom Classic: stars,
//! color labels, flags, keywords and collections. Never writes to it or beside it.
//!
//! Adobe does not document the format. What is used here has been the same since
//! Lightroom 4 according to those who looked: see `docs/architecture.md`.

#![cfg_attr(test, allow(clippy::disallowed_methods))]

mod labels;
#[doc(hidden)]
pub mod sample;

use rusqlite::{Connection, OpenFlags};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Keywords inside keywords, and collections inside sets, deeper than this are cut off.
const DEEPEST: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// Lightroom has it open, or did not close it properly.
    InUse,
    Missing,
    /// With what SQLite says.
    Unreadable(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InUse => write!(f, "Lightroom is using this catalog"),
            Self::Missing => write!(f, "The Lightroom catalog is not there"),
            Self::Unreadable(why) => {
                write!(f, "This is not a catalog of Lightroom Classic: {why}")
            }
        }
    }
}

impl std::error::Error for Error {}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        Self::Unreadable(error.to_string())
    }
}

/// What can be said about a photo.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Mark {
    /// 1 to 5.
    Stars(u8),
    /// `Red`, `Yellow`, `Green`, `Blue` or `Purple`.
    Color(&'static str),
    Picked,
    Rejected,
    Keyword(String),
    Collection(String),
}

/// A file that Lightroom knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Photo {
    /// Index in [`Contents::roots`].
    pub root: usize,
    /// From there, with `/`.
    pub path: String,
    /// Sorted.
    pub marks: Vec<Mark>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Contents {
    /// Folders that contain all others.
    pub roots: Vec<Root>,
    pub photos: Vec<Photo>,
    /// Photos with a color label whose name is not known.
    pub unknown_labels: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Root {
    pub path: PathBuf,
    /// Where it is if it was moved together with the catalog.
    pub beside: Option<PathBuf>,
}

/// Whether a file is one, by its name.
pub fn is_catalog(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("lrcat"))
}

fn beside(path: &Path, end: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(end);
    name.into()
}

/// Changes when the catalog does. Fails while it cannot be read.
pub fn stamp(path: &Path) -> Result<String, Error> {
    let about = std::fs::metadata(path).map_err(|_| Error::Missing)?;
    if path.with_extension("lrcat.lock").exists() || beside(path, ".lock").exists() {
        return Err(Error::InUse);
    }
    // Lightroom removes them when it ends. If they are there and not empty, the catalog
    // alone is not complete, and only Lightroom can make it so.
    for end in ["-wal", "-journal"] {
        if std::fs::metadata(beside(path, end)).is_ok_and(|about| about.len() > 0) {
            return Err(Error::InUse);
        }
    }
    let modified = about.modified().ok();
    let modified = modified.and_then(|time| time.duration_since(UNIX_EPOCH).ok());
    let modified = modified.map_or(0, |time| time.as_nanos());
    Ok(format!("{}/{modified}", about.len()))
}

/// Opens it so that SQLite makes no files beside it.
fn open(path: &Path) -> Result<Connection, Error> {
    let text = path.to_str().ok_or(Error::Missing)?;
    let mut address = String::from("file:");
    // `C:/` needs a slash before it.
    if cfg!(windows) && !text.starts_with(['/', '\\']) {
        address.push('/');
    }
    for byte in text.bytes() {
        match byte {
            b'\\' if cfg!(windows) => address.push('/'),
            b'/' | b':' | b'.' | b'-' | b'_' => address.push(byte as char),
            _ if byte.is_ascii_alphanumeric() => address.push(byte as char),
            _ => address.push_str(&format!("%{byte:02X}")),
        }
    }
    address.push_str("?mode=ro&immutable=1");
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
        | OpenFlags::SQLITE_OPEN_URI
        | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    Ok(Connection::open_with_flags(address, flags)?)
}

/// Name and parent of keywords or collections.
type Tree = HashMap<i64, (String, Option<i64>)>;

fn tree(db: &Connection, sql: &str) -> Result<Tree, Error> {
    let mut select = db.prepare(sql)?;
    let rows = select.query_map([], |r| {
        let name: Option<String> = r.get(1)?;
        Ok((r.get(0)?, (name.unwrap_or_default(), r.get(2)?)))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Names from the innermost to the outermost. The one around all has none.
fn names(tree: &Tree, id: i64) -> Vec<String> {
    let mut next = Some(id);
    let mut out = Vec::new();
    // A damaged catalog may go in circles.
    for _ in 0..DEEPEST {
        let Some((name, parent)) = next.and_then(|id| tree.get(&id)) else {
            break;
        };
        if !name.trim().is_empty() {
            out.push(name.trim().to_owned());
        }
        next = *parent;
    }
    out
}

/// Collections with their names. Those that share one get the names around it as well.
fn collections(db: &Connection) -> Result<HashMap<i64, String>, Error> {
    let all = tree(db, "SELECT id_local, name, parent FROM AgLibraryCollection")?;
    // Smart ones have no list of photos, and the others are for Lightroom itself.
    let mut select = db.prepare(
        "SELECT id_local FROM AgLibraryCollection
         WHERE creationId = 'com.adobe.ag.library.collection'
           AND (systemOnly IS NULL OR systemOnly NOT IN (1, '1'))",
    )?;
    let ids: Vec<i64> = select
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let paths: Vec<(i64, Vec<String>)> = ids.into_iter().map(|id| (id, names(&all, id))).collect();
    let mut count: HashMap<String, usize> = HashMap::new();
    for (_, path) in &paths {
        *count
            .entry(
                path.first()
                    .map_or(String::new(), |name| name.to_lowercase()),
            )
            .or_default() += 1;
    }
    let named = paths.into_iter().filter_map(|(id, path)| {
        let name = path.first()?;
        let alone = count.get(&name.to_lowercase()) == Some(&1);
        let whole = || path.iter().rev().cloned().collect::<Vec<_>>().join(" – ");
        Some((id, if alone { name.clone() } else { whole() }))
    });
    Ok(named.collect())
}

/// Reads all of it. Takes seconds for large ones.
pub fn read(path: &Path) -> Result<Contents, Error> {
    stamp(path)?;
    let db = open(path)?;
    let mut out = Contents::default();

    let mut roots: HashMap<i64, usize> = HashMap::new();
    let mut select = db.prepare(
        "SELECT id_local, absolutePath, relativePathFromCatalog FROM AgLibraryRootFolder
         ORDER BY id_local",
    )?;
    let mut rows = select.query([])?;
    while let Some(r) = rows.next()? {
        let Some(absolute) = r.get::<_, Option<String>>(1)? else {
            continue;
        };
        let beside = r.get::<_, Option<String>>(2)?;
        let near = path.parent().zip(beside);
        roots.insert(r.get(0)?, out.roots.len());
        out.roots.push(Root {
            path: absolute.trim_end_matches('/').into(),
            beside: near.map(|(folder, way)| folder.join(way.trim_end_matches('/'))),
        });
    }

    // Virtual copies are other versions of the same file. What is said about them is
    // not about the photo.
    let mut select = db.prepare(
        "SELECT i.id_local, d.rootFolder, d.pathFromRoot, f.baseName, f.extension,
                i.rating, i.colorLabels, i.pick
         FROM Adobe_images i
         JOIN AgLibraryFile f ON f.id_local = i.rootFile
         JOIN AgLibraryFolder d ON d.id_local = f.folder
         WHERE i.masterImage IS NULL",
    )?;
    let mut rows = select.query([])?;
    let mut images: HashMap<i64, usize> = HashMap::new();
    while let Some(r) = rows.next()? {
        let Some(&root) = roots.get(&r.get(1)?) else {
            continue;
        };
        let text = |column| {
            r.get::<_, Option<String>>(column)
                .map(Option::unwrap_or_default)
        };
        let (folder, name, extension) = (text(2)?, text(3)?, text(4)?);
        let mut path = folder.trim_matches('/').to_owned();
        if !path.is_empty() {
            path.push('/');
        }
        path.push_str(&name);
        if !extension.is_empty() {
            path.push('.');
            path.push_str(&extension);
        }
        let mut marks = Vec::new();
        let number = |column| {
            r.get::<_, Option<f64>>(column)
                .map(Option::unwrap_or_default)
        };
        // -1 stood for rejected once.
        let stars = number(5)?.round();
        if (1.0..=5.0).contains(&stars) {
            marks.push(Mark::Stars(stars as u8));
        }
        let label = text(6)?;
        match labels::color(&label) {
            Some(color) => marks.push(Mark::Color(color)),
            None => out.unknown_labels += !label.trim().is_empty() as usize,
        }
        match number(7)? {
            flag if flag > 0.5 => marks.push(Mark::Picked),
            flag if flag < -0.5 => marks.push(Mark::Rejected),
            _ => {}
        }
        images.insert(r.get(0)?, out.photos.len());
        out.photos.push(Photo { root, path, marks });
    }

    // A photo of a dog is one of an animal as well, as when Lightroom exports it.
    let keywords = tree(&db, "SELECT id_local, name, parent FROM AgLibraryKeyword")?;
    let keywords: HashMap<i64, Vec<String>> = keywords
        .keys()
        .map(|id| (*id, names(&keywords, *id)))
        .collect();
    let mut select = db.prepare("SELECT image, tag FROM AgLibraryKeywordImage")?;
    let mut rows = select.query([])?;
    while let Some(r) = rows.next()? {
        let Some(&photo) = images.get(&r.get(0)?) else {
            continue;
        };
        let names = keywords.get(&r.get(1)?).into_iter().flatten();
        out.photos[photo]
            .marks
            .extend(names.cloned().map(Mark::Keyword));
    }

    let collections = collections(&db)?;
    let mut select = db.prepare("SELECT image, collection FROM AgLibraryCollectionImage")?;
    let mut rows = select.query([])?;
    while let Some(r) = rows.next()? {
        let photo = images.get(&r.get(0)?);
        if let Some((&photo, name)) = photo.zip(collections.get(&r.get(1)?)) {
            out.photos[photo].marks.push(Mark::Collection(name.clone()));
        }
    }
    for photo in &mut out.photos {
        photo.marks.sort_unstable();
        photo.marks.dedup();
    }
    Ok(out)
}

/// The marks of several files that are shown as one photo, such as RAW and JPEG. Of
/// stars, colors and flags there can be only one: the most stars, and picked.
pub fn together<'a>(all: impl IntoIterator<Item = &'a [Mark]>) -> Vec<Mark> {
    let all: HashSet<&Mark> = all.into_iter().flatten().collect();
    let mut single: BTreeMap<u8, &Mark> = BTreeMap::new();
    let mut out = Vec::new();
    for mark in all {
        let kind = match mark {
            Mark::Stars(_) => 0,
            Mark::Color(_) => 1,
            Mark::Picked | Mark::Rejected => 2,
            _ => {
                out.push(mark.clone());
                continue;
            }
        };
        let kept = single.entry(kind).or_insert(mark);
        let better = match (mark, &*kept) {
            (Mark::Stars(new), Mark::Stars(old)) => new > old,
            (new, old) => new < old,
        };
        if better {
            *kept = mark;
        }
    }
    out.extend(single.into_values().cloned());
    out.sort_unstable();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use sample::Sample;

    fn sample(dir: &Path) -> (PathBuf, Sample) {
        let path = dir.join("My #1 catalog 100%.lrcat");
        let sample = Sample::new(&path);
        sample.root(1, "C:/Pictures/", Some("../Pictures/"));
        (path, sample)
    }

    fn keyword(name: &str) -> Mark {
        Mark::Keyword(name.into())
    }

    #[test]
    fn reads_everything_that_is_said_about_photos() {
        let dir = tempfile::tempdir().unwrap();
        let (path, sample) = sample(dir.path());
        sample.photo(
            10,
            1,
            "2020/May/",
            "a",
            "NEF",
            "rating = 4.0, colorLabels = 'Rot', pick = 1.0",
        );
        sample.photo(
            11,
            1,
            "",
            "b",
            "JPG",
            "rating = NULL, colorLabels = 'My own', pick = -1.0",
        );
        sample.copy_of(10, 12, "rating = 1.0");
        sample.keyword(1, None, None);
        sample.keyword(2, Some("Animals"), Some(1));
        sample.keyword(3, Some("Dog"), Some(2));
        sample.has_keyword(10, 3);
        sample.has_keyword(12, 2);
        sample.collection(1, "Trips", None, "group");
        sample.collection(2, "Best", Some(1), "collection");
        sample.collection(3, "best", None, "collection");
        sample.collection(4, "Italy", Some(1), "collection");
        sample.collection(5, "Clever", None, "smart_collection");
        for collection in [2, 4, 5] {
            sample.has_photo(collection, 10);
        }
        sample.has_photo(3, 11);
        drop(sample);

        let contents = read(&path).unwrap();
        let root = Root {
            path: "C:/Pictures".into(),
            beside: Some(dir.path().join("../Pictures")),
        };
        assert_eq!(contents.roots, [root]);
        assert_eq!(contents.unknown_labels, 1);
        let expected = Photo {
            root: 0,
            path: "2020/May/a.NEF".into(),
            marks: vec![
                Mark::Stars(4),
                Mark::Color("Red"),
                Mark::Picked,
                keyword("Animals"),
                keyword("Dog"),
                Mark::Collection("Italy".into()),
                Mark::Collection("Trips – Best".into()),
            ],
        };
        assert_eq!(contents.photos[0], expected);
        assert_eq!(contents.photos[1].path, "b.JPG");
        let marks = [Mark::Rejected, Mark::Collection("best".into())];
        assert_eq!(contents.photos[1].marks, marks);
        assert_eq!(contents.photos.len(), 2, "a virtual copy is no file");
    }

    /// The catalogs of newer versions are in this mode, in which SQLite usually makes two
    /// more files, even to read.
    #[test]
    fn leaves_nothing_beside_the_catalog() {
        let dir = tempfile::tempdir().unwrap();
        let (path, sample) = sample(dir.path());
        sample.photo(10, 1, "", "a", "jpg", "rating = 2");
        sample.write_ahead();
        drop(sample);
        let before = (std::fs::read(&path).unwrap(), stamp(&path).unwrap());
        assert_eq!(read(&path).unwrap().photos.len(), 1);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        let after = (std::fs::read(&path).unwrap(), stamp(&path).unwrap());
        assert!(before == after);
    }

    #[test]
    fn waits_for_lightroom() {
        let dir = tempfile::tempdir().unwrap();
        let (path, sample) = sample(dir.path());
        drop(sample);
        for end in [".lock", "-wal", "-journal"] {
            let other = beside(&path, end);
            std::fs::write(&other, "x").unwrap();
            assert_eq!(read(&path), Err(Error::InUse), "{end}");
            std::fs::remove_file(other).unwrap();
        }
        // An empty one says nothing.
        std::fs::write(beside(&path, "-wal"), "").unwrap();
        assert!(read(&path).is_ok());
        assert_eq!(read(&dir.path().join("no.lrcat")), Err(Error::Missing));
    }

    #[test]
    fn survives_damaged_catalogs() {
        let dir = tempfile::tempdir().unwrap();
        let text = dir.path().join("text.lrcat");
        std::fs::write(&text, "not a database, but long enough to look like one").unwrap();
        assert!(matches!(read(&text), Err(Error::Unreadable(_))));

        let (path, sample) = sample(dir.path());
        sample.photo(10, 1, "", "a", "jpg", "rating = 900, pick = 7");
        // Each is inside the other.
        sample.keyword(1, Some("Egg"), Some(2));
        sample.keyword(2, Some("Hen"), Some(1));
        sample.has_keyword(10, 1);
        sample.has_keyword(99, 1);
        drop(sample);
        let marks = [Mark::Picked, keyword("Egg"), keyword("Hen")];
        assert_eq!(read(&path).unwrap().photos[0].marks, marks);

        // Cut off, and with holes. An error is fine, and so is half of it.
        let whole = std::fs::read(&path).unwrap();
        for at in (0..whole.len()).step_by(997) {
            let mut bytes = whole.clone();
            let end = bytes.len().min(at + 300);
            bytes[at..end].fill(0xA5);
            std::fs::write(&path, &bytes).unwrap();
            let _ = read(&path);
            std::fs::write(&path, &whole[..at]).unwrap();
            let _ = read(&path);
        }
    }

    #[test]
    fn files_of_one_shot_have_one_rating() {
        let raw = [
            Mark::Stars(2),
            Mark::Color("Red"),
            Mark::Rejected,
            keyword("A"),
        ];
        let jpeg = [
            Mark::Stars(3),
            Mark::Color("Blue"),
            Mark::Picked,
            keyword("A"),
        ];
        let expected = [
            Mark::Stars(3),
            Mark::Color("Blue"),
            Mark::Picked,
            keyword("A"),
        ];
        assert_eq!(together([&raw[..], &jpeg]), expected);
        assert_eq!(together([&jpeg[..], &raw]), expected);
    }
}
