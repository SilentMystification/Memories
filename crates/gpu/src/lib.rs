//! GPU discovery and small helpers shared by compute code.

mod compute;

pub use compute::{storage_buffer, Compute, Scan};
use memories_log::warn;
pub use wgpu;

/// An opened GPU. Cheap to clone; clones share the device and its queue.
#[derive(Clone, Debug)]
pub struct Gpu {
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub info: wgpu::AdapterInfo,
}

impl Gpu {
    /// Opens an adapter with everything it offers that we can use.
    pub fn open(adapter: wgpu::Adapter) -> Result<Self, wgpu::RequestDeviceError> {
        let info = adapter.get_info();
        let descriptor = wgpu::DeviceDescriptor {
            label: Some(&info.name),
            required_features: adapter.features() & wgpu::Features::TEXTURE_COMPRESSION_BC,
            required_limits: adapter.limits(),
            ..Default::default()
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&descriptor))?;
        Ok(Self {
            adapter,
            device,
            queue,
            info,
        })
    }

    /// Access to the graphics drivers.
    ///
    /// Development builds of wgpu give the driver a name for every object. The
    /// Vulkan loader looks through a list for that without a lock, and crashes if
    /// another thread opens or closes a GPU meanwhile. So there are no names unless
    /// `WGPU_DEBUG=1` asks for them, for example to use RenderDoc.
    pub fn instance() -> wgpu::Instance {
        let mut wanted = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        if std::env::var_os("WGPU_DEBUG").is_none() {
            wanted.flags.remove(wgpu::InstanceFlags::DEBUG);
        }
        wgpu::Instance::new(wanted)
    }

    /// `MEMORIES_GPU=intel` leaves only GPUs with that in their name, to try the app
    /// on each of several.
    fn is_wanted(name: &str) -> bool {
        let wanted = std::env::var("MEMORIES_GPU").unwrap_or_default();
        name.to_lowercase().contains(&wanted.to_lowercase())
    }

    /// Every distinct GPU, fastest kind first. Empty if there is none.
    pub fn all() -> Vec<Self> {
        let instance = Self::instance();
        let mut adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::PRIMARY));
        adapters.sort_by_key(|adapter| match adapter.get_info().device_type {
            wgpu::DeviceType::DiscreteGpu => 0,
            wgpu::DeviceType::IntegratedGpu => 1,
            wgpu::DeviceType::VirtualGpu | wgpu::DeviceType::Other => 2,
            wgpu::DeviceType::Cpu => 3,
        });
        let mut gpus: Vec<Self> = Vec::new();
        for adapter in adapters {
            let info = adapter.get_info();
            if !Self::is_wanted(&info.name) {
                continue;
            }
            // Windows lists each GPU once for Vulkan and once for Direct3D.
            let known = gpus.iter().any(|gpu| {
                gpu.info.backend != info.backend
                    && (gpu.info.vendor, gpu.info.device) == (info.vendor, info.device)
            });
            if !known {
                match Self::open(adapter) {
                    Ok(gpu) => gpus.push(gpu),
                    Err(error) => warn!("{} ({:?}): {error}", info.name, info.backend),
                }
            }
        }
        gpus
    }

    /// The GPU to draw a window with.
    pub fn for_surface(
        instance: &wgpu::Instance,
        surface: &wgpu::Surface,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(surface),
            ..Default::default()
        }))?;
        if Self::is_wanted(&adapter.get_info().name) {
            return Ok(Self::open(adapter)?);
        }
        let all = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::PRIMARY));
        let other = all.into_iter().find(|adapter| {
            Self::is_wanted(&adapter.get_info().name) && adapter.is_surface_supported(surface)
        });
        Ok(Self::open(
            other.ok_or("no GPU has the name in MEMORIES_GPU")?,
        )?)
    }

    /// Runs shaders on the CPU, for example lavapipe. Fine for correctness
    /// tests, meaningless for speed.
    pub fn is_software(&self) -> bool {
        self.info.device_type == wgpu::DeviceType::Cpu
    }

    /// Best GPU for a test, or `None` after saying that the test is skipped.
    /// With `MEMORIES_REQUIRE_GPU` set, a missing GPU fails the test instead.
    pub fn for_test() -> Option<Self> {
        let gpu = Self::all().into_iter().next();
        match &gpu {
            Some(gpu) => eprintln!("GPU test on {} ({:?})", gpu.info.name, gpu.info.backend),
            None if std::env::var_os("MEMORIES_REQUIRE_GPU").is_some() => {
                panic!("MEMORIES_REQUIRE_GPU is set, but no GPU was found")
            }
            None => eprintln!("SKIPPED: no GPU, so this shader is not verified here"),
        }
        gpu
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
