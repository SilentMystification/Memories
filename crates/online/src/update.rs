//! New versions of the program.

use crate::{disk, Error, Online, Wanted};
use memories_log::info;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Largest program, unpacked.
const MOST_BYTES: u64 = 512 * 1024 * 1024;

/// A newer version, for this kind of computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// Such as `0.2.5`.
    pub version: String,
    /// `None` if this kind cannot replace itself, or its file is not there yet.
    pub file: Option<Packed>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Packed {
    path: String,
    hash: String,
    pub bytes: u64,
}

/// Its file in a release.
fn file_name() -> Option<&'static str> {
    if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        Some("update-windows-x64.gz")
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some("update-linux-x64.gz")
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some("update-macos-arm64.gz")
    } else {
        None
    }
}

fn numbers(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.split('.').map(|part| part.parse().ok());
    let out = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(out)
}

/// Whether a version is newer than this one. Those that are no releases, such as
/// `0.2.5-dev.7`, are never replaced.
pub fn is_newer(version: &str, this: &str) -> bool {
    match (numbers(version), numbers(this)) {
        (Some(version), Some(this)) => version > this,
        _ => false,
    }
}

impl Online {
    /// The latest release, if it is newer than this version.
    pub fn newer(&self, this: &str) -> Result<Option<Release>, Error> {
        // It forwards to the page of the latest, whose address has its name.
        let answer = self.ask(&format!("{}/releases/latest", self.home))?;
        let place = Self::forwarded(&answer).ok_or(Error::NotThere)?;
        let version = place.rsplit_once("/tag/v").map(|(_, version)| version);
        let Some(version) = version.filter(|version| is_newer(version, this)) else {
            return Ok(None);
        };
        let file = match file_name() {
            Some(name) => self.packed(version, name)?,
            None => None,
        };
        Ok(Some(Release {
            version: version.to_owned(),
            file,
        }))
    }

    fn packed(&self, version: &str, name: &str) -> Result<Option<Packed>, Error> {
        let path = format!("releases/download/v{version}/{name}");
        let text = match self.text(&format!("{path}.txt")) {
            Ok(text) => text,
            // Builds for macOS often come later.
            Err(Error::NotThere) => return Ok(None),
            Err(error) => return Err(error),
        };
        let mut parts = text.split_whitespace();
        let hash = parts
            .next()
            .filter(|hash| hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()));
        let bytes = parts.next().and_then(|bytes| bytes.parse().ok());
        let bytes = bytes.filter(|bytes| (1..=MOST_BYTES).contains(bytes));
        match (hash, bytes) {
            (Some(hash), Some(bytes)) => Ok(Some(Packed {
                path,
                hash: hash.to_owned(),
                bytes,
            })),
            _ => Err(Error::Refused("nobody knows what it should be".into())),
        }
    }

    /// Fetches a version and puts it in the place of `program`, which can be running. The new
    /// one is used from the next start on.
    pub fn install(
        &self,
        packed: &Packed,
        program: &Path,
        progress: &mut dyn FnMut(u64) -> bool,
    ) -> Result<(), Error> {
        let [new, fetched] = ["new", "gz"].map(|ending| beside(program, ending));
        // Before anything is fetched: can it be replaced at all?
        std::fs::File::create(&new).map_err(disk)?;
        let wanted = Wanted {
            hash: &packed.hash,
            bytes: packed.bytes,
        };
        let done = self
            .file(&packed.path, wanted, &fetched, progress)
            .and_then(|()| unpack(&fetched, &new))
            .and_then(|()| replace(program, &new));
        let _ = std::fs::remove_file(&fetched);
        let _ = std::fs::remove_file(&new);
        done
    }
}

/// `memories.exe` becomes `memories.exe.old`.
fn beside(program: &Path, ending: &str) -> PathBuf {
    let mut name = program.file_name().unwrap_or_default().to_owned();
    name.push(".");
    name.push(ending);
    program.with_file_name(name)
}

fn unpack(from: &Path, to: &Path) -> Result<(), Error> {
    let packed = std::fs::File::open(from).map_err(disk)?;
    let mut all = flate2::read::GzDecoder::new(packed).take(MOST_BYTES);
    let mut file = std::fs::File::create(to).map_err(disk)?;
    std::io::copy(&mut all, &mut file).map_err(disk)?;
    file.flush().map_err(disk)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let all = std::fs::Permissions::from_mode(0o755);
        file.set_permissions(all).map_err(disk)?;
    }
    file.sync_all().map_err(disk)
}

/// A program that runs can be renamed on every system, but not overwritten on Windows.
fn replace(program: &Path, new: &Path) -> Result<(), Error> {
    let old = beside(program, "old");
    let _ = std::fs::remove_file(&old);
    std::fs::rename(program, &old).map_err(disk)?;
    if let Err(error) = std::fs::rename(new, program) {
        // As if nothing had happened.
        let _ = std::fs::rename(&old, program);
        return Err(disk(error));
    }
    info!("a new version was installed");
    Ok(())
}

/// At the start: the version before is not needed any more. Only files that [`Online::install`]
/// makes beside the program.
pub fn clear_up(program: &Path) {
    for ending in ["old", "new", "gz"] {
        let _ = std::fs::remove_file(beside(program, ending));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_compared_by_their_numbers() {
        assert!(is_newer("0.2.10", "0.2.9"));
        assert!(is_newer("1.0.0", "0.9.99"));
        for (version, this) in [
            ("0.2.3", "0.2.3"),
            ("0.2.3", "0.2.4"),
            ("0.2.9", "0.2.3-dev.7"),
            ("0.2", "0.1.0"),
            ("0.2.3.4", "0.1.0"),
            ("latest", "0.1.0"),
            ("", ""),
        ] {
            assert!(!is_newer(version, this), "{version} {this}");
        }
    }
}
