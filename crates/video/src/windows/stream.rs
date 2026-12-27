//! Gives Media Foundation a file in which something is hidden. It cannot write to it.

use super::text;
use std::io::{Read, Seek, SeekFrom};
use std::sync::{Mutex, PoisonError};
use windows::core::{implement, Ref, Result, HRESULT};
use windows::Win32::Foundation::{E_NOTIMPL, STG_E_ACCESSDENIED, STG_E_READFAULT, S_FALSE, S_OK};
use windows::Win32::Media::MediaFoundation::{IMFByteStream, MFCreateMFByteStreamOnStream};
use windows::Win32::System::Com::{
    ISequentialStream_Impl, IStream, IStream_Impl, LOCKTYPE, STATFLAG, STATSTG, STGC, STGTY_STREAM,
    STREAM_SEEK, STREAM_SEEK_CUR, STREAM_SEEK_END, STREAM_SEEK_SET,
};

/// A file, or what is made from one while it is read.
pub trait Readable: Read + Seek + Send {}
impl<T: Read + Seek + Send> Readable for T {}

#[implement(IStream)]
struct Stream {
    file: Mutex<Box<dyn Readable>>,
    length: u64,
}

pub fn stream(file: Box<dyn Readable>, length: u64) -> std::result::Result<IMFByteStream, String> {
    let file = Mutex::new(file);
    let stream: IStream = Stream { file, length }.into();
    // SAFETY: the stream is valid, and Media Foundation keeps it as long as it needs it.
    unsafe { MFCreateMFByteStreamOnStream(&stream) }.map_err(text)
}

impl ISequentialStream_Impl for Stream_Impl {
    fn Read(&self, to: *mut core::ffi::c_void, count: u32, got: *mut u32) -> HRESULT {
        if to.is_null() {
            return STG_E_READFAULT;
        }
        // SAFETY: whoever calls this has room for so many bytes. They are set, so that nobody
        // reads what is not there.
        let out = unsafe {
            to.cast::<u8>().write_bytes(0, count as usize);
            std::slice::from_raw_parts_mut(to.cast::<u8>(), count as usize)
        };
        let mut file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        let mut all = 0;
        let mut failed = false;
        while all < out.len() {
            match file.read(&mut out[all..]) {
                Ok(0) => break,
                Ok(count) => all += count,
                Err(_) => {
                    failed = true;
                    break;
                }
            }
        }
        if !got.is_null() {
            // SAFETY: not null, so it is a place for the number.
            unsafe { got.write(all as u32) };
        }
        match () {
            _ if failed && all == 0 => STG_E_READFAULT,
            _ if all < out.len() => S_FALSE,
            _ => S_OK,
        }
    }

    fn Write(&self, _: *const core::ffi::c_void, _: u32, _: *mut u32) -> HRESULT {
        STG_E_ACCESSDENIED
    }
}

impl IStream_Impl for Stream_Impl {
    fn Seek(&self, by: i64, from: STREAM_SEEK, now: *mut u64) -> Result<()> {
        let to = match from {
            STREAM_SEEK_SET => SeekFrom::Start(by as u64),
            STREAM_SEEK_CUR => SeekFrom::Current(by),
            STREAM_SEEK_END => SeekFrom::End(by),
            _ => return Err(E_NOTIMPL.into()),
        };
        let mut file = self.file.lock().unwrap_or_else(PoisonError::into_inner);
        let at = file.seek(to).map_err(|_| STG_E_READFAULT)?;
        if !now.is_null() {
            // SAFETY: not null, so it is a place for the number.
            unsafe { now.write(at) };
        }
        Ok(())
    }

    fn Stat(&self, about: *mut STATSTG, _: &STATFLAG) -> Result<()> {
        let known = STATSTG {
            r#type: STGTY_STREAM.0 as u32,
            cbSize: self.length,
            ..Default::default()
        };
        // SAFETY: whoever calls this has room for it.
        unsafe { about.write(known) };
        Ok(())
    }

    fn SetSize(&self, _: u64) -> Result<()> {
        Err(STG_E_ACCESSDENIED.into())
    }

    fn CopyTo(&self, _: Ref<IStream>, _: u64, _: *mut u64, _: *mut u64) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Commit(&self, _: &STGC) -> Result<()> {
        Ok(())
    }

    fn Revert(&self) -> Result<()> {
        Ok(())
    }

    fn LockRegion(&self, _: u64, _: u64, _: &LOCKTYPE) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Clone(&self) -> Result<IStream> {
        Err(E_NOTIMPL.into())
    }
}
