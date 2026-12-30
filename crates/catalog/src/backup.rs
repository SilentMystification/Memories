//! Copies of the whole catalog, and the way back to one of them.
//!
//! Only the catalog is worth it: thumbnails are made again from the photos, and the photos
//! are the user's own files.

use crate::writer::FORMAT;
use crate::Error;
use rusqlite::{params, Connection, OpenFlags};
use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, SystemTime};

/// Name of the catalog in the folder of a library.
pub const CATALOG: &str = "catalog.db";

/// The latest ones are kept, and the latest one of each of the last months.
const LATEST: usize = 5;
const MONTHS: usize = 4;
/// Those that were made before something risky, besides the others.
const SPECIAL: usize = 3;

/// Why there is one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Usual,
    /// A new version of the program changes the format.
    Upgrade,
    /// The user has gone back to another one.
    Restore,
    /// The user has changed what was merged into groups.
    Merge,
}

impl Reason {
    fn ending(self) -> &'static str {
        match self {
            Self::Usual => "",
            Self::Upgrade => "-before-upgrade",
            Self::Restore => "-before-restore",
            Self::Merge => "-before-merge",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Backup {
    pub path: PathBuf,
    pub reason: Reason,
    /// Date and time where the user is, such as `2026-12-25 14:32`.
    pub date: String,
    pub made: SystemTime,
}

/// `memories-2026-12-25-143205.db`, with the reason before the end. Other files in the
/// folder are none of our business.
fn parse(name: &str) -> Option<(String, Reason)> {
    let name = name.strip_prefix("memories-")?.strip_suffix(".db")?;
    let (stamp, ending) = name.split_at_checked(17)?;
    let pattern = |(letter, wanted): (char, char)| match wanted {
        '0' => letter.is_ascii_digit(),
        other => letter == other,
    };
    if !stamp.chars().zip("0000-00-00-000000".chars()).all(pattern) {
        return None;
    }
    let all = [
        Reason::Usual,
        Reason::Upgrade,
        Reason::Restore,
        Reason::Merge,
    ];
    let reason = all.into_iter().find(|reason| reason.ending() == ending)?;
    let (day, time) = (&stamp[..10], &stamp[11..]);
    Some((format!("{day} {}:{}", &time[..2], &time[2..4]), reason))
}

/// The backups in a folder, the latest first.
pub fn backups(folder: &Path) -> Vec<Backup> {
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut all: Vec<Backup> = files
        .filter_map(|file| {
            let (date, reason) = parse(file.file_name().to_str()?)?;
            Some(Backup {
                path: file.path(),
                reason,
                date,
                made: file.metadata().ok()?.modified().ok()?,
            })
        })
        .collect();
    // Two can have the same second. Then something risky came after the usual one.
    all.sort_by_cached_key(|backup| {
        let name = backup
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        let stamp = name.get(..26).unwrap_or_default().to_owned();
        std::cmp::Reverse((stamp, backup.reason != Reason::Usual))
    });
    all
}

fn read_only(path: &Path) -> Result<Connection, Error> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.busy_timeout(Duration::from_secs(5))?;
    Ok(db)
}

fn file_error(error: std::io::Error) -> Error {
    Error::Database(error.to_string())
}

/// What the clock of the computer shows, in seconds since 1970.
pub fn now() -> Result<i64, Error> {
    let db = Connection::open_in_memory()?;
    let sql = "SELECT CAST(strftime('%s', 'now', 'localtime') AS INTEGER)";
    Ok(db.query_row(sql, [], |r| r.get(0))?)
}

/// Today where the computer is, in days since 1970. The time zone comes from SQLite, so that
/// no other library is needed for it.
pub fn today() -> Result<i64, Error> {
    Ok(now()?.div_euclid(24 * 60 * 60))
}

/// The format of the catalog in this file. 0 if it is empty.
pub fn format(path: &Path) -> Result<i64, Error> {
    Ok(read_only(path)?.pragma_query_value(None, "user_version", |r| r.get(0))?)
}

/// Reads all of a file, and fails if it is not a whole catalog that this version knows.
fn check(path: &Path) -> Result<(), Error> {
    let db = read_only(path)?;
    let format: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if format > FORMAT {
        return Err(Error::NewerFormat(format));
    }
    let photos = "SELECT count(*) FROM sqlite_schema WHERE name IN ('photo', 'folder')";
    let tables: i64 = db.query_row(photos, [], |r| r.get(0))?;
    if format < 1 || tables != 2 {
        return Err(Error::Database("this is not a library of Memories".into()));
    }
    let result: String = db.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
    if result != "ok" {
        return Err(Error::Database(format!("the file is damaged: {result}")));
    }
    Ok(())
}

/// Writes a backup of the catalog at `catalog` into `folder`. It may be open, and changed
/// meanwhile: the backup has the state of one moment. Takes seconds for large ones.
pub fn back_up(catalog: &Path, folder: &Path, reason: Reason) -> Result<PathBuf, Error> {
    fs::create_dir_all(folder).map_err(file_error)?;
    let db = read_only(catalog)?;
    let sql = "SELECT strftime('%Y-%m-%d-%H%M%S', 'now', 'localtime', ?1 || ' seconds')";
    // Several backups can begin in the same second. Each takes the next one that no other has,
    // of whatever kind, so that none is replaced and their order is that of their names.
    let known = backups(folder);
    let taken = |stamp: &str| {
        let names = known.iter().filter_map(|b| b.path.file_name()?.to_str());
        let start = format!("memories-{stamp}");
        names.into_iter().any(|name| name.starts_with(&start))
    };
    let mut later = 0;
    let stamp = loop {
        let stamp: String = db.query_row(sql, [later], |r| r.get(0))?;
        if !taken(&stamp) {
            break stamp;
        }
        later += 1;
    };
    let path = folder.join(format!("memories-{stamp}{}.db", reason.ending()));
    static NUMBER: AtomicU64 = AtomicU64::new(0);
    let part = path.with_extension(format!("{}.part", NUMBER.fetch_add(1, Relaxed)));
    let made = || -> Result<(), Error> {
        match fs::remove_file(&part) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(file_error(error)),
            _ => {}
        }
        let to = crate::writer::unicode(&part)?;
        db.execute("VACUUM INTO ?1", params![to])?;
        // What cannot be read again is no backup.
        check(&part)?;
        let written = File::options().write(true).open(&part);
        written
            .and_then(|file| file.sync_all())
            .map_err(file_error)?;
        fs::rename(&part, &path).map_err(file_error)
    };
    let result = made();
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result.map(|()| path)
}

