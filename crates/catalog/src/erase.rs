//! Takes what is known about faces out of a catalog, so that nothing of it is left in the file.
//! For the catalog of the library while it is closed, and for its backups.

use crate::{Catalog, Error, PERSON};
use rusqlite::Connection;
use std::path::Path;

/// Forgets all faces and what the user said about them, and with `people` also the groups of
/// people. `setting` changes the text of a setting by its name, or gives `None` to leave it.
pub fn erase_faces(
    path: &Path,
    people: bool,
    setting: &dyn Fn(&str, &str) -> Option<String>,
) -> Result<(), Error> {
    let catalog = Catalog::open(path)?;
    catalog.forget_faces(true).wait()?;
    if people {
        let fields = catalog.snapshot().fields.clone();
        let field = fields.fields.iter().find(|field| field.name == PERSON);
        let all = field
            .into_iter()
            .flat_map(|field| fields.values_of(field.id));
        for value in all {
            catalog.remove_value(value.id).wait()?;
        }
    }
    let settings: Vec<(String, String)> = catalog.query(|db| {
        let mut select = db.prepare("SELECT name, value FROM setting")?;
        let rows = select.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    })?;
    for (name, old) in settings {
        if let Some(new) = setting(&name, &old) {
            catalog.save_setting(name, new).wait()?;
        }
    }
    drop(catalog);
    // Deleted rows stay in unused parts of the file until it is written anew.
    let db = Connection::open(path)?;
    db.execute_batch("VACUUM;")?;
    db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    db.close().map_err(|(_, error)| error)?;
    Ok(())
}
