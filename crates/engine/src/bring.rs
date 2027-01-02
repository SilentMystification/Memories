//! Adds files and folders that the user has dropped onto the app or chosen.
//!
//! Besides `prune.rs`, which moves duplicates to the recycle bin, this is the only part
//! of Memories that can take a photo away from where it was. It does so only if the user
//! has just asked for exactly that, and by these rules:
//!
//! - Nothing is ever replaced. If a name is taken, the camera is added to it, or a number.
//! - An original is removed only after its copy was read back and is the same, or
//!   if both names lead to the same file on the disk.
//! - A photo that is in the library folder already, under whatever name, is not put
//!   there again. That counts as its copy, after it was compared like one.
//! - Files that are not photos stay where they are, except the settings that other
//!   programs keep beside a photo under the same name.

use crate::gather::is_one_file;
use crate::onthisday::civil;
use crate::whole::{alone, name_copy};
use memories_ingest::is_photo;
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// What to do with photos that the user adds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bring {
    /// Show them where they are.
    Reference,
    /// Into the folder of the library.
    Copy,
    /// From a camera or a memory card. As [`Bring::Copy`], but without what came from the same
    /// one before, also if it is not in the library any more.
    Camera,
    /// The same as copying, and remove the originals.
    Move,
    /// Everything that is shown moves, also files that are the same as another one: only
    /// the user decides that a copy can go.
    Gather,
}

impl Bring {
    /// The originals go once their copies were compared.
    pub(crate) fn removes(self) -> bool {
        matches!(self, Self::Move | Self::Gather)
    }
}

/// Folders for what comes from cameras, and for single files. Folders that the user adds keep
/// their names and everything inside its place, because these say more than a date.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImportFolders {
    /// 2026/2026-12-27
    #[default]
    Date,
    /// 2026/2026-12-27/Canon-EOS-R5
    DateCamera,
    /// Canon-EOS-R5/2026/2026-12-27
    CameraDate,
    /// Those of the camera, and none for single files.
    Same,
}

impl ImportFolders {
    pub const ALL: [Self; 4] = [Self::Date, Self::DateCamera, Self::CameraDate, Self::Same];

    /// What it is and an example, for the user.
    pub fn texts(self) -> [&'static str; 2] {
        match self {
            Self::Date => ["By date", "2026/2026-12-27"],
            Self::DateCamera => ["By date and camera", "2026/2026-12-27/Canon-EOS-R5"],
            Self::CameraDate => ["By camera and date", "Canon-EOS-R5/2026/2026-12-27"],
            Self::Same => ["As they are on the camera", "DCIM/100CANON"],
        }
    }

    /// For the catalog.
    pub fn name(self) -> &'static str {
        match self {
            Self::Date => "date",
            Self::DateCamera => "date-camera",
            Self::CameraDate => "camera-date",
            Self::Same => "same",
        }
    }

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|own| own.name() == name)
    }

    /// The folders for a photo that was taken on this day since 1970, inside of the library.
    fn path(self, day: i64, camera: Option<&str>) -> PathBuf {
        let (year, month, day) = civil(day);
        let date = PathBuf::from(format!("{year:04}/{year:04}-{month:02}-{day:02}"));
        let camera = || folder_name(camera.unwrap_or_default());
        match self {
            Self::Same => PathBuf::new(),
            Self::Date => date,
            Self::DateCamera => date.join(camera()),
            Self::CameraDate => Path::new(&camera()).join(date),
        }
    }
}

/// A name without spaces that every system allows for a file or a folder. What a file says about its camera can be
/// anything.
fn folder_name(camera: &str) -> String {
    let allowed = |c: char| !c.is_control() && !"/\\:*?\"<>|".contains(c);
    let name: String = camera.chars().filter(|c| allowed(*c)).take(60).collect();
    match name.trim_matches(|c: char| c == '.' || c.is_whitespace()) {
        "" => "Unknown-camera".into(),
        name => name.split_whitespace().collect::<Vec<_>>().join("-"),
    }
}

/// How copying or moving went.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Brought {
    /// Photos that are new in the folder.
    pub photos: usize,
    /// Photos that were there already.
    pub known: usize,
    /// Photos that could not be copied. Their originals are untouched.
    pub failed: usize,
    /// Files that are not photos, and stay where they are.
    pub others: usize,
    /// Why the first photo failed.
    pub error: Option<String>,
}

impl Brought {
    /// These were copied by an earlier attempt that did not get to its end. They were found
    /// again now, but the user has not heard of them yet: they are new.
    pub(crate) fn were_half(&mut self, half: usize) {
        let half = half.min(self.known);
        self.known -= half;
        self.photos += half;
    }

    pub(crate) fn add(&mut self, other: Self) {
        self.photos += other.photos;
        self.known += other.known;
        self.failed += other.failed;
        self.others += other.others;
        self.error = self.error.take().or(other.error);
    }
}

/// Files of one shot, which keep a common name: a photo, its RAW file, and
/// settings of other programs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Shot {
    files: Vec<PathBuf>,
    /// Where they go.
    directory: PathBuf,
    /// Around that. It has to be there, and only folders inside of it are made.
    into: PathBuf,
    /// Instead of that, they get folders of this kind in this one.
    sorted: Option<(ImportFolders, PathBuf)>,
    /// Common beginning of the names.
    stem: String,
    /// Files that seem to be the same shot once more, from another folder.
    twins: Vec<Shot>,
}

impl Shot {
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// The same with the folder where it goes. That is known only once its files were read.
    pub fn placed(&self) -> Self {
        let mut out = self.clone();
        if let Some((folders, into)) = out.sorted.take() {
            out.directory = into.join(out.folders(folders));
        }
        out.twins = out.twins.iter().map(Self::placed).collect();
        out
    }

    /// All files, with those of the same shot from other folders.
    pub fn all_files(&self) -> Vec<&Path> {
        let twins = self.twins.iter().flat_map(Self::all_files);
        let own = self.files.iter().map(PathBuf::as_path);
        own.chain(twins).collect()
    }

