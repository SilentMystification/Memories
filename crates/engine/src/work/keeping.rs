//! Keeps safe what there is: backups of the library, and a look at photos that nobody has opened
//! for a long time.

use super::*;
use crate::volumes::volume_of;
use crate::{BackupAdvice, Event};
use memories_catalog::source_key;
use std::time::{SystemTime, UNIX_EPOCH};

const DAY: u64 = 24 * 60 * 60;
/// The setting with the time of the last copy in the second folder, and that folder.
const SECOND: &str = "second_backup";
/// The setting with the time when the user was last told something about backups.
const ADVISED: &str = "backup_advised";
/// Who has just begun a library has other things to think about.
const NEW: u64 = 7 * DAY;
/// An older copy in the second folder is told.
const OLD: u64 = 14 * DAY;
/// So often at most.
const ADVICE_INTERVAL: u64 = 30 * DAY;
/// Read by one call of [`Context::verify`], in files and bytes.
const SOME: (usize, u64) = (64, 64 << 20);

fn now() -> u64 {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map_or(0, |now| now.as_secs())
}

/// What to tell, if anything. `last` is when the second folder got a copy, and `same_disk`
/// whether it is on the disk of the library.
fn advice(
    second: Option<&Path>,
    last: Option<u64>,
    same_disk: bool,
    [begun, now]: [u64; 2],
) -> Option<BackupAdvice> {
    let Some(folder) = second else {
        return (now.saturating_sub(begun) >= NEW).then_some(BackupAdvice::OnlyHere);
    };
    if same_disk {
        return Some(BackupAdvice::SameDisk);
    }
    let age = now.saturating_sub(last?);
    (age >= OLD).then(|| BackupAdvice::Old {
        folder: folder.to_owned(),
        days: (age / DAY) as u32,
    })
}

impl Context {
    /// Copies it into the second folder as well. If the disk of that is away, this is no failure.
    pub(super) fn back_up(&self, second: Option<&Path>, asked: bool) -> Result<(), Fault> {
        let folder = self.library.join(BACKUPS);
        let catalog = self.library.join(backup::CATALOG);
        let made = backup::back_up(&catalog, &folder, backup::Reason::Usual)?;
        info!("backup {}", made.display());
        let begun = backup::begun(&catalog);
        backup::tidy(&folder, begun);
        let known = self.catalog.setting(SECOND).ok().flatten();
        let known = known.as_deref().and_then(|text| text.split_once('\t'));
        let known = known.filter(|(_, path)| second.is_some_and(|own| own == Path::new(path)));
        let mut last = known.and_then(|(time, _)| time.parse().ok());
        // One that got copies before is made anew only on its own disk, not at the empty place
        // of that.
        if let Some(second) = second.filter(|second| last.is_none() || second.is_dir()) {
            self.copy_backup(&made, second)?;
            backup::tidy(second, begun);
            last = Some(now());
            if let Some(path) = second.to_str() {
                let value = format!("{}\t{path}", now());
                let _ = self.catalog.save_setting(SECOND.into(), value);
            }
        }
        // On phones, there is no other place.
        if cfg!(not(any(target_os = "android", target_os = "ios"))) {
            let begun = begun.and_then(|at| at.duration_since(UNIX_EPOCH).ok());
            self.advise(second, last, begun.map_or(0, |at| at.as_secs()), asked);
        }
        Ok(())
    }

    fn copy_backup(&self, made: &Path, second: &Path) -> Result<(), Fault> {
        // Under another name until it is whole.
        let to = second.join(made.file_name().unwrap_or_default());
        let part = to.with_extension("part");
        let copied = std::fs::create_dir_all(second)
            .and_then(|()| std::fs::copy(made, &part))
            .and_then(|_| {
                let file = std::fs::File::options().write(true).open(&part)?;
                file.sync_all()
            })
            // A stick can give back something else than what it got.
            .and_then(|()| backup::check(&part).map_err(std::io::Error::other))
            .and_then(|()| memories_faults::whole::rename(&part, &to));
        copied.map_err(|error| {
            let _ = std::fs::remove_file(&part);
            let place = second.display();
            let text = format!("nothing could be written to {place}: {error}");
            // Another disk than that of the library.
            Fault::new(Kind::Other, text)
        })
    }

