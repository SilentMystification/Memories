//! From the performance counters that the Task Manager shows, DXGI for the
//! names of the GPUs, and a few calls about this process.

use super::{GpuLoad, Memory, Transfer};
use std::collections::HashMap;
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhOpenQueryW, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY,
    PDH_MORE_DATA,
};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetProcessIoCounters, IO_COUNTERS,
};

struct Adapter {
    /// As it appears in the names of the counters.
    luid: String,
    name: String,
    memory: u64,
}

struct Counters {
    query: PDH_HQUERY,
    engines: Option<PDH_HCOUNTER>,
    memory: Option<PDH_HCOUNTER>,
    read: Option<PDH_HCOUNTER>,
    write: Option<PDH_HCOUNTER>,
}

pub struct System {
    counters: Option<Counters>,
    adapters: Vec<Adapter>,
}

// SAFETY: the handles of a query may be used from any thread, one at a time,
// which `&mut self` ensures.
unsafe impl Send for System {}

impl Drop for System {
    fn drop(&mut self) {
        if let Some(counters) = &self.counters {
            // SAFETY: opened in `new`, and closed only here.
            unsafe { PdhCloseQuery(counters.query) };
        }
    }
}

fn open_counters() -> Option<Counters> {
    let mut query = PDH_HQUERY::default();
    // SAFETY: the pointer is to a local that lives through the call.
    if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 {
        return None;
    }
    // The English names work in every language of Windows.
    let add = |path: PCWSTR| {
        let mut counter = PDH_HCOUNTER::default();
        // SAFETY: the query is open and `path` is a constant string.
        let status = unsafe { PdhAddEnglishCounterW(query, path, 0, &mut counter) };
        (status == 0).then_some(counter)
    };
    Some(Counters {
        query,
        engines: add(w!("\\GPU Engine(*)\\Utilization Percentage")),
        memory: add(w!("\\GPU Adapter Memory(*)\\Dedicated Usage")),
        read: add(w!("\\PhysicalDisk(_Total)\\Disk Read Bytes/sec")),
        write: add(w!("\\PhysicalDisk(_Total)\\Disk Write Bytes/sec")),
    })
}

/// The value of every instance of a counter.
fn values(counter: Option<PDH_HCOUNTER>) -> Vec<(String, f64)> {
    let Some(counter) = counter else {
        return Vec::new();
    };
    let (mut size, mut count) = (0, 0);
    // SAFETY: with no buffer, only the size that is needed is written.
    let status = unsafe {
        PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, None)
    };
    if status != PDH_MORE_DATA {
        return Vec::new();
    }
    // Aligned for the items, whose names follow them in the same buffer.
    let item = std::mem::size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
    let mut buffer: Vec<PDH_FMT_COUNTERVALUE_ITEM_W> =
        vec![Default::default(); (size as usize).div_ceil(item)];
    // SAFETY: the buffer holds at least `size` bytes.
    let status = unsafe {
        PdhGetFormattedCounterArrayW(
            counter,
            PDH_FMT_DOUBLE,
            &mut size,
            &mut count,
            Some(buffer.as_mut_ptr()),
        )
    };
    if status != 0 {
        return Vec::new();
    }
    buffer
        .iter()
        .take(count as usize)
        // New data, or the same as before.
        .filter(|item| item.FmtValue.CStatus <= 1)
        .filter_map(|item| {
            // SAFETY: the call above wrote a terminated name into the buffer,
            // and asked for doubles.
            unsafe {
                let name = item.szName.to_string().ok()?;
                Some((name, item.FmtValue.Anonymous.doubleValue))
            }
        })
        .collect()
}

fn adapters() -> Vec<Adapter> {
    let mut out = Vec::new();
    // SAFETY: COM objects of DXGI, which needs no initialization of COM.
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return out;
    };
    for index in 0.. {
        // SAFETY: as above.
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else {
            break;
        };
        // SAFETY: as above.
        let Ok(about) = (unsafe { adapter.GetDesc1() }) else {
            continue;
        };
        if about.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            continue;
        }
        let end = about.Description.iter().position(|&c| c == 0);
        let name = &about.Description[..end.unwrap_or(about.Description.len())];
        let luid = about.AdapterLuid;
        out.push(Adapter {
            luid: format!("luid_0x{:08X}_0x{:08X}", luid.HighPart, luid.LowPart),
            name: String::from_utf16_lossy(name),
            memory: about.DedicatedVideoMemory as u64,
        });
    }
    out
}

