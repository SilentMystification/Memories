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
    accent: vec4f,
    glow: f32,          // How strong the halo of the name is.
    name: u32,          // Lines of the name. The rest are those of the text.
    news: f32,          // How much of the bar and its text shows.
    share: f32,         // How far the bar is.
    text: vec4f,        // Where the text begins, its unit, and half the width of its lines.
    bar: vec4f,         // Left, top, width and height.
    pen: f32,           // Half the width of the lines of the name.
    rest_a: f32,
    rest_b: f32,
    rest_c: f32,
    // Lines from the first to the second point, y up from the base line.
    lines: array<vec4f, 512>,
}

@group(0) @binding(0) var<uniform> start: Start;

fn nearest(place: vec2f, first: u32, end: u32) -> f32 {
    var out = 1e6;
    for (var i = first; i < min(end, 512u); i++) {
        let line = start.lines[i];
        let along = line.zw - line.xy;
        let offset = place - line.xy;
        let t = clamp(dot(offset, along) / max(dot(along, along), 1e-9), 0.0, 1.0);
        out = min(out, distance(offset, along * t));
    }
    return out;
}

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
    if start.word > 0.0 && place.y > -1.2 && place.y < 2.6 && place.x > -1.2 && place.x < far + 1.2 {
        let near = nearest(place, 0u, start.name);
        // A soft light around it, which is gone where this part ends.
        let halo = start.glow * exp(-3.5 * near) * smoothstep(1.0, 0.4, near);
        color = mix(color, to_linear(start.accent.rgb), halo * start.word);
        let shown = clamp((start.pen - near) * start.unit + 0.5, 0.0, 1.0);
        color = mix(color, to_linear(start.ink.rgb), shown * start.word);
    }
    if start.news > 0.0 {
        let half = start.bar.zw * 0.5;
        let offset = abs(at.xy - start.bar.xy - half) - half + half.y;
        let outside = length(max(offset, vec2f())) - half.y;
        let bar = clamp(0.5 - outside, 0.0, 1.0) * start.news;
        let done = clamp(start.bar.x + start.bar.z * start.share - at.x + 0.5, 0.0, 1.0);
        color = mix(color, to_linear(start.ink.rgb), 0.16 * bar);
        color = mix(color, to_linear(start.accent.rgb), bar * done);
        let small = vec2f(at.x - start.text.x, start.text.y - at.y) / start.text.z;
        let wide = 2.0 * (start.size.x * 0.5 - start.text.x) / start.text.z;
        if small.y > -0.7 && small.y < 1.7 && small.x > -0.3 && small.x < wide + 0.3 {
            let near = nearest(small, start.name, start.count);
            let shown = clamp((start.text.w - near) * start.text.z + 0.5, 0.0, 1.0);
            color = mix(color, to_linear(start.ink.rgb), 0.85 * shown * start.news);
        }
    }
    return vec4f(color, start.cover);
}
