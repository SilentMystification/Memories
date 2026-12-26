//! Photo decoding and texture compression.

pub mod bc1;
pub mod color;
pub mod encode;
pub mod image;
pub mod jpeg;
pub mod raw;

pub use zune_jpeg::zune_core;
