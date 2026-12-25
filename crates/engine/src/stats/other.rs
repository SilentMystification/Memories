//! Nothing is measured here yet.

use super::{GpuLoad, Memory, Transfer};

pub struct System;

impl System {
    pub fn new() -> Self {
        Self
    }

    pub fn threads(&mut self) -> Option<u32> {
        None
    }

    pub fn memory(&mut self) -> Option<Memory> {
        memory()
    }

    pub fn gpus(&mut self) -> Vec<GpuLoad> {
        Vec::new()
    }

    pub fn disk_bytes(&mut self) -> Option<[u64; 2]> {
        None
    }

    pub fn disk_rate(&mut self) -> Option<Transfer> {
        None
    }

    pub fn app_bytes(&mut self) -> Option<[u64; 2]> {
        None
    }
}

pub fn memory() -> Option<Memory> {
    None
}
