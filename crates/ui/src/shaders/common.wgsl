// Prepended to every other shader.

struct Globals {
    size: vec2f,        // Window in pixels.
    scale: f32,         // Pixels per logical pixel.
    padding: f32,
    outside: vec4f,     // Background colors, sRGB.
    inside: vec4f,
    outline: vec4f,     // Around photos, linear, with its strength.
    zoom: f32,          // Pixels per photo unit.
    stride: u32,        // Base layer: draw every nth photo...
    enlarge: f32,       // ...this much larger.
    neutral: f32,       // How far the background fades to gray, 0 to 1.
}

@group(0) @binding(0) var<uniform> globals: Globals;

fn to_linear(c: vec3f) -> vec3f {
    let high = pow((c + 0.055) / 1.055, vec3f(2.4));
    return select(high, c / 12.92, c <= vec3f(0.04045));
}

// Corner of a quad drawn as a triangle strip.
fn corner(vertex: u32) -> vec2f {
    return vec2f(f32(vertex & 1u), f32(vertex >> 1u));
}

fn to_clip(pixel: vec2f) -> vec4f {
    let p = pixel / globals.size * 2.0 - 1.0;
    return vec4f(p.x, -p.y, 0.0, 1.0);
}

// Distance to the edge of a rounded box centered on the origin.
fn rounded_box(p: vec2f, half_size: vec2f, radius: f32) -> f32 {
    let q = abs(p) - half_size + radius;
    return length(max(q, vec2f())) + min(max(q.x, q.y), 0.0) - radius;
}
