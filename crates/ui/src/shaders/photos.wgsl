// The whole library as 8 px images.
struct BasePhoto {
    position: vec2f,
    size: vec2f,
    slot: u32,
    tiny_size: u32,
    group: u32,
    seed: u32,
}

// One photo in the window, already in pixels.
struct Photo {
    center: vec2f,
    size: vec2f,
    uv: vec4f,
    layer: u32,
    alpha: f32,
    turn: u32,
    angle: f32,
    bounds: vec4f,
}

@group(1) @binding(0) var<storage, read> base: array<BasePhoto>;
@group(1) @binding(0) var<storage, read> photos: array<Photo>;
@group(1) @binding(1) var images: texture_2d_array<f32>;
@group(1) @binding(2) var smooth_sampler: sampler;
// Of the groups, relative to that of the view, which keeps them precise.
@group(2) @binding(0) var<storage, read> centers: array<vec2f>;

struct Varying {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    @location(1) from_center: vec2f,
    @location(2) @interpolate(flat) half_size: vec2f,
    @location(3) @interpolate(flat) layer: u32,
    @location(4) @interpolate(flat) alpha: f32,
    @location(5) @interpolate(flat) bounds: vec4f,
    @location(6) @interpolate(flat) label: u32,
}

const SLOTS_PER_LINE = 512u;
const TAU = 6.283185307;
// `DRIFT` in pattern.rs, `ALONG` and `ACROSS` in motion.rs.
const REACH = 0.1 * vec2f(0.94, 0.34);

fn bits(seed: u32, first: u32, count: u32) -> f32 {
    return f32(extractBits(seed, first, count));
}

fn turned(p: vec2f, angle: f32) -> vec2f {
    let c = cos(angle);
    let s = sin(angle);
    return vec2f(p.x * c - p.y * s, p.x * s + p.y * c);
}

// How far a photo is from its anchor. The same as `drift` in motion.rs, which the
// processor uses for photos that are drawn one by one.
fn drift(seed: u32) -> vec2f {
    let cycles = vec2f(17.0, 13.0) + 2.0 * vec2f(bits(seed, 21u, 3u), bits(seed, 24u, 3u));
    let start = vec2f(bits(seed, 7u, 7u), bits(seed, 14u, 7u)) / 128.0;
    let away = REACH * sin(fract(cycles * globals.time + start) * TAU);
    return turned(away, bits(seed, 0u, 7u) / 128.0 * TAU);
}

// The same as `tilt` in motion.rs, in radians.
fn tilt(seed: u32) -> f32 {
    return globals.lean * (bits(seed, 27u, 5u) / 31.0 * 2.0 - 1.0);
}

// A thin line just inside the edge of a photo sets it apart from the background
// and from its neighbors. It fades out where photos are only a few pixels large,
// and costs no more than a few instructions.
//
// `label` is the color that the user gave the photo, counted from 1. Its line is
// wider, and can be seen from further away.
fn outlined(color: vec3f, from_edge: f32, half_size: vec2f, label: u32) -> vec3f {
    let shortest = 2.0 * min(half_size.x, half_size.y) / globals.scale;
    let width = clamp(shortest * 0.02, 1.0, 2.0) * globals.scale;
    let visible = smoothstep(7.0, 24.0, shortest) * globals.outline.a;
    let plain = mix(color, globals.outline.rgb, visible * clamp(width + 0.5 - from_edge, 0.0, 1.0));
    if label == 0u || label > 5u {
        return plain;
    }
    let wide = clamp(shortest * 0.06, 1.5, 6.0) * globals.scale;
    let strong = smoothstep(2.0, 6.0, shortest) * globals.marks;
    let own = to_linear(globals.labels[label - 1u].rgb);
    return mix(plain, own, strong * clamp(wide + 0.5 - from_edge, 0.0, 1.0));
}

fn window_center(photo: BasePhoto) -> vec2f {
    let place = centers[photo.group] + photo.position + drift(photo.seed);
    return place * globals.zoom + globals.size * 0.5;
}

