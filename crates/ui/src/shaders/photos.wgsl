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
// Of the groups, relative to that of the view, which keeps them precise. Then the
// size of the group as a share of the usual one.
@group(2) @binding(0) var<storage, read> centers: array<vec4f>;

struct Varying {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    @location(1) from_center: vec2f,
    @location(2) @interpolate(flat) half_size: vec2f,
    @location(3) @interpolate(flat) layer: u32,
    @location(4) @interpolate(flat) alpha: f32,
    @location(5) @interpolate(flat) bounds: vec4f,
    @location(6) @interpolate(flat) label: u32,
    // Color of a photo that is too small for a picture, and how much of it to use.
    @location(7) @interpolate(flat) overall: vec4f,
}

const SLOTS_PER_LINE = 512u;
const TAU = 6.283185307;
// `DRIFT` in cluster/src/motion.rs, `ALONG` and `ACROSS` in motion.rs.
// The same as in cluster/src/motion.rs.
const ROCKING = 0.45;
const REACH = 0.15 * vec2f(0.94, 0.34);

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
    let away = REACH * globals.reach * sin(fract(cycles * globals.time + start) * TAU);
    return turned(away, bits(seed, 0u, 7u) / 128.0 * TAU);
}

// How a photo bobs up close: sideways, up and down, and its angle. The same as `bob` and
// `bobbed` in motion.rs.
fn bob(seed: u32) -> vec3f {
    if globals.still.y == 1u && globals.still.x == seed {
        return vec3f();
    }
    let cycles = vec3f(17.0, 21.0, 15.0)
        + 2.0 * vec3f(bits(seed, 21u, 3u), bits(seed, 24u, 3u), bits(seed, 3u, 3u));
    let start = vec3f(bits(seed, 7u, 7u), bits(seed, 14u, 7u), bits(seed, 10u, 7u)) / 128.0;
    let most = vec3f(0.5 * globals.bob.y, 0.8 * globals.bob.y, globals.bob.z);
    return most * sin(fract(cycles * globals.bob.x + start) * TAU);
}

// Size of a photo now. The same as in `swell` in motion.rs.
fn breath(photo: BasePhoto) -> f32 {
    let cycles = 25.0 + bits(photo.seed, 18u, 3u);
    let turn = fract(cycles * globals.breath.x + bits(photo.seed, 5u, 7u) / 128.0);
    let own = 1.0 - globals.breath.y * (0.5 - 0.5 * cos(turn * TAU));
    return own * centers[photo.group].z;
}

// A picture shown smaller than it is stored: several samples per pixel, or fine
// parts would flicker while it moves.
fn sampled(uv: vec2f, layer: u32, across: vec2f, down: vec2f, bounds: vec4f) -> vec3f {
    let texels = vec2f(textureDimensions(images));
    let least = max(length(across * texels), length(down * texels));
    let spread = clamp(least - 1.0, 0.0, 1.0) * globals.breath.z;
    if spread == 0.0 {
        let at = clamp(uv, bounds.xy, bounds.zw);
        return textureSampleGrad(images, smooth_sampler, at, layer, across, down).rgb;
    }
    var offsets = array(
        vec2f(0.125, 0.375),
        vec2f(-0.375, 0.125),
        vec2f(0.375, -0.125),
        vec2f(-0.125, -0.375),
    );
    let finer = 1.0 - 0.5 * spread;
    var sum = vec3f();
    for (var i = 0u; i < 4u; i++) {
        let away = offsets[i] * spread;
        let at = clamp(uv + across * away.x + down * away.y, bounds.xy, bounds.zw);
        sum += textureSampleGrad(images, smooth_sampler, at, layer, across * finer, down * finer).rgb;
    }
    return sum / 4.0;
}

// The same as `angle` in motion.rs, in radians.
fn tilt(seed: u32) -> f32 {
    let cycles = 11.0 + 2.0 * bits(seed, 3u, 3u);
    let rocking = sin(fract(cycles * globals.time + bits(seed, 10u, 7u) / 128.0) * TAU);
    let tilted = globals.lean * mix(bits(seed, 27u, 5u) / 31.0 * 2.0 - 1.0, rocking, ROCKING);
    return tilted + bob(seed).z;
}

// Added to the color of a group. The same as in renderer.rs.
const GROUPS = 8u;

