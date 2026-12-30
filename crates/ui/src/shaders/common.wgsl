// Prepended to every other shader.

struct Globals {
    size: vec2f,        // Window in pixels.
    scale: f32,         // Pixels per logical pixel.
    lean: f32,          // Largest tilt of a photo now, in radians.
    outside: vec4f,     // Background colors, sRGB.
    inside: vec4f,
    outline: vec4f,     // Around photos, linear, with its strength.
    zoom: f32,          // Pixels per photo unit.
    stride: u32,        // Base layer: draw every nth photo...
    enlarge: f32,       // ...this much larger.
    neutral: f32,       // How far the background fades to gray, 0 to 1.
    time: f32,          // Clock of the drifting photos, 0 to 1.
    marks: f32,         // How strongly outlines and glows show, 0 to 1.
    reach: f32,         // Share of the usual drift, less where photos are close.
    shaking: u32,       // How many photos in `shakes`.
    // Clock of breathing, how much smaller photos get, 1 for soft edges, photos
    // in each buffer of the base layer.
    breath: vec4f,
    // Photos that shake: number from 1, extra angle, size.
    shakes: array<vec4f, 4>,
    labels: array<vec4f, 5>, // Colors of outlines, sRGB.
    groups: array<vec4u, 64>, // Colors of groups, four in each, sRGB.
    glow: vec4f,        // Color behind photos with stars, sRGB.
    // How far every other photo has faded, 0 to 1, and 1 if photos have the colors of groups.
    far: vec4f,
    // First and last of the marked months, and how far all others have faded.
    months: vec4f,
    // Photos that bob: clock, how far in photo units, largest angle. And the seed of the
    // one that does not, with whether there is one.
    bob: vec4f,
    still: vec4u,
    // By how much the view is turned: the angle, its cosine and its sine.
    turn: vec4f,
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
