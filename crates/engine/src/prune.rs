//! Moves duplicates to the recycle bin of the system.
//!
//! This is the only part of Memories that does so. It never deletes a file for good, and
//! moves one only if the user has just confirmed exactly that, by these rules:
//!
//! - Which files may go is decided in `review.rs`. Everything that is said there is
//!   looked at once more on the disk, just before each file is moved.
//! - Both files have to be as the catalog knows them, down to every byte. An identical
//!   one is compared with the one that stays. Otherwise the one that stays is decoded.
//! - Any doubt about one file leaves it where it is, and the next one follows. Any doubt
//!   about the recycle bin, or about a file that should have stayed, stops everything.
//! - Files of other programs beside a photo are never moved.

use crate::review::{Pair, Seen, Step};
use crate::unfinished::was_moved;
use memories_ingest::{is_bin, modified};
use std::fs::{File, Metadata};
use std::io::{self, ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Systems on which the user can get files back from a recycle bin.
pub const CAN_REMOVE: bool = cfg!(not(any(target_os = "android", target_os = "ios")));

/// Larger files are not read, so they stay.
const MAX_FILE: u64 = 1 << 30;
/// Read and compared at a time.
const PART: usize = 1 << 20;

/// Why a file was not moved.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// This one stays. The next one may go.
    Skip(String),
    /// Nothing more may be moved.
    Stop(String),
}

/// Where files go. Tests use a folder of their own.
#[doc(hidden)]
pub trait Bin {
    /// Why files of this size in total cannot be brought back from there. The path is a
    /// file or a folder that exists. Must not change anything.
    fn takes(&mut self, path: &Path, size: u64) -> Result<(), String>;
    /// Moves one file. It must never delete one for good.
    fn put(&mut self, file: &Path) -> Result<(), Refusal>;
}

/// Makes the bin on the thread that uses it.
#[doc(hidden)]
pub type OpenBin = Arc<dyn Fn() -> Result<Box<dyn Bin>, String> + Send + Sync>;

pub(crate) fn of_this_computer() -> OpenBin {
    Arc::new(system::open)
}

/// What was moved for one photo.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Moved {
    /// If any, the first one was the photo itself.
    pub files: usize,
    pub bytes: u64,
    /// Why not all of them.
    pub refusal: Option<Refusal>,
}

fn skip(path: &Path, why: impl std::fmt::Display) -> Refusal {
    Refusal::Skip(format!("{}: {why}", path.display()))
}

/// A file that is open while it is looked at, so that no other program changes it, as far
/// as the system can prevent that.
struct Held {
    file: File,
    identity: (u64, u64),
}

fn open(path: &Path, goes: bool) -> io::Result<File> {
    let mut options = File::options();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const READ: u32 = 1;
        const DELETE: u32 = 4;
        // Others may read. Only the one that goes may be moved.
        options.share_mode(if goes { READ | DELETE } else { READ });
    }
    let _ = goes;
    options.open(path)
}

/// Opening it would load it from the internet first.
fn is_elsewhere(info: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const OFFLINE: u32 = 0x1000;
        const RECALL_ON_OPEN: u32 = 0x4_0000;
        const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
        info.file_attributes() & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0
    }
    #[cfg(not(windows))]
    {
        let _ = info;
        false
    }
}

fn as_known(info: &Metadata, seen: &Seen) -> bool {
    info.is_file() && (info.len(), modified(info)) == (seen.size, seen.modified)
}

impl Held {
    fn new(seen: &Seen, goes: bool) -> Result<Self, Refusal> {
        let path = &seen.path;
        let failed = |error: io::Error| skip(path, error);
        // Does not follow links, so that only files that are really here are taken.
        let info = path.symlink_metadata().map_err(failed)?;
        if !as_known(&info, seen) {
            return Err(skip(path, "it has changed since it was read"));
        }
        if is_elsewhere(&info) {
            return Err(skip(path, "it is not on this computer completely"));
        }
        if seen.size > MAX_FILE {
            return Err(skip(path, "it is too large to compare"));
        }
        if path.iter().any(|name| name.to_str().is_some_and(is_bin)) {
            return Err(skip(path, "it is in the recycle bin already"));
        }
        let file = open(path, goes).map_err(failed)?;
        let identity = system::identity(&file).map_err(failed)?;
        let held = Self { file, identity };
        held.is_still_there(seen, goes)?;
        Ok(held)
    }

    /// The name leads to this file, and it has not changed.
    fn is_still_there(&self, seen: &Seen, goes: bool) -> Result<(), Refusal> {
        let path = &seen.path;
        let same = || {
            let known =
                as_known(&path.symlink_metadata()?, seen) && as_known(&self.file.metadata()?, seen);
            Ok(known && system::identity(&open(path, goes)?)? == self.identity)
        };
        match same().map_err(|error: io::Error| skip(path, error))? {
            true => Ok(()),
            false => Err(skip(path, "it has just changed")),
        }
    }
}

fn half(hash: blake3::Hash) -> u128 {
    let bytes = hash.as_bytes();
    u128::from_le_bytes(std::array::from_fn(|i| bytes[i]))
}