// The color label of a photo, or the color of its group. The same as `mark_of` in renderer.rs.
fn mark(tiny_size: u32) -> u32 {
    if globals.far.y == 0.0 {
        return extractBits(tiny_size, 16u, 3u);
    }
    let slot = extractBits(tiny_size, 4u, 4u) | extractBits(tiny_size, 12u, 4u) << 4u;
    return select(GROUPS + slot, 0u, slot == 0u);
}

fn own_color(label: u32) -> vec3f {
    if label < GROUPS {
        return to_linear(globals.labels[min(label - 1u, 4u)].rgb);
    }
    let slot = min(label - GROUPS, 255u);
    return to_linear(unpack4x8unorm(globals.groups[slot / 4u][slot % 4u]).rgb);
}

// A thin line just inside the edge of a photo sets it apart from the background
// and from its neighbors. It fades out where photos are only a few pixels large,
// and costs no more than a few instructions.
//
// `label` is the color that the user gave the photo, counted from 1, or `GROUPS` and that of
// its group. Its line is wider, and can be seen from further away. With the colors of groups, a
// photo that is only a few pixels large has that color as a whole, and all others step back.
fn outlined(picture: vec3f, from_edge: f32, half_size: vec2f, label: u32) -> vec3f {
    let shortest = 2.0 * min(half_size.x, half_size.y) / globals.scale;
    let width = clamp(shortest * 0.02, 1.0, 2.0) * globals.scale;
    let visible = smoothstep(7.0, 24.0, shortest) * globals.outline.a;
    var color = picture;
    if globals.far.y > 0.0 {
        let small = 1.0 - smoothstep(10.0, 44.0, shortest);
        let grey = dot(picture, vec3f(0.2126, 0.7152, 0.0722));
        if label > GROUPS {
            let own = own_color(label) * mix(0.6, 1.3, sqrt(clamp(grey, 0.0, 1.0)));
            color = mix(picture, own, 0.82 * small);
        } else {
            let behind = mix(vec3f(grey), to_linear(globals.outside.rgb), 0.55);
            color = mix(picture, behind, 0.85 * small);
        }
    }
    let plain = mix(color, globals.outline.rgb, visible * clamp(width + 0.5 - from_edge, 0.0, 1.0));
    if label == 0u {
        return plain;
    }
    let wide = clamp(shortest * 0.06, 1.5, 6.0) * globals.scale;
    let strong = smoothstep(2.0, 6.0, shortest) * globals.marks;
    return mix(plain, own_color(label), strong * clamp(wide + 0.5 - from_edge, 0.0, 1.0));
}

// From the middle of the window, as the view is turned.
fn in_view(p: vec2f) -> vec2f {
    let turn = globals.turn.yz;
    return vec2f(p.x * turn.x - p.y * turn.y, p.x * turn.y + p.y * turn.x);
}

// Photos that are not upright need smooth edges.
fn is_tilted() -> bool {
    return globals.lean + globals.bob.z + abs(globals.turn.x) > 0.0;
}

fn window_center(photo: BasePhoto) -> vec2f {
    let group = centers[photo.group];
    let place = group.xy + (photo.position + drift(photo.seed) + bob(photo.seed).xy) * group.z;
    return in_view(place * globals.zoom) + globals.size * 0.5;
}

// A buffer cannot hold all photos of a very large library, so there are several. The
// vertices tell which one is bound: 0 to 3 for the first, 4 to 7 for the second.
fn in_buffer(photo: u32, v: u32) -> u32 {
    return photo - (v >> 2u) * u32(globals.breath.w);
}

// Rough color of a photo.
fn glance(photo: BasePhoto) -> vec3f {
    let line = photo.slot / SLOTS_PER_LINE;
    let texels = vec2f(textureDimensions(images));
    let lines = u32(texels.y) / 8u;
    let corner_texel = vec2f(vec2u(photo.slot % SLOTS_PER_LINE, line % lines) * 8u);
    let tiny = vec2f(f32(photo.tiny_size & 15u), f32((photo.tiny_size >> 8u) & 15u));
    let near = (corner_texel + 0.3 * tiny) / texels;
    let far = (corner_texel + 0.7 * tiny) / texels;
    let layer = line / lines;
    return 0.5 * (textureSampleLevel(images, smooth_sampler, near, layer, 0.0).rgb
        + textureSampleLevel(images, smooth_sampler, far, layer, 0.0).rgb);
}

