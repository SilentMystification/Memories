//! What the graphics card does for a picture of one size. A step that treats each pixel alone
//! becomes a part of the step before, so that nothing is stored between them. What is no
//! longer needed makes room for later results.

use crate::host::{self, Array};
use crate::kernels::{self, Kind, Start, Window, MOST_INPUTS};
use crate::onnx::{Graph, Node, Tensor};
use crate::{error, Error};
use memories_gpu::{wgpu, Gpu};
use std::collections::{HashMap, HashSet};

/// Layers, height and width.
type Shape = [usize; 3];

/// Multiplications that the graphics card gets at once. Between two such parts it can draw
/// the window.
const AT_ONCE: u64 = 200_000_000;
/// More than any picture that a model looks at.
const MOST_VALUES: usize = 1 << 28;

pub struct Plan {
    input: wgpu::Buffer,
    steps: Vec<Step>,
    /// What is read back: its name, shape and place in `staging`.
    reads: Vec<(String, Shape, u64)>,
    copies: Vec<(wgpu::Buffer, u64, u64)>,
    staging: wgpu::Buffer,
    /// The rest, for the processor.
    host: Vec<usize>,
}

struct Step {
    pipeline: wgpu::ComputePipeline,
    group: wgpu::BindGroup,
    groups: [u32; 3],
    cost: u64,
}

enum Input {
    Value(String),
    Weights(String),
}

/// A step that can still take more in.
struct Kernel {
    start: Start,
    inputs: Vec<(Input, Kind)>,
    after: Vec<String>,
    from: Shape,
    out: Shape,
    cost: u64,
}

impl Kernel {
    fn new(start: Start, value: &str, from: Shape, out: Shape) -> Self {
        Self {
            start,
            inputs: vec![(Input::Value(value.to_owned()), Kind::Vectors)],
            after: Vec::new(),
            from,
            out,
            cost: 0,
        }
    }
}

struct Making<'a> {
    gpu: &'a Gpu,
    graph: &'a Graph,
    pipelines: &'a mut HashMap<String, wgpu::ComputePipeline>,
    weights: &'a mut HashMap<String, wgpu::Buffer>,
    shapes: HashMap<String, Shape>,
    /// How often each result is still needed.
    uses: HashMap<String, usize>,
    waiting: HashMap<String, Kernel>,
    buffers: Vec<wgpu::Buffer>,
    free: Vec<usize>,
    places: HashMap<String, usize>,
    steps: Vec<Step>,
}

fn blocks(layers: usize) -> usize {
    layers.div_ceil(4)
}

fn size(shape: Shape) -> u64 {
    (blocks(shape[0]) * shape[1] * shape[2] * 16) as u64
}

fn bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// Whether these can only be done by the processor.
fn ends(node: &Node) -> bool {
    ["Transpose", "Reshape", "Flatten", "Gemm"].contains(&node.op.as_str())
}

