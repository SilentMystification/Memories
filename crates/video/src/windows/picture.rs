//! One picture out of a video.

use super::{open, start, text, Decoder};
use crate::patient::{GaveUp, Places};
use crate::picture::{is_dark, Failure, Picture, LATER};
use memories_log::warn;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::OnceLock;
use std::time::Duration;
use windows::core::GUID;
use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFMediaType, IMFSample, IMFSourceReader, MFCreateAttributes, MFCreateMediaType,
    MFCreateSourceReaderFromByteStream, MFMediaType_Video, MFVideoFormat_RGB32, MF_LOW_LATENCY,
    MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_PIXEL_ASPECT_RATIO,
    MF_MT_SUBTYPE, MF_MT_VIDEO_ROTATION, MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS,
    MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READERF_ERROR, MF_SOURCE_READER_ALL_STREAMS,
    MF_SOURCE_READER_D3D_MANAGER, MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING,
    MF_SOURCE_READER_FIRST_VIDEO_STREAM,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
/// A reader can answer without a picture, but not for ever.
const MOST_ANSWERS: u32 = 64;
/// Larger pictures are refused.
const MOST_SIDE: u32 = 16_384;

/// Nothing takes that long, except on a drive that has to wake up. After that, the graphics
/// driver is taken to be stuck, which happens.
const MOST_TIME: Duration = Duration::from_secs(20);
/// Then only the processor is asked until the program starts again.
const MOST_TROUBLES: u32 = 3;

const ON_GPU: usize = 0;
const ON_PROCESSOR: usize = 1;

/// How often the GPU was stuck or had no decoder.
static TROUBLES: AtomicU32 = AtomicU32::new(0);

/// Decoders of the GPU need much memory for large videos, and there are only one or two of
/// them, so more at a time would not be faster. The processor helps with the others: nobody
/// waits for a GPU while there is something else that can do it.
fn places() -> &'static Places<2> {
    static PLACES: OnceLock<Places<2>> = OnceLock::new();
    PLACES.get_or_init(|| {
        let processors = std::thread::available_parallelism().map_or(2, |n| n.get());
        // Each decoder of the processor keeps many whole pictures as well.
        Places::new([3, (processors / 2).clamp(2, 8)])
    })
}

/// See [`crate::picture`].
pub fn picture(path: &Path, longest: u32, stop: &dyn Fn() -> bool) -> Result<Picture, Failure> {
    let ask = |kinds: &[usize], at_once: bool| {
        let own = path.to_owned();
        // All that Windows is asked for happens in there, because any of it can take forever.
        places().run(kinds, MOST_TIME, stop, move |kind| {
            start()?;
            let decoder = match kind {
                ON_GPU => Some(Decoder::shared().inspect_err(|_| {
                    TROUBLES.fetch_add(1, Relaxed);
                })?),
                _ => None,
            };
            with(&own, longest, decoder.as_ref(), at_once)
        })
    };
    let gpu = TROUBLES.load(Relaxed) < MOST_TROUBLES;
    let kinds: &[usize] = match gpu {
        true => &[ON_GPU, ON_PROCESSOR],
        false => &[ON_PROCESSOR],
    };
    let (kind, first) = match ask(kinds, true) {
        Ok((_, Ok(picture))) => return Ok(picture),
        Ok((kind, Err(error))) => (kind, Failure::Cannot(error)),
        Err((_, GaveUp::Stopped)) => return Err(Failure::NotNow("it is not wanted any more")),
        Err((Some(ON_GPU), GaveUp::Stuck)) => {
            TROUBLES.fetch_add(1, Relaxed);
            // The next one gets a new one, which may work again.
            Decoder::forget();
            warn!("the GPU is stuck with a picture of {}", path.display());
            (ON_GPU, Failure::NotNow(STUCK))
        }
        Err((Some(kind), GaveUp::Crashed)) => {
            if kind == ON_GPU {
                TROUBLES.fetch_add(1, Relaxed);
                Decoder::forget();
            }
            (kind, Failure::Cannot(CRASHED.into()))
        }
        Err((kind, _)) => (kind.unwrap_or(ON_PROCESSOR), Failure::NotNow(STUCK)),
    };
    // Whatever one of them cannot do, the other may.
    let other = match kind {
        ON_GPU => ON_PROCESSOR,
        _ if gpu => ON_GPU,
        _ => ON_PROCESSOR,
    };
    match ask(&[other], false) {
        Ok((_, Ok(picture))) => Ok(picture),
        // That is about the file, and says more than that something was stuck.
        Ok((_, Err(error))) if other == ON_PROCESSOR => Err(Failure::Cannot(error)),
        Ok(_) => Err(first),
        Err((_, GaveUp::Crashed)) => Err(Failure::Cannot(CRASHED.into())),
        Err(_) => Err(Failure::NotNow(STUCK)),
    }
}

