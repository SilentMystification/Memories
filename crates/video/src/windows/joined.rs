//! One source of the pictures of a file and of its sound from elsewhere, for the media
//! engine: it asks for it by a name of our own, which only this knows.

use super::text;
use std::sync::{Mutex, PoisonError};
use windows::core::{
    implement, IUnknown, Interface, OutRef, Ref, Result, BOOL, BSTR, GUID, HRESULT, HSTRING,
};
use windows::Win32::Media::MediaFoundation::{
    IMFAsyncCallback, IMFAsyncResult, IMFByteStream, IMFMediaEngineExtension,
    IMFMediaEngineExtension_Impl, IMFMediaEvent, IMFMediaEventGenerator_Impl, IMFMediaSource,
    IMFMediaSource_Impl, IMFPresentationDescriptor, MFCreateAggregateSource, MFCreateAsyncResult,
    MFCreateCollection, MFCreateSourceResolver, MFInvokeCallback,
    MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS, MF_E_UNSUPPORTED_BYTESTREAM_TYPE,
    MF_MEDIA_ENGINE_CANPLAY, MF_MEDIA_ENGINE_CANPLAY_NOT_SUPPORTED, MF_OBJECT_MEDIASOURCE,
    MF_OBJECT_TYPE, MF_RESOLUTION_MEDIASOURCE,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;

/// What the engine is told to play.
pub const NAME: &str = "memories-joined:video";

/// The joined source says that none of its streams is selected, and then the engine plays
/// nothing. This one selects them all, and passes everything else on.
#[implement(IMFMediaSource)]
struct Selected(IMFMediaSource);

impl IMFMediaSource_Impl for Selected_Impl {
    fn GetCharacteristics(&self) -> Result<u32> {
        // SAFETY: no conditions, as for all that is only passed on.
        unsafe { self.0.GetCharacteristics() }
    }

    fn CreatePresentationDescriptor(&self) -> Result<IMFPresentationDescriptor> {
        // SAFETY: no conditions.
        unsafe {
            let about = self.0.CreatePresentationDescriptor()?;
            let count = about.GetStreamDescriptorCount()?;
            for i in 0..count {
                about.SelectStream(i)?;
                let (mut selected, mut one) = (BOOL(0), None);
                about.GetStreamDescriptorByIndex(i, &mut selected, &mut one)?;
                let kind = one.and_then(|one| one.GetMediaTypeHandler().ok());
                let kind = kind.and_then(|kind| kind.GetMajorType().ok());
                memories_log::info!("stream {i} of {count}: {kind:?}, {}", selected.as_bool());
            }
            memories_log::info!("{count} streams");
            Ok(about)
        }
    }

    fn Start(
        &self,
        about: Ref<IMFPresentationDescriptor>,
        format: *const GUID,
        from: *const PROPVARIANT,
    ) -> Result<()> {
        // SAFETY: what is given to this is passed on as it is.
        let started = unsafe { self.0.Start(about.as_ref(), format, from) };
        memories_log::info!("the joined source starts: {started:?}");
        started
    }

    fn Stop(&self) -> Result<()> {
        // SAFETY: no conditions.
        unsafe { self.0.Stop() }
    }

    fn Pause(&self) -> Result<()> {
        // SAFETY: no conditions.
        unsafe { self.0.Pause() }
    }

    fn Shutdown(&self) -> Result<()> {
        // SAFETY: no conditions.
        unsafe { self.0.Shutdown() }
    }
}

impl IMFMediaEventGenerator_Impl for Selected_Impl {
    fn GetEvent(&self, flags: MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS) -> Result<IMFMediaEvent> {
        // SAFETY: no conditions.
        unsafe { self.0.GetEvent(flags) }
    }

    fn BeginGetEvent(&self, callback: Ref<IMFAsyncCallback>, state: Ref<IUnknown>) -> Result<()> {
        // SAFETY: no conditions.
        unsafe { self.0.BeginGetEvent(callback.as_ref(), state.as_ref()) }
    }

    fn EndGetEvent(&self, result: Ref<IMFAsyncResult>) -> Result<IMFMediaEvent> {
        // SAFETY: no conditions.
        unsafe { self.0.EndGetEvent(result.as_ref()) }
    }

    fn QueueEvent(
        &self,
        kind: u32,
        extended: *const GUID,
        status: HRESULT,
        value: *const PROPVARIANT,
    ) -> Result<()> {
        // SAFETY: what is given to this is passed on as it is.
        unsafe { self.0.QueueEvent(kind, extended, status, value) }
    }
}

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
                // Also inside, where the joined one asks each of them what is selected.
                let one: IMFMediaSource = Selected(source(&stream, &name)?).into();
                collection.AddElement(&one)?;
            }
            let all = MFCreateAggregateSource(&collection)?;
            let all: IMFMediaSource = Selected(all).into();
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
