PRAGMA foreign_keys = OFF;
BEGIN;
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
    missing INTEGER NOT NULL DEFAULT 0, duration INTEGER NOT NULL DEFAULT 0, import INTEGER NOT NULL DEFAULT 0, exposure INTEGER NOT NULL DEFAULT 0, aperture INTEGER NOT NULL DEFAULT 0, iso INTEGER NOT NULL DEFAULT 0, bias INTEGER NOT NULL DEFAULT 0, focal INTEGER NOT NULL DEFAULT 0, bracket INTEGER NOT NULL DEFAULT 0, lens INTEGER REFERENCES lens(id), created INTEGER,
    UNIQUE (folder, path)
) STRICT;
CREATE TABLE setting (name TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
CREATE TABLE field (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE COLLATE NOCASE,
    -- A photo has at most one value, and the values have an order of their own.
    exclusive INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE TABLE source (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    path TEXT NOT NULL UNIQUE,
    -- Followed until the user ends that. Otherwise it goes after it was read once.
    linked INTEGER NOT NULL,
    -- Folders it has named so far, one per line.
    roots TEXT NOT NULL DEFAULT '',
    -- Of the file when it was read. Empty before that.
    stamp TEXT NOT NULL DEFAULT ''
) STRICT;
CREATE TABLE given (
    id INTEGER PRIMARY KEY,
    source INTEGER NOT NULL REFERENCES source(id) ON DELETE CASCADE,
    field TEXT NOT NULL COLLATE NOCASE,
    value TEXT NOT NULL COLLATE NOCASE,
    UNIQUE (source, field, value)
) STRICT;
CREATE TABLE given_photo (
    given INTEGER NOT NULL REFERENCES given(id) ON DELETE CASCADE,
    photo INTEGER NOT NULL REFERENCES photo(id) ON DELETE CASCADE,
    PRIMARY KEY (given, photo)
) STRICT, WITHOUT ROWID;
CREATE TABLE place (layout TEXT PRIMARY KEY, data BLOB NOT NULL) STRICT;
CREATE TABLE thing (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind INTEGER NOT NULL DEFAULT 1,
    -- Of values.
    field INTEGER REFERENCES field(id) ON DELETE CASCADE,
    -- Of values, and the words of searches. Groups are told by their conditions.
    name TEXT NOT NULL COLLATE NOCASE
, color INTEGER NOT NULL DEFAULT 0) STRICT;
CREATE TABLE link (
    kind INTEGER NOT NULL,
    source INTEGER NOT NULL REFERENCES thing(id) ON DELETE CASCADE,
    target INTEGER NOT NULL REFERENCES thing(id) ON DELETE CASCADE,
    PRIMARY KEY (kind, source, target)
) STRICT, WITHOUT ROWID;
CREATE TABLE condition (
    thing INTEGER NOT NULL REFERENCES thing(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    criterion TEXT NOT NULL,
    key INTEGER NOT NULL,
    target INTEGER REFERENCES thing(id) ON DELETE CASCADE,
    PRIMARY KEY (thing, position)
) STRICT, WITHOUT ROWID;
CREATE TABLE "member" (
             value INTEGER NOT NULL REFERENCES thing(id) ON DELETE CASCADE,
             photo INTEGER NOT NULL REFERENCES photo(id) ON DELETE CASCADE,
             PRIMARY KEY (value, photo)
         ) STRICT, WITHOUT ROWID;
CREATE TABLE clock (
    -- A later one counts more.
    id INTEGER PRIMARY KEY,
    device INTEGER NOT NULL REFERENCES device(id) ON DELETE CASCADE,
    -- In seconds since 1970, as the camera has them, without the last one.
    first INTEGER NOT NULL,
    last INTEGER NOT NULL,
    shift INTEGER NOT NULL
) STRICT;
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
CREATE TABLE edit (
    photo INTEGER PRIMARY KEY REFERENCES photo(id) ON DELETE CASCADE,
    -- See Edit::to_bytes.
    data BLOB NOT NULL
) STRICT;
CREATE TABLE import (
    -- Counted without gaps, because people see it.
    id INTEGER PRIMARY KEY,
    at INTEGER NOT NULL,
    came INTEGER NOT NULL,
    -- The first folder that photos of it are in, while it goes on.
    folder INTEGER,
    done INTEGER NOT NULL DEFAULT 0
, ended INTEGER) STRICT;
CREATE TABLE fact (
    photo INTEGER PRIMARY KEY REFERENCES photo(id) ON DELETE CASCADE,
    device INTEGER REFERENCES device(id),
    -- As the clock where it was taken showed it, in seconds since 1970.
    taken INTEGER
, lens INTEGER REFERENCES lens(id), latitude INTEGER, longitude INTEGER) STRICT;
CREATE TABLE pair (
    -- The first one has the lower number.
    a INTEGER NOT NULL REFERENCES photo(id) ON DELETE CASCADE,
    b INTEGER NOT NULL REFERENCES photo(id) ON DELETE CASCADE,
    -- In percent, as the search found it.
    likely INTEGER NOT NULL,
    -- What the user said, if anything: 1 for the same picture, 0 for different ones.
    same INTEGER,
    PRIMARY KEY (a, b)
) STRICT, WITHOUT ROWID;
CREATE TABLE lens (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE) STRICT;
CREATE TABLE note (
             photo INTEGER PRIMARY KEY REFERENCES photo(id) ON DELETE CASCADE,
             text TEXT NOT NULL
         ) STRICT;
CREATE TABLE caption (
             photo INTEGER PRIMARY KEY REFERENCES photo(id) ON DELETE CASCADE,
             text TEXT NOT NULL
         ) STRICT;
CREATE TABLE "merged" (
             id INTEGER PRIMARY KEY,
             target INTEGER NOT NULL REFERENCES thing(id) ON DELETE CASCADE,
             -- It was part of this one, which was merged later.
             within INTEGER,
             position INTEGER NOT NULL,
             name TEXT NOT NULL,
             color INTEGER NOT NULL,
             at INTEGER NOT NULL,
             -- One in each line, as `Thing::text` writes them.
             things TEXT NOT NULL,
             shared_things TEXT NOT NULL,
             -- What had it, each with the number of the value and whether only it had that.
             held TEXT NOT NULL
         ) STRICT;
CREATE TABLE "merged_photo" (
             merged INTEGER NOT NULL REFERENCES "merged"(id) ON DELETE CASCADE,
             photo INTEGER NOT NULL REFERENCES photo(id) ON DELETE CASCADE,
             -- The other group had it as well.
             shared INTEGER NOT NULL,
             PRIMARY KEY (merged, photo)
         ) STRICT, WITHOUT ROWID;
CREATE TABLE face (
             -- Not used again, because numbers in another file belong to it.
             id INTEGER PRIMARY KEY AUTOINCREMENT,
             photo INTEGER NOT NULL REFERENCES photo(id) ON DELETE CASCADE,
             x INTEGER NOT NULL,
             y INTEGER NOT NULL,
             width INTEGER NOT NULL,
             height INTEGER NOT NULL,
             sure INTEGER NOT NULL,
             -- What the user said. No reference, because people can be merged and separated.
             person INTEGER,
             ignored INTEGER NOT NULL DEFAULT 0
         ) STRICT;
CREATE TABLE face_not (
             face INTEGER NOT NULL REFERENCES face(id) ON DELETE CASCADE,
             person INTEGER NOT NULL,
             PRIMARY KEY (face, person)
         ) STRICT, WITHOUT ROWID;
CREATE TABLE face_seen (
             photo INTEGER PRIMARY KEY REFERENCES photo(id) ON DELETE CASCADE,
             source_key INTEGER NOT NULL
         ) STRICT;
CREATE TABLE origin (
             photo INTEGER PRIMARY KEY REFERENCES photo(id) ON DELETE CASCADE,
             path TEXT NOT NULL
         ) STRICT;
CREATE TABLE arrival (path TEXT PRIMARY KEY, origin TEXT NOT NULL) STRICT;
CREATE TABLE body (
             device INTEGER NOT NULL REFERENCES device(id) ON DELETE CASCADE,
             serial TEXT NOT NULL,
             value INTEGER NOT NULL REFERENCES thing(id) ON DELETE CASCADE,
             PRIMARY KEY (device, serial)
         ) STRICT;
CREATE TABLE badge (
             value INTEGER PRIMARY KEY,
             -- From 1.
             number INTEGER NOT NULL UNIQUE,
             -- That the user has chosen, from 1. 0 for the one that follows from the number.
             emblem INTEGER NOT NULL DEFAULT 0
         ) STRICT;
CREATE TABLE trip (
             value INTEGER PRIMARY KEY REFERENCES thing(id) ON DELETE CASCADE,
             -- 1 is a city, 2 a state, 3 a country. 0 if no places are guessed.
             finest INTEGER NOT NULL, asked INTEGER NOT NULL DEFAULT 0) STRICT;
CREATE TABLE trip_master (
             value INTEGER NOT NULL REFERENCES trip(value) ON DELETE CASCADE,
             -- The number of a device.
             device INTEGER NOT NULL,
             PRIMARY KEY (value, device)
         ) STRICT, WITHOUT ROWID;
INSERT INTO "folder" VALUES(1,'/photos',1,0,NULL,NULL,NULL);
INSERT INTO "device" VALUES(1,'Sony A7');
INSERT INTO "photo" VALUES(1,1,'a.jpg',NULL,NULL,NULL,NULL,NULL,1097,5,1700097000,1,NULL,NULL,1,600,400,-8941575250531082203,NULL,NULL,NULL,0,0,0,0,0,0,0,0,0,0,1,NULL);
INSERT INTO "photo" VALUES(2,1,'b.jpg',NULL,NULL,NULL,NULL,NULL,1098,5,1700098000,1,NULL,NULL,1,600,400,3669826719835772070,NULL,NULL,NULL,0,0,0,0,0,0,0,0,0,0,NULL,NULL);
INSERT INTO "photo" VALUES(3,1,'c.jpg',NULL,NULL,NULL,NULL,NULL,1099,5,1700099000,1,NULL,NULL,1,600,400,3535081241295041151,NULL,NULL,NULL,0,0,0,0,0,0,0,0,0,0,NULL,NULL);
INSERT INTO "photo" VALUES(4,1,'d.jpg',NULL,NULL,NULL,NULL,NULL,1100,5,1700100000,1,NULL,NULL,1,600,400,8092104752244413424,NULL,NULL,NULL,0,0,0,0,0,0,0,0,0,0,NULL,NULL);
INSERT INTO "photo" VALUES(5,1,'e.jpg',NULL,NULL,NULL,NULL,NULL,1101,5,1700101000,1,NULL,NULL,1,600,400,6864724638078914545,NULL,NULL,NULL,0,0,0,0,0,0,0,0,0,0,NULL,NULL);
INSERT INTO "photo" VALUES(6,1,'f.jpg',NULL,NULL,NULL,NULL,NULL,1102,5,1700102000,1,NULL,NULL,1,600,400,1029382534736217202,NULL,NULL,NULL,0,0,0,0,0,0,0,0,0,0,NULL,NULL);
INSERT INTO "photo" VALUES(7,1,'g.jpg',NULL,NULL,NULL,NULL,NULL,1103,5,1700103000,1,NULL,NULL,1,600,400,-1290632215054049637,NULL,NULL,NULL,0,0,0,1,0,0,0,0,0,0,NULL,NULL);
INSERT INTO "setting" VALUES('theme','Paper');
INSERT INTO "field" VALUES(1,'Group',0);
INSERT INTO "field" VALUES(2,'Rating',1);
INSERT INTO "field" VALUES(3,'Color',1);
INSERT INTO "field" VALUES(4,'Keyword',0);
INSERT INTO "field" VALUES(5,'Flag',1);
INSERT INTO "field" VALUES(6,'Status',1);
INSERT INTO "field" VALUES(7,'Device name',1);
INSERT INTO "field" VALUES(11,'Person',0);
INSERT INTO "field" VALUES(14,'Stars',0);
INSERT INTO "thing" VALUES(1,1,2,'★',0);
INSERT INTO "thing" VALUES(2,1,2,'★★',0);
INSERT INTO "thing" VALUES(3,1,2,'★★★',0);
INSERT INTO "thing" VALUES(4,1,2,'★★★★',0);
INSERT INTO "thing" VALUES(5,1,2,'★★★★★',0);
INSERT INTO "thing" VALUES(6,1,3,'Red',0);
INSERT INTO "thing" VALUES(7,1,3,'Yellow',0);
INSERT INTO "thing" VALUES(8,1,3,'Green',0);
INSERT INTO "thing" VALUES(9,1,3,'Blue',0);
INSERT INTO "thing" VALUES(10,1,3,'Purple',0);
INSERT INTO "thing" VALUES(11,1,5,'Picked',0);
INSERT INTO "thing" VALUES(12,1,5,'Rejected',0);
INSERT INTO "thing" VALUES(13,1,6,'To edit',0);
INSERT INTO "thing" VALUES(14,1,6,'Done',0);
INSERT INTO "thing" VALUES(15,1,6,'Printed',0);
INSERT INTO "thing" VALUES(16,1,7,'Sony A7 #123',0);
INSERT INTO "thing" VALUES(17,1,1,'Magfest',3);
INSERT INTO "thing" VALUES(18,1,1,'Anime Boston',0);
INSERT INTO "thing" VALUES(19,1,1,'Beach',0);
INSERT INTO "thing" VALUES(20,1,11,'Anna',0);
INSERT INTO "thing" VALUES(21,1,11,'Bob',0);
INSERT INTO "thing" VALUES(22,1,4,'Sunset',0);
INSERT INTO "thing" VALUES(23,1,14,'5',0);
INSERT INTO "thing" VALUES(25,1,1,'Conventions',0);
INSERT INTO "thing" VALUES(29,1,1,'Best',0);
INSERT INTO "thing" VALUES(36,2,NULL,'',0);
INSERT INTO "thing" VALUES(37,2,NULL,'',0);
INSERT INTO "thing" VALUES(38,3,NULL,'stars:5 beach',0);
INSERT INTO "link" VALUES(1,36,25);
INSERT INTO "link" VALUES(1,37,25);
INSERT INTO "link" VALUES(1,38,29);
INSERT INTO "condition" VALUES(36,0,'field:1',17,17);
INSERT INTO "condition" VALUES(37,0,'field:1',18,18);
INSERT INTO "member" VALUES(16,1);
INSERT INTO "member" VALUES(17,1);
INSERT INTO "member" VALUES(20,1);
INSERT INTO "member" VALUES(22,1);
INSERT INTO "member" VALUES(23,1);
INSERT INTO "member" VALUES(11,2);
INSERT INTO "member" VALUES(17,2);
INSERT INTO "member" VALUES(21,2);
INSERT INTO "member" VALUES(18,3);
INSERT INTO "member" VALUES(20,3);
INSERT INTO "member" VALUES(19,4);
INSERT INTO "member" VALUES(20,4);
INSERT INTO "member" VALUES(19,5);
INSERT INTO "member" VALUES(19,6);
INSERT INTO "member" VALUES(22,6);
INSERT INTO "layout" VALUES(1,'day',0);
INSERT INTO "slot" VALUES(1,2,0,7);
INSERT INTO "edit" VALUES(3,X'010100000A00140060EA60EA0000000000000000');
INSERT INTO "import" VALUES(1,1700000500,2,NULL,1,1700000900);
INSERT INTO "fact" VALUES(4,NULL,NULL,NULL,41900000,12500000);
INSERT INTO "lens" VALUES(1,'Old 50mm');
INSERT INTO "note" VALUES(5,'A note');
INSERT INTO "merged" VALUES(31,19,NULL,0,'Party',0,1798678403,'','','');
INSERT INTO "merged" VALUES(35,20,NULL,0,'Annie',0,1798678403,'','','');
INSERT INTO "merged_photo" VALUES(31,5,1);
INSERT INTO "merged_photo" VALUES(31,6,0);
INSERT INTO "merged_photo" VALUES(35,3,0);
INSERT INTO "face" VALUES(1,1,1,1,2,3,90,20,0);
INSERT INTO "face" VALUES(2,1,2,1,2,3,90,NULL,0);
INSERT INTO "face" VALUES(3,3,3,1,2,3,90,35,0);
INSERT INTO "face_not" VALUES(2,21);
INSERT INTO "face_seen" VALUES(1,-8941575250531082203);
INSERT INTO "face_seen" VALUES(3,3535081241295041151);
INSERT INTO "origin" VALUES(5,'/card/DCIM');
INSERT INTO "body" VALUES(1,'123',16);
INSERT INTO "badge" VALUES(17,1,5);
INSERT INTO "badge" VALUES(18,2,0);
INSERT INTO "badge" VALUES(19,3,0);
INSERT INTO "badge" VALUES(25,4,0);
INSERT INTO "badge" VALUES(29,5,0);
INSERT INTO "badge" VALUES(31,6,0);
INSERT INTO "trip" VALUES(18,2,5);
INSERT INTO "trip_master" VALUES(18,1);
INSERT INTO "trip_master" VALUES(18,2);
CREATE INDEX photo_size ON photo(file_size) WHERE hash IS NOT NULL;
CREATE INDEX photo_raw ON photo(raw_size) WHERE raw_hash IS NOT NULL;
CREATE INDEX given_photo_photo ON given_photo(photo);
CREATE UNIQUE INDEX thing_value ON thing(field, name) WHERE kind = 1;
CREATE INDEX thing_kind ON thing(kind) WHERE kind != 1;
CREATE INDEX link_target ON link(target);
CREATE INDEX condition_target ON condition(target) WHERE target IS NOT NULL;
CREATE INDEX member_photo ON member(photo);
CREATE TRIGGER condition_gone AFTER DELETE ON condition BEGIN
    DELETE FROM thing WHERE id = old.thing;
END;
CREATE TRIGGER photo_slots AFTER DELETE ON photo BEGIN
    DELETE FROM slot WHERE layout IN (SELECT id FROM layout) AND photo = OLD.id;
END;
CREATE INDEX pair_b ON pair(b);
CREATE INDEX merged_target ON merged(target);
CREATE INDEX merged_photo_photo ON merged_photo(photo);
CREATE INDEX face_photo ON face(photo);
CREATE TRIGGER badge_new AFTER INSERT ON thing WHEN new.kind = 1 AND new.field = 1 BEGIN
             INSERT INTO badge (value, number)
                 SELECT new.id, (SELECT COALESCE(MAX(number), 0) + 1 FROM badge)
                 WHERE NOT EXISTS (SELECT 1 FROM badge WHERE value = new.id);
         END;
PRAGMA user_version = 36;
COMMIT;
