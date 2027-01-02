//! New versions of the program.

use crate::{disk, Error, Online, Wanted};
use memories_faults::whole;
use memories_log::{info, warn};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// Largest program, unpacked.
const MOST_BYTES: u64 = 512 * 1024 * 1024;

/// Which versions the user wants to hear of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Track {
    /// Tested, and meant for everybody.
    #[default]
    Release,
    /// Also those on the way to the next release, which are not tested.
    Beta,
    /// Also each build of a change. GitHub keeps them for a week.
    Alpha,
}

impl Track {
    pub const ALL: [Self; 3] = [Self::Release, Self::Beta, Self::Alpha];

    pub fn name(self) -> &'static str {
        match self {
            Self::Release => "Release",
            Self::Beta => "Beta",
            Self::Alpha => "Alpha",
        }
    }
}

/// What came out of looking for a newer version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Looked {
    New(Release),
    /// This one is the latest.
    Nothing,
    /// The same, and GitHub has no alpha builds any more.
    NoAlphas,
}

/// A newer version, for this kind of computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// Such as `0.2.5`.
    pub version: String,
    /// `None` if this kind cannot replace itself, or its file is not there yet.
    pub file: Option<Packed>,
    /// What the browser has to open instead: on iOS no program can install itself, and GitHub
    /// gives alpha builds only to those who are signed in.
    pub page: Option<String>,
}

impl Release {
    pub fn is_alpha(&self) -> bool {
        self.version.contains('-')
    }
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
    } else if cfg!(target_os = "android") {
        Some("memories-android.apk")
    } else {
        None
    }
}

/// What the builds for this kind of computer are called.
fn kind() -> Option<&'static str> {
    if cfg!(target_os = "android") {
        return Some("android");
    }
    let name = file_name()?.trim_start_matches("update-");
    Some(name.trim_end_matches(".gz"))
}

/// An alpha build such as `0.4.2-57` is on the way to `0.4.2`, so that one comes after it.
fn numbers(version: &str) -> Option<([u32; 3], u32)> {
    let (version, build) = match version.split_once('-') {
        Some((version, build)) => (version, build.parse().ok()?),
        None => (version, u32::MAX),
    };
    let mut parts = version.split('.').map(|part| part.parse().ok());
    let out = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some((out, build))
}

/// The alpha builds in GitHub's list of what its builds have made, for one kind of computer:
/// their versions, and the numbers of the runs that made them.
fn alphas(list: &str, kind: &str) -> Vec<(String, u64)> {
    let list: String = list.split_ascii_whitespace().collect();
    let end = format!("-{kind}");
    let alpha = |about: &str| {
        let number = |name: &str| {
            let (_, value) = about.split_once(name)?;
            let digits = value.split(|c: char| !c.is_ascii_digit()).next()?;
            digits.parse::<u64>().ok()
        };
        let (name, _) = about.split_once('"')?;
        let version = name.strip_suffix(&end)?;
        numbers(version)?;
        let (_, expired) = about.split_once("\"expired\":")?;
        // Anybody can suggest a change from a copy of their own, which is built as well.
        let ours = number("\"repository_id\":")? == number("\"head_repository_id\":")?;
        let run = number("\"workflow_run\":{\"id\":")?;
        (ours && expired.starts_with("false")).then(|| (version.to_owned(), run))
    };
    let all = list.split("\"name\":\"memories-alpha-").skip(1);
    all.filter_map(alpha).collect()
}

/// Whether a version is newer than this one. Those that are neither releases nor alpha builds,
/// such as `0.2.5-dev.7`, are never replaced.
pub fn is_newer(version: &str, this: &str) -> bool {
    match (numbers(version), numbers(this)) {
        (Some(version), Some(this)) => version > this,
        _ => false,
    }
}

impl Online {
    /// The latest version of a track, if it is newer than this one.
    pub fn newer(&self, this: &str, track: Track) -> Result<Looked, Error> {
        let latest = match track {
            Track::Release => self.latest_release()?,
            // Each release comes after its betas.
            Track::Beta | Track::Alpha => self.latest_beta()?,
        };
        let mut none = Looked::Nothing;
        if let Some(kind) = kind().filter(|_| track == Track::Alpha) {
            let list = format!("{}/actions/artifacts?per_page=100", self.api);
            let all = alphas(&self.beginning(&list, 1 << 20)?, kind);
            if all.is_empty() {
                none = Looked::NoAlphas;
            }
            let last = all.into_iter().max_by_key(|(version, _)| numbers(version));
            let last = last.filter(|(version, _)| {
                is_newer(version, this)
                    && latest
                        .as_ref()
                        .is_none_or(|latest| is_newer(version, latest))
            });
            if let Some((version, run)) = last {
                return Ok(Looked::New(Release {
                    version,
                    file: None,
                    page: Some(format!("{}/actions/runs/{run}#artifacts", self.home)),
                }));
            }
        }
        match latest.filter(|version| is_newer(version, this)) {
            Some(version) => self.release(&version).map(Looked::New),
            None => Ok(none),
        }
    }

