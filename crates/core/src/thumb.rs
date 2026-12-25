/// Longest side of a stored thumbnail: a power of two from `MIN` to `MAX`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ThumbSize(u8);

impl ThumbSize {
    pub const MIN: Self = Self(3); // 8 px
    /// Hard cap. Raise this constant to allow larger thumbnails.
    pub const MAX: Self = Self(10); // 1024 px

    /// Returns `None` unless `px` is a power of two within the limits.
    pub fn new(px: u32) -> Option<Self> {
        let size = Self(px.trailing_zeros() as u8);
        (px.is_power_of_two() && (Self::MIN..=Self::MAX).contains(&size)).then_some(size)
    }

    /// Default maximum. Above this on-screen size the original photo is shown.
    pub const DEFAULT_MAX: Self = Self(9); // 512 px

    pub fn px(self) -> u32 {
        1 << self.0
    }

    /// Every stored size up to and including `self`, smallest first.
    pub fn ladder(self) -> impl Iterator<Item = Self> {
        (Self::MIN.0..=self.0).map(Self)
    }

    /// What to draw for a photo whose longest side covers `screen_px` pixels,
    /// when `self` is the largest stored thumbnail.
    pub fn source_for(self, screen_px: f32) -> PhotoSource {
        self.ladder()
            .find(|size| size.px() as f32 >= screen_px)
            .map_or(PhotoSource::Original, PhotoSource::Thumb)
    }

    /// Thumbnail dimensions for a photo. Keeps the aspect ratio, never upscales.
    pub fn fit(self, width: u32, height: u32) -> (u32, u32) {
        let longest = width.max(height).max(1);
        let target = self.px().min(longest);
        let scale = |side: u32| {
            let scaled = (side as u64 * target as u64 + longest as u64 / 2) / longest as u64;
            (scaled as u32).max(1)
        };
        (scale(width), scale(height))
    }
}

/// Where a photo's pixels come from at a given zoom level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PhotoSource {
    Thumb(ThumbSize),
    /// Decode the photo file. The largest thumbnail is shown until it is ready.
    Original,
}

/// Bytes used by a BC1 image: 8 bytes per 4x4 block, partial blocks rounded up.
pub fn bc1_bytes(width: u32, height: u32) -> u64 {
    width.div_ceil(4) as u64 * height.div_ceil(4) as u64 * 8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_powers_of_two_in_range() {
        for px in [8, 16, 32, 64, 128, 256, 512, 1024] {
            assert_eq!(ThumbSize::new(px).map(ThumbSize::px), Some(px));
        }
        for px in [0, 1, 4, 100, 1000, 2048, u32::MAX] {
            assert_eq!(ThumbSize::new(px), None, "{px}");
        }
    }

    #[test]
    fn switches_from_thumbnails_to_the_original() {
        let max = ThumbSize::new(512).unwrap();
        let thumb = |px| PhotoSource::Thumb(ThumbSize::new(px).unwrap());
        assert_eq!(max.source_for(1.0), thumb(8));
        assert_eq!(max.source_for(64.0), thumb(64));
        assert_eq!(max.source_for(65.0), thumb(128));
        assert_eq!(max.source_for(512.0), thumb(512));
        assert_eq!(max.source_for(513.0), PhotoSource::Original);
    }

    #[test]
    fn fit_keeps_aspect_and_never_upscales() {
        assert_eq!(ThumbSize::MAX.fit(6000, 4000), (1024, 683));
        assert_eq!(ThumbSize::MAX.fit(4000, 6000), (683, 1024));
        assert_eq!(ThumbSize::MAX.fit(300, 200), (300, 200));
        assert_eq!(ThumbSize::MIN.fit(10_000, 10), (8, 1));
    }

    #[test]
    fn bc1_sizes() {
        assert_eq!(bc1_bytes(8, 8), 32);
        assert_eq!(bc1_bytes(1024, 1024), 512 * 1024);
        assert_eq!(bc1_bytes(5, 1), 16);
    }
}
