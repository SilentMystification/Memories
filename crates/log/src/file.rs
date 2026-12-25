//! `log.txt`, and the one before it.

use crate::FACTS;
use std::fs::File;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::PoisonError;

/// Then a new file begins, so there are never more than two of this size.
const LARGEST: u64 = 20 << 20;

pub struct LogFile {
    path: PathBuf,
    file: Option<File>,
    length: u64,
    largest: u64,
}

impl LogFile {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            file: None,
            length: 0,
            largest: LARGEST,
        }
    }

    /// Nobody could be told about errors here, so there is no result.
    pub fn write(&mut self, lines: &str) {
        if self.length >= self.largest {
            self.file = None;
        }
        if self.file.is_none() {
            self.open();
        }
        if let Some(file) = &mut self.file {
            if file.write_all(lines.as_bytes()).is_err() {
                // The disk may be full or gone. Not again for each line.
                self.length = 0;
            }
            self.length += lines.len() as u64;
        }
    }

    /// The last start may be the one that matters, so its file is kept.
    fn open(&mut self) {
        self.length = 0;
        let _ = self.path.parent().map(std::fs::create_dir_all);
        if self.path.exists() {
            let _ = std::fs::rename(&self.path, self.path.with_file_name("log-before.txt"));
        }
        self.file = File::create(&self.path).ok();
        if let Some(file) = &mut self.file {
            let facts = FACTS.lock().unwrap_or_else(PoisonError::into_inner);
            for fact in facts.iter() {
                let _ = writeln!(file, "{fact}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_one_before_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        // The folder does not exist before the first start.
        let path = dir.path().join("new").join("log.txt");
        let read = |name: &str| std::fs::read_to_string(path.with_file_name(name)).unwrap();
        LogFile::new(path.clone()).write("first\n");
        let mut log = LogFile::new(path.clone());
        log.write("second\n");
        assert!(read("log.txt").ends_with("second\n"));
        assert!(read("log-before.txt").ends_with("first\n"));
        // Neither can grow without an end.
        log.largest = 10;
        log.write("third\n");
        log.write("fourth\n");
        assert!(read("log-before.txt").ends_with("second\nthird\n"));
        assert!(read("log.txt").ends_with("fourth\n"));
        assert_eq!(
            std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
            2
        );
    }
}
