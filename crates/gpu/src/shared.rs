//! Textures of Direct3D 11, which decodes videos, opened for drawing. Nothing is copied.

use crate::Gpu;

impl Gpu {
    /// Whether [`Gpu::open_shared`] can work at all.
    pub fn opens_shared(&self) -> bool {
        #[cfg(windows)]
        return imp::can(self);
        #[cfg(not(windows))]
        false
    }

    /// Opens a texture in BGRA with 8 bits by its handle.
    ///
    /// # Safety
    /// The handle belongs to a texture of this size, with one level, on the same card. Whoever
    /// writes it has finished before it is drawn, and does not begin again before the card has
    /// drawn it.
    pub unsafe fn open_shared(&self, handle: isize, size: [u32; 2]) -> Option<wgpu::Texture> {
        #[cfg(windows)]
        // SAFETY: the caller promises it.
        return unsafe { imp::open(self, handle, size) };
        #[cfg(not(windows))]
        {
            let _ = (handle, size);
            None
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use ash::vk::ExternalMemoryHandleTypeFlags;
    use wgpu::hal;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Graphics::Direct3D12::ID3D12Resource;

    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

    pub fn can(gpu: &Gpu) -> bool {
        match gpu.info.backend {
            wgpu::Backend::Dx12 => true,
            wgpu::Backend::Vulkan => {
                // SAFETY: only asked for its list.
                let device = unsafe { gpu.device.as_hal::<hal::api::Vulkan>() };
                device.is_some_and(|device| {
                    let wanted = ash::khr::external_memory_win32::NAME;
                    device.enabled_device_extensions().contains(&wanted)
                })
            }
            _ => false,
        }
    }

    pub unsafe fn open(
        gpu: &Gpu,
        handle: isize,
        [width, height]: [u32; 2],
    ) -> Option<wgpu::Texture> {
        let handle = HANDLE(handle as *mut _);
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let about = wgpu::TextureDescriptor {
            label: None,
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        };
        // It has what the decoder wrote. Said to be ready for shaders already, because a
        // change from an unknown state may throw that away.
        let state = wgpu::wgt::TextureUses::RESOURCE;
        match gpu.info.backend {
            wgpu::Backend::Dx12 => {
                let mut found: Option<ID3D12Resource> = None;
                // SAFETY: the device lives until the end of this, and the caller promises the
                // rest.
                unsafe {
                    let device = gpu.device.as_hal::<hal::api::Dx12>()?;
                    device
                        .raw_device()
                        .OpenSharedHandle(handle, &mut found)
                        .inspect_err(|error| memories_log::warn!("a shared texture: {error}"))
                        .ok()?;
                    let texture = hal::dx12::Device::texture_from_raw(
                        found?,
                        FORMAT,
                        about.dimension,
                        size,
                        1,
                        1,
                        None,
                    );
                    drop(device);
                    let new = &gpu.device;
                    Some(
                        new.create_texture_from_hal::<hal::api::Dx12>(texture, &about, state, true),
                    )
                }
            }
            wgpu::Backend::Vulkan => {
                let inside = hal::TextureDescriptor {
                    label: None,
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: about.dimension,
                    format: FORMAT,
                    usage: state,
                    memory_flags: hal::MemoryFlags::empty(),
                    view_formats: Vec::new(),
                    texture_binding_view_dimension: None,
                };
                let kind = ExternalMemoryHandleTypeFlags::D3D11_TEXTURE;
                // SAFETY: as above.
                unsafe {
                    let device = gpu.device.as_hal::<hal::api::Vulkan>()?;
                    let texture = device
                        .texture_from_shared_handle(handle, kind, &inside)
                        .inspect_err(|error| memories_log::warn!("a shared texture: {error}"))
                        .ok()?;
                    drop(device);
                    let new = &gpu.device;
                    let known = new
                        .create_texture_from_hal::<hal::api::Vulkan>(texture, &about, state, true);
                    Some(known)
                }
            }
            _ => None,
        }
    }
}
