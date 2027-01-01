//! Videos: what their files say about them, one picture out of them, and playing them.
//!
//! The containers are read by our own code, on every system: MP4 and its relatives, AVI,
//! MTS, Matroska, ASF, MPEG, DV, FLV and Ogg. Pictures are decoded by the operating system, later.
//! Files are untrusted. All that is read of one is limited, whatever it says.

pub mod ac3;
#[cfg(target_os = "android")]
mod android;
mod asf;
mod avi;
mod card;
#[cfg_attr(not(windows), allow(dead_code))]
mod dxva;
mod h264;
mod h265;
pub mod heif;
#[cfg(any(windows, test))]
mod jumps;
mod mkv;
mod mp4;
mod mpeg;
mod mts;
#[cfg(any(target_os = "android", test))]
mod pace;
#[cfg_attr(not(windows), allow(dead_code))]
mod patient;
mod picture;
mod player;
mod sound;
mod source;
pub use sound::Wav;
pub mod time;
mod web;
#[cfg(windows)]
mod windows;
#[cfg(any(target_os = "android", test))]
mod yuv;

pub use avi::Frames;
pub use card::{draw_with, Card, OnCard, Shared};
pub use picture::{is_dark, Failure, Picture, LATER};
pub use player::{Ask, Carry, Frame, Next, Player, Stage, State};

use source::Source;
use std::io::{Read, Seek};

/// What a file says about its video.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Info {
    /// As displayed, after turning.
    pub width: u32,
    pub height: u32,
    /// By how many degrees pictures have to be turned clockwise to be upright.
    pub rotation: u16,
    /// Milliseconds, or 0 if it is not known.
    pub duration: u32,
    pub taken: Option<Taken>,
    pub make: Option<String>,
    pub model: Option<String>,
    /// Latitude and longitude in millionths of a degree.
    pub location: Option<[i32; 2]>,
    /// The first picture, if each is a JPEG. Its EXIF data can say more.
    pub first_frame: Option<Vec<u8>>,
}

/// Seconds since 1970.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taken {
    /// What a clock showed at the place where it was taken.
    Local(i64),
    /// In world time. Nothing says where it was taken.
    World(i64),
}

/// Reads what is needed, which is little even of a large file. `None` if this is not a
/// video that we know.
pub fn read<R: Read + Seek>(file: R) -> Option<Info> {
    let mut file = Source::new(file)?;
    let head = file.up_to(0, 12);
    let info = if head.starts_with(b"RIFF") && head.ends_with(b"AVI ") {
        avi::read(&mut file)
    } else if mkv::is(&head) {
        mkv::read(&mut file)
    } else if asf::is(&head) {
        asf::read(&mut file)
    } else if mpeg::is(&head) {
        mpeg::read(&mut file)
    } else if mpeg::is_dv(&head) {
        mpeg::read_dv(&mut file)
    } else if web::is_flv(&head) {
        web::read_flv(&mut file)
    } else if web::is_ogg(&head) {
        web::read_ogg(&mut file)
    } else if mts::layout(&mut file).is_some() {
        mts::read(&mut file)
    } else {
        mp4::read(&mut file)
    }?;
    (info.width > 0 && info.height > 0).then_some(info)
}

/// The picture that stands for the video, upright: its first, because that is found at once.
/// If it is black, one from a little later. Its longest side
/// has `longest` pixels, or as many as there are. The operating system decodes it, and may
/// not know its kind. Takes a while, but not forever, whatever the system does, and ends early
/// once `stop` says so.
pub fn picture(
    path: &std::path::Path,
    longest: u32,
    stop: &dyn Fn() -> bool,
) -> Result<Picture, Failure> {
    #[cfg(windows)]
    return windows::picture(path, longest, stop);
    #[cfg(not(windows))]
    {
        let _ = (path, longest, stop);
        // macOS, iOS and Android have decoders as well, which are not used yet.
        let error = "this system is not asked for pictures of videos yet";
        Err(Failure::Cannot(error.into()))
    }
}

/// Whether [`still`] can work at all.
pub const HAS_STILLS: bool = cfg!(windows);

/// Decodes a HEIC photo with the video decoder of the graphics card, which every usual one has.
/// Nothing has to be installed for that. Not each file and card can do it, and it takes a while,
/// but not forever.
pub fn still(file: Vec<u8>, stop: &dyn Fn() -> bool) -> Result<heif::Planes, Failure> {
    #[cfg(windows)]
    return windows::still(file, stop);
    #[cfg(not(windows))]
    {
        let _ = (file, stop);
        Err(Failure::Cannot("only done on Windows yet".into()))
    }
}

/// Whether the operating system can be asked to play videos, by [`play`].
pub const CAN_PLAY: bool = cfg!(any(windows, target_os = "android"));

/// For tests: as if this computer could not decode sound in Dolby Digital.
#[doc(hidden)]
pub static WITHOUT_DOLBY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Plays a video until nobody watches any more. For [`Player::start`].
pub fn play(path: &std::path::Path, stage: &mut Stage) -> Result<(), String> {
    #[cfg(windows)]
    return windows::play(path, stage);
    #[cfg(target_os = "android")]
    return android::play(path, stage);
    #[cfg(not(any(windows, target_os = "android")))]
    {
        let _ = (path, stage);
        Err("this system is not asked to play videos yet".into())
    }
}

/// Where all pictures of an AVI file are, if each is a JPEG.
pub fn frames<R: Read + Seek>(file: R) -> Option<Frames> {
    avi::frames(&mut Source::new(file)?)
}

/// The picture shown after so many milliseconds, or the last one before the end, if each
/// is a JPEG in an AVI file.
pub fn jpeg_frame<R: Read + Seek>(file: R, after: u32) -> Option<Vec<u8>> {
    avi::frame(&mut Source::new(file)?, after)
}
