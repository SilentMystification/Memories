// A part of the canvas that several screens show together, pixel by pixel.

@group(0) @binding(0) var canvas: texture_2d<f32>;
// Where the part begins.
@group(0) @binding(1) var<storage, read> corner: array<u32, 2>;

@vertex
fn vertex(@builtin(vertex_index) v: u32) -> @builtin(position) vec4f {
    // One triangle that covers everything.
    return vec4f(f32(v & 1u) * 4.0 - 1.0, f32(v >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fragment(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let place = vec2u(at.xy) + vec2u(corner[0], corner[1]);
    let size = textureDimensions(canvas);
    return vec4f(textureLoad(canvas, min(place, size - 1u), 0).rgb, 1.0);
}