impl Plan {
    pub fn new(
        gpu: &Gpu,
        graph: &Graph,
        outputs: &[String],
        shape: Shape,
        (pipelines, weights): (
            &mut HashMap<String, wgpu::ComputePipeline>,
            &mut HashMap<String, wgpu::Buffer>,
        ),
    ) -> Result<Self, Error> {
        let nodes = needed(graph, outputs)?;
        let mut uses: HashMap<String, usize> = HashMap::new();
        let inputs = nodes.iter().flat_map(|i| &graph.nodes[*i].inputs);
        for name in inputs.chain(outputs) {
            *uses.entry(name.clone()).or_default() += 1;
        }
        let mut making = Making {
            gpu,
            graph,
            pipelines,
            weights,
            shapes: HashMap::from([(graph.input.clone(), shape)]),
            uses,
            waiting: HashMap::new(),
            buffers: Vec::new(),
            free: Vec::new(),
            places: HashMap::new(),
            steps: Vec::new(),
        };
        let input = making.room(&graph.input, shape)?;
        let mut on_host: HashSet<&str> = HashSet::new();
        let mut host = Vec::new();
        let mut wanted: Vec<&str> = Vec::new();
        for i in nodes {
            let node = &graph.nodes[i];
            let late = node.inputs.iter().any(|n| on_host.contains(n.as_str()));
            if late || ends(node) {
                if !host::knows(&node.op) {
                    return Err(error(format!("unknown step at the end: {}", node.op)));
                }
                let from_gpu = node.inputs.iter().map(String::as_str);
                wanted.extend(from_gpu.filter(|n| making.shapes.contains_key(*n)));
                on_host.extend(node.outputs.iter().map(String::as_str));
                host.push(i);
            } else {
                making.add(node)?;
            }
        }
        let own = outputs.iter().map(String::as_str);
        wanted.extend(own.filter(|name| !on_host.contains(name)));
        wanted.sort_unstable();
        wanted.dedup();
        let (mut reads, mut copies, mut end) = (Vec::new(), Vec::new(), 0);
        for name in wanted {
            let place = making.flush(name)?;
            let shape = making.shape(name)?;
            reads.push((name.to_owned(), shape, end));
            copies.push((making.buffers[place].clone(), end, size(shape)));
            end += size(shape);
        }
        let staging = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("results"),
            size: end.max(16),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        Ok(Self {
            input: making.buffers[input].clone(),
            steps: making.steps,
            reads,
            copies,
            staging,
            host,
        })
    }

    pub fn run(
        &self,
        gpu: &Gpu,
        graph: &Graph,
        outputs: &[String],
        values: &[f32],
        [_, h, w]: Shape,
    ) -> Result<Vec<Vec<f32>>, Error> {
        let mut packed = vec![0u8; self.input.size() as usize];
        let plane = h * w;
        for (layer, values) in values.chunks_exact(plane).enumerate() {
            let own = &mut packed[layer / 4 * plane * 16..];
            for (pixel, value) in own.as_chunks_mut::<16>().0.iter_mut().zip(values) {
                pixel[layer % 4 * 4..][..4].copy_from_slice(&value.to_le_bytes());
            }
        }
        gpu.queue.write_buffer(&self.input, 0, &packed);
        let mut left = &self.steps[..];
        while !left.is_empty() {
            let mut cost = 0;
            let more = left.iter().take_while(|step| {
                let first = cost == 0;
                cost += step.cost.max(1);
                first || cost <= AT_ONCE
            });
            let (now, later) = left.split_at(more.count());
            left = later;
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            let mut pass = encoder.begin_compute_pass(&Default::default());
            for step in now {
                pass.set_pipeline(&step.pipeline);
                pass.set_bind_group(0, &step.group, &[]);
                let [x, y, z] = step.groups;
                pass.dispatch_workgroups(x, y, z);
            }
            drop(pass);
            gpu.queue.submit([encoder.finish()]);
        }
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        for (buffer, at, size) in &self.copies {
            encoder.copy_buffer_to_buffer(buffer, 0, &self.staging, *at, *size);
        }
        gpu.queue.submit([encoder.finish()]);
        let (send, receive) = std::sync::mpsc::channel();
        self.staging
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = send.send(result.is_ok());
            });
        let done = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        if done.is_err() || receive.try_recv() != Ok(true) {
            return Err(error("the graphics card stopped"));
        }
        let mut all = HashMap::new();
        {
            let mapped = self.staging.slice(..).get_mapped_range();
            let mapped = mapped.map_err(|e| error(format!("no results: {e}")))?;
            for (name, [c, h, w], at) in &self.reads {
                let mut values = Vec::with_capacity(c * h * w);
                for layer in 0..*c {
                    let start = *at as usize + layer / 4 * h * w * 16;
                    let own = &mapped[start..][..h * w * 16];
                    values.extend(own.as_chunks::<16>().0.iter().map(|pixel| {
                        let four = pixel.as_chunks::<4>().0;
                        f32::from_le_bytes(four[layer % 4])
                    }));
                }
                let shape = vec![1, *c, *h, *w];
                all.insert(name.clone(), Array { shape, values });
            }
        }
        self.staging.unmap();
        for i in &self.host {
            let node = &graph.nodes[*i];
            let made = host::run(node, graph, &all)?;
            all.insert(node.outputs[0].clone(), made);
        }
        let found = outputs.iter().map(|name| {
            let array = all.get(name).ok_or_else(|| error("a result is missing"))?;
            Ok(array.values.clone())
        });
        found.collect()
    }
}

