// Land, coasts and borders of the map.

struct View {
    // The place in the middle of the window: whole units of the table, and the rest.
    whole: vec2i,
    rest: vec2f,
    zoom: f32,          // Pixels per unit.
    width: f32,         // Of lines, in pixels.
    unused: vec2f,
    land: vec4f,        // sRGB.
    coast: vec4f,
    border: vec4f,
}

@group(1) @binding(0) var<uniform> view: View;
// The bits above PLACE in x say what kind of line begins there.
@group(1) @binding(1) var<storage, read> points: array<vec2u>;

const PLACE = 0xFFFFFu;
const NO_LINE = 0x80000000u;
const BORDER = 0x40000000u;

// Subtracting whole numbers first keeps it precise at every zoom.
fn on_screen(point: vec2u) -> vec2f {
    let from_middle = vec2f(vec2i(point & vec2u(PLACE)) - view.whole) - view.rest;
    return globals.size * 0.5 + from_middle * view.zoom;
}

@vertex
fn land_vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    return to_clip(on_screen(points[i]));
}

@fragment
fn land_fragment() -> @location(0) vec4f {
    return vec4f(to_linear(view.land.rgb), view.land.a);
}

struct Line {
    @builtin(position) position: vec4f,
    @location(0) across: f32,
    @location(1) @interpolate(flat) color: vec4f,
}

@vertex
fn line_vertex(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> Line {
    var out: Line;
    let kind = points[i].x;
    if (kind & NO_LINE) != 0u {
        out.position = vec4f(2.0, 2.0, 0.0, 1.0);
        return out;
    }
    let a = on_screen(points[i]);
    let b = on_screen(points[i + 1u]);
    let along = (b - a) / max(distance(a, b), 1e-6);
    let side = vec2f(-along.y, along.x);
    // Half a pixel more on each side for the smooth edge.
    let reach = 0.5 * view.width + 0.5;
    let at = corner(v);
    out.across = (2.0 * at.y - 1.0) * reach;
    let end = select(a - along * 0.3, b + along * 0.3, at.x > 0.5);
    out.position = to_clip(end + side * out.across);
    out.color = select(view.coast, view.border, (kind & BORDER) != 0u);
    return out;
}

@fragment
fn line_fragment(in: Line) -> @location(0) vec4f {
    let shown = clamp(0.5 * view.width + 0.5 - abs(in.across), 0.0, 1.0);
    return vec4f(to_linear(in.color.rgb), in.color.a * shown);
}
