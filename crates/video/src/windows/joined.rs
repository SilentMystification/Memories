//! One source of the pictures of a file and of its sound from elsewhere, for the media
//! engine: it asks for it by a name of our own, which only this knows.

use super::text;
use std::sync::{Mutex, PoisonError};
use windows::core::{implement, IUnknown, Interface, OutRef, Ref, Result, BOOL, BSTR, HSTRING};
use windows::Win32::Media::MediaFoundation::{
    IMFAsyncCallback, IMFAsyncResult, IMFByteStream, IMFMediaEngineExtension,
    IMFMediaEngineExtension_Impl, IMFMediaSource, MFCreateAggregateSource, MFCreateAsyncResult,
    MFCreateCollection, MFCreateSourceResolver, MFInvokeCallback, MF_E_UNSUPPORTED_BYTESTREAM_TYPE,
    MF_MEDIA_ENGINE_CANPLAY, MF_MEDIA_ENGINE_CANPLAY_NOT_SUPPORTED, MF_OBJECT_MEDIASOURCE,
    MF_OBJECT_TYPE, MF_RESOLUTION_MEDIASOURCE,
};

/// What the engine is told to play.
pub const NAME: &str = "memories-joined:video";

#[implement(IMFMediaEngineExtension)]
struct Joined {
    /// Each with a name that says what kind of file it is. Taken when it is made.
    parts: Mutex<Vec<(IMFByteStream, HSTRING)>>,
}

pub fn joined(parts: Vec<(IMFByteStream, HSTRING)>) -> IMFMediaEngineExtension {
    Joined {
        parts: Mutex::new(parts),
    }
    .into()
}

fn source(stream: &IMFByteStream, name: &HSTRING) -> Result<IMFMediaSource> {
    // SAFETY: all pointers are valid for the calls.
    unsafe {
        let resolver = MFCreateSourceResolver()?;
        let (mut kind, mut object) = (MF_OBJECT_TYPE::default(), None);
        let flags = MF_RESOLUTION_MEDIASOURCE.0 as u32;
        resolver.CreateObjectFromByteStream(stream, name, flags, None, &mut kind, &mut object)?;
        object.ok_or_else(windows::core::Error::empty)?.cast()
    }
}

impl IMFMediaEngineExtension_Impl for Joined_Impl {
    fn CanPlayType(&self, _: BOOL, _: &BSTR) -> Result<MF_MEDIA_ENGINE_CANPLAY> {
        Ok(MF_MEDIA_ENGINE_CANPLAY_NOT_SUPPORTED)
    }

    fn BeginCreateObject(
        &self,
        url: &BSTR,
        _: Ref<IMFByteStream>,
        kind: MF_OBJECT_TYPE,
        _: OutRef<IUnknown>,
        callback: Ref<IMFAsyncCallback>,
        state: Ref<IUnknown>,
    ) -> Result<()> {
        memories_log::info!("Windows asks for {url}, as kind {}", kind.0);
        if kind != MF_OBJECT_MEDIASOURCE || *url != NAME {
            return Err(MF_E_UNSUPPORTED_BYTESTREAM_TYPE.into());
        }
        let mut parts = self.parts.lock().unwrap_or_else(PoisonError::into_inner);
        // SAFETY: all pointers are valid for the calls.
        let made = (|| unsafe {
            let collection = MFCreateCollection()?;
            for (stream, name) in parts.drain(..) {
                collection.AddElement(&source(&stream, &name)?)?;
            }
            let all = MFCreateAggregateSource(&collection)?;
            MFCreateAsyncResult(&all, callback.as_ref(), state.as_ref())
        })();
        let made: IMFAsyncResult = made.inspect_err(|error| {
            memories_log::warn!(
                "pictures and sound do not go together: {}",
                text(error.clone())
            );
        })?;
        // SAFETY: it was just made for this.
        unsafe { MFInvokeCallback(&made) }
    }

    fn CancelObjectCreation(&self, _: Ref<IUnknown>) -> Result<()> {
        Ok(())
    }

    fn EndCreateObject(&self, result: Ref<IMFAsyncResult>) -> Result<IUnknown> {
        let result = result.ok()?;
        // SAFETY: no conditions.
        unsafe {
            result.GetStatus()?;
            result.GetObject()
        }
    }
}