fn fill(mut file: impl Read, part: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < part.len() {
        match file.read(&mut part[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(error) if error.kind() == ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

/// Reads all of a file, and compares it with `other`. Returns its hash and whether it is
/// the same.
fn compare(mut file: &File, other: &[u8]) -> io::Result<(u128, bool)> {
    let mut hasher = blake3::Hasher::new();
    let mut part = vec![0; PART];
    let (mut at, mut same) = (0, true);
    loop {
        memories_scheduler::alive();
        let count = fill(&mut file, &mut part)?;
        if count == 0 {
            break;
        }
        hasher.update(&part[..count]);
        same &= other.get(at..at + count) == Some(&part[..count]);
        at += count;
        if at as u64 > MAX_FILE {
            return Err(ErrorKind::FileTooLarge.into());
        }
    }
    Ok((half(hasher.finalize()), same && at == other.len()))
}

/// Settings of other programs beside a photo, and the video of a moving one.
const BESIDE: [&str; 5] = ["xmp", "aae", "thm", "mov", "mp4"];

/// The file with this end that belongs to a photo: "a.xmp" or "a.jpg.xmp".
fn beside(photo: &Path, end: &str, whole_name: bool) -> Option<PathBuf> {
    let name = match whole_name {
        true => photo.file_name()?,
        false => photo.file_stem()?,
    };
    let name = name.to_str()?;
    let ends = [end.to_owned(), end.to_uppercase()];
    let mut paths = ends.map(|end| photo.with_file_name(format!("{name}.{end}")));
    let found = paths.iter_mut().find(|path| path.is_file());
    found.map(std::mem::take)
}

/// A file of another program would lose its photo, unless the one that stays has the same.
fn has_same_beside(gone: &Path, kept: &Path) -> io::Result<bool> {
    for (end, whole_name) in BESIDE.iter().flat_map(|end| [(end, false), (end, true)]) {
        let Some(own) = beside(gone, end, whole_name) else {
            continue;
        };
        let Some(other) = beside(kept, end, whole_name) else {
            return Ok(false);
        };
        let size = own.metadata()?.len();
        if size != other.metadata()?.len() || size > MAX_FILE {
            return Ok(false);
        }
        let mut bytes = Vec::new();
        File::open(&other)?.take(MAX_FILE).read_to_end(&mut bytes)?;
        if !compare(&File::open(&own)?, &bytes)?.1 {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Looks at both files completely. They are held until the first one was moved.
fn check(pair: &Pair, is_good: &dyn Fn(&[u8]) -> bool) -> Result<[Held; 2], Refusal> {
    let Pair {
        gone,
        kept,
        identical,
        decode,
    } = pair;
    let held = Held::new(gone, true)?;
    let other = Held::new(kept, false)?;
    let failed = |error: io::Error| skip(&gone.path, error);
    let real = |path: &Path| path.canonicalize().map_err(failed);
    if held.identity == other.identity || real(&gone.path)? == real(&kept.path)? {
        return Err(skip(&gone.path, "it is the same file under another name"));
    }
    let mut bytes = Vec::with_capacity(kept.size as usize);
    let mut reader = (&other.file).take(MAX_FILE);
    reader.read_to_end(&mut bytes).map_err(failed)?;
    if half(blake3::hash(&bytes)) != kept.content {
        return Err(skip(&gone.path, "the file that would stay has changed"));
    }
    // One that was found to be good has not changed since. If it is to stand for another
    // file, that is not enough.
    if *decode && !(*identical && kept.good || is_good(&bytes)) {
        return Err(skip(&gone.path, "the file that would stay is damaged"));
    }
    let (content, same) = compare(&held.file, &bytes).map_err(failed)?;
    if content != gone.content {
        return Err(skip(&gone.path, "it has changed since it was read"));
    }
    if *identical && !same {
        return Err(skip(&gone.path, "it is not identical any more"));
    }
    if !has_same_beside(&gone.path, &kept.path).map_err(failed)? {
        let why = "a file of another program or a video belongs to it";
        return Err(skip(&gone.path, why));
    }
    Ok([held, other])
}

/// Moves a photo to the bin, and its RAW file. `is_good` tells whether the bytes of a file
/// can be shown.
pub(crate) fn remove(step: &Step, bin: &mut dyn Bin, is_good: &dyn Fn(&[u8]) -> bool) -> Moved {
    let mut out = Moved::default();
    out.refusal = try_remove(step, bin, is_good, &mut out).err();
    out
}

fn try_remove(
    step: &Step,
    bin: &mut dyn Bin,
    is_good: &dyn Fn(&[u8]) -> bool,
    out: &mut Moved,
) -> Result<(), Refusal> {
    // All of them first, so that a photo does not go without its RAW file.
    let mut all = Vec::new();
    for pair in &step.pairs {
        all.push(check(pair, is_good)?);
    }
    for (Pair { gone, kept, .. }, [held, other]) in step.pairs.iter().zip(&all) {
        bin.takes(&gone.path, gone.size).map_err(Refusal::Stop)?;
        other.is_still_there(kept, false)?;
        held.is_still_there(gone, true)?;
        let result = bin.put(&gone.path);
        // Not if its folder is gone as well, because then its disk has left.
        let is_gone = was_moved(&gone.path);
        if other.is_still_there(kept, false).is_err() {
            return Err(Refusal::Stop(format!(
                "{} should have stayed, but it has changed. Please look at it, and at the \
                 recycle bin",
                kept.path.display()
            )));
        }
        match (result, is_gone) {
            (Ok(()), true) => {
                out.files += 1;
                out.bytes += gone.size;
            }
            (Ok(()), false) => return Err(skip(&gone.path, "it could not be moved")),
            (Err(refusal), false) => return Err(refusal),
            (Err(_), true) => {
                out.files += 1;
                out.bytes += gone.size;
                return Err(Refusal::Stop(format!(
                    "{} is gone, but the system does not say that it is in the recycle bin. \
                     {} is an equal copy",
                    gone.path.display(),
                    kept.path.display()
                )));
            }
        }
    }
    Ok(())
}

/// Looks before the first file is moved whether there is room for all of them, a folder of
/// the library at a time.
pub(crate) fn has_room(steps: &[Step], bin: &mut dyn Bin) -> Result<(), String> {
    let mut totals: Vec<(&Step, u64)> = Vec::new();
    for step in steps {
        let size: u64 = step.pairs.iter().map(|pair| pair.gone.size).sum();
        match totals.iter_mut().find(|(s, _)| s.folder == step.folder) {
            Some((_, total)) => *total += size,
            None => totals.push((step, size)),
        }
    }
    for (step, total) in totals {
        let path = &step.pairs[0].gone.path;
        // One that is gone by now is told later.
        if path.exists() {
            bin.takes(path, total)?;
        }
    }
    Ok(())
}

#[cfg(windows)]
mod system {
    use super::{Bin, Refusal};
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::fs::File;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use windows::core::{implement, w, Error, Ref, Result, HRESULT, HSTRING, PCWSTR};
    use windows::Win32::Foundation::{E_ABORT, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetFileInformationByHandle,
        GetVolumeNameForVolumeMountPointW, GetVolumePathNameW, BY_HANDLE_FILE_INFORMATION,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    };
    use windows::Win32::System::Registry::{
        RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD,
    };
    use windows::Win32::UI::Shell::{
        FileOperation, IFileOperation, IFileOperationProgressSink, IFileOperationProgressSink_Impl,
        IShellItem, SHCreateItemFromParsingName, SHQueryRecycleBinW, FOFX_EARLYFAILURE,
        FOFX_RECYCLEONDELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI,
        FOF_NO_CONNECTED_ELEMENTS, FOF_SILENT, SHQUERYRBINFO, SIGDN_FILESYSPATH,
    };

    const REMOVABLE: u32 = 2;
    const FIXED: u32 = 3;
    const NETWORK: u32 = 4;
    /// `TSF_DELETE_RECYCLE_IF_POSSIBLE`: the file goes to the bin. Without it, Windows is
    /// about to delete it for good.
    const TO_BIN: u32 = 0x80;

    pub fn identity(file: &File) -> io::Result<(u64, u64)> {
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the file is open, and the pointer is to a local.
        unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }?;
        let index = (info.nFileIndexHigh as u64) << 32 | info.nFileIndexLow as u64;
        Ok((info.dwVolumeSerialNumber.into(), index))
    }

    /// Ends with a zero.
    fn wide(path: &Path) -> Vec<u16> {
        // The catalog has `/` in names, which only some functions of Windows take.
        let path: PathBuf = path.components().collect();
        path.as_os_str().encode_wide().chain([0]).collect()
    }

    fn number(root: HKEY, key: &str, name: PCWSTR) -> Option<u32> {
        let (mut value, mut size) = (0u32, 4);
        let to = (&raw mut value).cast();
        let key = HSTRING::from(key);
        // SAFETY: only four bytes are written, as the size says, into a local.
        let result = unsafe {
            RegGetValueW(
                root,
                &key,
                name,
                RRF_RT_REG_DWORD,
                None,
                Some(to),
                Some(&mut size),
            )
        };
        result.is_ok().then_some(value)
    }

    /// How much the bin of a drive holds, and what is in it.
    #[derive(Clone, Copy, Debug)]
    pub struct Room {
        most: u64,
        used: u64,
    }

    impl Room {
        fn of(root: &[u16]) -> std::result::Result<Self, String> {
            let root = PCWSTR(root.as_ptr());
            // SAFETY: the name ends with a zero, here and below.
            match unsafe { GetDriveTypeW(root) } {
                FIXED => {}
                NETWORK => return Err("Network drives have no recycle bin".into()),
                REMOVABLE => return Err("Removable drives have no recycle bin".into()),
                _ => return Err("This drive has no recycle bin".into()),
            }
            let unknown = || "It is not known whether this drive has a recycle bin".to_owned();
            // Names like `\\?\Volume{GUID}\` have 49 letters.
            let mut name = [0; 64];
            // SAFETY: the buffer is a local.
            unsafe { GetVolumeNameForVolumeMountPointW(root, &mut name) }.map_err(|_| unknown())?;
            let name = String::from_utf16_lossy(&name);
            let id = name.find('{').zip(name.find('}'));
            let id = id.map(|(from, to)| &name[from..=to]).ok_or_else(unknown)?;

            const EXPLORER: &str = r"Software\Microsoft\Windows\CurrentVersion";
            let policy = format!(r"{EXPLORER}\Policies\Explorer");
            let bins = format!(r"{EXPLORER}\Explorer\BitBucket");
            let volume = format!(r"{bins}\Volume\{id}");
            let is_off = |root, key: &str, name| number(root, key, name).is_some_and(|n| n != 0);
            if is_off(HKEY_CURRENT_USER, &volume, w!("NukeOnDelete"))
                || is_off(HKEY_CURRENT_USER, &policy, w!("NoRecycleFiles"))
                || is_off(HKEY_LOCAL_MACHINE, &policy, w!("NoRecycleFiles"))
            {
                return Err("The recycle bin of this drive is turned off".into());
            }
            let most = match number(HKEY_CURRENT_USER, &volume, w!("MaxCapacity")) {
                Some(megabytes) => (megabytes as u64) << 20,
                None => {
                    let mut total = 0;
                    // SAFETY: the pointer is to a local.
                    unsafe { GetDiskFreeSpaceExW(root, None, Some(&mut total), None) }
                        .map_err(|_| unknown())?;
                    // Windows takes at least this part of a drive.
                    total / 20
                }
            };
            let mut info = SHQUERYRBINFO {
                cbSize: size_of::<SHQUERYRBINFO>() as u32,
                ..Default::default()
            };
            // Fails for one that was never used.
            // SAFETY: the pointer is to a local that knows its size.
            let _ = unsafe { SHQueryRecycleBinW(root, &mut info) };
            Ok(Self {
                most,
                used: info.i64Size.max(0) as u64,
            })
        }

        fn takes(&self, size: u64) -> std::result::Result<(), String> {
            // Older files in it would be deleted for good to make room.
            if self.used.saturating_add(size) > self.most {
                let gigabytes = |bytes: u64| bytes as f64 / 1e9;
                return Err(format!(
                    "The recycle bin is too small: {:.1} of {:.1} GB are used, and {:.1} GB \
                     are to be moved there. Please empty it or make it larger",
                    gigabytes(self.used),
                    gigabytes(self.most),
                    gigabytes(size)
                ));
            }
            Ok(())
        }
    }

    /// Ends COM on this thread. Not for other threads, because of the pointer.
    struct Com(std::marker::PhantomData<*const ()>);

    impl Com {
        fn start() -> Result<Self> {
            // SAFETY: ended by the same thread when this is dropped.
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }
                .ok()?;
            Ok(Self(Default::default()))
        }
    }

    impl Drop for Com {
        fn drop(&mut self) {
            // SAFETY: started by this thread.
            unsafe { CoUninitialize() };
        }
    }

    pub struct RecycleBin {
        rooms: HashMap<Vec<u16>, std::result::Result<Room, String>>,
        /// Where the last file is now.
        pub last: Option<PathBuf>,
        _com: Com,
    }

    pub fn open() -> std::result::Result<Box<dyn Bin>, String> {
        Ok(Box::new(RecycleBin::new()?))
    }

    impl RecycleBin {
        pub fn new() -> std::result::Result<Self, String> {
            let com = Com::start();
            Ok(Self {
                rooms: HashMap::new(),
                last: None,
                _com: com.map_err(|error| format!("The recycle bin cannot be used: {error}"))?,
            })
        }

        fn room(&mut self, path: &Path) -> &mut std::result::Result<Room, String> {
            let path = wide(path);
            let mut root = vec![0; path.len().max(260) + 1];
            // SAFETY: the name ends with a zero, and the length of the buffer is passed.
            let found = unsafe { GetVolumePathNameW(PCWSTR(path.as_ptr()), &mut root) };
            let end = root.iter().position(|&c| c == 0).unwrap_or(0);
            root.truncate(end + 1);
            self.rooms
                .entry(root)
                .or_insert_with_key(|root| match found {
                    Ok(()) => Room::of(root),
                    Err(error) => Err(error.to_string()),
                })
        }
    }

    /// What Windows has said about the file.
    #[derive(Default)]
    struct Said {
        for_good: bool,
        now_at: Option<PathBuf>,
        error: Option<Error>,
    }

    #[implement(IFileOperationProgressSink)]
    struct Sink(Rc<RefCell<Said>>);

    #[allow(non_snake_case)]
    impl IFileOperationProgressSink_Impl for Sink_Impl {
        fn PreDeleteItem(&self, flags: u32, _: Ref<IShellItem>) -> Result<()> {
            if flags & TO_BIN == 0 {
                self.0.borrow_mut().for_good = true;
                return Err(E_ABORT.into());
            }
            Ok(())
        }

        fn PostDeleteItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            result: HRESULT,
            new: Ref<IShellItem>,
        ) -> Result<()> {
            let mut said = self.0.borrow_mut();
            said.error = result.ok().err();
            if let Some(new) = new.as_ref() {
                // SAFETY: the text ends with a zero, and is freed once.
                said.now_at = unsafe {
                    new.GetDisplayName(SIGDN_FILESYSPATH).ok().map(|name| {
                        let path = name.to_string().unwrap_or_default();
                        CoTaskMemFree(Some(name.0.cast()));
                        path.into()
                    })
                };
            }
            Ok(())
        }

        fn StartOperations(&self) -> Result<()> {
            Ok(())
        }
        fn FinishOperations(&self, _: HRESULT) -> Result<()> {
            Ok(())
        }
        // Nothing else was asked for.
        fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
            Err(E_ABORT.into())
        }
        fn PostRenameItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> Result<()> {
            Ok(())
        }
        fn PreMoveItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
        ) -> Result<()> {
            Err(E_ABORT.into())
        }
        fn PostMoveItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> Result<()> {
            Ok(())
        }
        fn PreCopyItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
        ) -> Result<()> {
            Err(E_ABORT.into())
        }
        fn PostCopyItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> Result<()> {
            Ok(())
        }
        fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
            Err(E_ABORT.into())
        }
        fn PostNewItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: &PCWSTR,
            _: u32,
            _: HRESULT,
            _: Ref<IShellItem>,
        ) -> Result<()> {
            Ok(())
        }
        fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> {
            Ok(())
        }
        fn ResetTimer(&self) -> Result<()> {
            Ok(())
        }
        fn PauseTimer(&self) -> Result<()> {
            Ok(())
        }
        fn ResumeTimer(&self) -> Result<()> {
            Ok(())
        }
    }

    fn put(file: &Path, said: &Rc<RefCell<Said>>) -> Result<()> {
        let name = wide(file);
        let flags = FOF_ALLOWUNDO
            | FOFX_RECYCLEONDELETE
            | FOF_NOCONFIRMATION
            | FOF_SILENT
            | FOF_NOERRORUI
            | FOF_NO_CONNECTED_ELEMENTS
            | FOFX_EARLYFAILURE;
        let sink: IFileOperationProgressSink = Sink(said.clone()).into();
        // SAFETY: COM runs on this thread for as long as the bin exists, and the name ends
        // with a zero.
        unsafe {
            let operation: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            operation.SetOperationFlags(flags)?;
            let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None)?;
            operation.DeleteItem(&item, &sink)?;
            operation.PerformOperations()?;
            if operation.GetAnyOperationsAborted()?.as_bool() {
                return Err(E_ABORT.into());
            }
        }
        Ok(())
    }

    impl Bin for RecycleBin {
        fn takes(&mut self, path: &Path, size: u64) -> std::result::Result<(), String> {
            match self.room(path) {
                Ok(room) => room.takes(size),
                Err(why) => Err(why.clone()),
            }
        }

        fn put(&mut self, file: &Path) -> std::result::Result<(), Refusal> {
            self.last = None;
            let size = file.metadata().map_or(0, |info| info.len());
            self.takes(file, size).map_err(Refusal::Stop)?;
            let said = Rc::new(RefCell::new(Said::default()));
            let result = put(file, &said);
            let said = said.take();
            let name = file.display();
            if said.for_good {
                return Err(Refusal::Stop(format!(
                    "Windows would have deleted {name} for good, so it was not touched"
                )));
            }
            if let Some(error) = result.err().or(said.error) {
                return Err(Refusal::Skip(format!("{name}: {error}")));
            }
            if said.now_at.is_none() {
                return Err(Refusal::Stop(format!(
                    "Windows does not say where {name} is now"
                )));
            }
            self.last = said.now_at;
            if let Ok(room) = self.room(file) {
                room.used += size;
            }
            Ok(())
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_bin_that_is_too_small_takes_nothing() {
            let room = Room {
                most: 100,
                used: 60,
            };
            assert_eq!(room.takes(40), Ok(()));
            assert!(room.takes(41).unwrap_err().contains("too small"));
            assert!(room.takes(u64::MAX).is_err());
        }
    }
}

