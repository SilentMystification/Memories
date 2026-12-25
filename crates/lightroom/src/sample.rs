//! Makes catalogs for tests, with the tables and columns that are read.

use rusqlite::{params, Connection};
use std::path::Path;

pub struct Sample(Connection);

const TABLES: &str = "
CREATE TABLE AgLibraryRootFolder (id_local INTEGER PRIMARY KEY, id_global, absolutePath,
    name, relativePathFromCatalog);
CREATE TABLE AgLibraryFolder (id_local INTEGER PRIMARY KEY, id_global, pathFromRoot, rootFolder);
CREATE TABLE AgLibraryFile (id_local INTEGER PRIMARY KEY, id_global, baseName, extension,
    folder, sidecarExtensions);
CREATE TABLE Adobe_images (id_local INTEGER PRIMARY KEY, id_global, rootFile, masterImage,
    copyName, rating, colorLabels DEFAULT '', pick DEFAULT 0, captureTime);
CREATE TABLE AgLibraryKeyword (id_local INTEGER PRIMARY KEY, id_global, name, lc_name, parent,
    includeParents DEFAULT 1);
CREATE TABLE AgLibraryKeywordImage (id_local INTEGER PRIMARY KEY, image, tag);
CREATE TABLE AgLibraryCollection (id_local INTEGER PRIMARY KEY, creationId, name, parent,
    systemOnly DEFAULT '');
CREATE TABLE AgLibraryCollectionImage (id_local INTEGER PRIMARY KEY, collection, image, pick);
";

impl Sample {
    /// Opens it again if it is there.
    pub fn new(path: &Path) -> Self {
        let new = !path.exists();
        let db = Connection::open(path).unwrap();
        if new {
            db.execute_batch(TABLES).unwrap();
        }
        Self(db)
    }

    pub fn root(&self, id: i64, path: &str, beside: Option<&str>) {
        let sql =
            "INSERT INTO AgLibraryRootFolder (id_local, absolutePath, relativePathFromCatalog)
                   VALUES (?1, ?2, ?3)";
        self.0.execute(sql, params![id, path, beside]).unwrap();
    }

    /// `values` as in an SQL update, for example `rating = 3`.
    pub fn photo(&self, id: i64, root: i64, folder: &str, name: &str, end: &str, values: &str) {
        let db = &self.0;
        let sql = "INSERT INTO AgLibraryFolder (id_local, pathFromRoot, rootFolder)
                   VALUES (?1, ?2, ?3)";
        db.execute(sql, params![id, folder, root]).unwrap();
        let sql = "INSERT INTO AgLibraryFile (id_local, baseName, extension, folder)
                   VALUES (?1, ?2, ?3, ?1)";
        db.execute(sql, params![id, name, end]).unwrap();
        let sql = "INSERT INTO Adobe_images (id_local, rootFile) VALUES (?1, ?1)";
        db.execute(sql, [id]).unwrap();
        self.set(id, values);
    }

    pub fn set(&self, id: i64, values: &str) {
        let sql = format!("UPDATE Adobe_images SET {values} WHERE id_local = ?1");
        self.0.execute(&sql, [id]).unwrap();
    }

    pub fn copy_of(&self, photo: i64, id: i64, values: &str) {
        let sql = "INSERT INTO Adobe_images (id_local, rootFile, masterImage) VALUES (?1, ?2, ?2)";
        self.0.execute(sql, params![id, photo]).unwrap();
        self.set(id, values);
    }

    pub fn keyword(&self, id: i64, name: Option<&str>, parent: Option<i64>) {
        let sql = "INSERT INTO AgLibraryKeyword (id_local, name, parent) VALUES (?1, ?2, ?3)";
        self.0.execute(sql, params![id, name, parent]).unwrap();
    }

    pub fn has_keyword(&self, photo: i64, keyword: i64) {
        let sql = "INSERT INTO AgLibraryKeywordImage (image, tag) VALUES (?1, ?2)";
        self.0.execute(sql, params![photo, keyword]).unwrap();
    }

    pub fn loses_keyword(&self, photo: i64, keyword: i64) {
        let sql = "DELETE FROM AgLibraryKeywordImage WHERE image = ?1 AND tag = ?2";
        self.0.execute(sql, params![photo, keyword]).unwrap();
    }

    /// `kind` is `group`, `collection` or `smart_collection`.
    pub fn collection(&self, id: i64, name: &str, parent: Option<i64>, kind: &str) {
        let sql = "INSERT INTO AgLibraryCollection (id_local, name, parent, creationId)
                   VALUES (?1, ?2, ?3, 'com.adobe.ag.library.' || ?4)";
        self.0
            .execute(sql, params![id, name, parent, kind])
            .unwrap();
    }

    pub fn has_photo(&self, collection: i64, photo: i64) {
        let sql = "INSERT INTO AgLibraryCollectionImage (collection, image) VALUES (?1, ?2)";
        self.0.execute(sql, params![collection, photo]).unwrap();
    }

    pub fn write_ahead(&self) {
        self.0.pragma_update(None, "journal_mode", "WAL").unwrap();
    }
}
