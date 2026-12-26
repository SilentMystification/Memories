//! One picture out of a video.

use super::{open, start, text, Decoder};
use crate::picture::{is_dark, places, Picture};
use std::path::Path;
use std::sync::{Condvar, Mutex, PoisonError};
use windows::core::GUID;
use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFMediaType, IMFSample, IMFSourceReader, MFCreateAttributes, MFCreateMediaType,
    MFCreateSourceReaderFromByteStream, MFMediaType_Video, MFVideoFormat_RGB32,
    MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_PIXEL_ASPECT_RATIO,
    MF_MT_SUBTYPE, MF_MT_VIDEO_ROTATION, MF_PD_DURATION, MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS,
    MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READERF_ERROR, MF_SOURCE_READER_ALL_STREAMS,
    MF_SOURCE_READER_D3D_MANAGER, MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING,
    MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_SOURCE_READER_MEDIASOURCE,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
/// Most pictures that are decoded to get to one. Some videos can only be entered at their
/// beginning.
const MOST_FRAMES: u32 = 150;
/// Larger pictures are refused.
const MOST_SIDE: u32 = 16_384;

/// Decoders of the GPU need much memory for large videos, and there are only one or two of
/// them, so more at a time would not be faster.
struct Places(Mutex<u32>, Condvar);

static PLACES: Places = Places(Mutex::new(3), Condvar::new());

struct Place;

impl Place {
    fn wait() -> Self {
        let free = PLACES.0.lock().unwrap_or_else(PoisonError::into_inner);
        let free = PLACES.1.wait_while(free, |free| *free == 0);
        *free.unwrap_or_else(PoisonError::into_inner) -= 1;
        Self
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        *PLACES.0.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        PLACES.1.notify_one();
    }
}

/// See [`crate::picture`].
pub fn picture(path: &Path, longest: u32) -> Result<Picture, String> {
    start()?;
    let _place = Place::wait();
    if let Some(decoder) = Decoder::shared() {
        // Whatever the GPU cannot do, the processor may.
        if let Ok(picture) = with(path, longest, Some(decoder)) {
            return Ok(picture);
        }
    }
    with(path, longest, None)
}

fn with(path: &Path, longest: u32, decoder: Option<&Decoder>) -> Result<Picture, String> {
    let file = open(path)?;
    // SAFETY: all calls get valid values, and memory is only read while it is locked.
    unsafe {
        let attributes = attributes(decoder).map_err(text)?;
        let reader = MFCreateSourceReaderFromByteStream(&file, &attributes).map_err(text)?;
        let mut video = Video::open(reader, longest).map_err(text)?;
        let mut best = None;
        for at in places(video.duration) {
            match video.picture(at) {
                Ok(Some(picture)) if !is_dark(&picture) => {
                    best = Some(picture);
                    break;
                }
                // Something dark is better than nothing.
                Ok(picture) => best = best.or(picture),
                Err(error) if best.is_none() => return Err(text(error)),
                Err(_) => break,
            }
        }
        best.ok_or_else(|| "there are no pictures in it".into())
    }
}

unsafe fn attributes(decoder: Option<&Decoder>) -> windows::core::Result<IMFAttributes> {
    let mut attributes = None;
    // SAFETY: as the function that calls this.
    unsafe {
        MFCreateAttributes(&mut attributes, 3)?;
        let attributes: IMFAttributes = attributes.ok_or_else(windows::core::Error::empty)?;
        attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        if let Some(decoder) = decoder {
            attributes.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &decoder.manager)?;
            attributes.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
        }
        Ok(attributes)
    }
}

struct Video {
    reader: IMFSourceReader,
    size: [u32; 2],
    /// Milliseconds.
    duration: u32,
}

fn pair(value: u64) -> [u32; 2] {
    [(value >> 32) as u32, value as u32]
}

