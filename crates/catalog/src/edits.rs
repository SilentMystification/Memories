//! Changes that the user made to photos: see [`Edit`]. The files stay as they are.
//!
//! In [`Columns`], the width and height of a photo are those that it is shown with.

use crate::{Catalog, Columns, Error, Reply};
use memories_core::{Edit, PhotoId};
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::BTreeMap;
use std::sync::Arc;

pub(crate) const SCHEMA: &str = "
CREATE TABLE edit (
    photo INTEGER PRIMARY KEY REFERENCES photo(id) ON DELETE CASCADE,
    -- See Edit::to_bytes.
    data BLOB NOT NULL
) STRICT;
";

/// A photo that was changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edited {
    pub edit: Edit,
    /// Size of all of the photo, upright.
    pub whole: (u32, u32),
}

/// Few photos of a library are changed, so they are not in a column.
pub type AllEdited = Arc<BTreeMap<PhotoId, Edited>>;

impl Columns {
    /// What was changed. Nothing for most photos.
    pub fn edit(&self, photo: PhotoId) -> Edit {
        self.edited
            .get(&photo)
            .map_or(Edit::default(), |edited| edited.edit)
    }

    /// Size of all of the photo, however much of it is shown.
    pub fn whole(&self, row: usize) -> (u32, u32) {
        let edited = self.edited.get(&self.id[row]);
        edited.map_or((self.width[row], self.height[row]), |edited| edited.whole)
    }

    /// Changes with the file and with what is made of it. Thumbnails with another one are
    /// out of date.
    pub fn picture_key(&self, row: usize) -> u64 {
        let edited = self.edited.get(&self.id[row]);
        self.source_key[row] ^ edited.map_or(0, |edited| edited.edit.key())
    }

    /// Sets the size of the file, from which follows what is shown.
    pub(crate) fn set_whole(&mut self, row: usize, whole: (u32, u32)) {
        self.show(row, whole, self.edit(self.id[row]));
    }

    pub(crate) fn set_edit(&mut self, photo: PhotoId, edit: Edit) {
        if let Some(row) = self.position(photo) {
            self.show(row, self.whole(row), edit);
        }
    }

    fn show(&mut self, row: usize, whole: (u32, u32), edit: Edit) {
        let photo = self.id[row];
        let new = (!edit.is_none()).then_some(Edited { edit, whole });
        if self.edited.get(&photo) != new.as_ref() {
            let all = Arc::make_mut(&mut self.edited);
            match new {
                Some(new) => all.insert(photo, new),
                None => all.remove(&photo),
            };
        }
        let (width, height) = edit.size(whole);
        self.width.set(row, width);
        self.height.set(row, height);
    }
}

pub(crate) fn load(db: &Connection, photos: &mut Columns) -> Result<(), Error> {
    let mut select = db.prepare("SELECT photo, data FROM edit")?;
    let mut rows = select.query([])?;
    while let Some(row) = rows.next()? {
        // One that is damaged is as good as none.
        if let Some(edit) = Edit::from_bytes(row.get_ref(1)?.as_blob().unwrap_or_default()) {
            photos.set_edit(PhotoId(row.get::<_, i64>(0)? as u64), edit);
        }
    }
    Ok(())
}

/// Upgrades format 17, in which photos could not be changed.
pub(crate) fn upgrade(db: &Connection) -> Result<(), Error> {
    db.execute_batch(&format!(
        "BEGIN; {SCHEMA} PRAGMA user_version = 18; COMMIT;"
    ))?;
    Ok(())
}

/// Format 28. Edits can have the numbers for colored edges, which older programs would take
/// for damage.
pub(crate) fn colored_edges(db: &Connection) -> Result<(), Error> {
    db.pragma_update(None, "user_version", 28)?;
    Ok(())
}

impl Catalog {
    /// Changes photos, or takes all changes back with an edit that is none. Photos that are
    /// gone are skipped.
    pub fn set_edits(&self, edits: Vec<(PhotoId, Edit)>) -> Reply<()> {
        self.command(move |w| {
            let mut exists = w.db.prepare_cached("SELECT 1 FROM photo WHERE id = ?1")?;
            let mut insert =
                w.db.prepare_cached("INSERT OR REPLACE INTO edit (photo, data) VALUES (?1, ?2)")?;
            let mut delete = w.db.prepare_cached("DELETE FROM edit WHERE photo = ?1")?;
            let mut done = Vec::with_capacity(edits.len());
            for (photo, edit) in edits {
                let id = photo.0 as i64;
                if edit.is_none() {
                    delete.execute([id])?;
                } else if exists.query_row([id], |_| Ok(())).optional()?.is_some() {
                    insert.execute(params![id, &edit.to_bytes()[..]])?;
                }
                done.push((photo, edit));
            }
            let photos = Arc::make_mut(&mut w.state.photos);
            for (photo, edit) in done {
                photos.set_edit(photo, edit);
            }
            Ok(())
        })
    }
}
