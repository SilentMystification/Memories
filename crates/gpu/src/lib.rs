//! GPU discovery and small helpers shared by compute code.

mod compute;
mod shared;

pub use compute::{storage_buffer, Compute, Scan};
use memories_log::warn;
use std::sync::{Mutex, OnceLock, PoisonError};
pub use wgpu;

/// An opened GPU. Cheap to clone; clones share the device and its queue.
#[derive(Clone, Debug)]
pub struct Gpu {
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub info: wgpu::AdapterInfo,
    /// See [`Card::key`].
    pub key: String,
}

/// A graphics card of this computer, which need not be in use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    /// The same at every start, and different for each card.
    pub key: String,
    pub name: String,
    /// It only computes with the processor.
    pub software: bool,
}

/// A card with the ways to use it. Windows lists each once for Vulkan and once for Direct3D.
struct Found {
    card: Card,
    adapters: Vec<wgpu::Adapter>,
}

/// See [`Gpu::leave_out`].
static LEFT_OUT: OnceLock<Vec<String>> = OnceLock::new();
/// See [`Gpu::tell_of_opening`].
static TELL: OnceLock<fn(&str, bool)> = OnceLock::new();

/// All but those with these keys, or all if nothing else would be left.
fn without<T>(all: Vec<T>, keys: &[String], key: impl Fn(&T) -> &String) -> Vec<T> {
    let is_out = |one: &T| keys.contains(key(one));
    match all.iter().all(is_out) {
        true => all,
        false => all.into_iter().filter(|one| !is_out(one)).collect(),
    }
}

/// What a card is, without which one of several.
fn kind(info: &wgpu::AdapterInfo) -> String {
    match (info.vendor, info.device) {
        // A Mac gives no numbers.
        (0, 0) => info.name.clone(),
        (vendor, device) => format!("{vendor:04x}:{device:04x}"),
    }
}

/// Which card each one is, for its kind and the way to use it.
fn numbered(all: &[(String, wgpu::Backend)]) -> Vec<String> {
    let mut out = Vec::new();
    for (i, own) in all.iter().enumerate() {
        let before = all[..i].iter().filter(|other| *other == own).count();
        out.push(match before {
            0 => own.0.clone(),
            more => format!("{} #{}", own.0, more + 1),
        });
    }
    out
}

impl Gpu {
    /// Opens an adapter with everything it offers that we can use.
    fn open(adapter: wgpu::Adapter, key: &str) -> Result<Self, wgpu::RequestDeviceError> {
        let info = adapter.get_info();
        let descriptor = wgpu::DeviceDescriptor {
            label: Some(&info.name),
            required_features: adapter.features() & wgpu::Features::TEXTURE_COMPRESSION_BC,
            required_limits: adapter.limits(),
            ..Default::default()
        };
        let tell = |begins| {
            if let Some(tell) = TELL.get() {
                tell(key, begins);
            }
        };
        tell(true);
        let opened = pollster::block_on(adapter.request_device(&descriptor));
        tell(false);
        let (device, queue) = opened?;
        Ok(Self {
            adapter,
            device,
            queue,
            info,
            key: key.to_owned(),
        })
    }

    /// Calls `lost` if the card stops working, for example because its driver was reset.
    /// Not when the program itself lets it go.
    pub fn on_lost(&self, lost: impl Fn(String) + Send + 'static) {
        self.device
            .set_device_lost_callback(move |reason, message| {
                if reason != wgpu::DeviceLostReason::Destroyed {
                    lost(message);
                }
            });
    }