@vertex
fn base_vertex(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> Varying {
    let photo = base[i * globals.stride];
    let at = corner(v);
    let size = photo.size * globals.zoom * globals.enlarge;
    let center = window_center(photo);
    // Tilted photos need a pixel more on each side for a smooth edge.
    let edge = select(0.0, 2.0, globals.lean > 0.0);
    let offset = (at - 0.5) * (size + edge);
    let line = photo.slot / SLOTS_PER_LINE;
    let texels = vec2f(textureDimensions(images));
    let lines = u32(texels.y) / 8u;
    let corner_texel = vec2f(vec2u(photo.slot % SLOTS_PER_LINE, line % lines) * 8u);
    let tiny = vec2f(f32(photo.tiny_size & 255u), f32((photo.tiny_size >> 8u) & 255u));
    var out: Varying;
    out.position = to_clip(center + turned(offset, tilt(photo.seed)));
    // Half a texel inside, so that neighbors in the atlas do not show.
    out.uv = (corner_texel + mix(vec2f(0.5), tiny - 0.5, offset / size + 0.5)) / texels;
    out.from_center = offset;
    out.half_size = size * 0.5;
    out.layer = line / lines;
    out.label = extractBits(photo.tiny_size, 16u, 3u);
    out.alpha = 1.0;
    out.bounds = vec4f(0.0, 0.0, 1.0, 1.0);
    return out;
}

@fragment
fn base_fragment(in: Varying) -> @location(0) vec4f {
    let color = textureSample(images, smooth_sampler, in.uv, in.layer).rgb;
    let inside = in.half_size - abs(in.from_center);
    let from_edge = min(inside.x, inside.y);
    let coverage = select(1.0, clamp(from_edge + 0.5, 0.0, 1.0), globals.lean > 0.0);
    return vec4f(outlined(color, from_edge, in.half_size, in.label), coverage);
}

// Light behind photos with stars. How far it reaches grows with their number.
struct Glow {
    @builtin(position) position: vec4f,
    @location(0) from_center: vec2f,
    @location(1) @interpolate(flat) half_size: vec2f,
    @location(2) @interpolate(flat) reach: f32,
}

// Of a photo with five stars, whose diagonal is 1.
const GLOW_REACH = 0.3;

@vertex
fn glow_vertex(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> Glow {
    let photo = base[i];
    let size = photo.size * globals.zoom;
    let stars = f32(extractBits(photo.tiny_size, 19u, 3u));
    let reach = stars / 5.0 * GLOW_REACH * globals.zoom;
    let offset = (corner(v) - 0.5) * (size + 2.0 * reach);
    var out: Glow;
    out.position = to_clip(window_center(photo) + turned(offset, tilt(photo.seed)));
    out.from_center = offset;
    out.half_size = size * 0.5;
    out.reach = reach;
    return out;
}

@fragment
fn glow_fragment(in: Glow) -> @location(0) vec4f {
    let edge = max(rounded_box(in.from_center, in.half_size, 0.0), 0.0);
    let near = clamp(1.0 - edge / in.reach, 0.0, 1.0);
    return vec4f(to_linear(globals.glow.rgb), 0.75 * globals.marks * near * near);
}

// Where a place of the upright picture is in the stored one, by the EXIF
// orientation. Both run from 0 to 1.
fn stored(at: vec2f, turn: u32) -> vec2f {
    switch turn {
        case 2u: { return vec2f(1.0 - at.x, at.y); }
        case 3u: { return 1.0 - at; }
        case 4u: { return vec2f(at.x, 1.0 - at.y); }
        case 5u: { return at.yx; }
        case 6u: { return vec2f(at.y, 1.0 - at.x); }
        case 7u: { return 1.0 - at.yx; }
        case 8u: { return vec2f(1.0 - at.y, at.x); }
        default: { return at; }
    }
}

@vertex
fn photo_vertex(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> Varying {
    let photo = photos[i];
    let at = corner(v);
    // A pixel more on each side for the smooth edge.
    let offset = (at - 0.5) * (photo.size + 2.0);
    var out: Varying;
    out.position = to_clip(photo.center + turned(offset, photo.angle));
    out.uv = mix(photo.uv.xy, photo.uv.zw, stored(offset / photo.size + 0.5, photo.turn & 255u));
    out.bounds = photo.bounds;
    out.from_center = offset;
    out.half_size = photo.size * 0.5;
    out.layer = photo.layer;
    out.label = photo.turn >> 8u;
    out.alpha = photo.alpha;
    return out;
}

@fragment
fn photo_fragment(in: Varying) -> @location(0) vec4f {
    let radius = min(min(in.half_size.x, in.half_size.y) * 0.04, 6.0);
    let edge = rounded_box(in.from_center, in.half_size, radius);
    let uv = clamp(in.uv, in.bounds.xy, in.bounds.zw);
    let across = dpdx(in.uv);
    let down = dpdy(in.uv);
    let color = textureSampleGrad(images, smooth_sampler, uv, in.layer, across, down).rgb;
    let shown = outlined(color, -edge, in.half_size, in.label);
    return vec4f(shown, in.alpha * clamp(0.5 - edge, 0.0, 1.0));
}
