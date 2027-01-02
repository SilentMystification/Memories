use crate::columns::{
    shot_name, Columns, Condition, Device, Folder, Kind, OnVolume, Row, Snapshot, NO_DATE,
    NO_DEVICE, NO_LOCATION,
};
use crate::directories::directory_of;
use crate::imports::Batch;
use crate::{
    clocks, created, edits, faces, facts, fields, graph, imports, marks, origins, pairs, serials,
    shots, sources, texts, trips, unions, Error,
};
use memories_core::{FolderId, PhotoId, Shot};
use memories_log::{error, info};
use memories_profile::scope;
use rusqlite::functions::FunctionFlags;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use std::collections::{BTreeMap, HashMap};

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub(crate) const FORMAT: i64 = STEPS.len() as i64 + 1;

type Step = fn(&Connection, i64) -> Result<(), Error>;

/// What changes a library of one format into one of the next, given the number of that. The
/// first one is for format 1. **A new format is a new line at the end, and nothing else has a
/// number to change.**
const STEPS: &[Step] = &[
    add_hashes,
    add_raw_files,
    add_pictures,
    add_conditions,
    add_fields,
    add_places,
    add_single_files,
    add_volumes,
    add_locations,
    add_flags,
    add_sources,
    graph::upgrade,
    clocks::upgrade,
    read_again,
    add_durations,
    shrink_slots,
    edits::upgrade,
    imports::upgrade,
    facts::upgrade,
    fields::add_colors,
    pairs::upgrade,
    shots::upgrade,
    texts::upgrade,
    unions::upgrade,
    unions::keep_holders,
    faces::upgrade,
    edits::colored_edges,
    imports::add_ends,
    origins::upgrade,
    serials::upgrade,
    created::upgrade,
    marks::upgrade,
    trips::upgrade,
    trips::add_masters,
    facts::add_places,
];

/// The format of [`SCHEMA`], from which new libraries go through the later steps.
const SCHEMA_FORMAT: i64 = 12;
const SCHEMA: &str = "
CREATE TABLE folder (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    path TEXT NOT NULL UNIQUE,
    enabled INTEGER NOT NULL DEFAULT 1,
    offline INTEGER NOT NULL DEFAULT 0,
    -- Names of single files, separated by `/`, which no name can contain. NULL if
    -- the whole folder belongs to the library.
    only TEXT,
    -- The disk it was last seen on, and the path from the root of that disk.
    volume TEXT,
    volume_path TEXT
) STRICT;
CREATE TABLE device (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE
) STRICT;
-- AUTOINCREMENT because photo IDs are never reused.
CREATE TABLE photo (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    folder INTEGER NOT NULL REFERENCES folder(id) ON DELETE CASCADE,
    path TEXT NOT NULL,
    -- RAW file of the same shot. It can be in another folder.
    raw_path TEXT,
    raw_folder INTEGER REFERENCES folder(id) ON DELETE SET NULL,
    raw_size INTEGER,
    raw_modified INTEGER,
    raw_hash BLOB,
    file_size INTEGER NOT NULL,
    modified INTEGER NOT NULL,
    taken INTEGER,
    device INTEGER REFERENCES device(id),
    -- Millionths of a degree. NULL without a location.
    latitude INTEGER,
    longitude INTEGER,
    -- Whether its location was looked for.
    located INTEGER NOT NULL DEFAULT 0,
    width INTEGER NOT NULL,
    height INTEGER NOT NULL,
    -- Identifies the version of the file that thumbnails were made from.
    source_key INTEGER NOT NULL,
    -- Of the whole file. Unknown until its thumbnails are made.
    hash BLOB,
    -- Describes the picture. Similar ones are candidates for copies.
    fingerprint BLOB,
    -- The first photo of its set of copies.
    picture INTEGER,
    -- 0 unknown, 1 good, 2 damaged, 3 unreadable.
    condition INTEGER NOT NULL DEFAULT 0,
    missing INTEGER NOT NULL DEFAULT 0,
    UNIQUE (folder, path)
) STRICT;
-- For recognizing moved files.
CREATE INDEX photo_size ON photo(file_size) WHERE hash IS NOT NULL;
CREATE INDEX photo_raw ON photo(raw_size) WHERE raw_hash IS NOT NULL;
CREATE TABLE slot (
    layout TEXT NOT NULL,
    photo INTEGER NOT NULL REFERENCES photo(id) ON DELETE CASCADE,
    -- Which of several groups, for a photo that is in more than one.
    place INTEGER NOT NULL,
    slot INTEGER NOT NULL,
    PRIMARY KEY (layout, photo, place)
) STRICT, WITHOUT ROWID;
CREATE INDEX slot_photo ON slot(photo);
CREATE TABLE setting (name TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
";

/// Where groups are in each layout. Only the engine knows the form of the data.
const PLACES: &str = "
CREATE TABLE place (layout TEXT PRIMARY KEY, data BLOB NOT NULL) STRICT;
";

/// Positions of photos, for each layout. There are millions, so a row is small, and there is
/// no second index: photos are found through the few layouts.
const SLOTS: &str = "
CREATE TABLE layout (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL UNIQUE,
    -- The day on which it was last shown, counted by the caller.
    used INTEGER NOT NULL
) STRICT;
CREATE TABLE slot (
    layout INTEGER NOT NULL,
    photo INTEGER NOT NULL,
    -- Which of several groups, for a photo that is in more than one.
    place INTEGER NOT NULL,
    slot INTEGER NOT NULL,
    PRIMARY KEY (layout, photo, place)
) STRICT, WITHOUT ROWID;
CREATE TRIGGER photo_slots AFTER DELETE ON photo BEGIN
    DELETE FROM slot WHERE layout IN (SELECT id FROM layout) AND photo = OLD.id;
END;
";

/// Layouts that were not shown for this many days are forgotten, but never the last few, so
/// that a clock that was wrong once does no harm.
const FORGET_AFTER: i64 = 180;
const NEVER_FORGOTTEN: i64 = 12;

/// Longest time commands are gathered into one transaction, so progress stays
/// visible during a large import.
const GATHER: Duration = Duration::from_millis(100);

/// A RAW file that belongs to a photo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawFile {
    /// Relative to its folder, with `/`.
    pub path: String,
    pub file_size: u64,
    pub modified: i64,
}

/// A photo found by a scan. Paths are relative to the folder, with `/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewPhoto {
    pub path: String,
    /// RAW file belonging to the same shot, in the same folder.
    pub raw: Option<RawFile>,
    pub file_size: u64,
    /// Any value that changes when the file is modified.
    pub modified: i64,
    pub taken: Option<i64>,
    pub device: Option<String>,
    /// The serial number of the camera, if its file says it.
    pub serial: Option<String>,
    /// Latitude and longitude in millionths of a degree.
    pub location: Option<[i32; 2]>,
    pub shot: Shot,
    pub lens: Option<String>,
    /// What other programs have written about it.
    pub caption: Option<String>,
    pub width: u32,
    pub height: u32,
    /// Milliseconds that a video lasts, or 0.
    pub duration: u32,
}

/// A photo of which nobody knows yet whether it has a location.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unlocated {
    pub photo: PhotoId,
    pub path: PathBuf,
    /// Of the file as it is known.
    pub source_key: u64,
}

/// What was found in a file that was known already.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Located {
    pub photo: PhotoId,
    /// Of the file that was looked at.
    pub source_key: u64,
    pub location: Option<[i32; 2]>,
    /// As displayed, if that is to be stored again.
    pub size: Option<(u32, u32)>,
    pub shot: Shot,
    pub lens: Option<String>,
    pub caption: Option<String>,
}

/// Hash of a whole photo file.
pub type ContentHash = [u8; 16];

/// What a look at a photo file has shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub photo: PhotoId,
    /// Of the file that was looked at.
    pub source_key: u64,
    /// What was known when the look began.
    pub before: Condition,
    pub condition: Condition,
}

/// A photo that a file with the same size might be.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Known {
    pub id: PhotoId,
    pub folder: FolderId,
    pub path: String,
    pub hash: ContentHash,
}

impl Known {
    /// From these four in the same order.
    fn of(row: &rusqlite::Row) -> rusqlite::Result<Self> {
        Ok(Self {
            id: PhotoId(row.get::<_, i64>(0)? as u64),
            folder: FolderId(row.get(1)?),
            path: row.get(2)?,
            hash: row.get(3)?,
        })
    }
}

/// A photo whose file was found in another place, or with another date.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Relink {
    pub known: Known,
    pub folder: FolderId,
    pub path: String,
    pub raw: Option<RawFile>,
    pub modified: i64,
}

/// What the catalog knows about a file, for change detection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileRecord {
    pub id: PhotoId,
    pub path: String,
    pub raw: Option<RawFile>,
    pub file_size: u64,
    pub modified: i64,
    pub missing: bool,
}

/// The result of a command, available once it is durable and published.
/// May be dropped if nobody needs it.
pub struct Reply<T>(Receiver<Result<T, Error>>);

impl<T> Reply<T> {
    /// Waits. Not for the UI thread.
    pub fn wait(self) -> Result<T, Error> {
        self.0.recv().unwrap_or(Err(Error::Closed))
    }
}

struct Command {
    run: Box<dyn FnOnce(&mut Writer) -> Finish + Send>,
    /// The user has said it, and nothing could find it again. It is on the disk, and not only
    /// on its way there, before anybody hears that it was saved.
    lasting: bool,
}
/// Sends the reply, given the result of the shared transaction.
type Finish = Box<dyn FnOnce(&Result<(), Error>)>;

