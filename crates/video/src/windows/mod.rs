//! Media Foundation, which comes with Windows: what is needed for pictures of videos.

mod picture;
mod player;
mod still;
mod stream;

pub use picture::picture;
pub use player::play;
pub use still::still;

/// Of the device that plays. It may be used by any thread, because its device is protected.
#[derive(Clone, Debug)]
pub(crate) struct Texture(pub ID3D11Texture2D);
// SAFETY: textures have no thread of their own, and the device was told that several threads
// use it.
unsafe impl Send for Texture {}
// SAFETY: as above.
unsafe impl Sync for Texture {}

/// Gives back a handle of a shared texture.
pub(crate) fn close(handle: isize) {
    // SAFETY: it belongs to whoever calls this.
    let _ = unsafe { CloseHandle(HANDLE(handle as *mut _)) };
}

use crate::card::Card;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::{Mutex, OnceLock, PoisonError};
use windows::core::{Interface, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11Multithread, ID3D11Texture2D,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Media::MediaFoundation::{
    IMFByteStream, IMFDXGIDeviceManager, MFCreateDXGIDeviceManager, MFCreateFile, MFStartup,
    MFSTARTUP_FULL, MF_ACCESSMODE_READ, MF_FILEFLAGS_NONE, MF_OPENMODE_FAIL_IF_NOT_EXIST,
    MF_VERSION,
};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

fn text(error: windows::core::Error) -> String {
    let message = error.message();
    let message = message.trim();
    match message.is_empty() {
        true => format!("error {:#010x} of Windows", error.code().0),
        false => message.to_owned(),
    }
}

/// Has to be called on each thread before anything else here. Editions of Windows for some
/// countries come without Media Foundation, which is an error then.
fn start() -> Result<(), String> {
    thread_local! {
        static THREAD: () = {
            // It stays like that until the thread ends. A thread that was set up in another
            // way before can be used too.
            // SAFETY: called with valid values.
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        };
    }
    THREAD.with(|()| {});
    static STARTED: OnceLock<Result<(), String>> = OnceLock::new();
    // SAFETY: no conditions. It is never shut down, because other threads may use it.
    let started =
        STARTED.get_or_init(|| unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }.map_err(text));
    started.clone()
}

/// A GPU that decodes videos, apart from the one that draws, so that neither has to wait
/// for locks of the other.
#[derive(Clone)]
struct Decoder {
    device: ID3D11Device,
    manager: IMFDXGIDeviceManager,
}

// SAFETY: the manager is made for many threads, and its device was told to protect itself.
unsafe impl Send for Decoder {}
// SAFETY: as above.
unsafe impl Sync for Decoder {}

impl Decoder {
    fn new() -> windows::core::Result<Self> {
        Self::on(None)
    }

    /// On this card, or on the one that Windows shows first, which in a laptop is often the
    /// slower one.
    fn on(card: Option<Card>) -> windows::core::Result<Self> {
        let adapter = card.map(player::adapter).transpose()?;
        let kind = match adapter {
            Some(_) => D3D_DRIVER_TYPE_UNKNOWN,
            None => D3D_DRIVER_TYPE_HARDWARE,
        };
        let mut device = None;
        // SAFETY: all pointers are valid for the calls.
        unsafe {
            D3D11CreateDevice(
                adapter.as_ref(),
                kind,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )?;
            let device: ID3D11Device = device.ok_or_else(windows::core::Error::empty)?;
            let _ = device
                .cast::<ID3D11Multithread>()?
                .SetMultithreadProtected(true);
            let (mut token, mut manager) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager: IMFDXGIDeviceManager = manager.ok_or_else(windows::core::Error::empty)?;
            manager.ResetDevice(&device, token)?;
            Ok(Self { device, manager })
        }
    }

    /// One for all pictures. After the driver has started again, or if it was forgotten, a new
    /// one.
    fn shared() -> Result<Self, String> {
        let mut shared = SHARED.lock().unwrap_or_else(PoisonError::into_inner);
        // SAFETY: no conditions.
        let works = |own: &&Self| unsafe { own.device.GetDeviceRemovedReason() }.is_ok();
        if let Some(own) = shared.as_ref().filter(works) {
            return Ok(own.clone());
        }
        let new = Self::new().map_err(text)?;
        Ok(shared.insert(new).clone())
    }

    /// It does not answer any more. Those who use it still have it.
    fn forget() {
        // Whoever makes a new one can be stuck as well. Then there is nothing to forget.
        if let Ok(mut shared) = SHARED.try_lock() {
            // Giving it back would ask the same driver.
            std::mem::forget(shared.take());
        }
    }
}

static SHARED: Mutex<Option<Decoder>> = Mutex::new(None);

/// Opens a file, only to read it.
fn open(path: &Path) -> Result<IMFByteStream, String> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    let name = HSTRING::from_wide(&wide);
    let (access, mode) = (MF_ACCESSMODE_READ, MF_OPENMODE_FAIL_IF_NOT_EXIST);
    // SAFETY: the name ends with a zero and lives until the call returns.
    let file = unsafe { MFCreateFile(access, mode, MF_FILEFLAGS_NONE, PCWSTR(name.as_ptr())) };
    file.map_err(text)
}
