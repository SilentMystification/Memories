//! Baseline JPEG, laid out for parallel decoding on a GPU.

pub mod cpu;
pub mod entropy;
pub mod gpu;
mod header;
mod huffman;
pub mod thumbnail;

pub use header::{Component, Header};
pub use huffman::HuffTable;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Possibly a valid file, but not one the GPU path handles. Use the CPU decoder.
    Unsupported(&'static str),
    /// The file is damaged.
    Malformed(&'static str),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported(why) => write!(f, "unsupported JPEG: {why}"),
            Self::Malformed(why) => write!(f, "malformed JPEG: {why}"),
        }
    }
}

impl std::error::Error for Error {}