pub struct Catalog {
    commands: Option<Sender<Command>>,
    writer: Option<JoinHandle<()>>,
    snapshot: Arc<RwLock<Snapshot>>,
    /// For queries that need no ordering with writes.
    reader: Mutex<Connection>,
    /// The paths as last read, and the photos that they are of.
    paths: Mutex<Option<(Arc<Columns>, Paths)>>,
}

/// Each photo with its path inside its folder.
pub type Paths = Arc<Vec<(PhotoId, String)>>;

pub(crate) struct Writer {
    pub db: Connection,
    pub state: Snapshot,
    /// Imports that go on, by the numbers of the caller.
    pub batches: HashMap<u64, u32>,
    pub(crate) changed: bool,
}

/// Fills a file that is still empty with the tables of a library. They are made in memory and
/// written at once: all the steps that led to this format would be as many writes to the disk.
fn create(db: &mut Connection) -> Result<(), Error> {
    static EMPTY: Mutex<Option<Connection>> = Mutex::new(None);
    let known: i64 = db.query_row("SELECT COUNT(*) FROM sqlite_schema", [], |r| r.get(0))?;
    if known > 0 {
        // Copying replaces everything, and this belongs to something else.
        return Err(Error::Database("the file is not a library".into()));
    }
    let mut empty = EMPTY.lock().unwrap_or_else(PoisonError::into_inner);
    if empty.is_none() {
        let new = Connection::open_in_memory()?;
        make_tables(&new)?;
        *empty = Some(new);
    }
    if let Some(empty) = &*empty {
        let copy = rusqlite::backup::Backup::new(empty, db)?;
        copy.run_to_completion(i32::MAX, Duration::ZERO, None)?;
    }
    let sql = "INSERT INTO setting (name, value) VALUES (?1, strftime('%s', 'now'))";
    db.execute(sql, [crate::backup::BEGUN])?;
    Ok(())
}

/// Goes on from this format to the latest one.
fn upgrade(db: &Connection, from: i64) -> Result<(), Error> {
    for (format, step) in (1..).zip(STEPS).skip(from as usize - 1) {
        step(db, format + 1)?;
    }
    Ok(())
}

/// Makes the changes of one step completely or not at all, with the number of the format that
/// they lead `to`.
pub(crate) fn change(db: &Connection, to: i64, sql: &str) -> Result<(), Error> {
    db.execute_batch(&format!(
        "BEGIN; {sql}; PRAGMA user_version = {to}; COMMIT;"
    ))?;
    Ok(())
}

fn make_tables(db: &Connection) -> Result<(), Error> {
    make_base(db)?;
    upgrade(db, SCHEMA_FORMAT)
}

fn make_base(db: &Connection) -> Result<(), Error> {
    db.pragma_update(None, "foreign_keys", true)?;
    db.execute_batch(&format!(
        "BEGIN; {SCHEMA} {} {} {} {} {PLACES} PRAGMA user_version = {SCHEMA_FORMAT}; COMMIT;",
        fields::SCHEMA,
        fields::KEYWORDS,
        fields::FLAGS,
        sources::SCHEMA
    ))?;
    Ok(())
}

impl Catalog {
    /// The format that this version writes.
    pub const FORMAT: i64 = FORMAT;

    /// Takes away the tables, triggers and columns that formats after this one have added, for
    /// tests of upgrades. They need not know what is new.
    #[doc(hidden)]
    pub fn back_to(db: &Connection, format: i64) -> Result<(), Error> {
        let old = Connection::open_in_memory()?;
        make_base(&old)?;
        for (next, step) in (2..=format).zip(STEPS).skip(SCHEMA_FORMAT as usize - 1) {
            step(&old, next)?;
        }
        let list = |db: &Connection, sql: &str| -> Result<Vec<String>, Error> {
            let mut select = db.prepare(sql)?;
            let names = select.query_map([], |r| r.get(0))?;
            Ok(names.collect::<Result<_, _>>()?)
        };
        for kind in ["trigger", "table"] {
            let sql = format!("SELECT name FROM sqlite_schema WHERE type = '{kind}'");
            let known = list(&old, &sql)?;
            for name in list(db, &sql)? {
                if !known.contains(&name) {
                    db.execute_batch(&format!("DROP {kind} \"{name}\""))?;
                } else if kind == "table" {
                    let sql = format!("SELECT name FROM pragma_table_info('{name}')");
                    let known = list(&old, &sql)?;
                    for column in list(db, &sql)?.iter().filter(|c| !known.contains(c)) {
                        db.execute_batch(&format!("ALTER TABLE \"{name}\" DROP COLUMN {column}"))?;
                    }
                }
            }
        }
        db.pragma_update(None, "user_version", format)?;
        Ok(())
    }

