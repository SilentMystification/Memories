//! Libraries as older versions of the program left them, for tests of the upgrade.

/// The format from which the steps here go back. It stays: `Catalog::back_to` takes away whatever
/// newer ones have added.
pub const FROM: i64 = 33;

macro_rules! slots_of_format_16 {
    () => {
        "
DROP TRIGGER badge_new;
DROP TABLE badge;
DROP TABLE body;
DROP TABLE origin;
DROP TABLE arrival;
DROP TABLE face_seen;
DROP TABLE face_not;
DROP TABLE face;
DROP TABLE merged_photo;
DROP TABLE merged;
DROP TABLE note;
DROP TABLE caption;
DELETE FROM thing WHERE field = (SELECT id FROM field WHERE name = 'Status');
DELETE FROM field WHERE name = 'Status';
ALTER TABLE fact DROP COLUMN lens;
ALTER TABLE photo DROP COLUMN lens;
DROP TABLE lens;
ALTER TABLE photo DROP COLUMN exposure;
ALTER TABLE photo DROP COLUMN aperture;
ALTER TABLE photo DROP COLUMN iso;
ALTER TABLE photo DROP COLUMN bias;
ALTER TABLE photo DROP COLUMN focal;
ALTER TABLE photo DROP COLUMN bracket;
DROP TABLE pair;
ALTER TABLE thing DROP COLUMN color;
DROP TABLE fact;
DROP TABLE import;
ALTER TABLE photo DROP COLUMN import;
DROP TABLE edit;
DROP TRIGGER photo_slots;
ALTER TABLE slot RENAME TO new_slot;
CREATE TABLE slot (
    layout TEXT NOT NULL,
    photo INTEGER NOT NULL REFERENCES photo(id) ON DELETE CASCADE,
    place INTEGER NOT NULL,
    slot INTEGER NOT NULL,
    PRIMARY KEY (layout, photo, place)
) STRICT, WITHOUT ROWID;
CREATE INDEX slot_photo ON slot(photo);
INSERT INTO slot SELECT name, photo, place, slot FROM new_slot JOIN layout ON id = layout;
DROP TABLE new_slot;
DROP TABLE layout;
"
    };
}

/// SQL that turns the positions of photos into those of format 16. It is part of
/// [`TO_FORMAT_12`].
pub const SLOTS_OF_FORMAT_16: &str = slots_of_format_16!();

/// SQL that turns a catalog of the format [`FROM`] into one of format 12, without the things that had
/// keywords. Foreign keys have to be off.
pub const TO_FORMAT_12: &str = concat!(
    slots_of_format_16!(),
    "
DROP TABLE clock;
CREATE TABLE value (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    field INTEGER NOT NULL REFERENCES field(id) ON DELETE CASCADE,
    name TEXT NOT NULL COLLATE NOCASE,
    UNIQUE (field, name)
) STRICT;
INSERT INTO value SELECT id, field, name FROM thing WHERE kind = 1;
UPDATE sqlite_sequence SET seq = (SELECT seq FROM sqlite_sequence WHERE name = 'thing')
    WHERE name = 'value';
CREATE TABLE old_member (
    value INTEGER NOT NULL REFERENCES value(id) ON DELETE CASCADE,
    photo INTEGER NOT NULL REFERENCES photo(id) ON DELETE CASCADE,
    PRIMARY KEY (value, photo)
) STRICT, WITHOUT ROWID;
INSERT INTO old_member SELECT value, photo FROM member;
DROP TABLE member;
ALTER TABLE old_member RENAME TO member;
CREATE INDEX member_photo ON member(photo);
CREATE TABLE tagged (
    value INTEGER NOT NULL REFERENCES value(id) ON DELETE CASCADE,
    thing TEXT NOT NULL,
    PRIMARY KEY (value, thing)
) STRICT, WITHOUT ROWID;
DROP TABLE link;
DROP TABLE condition;
DROP TABLE thing;
ALTER TABLE photo DROP COLUMN duration;
ALTER TABLE photo DROP COLUMN created;
PRAGMA user_version = 12;
"
);