    /// What took it, as a part of a name.
    fn camera(&self) -> Option<String> {
        let read = |file| crate::work::metadata_of(file).ok()?.device;
        Some(folder_name(&self.photo_files().find_map(read)?))
    }

    fn folders(&self, folders: ImportFolders) -> PathBuf {
        let (mut taken, mut camera) = (None, None);
        for file in self.photo_files() {
            if let Ok(found) = crate::work::metadata_of(file) {
                taken = taken.or(found.taken);
                camera = camera.or(found.device);
            }
        }
        // The first years of photography, and what nobody means.
        let real = |time: &i64| (-4_000_000_000..10_000_000_000).contains(time);
        let written = || {
            let times = self.files.iter().filter_map(|file| file.metadata().ok());
            let first = times.map(|info| memories_ingest::modified(&info)).min();
            memories_video::time::here(first.unwrap_or(0) / 1_000_000_000)
        };
        let taken = taken.filter(real).unwrap_or_else(written);
        folders.path(taken.div_euclid(86_400), camera.as_deref())
    }

    pub fn photos(&self) -> usize {
        let names = self.files.iter().filter_map(|file| name(file));
        let twins = self.twins.iter().map(Self::photos).sum::<usize>();
        names.filter(|name| is_photo(name)).count() + twins
    }

    /// Photos in it, for looking them up in the library.
    pub fn photo_files(&self) -> impl Iterator<Item = &Path> {
        let files = self.files.iter().map(PathBuf::as_path);
        files.filter(|file| name(file).is_some_and(is_photo))
    }

    /// The same, with those of the same shot from other folders.
    pub fn all_photo_files(&self) -> Vec<&Path> {
        let twins = self.twins.iter().flat_map(Self::all_photo_files);
        self.photo_files().chain(twins).collect()
    }

    /// What a file is called after the common beginning, such as ".jpg".
    fn end<'a>(&self, file: &'a Path) -> io::Result<&'a str> {
        let end = name(file).and_then(|name| name.get(self.stem.len()..));
        end.ok_or(ErrorKind::InvalidInput.into())
    }

    /// Equal for the same files, and hardly ever for others. Reads little of them,
    /// so it is only good for a guess.
    fn looks(&self) -> io::Result<Vec<(String, u64, [u8; 32])>> {
        const PART: u64 = 1 << 16;
        let mut out = Vec::new();
        for path in &self.files {
            let mut file = memories_ingest::open(path)?;
            let length = file.metadata()?.len();
            let mut ends = Vec::new();
            (&mut file).take(PART).read_to_end(&mut ends)?;
            if length > PART {
                file.seek(SeekFrom::End(-(PART as i64)))?;
                file.take(PART).read_to_end(&mut ends)?;
            }
            out.push((
                self.end(path)?.to_lowercase(),
                length,
                *blake3::hash(&ends).as_bytes(),
            ));
        }
        out.sort_unstable();
        Ok(out)
    }

    fn sizes(&self) -> Vec<u64> {
        let sizes = self
            .files
            .iter()
            .map(|file| file.metadata().map_or(0, |i| i.len()));
        let mut sizes: Vec<u64> = sizes.collect();
        sizes.sort_unstable();
        sizes
    }
}

/// Puts shots together that seem to be the same.
fn find_twins(shots: Vec<Shot>, cancelled: &dyn Fn() -> bool) -> Vec<Shot> {
    let sizes: Vec<Vec<u64>> = shots.iter().map(Shot::sizes).collect();
    let mut count: HashMap<&[u64], usize> = HashMap::new();
    for sizes in &sizes {
        *count.entry(sizes).or_default() += 1;
    }
    let mut out: Vec<Shot> = Vec::with_capacity(shots.len());
    let mut first = HashMap::new();
    for (shot, sizes) in shots.into_iter().zip(&sizes) {
        // Only files of the same size have to be read.
        let looks = (count[sizes.as_slice()] > 1 && !cancelled())
            .then(|| shot.looks().ok())
            .flatten();
        if let Some(looks) = looks {
            match first.entry(looks) {
                Entry::Occupied(entry) => {
                    let first: &mut Shot = &mut out[*entry.get()];
                    first.twins.push(shot);
                    continue;
                }
                Entry::Vacant(entry) => drop(entry.insert(out.len())),
            }
        }
        out.push(shot);
    }
    out
}

/// Settings that other programs keep beside a photo.
const COMPANIONS: [&str; 3] = ["xmp", "aae", "thm"];

fn name(path: &Path) -> Option<&str> {
    path.file_name()?.to_str()
}

fn stem(name: &str) -> &str {
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

/// Splits what was added into folders and the single photos of others.
pub(crate) fn sort(paths: &[PathBuf]) -> (Vec<PathBuf>, BTreeMap<PathBuf, Vec<String>>) {
    let mut folders = Vec::new();
    let mut files: BTreeMap<PathBuf, Vec<String>> = BTreeMap::new();
    for path in paths {
        if path.is_dir() {
            folders.push(path.clone());
        } else if let (Some(parent), Some(name)) = (path.parent(), name(path)) {
            if is_photo(name) && path.is_file() {
                files.entry(parent.into()).or_default().push(name.into());
            }
        }
    }
    (folders, files)
}

/// Leaves out what is listed twice, and what is inside a listed folder.
fn different(paths: &[PathBuf]) -> Vec<&PathBuf> {
    // The same place can have several names.
    let real = |path: &PathBuf| path.canonicalize().unwrap_or_else(|_| path.clone());
    let real: Vec<PathBuf> = paths.iter().map(real).collect();
    let known: HashSet<&Path> = real.iter().map(PathBuf::as_path).collect();
    let mut seen = HashSet::new();
    let listed = paths.iter().zip(&real).filter(|(_, real)| {
        let inside = real
            .ancestors()
            .skip(1)
            .any(|around| known.contains(around));
        !inside && seen.insert(real.as_path())
    });
    listed.map(|(path, _)| path).collect()
}

/// Whether cameras make folders below this one, whose names say nothing to people.
fn is_of_camera(folder: &Path) -> bool {
    let mut parts = folder.components();
    parts.any(|part| part.as_os_str().eq_ignore_ascii_case("DCIM"))
}

/// The folders in the library that hold photos by date, at whatever place in `folders`.
pub(crate) fn dated_folders(into: &Path) -> Vec<PathBuf> {
    /// A camera, a year, a day, a camera.
    const DEEPEST: usize = 3;
    let inside = |folder: &Path| {
        let entries = fs::read_dir(folder).into_iter().flatten().flatten();
        let folders = entries.filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()));
        folders.map(|entry| entry.path()).collect::<Vec<_>>()
    };
    let mut out = Vec::new();
    let mut open = inside(into);
    for _ in 0..DEEPEST {
        open = open.iter().flat_map(|folder| inside(folder)).collect();
        out.extend(open.iter().cloned());
    }
    out
}

