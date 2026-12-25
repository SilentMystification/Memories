// From coefficients to compressed thumbnails. Each entry point works on one
// photo, or one component or size of it, described by `job`.

struct Job {
    // Where to read and write, in words.
    source: u32,
    output: u32,
    // `planes`: size in MCUs. Others: size of the source in pixels.
    source_size: vec2u,
    target_size: vec2u,
    // `planes`: words per block, blocks per MCU, first block of the component
    // in an MCU, quantization table.
    block_words: u32,
    blocks_per_mcu: u32,
    first_block: u32,
    quantization: u32,
    // `planes`: blocks of the component per MCU.
    sampling: vec2u,
    // `planes`: pixels per block, 1, 2, 4 or 8 in each direction.
    block_size: vec2u,
    // `convert`: planes of chroma, with their size relative to brightness.
    chroma: vec2u,
    chroma_scale: vec2f,
    chroma_size: vec2u,
    components: u32,
    orientation: u32,
    // `shrink`: exact size of the picture within the source.
    extent: vec2f,
    // `convert`: a color profile, or NO_PROFILE. Three curves of 256 values,
    // then a matrix by rows.
    profile: u32,
    padding_a: u32,
    padding_b: u32,
    padding_c: u32,
}

const NO_PROFILE = 0xFFFFFFFFu;

@group(0) @binding(0) var<uniform> job: Job;
@group(0) @binding(1) var<storage, read> coefficients: array<u32>;
// Quantization tables and color profiles.
@group(0) @binding(2) var<storage, read> quantization: array<f32>;
// Samples of one component, 0 to 255.
@group(0) @binding(3) var<storage, read_write> planes: array<f32>;
// Three numbers per pixel, in linear light.
@group(0) @binding(4) var<storage, read_write> pixels: array<f32>;
@group(0) @binding(5) var<storage, read_write> blocks: array<u32>;

const PI = 3.14159265358979;

// Zigzag index of the coefficient for column u, row v.
fn zigzag(u: u32, v: u32) -> u32 {
    let d = u + v;
    let along = select(v, u, (d & 1u) == 0u);
    if d < 8u { return d * (d + 1u) / 2u + along; }
    let left = 14u - d;
    return 63u - (left * (left + 1u) / 2u) - (left - (along - (d - 7u)));
}

fn basis(position: u32, frequency: u32, size: u32) -> f32 {
    if frequency == 0u { return 0.35355339; }
    let angle = f32((2u * position + 1u) * frequency) * PI / f32(2u * size);
    return 0.5 * cos(angle);
}

fn coefficient(block: u32, u: u32, v: u32) -> f32 {
    let i = zigzag(u, v);
    let word = coefficients[block + i / 2u];
    let value = bitcast<i32>(word << (16u - (i & 1u) * 16u)) >> 16u;
    return f32(value) * quantization[job.quantization + i];
}

// Inverse DCT of one block at a reduced size: the lowest frequencies of a block
// are the DCT of the smaller block.
@compute @workgroup_size(64)
fn planes_from_blocks(@builtin(global_invocation_id) id: vec3u) {
    let per_mcu = job.sampling.x * job.sampling.y;
    let mcus = job.source_size.x * job.source_size.y;
    if id.x >= mcus * per_mcu { return; }
    let mcu = id.x / per_mcu;
    let in_mcu = id.x % per_mcu;
    let block = job.source + (mcu * job.blocks_per_mcu + job.first_block + in_mcu) * job.block_words;
    let size = job.block_size;

    var rows: array<f32, 64>;
    for (var v = 0u; v < size.y; v++) {
        for (var x = 0u; x < size.x; x++) {
            var sum = 0.0;
            for (var u = 0u; u < size.x; u++) {
                sum += coefficient(block, u, v) * basis(x, u, size.x);
            }
            rows[v * 8u + x] = sum;
        }
    }
    let column = (mcu % job.source_size.x) * job.sampling.x + in_mcu % job.sampling.x;
    let row = (mcu / job.source_size.x) * job.sampling.y + in_mcu / job.sampling.x;
    let stride = job.source_size.x * job.sampling.x * size.x;
    for (var y = 0u; y < size.y; y++) {
        for (var x = 0u; x < size.x; x++) {
            var sum = 128.0;
            for (var v = 0u; v < size.y; v++) {
                sum += rows[v * 8u + x] * basis(y, v, size.y);
            }
            let at = job.output + (row * size.y + y) * stride + column * size.x + x;
            planes[at] = clamp(sum, 0.0, 255.0);
        }
    }
}

fn to_linear(c: vec3f) -> vec3f {
    let high = pow((c + 0.055) / 1.055, vec3f(2.4));
    return select(high, c / 12.92, c <= vec3f(0.04045));
}