// Mean color of so many photos from this one on, or of some of them, as far as they
// are in the same group.
fn mean_color(first: u32, count: u32, group: u32) -> vec3f {
    let some = min(count, 8u);
    var sum = vec4f();
    for (var n = 0u; n < some; n++) {
        let place = first + n * (count / some);
        if place < arrayLength(&base) {
            let photo = base[place];
            if photo.group == group {
                sum += vec4f(glance(photo), 1.0);
            }
        }
    }
    return sum.rgb / max(sum.a, 1.0);
}

// Far out, a photo stands for those after it that are not drawn, and has their mean
// color. Otherwise a cloud would look like noise that changes with every step of the
// zoom. Every other one fades while its neighbor takes over its color, and is gone when
// `stride` doubles.
//
// That takes dozens of looks at the small pictures for each photo, and stays the same until
// `stride` or a picture changes. So `average` does it once, and every frame only reads it.
struct Averages {
    stride: u32,
    // Photos in the buffers before this one.
    before: u32,
    // The first in this buffer that is drawn, and how many there are.
    first: u32,
    count: u32,
}

@group(0) @binding(0) var<uniform> averages: Averages;
// For each photo that is drawn, the color of its own, and the one that it fades into.
@group(0) @binding(1) var<storage, read_write> made_means: array<vec2u>;
@group(3) @binding(0) var<storage, read> means: array<vec2u>;

// Roots keep what is dark exact.
fn packed(color: vec3f) -> u32 {
    let c = vec3u(round(sqrt(clamp(color, vec3f(), vec3f(1.0))) * 1023.0));
    return c.x | c.y << 10u | c.z << 20u;
}

fn unpacked(color: u32) -> vec3f {
    let c = vec3f(vec3u(color, color >> 10u, color >> 20u) & vec3u(1023u)) / 1023.0;
    return c * c;
}

@compute @workgroup_size(128)
fn average(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= averages.count {
        return;
    }
    let stride = averages.stride;
    let place = averages.first + id.x * stride;
    let group = base[place].group;
    let back = (averages.before + place) % (2u * stride);
    let own = mean_color(place, stride, group);
    // The one before it may be in another buffer.
    var next = own;
    if back <= place {
        next = mean_color(place - back, 2u * stride, group);
    }
    made_means[id.x] = vec2u(packed(own), packed(next));
}

fn overall(place: u32) -> vec4f {
    let stride = globals.stride;
    let fading = globals.far.x;
    if stride == 1u && fading == 0.0 {
        return vec4f();
    }
    let both = means[place / stride];
    let next = unpacked(both.y);
    if stride == 1u {
        // The picture itself fades into it.
        return vec4f(next, fading);
    }
    return vec4f(mix(unpacked(both.x), next, fading), 1.0);
}

// How visible a photo is while some months are marked: all others step back. The same as
// `prominence` in photos.rs.
fn prominence(tiny_size: u32) -> f32 {
    let month = f32(extractBits(tiny_size, 22u, 10u));
    let marked = month >= globals.months.x && month <= globals.months.y;
    return select(1.0 - globals.months.z, 1.0, marked);
}

// Whether a photo is outside of the window for sure, however it drifts, leans and shakes. Of a
// large group most can be, and all that follows takes much longer than this.
fn out_of_sight(photo: BasePhoto) -> bool {
    let group = centers[photo.group];
    let from_middle = in_view((group.xy + photo.position * group.z) * globals.zoom);
    let reach = globals.zoom * (0.6 + length(photo.size) * globals.enlarge) + 4.0;
    return any(abs(from_middle) > globals.size * 0.5 + reach);
}

