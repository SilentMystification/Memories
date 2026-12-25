use crate::Gpu;

/// A zeroed storage buffer that shaders can use and tests can read.
pub fn storage_buffer(gpu: &Gpu, label: &str, words: u64) -> wgpu::Buffer {
    gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: words.max(1) * 4,
        usage: wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_SRC
            | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// One compute entry point whose resources are all in bind group 0.
pub struct Compute {
    pipeline: wgpu::ComputePipeline,
}

impl Compute {
    pub fn new(gpu: &Gpu, module: &wgpu::ShaderModule, entry_point: &str) -> Self {
        let pipeline = gpu
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry_point),
                layout: None,
                module,
                entry_point: Some(entry_point),
                compilation_options: Default::default(),
                cache: None,
            });
        Self { pipeline }
    }

    /// Records one dispatch. `buffers` lists exactly the bindings that the
    /// entry point uses. Each dispatch sees the results of earlier ones.
    pub fn dispatch(
        &self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        buffers: &[(u32, &wgpu::Buffer)],
        workgroups: u32,
    ) {
        self.dispatch_with(gpu, encoder, None, buffers, [workgroups, 1]);
    }

    /// Like [`Compute::dispatch`], with a part of a buffer as binding 0 and
    /// workgroups in two directions.
    pub fn dispatch_with(
        &self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        first: Option<wgpu::BufferBinding>,
        buffers: &[(u32, &wgpu::Buffer)],
        [x, y]: [u32; 2],
    ) {
        let first = first.map(|part| wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(part),
        });
        let others = buffers
            .iter()
            .map(|&(binding, buffer)| wgpu::BindGroupEntry {
                binding,
                resource: buffer.as_entire_binding(),
            });
        let entries: Vec<_> = first.into_iter().chain(others).collect();
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        pass.dispatch_workgroups(x, y, 1);
    }
}

/// Exclusive prefix sum over a buffer, in place.
pub struct Scan {
    up: Compute,
    down: Compute,
    words_per_item: u64,
}

const SCAN: &str = "
@group(0) @binding(0) var<storage, read_write> lower: array<Item>;
@group(0) @binding(1) var<storage, read_write> upper: array<Item>;
const CHUNK = 64u;

@compute @workgroup_size(64)
fn up(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= arrayLength(&upper) { return; }
    let end = min((id.x + 1u) * CHUNK, arrayLength(&lower));
    var sum = Item();
    for (var i = id.x * CHUNK; i < end; i++) { sum += lower[i]; }
    upper[id.x] = sum;
}

@compute @workgroup_size(64)
fn down(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= arrayLength(&upper) { return; }
    let end = min((id.x + 1u) * CHUNK, arrayLength(&lower));
    var sum = upper[id.x];
    for (var i = id.x * CHUNK; i < end; i++) {
        let item = lower[i];
        lower[i] = sum;
        sum += item;
    }
}
";

impl Scan {
    /// `item` is the WGSL type to add up, `words_per_item` its size.
    pub fn new(gpu: &Gpu, item: &str, words_per_item: u64) -> Self {
        let module = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("prefix sum"),
                source: wgpu::ShaderSource::Wgsl(format!("alias Item = {item};{SCAN}").into()),
            });
        Self {
            up: Compute::new(gpu, &module, "up"),
            down: Compute::new(gpu, &module, "down"),
            words_per_item,
        }
    }

    pub fn record(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, items: &wgpu::Buffer) {
        // Each level holds the sums of 64 items of the one below.
        let mut levels = vec![items.clone()];
        let mut count = items.size() / 4 / self.words_per_item;
        while count > 1 || levels.len() == 1 {
            count = count.div_ceil(64);
            let words = count * self.words_per_item;
            levels.push(storage_buffer(gpu, "prefix sum", words));
        }
        let groups = |upper: &wgpu::Buffer| {
            let count = upper.size() / 4 / self.words_per_item;
            count.div_ceil(64) as u32
        };
        for pair in levels.windows(2) {
            let buffers = [(0, &pair[0]), (1, &pair[1])];
            self.up.dispatch(gpu, encoder, &buffers, groups(&pair[1]));
        }
        encoder.clear_buffer(levels.last().expect("never empty"), 0, None);
        for pair in levels.windows(2).rev() {
            let buffers = [(0, &pair[0]), (1, &pair[1])];
            self.down.dispatch(gpu, encoder, &buffers, groups(&pair[1]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_sums() {
        let Some(gpu) = Gpu::for_test() else { return };
        let scan = Scan::new(&gpu, "u32", 1);
        for count in [1u32, 2, 63, 64, 65, 4096, 4097, 300_000] {
            let values: Vec<u32> = (0..count)
                .map(|i| i.wrapping_mul(2_654_435_761) >> 20)
                .collect();
            let buffer = storage_buffer(&gpu, "values", count.into());
            let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
            gpu.queue.write_buffer(&buffer, 0, &bytes);
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            scan.record(&gpu, &mut encoder, &buffer);
            gpu.queue.submit([encoder.finish()]);
            let mut expected = Vec::new();
            let mut sum = 0u32;
            for value in &values {
                expected.push(sum);
                sum = sum.wrapping_add(*value);
            }
            assert!(gpu.read_u32(&buffer) == expected, "{count} items");
        }
    }
}