/// Lists what has to be copied into `into`. Folders keep their names and everything inside
/// them its place, except those of cameras, for which `folders` says it. `counted` hears how
/// many photos were found, a folder at a time. `lost` is asked about a folder that cannot be
/// read: it does not count as failed if its disk is away.
pub(crate) fn plan(
    paths: &[PathBuf],
    into: &Path,
    (how, folders): (Bring, ImportFolders),
    cancelled: &dyn Fn() -> bool,
    counted: &dyn Fn(usize),
    lost: &dyn Fn(&Path) -> bool,
) -> (Vec<Shot>, Brought) {
    let mut out = Vec::new();
    let mut result = Brought::default();
    let target = into.canonicalize().ok();
    let mut pending: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut single: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
    for path in different(paths) {
        if path.is_dir() {
            // With a dot at its beginning, the folder would be hidden, also from us.
            let name = name(path).map(|name| name.trim_start_matches('.'));
            let below = match name {
                Some(name) if !name.is_empty() => into.join(name),
                _ => path.file_name().map_or(into.into(), |name| {
                    let name = name.to_string_lossy();
                    into.join(name.trim_start_matches('.'))
                }),
            };
            pending.push((path.clone(), below));
        } else if let Some(parent) = path.parent() {
            single.entry(parent.into()).or_default().push(path.clone());
        }
    }
    let by_date =
        !matches!(how, Bring::Gather | Bring::Reference) && folders != ImportFolders::Same;
    let mut take = |files: Vec<PathBuf>, directory: &Path, sorted: bool, result: &mut Brought| {
        let mut shots: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
        let mut companions = Vec::new();
        for file in files {
            let Some(name) = name(&file) else {
                result.others += 1;
                continue;
            };
            let extension = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
            // What a link leads to is not in this folder.
            let link = file.symlink_metadata().is_ok_and(|info| info.is_symlink());
            if is_photo(name) && !link {
                let files = shots.entry(stem(name).to_lowercase()).or_default();
                files.push(file);
            } else if extension.is_some_and(|e| COMPANIONS.contains(&&*e)) && !link {
                companions.push(file);
            } else if !name.starts_with('.') {
                result.others += 1;
            }
        }
        for file in companions {
            // "a.xmp" or "a.jpg.xmp"
            let own = stem(name(&file).unwrap_or_default()).to_lowercase();
            let key = [own.as_str(), stem(&own)].map(str::to_owned);
            match key.iter().find(|key| shots.contains_key(*key)) {
                Some(key) => shots.entry(key.clone()).or_default().push(file),
                None => result.others += 1,
            }
        }
        let files = shots.values().flatten();
        let photos = files.filter(|file| name(file).is_some_and(is_photo));
        counted(photos.count());
        for files in shots.into_values() {
            let first = files.first().and_then(|file| name(file));
            out.push(Shot {
                stem: stem(first.unwrap_or_default()).to_owned(),
                directory: directory.to_owned(),
                into: into.to_owned(),
                sorted: (sorted && by_date).then(|| (folders, into.to_owned())),
                files,
                twins: Vec::new(),
            });
        }
    };
    for (_, files) in single {
        let inside = files[0].parent().and_then(|p| p.canonicalize().ok());
        if target.is_some() && inside.is_some_and(|p| p.starts_with(target.as_ref().unwrap())) {
            result.known += files.len();
            continue;
        }
        take(files, into, true, &mut result);
    }
    while let Some((from, to)) = pending.pop() {
        if cancelled() {
            break;
        }
        let real = from.canonicalize().ok();
        // Already in the library, also if a folder around it was dropped.
        if target.is_some() && real.is_some_and(|p| p.starts_with(target.as_ref().unwrap())) {
            let names = fs::read_dir(&from).into_iter().flatten().flatten();
            let names = names.filter_map(|entry| entry.file_name().into_string().ok());
            result.known += names.filter(|name| is_photo(name)).count();
            continue;
        }
        // All of it, or a photo could be left out without a word.
        let entries = fs::read_dir(&from).and_then(|all| all.collect::<io::Result<Vec<_>>>());
        let entries = match entries {
            Ok(entries) => entries,
            Err(error) => {
                if !lost(&from) {
                    result.failed += 1;
                    let text = format!("{}: {error}", from.display());
                    result.error.get_or_insert(text);
                }
                continue;
            }
        };
        let mut files = Vec::new();
        for entry in entries {
            let hidden = entry.file_name().to_string_lossy().starts_with('.');
            match entry.file_type() {
                Ok(kind) if kind.is_dir() && !hidden => {
                    pending.push((entry.path(), to.join(entry.file_name())));
                }
                Ok(kind) if !kind.is_dir() => files.push(entry.path()),
                _ => {}
            }
        }
        let sorted = how == Bring::Camera || to.strip_prefix(into).is_ok_and(is_of_camera);
        take(files, &to, sorted, &mut result);
    }
    (find_twins(out, cancelled), result)
}

