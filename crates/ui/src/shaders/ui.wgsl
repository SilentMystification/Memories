struct Shape {
    rect: vec4f,
    color: vec4f,
    extra: vec4f,
    // Kind, radius or half width, border width, softness.
    // Sectors: kind, angle of the middle, half the angle between the sides.
    params: vec4f,
    clip: vec4f,
    // Turned around this point, by this angle.
    turn: vec4f,
}

@group(1) @binding(0) var<storage, read> shapes: array<Shape>;
@group(1) @binding(1) var glyphs: texture_2d<f32>;
// Emoji, in linear light.
@group(1) @binding(2) var pictures: texture_2d<f32>;

struct Varying {
    @builtin(position) position: vec4f,
    @location(0) at: vec2f,
    @location(1) @interpolate(flat) index: u32,
}

@vertex
fn vertex(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> Varying {
    let shape = shapes[i];
    var low = shape.rect.xy;
    var high = shape.rect.xy + shape.rect.zw;
    var margin = 1.0;
    if shape.params.x == 2.0 {
        low = min(shape.rect.xy, shape.rect.zw);
        high = max(shape.rect.xy, shape.rect.zw);
        margin = shape.params.y + 1.0;
    } else if shape.params.x == 1.0 || shape.params.x == 4.0 {
        // Text that moves is spread over two pixels at its edges.
        margin = shape.params.y;
    }
    low = max(low - margin, shape.clip.xy);
    high = max(min(high + margin, shape.clip.zw), low);
    let at = mix(low, high, corner(v));
    if shape.turn.z == 0.0 {
        return Varying(to_clip(at), at, i);
    }
    let away = at - shape.turn.xy;
    let c = cos(shape.turn.z);
    let s = sin(shape.turn.z);
    let turned = shape.turn.xy + vec2f(away.x * c - away.y * s, away.x * s + away.y * c);
    return Varying(to_clip(turned), at, i);
}

// A glyph between its pixels. There is nothing beyond its area in the atlas.
fn between(at: vec2f, atlas: vec4f) -> f32 {
    let first = floor(at);
    let share = at - first;
    var sum = 0.0;
    for (var i = 0u; i < 4u; i++) {
        let step = corner(i);
        let texel = first + step;
        if all(texel >= vec2f()) && all(texel < atlas.zw) {
            let weight = mix(1.0 - share, share, step);
            sum += weight.x * weight.y * textureLoad(glyphs, vec2i(texel + atlas.xy), 0).r;
        }
    }
    return sum;
}

// The same for a picture. Its colors count as much as they can be seen.
fn picture_between(at: vec2f, atlas: vec4f) -> vec4f {
    let first = floor(at);
    let share = at - first;
    var sum = vec4f();
    for (var i = 0u; i < 4u; i++) {
        let step = corner(i);
        let texel = first + step;
        if all(texel >= vec2f()) && all(texel < atlas.zw) {
            let weight = mix(1.0 - share, share, step);
            let color = textureLoad(pictures, vec2i(texel + atlas.xy), 0);
            sum += weight.x * weight.y * vec4f(color.rgb * color.a, color.a);
        }
    }
    return sum;
}

@fragment
fn fragment(in: Varying) -> @location(0) vec4f {
    let shape = shapes[in.index];
    var color = shape.color;
    var coverage = 0.0;
    if shape.params.x == 4.0 {
        let inside = (in.at - shape.rect.xy) / shape.rect.zw * shape.extra.zw;
        let picture = picture_between(inside - 0.5, shape.extra);
        return vec4f(picture.rgb / max(picture.a, 1e-4), picture.a * color.a);
    }
    if shape.params.x == 1.0 {
        // One to one, except while a menu grows or shrinks.
        let inside = (in.at - shape.rect.xy) / shape.rect.zw * shape.extra.zw;
        if shape.params.y > 0.0 {
            coverage = between(inside - 0.5, shape.extra);
        } else {
            let texel = vec2i(floor(inside) + shape.extra.xy);
            coverage = textureLoad(glyphs, texel, 0).r;
        }
    } else if shape.params.x == 2.0 {
        let along = shape.rect.zw - shape.rect.xy;
        let from_start = in.at - shape.rect.xy;
        let t = clamp(dot(from_start, along) / max(dot(along, along), 1e-6), 0.0, 1.0);
        coverage = clamp(shape.params.y + 0.5 - length(from_start - along * t), 0.0, 1.0);
    } else if shape.params.x == 3.0 {
        // Turned so that the middle points up, where both halves are the same.
        let radius = shape.rect.z * 0.5;
        let p = in.at - shape.rect.xy - radius;
        let middle = vec2f(sin(shape.params.y), -cos(shape.params.y));
        let q = vec2f(abs(middle.x * p.y - middle.y * p.x), dot(middle, p));
        let side = vec2f(sin(shape.params.z), cos(shape.params.z));
        let to_side = length(q - side * clamp(dot(q, side), 0.0, radius));
        let outside = side.y * q.x - side.x * q.y > 0.0;
        let edge = max(length(q) - radius, select(-to_side, to_side, outside));
        coverage = clamp(0.5 - edge, 0.0, 1.0);
    } else {
        let half_size = shape.rect.zw * 0.5;
        let edge = rounded_box(in.at - shape.rect.xy - half_size, half_size, shape.params.y);
        let soft = shape.params.w;
        if soft > 1.0 {
            coverage = smoothstep(0.0, 1.0, clamp(-edge / soft, 0.0, 1.0));
        } else {
            coverage = clamp(0.5 - edge, 0.0, 1.0);
        }
        if shape.params.z > 0.0 {
            let border = clamp(edge + shape.params.z + 0.5, 0.0, 1.0);
            let alpha = mix(color.a, shape.extra.a, border);
            color = vec4f(mix(color.rgb, shape.extra.rgb, select(border, 1.0, color.a == 0.0)), alpha);
        }
    }
    return vec4f(to_linear(color.rgb), color.a * coverage);
}