@vertex
fn base_vertex(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> Varying {
    let place = in_buffer(i * globals.stride, v);
    let photo = base[place];
    if out_of_sight(photo) {
        // All corners at one place, so nothing is drawn.
        var none: Varying;
        none.position = vec4f(2.0, 2.0, 0.0, 1.0);
        return none;
    }
    let at = corner(v & 3u);
    var angle = tilt(photo.seed) + globals.turn.x;
    var size = photo.size * globals.zoom * globals.enlarge * breath(photo);
    for (var n = 0u; n < globals.shaking; n++) {
        if u32(globals.shakes[n].x) == i * globals.stride + 1u {
            angle += globals.shakes[n].y;
            size *= globals.shakes[n].z;
        }
    }
    let center = window_center(photo);
    // Room for a smooth edge.
    let edge = select(0.0, 2.0, is_tilted() || globals.breath.z > 0.0);
    let offset = (at - 0.5) * (size + edge);
    let line = photo.slot / SLOTS_PER_LINE;
    let texels = vec2f(textureDimensions(images));
    let lines = u32(texels.y) / 8u;
    let corner_texel = vec2f(vec2u(photo.slot % SLOTS_PER_LINE, line % lines) * 8u);
    let tiny = vec2f(f32(photo.tiny_size & 15u), f32((photo.tiny_size >> 8u) & 15u));
    var out: Varying;
    out.position = to_clip(center + turned(offset, angle));
    // Half a texel inside, so that neighbors in the atlas do not show.
    out.uv = (corner_texel + mix(vec2f(0.5), tiny - 0.5, offset / size + 0.5)) / texels;
    out.from_center = offset;
    out.half_size = size * 0.5;
    out.layer = line / lines;
    out.label = mark(photo.tiny_size);
    out.alpha = select(1.0, 1.0 - globals.far.x, (i & 1u) == 1u) * prominence(photo.tiny_size);
    out.overall = overall(place);
    out.bounds = vec4f(corner_texel + 0.5, corner_texel + max(tiny - 0.5, vec2f(0.5))) / texels.xyxy;
    return out;
}

@fragment
fn base_fragment(in: Varying) -> @location(0) vec4f {
    let across = dpdx(in.uv);
    let down = dpdy(in.uv);
    var color = in.overall.rgb;
    if in.overall.a < 1.0 {
        color = mix(sampled(in.uv, in.layer, across, down, in.bounds), color, in.overall.a);
    }
    let inside = in.half_size - abs(in.from_center);
    let from_edge = min(inside.x, inside.y);
    var coverage = select(1.0, clamp(from_edge + 0.5, 0.0, 1.0), is_tilted());
    if globals.breath.z > 0.0 {
        // The part of the pixel that is covered, also for photos smaller than one.
        let part = clamp(inside + 0.5, vec2f(), min(2.0 * in.half_size, vec2f(1.0)));
        coverage = part.x * part.y;
    }
    return vec4f(outlined(color, from_edge, in.half_size, in.label), in.alpha * coverage);
}

// Light behind photos with stars. How far it reaches grows with their number.
struct Glow {
    @builtin(position) position: vec4f,
    @location(0) from_center: vec2f,
    @location(1) @interpolate(flat) half_size: vec2f,
    @location(2) @interpolate(flat) reach: f32,
    @location(3) @interpolate(flat) strength: f32,
}

// Of a photo with five stars, whose diagonal is 1.
const GLOW_REACH = 0.3;

@vertex
fn glow_vertex(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> Glow {
    let photo = base[in_buffer(i, v)];
    if out_of_sight(photo) {
        // There is enough room in it for the light around a photo.
        var none: Glow;
        none.position = vec4f(2.0, 2.0, 0.0, 1.0);
        return none;
    }
    let size = photo.size * globals.zoom * breath(photo);
    let stars = f32(extractBits(photo.tiny_size, 19u, 3u));
    let reach = stars / 5.0 * GLOW_REACH * globals.zoom;
    let offset = (corner(v & 3u) - 0.5) * (size + 2.0 * reach);
    var out: Glow;
    out.position = to_clip(window_center(photo) + turned(offset, tilt(photo.seed) + globals.turn.x));
    out.from_center = offset;
    out.half_size = size * 0.5;
    out.reach = reach;
    out.strength = prominence(photo.tiny_size);
    return out;
}

@fragment
fn glow_fragment(in: Glow) -> @location(0) vec4f {
    let edge = max(rounded_box(in.from_center, in.half_size, 0.0), 0.0);
    let near = clamp(1.0 - edge / in.reach, 0.0, 1.0);
    return vec4f(to_linear(globals.glow.rgb), 0.75 * globals.marks * in.strength * near * near);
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

// Added to the label of a photo that has no frame and no round corners.
const BARE = 65536u;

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
    let color = sampled(in.uv, in.layer, dpdx(in.uv), dpdy(in.uv), in.bounds);
    if in.label >= BARE {
        let beyond = rounded_box(in.from_center, in.half_size, 0.0);
        return vec4f(color.rgb, in.alpha * clamp(0.5 - beyond, 0.0, 1.0));
    }
    let radius = min(min(in.half_size.x, in.half_size.y) * 0.04, 6.0);
    let edge = rounded_box(in.from_center, in.half_size, radius);
    let shown = outlined(color, -edge, in.half_size, in.label);
    return vec4f(shown, in.alpha * clamp(0.5 - edge, 0.0, 1.0));
}

// A photo while the user changes it. All of the texture is shown.
struct Edited {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    @location(1) @interpolate(flat) first: vec4f,   // Warmth, brightness, contrast, color.
    @location(2) @interpolate(flat) second: vec4f,  // Shadows, highlights, and `Lens`.
    @location(3) alpha: f32,
    // What is known about the lens: `KnownLens`, and `Lens::zoom` at the end of the first.
    @location(4) @interpolate(flat) bend: vec4f,
    @location(5) @interpolate(flat) corners: vec4f,
    @location(6) @interpolate(flat) red: vec3f,
    @location(7) @interpolate(flat) blue: vec3f,
}

@vertex
fn edited_vertex(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> Edited {
    let photo = photos[i];
    let at = corner(v);
    var out: Edited;
    out.position = to_clip(photo.center + turned((at - 0.5) * photo.size, photo.angle));
    out.uv = stored(at, photo.turn);
    out.first = photo.uv;
    out.second = photo.bounds;
    out.alpha = photo.alpha;
    // The one after it is not drawn and only holds numbers.
    let more = photos[i + 1u];
    out.bend = more.uv;
    out.corners = more.bounds;
    out.red = vec3f(more.center, more.size.x);
    out.blue = vec3f(more.size.y, more.alpha, more.angle);
    return out;
}

fn from_linear(c: vec3f) -> vec3f {
    let high = 1.055 * pow(max(c, vec3f(1e-6)), vec3f(1.0 / 2.4)) - 0.055;
    return select(high, c * 12.92, c <= vec3f(0.0031308));
}

// The same as `Light` in the crate `core`.
fn relit(color: vec3f, first: vec4f, second: vec4f) -> vec3f {
    let warmth = first.x * 0.18;
    var c = clamp(color * vec3f(1.0 + warmth, 1.0, 1.0 - warmth), vec3f(), vec3f(1.0));
    c = pow(c, vec3f(exp2(-first.y)));
    let more = c + first.z * (c * c * (3.0 - 2.0 * c) - c);
    let less = 0.5 + (c - 0.5) * (1.0 + 0.6 * first.z);
    c = select(less, more, first.z > 0.0);
    let bright = dot(c, vec3f(0.299, 0.587, 0.114));
    let strength = select(0.9, 1.5, second.x > 0.0);
    let gain = 1.0 + second.x * strength * pow(1.0 - bright, 4.0) + second.y * 0.2 * pow(bright, 4.0);
    return clamp((bright + (c - bright) * first.w) * gain, vec3f(), vec3f(1.0));
}

// The same as `Lens::bent` in the crate `core`.
fn bent(slider: f32, known: vec3f, corrected: f32) -> f32 {
    let d = corrected * (1.0 - slider * 0.18 * corrected * corrected);
    return d * (1.0 + d * (known.x + d * (known.y + d * known.z)));
}

@fragment
fn edited_fragment(in: Edited) -> @location(0) vec4f {
    let sides = vec2f(textureDimensions(images));
    let way = (in.uv - 0.5) * sides;
    let distance = max(length(way) / (0.5 * length(sides)), 1e-4);
    let far = bent(in.second.z, in.bend.xyz, distance / in.bend.w);
    let scale = clamp(far / distance, 0.3, 3.0);
    let at = way * scale / sides;
    // Red and blue are a little further or nearer. The same as `Lens::apart`.
    let d = distance * scale;
    let red = at * (1.0 + in.red.x + d * (in.red.y + d * in.red.z));
    let blue = at * (1.0 + in.blue.x + d * (in.blue.y + d * in.blue.z));
    let color = vec3f(
        textureSample(images, smooth_sampler, 0.5 + red, 0u).r,
        textureSample(images, smooth_sampler, 0.5 + at, 0u).g,
        textureSample(images, smooth_sampler, 0.5 + blue, 0u).b,
    );
    let square = pow(distance * scale, 2.0);
    let strength = select(0.8, 2.0, in.second.w > 0.0);
    let left = 1.0 + square * (in.corners.x + square * (in.corners.y + square * in.corners.z));
    let gain = pow((1.0 + in.second.w * strength * square) / max(left, 0.1), 1.0 / 2.2);
    let lit = min(from_linear(color) * gain, vec3f(1.0));
    return vec4f(to_linear(relit(lit, in.first, in.second)), in.alpha);
}