/// Copies or moves the files of one shot. `known` are photos of the library folder
/// that may be the same as one of them.
/// `from` gets where each copied file is now and the directory that it was in. `half` gets the
/// files of a shot that failed, which can have been copied already. `places` gets where the
/// files of new photos are now, and those of photos that were there.
pub(crate) fn bring(
    shot: &Shot,
    how: Bring,
    known: &[PathBuf],
    from: &mut Vec<(PathBuf, PathBuf)>,
    places: &mut [Vec<PathBuf>; 2],
    half: &mut Vec<PathBuf>,
) -> Brought {
    let mut out = Brought::default();
    let remove = how.removes();
    let every = how == Bring::Gather;
    let alone = Shot {
        twins: Vec::new(),
        ..shot.clone()
    };
    let there = known.iter().filter(|_| !every);
    let there = there.into_iter().find_map(|known| known_shot(shot, known));
    let brought = match there {
        Some(targets) => finish(shot, &targets, remove).map(|()| (false, targets)),
        None => bring_files(shot, remove, every, half).inspect(|(new, targets)| {
            if *new {
                for (file, target) in shot.files.iter().zip(targets) {
                    let directory = file.parent().map(Path::to_path_buf);
                    from.extend(directory.map(|directory| (target.clone(), directory)));
                }
            }
        }),
    };
    match brought {
        Ok((new, targets)) => {
            places[!new as usize].extend(targets.iter().cloned());
            *(if new { &mut out.photos } else { &mut out.known }) = alone.photos();
            for twin in &shot.twins {
                // Now they are compared completely.
                if !every && is_there(twin, &targets) && finish(twin, &targets, remove).is_ok() {
                    out.known += twin.photos();
                } else {
                    out.add(bring(twin, how, known, from, places, half));
                }
            }
        }
        Err(error) => {
            out.failed = shot.photos();
            let file = shot.files.first().map(|file| file.display().to_string());
            out.error = Some(format!("{}: {error}", file.unwrap_or_default()));
        }
    }
    out
}

/// The files of the library that this shot would be, if it is the same as a photo
/// there, together with everything that belongs to it.
fn known_shot(shot: &Shot, photo: &Path) -> Option<Vec<PathBuf>> {
    let stem = stem(name(photo)?);
    let target = |file: &PathBuf| {
        let end = shot.end(file).ok()?;
        Some(photo.with_file_name(format!("{stem}{end}")))
    };
    let targets = shot.files.iter().map(target).collect::<Option<Vec<_>>>()?;
    is_there(shot, &targets).then_some(targets)
}

/// Whether each file of a shot is the same as one of these with the same ending.
fn is_there(shot: &Shot, targets: &[PathBuf]) -> bool {
    let one = |file: &PathBuf| {
        let end = shot.end(file)?.to_lowercase();
        for target in targets {
            let named = name(target).is_some_and(|name| name.to_lowercase().ends_with(&end));
            // One file is no copy of itself, by whatever way it was found.
            if named && target.canonicalize()? != file.canonicalize()? && same(file, target)? {
                return Ok(true);
            }
        }
        io::Result::Ok(false)
    };
    !shot.files.is_empty() && shot.files.iter().all(|file| one(file).unwrap_or(false))
}

/// Removes the originals if they are to be moved. They have to be compared before.
fn finish(shot: &Shot, targets: &[PathBuf], remove: bool) -> io::Result<()> {
    if !remove {
        return Ok(());
    }
    // So that a power failure cannot take the new names after the old ones are
    // gone. Not every system can do that for a directory.
    let directory = targets.first().and_then(|target| target.parent());
    if let Some(Ok(directory)) = directory.map(File::open) {
        let _ = directory.sync_all();
    }
    for file in &shot.files {
        fs::remove_file(file)?;
    }
    Ok(())
}

/// Makes a folder inside of one that has to be there. To make that one as well would put files
/// onto another disk if its own one has left.
fn make_inside(around: &Path, folder: &Path) -> io::Result<()> {
    if !around.is_dir() {
        return Err(ErrorKind::NotFound.into());
    }
    let inside = folder.strip_prefix(around).map_err(io::Error::other)?;
    let mut path = around.to_owned();
    for part in inside.components() {
        path.push(part);
        match fs::create_dir(&path) {
            Err(_) if path.is_dir() => {}
            result => result?,
        }
    }
    Ok(())
}

/// Returns whether anything is new, and where the files are now. With `every`, a file that is
/// there and looks the same is another one, unless both names lead to one file on the disk.
fn bring_files(
    shot: &Shot,
    remove: bool,
    every: bool,
    half: &mut Vec<PathBuf>,
) -> io::Result<(bool, Vec<PathBuf>)> {
    make_inside(&shot.into, &shot.directory)?;
    let mut made: HashSet<PathBuf> = HashSet::new();
    let (mut number, mut new) = (1, false);
    // Only read if it is needed.
    let mut camera: Option<Option<String>> = None;
    let targets = 'free: loop {
        let mut targets = Vec::new();
        let stem = match number {
            1 => shot.stem.clone(),
            n => match camera.get_or_insert_with(|| shot.camera()) {
                Some(camera) if n == 2 => format!("{}_{camera}", shot.stem),
                Some(camera) => format!("{}_{camera}_{}", shot.stem, n - 1),
                None => format!("{}_{n}", shot.stem),
            },
        };
        for file in &shot.files {
            let end = shot.end(file)?;
            let name = format!("{stem}{end}");
            let target = shot.directory.join(name);
            let there = match target.symlink_metadata() {
                Ok(info)
                    if info.is_file()
                        && (!every || made.contains(&target) || is_one_file(file, &target))
                        && same(file, &target)? =>
                {
                    true
                }
                Err(error) if error.kind() == ErrorKind::NotFound => false,
                Err(error) => return Err(error),
                // Something else has this name. Try the next number for all.
                Ok(_) => {
                    number += 1;
                    continue 'free;
                }
            };
            targets.push((file, target, there));
        }
        // Another worker can take a name meanwhile. Then all of them are looked at
        // again. Those that were copied already are recognized.
        let mut lost = false;
        for (file, target, _) in targets.iter().filter(|(_, _, there)| !there) {
            match place(file, target, remove) {
                Ok(()) => {
                    new = true;
                    made.insert(target.clone());
                }
                Err(error) if error.kind() == ErrorKind::AlreadyExists => lost = true,
                Err(error) => {
                    half.extend(made);
                    // It can have its name already, if the disk left right after that.
                    half.push(target.clone());
                    return Err(error);
                }
            }
        }
        if !lost {
            break targets.into_iter().map(|(_, target, _)| target).collect();
        }
    };
    let targets: Vec<PathBuf> = targets;
    if let Err(error) = finish(shot, &targets, remove) {
        half.extend(made);
        return Err(error);
    }
    Ok((new, targets))
}

