//! Which one of several cameras of one model took a photo, by the serial number that its file
//! says. The user gives each a name; new photos of that camera get the same one.

use crate::writer::Writer;
use crate::{fields, Error};
use memories_core::PhotoId;
use rusqlite::{params, Connection, OptionalExtension};

/// Format 31.
pub(crate) fn upgrade(db: &Connection) -> Result<(), Error> {
    db.execute_batch(
        "BEGIN;
         -- `value` is the name, a value of the field for device names.
         CREATE TABLE body (
             device INTEGER NOT NULL REFERENCES device(id) ON DELETE CASCADE,
             serial TEXT NOT NULL,
             value INTEGER NOT NULL REFERENCES thing(id) ON DELETE CASCADE,
             PRIMARY KEY (device, serial)
         ) STRICT;
         PRAGMA user_version = 31;
         COMMIT;",
    )?;
    Ok(())
}

impl Writer {
    /// Gives new photos of one camera its name.
    pub(crate) fn name_body(
        &mut self,
        device: u32,
        serial: &str,
        photos: &[PhotoId],
    ) -> Result<(), Error> {
        let sql = "SELECT value FROM body WHERE device = ?1 AND serial = ?2";
        let known: Option<u32> = self
            .db
            .query_row(sql, params![device, serial], |r| r.get(0))
            .optional()?;
        // The user may have given it another name since.
        let known = known.and_then(|id| self.state.fields.value(id));
        let name = match known {
            Some(value) => value.name.clone(),
            None => {
                let model = self.state.devices.iter().find(|d| d.id == device);
                let model = model.map_or("Camera", |d| d.name.as_str());
                format!("{model} #{serial}").chars().take(80).collect()
            }
        };
        let value = self.assign(photos, fields::DEVICE_NAME.into(), name)?;
        let sql = "INSERT OR REPLACE INTO body (device, serial, value) VALUES (?1, ?2, ?3)";
        self.db.execute(sql, params![device, serial, value])?;
        Ok(())
    }
}
