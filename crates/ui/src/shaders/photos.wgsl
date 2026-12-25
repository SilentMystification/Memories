// The whole library as 8 px images.
struct BasePhoto {
    position: vec2f,
    size: vec2f,
    slot: u32,
    tiny_size: u32,
    group: u32,
    padding: u32,
}

// Where a group is now, and the cosine and sine of its angle.
struct Turn {
    center: vec2f,
    direction: vec2f,
}

// One photo in the window, already in pixels.
struct Photo {
    center: vec2f,
    size: vec2f,
    uv: vec4f,
    layer: u32,
    alpha: f32,
    turn: u32,
    padding: u32,
    bounds: vec4f,
}

@group(1) @binding(0) var<storage, read> base: array<BasePhoto>;
@group(1) @binding(0) var<storage, read> photos: array<Photo>;
@group(1) @binding(1) var images: texture_2d_array<f32>;
@group(1) @binding(2) var smooth_sampler: sampler;
@group(2) @binding(0) var<storage, read> turns: array<Turn>;

struct Varying {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    @location(1) from_center: vec2f,
    @location(2) @interpolate(flat) half_size: vec2f,
    @location(3) @interpolate(flat) layer: u32,
    @location(4) @interpolate(flat) alpha: f32,
    @location(5) @interpolate(flat) bounds: vec4f,
}

const SLOTS_PER_LINE = 512u;

// A thin line just inside the edge of a photo sets it apart from the background
// and from its neighbors. It fades out where photos are only a few pixels large,
// and costs no more than a few instructions.
fn outlined(color: vec3f, from_edge: f32, half_size: vec2f) -> vec3f {
    let shortest = 2.0 * min(half_size.x, half_size.y) / globals.scale;
    let width = clamp(shortest * 0.02, 1.0, 2.0) * globals.scale;
    let visible = smoothstep(7.0, 24.0, shortest) * globals.outline.a;
    return mix(color, globals.outline.rgb, visible * clamp(width + 0.5 - from_edge, 0.0, 1.0));
}

@vertex
fn base_vertex(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> Varying {
    let photo = base[i * globals.stride];
    let at = corner(v);
    let size = photo.size * globals.zoom * globals.enlarge;
    let turn = turns[photo.group];
    let d = turn.direction;
    let p = photo.position;
    let turned = vec2f(p.x * d.x - p.y * d.y, p.x * d.y + p.y * d.x);
    // Centers are relative to the view already, which keeps them precise.
    let center = (turn.center + turned) * globals.zoom + globals.size * 0.5;
    let line = photo.slot / SLOTS_PER_LINE;
    let texels = vec2f(textureDimensions(images));
    let lines = u32(texels.y) / 8u;
    let corner_texel = vec2f(vec2u(photo.slot % SLOTS_PER_LINE, line % lines) * 8u);
    let tiny = vec2f(f32(photo.tiny_size & 255u), f32((photo.tiny_size >> 8u) & 255u));
    var out: Varying;
    out.position = to_clip(center + (at - 0.5) * size);
    // Half a texel inside, so that neighbors in the atlas do not show.
    out.uv = (corner_texel + mix(vec2f(0.5), tiny - 0.5, at)) / texels;
    out.from_center = (at - 0.5) * size;
    out.half_size = size * 0.5;
    out.layer = line / lines;
    out.alpha = 1.0;
    out.bounds = vec4f(0.0, 0.0, 1.0, 1.0);
    return out;
}

@fragment
fn base_fragment(in: Varying) -> @location(0) vec4f {
    let color = textureSample(images, smooth_sampler, in.uv, in.layer).rgb;
    let inside = in.half_size - abs(in.from_center);
    return vec4f(outlined(color, min(inside.x, inside.y), in.half_size), 1.0);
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
    out.position = to_clip(photo.center + offset);
    out.uv = mix(photo.uv.xy, photo.uv.zw, stored(offset / photo.size + 0.5, photo.turn));
    out.bounds = photo.bounds;
    out.from_center = offset;
    out.half_size = photo.size * 0.5;
    out.layer = photo.layer;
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
    let shown = outlined(color, -edge, in.half_size);
    return vec4f(shown, in.alpha * clamp(0.5 - edge, 0.0, 1.0));
}