impl Video {
    unsafe fn open(reader: IMFSourceReader, longest: u32) -> windows::core::Result<Self> {
        // SAFETY: as the function that calls this.
        unsafe {
            // Sound would only be read for nothing.
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            reader.SetStreamSelection(VIDEO, true)?;
            let native = reader.GetNativeMediaType(VIDEO, 0)?;
            let [width, height] = pair(native.GetUINT64(&MF_MT_FRAME_SIZE)?);
            if width == 0 || height == 0 || width.max(height) > MOST_SIDE {
                return Err(windows::core::Error::empty());
            }
            // Pixels are not square everywhere.
            let shape = native.GetUINT64(&MF_MT_PIXEL_ASPECT_RATIO).map(pair);
            let [x, y] = shape
                .ok()
                .filter(|[x, y]| *x > 0 && *y > 0)
                .unwrap_or([1, 1]);
            let shown = (width as u64 * x as u64 / y as u64).clamp(1, MOST_SIDE as u64) as u32;
            // Windows turns the pictures itself. In the size as stored, it would put an
            // upright one between two black bars.
            let upright = match native.GetUINT32(&MF_MT_VIDEO_ROTATION).unwrap_or(0) {
                90 | 270 => [height, shown],
                _ => [shown, height],
            };
            let by = (longest as f64 / shown.max(height) as f64).min(1.0);
            let size = upright.map(|side| ((side as f64 * by).round() as u32).max(2));

            let wanted: IMFMediaType = MFCreateMediaType()?;
            wanted.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            wanted.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            let packed = (size[0] as u64) << 32 | size[1] as u64;
            wanted.SetUINT64(&MF_MT_FRAME_SIZE, packed)?;
            wanted.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, 1 << 32 | 1)?;
            reader.SetCurrentMediaType(VIDEO, None, &wanted)?;

            let source = MF_SOURCE_READER_MEDIASOURCE.0 as u32;
            let length = reader.GetPresentationAttribute(source, &MF_PD_DURATION);
            let length = length.ok().and_then(|value| u64::try_from(&value).ok());
            let ms = length.unwrap_or(0) / 10_000;
            Ok(Self {
                reader,
                size,
                duration: ms.min(u32::MAX as u64) as u32,
            })
        }
    }

    /// The picture at so many milliseconds, or a light one shortly before it.
    unsafe fn picture(&mut self, at: u32) -> windows::core::Result<Option<Picture>> {
        let goal = at as i64 * 10_000;
        let mut last = None;
        // SAFETY: as the function that calls this.
        unsafe {
            if at > 0 {
                let position = PROPVARIANT::from(goal);
                // One that cannot be entered there is read from where it is.
                let _ = self.reader.SetCurrentPosition(&GUID::zeroed(), &position);
            }
            for i in 0..MOST_FRAMES {
                let (mut flags, mut time, mut sample) = (0, 0, None);
                self.reader.ReadSample(
                    VIDEO,
                    0,
                    None,
                    Some(&mut flags),
                    Some(&mut time),
                    Some(&mut sample),
                )?;
                if let Some(sample) = sample {
                    // The first after a jump comes at once, those up to the goal take long.
                    let first = i == 0 && (at == 0 || time > 0);
                    if first || time >= goal {
                        let picture = self.pixels(&sample)?;
                        if time >= goal || !is_dark(&picture) {
                            return Ok(Some(picture));
                        }
                    }
                    last = Some(sample);
                }
                let over = MF_SOURCE_READERF_ENDOFSTREAM.0 | MF_SOURCE_READERF_ERROR.0;
                if flags & over as u32 != 0 {
                    break;
                }
            }
            last.map(|sample| self.pixels(&sample)).transpose()
        }
    }

    unsafe fn pixels(&self, sample: &IMFSample) -> windows::core::Result<Picture> {
        let [width, height] = self.size.map(|side| side as usize);
        // SAFETY: as the function that calls this. The length says how much can be read.
        unsafe {
            // Known only since the first picture.
            let now = self.reader.GetCurrentMediaType(VIDEO)?;
            let stride = now.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(0) as i32;
            let buffer = sample.ConvertToContiguousBuffer()?;
            let (mut data, mut length) = (std::ptr::null_mut(), 0);
            buffer.Lock(&mut data, None, Some(&mut length))?;
            let bytes = std::slice::from_raw_parts(data, length as usize);
            let picture = (bytes.len() >= width * height * 4).then(|| {
                let mut rgba = Vec::with_capacity(width * height * 4);
                for y in 0..height {
                    // Some have the lowest row first.
                    let y = if stride < 0 { height - 1 - y } else { y };
                    let row = &bytes[y * width * 4..][..width * 4];
                    let pixels = row.as_chunks::<4>().0.iter();
                    rgba.extend(pixels.flat_map(|&[b, g, r, _]| [r, g, b, 255]));
                }
                Picture {
                    width: width as u32,
                    height: height as u32,
                    rgba,
                }
            });
            buffer.Unlock()?;
            picture.ok_or_else(windows::core::Error::empty)
        }
    }
}