const CRASHED: &str = "it makes the decoder of Windows crash";
const STUCK: &str = "Windows does not answer";

/// With `at_once`, the decoder is told not to collect pictures before it gives out the
/// first, which it does to put them into their order. The first one is right without it.
fn with(
    path: &Path,
    longest: u32,
    decoder: Option<&Decoder>,
    at_once: bool,
) -> Result<Picture, String> {
    let file = open(path)?;
    // SAFETY: all calls get valid values, and memory is only read while it is locked.
    unsafe {
        let attributes = attributes(decoder, at_once).map_err(text)?;
        let reader = MFCreateSourceReaderFromByteStream(&file, &attributes).map_err(text)?;
        let mut video = Video::open(reader, longest).map_err(text)?;
        let first = video.next().map_err(text)?;
        let first = first.ok_or("there are no pictures in it")?;
        if !is_dark(first.rgba.as_chunks::<4>().0) {
            return Ok(first);
        }
        // Whatever comes first after a jump. Something dark is better than nothing.
        let later = video.jump(LATER).and_then(|()| video.next());
        let later = later
            .ok()
            .flatten()
            .filter(|picture| !is_dark(picture.rgba.as_chunks::<4>().0));
        Ok(later.unwrap_or(first))
    }
}

unsafe fn attributes(
    decoder: Option<&Decoder>,
    at_once: bool,
) -> windows::core::Result<IMFAttributes> {
    let mut attributes = None;
    // SAFETY: as the function that calls this.
    unsafe {
        MFCreateAttributes(&mut attributes, 4)?;
        let attributes: IMFAttributes = attributes.ok_or_else(windows::core::Error::empty)?;
        attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
        if at_once {
            attributes.SetUINT32(&MF_LOW_LATENCY, 1)?;
        }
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

            Ok(Self { reader, size })
        }
    }

    unsafe fn jump(&mut self, at: u32) -> windows::core::Result<()> {
        let position = PROPVARIANT::from(at as i64 * 10_000);
        // SAFETY: as the function that calls this.
        unsafe { self.reader.SetCurrentPosition(&GUID::zeroed(), &position) }
    }

    /// The next picture that can be had, and `None` at the end.
    unsafe fn next(&mut self) -> windows::core::Result<Option<Picture>> {
        for _ in 0..MOST_ANSWERS {
            let (mut flags, mut sample) = (0, None);
            // SAFETY: as the function that calls this.
            unsafe {
                self.reader.ReadSample(
                    VIDEO,
                    0,
                    None,
                    Some(&mut flags),
                    None,
                    Some(&mut sample),
                )?;
                if let Some(sample) = sample {
                    return self.pixels(&sample).map(Some);
                }
            }
            let over = MF_SOURCE_READERF_ENDOFSTREAM.0 | MF_SOURCE_READERF_ERROR.0;
            if flags & over as u32 != 0 {
                break;
            }
        }
        Ok(None)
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
