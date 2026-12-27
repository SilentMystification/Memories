//! HEIC photos with the codec of Windows, if it is there: one from the store of Microsoft,
//! which lets the graphics card decode if that can.

use super::{start, text};
use crate::patient::{GaveUp, Places};
use crate::picture::{Failure, Picture};
use std::sync::OnceLock;
use std::time::Duration;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppRGBA, IWICImagingFactory,
    WICConvertBitmapSource, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::SHCreateMemStream;

/// Pixels of the largest photos. Others are damaged.
const MOST: u64 = 400_000_000;
const MOST_TIME: Duration = Duration::from_secs(10);

/// See [`crate::still`].
pub fn still(file: Vec<u8>, stop: &dyn Fn() -> bool) -> Result<Picture, Failure> {
    static PLACES: OnceLock<Places<1>> = OnceLock::new();
    let places = PLACES.get_or_init(|| Places::new([2]));
    match places.run(&[0], MOST_TIME, stop, move |_| decode(&file)) {
        Ok((_, made)) => made.map_err(Failure::Cannot),
        Err((_, GaveUp::Stopped)) => Err(Failure::NotNow("it is not wanted any more")),
        Err(_) => Err(Failure::NotNow("Windows does not answer")),
    }
}

fn decode(file: &[u8]) -> Result<Picture, String> {
    start()?;
    // SAFETY: all calls get valid values, and the buffer has the size that is told.
    unsafe {
        let factory: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).map_err(text)?;
        let stream = SHCreateMemStream(Some(file)).ok_or("there is not enough memory")?;
        let decoder = factory.CreateDecoderFromStream(
            &stream,
            std::ptr::null(),
            WICDecodeMetadataCacheOnDemand,
        );
        let frame = decoder
            .and_then(|decoder| decoder.GetFrame(0))
            .map_err(text)?;
        let pixels = WICConvertBitmapSource(&GUID_WICPixelFormat32bppRGBA, &frame).map_err(text)?;
        let (mut width, mut height) = (0, 0);
        pixels.GetSize(&mut width, &mut height).map_err(text)?;
        if width == 0 || height == 0 || width as u64 * height as u64 > MOST {
            return Err("it has an impossible size".into());
        }
        let mut rgba = vec![0; width as usize * height as usize * 4];
        // Here the decoding happens.
        pixels
            .CopyPixels(std::ptr::null(), width * 4, &mut rgba)
            .map_err(text)?;
        Ok(Picture {
            width,
            height,
            rgba,
        })
    }
}