    fn latest_release(&self) -> Result<Option<String>, Error> {
        // It forwards to the page of the latest, whose address has its name.
        let answer = self.ask(&format!("{}/releases/latest", self.home))?;
        let place = Self::forwarded(&answer).ok_or(Error::NotThere)?;
        Ok(place
            .rsplit_once("/tag/v")
            .map(|(_, version)| version.to_owned()))
    }

    /// The latest of all betas and releases.
    fn latest_beta(&self) -> Result<Option<String>, Error> {
        let list = self.text("releases.atom")?;
        // Quotes in what was written about a release look different.
        let link = format!("href=\"{}/releases/tag/v", self.home);
        let all = list.split(link.as_str()).skip(1);
        let all = all.filter_map(|rest| rest.split_once('"').map(|(version, _)| version));
        let all = all.filter(|version| numbers(version).is_some());
        Ok(all
            .max_by_key(|version| numbers(version))
            .map(str::to_owned))
    }

    fn release(&self, version: &str) -> Result<Release, Error> {
        let file = match file_name() {
            Some(name) => self.packed(version, name)?,
            None => None,
        };
        // Versions up to 0.4 say nothing about the file for Android.
        let phone = cfg!(any(target_os = "android", target_os = "ios"));
        let page =
            (phone && file.is_none()).then(|| format!("{}/releases/tag/v{version}", self.home));
        Ok(Release {
            version: version.to_owned(),
            file,
            page,
        })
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
    /// one is used from the next start on. On Android `program` is where the package is put, and
    /// the system does the rest.
    pub fn install(
        &self,
        packed: &Packed,
        program: &Path,
        installed: &Installed,
        progress: &mut dyn FnMut(u64) -> bool,
    ) -> Result<(), Error> {
        let wanted = Wanted {
            hash: &packed.hash,
            bytes: packed.bytes,
        };
        if cfg!(target_os = "android") {
            return self.file(&packed.path, wanted, program, progress);
        }
        let [new, fetched] = ["new", "gz"].map(|ending| beside(program, ending));
        // Before anything is fetched: can it be replaced at all?
        std::fs::File::create(&new).map_err(disk)?;
        let done = self
            .file(&packed.path, wanted, &fetched, progress)
            .and_then(|()| unpack(&fetched, &new))
            // Before it has its place: without this note, nothing would lead back.
            .and_then(|()| installed.write(program))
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

/// Starts in a row that may fail before the version before takes over again.
const TRIES: u32 = 2;
/// Beside the program, until the new version has shown that it works.
const INSTALLED: &str = "installed";
/// The version that did not work, which is not offered again.
const REFUSED: &str = "refused";

/// What is noted when a version is installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    /// The version before, whose file is still there.
    pub before: String,
    pub version: String,
    /// The newest format of a library that the version before can open.
    pub format: i64,
    /// Starts of the new one that did not get far enough.
    begun: u32,
}

impl Installed {
    pub fn new(before: &str, version: &str, format: i64) -> Self {
        Self {
            before: before.into(),
            version: version.into(),
            format,
            begun: 0,
        }
    }

    fn read(program: &Path) -> Option<Self> {
        let text = std::fs::read_to_string(beside(program, INSTALLED)).ok()?;
        let mut lines = text.lines();
        let mut next = || lines.next();
        Some(Self {
            before: next()?.into(),
            version: next()?.into(),
            format: next()?.parse().ok()?,
            begun: next()?.parse().ok()?,
        })
    }

    fn write(&self, program: &Path) -> Result<(), Error> {
        let Self {
            before,
            version,
            format,
            begun,
        } = self;
        let text = format!("{before}\n{version}\n{format}\n{begun}\n");
        whole::replace(&beside(program, INSTALLED), text.as_bytes()).map_err(disk)
    }
}

/// At the start, once the library is ours: removes what is not needed any more, and counts this
/// start of a version that is new. Gives it back if that has failed too often. The caller puts
/// the library back if it has to, and calls [`go_back`].
pub fn begin(program: &Path, this: &str) -> Option<Installed> {
    for ending in ["new", "gz", "bad"] {
        let _ = std::fs::remove_file(beside(program, ending));
    }
    let noted = Installed::read(program).filter(|noted| noted.version == this);
    let Some(mut noted) = noted else {
        remove_old(program);
        return None;
    };
    if noted.begun >= TRIES && beside(program, "old").is_file() {
        return Some(noted);
    }
    noted.begun += 1;
    if let Err(error) = noted.write(program) {
        warn!("a new version that does not work would not be noticed: {error}");
    }
    None
}

fn remove_old(program: &Path) {
    let _ = std::fs::remove_file(beside(program, "old"));
    let _ = std::fs::remove_file(beside(program, INSTALLED));
}

/// This version has shown the library, so the one before can go. With `false` it ended in order
/// before that, which says nothing.
pub fn passed(program: &Path, shown: bool) {
    match Installed::read(program) {
        Some(_) if shown => remove_old(program),
        Some(mut noted) => {
            noted.begun = 0;
            let _ = noted.write(program);
        }
        None => {}
    }
}

/// Puts the version before in the place of this one, which runs. It is used from the next start
/// on.
pub fn go_back(program: &Path, noted: &Installed) -> Result<(), Error> {
    let [old, bad] = ["old", "bad"].map(|ending| beside(program, ending));
    std::fs::rename(program, &bad).map_err(disk)?;
    if let Err(error) = std::fs::rename(&old, program) {
        let _ = std::fs::rename(&bad, program);
        return Err(disk(error));
    }
    whole::sync_folder(program);
    let text = format!("{}\nnew\n", noted.version);
    let _ = whole::replace(&beside(program, REFUSED), text.as_bytes());
    let _ = std::fs::remove_file(beside(program, INSTALLED));
    Ok(())
}

/// The version that did not work, and whether the user has not heard of it yet. From then on
/// they have.
pub fn refused(program: &Path) -> Option<(String, bool)> {
    let file = beside(program, REFUSED);
    let text = std::fs::read_to_string(&file).ok()?;
    let mut lines = text.lines();
    let version = lines.next()?.to_owned();
    let new = lines.next() == Some("new");
    if new {
        let _ = whole::replace(&file, format!("{version}\n").as_bytes());
    }
    Some((version, new))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_that_does_not_start_gives_its_place_back() {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("memories.exe");
        let write = |path: &Path, text: &str| whole::replace(path, text.as_bytes()).unwrap();
        let text = || std::fs::read_to_string(&program).unwrap();
        let install = || {
            write(&program, "old");
            write(&beside(&program, "new"), "new");
            replace(&program, &beside(&program, "new")).unwrap();
            Installed::new("1.0.0", "1.0.1", 7).write(&program).unwrap();
            assert_eq!(text(), "new");
        };
        install();
        assert!(begin(&program, "1.0.1").is_none());
        // It ended in order, but before the library showed.
        passed(&program, false);
        for _ in 0..TRIES {
            assert!(begin(&program, "1.0.1").is_none());
        }
        let noted = begin(&program, "1.0.1").unwrap();
        assert_eq!((noted.format, noted.before.as_str()), (7, "1.0.0"));
        go_back(&program, &noted).unwrap();
        assert_eq!(text(), "old");
        assert!(begin(&program, "1.0.0").is_none());
        assert_eq!(refused(&program), Some(("1.0.1".into(), true)));
        assert_eq!(refused(&program), Some(("1.0.1".into(), false)));
        // One that works takes the place for good.
        install();
        begin(&program, "1.0.1");
        passed(&program, true);
        for _ in 0..=TRIES {
            assert!(begin(&program, "1.0.1").is_none());
        }
        assert!(text() == "new" && !beside(&program, "old").exists());
    }

    #[test]
    fn versions_are_compared_by_their_numbers() {
        assert!(is_newer("0.2.10", "0.2.9"));
        assert!(is_newer("1.0.0", "0.9.99"));
        // An alpha build is on the way to the next beta.
        assert!(is_newer("0.4.2-9", "0.4.1"));
        assert!(is_newer("0.4.2-10", "0.4.2-9"));
        assert!(is_newer("0.4.2", "0.4.2-10"));
        assert!(!is_newer("0.4.1", "0.4.2-10"));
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