#[cfg(all(unix, not(any(target_vendor = "apple", target_os = "android"))))]
mod system {
    //! The trash of the freedesktop specification. A file is only ever renamed, which
    //! works within one file system, and is never copied or deleted.

    use super::{trash_info, Bin, Refusal};
    use std::fs::{self, DirBuilder, File};
    use std::io::{self, ErrorKind, Write};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    use std::path::{Path, PathBuf};
    use std::time::SystemTime;

    pub(super) use super::unix_identity as identity;

    struct Trash;

    pub fn open() -> Result<Box<dyn Bin>, String> {
        Ok(Box::new(Trash))
    }

    fn device(path: &Path) -> io::Result<u64> {
        Ok(path.symlink_metadata()?.dev())
    }

    /// The trash in the home folder, if it is or would be on this device.
    fn at_home(wanted: u64) -> Option<PathBuf> {
        let absolute = |name| {
            let path = PathBuf::from(std::env::var_os(name)?);
            path.is_absolute().then_some(path)
        };
        let data = absolute("XDG_DATA_HOME");
        let data = data.or_else(|| Some(absolute("HOME")?.join(".local/share")))?;
        let there = data.ancestors().find(|path| path.exists())?;
        (device(there).ok()? == wanted).then(|| data.join("Trash"))
    }

