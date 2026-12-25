use crate::ThumbSize;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Largest thumbnail to generate. Smaller sizes are always stored too.
    pub max_thumb: ThumbSize,
    /// Percentage of system RAM the caches may use.
    pub ram_percent: u8,
    /// Percentage of each GPU's memory the caches may use.
    pub vram_percent: u8,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            max_thumb: ThumbSize::DEFAULT_MAX,
            ram_percent: 25,
            vram_percent: 50,
        }
    }
}
