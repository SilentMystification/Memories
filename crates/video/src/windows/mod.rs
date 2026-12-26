//! Media Foundation, which comes with Windows: what is needed for pictures of videos.

mod picture;
mod player;

pub use picture::picture;
pub use player::play;

use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::OnceLock;
use windows::core::{Interface, HSTRING, PCWSTR};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11Multithread, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_SDK_VERSION,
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
    manager: IMFDXGIDeviceManager,
}

// SAFETY: the manager is made for many threads, and its device was told to protect itself.
unsafe impl Send for Decoder {}
// SAFETY: as above.
unsafe impl Sync for Decoder {}

impl Decoder {
    fn new() -> windows::core::Result<Self> {
        let mut device = None;
        // SAFETY: all pointers are valid for the calls.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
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
            Ok(Self { manager })
        }
    }

    /// One for all pictures. `None` if there is no such GPU. Then the processor decodes.
    fn shared() -> Option<&'static Self> {
        static SHARED: OnceLock<Option<Decoder>> = OnceLock::new();
        SHARED.get_or_init(|| Self::new().ok()).as_ref()
    }
}

/// Opens a file, only to read it.
fn open(path: &Path) -> Result<IMFByteStream, String> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    let name = HSTRING::from_wide(&wide);
    let (access, mode) = (MF_ACCESSMODE_READ, MF_OPENMODE_FAIL_IF_NOT_EXIST);
    // SAFETY: the name ends with a zero and lives until the call returns.
    let file = unsafe { MFCreateFile(access, mode, MF_FILEFLAGS_NONE, PCWSTR(name.as_ptr())) };
    file.map_err(text)
}