/// What other programs keep beside a photo: "a.xmp" and "a.jpg.xmp" of "a.jpg".
pub(crate) fn companions(photo: &Path) -> Vec<PathBuf> {
    let Some(name) = name(photo) else {
        return Vec::new();
    };
    let names = [stem(name), name].into_iter().flat_map(|name| {
        let both = move |end: &str| {
            [
                format!("{name}.{end}"),
                format!("{name}.{}", end.to_uppercase()),
            ]
        };
        COMPANIONS.into_iter().flat_map(both)
    });
    let mut out: Vec<PathBuf> = Vec::new();
    for path in names.map(|name| photo.with_file_name(name)) {
        // Some systems find a file under both names.
        if path.is_file() && !out.iter().any(|own| is_one_file(own, &path)) {
            out.push(path);
        }
    }
    out
}

/// Makes a copy with this name and compares it. If the name is taken by something else, the
/// copy gets a number. If the same file is there already, nothing happens. Folders are only
/// made inside of `around`.
pub(crate) fn copy_new(file: &Path, around: &Path, target: &Path) -> io::Result<()> {
    if let Some(folder) = target.parent() {
        make_inside(around, folder)?;
    }
    let _alone = alone(file)?;
    let (stem, end) = match name(target).and_then(|name| name.rsplit_once('.')) {
        Some((stem, end)) => (stem.to_owned(), format!(".{end}")),
        None => (name(target).unwrap_or("photo").to_owned(), String::new()),
    };
    for number in 1..10_000 {
        let target = match number {
            1 => target.to_owned(),
            n => target.with_file_name(format!("{stem}_{n}{end}")),
        };
        match target.symlink_metadata() {
            Ok(info) if info.is_file() && same(file, &target)? => return Ok(()),
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {
                match place_as(file, &target, [false, true]) {
                    // Another worker was faster, maybe with the same file.
                    Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                        if same(file, &target)? {
                            return Ok(());
                        }
                    }
                    result => return result,
                }
            }
            Err(error) => return Err(error),
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

/// Gives the file a second name, or makes a copy. Never replaces anything.
fn place(file: &Path, target: &Path, linked: bool) -> io::Result<()> {
    place_as(file, target, [linked, linked])
}

fn place_as(file: &Path, target: &Path, [linked, check]: [bool; 2]) -> io::Result<()> {
    // On the same drive, moving is only a change of names.
    if linked {
        match fs::hard_link(file, target) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => return Err(error),
            Err(_) => {}
        }
    }
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let number = NEXT.fetch_add(1, Relaxed);
    // Hidden, and without the ending of a photo, so that no scan takes it for one
    // while it is incomplete.
    let part = format!(".memories-{}-{number}.part", std::process::id());
    let part = target.with_file_name(part);
    let result = copy(file, &part, check).and_then(|()| name_copy(&part, target));
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

fn copy(file: &Path, part: &Path, check: bool) -> io::Result<()> {
    let _turn = crate::turns::turn(&[file, part]);
    // The system knows faster ways than reading and writing.
    fs::copy(file, part)?;
    let info = fs::metadata(file)?;
    let copy = File::options().read(true).write(true).open(part);
    // A copy of a protected file is protected, too.
    let copy = copy.or_else(|_| {
        let mut rights = fs::metadata(part)?.permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        rights.set_readonly(false);
        fs::set_permissions(part, rights)?;
        File::options().read(true).write(true).open(part)
    })?;
    if let Ok(time) = info.modified() {
        // Photos without a date of their own are sorted by this one.
        copy.set_modified(time)?;
    }
    copy.sync_all()?;
    drop(copy);
    let complete = if check {
        same(file, part)?
    } else {
        fs::metadata(part)?.len() == info.len()
    };
    if !complete {
        return Err(io::Error::other("the copy is not the same as the original"));
    }
    Ok(())
}

/// Whether both files have the same contents.
fn same(a: &Path, b: &Path) -> io::Result<bool> {
    let (mut a, mut b) = (File::open(a)?, File::open(b)?);
    if a.metadata()?.len() != b.metadata()?.len() {
        return Ok(false);
    }
    let (mut left, mut right) = (vec![0; 1 << 18], vec![0; 1 << 18]);
    loop {
        memories_scheduler::alive();
        let count = a.read(&mut left)?;
        if count == 0 {
            return Ok(b.read(&mut right)? == 0);
        }
        match b.read_exact(&mut right[..count]) {
            Ok(()) if left[..count] == right[..count] => {}
            Ok(()) => return Ok(false),
            Err(error) if error.kind() == ErrorKind::UnexpectedEof => return Ok(false),
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// Relative paths and contents of all files.
    fn tree(root: &Path) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut pending = vec![root.to_owned()];
        while let Some(directory) = pending.pop() {
            for entry in fs::read_dir(directory).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    pending.push(path);
                } else {
                    let name = path.strip_prefix(root).unwrap().to_str().unwrap();
                    let text = String::from_utf8_lossy(&fs::read(&path).unwrap()).into_owned();
                    out.push((name.replace('\\', "/"), text));
                }
            }
        }
        out.sort();
        out
    }

    fn files(list: &[(&str, &str)]) -> Vec<(String, String)> {
        let list = list.iter().map(|(a, b)| (a.to_string(), b.to_string()));
        list.collect()
    }

    fn run(paths: &[PathBuf], into: &Path, remove: bool) -> Brought {
        let how = if remove { Bring::Move } else { Bring::Copy };
        let by = (how, ImportFolders::Same);
        // One test has a file there.
        let _ = fs::create_dir_all(into);
        let (shots, mut result) = plan(paths, into, by, &|| false, &|_| {}, &|_| false);
        shots.iter().for_each(|shot| {
            result.add(bring(
                shot,
                how,
                &[],
                &mut vec![],
                &mut Default::default(),
                &mut vec![],
            ))
        });
        result
    }

    #[test]
    fn photos_of_cameras_get_folders_by_date() {
        use memories_testkit::exif::Exif;
        use memories_testkit::photo::{jpeg, JpegSpec};
        let dir = tempfile::tempdir().unwrap();
        let (desk, into) = (dir.path().join("desk"), dir.path().join("Library"));
        let photo = |taken: &str, model: &str| {
            jpeg(&JpegSpec {
                width: 16,
                height: 16,
                exif: Some(Exif {
                    make: "",
                    model,
                    taken,
                    orientation: 1,
                    gps: None,
                    shot: None,
                }),
                ..Default::default()
            })
        };
        let put = |path: &str, bytes: Vec<u8>| {
            let path = desk.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        };
        put("DCIM/100/a.jpg", photo("2024:06:03 23:59:59", "R5"));
        put("DCIM/100/a.xmp", b"stars".to_vec());
        // Another one with its name, on the same day.
        put("DCIM/101/a.jpg", photo("2024:06:03 08:00:00", "R5"));
        put("DCIM/101/b.jpg", photo("2023:12:31 08:00:00", "../X: 1"));
        put("Beach/c.jpg", photo("2020:01:01 08:00:00", "R5"));
        put("d.jpg", photo("2020:01:01 08:00:00", ""));
        let paths = ["DCIM", "Beach", "d.jpg"].map(|name| desk.join(name));
        let expected = [
            (
                ImportFolders::Date,
                [
                    "2020/2020-01-01/d.jpg",
                    "2023/2023-12-31/b.jpg",
                    "2024/2024-06-03/a.jpg",
                ],
            ),
            (
                ImportFolders::DateCamera,
                [
                    "2020/2020-01-01/Unknown-camera/d.jpg",
                    "2023/2023-12-31/X-1/b.jpg",
                    "2024/2024-06-03/R5/a.jpg",
                ],
            ),
            (
                ImportFolders::CameraDate,
                [
                    "R5/2024/2024-06-03/a.jpg",
                    "Unknown-camera/2020/2020-01-01/d.jpg",
                    "X-1/2023/2023-12-31/b.jpg",
                ],
            ),
            (
                ImportFolders::Same,
                ["DCIM/100/a.jpg", "DCIM/101/b.jpg", "d.jpg"],
            ),
        ];
        for (folders, names) in expected {
            let by = (Bring::Copy, folders);
            fs::create_dir_all(&into).unwrap();
            let (shots, _) = plan(&paths, &into, by, &|| false, &|_| {}, &|_| false);
            let mut result = Brought::default();
            for shot in &shots {
                result.add(bring(
                    &shot.placed(),
                    Bring::Copy,
                    &[],
                    &mut vec![],
                    &mut Default::default(),
                    &mut vec![],
                ));
            }
            assert_eq!((result.photos, result.failed), (5, 0), "{folders:?}");
            let all: Vec<String> = tree(&into).into_iter().map(|(name, _)| name).collect();
            assert_eq!(all.len(), 6);
            // The camera tells two with the same name apart.
            let second = |name: &&String| name.ends_with("/a_R5.jpg");
            let count = all.iter().filter(second).count();
            assert_eq!(count, (folders != ImportFolders::Same) as usize, "{all:?}");
            for name in names {
                assert!(all.iter().any(|other| other == name), "{name} in {all:?}");
                // Where something unfinished is looked for after a crash.
                let folder = into.join(name);
                let folder = folder.parent().unwrap().to_owned();
                if folders != ImportFolders::Same {
                    assert!(dated_folders(&into).contains(&folder));
                }
            }
            assert!(all.contains(&"Beach/c.jpg".into()), "{all:?}");
            // Its settings stay beside it, under the same name.
            let stars = all.iter().find(|name| name.ends_with(".xmp")).unwrap();
            assert!(all.contains(&stars.replace(".xmp", ".jpg")));
            fs::remove_dir_all(&into).unwrap();
        }
    }

    #[test]
    fn the_same_photo_is_brought_once() {
        for remove in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let (card, into) = (dir.path().join(".card"), dir.path().join("Library"));
            for (path, text) in [
                ("one/a.jpg", "same"),
                ("one/a.xmp", "stars"),
                // Twice, under another name.
                ("two/b.JPG", "same"),
                ("two/b.xmp", "stars"),
                // The same photo, but with other settings beside it.
                ("three/c.jpg", "same"),
                ("three/c.xmp", "other"),
                // Only of the same length.
                ("four/d.jpg", "else"),
                ("four/d.xmp", "stars"),
            ] {
                write(&card.join(path), text);
            }
            let result = run(std::slice::from_ref(&card), &into, remove);
            assert_eq!((result.photos, result.known, result.failed), (3, 1, 0));
            // A hidden folder would never be shown.
            let names = tree(&into);
            assert_eq!(names.len(), 6, "{names:?}");
            assert!(names.iter().all(|(name, _)| name.starts_with("card/")));
            assert_eq!(tree(&card).len(), if remove { 0 } else { 8 });
        }
    }

    /// Its disk can leave between its new name and the end of the copy. Found again later, it
    /// is new, and not one that was there before.
    #[test]
    fn a_copy_that_failed_can_be_there_anyway() {
        let dir = tempfile::tempdir().unwrap();
        let (gone, into) = (dir.path().join("card/a.jpg"), dir.path().join("Library"));
        fs::create_dir(&into).unwrap();
        let shot = Shot {
            files: vec![gone],
            directory: into.join("card"),
            into: into.clone(),
            sorted: None,
            stem: "a".into(),
            twins: Vec::new(),
        };
        let mut half = Vec::new();
        let (from, places) = (&mut Vec::new(), &mut Default::default());
        let result = bring(&shot, Bring::Copy, &[], from, places, &mut half);
        assert_eq!((result.photos, result.failed), (0, 1));
        assert_eq!(half, [into.join("card/a.jpg")]);
    }

    #[test]
    fn a_photo_of_the_library_is_known_under_any_name() {
        let dir = tempfile::tempdir().unwrap();
        let (card, into) = (dir.path().join("card"), dir.path().join("Library"));
        let old = into.join("2019/Beach.jpg");
        write(&old, "sand");
        write(&into.join("2019/Beach.arw"), "raw sand");
        write(&card.join("1.jpg"), "sand");
        write(&card.join("1.arw"), "raw sand");
        write(&card.join("2.jpg"), "sand");
        write(&card.join("2.arw"), "wet sand");
        let by = (Bring::Move, ImportFolders::Same);
        let (shots, _) = plan(
            std::slice::from_ref(&card),
            &into,
            by,
            &|| false,
            &|_| {},
            &|_| false,
        );
        let mut result = Brought::default();
        for shot in &shots {
            result.add(bring(
                shot,
                Bring::Move,
                std::slice::from_ref(&old),
                &mut vec![],
                &mut Default::default(),
                &mut vec![],
            ));
        }
        // The second has a RAW file that is not in the library.
        assert_eq!((result.known, result.photos, result.failed), (2, 2, 0));
        assert!(tree(&card).is_empty());
        let names: Vec<String> = tree(&into).into_iter().map(|(name, _)| name).collect();
        let expected = [
            "2019/Beach.arw",
            "2019/Beach.jpg",
            "card/2.arw",
            "card/2.jpg",
        ];
        assert_eq!(names, expected);
        // The file itself is no copy, so it must not be removed for one.
        let shot = Shot {
            files: vec![old.clone()],
            directory: into.join("2019"),
            into: into.clone(),
            sorted: None,
            stem: "Beach".into(),
            twins: Vec::new(),
        };
        assert_eq!(known_shot(&shot, &old), None);
    }

    #[test]
    fn copies_a_folder_and_leaves_it_alone() {
        let dir = tempfile::tempdir().unwrap();
        let (from, into) = (dir.path().join("Trip"), dir.path().join("Library"));
        write(&from.join("a.JPG"), "a");
        write(&from.join("day/b.jpg"), "b");
        write(&from.join("day/b.ARW"), "raw");
        write(&from.join("day/b.xmp"), "stars");
        write(&from.join("notes.txt"), "text");
        write(&from.join("lonely.xmp"), "?");
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let file = File::options().write(true).open(from.join("a.JPG"));
        file.unwrap().set_modified(old).unwrap();
        let before = tree(&from);

        let result = run(std::slice::from_ref(&from), &into, false);
        assert_eq!((result.photos, result.others, result.failed), (3, 2, 0));
        let copied = files(&[
            ("Trip/a.JPG", "a"),
            ("Trip/day/b.ARW", "raw"),
            ("Trip/day/b.jpg", "b"),
            ("Trip/day/b.xmp", "stars"),
        ]);
        assert_eq!(tree(&into), copied);
        assert_eq!(tree(&from), before);
        let copy = fs::metadata(into.join("Trip/a.JPG")).unwrap();
        assert_eq!(copy.modified().unwrap(), old);

        // A second time there is nothing to do.
        let result = run(&[from], &into, false);
        assert_eq!((result.photos, result.known), (0, 3));
        assert_eq!(tree(&into), copied);
    }

    #[test]
    fn moves_only_photos_and_what_belongs_to_them() {
        let dir = tempfile::tempdir().unwrap();
        let (from, into) = (dir.path().join("Trip"), dir.path().join("Library"));
        write(&from.join("a.jpg"), "a");
        write(&from.join("a.jpg.xmp"), "stars");
        write(&from.join("film.rmvb"), "film");
        write(&from.join(".hidden"), "x");
        let result = run(std::slice::from_ref(&from), &into, true);
        assert_eq!((result.photos, result.others), (1, 1));
        let moved = [("Trip/a.jpg", "a"), ("Trip/a.jpg.xmp", "stars")];
        assert_eq!(tree(&into), files(&moved));
        assert_eq!(
            tree(&from),
            files(&[(".hidden", "x"), ("film.rmvb", "film")])
        );
    }

    #[test]
    fn never_replaces_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let into = dir.path().join("Library");
        write(&into.join("a.jpg"), "old");
        write(&into.join("a_2.jpg"), "older");
        let from = dir.path().join("a.jpg");
        write(&from, "new");
        write(&dir.path().join("a.arw"), "raw");
        let both = [from.clone(), dir.path().join("a.arw")];
        let result = run(&both, &into, true);
        assert_eq!((result.photos, result.failed), (2, 0));
        let all = [
            // The files of one shot keep a common name.
            ("a.jpg", "old"),
            ("a_2.jpg", "older"),
            ("a_3.arw", "raw"),
            ("a_3.jpg", "new"),
        ];
        assert_eq!(tree(&into), files(&all));
        assert!(!from.exists());
        // The same picture under the same name is not kept twice.
        write(&from, "old");
        let result = run(std::slice::from_ref(&from), &into, true);
        assert_eq!((result.photos, result.known), (0, 1));
        assert_eq!(tree(&into), files(&all));
        assert!(!from.exists());
    }

    #[test]
    fn what_is_in_the_library_stays_there() {
        let dir = tempfile::tempdir().unwrap();
        let into = dir.path().join("Library");
        write(&into.join("in/a.jpg"), "a");
        write(&dir.path().join("b.jpg"), "b");
        for path in [into.clone(), into.join("in"), into.join("in/a.jpg")] {
            run(&[path], &into, true);
            assert_eq!(tree(&into), files(&[("in/a.jpg", "a")]));
        }
        // The folder around it contains the library itself.
        let result = run(&[dir.path().to_owned()], &into, true);
        assert_eq!((result.photos, result.failed), (1, 0));
        assert!(into.join("in/a.jpg").exists());
    }

    #[test]
    fn an_original_stays_if_its_copy_fails() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("a.jpg");
        write(&from, "a");
        // A file is where the folder should be.
        let into = dir.path().join("Library");
        write(&into, "in the way");
        let result = run(std::slice::from_ref(&from), &into, true);
        assert_eq!((result.photos, result.failed), (0, 1));
        assert!(result.error.unwrap().contains("a.jpg"));
        assert_eq!(fs::read_to_string(from).unwrap(), "a");
    }

    #[test]
    fn a_photo_that_was_copied_by_half_is_new_once_it_is_whole() {
        let dir = tempfile::tempdir().unwrap();
        let (card, into) = (dir.path().join("card"), dir.path().join("into"));
        for name in ["a.jpg", "a.arw"] {
            write(&card.join(name), name);
        }
        fs::create_dir(&into).unwrap();
        let by = (Bring::Copy, ImportFolders::Same);
        let (shots, _) = plan(
            std::slice::from_ref(&card),
            &into,
            by,
            &|| false,
            &|_| {},
            &|_| false,
        );
        let shot = &shots[0];
        let last = shot.files.last().unwrap();
        let text = fs::read(last).unwrap();
        fs::remove_file(last).unwrap();
        let (mut places, mut half) = (<[Vec<PathBuf>; 2]>::default(), Vec::new());
        let mut go = || bring(shot, Bring::Copy, &[], &mut vec![], &mut places, &mut half);
        assert_eq!(go().failed, 2);
        fs::write(last, text).unwrap();
        // One file was new. If all were there, only the earlier attempt knows that they are.
        assert_eq!(go().photos, 2);
        let mut done = go();
        assert_eq!((done.photos, done.known), (0, 2));
        // The second one could have been there as well.
        assert_eq!(half.len(), 2);
        assert!(half.iter().all(|half| places[1].contains(half)));
        done.were_half(2);
        assert_eq!((done.photos, done.known, done.failed), (2, 0, 0));
    }

    #[test]
    fn copies_across_drives_are_checked_and_complete() {
        // As if a second name was not possible.
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("a.jpg"), dir.path().join("b.jpg"));
        write(&from, &"photo".repeat(200_000));
        let part = dir.path().join("part");
        copy(&from, &part, true).unwrap();
        name_copy(&part, &to).unwrap();
        assert!(same(&from, &to).unwrap() && !part.exists());
        copy(&from, &part, true).unwrap();
        let error = name_copy(&part, &to).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AlreadyExists);
        write(&part, &"phote".repeat(200_000));
        assert!(!same(&from, &part).unwrap());
    }

    #[test]
    fn gathering_keeps_every_file() {
        let dir = tempfile::tempdir().unwrap();
        let (desk, into) = (dir.path().join("desk"), dir.path().join("Library"));
        for (path, text) in [
            ("a.jpg", "same"),
            ("a.arw", "raw"),
            ("again/a.jpg", "same"),
            ("again/b.jpg", "same"),
        ] {
            write(&desk.join(path), text);
        }
        // The same picture is there already, under the same name.
        write(&into.join("desk/a.jpg"), "same");
        let gather = |paths: &[PathBuf], known: &[PathBuf]| {
            let by = (Bring::Move, ImportFolders::Same);
            let (shots, mut result) = plan(paths, &into, by, &|| false, &|_| {}, &|_| false);
            let all = shots.iter();
            all.for_each(|shot| {
                result.add(bring(
                    shot,
                    Bring::Gather,
                    known,
                    &mut vec![],
                    &mut Default::default(),
                    &mut vec![],
                ))
            });
            result
        };
        let known = [into.join("desk/a.jpg")];
        let result = gather(std::slice::from_ref(&desk), &known);
        assert_eq!((result.photos, result.known, result.failed), (4, 0, 0));
        assert!(tree(&desk).is_empty());
        let expected = [
            ("desk/a.jpg", "same"),
            ("desk/a_2.arw", "raw"),
            ("desk/a_2.jpg", "same"),
            ("desk/again/a.jpg", "same"),
            ("desk/again/b.jpg", "same"),
        ];
        assert_eq!(tree(&into), files(&expected));
        // Interrupted between the new name and the end of the old one.
        std::fs::create_dir_all(&desk).unwrap();
        std::fs::hard_link(into.join("desk/a_2.arw"), desk.join("a_2.arw")).unwrap();
        gather(std::slice::from_ref(&desk), &[]);
        assert_eq!(tree(&into), files(&expected), "no second copy");
        assert!(tree(&desk).is_empty());
    }

    #[test]
    #[cfg(unix)]
    fn links_are_not_taken_for_photos() {
        let dir = tempfile::tempdir().unwrap();
        let (from, into) = (dir.path().join("Trip"), dir.path().join("Library"));
        write(&into.join("Trip/a.jpg"), "a");
        fs::create_dir_all(&from).unwrap();
        std::os::unix::fs::symlink(into.join("Trip/a.jpg"), from.join("a.jpg")).unwrap();
        let result = run(std::slice::from_ref(&from), &into, true);
        assert_eq!((result.photos, result.others), (0, 1));
        // The other way around: the original must not be removed because a link
        // to it has the same contents.
        let original = dir.path().join("b.jpg");
        write(&original, "b");
        std::os::unix::fs::symlink(&original, into.join("b.jpg")).unwrap();
        run(std::slice::from_ref(&original), &into, true);
        assert_eq!(fs::read_to_string(into.join("b_2.jpg")).unwrap(), "b");
    }
}
