@vertex
fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(f32(i & 1u) * 4.0 - 1.0, f32(i >> 1u) * 4.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fragment(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let p = (at.xy - globals.size * 0.5) / (0.5 * max(globals.size.x, globals.size.y));
    let t = smoothstep(0.0, 1.15, length(p));
    var color = mix(globals.inside.rgb, globals.outside.rgb, t);
    // Strong colors change how a photo looks, so a single one gets gray.
    let gray = dot(color, vec3f(0.3, 0.59, 0.11));
    color = mix(color, vec3f(gray), globals.neutral * 0.9);
    // Noise of one color step hides banding in dark gradients.
    let noise = fract(52.9829189 * fract(dot(at.xy, vec2f(0.06711056, 0.00583715))));
    color += (noise - 0.5) / 255.0;
    return vec4f(to_linear(max(color, vec3f())), 1.0);
}
