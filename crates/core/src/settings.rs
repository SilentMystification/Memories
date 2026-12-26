use crate::ThumbSize;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Largest thumbnail to generate. Smaller sizes are always stored too.
    pub max_thumb: ThumbSize,
    /// Megabytes of opened photos to keep on the GPU. 0 for what suits its kind.
    pub photo_memory: u32,
}

impl Settings {
    /// Choices for [`Settings::photo_memory`].
    pub const PHOTO_MEMORY: [u32; 7] = [0, 256, 512, 1024, 2048, 3072, 4096];
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            max_thumb: ThumbSize::DEFAULT_MAX,
            photo_memory: 0,
        }
    }
}
