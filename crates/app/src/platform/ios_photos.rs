//! The library of the Photos app, through Apple's PhotoKit. Only for reading.

use block2::RcBlock;
use memories_codec::image::Image;
use memories_engine::{Album, AlbumPhoto};
use objc2::msg_send;
use objc2::rc::{autoreleasepool, Retained};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    kCGColorSpaceSRGB, CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
};
use objc2_foundation::{NSArray, NSDate, NSDictionary, NSString, NSTimeZone};
use objc2_photos::{
    PHAccessLevel, PHAsset, PHAssetMediaType, PHAuthorizationStatus, PHImageContentMode,
    PHImageManager, PHImageRequestOptions, PHImageRequestOptionsDeliveryMode as Delivery,
    PHImageRequestOptionsResizeMode, PHPhotoLibrary,
};
use objc2_ui_kit::{UIImage, UIImageOrientation};
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

/// What the library is called among the folders.
pub const ROOT: &str = "Photos library";

/// Reading needs the level that also allows changes. There is no other one, and
/// this app never makes any.
const LEVEL: PHAccessLevel = PHAccessLevel::ReadWrite;

fn status() -> PHAuthorizationStatus {
    // SAFETY: only asks for a number.
    unsafe { PHPhotoLibrary::authorizationStatusForAccessLevel(LEVEL) }
}

/// The user has allowed or refused access. If refused, the library appears as not
/// connected.
pub fn is_answered() -> bool {
    status() != PHAuthorizationStatus::NotDetermined
}

/// Shows the question of the system, once. Returns whether it was answered
/// before. If not, `answered` is called when it is, on another thread.
pub fn ask(answered: impl Fn() + Send + 'static) -> bool {
    if is_answered() {
        return true;
    }
    let handler = RcBlock::new(move |_: PHAuthorizationStatus| answered());
    // SAFETY: the handler may run on any thread, and what it owns is `Send`.
    unsafe { PHPhotoLibrary::requestAuthorizationForAccessLevel_handler(LEVEL, &handler) };
    false
}

pub struct Library;

impl Album for Library {
    fn root(&self) -> &Path {
        Path::new(ROOT)
    }

    fn list(&self) -> Option<Vec<AlbumPhoto>> {
        let allowed = [
            PHAuthorizationStatus::Authorized,
            // Some photos, chosen by the user.
            PHAuthorizationStatus::Limited,
        ];
        if !allowed.contains(&status()) {
            return None;
        }
        // SAFETY: PhotoKit can be used from any thread, and results of a fetch
        // never change.
        Some(autoreleasepool(|_| unsafe {
            let zone = NSTimeZone::localTimeZone();
            let found = PHAsset::fetchAssetsWithMediaType_options(PHAssetMediaType::Image, None);
            let all = 0..found.count();
            all.map(|i| autoreleasepool(|_| describe(&found.objectAtIndex(i), &zone)))
                .collect()
        }))
    }

    fn image(&self, id: &str, longest: u32, original: bool) -> Option<Image> {
        autoreleasepool(|_| {
            let ids = NSArray::from_retained_slice(&[NSString::from_str(id)]);
            // SAFETY: as above.
            let asset = unsafe {
                let found = PHAsset::fetchAssetsWithLocalIdentifiers_options(&ids, None);
                (found.count() > 0).then(|| found.objectAtIndex(0))?
            };
            let best = request(&asset, longest, original, Delivery::HighQualityFormat);
            // Without a download there may only be a small one.
            best.or_else(|| request(&asset, longest, false, Delivery::FastFormat))
        })
    }
}

/// As the catalog keeps places. `None` for what is no place.
fn millionths(latitude: f64, longitude: f64) -> Option<[i32; 2]> {
    let valid = latitude.abs() <= 90.0 && longitude.abs() <= 180.0;
    // Exactly there is what programs write that do not know better.
    let known = valid && (latitude, longitude) != (0.0, 0.0);
    known.then(|| [latitude, longitude].map(|degrees| (degrees * 1e6).round() as i32))
}