fn to_srgb(c: vec3f) -> vec3f {
    let high = 1.055 * pow(max(c, vec3f(1e-9)), vec3f(1.0 / 2.4)) - 0.055;
    return select(high, c * 12.92, c <= vec3f(0.0031308));
}

// A curve of the profile, between its 256 values.
fn curve(channel: u32, value: f32) -> f32 {
    let place = value * 255.0;
    let low = min(u32(place), 254u);
    let at = job.profile + channel * 256u + low;
    return mix(quantization[at], quantization[at + 1u], place - f32(low));
}

fn from_profile(c: vec3f) -> vec3f {
    let light = vec3f(curve(0u, c.r), curve(1u, c.g), curve(2u, c.b));
    let m = job.profile + 768u;
    return vec3f(
        dot(light, vec3f(quantization[m], quantization[m + 1u], quantization[m + 2u])),
        dot(light, vec3f(quantization[m + 3u], quantization[m + 4u], quantization[m + 5u])),
        dot(light, vec3f(quantization[m + 6u], quantization[m + 7u], quantization[m + 8u])),
    );
}

// Chroma at a position in its plane, interpolated.
fn chroma_at(plane: u32, at: vec2f) -> f32 {
    let last = vec2f(job.chroma_size - 1u);
    let p = clamp(at, vec2f(), last);
    let low = vec2u(floor(p));
    let high = min(low + 1u, job.chroma_size - 1u);
    let t = p - floor(p);
    let stride = job.chroma_size.x;
    let top = mix(planes[plane + low.y * stride + low.x], planes[plane + low.y * stride + high.x], t.x);
    let bottom = mix(planes[plane + high.y * stride + low.x], planes[plane + high.y * stride + high.x], t.x);
    return mix(top, bottom, t.y);
}

// Color conversion, turning the picture upright on the way. `source_size.x` is
// the stride of the brightness plane; `target_size` is the upright size.
@compute @workgroup_size(8, 8)
fn convert(@builtin(global_invocation_id) id: vec3u) {
    let size = job.target_size;
    if id.x >= size.x || id.y >= size.y { return; }
    let last = size - 1u;
    var at = id.xy;
    switch job.orientation {
        case 2u: { at = vec2u(last.x - id.x, id.y); }
        case 3u: { at = vec2u(last.x - id.x, last.y - id.y); }
        case 4u: { at = vec2u(id.x, last.y - id.y); }
        case 5u: { at = id.yx; }
        case 6u: { at = vec2u(id.y, last.x - id.x); }
        case 7u: { at = vec2u(last.y - id.y, last.x - id.x); }
        case 8u: { at = vec2u(last.y - id.y, id.x); }
        default: {}
    }
    let y = planes[job.source + at.y * job.source_size.x + at.x];
    var color = vec3f(y);
    if job.components == 3u {
        let place = (vec2f(at) + 0.5) * job.chroma_scale - 0.5;
        let cb = chroma_at(job.chroma.x, place) - 128.0;
        let cr = chroma_at(job.chroma.y, place) - 128.0;
        color += vec3f(1.402 * cr, -0.344136 * cb - 0.714136 * cr, 1.772 * cb);
    }
    color = clamp(color / 255.0, vec3f(), vec3f(1.0));
    var linear = vec3f();
    if job.profile == NO_PROFILE {
        linear = to_linear(color);
    } else {
        linear = clamp(from_profile(color), vec3f(), vec3f(1.0));
    }
    let out = job.output + (id.y * size.x + id.x) * 3u;
    pixels[out] = linear.r;
    pixels[out + 1u] = linear.g;
    pixels[out + 2u] = linear.b;
}

fn pixel(offset: u32, stride: u32, at: vec2u) -> vec3f {
    let i = offset + (at.y * stride + at.x) * 3u;
    return vec3f(pixels[i], pixels[i + 1u], pixels[i + 2u]);
}

// Averages the source over the area of each target pixel.
@compute @workgroup_size(8, 8)
fn shrink(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= job.target_size.x || id.y >= job.target_size.y { return; }
    let ratio = job.extent / vec2f(job.target_size);
    let low = vec2f(id.xy) * ratio;
    let high = min(low + ratio, vec2f(job.source_size));
    let first = vec2u(floor(low));
    let end = min(vec2u(ceil(high)), job.source_size);
    var sum = vec3f();
    var total = 0.0;
    for (var y = first.y; y < end.y; y++) {
        let height = min(high.y, f32(y + 1u)) - max(low.y, f32(y));
        for (var x = first.x; x < end.x; x++) {
            let width = min(high.x, f32(x + 1u)) - max(low.x, f32(x));
            let weight = max(width * height, 0.0);
            sum += pixel(job.source, job.source_size.x, vec2u(x, y)) * weight;
            total += weight;
        }
    }
    let color = sum / max(total, 1e-9);
    let out = job.output + (id.y * job.target_size.x + id.x) * 3u;
    pixels[out] = color.r;
    pixels[out + 1u] = color.g;
    pixels[out + 2u] = color.b;
}

