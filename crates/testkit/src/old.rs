//! Libraries as older versions of the program left them, for tests of the upgrade.

/// SQL that turns a catalog of the format of today into one of format 12, without the things that had
/// keywords. Foreign keys have to be off.
pub const TO_FORMAT_12: &str = "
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
PRAGMA user_version = 12;
";
