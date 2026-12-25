//! From `/proc` and `/sys`. Only AMD's driver tells how busy a GPU is there.

use super::{GpuLoad, Memory, Transfer};
use std::fs;
use std::path::Path;

pub struct System;

/// The number after `name` in a file with one value per line.
fn field(text: &str, name: &str) -> Option<u64> {
    let line = text.lines().find_map(|line| line.strip_prefix(name))?;
    line.split_whitespace().next()?.parse().ok()
}

fn number(path: &Path) -> Option<u64> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

impl System {
    pub fn new() -> Self {
        Self
    }

    pub fn threads(&mut self) -> Option<u32> {
        let status = fs::read_to_string("/proc/self/status").ok()?;
        field(&status, "Threads:")?.try_into().ok()
    }

    pub fn memory(&mut self) -> Option<Memory> {
        memory()
    }

    pub fn gpus(&mut self) -> Vec<GpuLoad> {
        let mut cards: Vec<_> = fs::read_dir("/sys/class/drm")
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                let number: u32 = name.strip_prefix("card")?.parse().ok()?;
                Some((number, entry.path().join("device")))
            })
            .collect();
        cards.sort();
        cards
            .into_iter()
            .map(|(card, device)| {
                let vendor = fs::read_to_string(device.join("vendor")).unwrap_or_default();
                let vendor = match vendor.trim() {
                    "0x10de" => "NVIDIA",
                    "0x1002" => "AMD",
                    "0x8086" => "Intel",
                    _ => "GPU",
                };
                let load = number(&device.join("gpu_busy_percent"));
                GpuLoad {
                    name: format!("{vendor} (card{card})"),
                    load: load.map(|percent| (percent as f32 / 100.0).min(1.0)),
                    memory_used: number(&device.join("mem_info_vram_used")),
                    memory_total: number(&device.join("mem_info_vram_total")),
                }
            })
            .collect()
    }

    /// Of whole drives: partitions and virtual devices would count twice.
    pub fn disk_bytes(&mut self) -> Option<[u64; 2]> {
        let text = fs::read_to_string("/proc/diskstats").ok()?;
        let mut total = [0; 2];
        for line in text.lines() {
            let mut fields = line.split_whitespace().skip(2);
            let name = fields.next()?;
            if !Path::new("/sys/block").join(name).join("device").exists() {
                continue;
            }
            // Sectors of 512 bytes: the third and seventh value after the name.
            let sectors: Vec<u64> = fields.take(7).filter_map(|f| f.parse().ok()).collect();
            total[0] += sectors.get(2)? * 512;
            total[1] += sectors.get(6)? * 512;
        }
        Some(total)
    }

    pub fn disk_rate(&mut self) -> Option<Transfer> {
        None
    }

    pub fn app_bytes(&mut self) -> Option<[u64; 2]> {
        let text = fs::read_to_string("/proc/self/io").ok()?;
        Some([field(&text, "rchar:")?, field(&text, "wchar:")?])
    }
}

pub fn memory() -> Option<Memory> {
    let all = fs::read_to_string("/proc/meminfo").ok()?;
    let own = fs::read_to_string("/proc/self/status").ok()?;
    Some(Memory {
        total: field(&all, "MemTotal:")? * 1024,
        available: field(&all, "MemAvailable:")? * 1024,
        app: field(&own, "VmRSS:")? * 1024,
    })
}