struct Fit {
    error: f32,
    high: u32,
    low: u32,
    indices: u32,
}

fn to_565(color: vec3f) -> u32 {
    let c = vec3u(clamp(color / 255.0, vec3f(), vec3f(1.0)) * vec3f(31.0, 63.0, 31.0) + 0.5);
    return (c.r << 11u) | (c.g << 5u) | c.b;
}

fn from_565(color: u32) -> vec3f {
    let r = color >> 11u;
    let g = (color >> 5u) & 63u;
    let b = color & 31u;
    return vec3f(vec3u((r << 3u) | (r >> 2u), (g << 2u) | (g >> 4u), (b << 3u) | (b >> 2u)));
}

var<private> block: array<vec3f, 16>;

// As in bc1.rs. Keep them in step.
fn fit(a: vec3f, b: vec3f) -> Fit {
    let x = to_565(a);
    let y = to_565(b);
    var out = Fit(0.0, max(x, y), min(x, y), 0u);
    let high = from_565(out.high);
    let low = from_565(out.low);
    for (var i = 0u; i < 16u; i++) {
        let p = block[i];
        let d0 = p - high;
        let d1 = p - low;
        let d2 = p - mix(high, low, 1.0 / 3.0);
        let d3 = p - mix(high, low, 2.0 / 3.0);
        var best = dot(d0, d0);
        var index = 0u;
        if out.high > out.low {
            if dot(d1, d1) < best { best = dot(d1, d1); index = 1u; }
            if dot(d2, d2) < best { best = dot(d2, d2); index = 2u; }
            if dot(d3, d3) < best { best = dot(d3, d3); index = 3u; }
        }
        out.error += best;
        out.indices |= index << (2u * i);
    }
    return out;
}

@compute @workgroup_size(8, 8)
fn compress(@builtin(global_invocation_id) id: vec3u) {
    let size = job.source_size;
    let count = (size + 3u) / 4u;
    if id.x >= count.x || id.y >= count.y { return; }
    var mean = vec3f();
    for (var i = 0u; i < 16u; i++) {
        let at = min(id.xy * 4u + vec2u(i % 4u, i / 4u), size - 1u);
        // Whole numbers, because that is what a GPU would show without BC1.
        let color = floor(to_srgb(pixel(job.source, size.x, at)) * 255.0 + 0.5);
        block[i] = color;
        mean += color / 16.0;
    }
    var axis = vec3f(0.9, 1.0, 0.7);
    for (var step = 0u; step < 4u; step++) {
        var next = vec3f();
        for (var i = 0u; i < 16u; i++) {
            let d = block[i] - mean;
            next += d * dot(d, axis);
        }
        let length = sqrt(dot(next, next));
        if length < 1e-6 { break; }
        axis = next / length;
    }
    let along = max(dot(axis, axis), 1e-6);
    var low = 1e9;
    var high = -1e9;
    for (var i = 0u; i < 16u; i++) {
        let t = dot(block[i] - mean, axis) / along;
        low = min(low, t);
        high = max(high, t);
    }
    var best = fit(mean + axis * high, mean + axis * low);
    if best.high > best.low {
        var aa = 0.0;
        var ab = 0.0;
        var bb = 0.0;
        var ax = vec3f();
        var bx = vec3f();
        for (var i = 0u; i < 16u; i++) {
            let index = (best.indices >> (2u * i)) & 3u;
            // Share of the first end point: 1, 0, 2/3, 1/3.
            let a = select(select(1.0, 0.0, index == 1u), f32(4u - index) / 3.0, index > 1u);
            let b = 1.0 - a;
            aa += a * a;
            ab += a * b;
            bb += b * b;
            ax += a * block[i];
            bx += b * block[i];
        }
        let determinant = aa * bb - ab * ab;
        if determinant > 1e-3 {
            let a = (ax * bb - bx * ab) / determinant;
            let b = (bx * aa - ax * ab) / determinant;
            let refined = fit(a, b);
            if refined.error < best.error { best = refined; }
        }
    }
    let out = job.output + (id.y * count.x + id.x) * 2u;
    blocks[out] = best.high | (best.low << 16u);
    blocks[out + 1u] = best.indices;
}