/// How busy each adapter is, as the Task Manager counts it: programs add up on
/// each of its engines, and the busiest engine stands for the adapter.
fn busiest(engines: &[(String, f64)]) -> HashMap<String, f64> {
    // Names are like "pid_4_luid_0x00000000_0x0000C1A5_phys_0_eng_3_engtype_Copy".
    let mut sums: HashMap<(&str, &str), f64> = HashMap::new();
    for (name, percent) in engines {
        let Some(from) = name.find("luid_") else {
            continue;
        };
        let rest = &name[from..];
        let Some(luid) = rest.find("_phys_").map(|end| &rest[..end]) else {
            continue;
        };
        let engine = &rest[luid.len()..];
        let engine = engine
            .find("_engtype_")
            .map_or(engine, |end| &engine[..end]);
        *sums.entry((luid, engine)).or_default() += percent;
    }
    let mut most: HashMap<String, f64> = HashMap::new();
    for ((luid, _), sum) in sums {
        let most = most.entry(luid.to_uppercase()).or_default();
        *most = most.max(sum);
    }
    most
}

impl System {
    pub fn new() -> Self {
        let counters = open_counters();
        if let Some(counters) = &counters {
            // Rates need two collections; this is the first.
            // SAFETY: the query is open.
            unsafe { PdhCollectQueryData(counters.query) };
        }
        Self {
            counters,
            adapters: adapters(),
        }
    }

    pub fn threads(&mut self) -> Option<u32> {
        // SAFETY: the snapshot is closed below, and `entry` has its size set.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let own = GetCurrentProcessId();
            let mut found = None;
            let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
            while more && found.is_none() {
                found = (entry.th32ProcessID == own).then_some(entry.cntThreads);
                more = Process32NextW(snapshot, &mut entry).is_ok();
            }
            let _ = CloseHandle(snapshot);
            found
        }
    }

    pub fn memory(&mut self) -> Option<Memory> {
        let mut all = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        let mut own = PROCESS_MEMORY_COUNTERS::default();
        let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        // SAFETY: both structures are locals of the size that is passed.
        unsafe {
            GlobalMemoryStatusEx(&mut all).ok()?;
            GetProcessMemoryInfo(GetCurrentProcess(), &mut own, size).ok()?;
        }
        Some(Memory {
            total: all.ullTotalPhys,
            available: all.ullAvailPhys,
            app: own.WorkingSetSize as u64,
        })
    }

    /// Also collects the counters, so call this before [`Self::disk_rate`].
    pub fn gpus(&mut self) -> Vec<GpuLoad> {
        let counters = self.counters.as_ref();
        if let Some(counters) = counters {
            // SAFETY: the query is open.
            unsafe { PdhCollectQueryData(counters.query) };
        }
        let engines = values(counters.and_then(|c| c.engines));
        let load = busiest(&engines);
        let memory = values(counters.and_then(|c| c.memory));
        self.adapters
            .iter()
            .map(|adapter| {
                let luid = adapter.luid.to_uppercase();
                let used = memory
                    .iter()
                    .filter(|(name, _)| name.to_uppercase().starts_with(&luid))
                    .map(|(_, bytes)| *bytes as u64)
                    .reduce(|a, b| a + b);
                // No program on it means no counter, which is no load.
                let idle = (!engines.is_empty()).then_some(0.0);
                let load = load.get(&luid).copied().or(idle);
                GpuLoad {
                    name: adapter.name.clone(),
                    load: load.map(|percent| (percent as f32 / 100.0).clamp(0.0, 1.0)),
                    memory_used: used,
                    memory_total: (adapter.memory > 0).then_some(adapter.memory),
                }
            })
            .collect()
    }

    pub fn disk_bytes(&mut self) -> Option<[u64; 2]> {
        None
    }

    pub fn disk_rate(&mut self) -> Option<Transfer> {
        let counters = self.counters.as_ref()?;
        let one = |counter| values(counter).first().map(|(_, value)| *value);
        Some(Transfer {
            read: one(counters.read)?,
            write: one(counters.write)?,
        })
    }

    pub fn app_bytes(&mut self) -> Option<[u64; 2]> {
        let mut counters = IO_COUNTERS::default();
        // SAFETY: a local that lives through the call.
        unsafe { GetProcessIoCounters(GetCurrentProcess(), &mut counters).ok()? };
        Some([counters.ReadTransferCount, counters.WriteTransferCount])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_busiest_engine_stands_for_its_gpu() {
        let engine = |pid, luid, engine, percent| {
            let name = format!("pid_{pid}_luid_0x0_{luid}_phys_0_eng_{engine}_engtype_3D");
            (name, percent)
        };
        let load = busiest(&[
            engine(1, "0xaa", 0, 30.0),
            engine(2, "0xaa", 0, 20.0),
            engine(1, "0xaa", 1, 40.0),
            engine(1, "0xbb", 0, 5.0),
        ]);
        assert_eq!(load["LUID_0X0_0XAA"], 50.0);
        assert_eq!(load["LUID_0X0_0XBB"], 5.0);
    }
}
