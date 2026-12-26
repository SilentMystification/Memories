// The first picture of the window. It has a small pipeline of its own, because the others
// take longer to make.

struct Start {
    size: vec2f,
    // Pixels in the height of a small letter, and where the word begins.
    unit: f32,
    count: u32,
    origin: vec2f,
    word: f32,          // How much of the word shows, 0 to 1.
    cover: f32,         // The same for all of it.
    outside: vec4f,     // sRGB.
    inside: vec4f,
    ink: vec4f,
    // Lines from the first to the second point, y up from the base line.
    lines: array<vec4f, 128>,
}

@group(0) @binding(0) var<uniform> start: Start;

const HALF_WIDTH = 0.075;

fn to_linear(c: vec3f) -> vec3f {
    let high = pow((c + 0.055) / 1.055, vec3f(2.4));
    return select(high, c / 12.92, c <= vec3f(0.04045));
}

@vertex
fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fragment(@builtin(position) at: vec4f) -> @location(0) vec4f {
    // The same as in background.wgsl.
    let p = (at.xy - start.size * 0.5) / (0.5 * max(start.size.x, start.size.y));
    var color = mix(start.inside.rgb, start.outside.rgb, smoothstep(0.0, 1.15, length(p)));
    let noise = fract(52.9829189 * fract(dot(at.xy, vec2f(0.06711056, 0.00583715))));
    color = to_linear(max(color + (noise - 0.5) / 255.0, vec3f()));

    let place = vec2f(at.x - start.origin.x, start.origin.y - at.y) / start.unit;
    let far = 2.0 * (start.size.x * 0.5 - start.origin.x) / start.unit;
    if start.word > 0.0 && place.y > -0.5 && place.y < 2.0 && place.x > -0.5 && place.x < far + 0.5 {
        var nearest = 1e6;
        for (var i = 0u; i < min(start.count, 128u); i++) {
            let line = start.lines[i];
            let along = line.zw - line.xy;
            let offset = place - line.xy;
            let t = clamp(dot(offset, along) / max(dot(along, along), 1e-9), 0.0, 1.0);
            nearest = min(nearest, distance(offset, along * t));
        }
        let shown = clamp((HALF_WIDTH - nearest) * start.unit + 0.5, 0.0, 1.0);
        color = mix(color, to_linear(start.ink.rgb), shown * start.word);
    }
    return vec4f(color, start.cover);
}