    /// `asked` if the user has just asked for a backup, and so wants to know.
    fn advise(&self, second: Option<&Path>, last: Option<u64>, begun: u64, asked: bool) {
        let volumes = (self.volumes)();
        let disk = |path: &Path| volume_of(&volumes, path).map(|on| on.id);
        let own = disk(&self.library);
        let same = own.is_some() && second.and_then(disk) == own;
        let Some(advice) = advice(second, last, same, [begun, now()]) else {
            return;
        };
        let told = self.catalog.setting(ADVISED).ok().flatten();
        let told = told.and_then(|told| told.parse().ok()).unwrap_or(0);
        if asked && second.is_some() || now().saturating_sub(told) >= ADVICE_INTERVAL {
            let _ = self.catalog.save_setting(ADVISED.into(), now().to_string());
            self.event(Event::BackupAdvice(advice));
        }
    }

    /// Reads some files again. Gives the last of them, or `None` after the last of all, and
    /// whether one was found whose contents are not what they were.
    ///
    /// A disk can lose parts of a file without telling. Who changes a file on purpose changes
    /// its size or date too, and it is read anew by the next scan.
    pub(super) fn verify(
        &self,
        after: PhotoId,
        cancelled: &dyn Fn() -> bool,
    ) -> (Option<PhotoId>, bool) {
        let snapshot = self.catalog.snapshot();
        let known = snapshot.photos;
        let folders = snapshot.folders.iter();
        let there: HashSet<FolderId> = folders.filter(|f| !f.offline).map(|f| f.id).collect();
        let mut rows: Vec<usize> = (0..known.len())
            .filter(|&row| known.id[row] > after)
            .collect();
        // Those of this turn come first, without sorting a million.
        if rows.len() > SOME.0 {
            rows.select_nth_unstable_by_key(SOME.0, |&row| known.id[row]);
        }
        let is_last = rows.len() <= SOME.0;
        rows.truncate(SOME.0);
        rows.sort_unstable_by_key(|&row| known.id[row]);
        let (mut bytes, mut last, mut found) = (0, after, Vec::new());
        for &row in &rows {
            memories_scheduler::alive();
            if cancelled() || bytes >= SOME.1 {
                return (Some(last), self.set_conditions(&known, found));
            }
            let photo = known.id[row];
            last = photo;
            let looks = known.content[row] != 0
                && !known.missing[row]
                && !known.condition[row].is_bad()
                && there.contains(&known.folder[row]);
            let Some(path) = looks.then(|| self.catalog.photo_path(photo).ok()).flatten() else {
                continue;
            };
            if album::find(&self.album, &path).is_some() {
                continue;
            }
            let Some(_inside) = self.journal.enter("read again", &path) else {
                continue;
            };
            bytes += known.file_size[row];
            // Twice, because a cable or the memory can be at fault.
            let differs = || self.is_as_scanned(&known, photo, &path) && !same(&known, row, &path);
            if differs() && differs() && self.is_as_scanned(&known, photo, &path) {
                warn!("the contents of {} are not what they were", path.display());
                found.push((photo, Condition::Damaged));
            }
        }
        let changed = self.set_conditions(&known, found);
        ((!is_last).then_some(last), changed)
    }

    /// Whether the file has the size and the date that it had when it was last read.
    fn is_as_scanned(&self, known: &Columns, photo: PhotoId, path: &Path) -> bool {
        let info = std::fs::metadata(path).ok();
        let key = info.map(|info| source_key(info.len(), memories_ingest::modified(&info)));
        let row = known.position(photo);
        key.is_some() && key == row.map(|row| known.source_key[row])
    }

    /// Whether these contents are others than before, although nothing else tells it.
    pub(super) fn is_changed(&self, known: &Columns, photo: PhotoId, file: &[u8]) -> bool {
        let Some(row) = known.position(photo) else {
            return false;
        };
        let content = known.content[row];
        content != 0
            && content != u128::from_le_bytes(content_hash(file))
            && self
                .catalog
                .photo_path(photo)
                .is_ok_and(|path| self.is_as_scanned(known, photo, &path))
    }
}

/// One that cannot be read now says nothing: its disk may have left.
fn same(known: &Columns, row: usize, path: &Path) -> bool {
    hash_file(path).is_none_or(|hash| u128::from_le_bytes(hash) == known.content[row])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_user_is_told_if_one_broken_disk_takes_everything() {
        let here = Some(Path::new("/other"));
        let today = 1000 * DAY;
        let tell = |second, last, same| advice(second, last, same, [900 * DAY, today]);
        assert_eq!(tell(None, None, false), Some(BackupAdvice::OnlyHere));
        assert_eq!(advice(None, None, false, [today - DAY, today]), None);
        assert_eq!(tell(here, Some(today), true), Some(BackupAdvice::SameDisk));
        assert_eq!(tell(here, Some(today - DAY), false), None);
        let old = tell(here, Some(today - 20 * DAY), false);
        assert!(matches!(old, Some(BackupAdvice::Old { days: 20, .. })));
    }
}