/// The steps that these results need, in their order.
fn needed(graph: &Graph, outputs: &[String]) -> Result<Vec<usize>, Error> {
    let mut wanted: HashSet<&str> = outputs.iter().map(String::as_str).collect();
    let mut out = Vec::new();
    for (i, node) in graph.nodes.iter().enumerate().rev() {
        if node
            .outputs
            .iter()
            .any(|name| wanted.contains(name.as_str()))
        {
            wanted.extend(node.inputs.iter().map(String::as_str));
            out.push(i);
        }
    }
    out.reverse();
    let mut made: HashSet<&str> = HashSet::from([graph.input.as_str()]);
    for i in &out {
        made.extend(graph.nodes[*i].outputs.iter().map(String::as_str));
    }
    match outputs.iter().find(|name| !made.contains(name.as_str())) {
        Some(name) => Err(error(format!("the model has no output {name}"))),
        None => Ok(out),
    }
}

impl Making<'_> {
    fn shape(&self, name: &str) -> Result<Shape, Error> {
        let shape = self.shapes.get(name).copied();
        shape.ok_or_else(|| error(format!("nothing makes {name}")))
    }

    fn room(&mut self, name: &str, shape: Shape) -> Result<usize, Error> {
        let need = size(shape);
        if shape.contains(&0) || need > self.gpu.device.limits().max_storage_buffer_binding_size {
            return Err(error("a result has a wrong size"));
        }
        let fits = |i: &usize| self.buffers[*i].size() >= need;
        let best = (0..self.free.len())
            .filter(|at| fits(&self.free[*at]))
            .min_by_key(|at| self.buffers[self.free[*at]].size());
        let place = match best {
            Some(at) => self.free.swap_remove(at),
            None => {
                let buffer = memories_gpu::storage_buffer(self.gpu, "layers", need / 4);
                self.buffers.push(buffer);
                self.buffers.len() - 1
            }
        };
        self.places.insert(name.to_owned(), place);
        Ok(place)
    }

    /// The step that makes this, to add something to it. If others need the result too, a new
    /// one that begins with it.
    fn kernel(&mut self, name: &str) -> Result<Kernel, Error> {
        let alone = self.uses.get(name) == Some(&1);
        if let Some(kernel) = self.waiting.remove(name) {
            if alone {
                return Ok(kernel);
            }
            self.waiting.insert(name.to_owned(), kernel);
        }
        self.flush(name)?;
        let shape = self.shape(name)?;
        Ok(Kernel::new(Start::Load, name, shape, shape))
    }

    /// The same, with room for so many more inputs.
    fn kernel_for(&mut self, name: &str, inputs: usize) -> Result<Kernel, Error> {
        let kernel = self.kernel(name)?;
        if kernel.inputs.len() + inputs <= MOST_INPUTS {
            return Ok(kernel);
        }
        self.waiting.insert(name.to_owned(), kernel);
        self.flush(name)?;
        self.kernel(name)
    }

    /// The buffer that has this result. What makes it is written down now, if it was not yet.
    fn flush(&mut self, name: &str) -> Result<usize, Error> {
        let Some(kernel) = self.waiting.remove(name) else {
            let place = self.places.get(name).copied();
            return place.ok_or_else(|| error(format!("nothing makes {name}")));
        };
        let place = self.room(name, kernel.out)?;
        let device = &self.gpu.device;
        let kinds: Vec<Kind> = kernel.inputs.iter().map(|(_, kind)| *kind).collect();
        let text = kernels::text(&kernel.start, &kinds, &kernel.after);
        if !self.pipelines.contains_key(&text) {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("network"),
                source: wgpu::ShaderSource::Wgsl(text.as_str().into()),
            });
            let descriptor = wgpu::ComputePipelineDescriptor {
                label: Some("network"),
                layout: None,
                module: &module,
                entry_point: Some("main"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    // Everything is written before it is read.
                    zero_initialize_workgroup_memory: false,
                    ..Default::default()
                },
                cache: None,
            };
            let pipeline = device.create_compute_pipeline(&descriptor);
            self.pipelines.insert(text.clone(), pipeline);
        }
        let pipeline = self.pipelines[&text].clone();
        let sizes = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sizes"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let numbers = [kernel.out, kernel.from].map(|[c, h, w]| [w, h, blocks(c), 0]);
        let numbers = numbers.as_flattened().iter();
        let numbers: Vec<u8> = numbers.flat_map(|n| (*n as u32).to_le_bytes()).collect();
        self.gpu.queue.write_buffer(&sizes, 0, &numbers);
        let own = |(input, _): &(Input, Kind)| match input {
            Input::Value(name) => self.places.get(name).map(|i| self.buffers[*i].clone()),
            Input::Weights(key) => self.weights.get(key).cloned(),
        };
        let mut buffers = vec![sizes, self.buffers[place].clone()];
        for input in &kernel.inputs {
            buffers.push(own(input).ok_or_else(|| error("an input is missing"))?);
        }
        let entries: Vec<_> = (0..).zip(&buffers).collect();
        let entries: Vec<_> = entries
            .into_iter()
            .map(|(binding, buffer)| wgpu::BindGroupEntry {
                binding,
                resource: buffer.as_entire_binding(),
            })
            .collect();
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        let [c, h, w] = kernel.out;
        self.steps.push(Step {
            pipeline,
            group,
            groups: [w.div_ceil(8), h.div_ceil(8), blocks(c)].map(|n| n as u32),
            cost: kernel.cost,
        });
        for (input, _) in &kernel.inputs {
            let Input::Value(name) = input else { continue };
            let left = self.uses.entry(name.clone()).or_default();
            *left = left.saturating_sub(1);
            if *left == 0 {
                self.free.extend(self.places.remove(name));
            }
        }
        Ok(place)
    }

    fn done(&mut self, node: &Node, kernel: Kernel) -> Result<(), Error> {
        let [c, h, w] = kernel.out;
        let values = c.checked_mul(h).and_then(|n| n.checked_mul(w));
        if values.is_none_or(|n| n == 0 || n > MOST_VALUES) {
            return Err(error("a result has a wrong size"));
        }
        let output = node.outputs.first();
        let output = output.ok_or_else(|| error("a step without a result"))?;
        self.shapes.insert(output.clone(), kernel.out);
        self.waiting.insert(output.clone(), kernel);
        Ok(())
    }

    fn known(&self, name: Option<&String>) -> Option<&Tensor> {
        self.graph.known.get(name?)
    }

    fn keep(&mut self, key: &str, make: impl FnOnce() -> Vec<f32>) -> Input {
        if !self.weights.contains_key(key) {
            let values = make();
            let words = values.len() as u64;
            let buffer = memories_gpu::storage_buffer(self.gpu, "weights", words);
            self.gpu.queue.write_buffer(&buffer, 0, &bytes(&values));
            self.weights.insert(key.to_owned(), buffer);
        }
        Input::Weights(key.to_owned())
    }

    /// One number for each layer. `rest` is for places that no layer has.
    fn each_layer(&mut self, key: &str, values: &[f32], rest: f32) -> Input {
        self.keep(&format!("{key} each layer, {rest}"), || {
            let mut values = values.to_vec();
            values.resize(blocks(values.len()) * 4, rest);
            values
        })
    }

    /// Weights as squares of four by four. `values` gives one of a result layer, a layer that
    /// it is made of, and a place in the window.
    fn squares(
        &mut self,
        key: &str,
        [out, from, count]: [usize; 3],
        value: impl Fn(usize, usize, usize) -> f32,
    ) -> Input {
        self.keep(key, || {
            let mut squares = vec![0.0; blocks(out) * blocks(from) * count * 16];
            for o in 0..out {
                for i in 0..from {
                    let first = (o / 4 * blocks(from) + i / 4) * count;
                    for k in 0..count {
                        squares[(first + k) * 16 + i % 4 * 4 + o % 4] = value(o, i, k);
                    }
                }
            }
            squares
        })
    }

    fn add(&mut self, node: &Node) -> Result<(), Error> {
        let fail = |why: &str| error(format!("a step cannot be done: {}, {why}", node.op));
        let first = node.inputs.first().ok_or_else(|| fail("no input"))?;
        let simple = |kernel: Result<Kernel, Error>, line: String| {
            let mut kernel = kernel?;
            kernel.after.push(line);
            Ok(kernel)
        };
        let kernel = match node.op.as_str() {
            "Relu" => simple(self.kernel(first), "v = max(v, vec4f());".into()),
            "Erf" => simple(self.kernel(first), "v = error_function(v);".into()),
            "Sigmoid" => {
                let line = "v = 1.0 / (1.0 + exp(-clamp(v, vec4f(-80.0), vec4f(80.0))));";
                simple(self.kernel(first), line.into())
            }
            "HardSigmoid" => {
                let (slope, more) = (node.real("alpha", 0.2), node.real("beta", 0.5));
                let line = format!("v = saturate(v * {slope:?}f + {more:?}f);");
                simple(self.kernel(first), line)
            }
            "PRelu" => {
                let slopes = self.known(node.inputs.get(1)).and_then(|t| t.real());
                let slopes = slopes.ok_or_else(|| fail("no slopes"))?.to_vec();
                if slopes.len() != self.shape(first)?[0] {
                    return Err(fail("another number of slopes"));
                }
                let mut kernel = self.kernel_for(first, 1)?;
                let slopes = self.each_layer(&node.inputs[1], &slopes, 0.0);
                let i = kernel.inputs.len();
                kernel.inputs.push((slopes, Kind::Vectors));
                let line = format!("v = select(v * a{i}[id.z], v, v > vec4f());");
                simple(Ok(kernel), line)
            }
            "BatchNormalization" => {
                let normal = host::normal(node, self.graph);
                let (scale, more) = normal.ok_or_else(|| fail("wrong numbers"))?;
                if scale.len() != self.shape(first)?[0] {
                    return Err(fail("another number of layers"));
                }
                let mut kernel = self.kernel_for(first, 2)?;
                let key = &node.outputs[0];
                let i = kernel.inputs.len();
                for (what, values) in [("scale", scale), ("more", more)] {
                    let own = self.each_layer(&format!("{key} {what}"), &values, 0.0);
                    kernel.inputs.push((own, Kind::Vectors));
                }
                let line = format!("v = v * a{i}[id.z] + a{}[id.z];", i + 1);
                simple(Ok(kernel), line)
            }
            "Add" | "Sub" | "Mul" | "Div" => self.two(node),
            "Conv" => self.conv(node),
            "ConvTranspose" => self.grow(node),
            "MaxPool" => {
                let from = self.shape(first)?;
                let side = node.wholes("kernel_shape").unwrap_or_default();
                let &[h, w] = side else {
                    return Err(fail("wrong window"));
                };
                if node.whole("ceil_mode", 0) != 0 {
                    return Err(fail("unknown way to round"));
                }
                let (window, [h, w]) = window(node, [h as usize, w as usize], from)?;
                self.flush(first)?;
                let out = [from[0], h, w];
                Ok(Kernel::new(Start::Most(window), first, from, out))
            }
            "GlobalAveragePool" => self.mean(node, first),
            "ReduceMean" => {
                let axes = self.known(node.inputs.get(1)).and_then(|t| t.whole());
                let axes = node.wholes("axes").or(axes).unwrap_or_default();
                if ![&[2, 3][..], &[-2, -1]].contains(&axes) || node.whole("keepdims", 1) != 1 {
                    return Err(fail("unknown directions"));
                }
                self.mean(node, first)
            }
            "Resize" => self.enlarge(node, first),
            "Concat" => {
                let [_, h, w] = self.shape(first)?;
                if node.whole("axis", 1) != 1 || node.inputs.len() > MOST_INPUTS {
                    return Err(fail("unknown direction"));
                }
                let mut layers = Vec::new();
                for name in &node.inputs {
                    let shape = self.shape(name)?;
                    if shape[1..] != [h, w] {
                        return Err(fail("different sizes"));
                    }
                    self.flush(name)?;
                    layers.push(shape[0]);
                }
                let out = [layers.iter().sum(), h, w];
                let mut kernel = Kernel::new(Start::Join(layers), first, out, out);
                let others = node.inputs[1..].iter();
                let others = others.map(|name| (Input::Value(name.clone()), Kind::Vectors));
                kernel.inputs.extend(others);
                Ok(kernel)
            }
            _ => Err(fail("not known")),
        };
        self.done(node, kernel?)
    }

    /// Two numbers become one.
    fn two(&mut self, node: &Node) -> Result<Kernel, Error> {
        let fail = |why: &str| error(format!("a step cannot be done: {}, {why}", node.op));
        let [a, b] = &node.inputs[..] else {
            return Err(fail("not two inputs"));
        };
        // The one that is as large as the result, and the other.
        let count = |name: &String| self.shapes.get(name).map_or(0, |s| s.iter().product());
        let swap = count(b) > count(a) || {
            // Of two that are as large, one that can take the other in.
            let good = |name| self.waiting.contains_key(name) && self.uses.get(name) == Some(&1);
            count(a) == count(b) && !good(a) && good(b)
        };
        let (large, small) = if swap { (b, a) } else { (a, b) };
        let shape = self.shape(large)?;
        let rest = if node.op == "Div" { 1.0 } else { 0.0 };
        let known = self.known(Some(small)).map(|t| (t.real(), t.shape.clone()));
        let (mut kernel, other) = if let Some((values, own)) = known {
            let values = values.ok_or_else(|| fail("no numbers"))?.to_vec();
            if let [value] = values[..] {
                if !value.is_finite() {
                    return Err(fail("a wrong number"));
                }
                (self.kernel(large)?, format!("vec4f({value:?}f)"))
            } else {
                let after = own.len().checked_sub(3).map(|i| &own[i..]);
                if after != Some(&[shape[0], 1, 1]) || values.len() != shape[0] {
                    return Err(fail("unknown shape"));
                }
                let mut kernel = self.kernel_for(large, 1)?;
                let input = self.each_layer(small, &values, rest);
                kernel.inputs.push((input, Kind::Vectors));
                let i = kernel.inputs.len() - 1;
                (kernel, format!("a{i}[id.z]"))
            }
        } else {
            let own = self.shape(small)?;
            let at = match own {
                own if own == shape => "at",
                own if own == [shape[0], 1, 1] => "id.z",
                _ => return Err(fail("unknown shapes")),
            };
            self.flush(small)?;
            let mut kernel = self.kernel_for(large, 1)?;
            let input = Input::Value(small.clone());
            kernel.inputs.push((input, Kind::Vectors));
            let i = kernel.inputs.len() - 1;
            (kernel, format!("a{i}[{at}]"))
        };
        let sign = match node.op.as_str() {
            "Add" => '+',
            "Sub" => '-',
            "Mul" => '*',
            _ => '/',
        };
        kernel.after.push(match swap {
            true => format!("v = {other} {sign} v;"),
            false => format!("v = v {sign} {other};"),
        });
        Ok(kernel)
    }

    fn conv(&mut self, node: &Node) -> Result<Kernel, Error> {
        let fail = |why: &str| error(format!("a step cannot be done: {}, {why}", node.op));
        let graph = self.graph;
        let first = &node.inputs[0];
        let from = self.shape(first)?;
        let name = node.inputs.get(1).ok_or_else(|| fail("no weights"))?;
        let weights = graph.known.get(name).ok_or_else(|| fail("no weights"))?;
        let values = weights.real().ok_or_else(|| fail("no weights"))?;
        let [out, each, h, w] = weights.shape[..] else {
            return Err(fail("unknown shape"));
        };
        let together = node.whole("group", 1);
        let near = node.wholes("dilations");
        if near.is_some_and(|far| far.iter().any(|far| *far != 1)) {
            return Err(fail("a window with holes"));
        }
        let (window, [high, wide]) = window(node, [h, w], from)?;
        self.flush(first)?;
        let count = h * w;
        let shape = [out, high, wide];
        let mut kernel = if together == 1 && each == from[0] {
            let mut kernel = Kernel::new(Start::Conv(window), first, from, shape);
            let own = self.squares(name, [out, each, count], |o, i, k| {
                values[(o * each + i) * count + k]
            });
            kernel.inputs.push((own, Kind::Matrices));
            kernel
        } else if together as usize == from[0] && out == from[0] && each == 1 {
            let mut kernel = Kernel::new(Start::Alone(window), first, from, shape);
            let own = self.keep(&format!("{name} alone"), || {
                let mut layers = vec![0.0; blocks(out) * count * 4];
                for (i, value) in values.iter().enumerate() {
                    let (layer, k) = (i / count, i % count);
                    layers[(layer / 4 * count + k) * 4 + layer % 4] = *value;
                }
                layers
            });
            kernel.inputs.push((own, Kind::Vectors));
            kernel
        } else {
            return Err(fail("unknown groups"));
        };
        kernel.cost = (shape.iter().product::<usize>() * each * count) as u64;
        self.and_more(node, &mut kernel)?;
        Ok(kernel)
    }

    /// What the third input adds to each layer.
    fn and_more(&mut self, node: &Node, kernel: &mut Kernel) -> Result<(), Error> {
        let Some(name) = node.inputs.get(2).filter(|name| !name.is_empty()) else {
            return Ok(());
        };
        let values = self.known(Some(name)).and_then(|t| t.real());
        let values = values.filter(|values| values.len() == kernel.out[0]);
        let values = values.ok_or_else(|| error("wrong numbers to add"))?;
        let values = values.to_vec();
        let i = kernel.inputs.len();
        let own = self.each_layer(name, &values, 0.0);
        kernel.inputs.push((own, Kind::Vectors));
        kernel.after.push(format!("v += a{i}[id.z];"));
        Ok(())
    }

    fn grow(&mut self, node: &Node) -> Result<Kernel, Error> {
        let fail = |why: &str| error(format!("a step cannot be done: {}, {why}", node.op));
        let graph = self.graph;
        let first = &node.inputs[0];
        let from = self.shape(first)?;
        let name = node.inputs.get(1).ok_or_else(|| fail("no weights"))?;
        let weights = graph.known.get(name).ok_or_else(|| fail("no weights"))?;
        let values = weights.real().ok_or_else(|| fail("no weights"))?;
        let [each, out, side, other] = weights.shape[..] else {
            return Err(fail("unknown shape"));
        };
        let same = |name, wanted: i64| {
            let all = node.wholes(name);
            all.is_none_or(|all| all.iter().all(|value| *value == wanted))
        };
        // Only pixels that become squares which do not touch.
        if side != other
            || each != from[0]
            || node.whole("group", 1) != 1
            || node.wholes("strides") != Some(&[side as i64; 2])
            || !same("pads", 0)
            || !same("output_padding", 0)
            || !same("dilations", 1)
        {
            return Err(fail("unknown window"));
        }
        self.flush(first)?;
        let count = side * side;
        let shape = [out, from[1] * side, from[2] * side];
        let mut kernel = Kernel::new(Start::Grow(side), first, from, shape);
        let own = self.squares(name, [out, each, count], |o, i, k| {
            values[(i * out + o) * count + k]
        });
        kernel.inputs.push((own, Kind::Matrices));
        kernel.cost = (shape.iter().product::<usize>() * each) as u64;
        self.and_more(node, &mut kernel)?;
        Ok(kernel)
    }

    /// Of all pixels: first of the rows, then of what they gave.
    fn mean(&mut self, node: &Node, first: &str) -> Result<Kernel, Error> {
        let from = self.shape(first)?;
        self.flush(first)?;
        let rows = format!("{} rows", node.outputs[0]);
        let half = [from[0], from[1], 1];
        self.shapes.insert(rows.clone(), half);
        self.uses.insert(rows.clone(), 1);
        let kernel = Kernel::new(Start::MeanOfRow, first, from, half);
        self.waiting.insert(rows.clone(), kernel);
        self.flush(&rows)?;
        let out = [from[0], 1, 1];
        Ok(Kernel::new(Start::MeanOfColumn, &rows, half, out))
    }

    fn enlarge(&mut self, node: &Node, first: &str) -> Result<Kernel, Error> {
        let fail = |why: &str| error(format!("a step cannot be done: {}, {why}", node.op));
        let [c, h, w] = self.shape(first)?;
        let scales = self.known(node.inputs.get(2)).and_then(|t| t.real());
        let sizes = self.known(node.inputs.get(3)).and_then(|t| t.whole());
        let times = match (scales, sizes) {
            (Some(&[1.0, 1.0, y, x]), _) => [y, x],
            (_, Some(&[1, _, y, x])) => [y as f32 / h as f32, x as f32 / w as f32],
            _ => return Err(fail("unknown size")),
        };
        // Whole numbers of times, for which these ways to round are the same.
        let way = (
            node.text("coordinate_transformation_mode"),
            node.text("nearest_mode"),
        );
        let good = matches!(way, ("asymmetric", "floor") | ("" | "half_pixel", _));
        let nearest = ["", "nearest"].contains(&node.text("mode"));
        let whole = times
            .iter()
            .all(|t| t.fract() == 0.0 && (1.0..=64.0).contains(t));
        if !good || !nearest || !whole {
            return Err(fail("unknown way"));
        }
        self.flush(first)?;
        let out = [c, h * times[0] as usize, w * times[1] as usize];
        Ok(Kernel::new(Start::Enlarge, first, [c, h, w], out))
    }
}