/// Deletes old backups in a folder, and nothing else.
pub fn tidy(folder: &Path) {
    let (usual, special): (Vec<Backup>, Vec<Backup>) = backups(folder)
        .into_iter()
        .partition(|backup| backup.reason == Reason::Usual);
    let mut months: Vec<&str> = Vec::new();
    let old = usual.iter().enumerate().filter(|(index, backup)| {
        let month = &backup.date[..7];
        let new_month = !months.contains(&month);
        if new_month {
            months.push(month);
        }
        *index >= LATEST && !(new_month && months.len() <= MONTHS)
    });
    let old: Vec<&Backup> = old.map(|(_, backup)| backup).collect();
    // The latest of each kind, so that many merges do not push out one before an upgrade.
    let mut kept: Vec<Reason> = Vec::new();
    let special = special.iter().filter(|backup| {
        let same = kept.iter().filter(|kind| **kind == backup.reason).count();
        kept.push(backup.reason);
        same >= SPECIAL
    });
    let special: Vec<&Backup> = special.collect();
    for backup in old.into_iter().chain(special) {
        let _ = fs::remove_file(&backup.path);
    }
}

/// Puts a backup in the place of the catalog of `library`, which must not be open. What
/// is there now is backed up into `folder` first.
pub fn restore(library: &Path, folder: &Path, backup: &Path) -> Result<(), Error> {
    check(backup)?;
    let catalog = library.join(CATALOG);
    let part = library.join("catalog.part");
    fs::copy(backup, &part).map_err(file_error)?;
    let mut last = 0;
    if catalog.exists() {
        last = last_photo(&catalog).unwrap_or(0);
        if back_up(&catalog, folder, Reason::Restore).is_err() {
            // That may be why the user wants another one. Somebody may still save it.
            let aside = library.join("catalog-damaged.db");
            fs::copy(&catalog, aside).map_err(file_error)?;
        }
    }
    // Thumbnails belong to the numbers of photos. Those that came after the backup must
    // not be given to others.
    let db = Connection::open(&part)?;
    db.execute(
        "UPDATE sqlite_sequence SET seq = max(seq, ?1) WHERE name = 'photo'",
        [last],
    )?;
    db.close().map_err(|(_, error)| error)?;
    let written = File::options().write(true).open(&part);
    written
        .and_then(|file| file.sync_all())
        .map_err(file_error)?;
    // They belong to the old one, and would be applied to the new one.
    for end in ["-wal", "-shm"] {
        match fs::remove_file(library.join(format!("{CATALOG}{end}"))) {
            Err(error) if error.kind() != ErrorKind::NotFound => return Err(file_error(error)),
            _ => {}
        }
    }
    fs::rename(&part, &catalog).map_err(file_error)
}

/// The highest number that a photo has had.
fn last_photo(catalog: &Path) -> Result<i64, Error> {
    let sql = "SELECT coalesce(max(seq), 0) FROM sqlite_sequence WHERE name = 'photo'";
    Ok(read_only(catalog)?.query_row(sql, [], |r| r.get(0))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_its_own_files() {
        let found = |date: &str, reason| Some((date.to_owned(), reason));
        assert_eq!(
            parse("memories-2026-12-25-143205.db"),
            found("2026-12-25 14:32", Reason::Usual)
        );
        assert_eq!(
            parse("memories-2026-12-25-143205-before-restore.db"),
            found("2026-12-25 14:32", Reason::Restore)
        );
        for other in [
            "memories-2026-12-25-143205.part",
            "memories-2026-12-25-143205-mine.db",
            "memories-my-best-ones-2026.db",
            "memories-é026-12-25-143205.db",
            "catalog.db",
        ] {
            assert_eq!(parse(other), None, "{other}");
        }
    }

    #[test]
    fn keeps_the_latest_and_one_of_each_month() {
        let dir = tempfile::tempdir().unwrap();
        let file = |name: &str| fs::write(dir.path().join(name), "").unwrap();
        for month in 1..=9 {
            for day in [3, 17] {
                file(&format!("memories-2026-{month:02}-{day:02}-120000.db"));
            }
        }
        (1..=5).for_each(|day| file(&format!("memories-2020-01-0{day}-120000-before-upgrade.db")));
        file("my own.db");
        tidy(dir.path());
        let dates: Vec<String> = backups(dir.path()).into_iter().map(|b| b.date).collect();
        let expected = [
            "2026-09-17",
            "2026-09-03",
            "2026-08-17",
            "2026-08-03",
            "2026-07-17",
            "2026-06-17",
            "2020-01-05",
            "2020-01-04",
            "2020-01-03",
        ];
        assert_eq!(dates, expected.map(|day| format!("{day} 12:00")));
        assert!(dir.path().join("my own.db").exists());
    }
}
