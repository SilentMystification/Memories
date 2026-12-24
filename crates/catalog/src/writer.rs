use crate::columns::{Columns, Device, Folder, Row, Snapshot, NO_DATE, NO_DEVICE};
use crate::Error;
use memories_core::{FolderId, PhotoId};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const FORMAT: i64 = 1;
const SCHEMA: &str = "
CREATE TABLE folder (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    path TEXT NOT NULL UNIQUE,
    enabled INTEGER NOT NULL DEFAULT 1,
    offline INTEGER NOT NULL DEFAULT 0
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
    raw_path TEXT,
    file_size INTEGER NOT NULL,
    modified INTEGER NOT NULL,
    taken INTEGER,
    device INTEGER REFERENCES device(id),
    width INTEGER NOT NULL,
    height INTEGER NOT NULL,
    missing INTEGER NOT NULL DEFAULT 0,
    UNIQUE (folder, path)
) STRICT;
CREATE TABLE slot (
    layout TEXT NOT NULL,
    photo INTEGER NOT NULL REFERENCES photo(id) ON DELETE CASCADE,
    slot INTEGER NOT NULL,
    PRIMARY KEY (layout, photo)
) STRICT, WITHOUT ROWID;
CREATE INDEX slot_photo ON slot(photo);
CREATE TABLE setting (name TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
";

/// Longest time commands are gathered into one transaction, so progress stays
/// visible during a large import.
const GATHER: Duration = Duration::from_millis(100);

/// A photo found by a scan. Paths are relative to the folder, with `/`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewPhoto {
    pub path: String,
    /// RAW file belonging to the same shot.
    pub raw_path: Option<String>,
    pub file_size: u64,
    /// Any value that changes when the file is modified.
    pub modified: i64,
    pub taken: Option<i64>,
    pub device: Option<String>,
    pub width: u32,
    pub height: u32,
}

/// What the catalog knows about a file, for change detection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileRecord {
    pub id: PhotoId,
    pub path: String,
    pub raw_path: Option<String>,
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

type Command = Box<dyn FnOnce(&mut Writer) -> Finish + Send>;
/// Sends the reply, given the result of the shared transaction.
type Finish = Box<dyn FnOnce(&Result<(), Error>)>;

pub struct Catalog {
    commands: Option<Sender<Command>>,
    writer: Option<JoinHandle<()>>,
    snapshot: Arc<RwLock<Snapshot>>,
    /// For queries that need no ordering with writes.
    reader: Mutex<Connection>,
}

struct Writer {
    db: Connection,
    state: Snapshot,
    changed: bool,
}

impl Catalog {
    pub fn open(path: &Path) -> Result<Self, Error> {
        let db = Connection::open(path)?;
        db.busy_timeout(Duration::from_secs(5))?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        // With WAL this can lose the last commits in a power cut, but cannot
        // damage the file. A rescan finds the lost photos again.
        db.pragma_update(None, "synchronous", "NORMAL")?;
        db.pragma_update(None, "foreign_keys", true)?;
        let format: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        match format {
            0 => db.execute_batch(&format!(
                "BEGIN; {SCHEMA} PRAGMA user_version = {FORMAT}; COMMIT;"
            ))?,
            FORMAT => {}
            newer => return Err(Error::NewerFormat(newer)),
        }
        let reader = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        reader.busy_timeout(Duration::from_secs(5))?;

        let state = load(&db)?;
        let snapshot = Arc::new(RwLock::new(state.clone()));
        let (commands, inbox) = channel();
        let writer = Writer {
            db,
            state,
            changed: false,
        };
        let published = snapshot.clone();
        let thread = std::thread::Builder::new()
            .name("catalog".into())
            .spawn(move || writer.run(&inbox, &published))
            .map_err(|error| Error::Database(error.to_string()))?;
        Ok(Self {
            commands: Some(commands),
            writer: Some(thread),
            snapshot,
            reader: Mutex::new(reader),
        })
    }

    /// The latest published state.
    pub fn snapshot(&self) -> Snapshot {
        self.snapshot
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn command<T: Send + 'static>(
        &self,
        run: impl FnOnce(&mut Writer) -> Result<T, Error> + Send + 'static,
    ) -> Reply<T> {
        let (reply, receiver) = channel();
        let command: Command = Box::new(move |writer| {
            let result = writer.isolated(run);
            Box::new(move |commit| {
                let _ = reply.send(commit.clone().and(result));
            })
        });
        if let Some(commands) = &self.commands {
            // If the writer is gone the reply channel closes, which `wait` reports.
            let _ = commands.send(command);
        }
        Reply(receiver)
    }