/// Where a window begins, and how many pixels the result has.
fn window(node: &Node, size: [usize; 2], from: Shape) -> Result<(Window, [usize; 2]), Error> {
    let fail = || {
        error(format!(
            "a step cannot be done: {}, unknown window",
            node.op
        ))
    };
    let numbers = |name, usual: i64, count: usize| -> Option<Vec<usize>> {
        let usual = vec![usual; count];
        let own = node.wholes(name).unwrap_or(&usual);
        let own = own.iter().map(|n| usize::try_from(*n).ok());
        let own: Vec<usize> = own.collect::<Option<_>>()?;
        (own.len() == count && own.iter().all(|n| *n <= 64)).then_some(own)
    };
    let step = numbers("strides", 1, 2).ok_or_else(fail)?;
    let pads = numbers("pads", 0, 4).ok_or_else(fail)?;
    if step.contains(&0) || size.iter().any(|side| !(1..=64).contains(side)) {
        return Err(fail());
    }
    let (mut before, mut out) = ([0; 2], [0; 2]);
    for axis in 0..2 {
        let (own, step, side) = (from[axis + 1], step[axis], size[axis]);
        let all = match node.text("auto_pad") {
            "SAME_UPPER" => {
                let all = ((own.div_ceil(step) - 1) * step + side).saturating_sub(own);
                before[axis] = all / 2;
                all
            }
            "" | "NOTSET" | "VALID" => {
                before[axis] = pads[axis];
                pads[axis] + pads[axis + 2]
            }
            _ => return Err(fail()),
        };
        out[axis] = (own + all).checked_sub(side).ok_or_else(fail)? / step + 1;
    }
    let window = Window {
        size,
        step: [step[0], step[1]],
        before,
    };
    Ok((window, out))
}