/// # Safety
/// The asset must come from a fetch.
unsafe fn describe(asset: &PHAsset, zone: &NSTimeZone) -> AlbumPhoto {
    unsafe {
        let seconds = |date: &NSDate| date.timeIntervalSince1970();
        // The clock of the camera is not known, so take the one of this place.
        let local = |date: Retained<NSDate>| {
            seconds(&date) as i64 + zone.secondsFromGMTForDate(&date) as i64
        };
        AlbumPhoto {
            id: asset.localIdentifier().to_string(),
            modified: asset
                .modificationDate()
                .map_or(0, |date| (seconds(&date) * 1000.0) as i64),
            taken: asset.creationDate().map(local),
            location: asset.location().and_then(|place| {
                let at = place.coordinate();
                millionths(at.latitude, at.longitude)
            }),
            width: asset.pixelWidth() as u32,
            height: asset.pixelHeight() as u32,
        }
    }
}

/// Waits for the image. Not for the main thread.
fn request(asset: &PHAsset, longest: u32, download: bool, delivery: Delivery) -> Option<Image> {
    let result: Rc<RefCell<Option<Image>>> = Rc::default();
    let out = result.clone();
    let handler = RcBlock::new(move |image: *mut UIImage, _: *mut NSDictionary| {
        // SAFETY: PhotoKit passes an image that is valid during the call, or null.
        if let Some(image) = unsafe { image.as_ref() } {
            *out.borrow_mut() = pixels(image);
        }
    });
    let side = longest as f64;
    // SAFETY: a synchronous request calls the handler on this thread, before it
    // returns, so nothing in it is shared.
    unsafe {
        let options = PHImageRequestOptions::new();
        options.setSynchronous(true);
        options.setDeliveryMode(delivery);
        options.setResizeMode(PHImageRequestOptionsResizeMode::Exact);
        options.setNetworkAccessAllowed(download);
        // The bindings have this method only for macOS, with another image type.
        let manager = PHImageManager::defaultManager();
        let _: i32 = msg_send![
            &*manager,
            requestImageForAsset: asset,
            targetSize: CGSize::new(side, side),
            contentMode: PHImageContentMode::AspectFit,
            options: &*options,
            resultHandler: &*handler,
        ];
    }
    result.take()
}

/// Upright sRGB pixels.
fn pixels(image: &UIImage) -> Option<Image> {
    // SAFETY: reads properties of an image that nobody changes.
    let (source, orientation) = unsafe { (image.CGImage()?, image.imageOrientation()) };
    let (width, height) = (
        CGImage::width(Some(&source)),
        CGImage::height(Some(&source)),
    );
    if width == 0 || height == 0 || width.checked_mul(height)? > 256 << 20 {
        return None;
    }
    let mut rgba = vec![0u8; width * height * 4];
    // SAFETY: the memory has the size that is given, and outlives the context,
    // which is dropped at the end of this block.
    unsafe {
        let space = CGColorSpace::with_name(Some(kCGColorSpaceSRGB))?;
        let context = CGBitmapContextCreate(
            rgba.as_mut_ptr().cast(),
            width,
            height,
            8,
            width * 4,
            Some(&space),
            CGImageAlphaInfo::NoneSkipLast.0,
        )?;
        let all = CGRect::new(
            CGPoint::new(0.0, 0.0),
            CGSize::new(width as f64, height as f64),
        );
        // Transparent areas become white, as in other files.
        CGContext::set_rgb_fill_color(Some(&context), 1.0, 1.0, 1.0, 1.0);
        CGContext::fill_rect(Some(&context), all);
        CGContext::draw_image(Some(&context), all, Some(&source));
    }
    let out = Image {
        width: width as u32,
        height: height as u32,
        rgb: rgba
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect(),
    };
    // The same eight cases as in EXIF.
    Some(out.oriented(match orientation {
        UIImageOrientation::UpMirrored => 2,
        UIImageOrientation::Down => 3,
        UIImageOrientation::DownMirrored => 4,
        UIImageOrientation::LeftMirrored => 5,
        UIImageOrientation::Right => 6,
        UIImageOrientation::RightMirrored => 7,
        UIImageOrientation::Left => 8,
        _ => 1,
    }))
}
