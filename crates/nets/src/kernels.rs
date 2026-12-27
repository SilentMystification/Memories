//! The text of the shaders. Four layers of a picture are together in one vector: layer `c` of
//! the pixel `x`, `y` is in place `c / 4 * height * width + y * width + x`.

/// What begins a shader, before the simple steps that follow it.
pub enum Start {
    /// Another array as it is.
    Load,
    /// Every pixel from all layers, within a window.
    Conv(Window),
    /// The same for each layer alone.
    Alone(Window),
    /// Each pixel becomes a square of this side.
    Grow(usize),
    Most(Window),
    /// The mean of each row, or of a column.
    MeanOfRow,
    MeanOfColumn,
    /// The nearest pixel of a smaller picture.
    Enlarge,
    /// Layers of several pictures after each other: how many each has.
    Join(Vec<usize>),
}

/// How far a window reaches: its height and width, by how much it moves, and how much of it
/// is above and to the left of the picture at first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    pub size: [usize; 2],
    pub step: [usize; 2],
    pub before: [usize; 2],
}

/// The size of the text is limited by this many arrays, besides the numbers and the result.
pub const MOST_INPUTS: usize = 6;

/// `inputs` arrays are read. `after` are lines that change `v`, a vector of four layers.
pub fn text(start: &Start, inputs: &[Kind], after: &[String]) -> String {
    let mut out = String::from(
        "struct Sizes {\n    out: vec4u,\n    given: vec4u,\n}\n\
         @group(0) @binding(0) var<uniform> sizes: Sizes;\n\
         @group(0) @binding(1) var<storage, read_write> result: array<vec4f>;\n",
    );
    for (i, kind) in inputs.iter().enumerate() {
        let of = match kind {
            Kind::Vectors => "vec4f",
            Kind::Matrices => "mat4x4f",
        };
        let binding = i + 2;
        out += &format!("@group(0) @binding({binding}) var<storage, read> a{i}: array<{of}>;\n");
    }
    out += ERF;
    out += "\n@compute @workgroup_size(8, 8, 1)\n\
        fn main(@builtin(global_invocation_id) id: vec3u) {\n    \
        if any(id >= sizes.out.xyz) {\n        return;\n    }\n    \
        let plane = sizes.out.x * sizes.out.y;\n    \
        let at = id.z * plane + id.y * sizes.out.x + id.x;\n    \
        let given = sizes.given;\n    \
        let layer = given.x * given.y;\n    \
        var v = vec4f();\n";
    out += &begin(start);
    for line in after {
        out += &format!("    {line}\n");
    }
    out + "    result[at] = v;\n}\n"
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Vectors,
    Matrices,
}

/// By Abramowitz and Stegun, 7.1.26: wrong by at most 0.00000015.
const ERF: &str = "
fn error_function(x: vec4f) -> vec4f {
    let a = abs(x);
    let t = 1.0 / (1.0 + 0.3275911 * a);
    let sum = ((((1.061405429 * t - 1.453152027) * t + 1.421413741) * t - 0.284496736) * t
        + 0.254829592) * t;
    return sign(x) * (1.0 - sum * exp(-min(a * a, vec4f(80.0))));
}
";

fn begin(start: &Start) -> String {
    let window = |own: &Window, body: &str| {
        let ([h, w], [sy, sx], [top, left]) = (own.size, own.step, own.before);
        format!(
            "    for (var j = 0u; j < {h}u; j++) {{
        let y = i32(id.y * {sy}u + j) - {top};
        if y < 0 || y >= i32(given.y) {{
            continue;
        }}
        for (var i = 0u; i < {w}u; i++) {{
            let x = i32(id.x * {sx}u + i) - {left};
            if x < 0 || x >= i32(given.x) {{
                continue;
            }}
            let pixel = u32(y) * given.x + u32(x);
            let k = j * {w}u + i;
{body}        }}
    }}
"
        )
    };
    match start {
        Start::Load => "    v = a0[at];\n".into(),
        Start::Conv(own) => {
            let count = own.size[0] * own.size[1];
            window(
                own,
                &format!(
                    "            let first = (id.z * given.z) * {count}u + k;
            for (var c = 0u; c < given.z; c++) {{
                v += a1[first + c * {count}u] * a0[c * layer + pixel];
            }}
"
                ),
            )
        }
        Start::Alone(own) => {
            let count = own.size[0] * own.size[1];
            window(
                own,
                &format!("            v += a1[id.z * {count}u + k] * a0[id.z * layer + pixel];\n"),
            )
        }
        Start::Grow(side) => format!(
            "    let pixel = id.y / {side}u * given.x + id.x / {side}u;
    let k = id.y % {side}u * {side}u + id.x % {side}u;
    for (var c = 0u; c < given.z; c++) {{
        v += a1[(id.z * given.z + c) * {count}u + k] * a0[c * layer + pixel];
    }}
",
            count = side * side
        ),
        Start::Most(own) => {
            "    v = vec4f(-3e38);\n".to_owned()
                + &window(own, "            v = max(v, a0[id.z * layer + pixel]);\n")
        }
        Start::MeanOfRow => "    for (var x = 0u; x < given.x; x++) {
        v += a0[id.z * layer + id.y * given.x + x];
    }
    v /= f32(given.x);
"
        .into(),
        Start::MeanOfColumn => "    for (var y = 0u; y < given.y; y++) {
        v += a0[id.z * layer + y * given.x + id.x];
    }
    v /= f32(given.y);
"
        .into(),
        Start::Enlarge => "    let y = id.y * given.y / sizes.out.y;
    let x = id.x * given.x / sizes.out.x;
    v = a0[id.z * layer + y * given.x + x];
"
        .into(),
        Start::Join(layers) => {
            let mut out = "    let pixel = id.y * sizes.out.x + id.x;
    for (var i = 0u; i < 4u; i++) {
        let c = id.z * 4u + i;
"
            .to_owned();
            let mut first = 0;
            for (input, count) in layers.iter().enumerate() {
                let end = first + count;
                out += &format!(
                    "        if c >= {first}u && c < {end}u {{
            let own = c - {first}u;
            v[i] = a{input}[own / 4u * plane + pixel][own % 4u];
        }}
"
                );
                first = end;
            }
            out + "    }\n"
        }
    }
}