    /// The folder for a file, and the one that paths in it are relative to.
    fn find(file: &Path) -> io::Result<(PathBuf, Option<PathBuf>)> {
        let wanted = device(file)?;
        if let Some(home) = at_home(wanted) {
            return Ok((home, None));
        }
        let real = file.parent().unwrap_or(file).canonicalize()?;
        let same = |path: &&Path| device(path).is_ok_and(|other| other == wanted);
        let top = real.ancestors().take_while(same).last();
        let top = top.ok_or(ErrorKind::NotFound)?.to_owned();
        // This process belongs to the user.
        let user = fs::metadata("/proc/self")?.uid();
        let shared = top.join(".Trash");
        let usable = shared
            .symlink_metadata()
            .is_ok_and(|info| info.is_dir() && info.permissions().mode() & 0o1000 != 0);
        let trash = match usable {
            true => shared.join(user.to_string()),
            false => top.join(format!(".Trash-{user}")),
        };
        Ok((trash, Some(top)))
    }

    fn put(file: &Path) -> io::Result<()> {
        let (trash, top) = find(file)?;
        let mut builder = DirBuilder::new();
        builder.recursive(true).mode(0o700);
        let [files, infos] = ["files", "info"].map(|name| trash.join(name));
        builder.create(&files)?;
        builder.create(&infos)?;
        // Otherwise renaming would not be possible, or a link leads elsewhere.
        if device(&files)? != device(file)? {
            return Err(ErrorKind::CrossesDevices.into());
        }
        let folder = file.parent().ok_or(ErrorKind::InvalidInput)?;
        let name = file.file_name().ok_or(ErrorKind::InvalidInput)?;
        let real = folder.canonicalize()?.join(name);
        let shown = match &top {
            Some(top) => real
                .strip_prefix(top)
                .map_err(|_| ErrorKind::InvalidInput)?,
            None => &real,
        };
        let text = trash_info(shown.as_os_str().as_encoded_bytes(), SystemTime::now());
        let (stem, end) = (
            file.file_stem().unwrap_or_default().to_string_lossy(),
            file.extension().map(|end| end.to_string_lossy()),
        );
        let end = end.map_or(String::new(), |end| format!(".{end}"));
        for number in 1..100_000 {
            let name = match number {
                1 => format!("{stem}{end}"),
                n => format!("{stem}.{n}{end}"),
            };
            let info = infos.join(format!("{name}.trashinfo"));
            // This reserves the name.
            let created = File::options().write(true).create_new(true).open(&info);
            let mut created = match created {
                Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
                other => other?,
            };
            let target = files.join(&name);
            let done = match target.symlink_metadata() {
                // Left there without a description.
                Ok(_) => {
                    fs::remove_file(&info)?;
                    continue;
                }
                Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
                Err(_) => created
                    .write_all(text.as_bytes())
                    .and_then(|()| created.sync_all())
                    .and_then(|()| fs::rename(file, &target)),
            };
            if done.is_err() {
                let _ = fs::remove_file(&info);
            }
            return done;
        }
        Err(ErrorKind::AlreadyExists.into())
    }

