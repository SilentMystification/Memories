// Added after photos.wgsl. A picture for 3D, seen from any place between the two eyes.
//
// What is near moves more than what is far. Each pixel looks for what is there from the
// front to the back, once in the picture of each eye, and mixes both. What is hidden for one
// eye behind something near is seen by the other one.

struct Pair {
    // The smallest and the largest shift between the eyes, as shares of the width. The map
    // has them as 0 and 1.
    range: vec2f,
    // Unused.
    room: vec2f,
    // Light of the right picture divided by that of the left one.
    gain: vec4f,
    // How much lower things are in the right picture: everywhere, and more to the right and
    // to the bottom.
    skew: vec4f,
}

@group(2) @binding(0) var<uniform> pair: Pair;
@group(2) @binding(1) var depths: texture_2d_array<f32>;

struct Hit {
    x: f32,
    // 0 for the farthest, 1 for the nearest.
    near: f32,
    // Whether this eye sees it.
    sure: f32,
}

fn depth_at(x: f32, y: f32, eye: u32) -> f32 {
    return textureSampleLevel(depths, smooth_sampler, vec2f(x, y), eye, 0.0).r;
}

// `along` is how far this eye is from the place that is looked from, as a share of the
// distance between the eyes.
fn look(start: f32, y: f32, along: f32, eye: u32) -> Hit {
    let texels = f32(textureDimensions(depths).x);
    let span = pair.range.y - pair.range.x;
    let steps = clamp(ceil(abs(along) * span * texels * 1.5), 1.0, 96.0);
    var before = vec2f(1.0, 1.0);
    var at = 1.0;
    var found = 0.0;
    for (var i = 0.0; i <= steps; i += 1.0) {
        at = 1.0 - i / steps;
        found = depth_at(start + along * (pair.range.x + span * at), y, eye);
        if found >= at {
            break;
        }
        before = vec2f(at, found);
    }
    // Between this step and the one before.
    let over = max(found - at, 0.0);
    let under = max(before.x - before.y, 0.0);
    let smoothly = mix(at, before.x, over / max(over + under, 1e-5));
    // More than a surface can rise in one step: it is behind an edge. What is beside the edge
    // is a guess for what is there.
    let pixel = 1.0 / (span * texels);
    let jump = smoothstep(1.0, 3.0, (over + under - 1.0 / steps) / max(pixel, 0.02));
    let near = mix(smoothly, before.x, jump);
    let x = start + along * (pair.range.x + span * near);
    // Colors right at an edge are mixed from both sides, so the other eye counts more.
    let beside = depth_at(x + 1.5 / texels, y, eye) - depth_at(x - 1.5 / texels, y, eye);
    let steep = smoothstep(1.0, 2.5, abs(beside) * span * texels);
    let inside = clamp(min(x, 1.0 - x) * texels, 0.0, 1.0);
    return Hit(x, near, (1.0 - jump) * (1.0 - 0.95 * steep) * inside);
}

@fragment
fn stereo_fragment(in: Varying) -> @location(0) vec4f {
    let radius = min(min(in.half_size.x, in.half_size.y) * 0.04, 6.0);
    let edge = rounded_box(in.from_center, in.half_size, radius);
    let across = dpdx(in.uv);
    let down = dpdy(in.uv);
    // 0 for the left eye, 1 for the right one. What is as near as the subject stays in place.
    let place = in.bounds.x;
    let start = in.uv.x - (place - 0.5) * in.bounds.y;
    let left = look(start, in.uv.y, place, 0u);
    let right = look(start, in.uv.y, place - 1.0, 1u);
    let nearest = max(left.near * step(0.01, left.sure), right.near * step(0.01, right.sure));
    let shares = vec2f(1.0 - smoothstep(0.1, 0.9, place), smoothstep(0.1, 0.9, place));
    let seen = vec2f(left.sure, right.sure);
    // If both see something else, the one in front hides the other.
    let front = exp(-12.0 * (vec2f(nearest) - vec2f(left.near, right.near)));
    let weights = (shares + 1e-3) * (seen * min(front, vec2f(1.0)) + 1e-3);
    let lower = dot(pair.skew.xyz, vec3f(1.0, right.x - 0.5, in.uv.y - 0.5));
    let limits = vec4f(0.0, 0.0, 1.0, 1.0);
    let a = sampled(vec2f(left.x, in.uv.y), 0u, across, down, limits);
    let b = sampled(vec2f(right.x, in.uv.y + lower), 1u, across, down, limits);
    let light = pair.gain.rgb;
    let mixed = weights.x * a * pow(light, vec3f(place)) + weights.y * b * pow(light, vec3f(place - 1.0));
    let color = mixed / (weights.x + weights.y);
    let shown = outlined(color, -edge, in.half_size, in.label);
    return vec4f(shown, in.alpha * clamp(0.5 - edge, 0.0, 1.0));
}