    /// Without any file, and with all that another one has now. For tests.
    #[doc(hidden)]
    pub fn in_memory(like: Option<&Self>) -> Result<Self, Error> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        // SQLite keeps it as long as somebody has it open.
        let at = format!("file:/{}?vfs=memdb", NEXT.fetch_add(1, Relaxed));
        let mut db = Connection::open(&at)?;
        if let Some(like) = like {
            let like = like.reader.lock().unwrap_or_else(PoisonError::into_inner);
            let copy = rusqlite::backup::Backup::new(&like, &mut db)?;
            copy.run_to_completion(i32::MAX, Duration::ZERO, None)?;
        }
        Self::open(Path::new(&at))
    }

    pub fn open(path: &Path) -> Result<Self, Error> {
        let mut db = Connection::open(path)?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        // Without it, macOS only hands the data to the disk, which may still lose it. Used at
        // each sync; see `Writer::run` for when that is.
        db.pragma_update(None, "fullfsync", true)?;
        db.pragma_update(None, "foreign_keys", true)?;
        let format: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        match format {
            0 => {
                create(&mut db)?;
            }
            1..FORMAT => {
                info!("the library is upgraded from format {format} to {FORMAT}");
                upgrade(&db, format)?;
            }
            FORMAT => {}
            newer => return Err(Error::NewerFormat(newer)),
        }
        let read_only = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI;
        let reader = Connection::open_with_flags(path, read_only)?;
        reader.busy_timeout(Duration::from_secs(5))?;

        let state = load(&db)?;
        let snapshot = Arc::new(RwLock::new(state.clone()));
        let (commands, inbox) = channel();
        let writer = Writer {
            db,
            state,
            batches: HashMap::new(),
            changed: false,
        };
        let published = snapshot.clone();
        let thread = std::thread::Builder::new()
            .name("catalog".into())
            .spawn(move || {
                memories_faults::fall::needed();
                writer.run(&inbox, &published)
            })
            .map_err(|error| Error::Database(error.to_string()))?;
        Ok(Self {
            commands: Some(commands),
            writer: Some(thread),
            snapshot,
            reader: Mutex::new(reader),
            paths: Mutex::default(),
        })
    }

    /// As [`Catalog::paths`], but read only when photos have changed since the last time.
    /// For what asks at each letter that is typed.
    pub fn shared_paths(&self) -> Result<Paths, Error> {
        let photos = self.snapshot().photos;
        let mut kept = self.paths.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((of, paths)) = &*kept {
            if Arc::ptr_eq(of, &photos) {
                return Ok(paths.clone());
            }
        }
        let paths = Arc::new(self.paths()?);
        *kept = Some((photos, paths.clone()));
        Ok(paths)
    }

    /// The latest published state.
    pub fn snapshot(&self) -> Snapshot {
        self.snapshot
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// For what the user said.
    pub(crate) fn command<T: Send + 'static>(
        &self,
        run: impl FnOnce(&mut Writer) -> Result<T, Error> + Send + 'static,
    ) -> Reply<T> {
        self.send(true, run)
    }

    /// For what was found out about files, and is found again if a power failure takes it. So
    /// it is saved without waiting for the disk, which an import would do all the time.
    pub(crate) fn found<T: Send + 'static>(
        &self,
        run: impl FnOnce(&mut Writer) -> Result<T, Error> + Send + 'static,
    ) -> Reply<T> {
        self.send(false, run)
    }

    fn send<T: Send + 'static>(
        &self,
        lasting: bool,
        run: impl FnOnce(&mut Writer) -> Result<T, Error> + Send + 'static,
    ) -> Reply<T> {
        let (reply, receiver) = channel();
        let run = Box::new(move |writer: &mut Writer| -> Finish {
            let result = writer.isolated(run);
            Box::new(move |commit| {
                let _ = reply.send(commit.clone().and(result));
            })
        });
        if let Some(commands) = &self.commands {
            // If the writer is gone the reply channel closes, which `wait` reports.
            let _ = commands.send(Command { run, lasting });
        }
        Reply(receiver)
    }

    /// Adds a folder, or returns the existing one with that path. All of it
    /// belongs to the library then.
    pub fn add_folder(&self, path: PathBuf) -> Reply<FolderId> {
        self.command(move |w| w.add_folder(path, None))
    }

    /// Adds only these files of a folder, by their names. Changes nothing if the
    /// whole folder is there already.
    pub fn add_files(&self, folder: PathBuf, names: Vec<String>) -> Reply<FolderId> {
        self.command(move |w| w.add_folder(folder, Some(names)))
    }

    pub fn set_folder_enabled(&self, folder: FolderId, enabled: bool) -> Reply<()> {
        self.command(move |w| w.set_folder("enabled", folder, enabled))
    }

    pub fn set_folder_offline(&self, folder: FolderId, offline: bool) -> Reply<()> {
        self.found(move |w| w.set_folder("offline", folder, offline))
    }

    /// Tells where a folder is now. Its photos keep their relative paths.
    pub fn move_folder(&self, folder: FolderId, path: PathBuf) -> Reply<()> {
        self.command(move |w| {
            let text = unicode(&path)?;
            let sql = "UPDATE folder SET path = ?1, offline = 0, volume = NULL, volume_path = NULL
                       WHERE id = ?2";
            if w.db.execute(sql, params![text, folder.0])? == 0 {
                return Err(Error::NotFound);
            }
            for f in Arc::make_mut(&mut w.state.folders) {
                if f.id == folder {
                    (f.path, f.offline, f.volume) = (path.clone(), false, None);
                }
            }
            Ok(())
        })
    }

    /// Remembers which disk a folder is on.
    pub fn set_folder_volume(&self, folder: FolderId, volume: Option<OnVolume>) -> Reply<()> {
        self.found(move |w| {
            let path = volume.as_ref().map(|v| unicode(&v.path)).transpose()?;
            let id = volume.as_ref().map(|v| &v.id);
            let sql = "UPDATE folder SET volume = ?1, volume_path = ?2 WHERE id = ?3";
            w.db.execute(sql, params![id, path, folder.0])?;
            for f in Arc::make_mut(&mut w.state.folders) {
                if f.id == folder {
                    f.volume = volume.clone();
                }
            }
            Ok(())
        })
    }

    /// The disk of a folder has another drive letter or mount point. If another
    /// folder was last seen at the new place, on another disk, both change
    /// places: two disks may have swapped their letters. Returns whether it was
    /// done. `false` means that the place belongs to another folder.
    pub fn follow_volume(&self, folder: FolderId, path: PathBuf) -> Reply<bool> {
        self.found(move |w| {
            let folders = &w.state.folders;
            let own = folders.iter().position(|f| f.id == folder);
            let own = own.ok_or(Error::NotFound)?;
            let other = folders.iter().position(|f| f.path == path);
            let old = folders[own].path.clone();
            if let Some(other) = other {
                let volumes = [own, other].map(|i| folders[i].volume.as_ref().map(|v| &v.id));
                if other == own || volumes[1].is_none() || volumes[0] == volumes[1] {
                    return Ok(false);
                }
            }
            let sql = "UPDATE folder SET path = ?1 WHERE id = ?2";
            let mut update = w.db.prepare_cached(sql)?;
            let (new_text, old_text) = (unicode(&path)?, unicode(&old)?);
            if let Some(other) = other {
                // No two may have the same path, not even for a moment. No real
                // path has a zero in it.
                let other = folders[other].id;
                update.execute(params![format!("{old_text}\0"), other.0])?;
                update.execute(params![new_text, folder.0])?;
                update.execute(params![old_text, other.0])?;
            } else {
                update.execute(params![new_text, folder.0])?;
            }
            let folders = Arc::make_mut(&mut w.state.folders);
            if let Some(other) = other {
                folders[other].path = old;
            }
            folders[own].path = path;
            Ok(true)
        })
    }

    /// Makes a folder part of the one around it. Its photos stay the same ones, and
    /// `below` is the way to them from there: empty, or with `/` also at its end.
    pub fn absorb_folder(&self, inner: FolderId, outer: FolderId, below: String) -> Reply<()> {
        self.command(move |w| {
            let values = params![outer.0, below, inner.0];
            // A file that the outer folder has already stays that one.
            let sql = "UPDATE OR IGNORE photo SET folder = ?1, path = ?2 || path
                       WHERE folder = ?3 RETURNING id";
            let moved: Vec<PhotoId> =
                w.db.prepare_cached(sql)?
                    .query_map(values, |r| Ok(PhotoId(r.get::<_, i64>(0)? as u64)))?
                    .collect::<Result<_, _>>()?;
            w.db.execute(
                "UPDATE photo SET raw_folder = ?1, raw_path = ?2 || raw_path
                 WHERE raw_folder = ?3",
                values,
            )?;
            w.db.execute("DELETE FROM folder WHERE id = ?1", [inner.0])?;
            Arc::make_mut(&mut w.state.folders).retain(|f| f.id != inner);
            let columns = Arc::make_mut(&mut w.state.photos);
            for photo in moved {
                if let Some(i) = columns.position(photo) {
                    columns.folder.set(i, outer);
                    let known = columns.directories.get(columns.directory[i]);
                    let directory = known.map_or("", |(_, directory)| directory);
                    let directory = format!("{below}{directory}");
                    columns.place(i, outer, directory.trim_end_matches('/'));
                }
            }
            columns.remove_folder(inner);
            Ok(())
        })
    }

    /// Forgets a folder and its photos. Does not touch the files.
    pub fn remove_folder(&self, folder: FolderId) -> Reply<()> {
        self.command(move |w| {
            w.db.execute("DELETE FROM folder WHERE id = ?1", [folder.0])?;
            Arc::make_mut(&mut w.state.folders).retain(|f| f.id != folder);
            Arc::make_mut(&mut w.state.photos).remove_folder(folder);
            Ok(())
        })
    }

    /// Adds photos, or updates those already known by path, keeping their IDs.
    pub fn put_photos(&self, folder: FolderId, photos: Vec<NewPhoto>) -> Reply<Vec<PhotoId>> {
        self.found(move |w| w.put_photos(folder, &photos, None))
    }

    /// The same, and new ones belong to an import.
    pub fn import_photos(
        &self,
        folder: FolderId,
        photos: Vec<NewPhoto>,
        batch: Batch,
    ) -> Reply<Vec<PhotoId>> {
        self.found(move |w| w.put_photos(folder, &photos, Some(batch)))
    }

    /// Marks files of a folder as missing or present. Photos that have moved
    /// since `files` was read are left alone.
    pub fn set_missing(
        &self,
        folder: FolderId,
        files: Vec<FileRecord>,
        missing: bool,
    ) -> Reply<()> {
        self.found(move |w| {
            let mut update = w.db.prepare_cached(
                "UPDATE photo SET missing = ?1 WHERE id = ?2 AND folder = ?3 AND path = ?4",
            )?;
            let mut changed = Vec::new();
            for file in &files {
                let values = params![missing, file.id.0 as i64, folder.0, file.path];
                if update.execute(values)? > 0 {
                    changed.push(file.id);
                }
            }
            let columns = Arc::make_mut(&mut w.state.photos);
            for photo in changed {
                if let Some(i) = columns.position(photo) {
                    columns.missing.set(i, missing);
                }
            }
            Ok(())
        })
    }

    /// Points photos to where their files are now. They keep their ID, position
    /// and thumbnails. Returns for each whether it was done; false means that
    /// the photo or the new place was taken in the meantime.
    pub fn relink(&self, links: Vec<Relink>) -> Reply<Vec<bool>> {
        self.found(move |w| {
            let mut update = w.db.prepare_cached(
                "UPDATE OR IGNORE photo
                 SET folder = ?1, path = ?2, modified = ?3, missing = 0
                 WHERE id = ?4 AND folder = ?5 AND path = ?6 AND hash = ?7",
            )?;
            let mut done = Vec::with_capacity(links.len());
            for link in &links {
                let known = &link.known;
                let changed = update.execute(params![
                    link.folder.0,
                    link.path,
                    link.modified,
                    known.id.0 as i64,
                    known.folder.0,
                    known.path,
                    known.hash
                ])?;
                if changed > 0 {
                    set_raw(&w.db, known.id, link.folder, link.raw.as_ref())?;
                }
                done.push(changed > 0);
            }
            let folders = w.state.folders.clone();
            let mut origins = w.state.photos.origins.clone();
            for (link, _) in links.iter().zip(&done).filter(|(_, done)| **done) {
                let id = link.known.id;
                origins::arrived(&w.db, &mut origins, &folders, id, link.folder, &link.path)?;
            }
            if !Arc::ptr_eq(&origins, &w.state.photos.origins) {
                Arc::make_mut(&mut w.state.photos).origins = origins;
            }
            let columns = Arc::make_mut(&mut w.state.photos);
            for (link, _) in links.iter().zip(&done).filter(|(_, done)| **done) {
                if let Some(i) = columns.position(link.known.id) {
                    columns.folder.set(i, link.folder);
                    columns.missing.set(i, false);
                    if let Some(raw) = &link.raw {
                        columns.raw_size.set(i, raw.file_size);
                    }
                    let raw = match &link.raw {
                        Some(raw) => Kind::of(&raw.path),
                        None => columns.kinds[i][1],
                    };
                    columns.kinds.set(i, [Kind::of(&link.path), raw]);
                    columns.name.set(i, shot_name(&link.path));
                    columns.place(i, link.folder, directory_of(&link.path));
                }
            }
            Ok(done)
        })
    }

    /// Finds RAW files again after they moved: each belongs to the photo given
    /// with it. Returns for each whether that photo still was looking for it.
    pub fn attach_raw(
        &self,
        files: Vec<(PhotoId, ContentHash, FolderId, RawFile)>,
    ) -> Reply<Vec<bool>> {
        self.found(move |w| {
            let mut update = w.db.prepare_cached(
                "UPDATE photo SET raw_folder = ?2, raw_path = ?3, raw_modified = ?4
                 WHERE id = ?1 AND raw_hash = ?5",
            )?;
            let rows = files.iter().map(|(photo, hash, folder, raw)| {
                update.execute(params![
                    photo.0 as i64,
                    folder.0,
                    raw.path,
                    raw.modified,
                    hash
                ])
            });
            Ok(rows
                .map(|n| Ok(n? > 0))
                .collect::<Result<_, rusqlite::Error>>()?)
        })
    }

    /// Stores the hash of a photo's RAW file, unless that file is another now.
    pub fn set_raw_hash(&self, photo: PhotoId, raw: RawFile, hash: ContentHash) -> Reply<()> {
        self.found(move |w| {
            w.db.execute(
                "UPDATE photo SET raw_hash = ?1
                 WHERE id = ?2 AND raw_path = ?3 AND raw_size = ?4 AND raw_modified = ?5",
                params![
                    hash,
                    photo.0 as i64,
                    raw.path,
                    raw.file_size as i64,
                    raw.modified
                ],
            )?;
            Ok(())
        })
    }

    /// Stores descriptions of pictures, for finding copies.
    pub fn set_fingerprints(&self, prints: Vec<(PhotoId, u128)>) -> Reply<()> {
        self.found(move |w| {
            let sql = "UPDATE photo SET fingerprint = ?1 WHERE id = ?2";
            let mut update = w.db.prepare_cached(sql)?;
            for (photo, print) in &prints {
                update.execute(params![print.to_le_bytes(), photo.0 as i64])?;
            }
            let columns = Arc::make_mut(&mut w.state.photos);
            for (photo, print) in prints {
                if let Some(i) = columns.position(photo) {
                    columns.fingerprint.set(i, print);
                }
            }
            Ok(())
        })
    }

    /// Remembers which photos are copies of the same picture, instead of all
    /// sets known before. Returns whether anything is different now.
    pub fn set_pictures(&self, sets: Vec<Vec<PhotoId>>) -> Reply<bool> {
        self.found(move |w| {
            let mut pictures = HashMap::new();
            for set in &sets {
                let first = set.first().map_or(0, |photo| photo.0);
                pictures.extend(set.iter().map(|photo| (*photo, first)));
            }
            let columns = &w.state.photos;
            let changed: Vec<(usize, u64)> = (0..columns.len())
                .map(|i| (i, pictures.get(&columns.id[i]).copied().unwrap_or(0)))
                .filter(|&(i, picture)| columns.picture[i] != picture)
                .collect();
            if changed.is_empty() {
                return Ok(false);
            }
            let sql = "UPDATE photo SET picture = ?1 WHERE id = ?2";
            let mut update = w.db.prepare_cached(sql)?;
            for &(i, picture) in &changed {
                let value = (picture != 0).then_some(picture as i64);
                update.execute(params![value, columns.id[i].0 as i64])?;
            }
            let columns = Arc::make_mut(&mut w.state.photos);
            for (i, picture) in changed {
                columns.picture.set(i, picture);
            }
            Ok(true)
        })
    }

    /// Remembers which files are damaged. Does nothing for files that changed in
    /// the meantime, or about which something else was found out.
    pub fn set_conditions(&self, found: Vec<Found>) -> Reply<()> {
        self.found(move |w| {
            let sql = "UPDATE photo SET condition = ?1
                       WHERE id = ?2 AND source_key = ?3 AND condition = ?4";
            let mut update = w.db.prepare_cached(sql)?;
            let mut done = Vec::with_capacity(found.len());
            for found in found {
                let (id, key) = (found.photo.0 as i64, found.source_key as i64);
                let values = params![found.condition as i64, id, key, found.before as i64];
                if update.execute(values)? > 0 {
                    done.push(found);
                }
            }
            let columns = Arc::make_mut(&mut w.state.photos);
            for found in done {
                if let Some(i) = columns.position(found.photo) {
                    columns.condition.set(i, found.condition);
                }
            }
            Ok(())
        })
    }

    /// Stores hashes of photo files, unless the file has changed since then. A
    /// new version of a file is no longer taken for a copy of what the old one
    /// was.
    pub fn set_hashes(&self, hashes: Vec<(PhotoId, u64, ContentHash)>) -> Reply<()> {
        self.found(move |w| {
            let mut update = w
                .db
                .prepare_cached("UPDATE photo SET hash = ?1 WHERE id = ?2 AND source_key = ?3")?;
            let mut forget =
                w.db.prepare_cached("UPDATE photo SET picture = NULL WHERE id = ?1")?;
            let mut done = Vec::with_capacity(hashes.len());
            for (photo, source_key, hash) in hashes {
                if update.execute(params![hash, photo.0 as i64, source_key as i64])? > 0 {
                    let old = &w.state.photos;
                    let row = old.position(photo);
                    if row.is_some_and(|i| old.content[i] == 0 && old.picture[i] != 0) {
                        forget.execute([photo.0 as i64])?;
                    }
                    done.push((photo, hash));
                }
            }
            let columns = Arc::make_mut(&mut w.state.photos);
            for (photo, hash) in done {
                if let Some(i) = columns.position(photo) {
                    if columns.content[i] == 0 {
                        columns.picture.set(i, 0);
                    }
                    columns.content.set(i, u128::from_le_bytes(hash));
                }
            }
            Ok(())
        })
    }

    /// Saves where photos sit within their cluster. `layout` names the ordered
    /// criteria the positions belong to.
    pub fn save_slots(&self, layout: String, slots: Vec<(PhotoId, u64, u32)>) -> Reply<()> {
        self.found(move |w| {
            note_layout(&w.db, &layout)?;
            let sql = "SELECT id FROM layout WHERE name = ?1";
            let layout: i64 = w.db.query_row(sql, [layout], |r| r.get(0))?;
            // Photos removed in the meantime are skipped.
            let mut insert = w.db.prepare_cached(
                "INSERT OR REPLACE INTO slot (layout, photo, place, slot)
                 SELECT ?1, id, ?3, ?4 FROM photo WHERE id = ?2",
            )?;
            for (photo, place, slot) in slots {
                insert.execute(params![layout, photo.0 as i64, place as i64, slot])?;
            }
            Ok(())
        })
    }

    /// Gives the position of the first photo of each pair to the second, because that one
    /// is shown from now on.
    pub fn hand_over(&self, pairs: Vec<(PhotoId, PhotoId)>) -> Reply<()> {
        self.command(move |w| {
            let sql = "UPDATE OR REPLACE slot SET photo = ?2
                       WHERE layout IN (SELECT id FROM layout) AND photo = ?1
                       AND EXISTS (SELECT 1 FROM photo WHERE id = ?2)";
            let mut update = w.db.prepare_cached(sql)?;
            for (from, to) in pairs {
                update.execute(params![from.0 as i64, to.0 as i64])?;
            }
            Ok(())
        })
    }

    /// Saves where the groups of a layout are, in a form of the caller's choice.
    pub fn save_places(&self, layout: String, data: Vec<u8>) -> Reply<()> {
        self.found(move |w| {
            note_layout(&w.db, &layout)?;
            let sql = "INSERT OR REPLACE INTO place (layout, data) VALUES (?1, ?2)";
            w.db.prepare_cached(sql)?.execute(params![layout, data])?;
            Ok(())
        })
    }

    /// Notes that these layouts are shown on a day, and forgets what was saved for others
    /// that were not shown for half a year.
    pub fn use_layouts(&self, layouts: Vec<String>, day: i64) -> Reply<()> {
        self.found(move |w| {
            for layout in &layouts {
                note_layout(&w.db, layout)?;
                let sql = "UPDATE layout SET used = ?2 WHERE name = ?1";
                w.db.prepare_cached(sql)?.execute(params![layout, day])?;
            }
            let old = "SELECT id, name FROM layout WHERE used < ?1 AND id NOT IN
                       (SELECT id FROM layout ORDER BY used DESC, id DESC LIMIT ?2)";
            let old: Vec<(i64, String)> =
                w.db.prepare_cached(old)?
                    .query_map([day - FORGET_AFTER, NEVER_FORGOTTEN], |r| {
                        Ok((r.get(0)?, r.get(1)?))
                    })?
                    .collect::<Result<_, _>>()?;
            for (id, name) in old {
                w.db.execute("DELETE FROM slot WHERE layout = ?1", [id])?;
                w.db.execute("DELETE FROM place WHERE layout = ?1", [name])?;
                w.db.execute("DELETE FROM layout WHERE id = ?1", [id])?;
            }
            Ok(())
        })
    }

    /// Empty if nothing was saved. Reads the disk.
    pub fn places(&self, layout: &str) -> Result<Vec<u8>, Error> {
        self.query(|db| {
            let sql = "SELECT data FROM place WHERE layout = ?1";
            let found = db.query_row(sql, [layout], |r| r.get(0)).optional()?;
            Ok(found.unwrap_or_default())
        })
    }

    /// For tests: SQLite gets no more space for this file, as on a full disk.
    #[doc(hidden)]
    pub fn pretend_full(&self, full: bool) {
        let done = self.command(move |w| {
            let pages: i64 = w.db.query_row("PRAGMA page_count", [], |r| r.get(0))?;
            let most = if full { pages } else { i64::from(u32::MAX - 1) };
            let sql = format!("PRAGMA max_page_count = {most}");
            Ok(w.db.query_row(&sql, [], |_| Ok(()))?)
        });
        let _ = done.wait();
    }

    pub fn save_setting(&self, name: String, value: String) -> Reply<()> {
        self.command(move |w| {
            w.db.execute(
                "INSERT OR REPLACE INTO setting (name, value) VALUES (?1, ?2)",
                params![name, value],
            )?;
            Ok(())
        })
    }

    pub(crate) fn query<T>(
        &self,
        run: impl FnOnce(&Connection) -> Result<T, Error>,
    ) -> Result<T, Error> {
        run(&self.reader.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Saved slots, not sorted. Reads the disk.
    pub fn slots(&self, layout: &str) -> Result<Vec<(PhotoId, u64, u32)>, Error> {
        self.query(|db| {
            let mut select = db.prepare_cached(
                "SELECT photo, place, slot FROM slot
                 WHERE layout = (SELECT id FROM layout WHERE name = ?1)",
            )?;
            let rows = select.query_map([layout], |r| {
                let place = r.get::<_, i64>(1)? as u64;
                Ok((PhotoId(r.get::<_, i64>(0)? as u64), place, r.get(2)?))
            })?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    pub fn setting(&self, name: &str) -> Result<Option<String>, Error> {
        self.query(|db| {
            let value = db
                .query_row("SELECT value FROM setting WHERE name = ?1", [name], |r| {
                    r.get(0)
                })
                .optional()?;
            Ok(value)
        })
    }

    /// The photo with this file, its size and when it was changed, if its contents are not
    /// known yet.
    pub fn unhashed_at(
        &self,
        folder: FolderId,
        path: &str,
    ) -> Result<Option<(PhotoId, u64, i64)>, Error> {
        self.query(|db| {
            let mut select = db.prepare_cached(
                "SELECT id, file_size, modified FROM photo
                 WHERE folder = ?1 AND path = ?2 AND hash IS NULL",
            )?;
            let row = select.query_row(params![folder.0, path], |r| {
                let id = PhotoId(r.get::<_, i64>(0)? as u64);
                Ok((id, r.get::<_, i64>(1)? as u64, r.get(2)?))
            });
            Ok(row.optional()?)
        })
    }

    /// Photos of any folder whose file has this size and a known hash.
    pub fn same_size(&self, file_size: u64) -> Result<Vec<Known>, Error> {
        self.query(|db| {
            let mut select = db.prepare_cached(
                "SELECT id, folder, path, hash FROM photo
                 WHERE file_size = ?1 AND hash IS NOT NULL",
            )?;
            let rows = select.query_map([file_size as i64], Known::of)?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    /// Paths of all photos inside their folders. Reads the disk.
    pub fn paths(&self) -> Result<Vec<(PhotoId, String)>, Error> {
        self.query(|db| {
            let mut select = db.prepare_cached("SELECT id, path FROM photo")?;
            let rows =
                select.query_map([], |r| Ok((PhotoId(r.get::<_, i64>(0)? as u64), r.get(1)?)))?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    /// Every known file of a folder. Reads the disk.
    pub fn files(&self, folder: FolderId) -> Result<Vec<FileRecord>, Error> {
        self.query(|db| {
            let mut select = db.prepare_cached(
                "SELECT id, path, file_size, modified, missing,
                        CASE WHEN raw_folder = folder THEN raw_path END, raw_size, raw_modified
                 FROM photo WHERE folder = ?1",
            )?;
            let rows = select.query_map([folder.0], |r| {
                Ok(FileRecord {
                    id: PhotoId(r.get::<_, i64>(0)? as u64),
                    path: r.get(1)?,
                    file_size: r.get::<_, i64>(2)? as u64,
                    modified: r.get(3)?,
                    missing: r.get(4)?,
                    raw: raw_file(r, 5)?,
                })
            })?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    /// RAW files in a folder that belong to photos which are not missing.
    pub fn raw_files(&self, folder: FolderId) -> Result<Vec<(PhotoId, RawFile)>, Error> {
        self.query(|db| {
            let mut select = db.prepare_cached(
                "SELECT id, raw_path, raw_size, raw_modified FROM photo
                 WHERE raw_folder = ?1 AND raw_path IS NOT NULL AND NOT missing",
            )?;
            let mut rows = select.query([folder.0])?;
            let mut out = Vec::new();
            while let Some(r) = rows.next()? {
                let photo = PhotoId(r.get::<_, i64>(0)? as u64);
                out.extend(raw_file(r, 1)?.map(|raw| (photo, raw)));
            }
            Ok(out)
        })
    }

    /// Photos whose RAW file has this size, with its hash and where it was.
    pub fn same_raw_size(&self, file_size: u64) -> Result<Vec<Known>, Error> {
        self.query(|db| {
            let mut select = db.prepare_cached(
                "SELECT id, IFNULL(raw_folder, 0), raw_path, raw_hash FROM photo
                 WHERE raw_size = ?1 AND raw_hash IS NOT NULL AND NOT missing",
            )?;
            let rows = select.query_map([file_size as i64], Known::of)?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    /// RAW files of photos that have no hash yet, with their full paths, in the
    /// order of photos.
    pub fn unhashed_raw_files(
        &self,
        after: PhotoId,
        limit: u32,
    ) -> Result<Vec<(PhotoId, PathBuf, RawFile)>, Error> {
        self.query(|db| {
            let mut select = db.prepare_cached(
                "SELECT photo.id, folder.path, raw_path, raw_size, raw_modified FROM photo
                 JOIN folder ON folder.id = raw_folder
                 WHERE raw_path IS NOT NULL AND raw_hash IS NULL
                   AND NOT missing AND NOT folder.offline AND photo.id > ?2
                 ORDER BY photo.id LIMIT ?1",
            )?;
            let mut rows = select.query(params![limit, after.0 as i64])?;
            let mut out = Vec::new();
            while let Some(r) = rows.next()? {
                let root = PathBuf::from(r.get::<_, String>(1)?);
                let photo = PhotoId(r.get::<_, i64>(0)? as u64);
                out.extend(raw_file(r, 2)?.map(|raw| (photo, root.join(&raw.path), raw)));
            }
            Ok(out)
        })
    }

    /// Photos after this one of which it is not known whether they have a location,
    /// in order. Reads the disk.
    pub fn unlocated(&self, after: PhotoId, limit: u32) -> Result<Vec<Unlocated>, Error> {
        self.query(|db| {
            let mut select = db.prepare_cached(
                "SELECT photo.id, folder.path, photo.path, source_key FROM photo
                 JOIN folder ON folder.id = photo.folder
                 WHERE NOT located AND NOT missing AND NOT folder.offline AND photo.id > ?2
                 ORDER BY photo.id LIMIT ?1",
            )?;
            let rows = select.query_map(params![limit, after.0 as i64], |r| {
                let root = PathBuf::from(r.get::<_, String>(1)?);
                Ok(Unlocated {
                    photo: PhotoId(r.get::<_, i64>(0)? as u64),
                    path: root.join(r.get::<_, String>(2)?),
                    source_key: r.get::<_, i64>(3)? as u64,
                })
            })?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
    }

    /// Stores what another look at files has found, unless they have changed since
    /// `source_key` was theirs.
    pub fn set_located(&self, found: Vec<Located>) -> Reply<()> {
        self.found(move |w| {
            let mut update = w.db.prepare_cached(
                "UPDATE photo SET located = 1,
                    latitude = COALESCE(?1, latitude), longitude = COALESCE(?2, longitude),
                    width = COALESCE(?5, width), height = COALESCE(?6, height)
                 WHERE id = ?3 AND source_key = ?4",
            )?;
            let mut new = Vec::new();
            for found in found {
                let [latitude, longitude] = [0, 1].map(|i| found.location.map(|at| at[i]));
                let [width, height] =
                    [found.size.map(|size| size.0), found.size.map(|size| size.1)];
                let changed = update.execute(params![
                    latitude,
                    longitude,
                    found.photo.0 as i64,
                    found.source_key as i64,
                    width,
                    height
                ])?;
                if changed > 0 {
                    new.push(found);
                }
            }
            drop(update);
            let mut lenses = shots::Lenses::new(&w.state.lenses);
            let mut taken = Vec::new();
            for found in &new {
                let lens = lenses.number(&w.db, found.lens.as_deref())?;
                shots::set(&w.db, found.photo, found.shot, lens)?;
                let row = w.state.photos.position(found.photo);
                let known = |row| (w.state.photos.shot[row], w.state.photos.lens[row]);
                let lens = w.state.photos.fact(found.photo).lens.unwrap_or(lens);
                let changed = row.filter(|row| known(*row) != (found.shot, lens));
                taken.extend(changed.map(|row| (row, found.shot, lens)));
            }
            lenses.publish(&mut w.state.lenses);
            let mut captions = w.state.photos.captions.clone();
            for found in &new {
                let caption = found.caption.as_deref();
                texts::set_caption(&w.db, &mut captions, found.photo, caption)?;
            }
            if !Arc::ptr_eq(&captions, &w.state.photos.captions) {
                Arc::make_mut(&mut w.state.photos).captions = captions;
            }
            if !taken.is_empty() {
                let photos = Arc::make_mut(&mut w.state.photos);
                for (row, shot, lens) in taken {
                    photos.shot.set(row, shot);
                    photos.lens.set(row, lens);
                }
            }
            let known = &w.state.photos;
            let changes = |found: &Located, row: usize| {
                // What the user has said about one photo counts more.
                let place = known.fact(found.photo).place.or(found.location);
                let moved = place.is_some_and(|at| at != known.location[row]);
                let size = known.whole(row);
                moved || found.size.is_some_and(|new| new != size)
            };
            let new: Vec<(usize, Located)> = new
                .into_iter()
                .filter_map(|found| Some((known.position(found.photo)?, found)))
                .filter(|(row, found)| changes(found, *row))
                .collect();
            if !new.is_empty() {
                let photos = Arc::make_mut(&mut w.state.photos);
                for (row, found) in new {
                    let place = photos.fact(found.photo).place.or(found.location);
                    if let Some(at) = place {
                        photos.location.set(row, at);
                    }
                    if let Some(size) = found.size {
                        photos.set_whole(row, size);
                    }
                }
            }
            Ok(())
        })
    }

    pub fn has_raw(&self, photo: PhotoId) -> Result<bool, Error> {
        self.query(|db| {
            let sql = "SELECT raw_path IS NOT NULL FROM photo WHERE id = ?1";
            Ok(db
                .prepare_cached(sql)?
                .query_row([photo.0 as i64], |r| r.get(0))?)
        })
    }

    /// Full path of the RAW file of a photo, if it has one. Reads the disk.
    pub fn raw_path(&self, photo: PhotoId) -> Result<Option<PathBuf>, Error> {
        self.query(|db| {
            let mut select = db.prepare_cached(
                "SELECT folder.path, raw_path FROM photo
                 JOIN folder ON folder.id = raw_folder
                 WHERE photo.id = ?1 AND raw_path IS NOT NULL",
            )?;
            let found = select.query_row([photo.0 as i64], |r| {
                Ok(Path::new(&r.get::<_, String>(0)?).join(r.get::<_, String>(1)?))
            });
            Ok(found.optional()?)
        })
    }

    /// Full path of a photo file. Reads the disk.
    pub fn photo_path(&self, photo: PhotoId) -> Result<PathBuf, Error> {
        self.query(|db| {
            let mut select = db.prepare_cached(
                "SELECT folder.path, photo.path FROM photo
                 JOIN folder ON folder.id = photo.folder WHERE photo.id = ?1",
            )?;
            let (folder, path): (String, String) =
                select.query_row([photo.0 as i64], |r| Ok((r.get(0)?, r.get(1)?)))?;
            Ok(Path::new(&folder).join(path))
        })
    }
}

impl Drop for Catalog {
    /// Finishes all commands already sent, so do not drop on the UI thread.
    fn drop(&mut self) {
        self.commands = None;
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

impl Writer {
    fn run(mut self, inbox: &Receiver<Command>, published: &RwLock<Snapshot>) {
        // What began the next transaction already.
        let mut held = None;
        while let Some(first) = held.take().or_else(|| inbox.recv().ok()) {
            let _scope = scope("catalog: write");
            let start = Instant::now();
            // With WAL, a power failure can take the last commits without `FULL`, but never
            // damages the file. It cannot be changed inside of a transaction.
            let lasting = first.lasting;
            let sync = if lasting { "FULL" } else { "NORMAL" };
            if let Err(error) = self.db.pragma_update(None, "synchronous", sync) {
                error!("the way of saving cannot be changed: {error}");
            }
            let begun = self.db.execute_batch("BEGIN IMMEDIATE");
            let mut finish = Vec::new();
            let mut next = Some(first);
            while let Some(command) = next {
                finish.push((command.run)(&mut self));
                next = if start.elapsed() < GATHER {
                    inbox.try_recv().ok()
                } else {
                    None
                };
                if !lasting {
                    held = next.take_if(|next| next.lasting);
                }
            }
            let commit = scope("catalog: commit").of(finish.len());
            let result = begun
                .and_then(|()| self.db.execute_batch("COMMIT"))
                .map_err(Error::from);
            drop(commit);
            if let Err(error) = &result {
                // Whoever waits for it tells of a full disk, once.
                if !matches!(error, Error::Full) {
                    error!("nothing could be saved: {error}");
                }
                // Memory is ahead of the disk now. Return to what is stored.
                let _ = self.db.execute_batch("ROLLBACK");
                if let Ok(state) = load(&self.db) {
                    let version = self.state.version;
                    self.state = Snapshot { version, ..state };
                }
            }
            if std::mem::take(&mut self.changed) {
                self.state.version += 1;
                *published.write().unwrap_or_else(PoisonError::into_inner) = self.state.clone();
            }
            for finish in finish {
                finish(&result);
            }
        }
    }

    /// Runs one command so that its failure undoes only its own changes.
    /// Commands change memory last, after everything that can fail.
    fn isolated<T>(&mut self, run: impl FnOnce(&mut Self) -> Result<T, Error>) -> Result<T, Error> {
        self.db.execute_batch("SAVEPOINT command")?;
        // An error in one must not end the writer: then nothing could be saved any more.
        let result = memories_faults::catch("a change of the catalog", || run(self));
        let result = result.unwrap_or_else(|_| Err(Error::Database("an error inside".into())));
        if result.is_err() {
            self.db.execute_batch("ROLLBACK TO command")?;
        }
        self.db.execute_batch("RELEASE command")?;
        self.changed |= result.is_ok();
        result
    }

    fn add_folder(&mut self, path: PathBuf, names: Option<Vec<String>>) -> Result<FolderId, Error> {
        let sorted = |mut names: Vec<String>| {
            names.sort_unstable();
            names.dedup();
            names
        };
        let folders = &self.state.folders;
        if let Some(i) = folders.iter().position(|f| f.path == path) {
            let (id, old) = (folders[i].id, folders[i].only.clone());
            let only = match (old.clone(), names) {
                (Some(old), Some(new)) => Some(sorted([old, new].concat())),
                _ => None,
            };
            if only != old {
                let text = only.as_ref().map(|names| names.join("/"));
                self.db.execute(
                    "UPDATE folder SET only = ?1 WHERE id = ?2",
                    params![text, id.0],
                )?;
                Arc::make_mut(&mut self.state.folders)[i].only = only;
            }
            return Ok(id);
        }
        let only = names.map(sorted);
        self.db.execute(
            "INSERT INTO folder (path, only) VALUES (?1, ?2)",
            params![unicode(&path)?, only.as_ref().map(|names| names.join("/"))],
        )?;
        let id = FolderId(self.db.last_insert_rowid() as u32);
        Arc::make_mut(&mut self.state.folders).push(Folder {
            id,
            path,
            enabled: true,
            offline: false,
            only,
            volume: None,
        });
        Ok(id)
    }

    fn set_folder(&mut self, column: &str, folder: FolderId, value: bool) -> Result<(), Error> {
        let sql = format!("UPDATE folder SET {column} = ?1 WHERE id = ?2");
        if self.db.execute(&sql, params![value, folder.0])? == 0 {
            return Err(Error::NotFound);
        }
        for f in Arc::make_mut(&mut self.state.folders) {
            if f.id == folder {
                *(if column == "enabled" {
                    &mut f.enabled
                } else {
                    &mut f.offline
                }) = value;
            }
        }
        Ok(())
    }

    fn put_photos(
        &mut self,
        folder: FolderId,
        photos: &[NewPhoto],
        batch: Option<Batch>,
    ) -> Result<Vec<PhotoId>, Error> {
        // Its number is needed before it is known whether any photo is new.
        let mut begun = None;
        let import = match batch {
            None => 0,
            Some(batch) => match self.batches.get(&batch.number) {
                Some(id) => *id,
                None => {
                    let (import, new) = imports::begin(&self.db, &batch, folder)?;
                    begun = Some((batch.number, import, new));
                    import.id
                }
            },
        };
        let mut added = 0;
        let mut known: HashMap<&str, u32> = self
            .state
            .devices
            .iter()
            .map(|d| (d.name.as_str(), d.id))
            .collect();
        let mut new_devices = Vec::new();
        let mut lenses = shots::Lenses::new(&self.state.lenses);
        let mut captions = self.state.photos.captions.clone();
        let mut origins = self.state.photos.origins.clone();
        let mut rows = Vec::with_capacity(photos.len());
        // New photos whose files say which camera it was, by the model and its number.
        let mut bodies: BTreeMap<(u32, String), Vec<PhotoId>> = BTreeMap::new();
        // New photos from a phone, by its name.
        let mut phones: BTreeMap<String, Vec<PhotoId>> = BTreeMap::new();
        let mut insert_device = self
            .db
            .prepare_cached("INSERT INTO device (name) VALUES (?1)")?;
        let mut insert = self.db.prepare_cached(
            "INSERT INTO photo (folder, path, file_size, modified, taken, device, width, height, source_key,
                                latitude, longitude, duration, import, located)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, 1)
             ON CONFLICT (folder, path) DO UPDATE SET
                file_size = excluded.file_size,
                modified = excluded.modified, taken = excluded.taken,
                device = excluded.device, width = excluded.width,
                height = excluded.height, source_key = excluded.source_key,
                latitude = excluded.latitude, longitude = excluded.longitude, located = 1,
                duration = excluded.duration,
                hash = NULL, condition = 0, missing = 0
             RETURNING id",
        )?;
        for photo in photos {
            let device = match photo.device.as_deref() {
                None => None,
                Some(name) => Some(match known.get(name) {
                    Some(&id) => id,
                    None => {
                        insert_device.execute([name])?;
                        let id = self.db.last_insert_rowid() as u32;
                        known.insert(name, id);
                        new_devices.push(Device {
                            id,
                            name: name.to_owned(),
                        });
                        id
                    }
                }),
            };
            let source_key = source_key(photo.file_size, photo.modified);
            let id: i64 = insert.query_row(
                params![
                    folder.0,
                    photo.path,
                    photo.file_size as i64,
                    photo.modified,
                    photo.taken,
                    device,
                    photo.width,
                    photo.height,
                    source_key as i64,
                    photo.location.map(|at| at[0]),
                    photo.location.map(|at| at[1]),
                    photo.duration,
                    import,
                ],
                |r| r.get(0),
            )?;
            set_raw(&self.db, PhotoId(id as u64), folder, photo.raw.as_ref())?;
            let lens = lenses.number(&self.db, photo.lens.as_deref())?;
            shots::set(&self.db, PhotoId(id as u64), photo.shot, lens)?;
            let caption = photo.caption.as_deref();
            texts::set_caption(&self.db, &mut captions, PhotoId(id as u64), caption)?;
            origins::arrived(
                &self.db,
                &mut origins,
                &self.state.folders,
                PhotoId(id as u64),
                folder,
                &photo.path,
            )?;
            // Kept until the new contents are known: if they turn out to be
            // damaged, the copies can still take their place.
            let old = &self.state.photos;
            let row = old.position(PhotoId(id as u64));
            added += row.is_none() as usize;
            if let (None, Some(device), Some(serial)) = (row, device, &photo.serial) {
                let body = (device, serial.clone());
                bodies.entry(body).or_default().push(PhotoId(id as u64));
            }
            let origin = origins.get(&PhotoId(id as u64));
            let phone = origin.and_then(|origin| origin.strip_prefix(origins::FROM_PHONE));
            if let (None, Some(phone)) = (row, phone) {
                // The number of its camera says more than the name of the phone.
                if photo.serial.is_none() {
                    let name = phone.split('/').next().unwrap_or_default();
                    let name: String = name.chars().take(80).collect();
                    phones.entry(name).or_default().push(PhotoId(id as u64));
                }
            }
            rows.push(Row {
                id: PhotoId(id as u64),
                folder,
                taken: clocks::corrected(
                    &self.state.clocks,
                    device.unwrap_or(NO_DEVICE),
                    photo.taken.unwrap_or(NO_DATE),
                ),
                device: device.unwrap_or(NO_DEVICE),
                location: photo.location.unwrap_or(NO_LOCATION),
                shot: photo.shot,
                lens,
                width: photo.width,
                height: photo.height,
                source_key,
                content: 0,
                file_size: photo.file_size,
                // Without one, the old stays, as in the database.
                raw_size: match &photo.raw {
                    Some(raw) => raw.file_size,
                    None => row.map_or(0, |i| old.raw_size[i]),
                },
                duration: photo.duration,
                name: shot_name(&photo.path),
                kinds: [
                    Kind::of(&photo.path),
                    match &photo.raw {
                        Some(raw) => Kind::of(&raw.path),
                        None => row.map_or(Kind::default(), |i| old.kinds[i][1]),
                    },
                ],
                fingerprint: row.map_or(0, |i| old.fingerprint[i]),
                picture: row.map_or(0, |i| old.picture[i]),
                condition: Condition::Unknown,
                missing: false,
                import: row.map_or(import, |i| old.import[i]),
                directory: directory_of(&photo.path).to_owned(),
            });
        }
        drop(insert);
        drop(insert_device);
        if let Some((number, import, new)) = begun {
            if new && added == 0 {
                let sql = "DELETE FROM import WHERE id = ?1";
                self.db.prepare_cached(sql)?.execute([import.id])?;
            } else {
                self.batches.insert(number, import.id);
                if new {
                    Arc::make_mut(&mut self.state.imports).push(import);
                }
            }
        }
        lenses.publish(&mut self.state.lenses);
        if !Arc::ptr_eq(&captions, &self.state.photos.captions) {
            Arc::make_mut(&mut self.state.photos).captions = captions;
        }
        if !Arc::ptr_eq(&origins, &self.state.photos.origins) {
            Arc::make_mut(&mut self.state.photos).origins = origins;
        }
        if !new_devices.is_empty() {
            Arc::make_mut(&mut self.state.devices).extend(new_devices);
        }
        let ids = rows.iter().map(|row| row.id).collect();
        let columns = Arc::make_mut(&mut self.state.photos);
        rows.into_iter().for_each(|row| columns.put(row));
        for ((device, serial), photos) in bodies {
            self.name_body(device, &serial, &photos)?;
        }
        for (name, photos) in phones {
            self.assign(&photos, fields::DEVICE_NAME.into(), name)?;
        }
        Ok(ids)
    }
}

/// FNV-1a. Stored beside thumbnails, so it must never change.
pub fn source_key(file_size: u64, modified: i64) -> u64 {
    let bytes = [file_size.to_le_bytes(), modified.to_le_bytes()].concat();
    bytes.iter().fold(0xCBF2_9CE4_8422_2325, |hash, &byte| {
        (hash ^ byte as u64).wrapping_mul(0x0100_0000_01B3)
    })
}

/// Upgrades format 2, which only had the path of a RAW file.
fn add_raw_files(db: &Connection, to: i64) -> Result<(), Error> {
    change(
        db,
        to,
        "ALTER TABLE photo ADD COLUMN raw_folder INTEGER REFERENCES folder(id) ON DELETE SET NULL;
         ALTER TABLE photo ADD COLUMN raw_size INTEGER;
         ALTER TABLE photo ADD COLUMN raw_modified INTEGER;
         ALTER TABLE photo ADD COLUMN raw_hash BLOB;
         -- The next scan finds them again, with all that is needed now.
         UPDATE photo SET raw_path = NULL;
         CREATE INDEX photo_raw ON photo(raw_size) WHERE raw_hash IS NOT NULL;",
    )?;
    Ok(())
}

/// Upgrades format 3, which did not remember copies.
fn add_pictures(db: &Connection, to: i64) -> Result<(), Error> {
    change(
        db,
        to,
        "ALTER TABLE photo ADD COLUMN fingerprint BLOB;
         ALTER TABLE photo ADD COLUMN picture INTEGER;",
    )?;
    Ok(())
}

/// Upgrades format 4, which did not know about damaged files.
fn add_conditions(db: &Connection, to: i64) -> Result<(), Error> {
    change(
        db,
        to,
        "ALTER TABLE photo ADD COLUMN condition INTEGER NOT NULL DEFAULT 0;",
    )?;
    Ok(())
}

/// Upgrades format 5, in which only the photos themselves said something.
fn add_fields(db: &Connection, to: i64) -> Result<(), Error> {
    change(
        db,
        to,
        &format!(
            "{}
         CREATE TABLE new_slot (
             layout TEXT NOT NULL,
             photo INTEGER NOT NULL REFERENCES photo(id) ON DELETE CASCADE,
             place INTEGER NOT NULL,
             slot INTEGER NOT NULL,
             PRIMARY KEY (layout, photo, place)
         ) STRICT, WITHOUT ROWID;
         INSERT INTO new_slot SELECT layout, photo, 0, slot FROM slot;
         DROP TABLE slot;
         ALTER TABLE new_slot RENAME TO slot;
         CREATE INDEX slot_photo ON slot(photo);",
            fields::SCHEMA
        ),
    )?;
    Ok(())
}

/// Upgrades format 6, in which groups could end up anywhere.
fn add_places(db: &Connection, to: i64) -> Result<(), Error> {
    change(db, to, PLACES)?;
    Ok(())
}

/// Upgrades format 7, in which a folder always belonged to the library as a whole.
fn add_single_files(db: &Connection, to: i64) -> Result<(), Error> {
    change(db, to, "ALTER TABLE folder ADD COLUMN only TEXT;")?;
    Ok(())
}

/// Upgrades format 8, in which only the path told where a folder is. Scans fill in
/// the rest.
fn add_volumes(db: &Connection, to: i64) -> Result<(), Error> {
    change(
        db,
        to,
        "ALTER TABLE folder ADD COLUMN volume TEXT;
         ALTER TABLE folder ADD COLUMN volume_path TEXT;",
    )?;
    Ok(())
}

/// Upgrades format 9, which knew neither where photos were taken nor keywords of
/// anything but photos. The locations are read from the files later.
fn add_locations(db: &Connection, to: i64) -> Result<(), Error> {
    change(
        db,
        to,
        &format!(
            "ALTER TABLE photo ADD COLUMN latitude INTEGER;
         ALTER TABLE photo ADD COLUMN longitude INTEGER;
         ALTER TABLE photo ADD COLUMN located INTEGER NOT NULL DEFAULT 0;
         {}",
            fields::KEYWORDS
        ),
    )?;
    Ok(())
}

/// Upgrades format 10, in which photos could not be picked or rejected.
fn add_flags(db: &Connection, to: i64) -> Result<(), Error> {
    change(db, to, fields::FLAGS)?;
    Ok(())
}

/// Upgrades format 11, which knew no other programs.
fn add_sources(db: &Connection, to: i64) -> Result<(), Error> {
    change(db, to, sources::SCHEMA)?;
    Ok(())
}

/// Upgrades format 14, which had the size of the small preview for RAW files of Sony cameras.
/// They are looked at again, together with those whose location is not known yet.
fn read_again(db: &Connection, to: i64) -> Result<(), Error> {
    change(
        db,
        to,
        "UPDATE photo SET located = 0 WHERE path LIKE '%.arw';",
    )?;
    Ok(())
}

/// Upgrades format 15, in which there were only photos.
fn add_durations(db: &Connection, to: i64) -> Result<(), Error> {
    change(
        db,
        to,
        "ALTER TABLE photo ADD COLUMN duration INTEGER NOT NULL DEFAULT 0;",
    )?;
    Ok(())
}

/// Upgrades format 16, in which each position had the whole name of its layout, twice.
fn shrink_slots(db: &Connection, to: i64) -> Result<(), Error> {
    change(
        db,
        to,
        &format!(
            "ALTER TABLE slot RENAME TO old_slot;
         DROP INDEX slot_photo;
         {SLOTS}
         -- The days on which they were used are not known, so none is forgotten soon.
         INSERT INTO layout (name, used)
             SELECT DISTINCT layout, CAST(julianday('now') - 2440587.5 AS INTEGER)
             FROM (SELECT layout FROM old_slot UNION SELECT layout FROM place) ORDER BY layout;
         INSERT INTO slot
             SELECT layout.id, photo, place, slot
             FROM old_slot JOIN layout ON layout.name = old_slot.layout;
         DROP TABLE old_slot;"
        ),
    )?;
    // Gives the space back. The upgrade is done without it, as on a full disk.
    if let Err(error) = db.execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE)") {
        info!("the library keeps its size: {error}");
    }
    Ok(())
}

/// Gives a layout its short number, if it has none yet.
fn note_layout(db: &Connection, name: &str) -> Result<(), Error> {
    let sql = "INSERT OR IGNORE INTO layout (name, used)
               VALUES (?1, (SELECT ifnull(max(used), 0) FROM layout))";
    db.prepare_cached(sql)?.execute([name])?;
    Ok(())
}

/// From three columns: path, size and date. `None` without a path.
fn raw_file(r: &rusqlite::Row, at: usize) -> rusqlite::Result<Option<RawFile>> {
    let Some(path) = r.get(at)? else {
        return Ok(None);
    };
    Ok(Some(RawFile {
        path,
        file_size: r.get::<_, i64>(at + 1)? as u64,
        modified: r.get(at + 2)?,
    }))
}

/// Stores the RAW file of a photo. A hash stays valid only for the same file.
const SET_RAW: &str = "UPDATE photo SET
    raw_hash = CASE WHEN raw_size = ?4 AND raw_modified = ?5 THEN raw_hash END,
    raw_folder = ?2, raw_path = ?3, raw_size = ?4, raw_modified = ?5
    WHERE id = ?1";

fn set_raw(
    db: &Connection,
    photo: PhotoId,
    folder: FolderId,
    raw: Option<&RawFile>,
) -> Result<(), Error> {
    // Without one, the old stays: it may only have moved somewhere else.
    if let Some(raw) = raw {
        db.prepare_cached(SET_RAW)?.execute(params![
            photo.0 as i64,
            folder.0,
            raw.path,
            raw.file_size as i64,
            raw.modified
        ])?;
    }
    Ok(())
}

pub(crate) fn unicode(path: &Path) -> Result<&str, Error> {
    let error = || Error::Database("folder path is not valid Unicode".into());
    path.to_str().ok_or_else(error)
}

/// Upgrades format 1, which had no hashes and computed `source_key` when loading.
fn add_hashes(db: &Connection, to: i64) -> Result<(), Error> {
    db.create_scalar_function(
        "source_key",
        2,
        FunctionFlags::SQLITE_DETERMINISTIC,
        |values| Ok(source_key(values.get::<i64>(0)? as u64, values.get(1)?) as i64),
    )?;
    change(
        db,
        to,
        "ALTER TABLE photo ADD COLUMN source_key INTEGER NOT NULL DEFAULT 0;
         ALTER TABLE photo ADD COLUMN hash BLOB;
         UPDATE photo SET source_key = source_key(file_size, modified);
         CREATE INDEX photo_size ON photo(file_size) WHERE hash IS NOT NULL;",
    )?;
    Ok(())
}

fn load(db: &Connection) -> Result<Snapshot, Error> {
    let folders = db
        .prepare(
            "SELECT id, path, enabled, offline, only, volume, volume_path
             FROM folder ORDER BY id",
        )?
        .query_map([], |r| {
            Ok(Folder {
                id: FolderId(r.get(0)?),
                path: r.get::<_, String>(1)?.into(),
                enabled: r.get(2)?,
                offline: r.get(3)?,
                only: r
                    .get::<_, Option<String>>(4)?
                    .map(|names| names.split('/').map(str::to_owned).collect()),
                volume: r
                    .get::<_, Option<String>>(5)?
                    .zip(r.get::<_, Option<String>>(6)?)
                    .map(|(id, path)| OnVolume {
                        id,
                        path: path.into(),
                    }),
            })
        })?
        .collect::<Result<_, _>>()?;
    let devices = db
        .prepare("SELECT id, name FROM device ORDER BY id")?
        .query_map([], |r| {
            Ok(Device {
                id: r.get(0)?,
                name: r.get(1)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    let clocks = clocks::load(db)?;
    let mut photos = Columns::default();
    let mut select = db.prepare(
        "SELECT id, folder, taken, device, width, height, source_key, hash, missing,
                file_size, fingerprint, picture, condition, latitude, longitude,
                raw_size, path, raw_path, duration, import,
                exposure, aperture, iso, bias, focal, bracket, lens, created
         FROM photo ORDER BY id",
    )?;
    let mut rows = select.query([])?;
    while let Some(r) = rows.next()? {
        let device = r.get::<_, Option<u32>>(3)?.unwrap_or(NO_DEVICE);
        let taken = r.get::<_, Option<i64>>(2)?.unwrap_or(NO_DATE);
        photos.put(Row {
            id: PhotoId(r.get::<_, i64>(0)? as u64),
            folder: FolderId(r.get(1)?),
            taken: clocks::corrected(&clocks, device, taken),
            device,
            width: r.get(4)?,
            height: r.get(5)?,
            source_key: r.get::<_, i64>(6)? as u64,
            content: r
                .get::<_, Option<ContentHash>>(7)?
                .map_or(0, u128::from_le_bytes),
            missing: r.get(8)?,
            file_size: r.get::<_, i64>(9)? as u64,
            raw_size: r.get::<_, Option<i64>>(15)?.unwrap_or(0) as u64,
            duration: r.get(18)?,
            import: r.get(19)?,
            shot: shots::read(r, 20)?,
            lens: r.get::<_, Option<u32>>(26)?.unwrap_or(0),
            name: r.get_ref(16)?.as_str().map_or(0, shot_name),
            // Without making a text of each path.
            kinds: [16, 17].map(|column| {
                let path = r.get_ref(column).ok().and_then(|path| path.as_str().ok());
                path.map_or(Kind::default(), Kind::of)
            }),
            fingerprint: r
                .get::<_, Option<ContentHash>>(10)?
                .map_or(0, u128::from_le_bytes),
            picture: r.get::<_, Option<i64>>(11)?.unwrap_or(0) as u64,
            condition: Condition::from_number(r.get(12)?),
            location: r
                .get::<_, Option<i32>>(13)?
                .zip(r.get(14)?)
                .map_or(NO_LOCATION, |(latitude, longitude)| [latitude, longitude]),
            directory: r.get_ref(16)?.as_str().map_or("", directory_of).to_owned(),
        });
        if let Some(created) = r.get::<_, Option<i64>>(27)? {
            photos.created.set(photos.len() - 1, created);
        }
    }
    edits::load(db, &mut photos)?;
    facts::load(db, &mut photos)?;
    pairs::load(db, &mut photos)?;
    texts::load(db, &mut photos)?;
    faces::load(db, &mut photos)?;
    Ok(Snapshot {
        version: 0,
        folders: Arc::new(folders),
        devices: Arc::new(devices),
        lenses: Arc::new(shots::load(db)?),
        photos: Arc::new(photos),
        fields: Arc::new(fields::load(db)?),
        clocks: Arc::new(clocks),
        imports: Arc::new(imports::load(db)?),
    })
}

#[cfg(test)]
mod plans;

#[cfg(test)]
mod tests {
    use super::*;

    fn sync(writer: &mut Writer) -> Result<i64, Error> {
        let asked = writer
            .db
            .pragma_query_value(None, "synchronous", |r| r.get(0));
        Ok(asked?)
    }

    #[test]
    fn what_the_user_said_is_synced_and_what_was_found_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = Catalog::open(&dir.path().join("catalog.db")).unwrap();
        // The writer takes what has come meanwhile into one transaction.
        let (go, waits) = channel::<()>();
        let first = catalog.found(move |writer| {
            let _ = waits.recv();
            sync(writer)
        });
        let found = catalog.found(sync);
        let said = catalog.command(sync);
        let more = catalog.found(sync);
        go.send(()).unwrap();
        // 1 is `NORMAL`, and 2 is `FULL`.
        assert_eq!(first.wait().unwrap(), 1);
        assert_eq!(found.wait().unwrap(), 1);
        assert_eq!(said.wait().unwrap(), 2);
        more.wait().unwrap();
        assert_eq!(catalog.found(sync).wait().unwrap(), 1);
    }

    /// `cargo test --release -p memories-catalog --lib -- --ignored --nocapture measure`
    #[test]
    #[ignore = "measurement"]
    fn measure_what_syncing_costs() {
        let dir = tempfile::tempdir().unwrap();
        let catalog = Catalog::open(&dir.path().join("catalog.db")).unwrap();
        for lasting in [false, true, false, true] {
            let mut times: Vec<Duration> = (0..300)
                .map(|i| {
                    let start = Instant::now();
                    let sql = "INSERT OR REPLACE INTO setting (name, value) VALUES ('a', ?1)";
                    let run = move |w: &mut Writer| Ok(w.db.execute(sql, [i.to_string()])?);
                    catalog.send(lasting, run).wait().unwrap();
                    start.elapsed()
                })
                .collect();
            times.sort_unstable();
            println!(
                "synced: {lasting}, middle {:?}, worst {:?}",
                times[150], times[299]
            );
        }
    }
}
