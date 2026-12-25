//! How far photos move and lean, which the layout leaves room for.

use memories_core::PhotoId;

/// Photos drift this far from their place, in photo units.
pub const DRIFT: f64 = 0.15;
/// Groups drift this far within the group around them, as a share of their radius.
/// Less than [`GROUP_MARGIN`](crate::GROUP_MARGIN), so that they never touch.
pub const GROUP_DRIFT: f64 = 0.07;
/// Largest tilt in radians, to either side.
pub const TILT: f64 = 0.16;

/// Share of a photo's tilt that comes and goes. The rest stays.
pub const ROCKING: f64 = 0.45;

/// Share of [`DRIFT`] and [`TILT`] that is used at a spacing. Less where photos are
/// close together, or they would cover each other.
pub fn liveliness(spacing: f64) -> f64 {
    (1.0 - 1.9 * (1.0 - spacing)).clamp(0.2, 1.0)
}

/// Decides how a photo drifts and leans.
pub fn seed(photo: PhotoId) -> u32 {
    (photo.0.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32) as u32
}

/// The farthest that a photo ever leans, as a share of [`TILT`].
pub fn most_tilt(seed: u32) -> f64 {
    (1.0 - ROCKING) * tilt(seed).abs() + ROCKING
}

/// Middle tilt of a photo as a share of the largest one, from -1 to 1. The same as `tilt`
/// in photos.wgsl.
pub fn tilt(seed: u32) -> f64 {
    (seed >> 27) as f64 / 31.0 * 2.0 - 1.0
}