    impl Bin for Trash {
        fn takes(&mut self, path: &Path, _: u64) -> Result<(), String> {
            let found = find(path).map(drop);
            found.map_err(|error| format!("This drive has no trash: {error}"))
        }

        fn put(&mut self, file: &Path) -> Result<(), Refusal> {
            put(file).map_err(|error| Refusal::Skip(format!("{}: {error}", file.display())))
        }
    }
}

#[cfg(target_os = "macos")]
mod system {
    use super::{Bin, Refusal};
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    use std::path::Path;

    pub(super) use super::unix_identity as identity;

    struct Trash;

    pub fn open() -> Result<Box<dyn Bin>, String> {
        Ok(Box::new(Trash))
    }

    impl Bin for Trash {
        /// The system moves files to the trash or does nothing, and says so.
        fn takes(&mut self, _: &Path, _: u64) -> Result<(), String> {
            Ok(())
        }

        fn put(&mut self, file: &Path) -> Result<(), Refusal> {
            let refuse = |why: String| Refusal::Skip(format!("{}: {why}", file.display()));
            let name = file.to_str().ok_or_else(|| refuse("unusual name".into()))?;
            let url = NSURL::fileURLWithPath(&NSString::from_str(name));
            let manager = NSFileManager::defaultManager();
            manager
                .trashItemAtURL_resultingItemURL_error(&url, None)
                .map_err(|error| refuse(error.localizedDescription().to_string()))
        }
    }
}