    /// Access to the graphics drivers, one for all until the program ends.
    ///
    /// Giving it back unloads drivers, for which Windows takes a lock that threads of the same
    /// drivers may be waiting for. Then nothing can draw any more: seen with NVIDIA, where one
    /// thread gave back its access while another one drew.
    ///
    /// Development builds of wgpu give the driver a name for every object. The
    /// Vulkan loader looks through a list for that without a lock, and crashes if
    /// another thread opens or closes a GPU meanwhile. So there are no names unless
    /// `WGPU_DEBUG=1` asks for them, for example to use RenderDoc.
    pub fn instance() -> &'static wgpu::Instance {
        static INSTANCE: OnceLock<wgpu::Instance> = OnceLock::new();
        INSTANCE.get_or_init(|| {
            let mut wanted = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
            if std::env::var_os("WGPU_DEBUG").is_none() {
                wanted.flags.remove(wgpu::InstanceFlags::DEBUG);
            }
            wgpu::Instance::new(wanted)
        })
    }

    /// Asks the drivers for cards, one thread at a time.
    ///
    /// At the first question the driver of NVIDIA loads its part for ray tracing. A second
    /// thread that asks meanwhile uses it half loaded, and the program crashes.
    ///
    /// Takes a function, because wgpu asks when it is called and not when it is waited for.
    fn ask<T, F: std::future::Future<Output = T>>(question: impl FnOnce() -> F) -> T {
        static ASKING: Mutex<()> = Mutex::new(());
        let _alone = ASKING.lock().unwrap_or_else(PoisonError::into_inner);
        pollster::block_on(question())
    }

    /// `MEMORIES_GPU=intel` leaves only GPUs with that in their name, to try the app
    /// on each of several.
    fn is_wanted(name: &str) -> bool {
        let wanted = std::env::var("MEMORIES_GPU").unwrap_or_default();
        name.to_lowercase().contains(&wanted.to_lowercase())
    }

    /// Every distinct GPU, fastest kind first.
    fn find(instance: &wgpu::Instance) -> Vec<Found> {
        let mut adapters = Self::ask(|| instance.enumerate_adapters(wgpu::Backends::PRIMARY));
        adapters.sort_by_key(|adapter| match adapter.get_info().device_type {
            wgpu::DeviceType::DiscreteGpu => 0,
            wgpu::DeviceType::IntegratedGpu => 1,
            wgpu::DeviceType::VirtualGpu | wgpu::DeviceType::Other => 2,
            wgpu::DeviceType::Cpu => 3,
        });
        adapters.retain(|adapter| Self::is_wanted(&adapter.get_info().name));
        let info =
            |adapter: &wgpu::Adapter| (kind(&adapter.get_info()), adapter.get_info().backend);
        let keys = numbered(&adapters.iter().map(info).collect::<Vec<_>>());
        let mut out: Vec<Found> = Vec::new();
        for (key, adapter) in keys.into_iter().zip(adapters) {
            if let Some(known) = out.iter_mut().find(|found| found.card.key == key) {
                known.adapters.push(adapter);
                continue;
            }
            let info = adapter.get_info();
            let software = info.device_type == wgpu::DeviceType::Cpu;
            // Two of the same kind are told apart by their number.
            let name = match key.split_once(" #") {
                Some((_, number)) => format!("{} ({number})", info.name),
                None => info.name,
            };
            out.push(Found {
                card: Card {
                    key,
                    name,
                    software,
                },
                adapters: vec![adapter],
            });
        }
        without(out, LEFT_OUT.get().map_or(&[], Vec::as_slice), |found| {
            &found.card.key
        })
    }

    /// These cards are not used for anything until the program ends, unless there are no others:
    /// their drivers have taken the program down. To be called once, before all else.
    pub fn leave_out(keys: Vec<String>) {
        let _ = LEFT_OUT.set(keys);
    }

    /// Calls this before each card is opened, with `true`, and after it. A driver that crashes
    /// does it there most often.
    pub fn tell_of_opening(tell: fn(&str, bool)) {
        let _ = TELL.set(tell);
    }

    /// The cards of this computer, fastest kind first, without opening them.
    pub fn cards() -> Vec<Card> {
        let all = Self::find(Self::instance());
        all.into_iter().map(|found| found.card).collect()
    }

    /// Every distinct GPU, fastest kind first. Empty if there is none.
    pub fn all() -> Vec<Self> {
        Self::all_that(|_| true)
    }

    pub fn all_that(wanted: impl Fn(&Card) -> bool) -> Vec<Self> {
        let all = Self::find(Self::instance()).into_iter();
        let all = all.filter(|found| wanted(&found.card));
        all.filter_map(|found| Self::first_of(found.adapters, &found.card.key))
            .collect()
    }

    fn first_of(adapters: Vec<wgpu::Adapter>, key: &str) -> Option<Self> {
        adapters.into_iter().find_map(|adapter| {
            let info = adapter.get_info();
            let opened = Self::open(adapter, key);
            opened
                .inspect_err(|error| warn!("{} ({:?}): {error}", info.name, info.backend))
                .ok()
        })
    }

    /// The GPU to draw a window with: the one with this key, or else the best one.
    pub fn for_surface(
        instance: &wgpu::Instance,
        surface: &wgpu::Surface,
        key: &str,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        if !key.is_empty() {
            let all = Self::find(instance).into_iter();
            if let Some(mut found) = all.into_iter().find(|found| found.card.key == key) {
                found
                    .adapters
                    .retain(|adapter| adapter.is_surface_supported(surface));
                if let Some(gpu) = Self::first_of(found.adapters, key) {
                    return Ok(gpu);
                }
            }
            warn!("the graphics card that was chosen for drawing cannot be used");
        }
        let adapter = Self::ask(|| {
            instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(surface),
                ..Default::default()
            })
        })?;
        let info = adapter.get_info();
        let left_out = LEFT_OUT.get().is_some_and(|all| all.contains(&kind(&info)));
        if Self::is_wanted(&info.name) && !left_out {
            return Ok(Self::open(adapter, &kind(&info))?);
        }
        let mut all = Self::find(instance).into_iter();
        let other = all.find_map(|mut found| {
            found
                .adapters
                .retain(|adapter| adapter.is_surface_supported(surface));
            Self::first_of(found.adapters, &found.card.key)
        });
        Ok(other.ok_or("no GPU has the name in MEMORIES_GPU")?)
    }

    /// The one with this key, or the best one for an empty key. Whether it can draw to a
    /// window is another question.
    pub fn with_key(instance: &wgpu::Instance, key: &str) -> Option<Self> {
        let mut all = Self::find(instance).into_iter();
        let found = all.find(|found| key.is_empty() || found.card.key == key)?;
        Self::first_of(found.adapters, &found.card.key)
    }

    /// Runs shaders on the CPU, for example lavapipe. Fine for correctness
    /// tests, meaningless for speed.
    pub fn is_software(&self) -> bool {
        self.info.device_type == wgpu::DeviceType::Cpu
    }

    /// Best GPU for a test, or `None` after saying that the test is skipped.
    /// With `MEMORIES_REQUIRE_GPU` set, a missing GPU fails the test instead.
    pub fn for_test() -> Option<Self> {
        // Asking the drivers is slow, and so is opening cards that nobody needs.
        static BEST: OnceLock<Option<(wgpu::Adapter, String)>> = OnceLock::new();
        let best = BEST.get_or_init(|| {
            let mut all = Self::find(Self::instance()).into_iter();
            all.find_map(|found| {
                let gpu = Self::first_of(found.adapters, &found.card.key)?;
                Some((gpu.adapter, gpu.key))
            })
        });
        let gpu = best
            .as_ref()
            .and_then(|(adapter, key)| Self::open(adapter.clone(), key).ok());
        match &gpu {
            Some(gpu) => eprintln!("GPU test on {} ({:?})", gpu.info.name, gpu.info.backend),
            None if std::env::var_os("MEMORIES_REQUIRE_GPU").is_some() => {
                panic!("MEMORIES_REQUIRE_GPU is set, but no GPU was found")
            }
            None => eprintln!("SKIPPED: no GPU, so this shader is not verified here"),
        }
        gpu
    }

    /// For tests that do not look at pixels: checks everything that is asked of it, and draws
    /// nothing. Needs no driver, and any number of them can work side by side.
    #[cfg(feature = "pretend")]
    pub fn pretend() -> Option<Self> {
        static ONLY: OnceLock<Option<wgpu::Adapter>> = OnceLock::new();
        let adapter = ONLY.get_or_init(|| {
            let mut wanted = wgpu::InstanceDescriptor::new_without_display_handle();
            wanted.backends = wgpu::Backends::NOOP;
            wanted.backend_options.noop = wgpu::NoopBackendOptions {
                enable: true,
                // Like a usual card, not one without limits.
                limits: Some(wgpu::Limits {
                    max_texture_dimension_2d: 16_384,
                    ..Default::default()
                }),
                features: Some(wgpu::Features::TEXTURE_COMPRESSION_BC),
                ..Default::default()
            };
            let instance = wgpu::Instance::new(wanted);
            let all = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::NOOP));
            all.into_iter().next()
        });
        Self::open(adapter.clone()?, "pretend").ok()
    }

    /// Copies a buffer back and waits. For tests and tools: it stalls.
    pub fn read_u32(&self, buffer: &wgpu::Buffer) -> Vec<u32> {
        let staging = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: buffer.size(),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(buffer, 0, &staging, 0, buffer.size());
        self.queue.submit([encoder.finish()]);
        staging.slice(..).map_async(wgpu::MapMode::Read, |result| {
            result.expect("the readback buffer can be mapped");
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("the GPU finishes");
        let bytes = staging
            .slice(..)
            .get_mapped_range()
            .expect("the buffer was mapped above");
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect()
    }
}

/// Waits for one of `wgpu`'s asynchronous calls.
pub fn block_on<T>(future: impl std::future::Future<Output = T>) -> T {
    pollster::block_on(future)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_card_has_its_own_name_with_every_driver() {
        use wgpu::Backend::{Dx12, Vulkan};
        let all = [
            ("a", Vulkan),
            ("b", Vulkan),
            ("a", Dx12),
            ("a", Vulkan),
            ("a", Dx12),
        ];
        let all = all.map(|(kind, backend)| (kind.to_owned(), backend));
        assert_eq!(numbered(&all), ["a", "b", "a", "a #2", "a #2"]);
    }

    #[test]
    fn only_wanted_cards_are_opened() {
        let cards = Gpu::cards();
        let Some(first) = cards.first() else { return };
        let one = Gpu::all_that(|card| card.key == first.key);
        assert_eq!(one.len(), 1);
        assert_eq!((&one[0].key, &one[0].info.name), (&first.key, &first.name));
        assert_eq!(Gpu::all_that(|_| false).len(), 0);
    }
}
