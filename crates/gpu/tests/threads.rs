use memories_gpu::Gpu;

/// The import opens GPUs while the windows draw, and tests run beside each other.
/// With object names this crashed inside the Vulkan loader.
#[test]
fn gpus_open_and_close_while_others_work() {
    if Gpu::for_test().is_none() {
        return;
    }
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..12 {
                    let gpu = Gpu::all().remove(0);
                    for _ in 0..300 {
                        drop(gpu.device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("named"),
                            size: 256,
                            usage: wgpu::BufferUsages::COPY_DST,
                            mapped_at_creation: false,
                        }));
                    }
                }
            });
        }
    });
}