#[cfg(any(
    target_os = "android",
    all(target_vendor = "apple", not(target_os = "macos"))
))]
mod system {
    use super::Bin;

    pub(super) use super::unix_identity as identity;

    pub fn open() -> Result<Box<dyn Bin>, String> {
        Err("This system has no recycle bin".into())
    }
}

/// Tells files on the disks of this computer apart: the number of the disk, and that of the
/// file on it.
pub(crate) fn identity(file: &File) -> io::Result<(u64, u64)> {
    #[cfg(windows)]
    return system::identity(file);
    #[cfg(unix)]
    unix_identity(file)
}

#[cfg(unix)]
fn unix_identity(file: &File) -> io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let info = file.metadata()?;
    Ok((info.dev(), info.ino()))
}

/// Says where a file in the trash was, for other programs. The time is that of Greenwich.
#[cfg(any(
    test,
    all(unix, not(any(target_vendor = "apple", target_os = "android")))
))]
fn trash_info(path: &[u8], now: std::time::SystemTime) -> String {
    let mut name = String::new();
    for &byte in path {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => {
                name.push(byte.into())
            }
            _ => name += &format!("%{byte:02X}"),
        }
    }
    let since = now.duration_since(std::time::UNIX_EPOCH);
    let seconds = since.map_or(0, |since| since.as_secs() as i64);
    let day = memories_cluster::Criterion::Day
        .date_label(seconds.div_euclid(86_400))
        .unwrap_or_default();
    let second = seconds.rem_euclid(86_400);
    let (hour, minute, second) = (second / 3600, second / 60 % 60, second % 60);
    format!("[Trash Info]\nPath={name}\nDeletionDate={day}T{hour:02}:{minute:02}:{second:02}\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_catalog::FileRecord;
    use memories_core::{FolderId, PhotoId};
    use std::fs;

    /// Moves files into a folder of the test.
    struct Fake {
        folder: PathBuf,
        /// Files that it takes before it fails.
        left: usize,
        refuses: Option<String>,
        /// Runs just before a file is moved.
        before: Option<Box<dyn Fn()>>,
        /// Loses files instead of keeping them, and says so.
        loses: bool,
    }

    impl Bin for Fake {
        fn takes(&mut self, _: &Path, _: u64) -> Result<(), String> {
            self.refuses.clone().map_or(Ok(()), Err)
        }

        fn put(&mut self, file: &Path) -> Result<(), Refusal> {
            if let Some(before) = &self.before {
                before();
            }
            if self.left == 0 {
                return Err(skip(file, "in use"));
            }
            self.left -= 1;
            let count = fs::read_dir(&self.folder).unwrap().count();
            let target = self.folder.join(format!("{count}"));
            fs::rename(file, target).map_err(|error| skip(file, error))?;
            match self.loses {
                true => Err(skip(file, "nobody knows")),
                false => Ok(()),
            }
        }
    }

    struct Test {
        dir: tempfile::TempDir,
        bin: Fake,
    }

    fn known(path: &Path) -> Seen {
        let info = path.metadata().unwrap();
        Seen {
            path: path.into(),
            size: info.len(),
            modified: modified(&info),
            content: half(blake3::hash(&fs::read(path).unwrap())),
            good: false,
        }
    }

    impl Test {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            for folder in ["a", "b", "bin"] {
                fs::create_dir(dir.path().join(folder)).unwrap();
            }
            let bin = Fake {
                folder: dir.path().join("bin"),
                left: usize::MAX,
                refuses: None,
                before: None,
                loses: false,
            };
            Self { dir, bin }
        }

        fn path(&self, name: &str) -> PathBuf {
            self.dir.path().join(name)
        }

        fn write(&self, name: &str, text: &str) -> Seen {
            let path = self.path(name);
            fs::write(&path, text).unwrap();
            known(&path)
        }

        /// `a/1.jpg` stays and `b/1.jpg` goes.
        fn step(&self, kept: &str, gone: &str) -> Step {
            let kept = self.write("a/1.jpg", kept);
            let gone = self.write("b/1.jpg", gone);
            let identical = kept.content == gone.content;
            Step {
                photo: PhotoId(2),
                folder: FolderId(1),
                record: FileRecord {
                    id: PhotoId(2),
                    path: "b/1.jpg".into(),
                    raw: None,
                    file_size: gone.size,
                    modified: gone.modified,
                    missing: false,
                },
                pairs: vec![Pair {
                    gone,
                    kept,
                    identical,
                    decode: true,
                }],
                heir: PhotoId(1),
                shown: None,
            }
        }

        fn remove(&mut self, step: &Step) -> Moved {
            remove(step, &mut self.bin, &|bytes| bytes != b"damaged")
        }

        /// Nothing was moved, and the next file may go.
        fn skips(&mut self, step: &Step, why: &str) {
            let moved = self.remove(step);
            let Some(Refusal::Skip(text)) = &moved.refusal else {
                panic!("{moved:?}");
            };
            assert!(text.contains(why), "{text}");
            assert_eq!(moved.files, 0);
            assert_eq!(fs::read_dir(self.path("bin")).unwrap().count(), 0);
        }
    }

    #[test]
    fn an_identical_file_goes_to_the_bin() {
        let mut test = Test::new();
        let step = test.step("same", "same");
        let moved = test.remove(&step);
        assert_eq!((moved.files, moved.bytes, moved.refusal), (1, 4, None));
        assert!(!test.path("b/1.jpg").exists());
        assert_eq!(fs::read(test.path("a/1.jpg")).unwrap(), b"same");
        assert_eq!(fs::read(test.path("bin/0")).unwrap(), b"same");
    }

    #[test]
    fn a_file_that_has_changed_stays() {
        // Another size, the same size, and only another time.
        for text in ["longer", "SAME", "same"] {
            for file in ["a/1.jpg", "b/1.jpg"] {
                let mut test = Test::new();
                let step = test.step("same", "same");
                let path = test.path(file);
                fs::write(&path, text).unwrap();
                let later = std::time::SystemTime::now() + std::time::Duration::from_secs(9);
                let file = File::options().write(true).open(&path).unwrap();
                file.set_modified(later).unwrap();
                drop(file);
                test.skips(&step, "changed");
            }
        }
    }

    #[test]
    fn a_change_that_the_time_does_not_show_is_found() {
        for (file, why) in [("a/1.jpg", "stay has changed"), ("b/1.jpg", "changed")] {
            let mut test = Test::new();
            let step = test.step("same", "same");
            let path = test.path(file);
            let time = path.metadata().unwrap().modified().unwrap();
            fs::write(&path, "SAME").unwrap();
            let changed = File::options().write(true).open(&path).unwrap();
            changed.set_modified(time).unwrap();
            drop(changed);
            test.skips(&step, why);
        }
    }

    #[test]
    fn without_the_one_that_stays_nothing_goes() {
        let mut test = Test::new();
        let step = test.step("same", "same");
        fs::remove_file(test.path("a/1.jpg")).unwrap();
        test.skips(&step, "a");
        assert!(test.path("b/1.jpg").exists());
    }

    #[test]
    fn a_damaged_file_replaces_nothing() {
        let mut test = Test::new();
        for gone in ["damaged", "other"] {
            let step = test.step("damaged", gone);
            test.skips(&step, "damaged");
        }
        // It was looked at before. That is enough only for the same bytes.
        let mut step = test.step("damaged", "other");
        step.pairs[0].kept.good = true;
        test.skips(&step, "damaged");
        let step = test.step("large", "small");
        assert_eq!(test.remove(&step).files, 1);
    }

    #[test]
    fn a_file_is_no_copy_of_itself() {
        let mut test = Test::new();
        let mut step = test.step("same", "same");
        fs::remove_file(test.path("b/1.jpg")).unwrap();
        fs::hard_link(test.path("a/1.jpg"), test.path("b/1.jpg")).unwrap();
        step.pairs[0].gone = known(&test.path("b/1.jpg"));
        test.skips(&step, "same file");
        step.pairs[0].gone = step.pairs[0].kept.clone();
        test.skips(&step, "same file");
    }

    #[test]
    fn files_of_other_programs_are_not_left_alone() {
        for name in ["1.xmp", "1.jpg.xmp", "1.MOV"] {
            let mut test = Test::new();
            let step = test.step("same", "same");
            test.write(&format!("b/{name}"), "stars");
            test.skips(&step, "another program");
            test.write(&format!("a/{name}"), "other");
            test.skips(&step, "another program");
            // The same one is beside the other file.
            test.write(&format!("a/{name}"), "stars");
            assert_eq!(test.remove(&step).files, 1);
            assert!(test.path(&format!("b/{name}")).exists());
        }
    }

    #[test]
    fn a_photo_goes_only_with_its_raw_file() {
        let mut test = Test::new();
        let mut step = test.step("same", "same");
        step.pairs.push(Pair {
            gone: test.write("b/1.cr2", "raw"),
            kept: test.write("a/1.cr2", "raw"),
            identical: true,
            decode: false,
        });
        let good = step.clone();
        // The RAW file that would stay is another one now.
        step.pairs[1].kept = test.write("a/1.cr2", "RAW");
        test.skips(&step, "not identical");
        assert!(test.path("b/1.jpg").exists());

        let mut step = good;
        step.pairs[1].kept = test.write("a/1.cr2", "raw");
        // Only the first one can be moved. The other one is not lost, but stays.
        test.bin.left = 1;
        let moved = test.remove(&step);
        assert_eq!(moved.files, 1);
        assert!(matches!(moved.refusal, Some(Refusal::Skip(_))));
        assert!(test.path("b/1.cr2").exists() && test.path("a/1.cr2").exists());
    }

    #[test]
    fn a_bin_that_deletes_for_good_stops_everything() {
        let mut test = Test::new();
        let step = test.step("same", "same");
        test.bin.refuses = Some("no bin".into());
        assert_eq!(
            has_room(std::slice::from_ref(&step), &mut test.bin),
            Err("no bin".into())
        );
        let stop = Some(Refusal::Stop("no bin".into()));
        assert_eq!(test.remove(&step).refusal, stop);
        assert!(test.path("b/1.jpg").exists());

        test.bin.refuses = None;
        test.bin.loses = true;
        let moved = test.remove(&step);
        assert_eq!(moved.files, 1);
        assert!(matches!(moved.refusal, Some(Refusal::Stop(_))), "{moved:?}");
    }

    #[test]
    fn a_loss_of_the_one_that_stays_stops_everything() {
        let mut test = Test::new();
        let step = test.step("same", "same");
        let path = test.path("a/1.jpg");
        test.bin.before = Some(Box::new(move || {
            // Windows does not allow this while it is held.
            let _ = fs::remove_file(&path);
        }));
        let moved = test.remove(&step);
        if cfg!(windows) {
            assert_eq!((moved.files, moved.refusal), (1, None));
            assert!(test.path("a/1.jpg").exists());
        } else {
            assert!(matches!(moved.refusal, Some(Refusal::Stop(_))));
        }
    }

    #[test]
    fn the_trash_of_linux_says_where_a_file_was() {
        let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_717_417_805);
        assert_eq!(
            trash_info("/fotos/M\u{fc}nchen 1%.jpg".as_bytes(), time),
            "[Trash Info]\nPath=/fotos/M%C3%BCnchen%201%25.jpg\n\
             DeletionDate=2024-06-03T12:30:05\n"
        );
    }

    /// Uses the real recycle bin, with a file of its own, and takes it out again:
    /// `cargo test -p memories-engine --lib real_recycle_bin -- --ignored`
    #[cfg(windows)]
    #[test]
    #[ignore = "uses the recycle bin of this computer"]
    fn the_real_recycle_bin_takes_a_file() {
        let test = Test::new();
        let text = format!("test {}", std::process::id());
        let step = test.step(&text, &text);
        let mut bin = system::RecycleBin::new().unwrap();
        has_room(std::slice::from_ref(&step), &mut bin).unwrap();
        let moved = remove(&step, &mut bin, &|_| true);
        assert_eq!((moved.files, moved.refusal), (1, None));
        assert!(!test.path("b/1.jpg").exists());
        assert!(test.path("a/1.jpg").exists());
        // It is there, whole, and not deleted.
        let now = bin.last.clone().unwrap();
        assert!(
            now.iter().any(|name| name.to_str().is_some_and(is_bin)),
            "{now:?}"
        );
        assert_eq!(fs::read_to_string(&now).unwrap(), text);
        // Nobody else needs it. The second file describes the first one.
        let name = now.file_name().unwrap().to_str().unwrap();
        assert!(name.starts_with("$R"), "{name}");
        fs::remove_file(now.with_file_name(name.replacen("$R", "$I", 1))).unwrap();
        fs::remove_file(&now).unwrap();

        // A place without a recycle bin takes nothing.
        let network = Path::new(r"\\localhost\nothing\a.jpg");
        assert!(bin.takes(network, 1).is_err());
        assert!(bin.takes(&test.path("a"), u64::MAX).is_err());
    }
}