    /// Adds a folder, or returns the existing one with that path.
    pub fn add_folder(&self, path: PathBuf) -> Reply<FolderId> {
        self.command(move |w| w.add_folder(path))
    }

    pub fn set_folder_enabled(&self, folder: FolderId, enabled: bool) -> Reply<()> {
        self.command(move |w| w.set_folder("enabled", folder, enabled))
    }

    pub fn set_folder_offline(&self, folder: FolderId, offline: bool) -> Reply<()> {
        self.command(move |w| w.set_folder("offline", folder, offline))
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
        self.command(move |w| w.put_photos(folder, &photos))
    }

    pub fn set_missing(&self, photos: Vec<PhotoId>, missing: bool) -> Reply<()> {
        self.command(move |w| {
            let mut update =
                w.db.prepare_cached("UPDATE photo SET missing = ?1 WHERE id = ?2")?;
            for photo in &photos {
                update.execute(params![missing, photo.0 as i64])?;
            }
            let columns = Arc::make_mut(&mut w.state.photos);
            for photo in photos {
                if let Some(i) = columns.position(photo) {
                    columns.missing[i] = missing;
                }
            }
            Ok(())
        })
    }

    /// Saves where photos sit within their cluster. `layout` names the ordered
    /// criteria the positions belong to.
    pub fn save_slots(&self, layout: String, slots: Vec<(PhotoId, u32)>) -> Reply<()> {
        self.command(move |w| {
            // Photos removed in the meantime are skipped.
            let mut insert = w.db.prepare_cached(
                "INSERT OR REPLACE INTO slot (layout, photo, slot)
                 SELECT ?1, id, ?3 FROM photo WHERE id = ?2",
            )?;
            for (photo, slot) in slots {
                insert.execute(params![layout, photo.0 as i64, slot])?;
            }
            Ok(())
        })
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

    fn query<T>(&self, run: impl FnOnce(&Connection) -> Result<T, Error>) -> Result<T, Error> {
        run(&self.reader.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Saved slots, sorted by photo. Reads the disk.
    pub fn slots(&self, layout: &str) -> Result<Vec<(PhotoId, u32)>, Error> {
        self.query(|db| {
            let mut select =
                db.prepare_cached("SELECT photo, slot FROM slot WHERE layout = ?1 ORDER BY photo")?;
            let rows = select.query_map([layout], |r| {
                Ok((PhotoId(r.get::<_, i64>(0)? as u64), r.get(1)?))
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

    /// Every known file of a folder. Reads the disk.
    pub fn files(&self, folder: FolderId) -> Result<Vec<FileRecord>, Error> {
        self.query(|db| {
            let mut select = db.prepare_cached(
                "SELECT id, path, raw_path, file_size, modified, missing
                 FROM photo WHERE folder = ?1",
            )?;
            let rows = select.query_map([folder.0], |r| {
                Ok(FileRecord {
                    id: PhotoId(r.get::<_, i64>(0)? as u64),
                    path: r.get(1)?,
                    raw_path: r.get(2)?,
                    file_size: r.get::<_, i64>(3)? as u64,
                    modified: r.get(4)?,
                    missing: r.get(5)?,
                })
            })?;
            Ok(rows.collect::<Result<_, _>>()?)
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
        while let Ok(first) = inbox.recv() {
            let start = Instant::now();
            let begun = self.db.execute_batch("BEGIN IMMEDIATE");
            let mut finish = Vec::new();
            let mut next = Some(first);
            while let Some(command) = next {
                finish.push(command(&mut self));
                next = if start.elapsed() < GATHER {
                    inbox.try_recv().ok()
                } else {
                    None
                };
            }
            let result = begun
                .and_then(|()| self.db.execute_batch("COMMIT"))
                .map_err(Error::from);
            if result.is_err() {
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
        let result = run(self);
        if result.is_err() {
            self.db.execute_batch("ROLLBACK TO command")?;
        }
        self.db.execute_batch("RELEASE command")?;
        self.changed |= result.is_ok();
        result
    }

    fn add_folder(&mut self, path: PathBuf) -> Result<FolderId, Error> {
        if let Some(known) = self.state.folders.iter().find(|f| f.path == path) {
            return Ok(known.id);
        }
        let text = path
            .to_str()
            .ok_or_else(|| Error::Database("folder path is not valid Unicode".into()))?;
        self.db
            .execute("INSERT INTO folder (path) VALUES (?1)", [text])?;
        let id = FolderId(self.db.last_insert_rowid() as u32);
        Arc::make_mut(&mut self.state.folders).push(Folder {
            id,
            path,
            enabled: true,
            offline: false,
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

    fn put_photos(&mut self, folder: FolderId, photos: &[NewPhoto]) -> Result<Vec<PhotoId>, Error> {
        let mut known: HashMap<&str, u32> = self
            .state
            .devices
            .iter()
            .map(|d| (d.name.as_str(), d.id))
            .collect();
        let mut new_devices = Vec::new();
        let mut rows = Vec::with_capacity(photos.len());
        let mut insert_device = self
            .db
            .prepare_cached("INSERT INTO device (name) VALUES (?1)")?;
        let mut insert = self.db.prepare_cached(
            "INSERT INTO photo (folder, path, raw_path, file_size, modified, taken, device, width, height)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT (folder, path) DO UPDATE SET
                raw_path = excluded.raw_path, file_size = excluded.file_size,
                modified = excluded.modified, taken = excluded.taken,
                device = excluded.device, width = excluded.width,
                height = excluded.height, missing = 0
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
            let id: i64 = insert.query_row(
                params![
                    folder.0,
                    photo.path,
                    photo.raw_path,
                    photo.file_size as i64,
                    photo.modified,
                    photo.taken,
                    device,
                    photo.width,
                    photo.height
                ],
                |r| r.get(0),
            )?;
            rows.push(Row {
                id: PhotoId(id as u64),
                folder,
                taken: photo.taken.unwrap_or(NO_DATE),
                device: device.unwrap_or(NO_DEVICE),
                width: photo.width,
                height: photo.height,
                source_key: source_key(photo.file_size, photo.modified),
                missing: false,
            });
        }
        if !new_devices.is_empty() {
            Arc::make_mut(&mut self.state.devices).extend(new_devices);
        }
        let ids = rows.iter().map(|row| row.id).collect();
        let columns = Arc::make_mut(&mut self.state.photos);
        rows.into_iter().for_each(|row| columns.put(row));
        Ok(ids)
    }
}

/// FNV-1a. Stored beside thumbnails, so it must never change.
fn source_key(file_size: u64, modified: i64) -> u64 {
    let bytes = [file_size.to_le_bytes(), modified.to_le_bytes()].concat();
    bytes.iter().fold(0xCBF2_9CE4_8422_2325, |hash, &byte| {
        (hash ^ byte as u64).wrapping_mul(0x0100_0000_01B3)
    })
}

fn load(db: &Connection) -> Result<Snapshot, Error> {
    let folders = db
        .prepare("SELECT id, path, enabled, offline FROM folder ORDER BY id")?
        .query_map([], |r| {
            Ok(Folder {
                id: FolderId(r.get(0)?),
                path: r.get::<_, String>(1)?.into(),
                enabled: r.get(2)?,
                offline: r.get(3)?,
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
    let mut photos = Columns::default();
    let mut select = db.prepare(
        "SELECT id, folder, taken, device, width, height, file_size, modified, missing
         FROM photo ORDER BY id",
    )?;
    let mut rows = select.query([])?;
    while let Some(r) = rows.next()? {
        photos.put(Row {
            id: PhotoId(r.get::<_, i64>(0)? as u64),
            folder: FolderId(r.get(1)?),
            taken: r.get::<_, Option<i64>>(2)?.unwrap_or(NO_DATE),
            device: r.get::<_, Option<u32>>(3)?.unwrap_or(NO_DEVICE),
            width: r.get(4)?,
            height: r.get(5)?,
            source_key: source_key(r.get::<_, i64>(6)? as u64, r.get(7)?),
            missing: r.get(8)?,
        });
    }
    Ok(Snapshot {
        version: 0,
        folders: Arc::new(folders),
        devices: Arc::new(devices),
        photos: Arc::new(photos),
    })
}
