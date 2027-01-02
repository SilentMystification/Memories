// The search of `possible.rs` on the graphics card: `Changes::prints` and `Index::near`.
// Limits and sizes that are not written here come from `card.rs`.

struct Counts { jobs: u32, room: u32 }
// One change of one photo.
struct Job { sums: u32, row: u32, grids: u32, photo: u32 }
struct Near { photo: u32, other: u32 }

@group(0) @binding(0) var<uniform> counts: Counts;
@group(0) @binding(1) var<storage, read> jobs: array<Job>;
@group(0) @binding(2) var<storage, read_write> changed: array<vec4u>;

@group(0) @binding(3) var<storage, read> sums: array<f32>;
// Two for each change. The layout is that of `words` in `card.rs`.
@group(0) @binding(4) var<storage, read> grids: array<u32>;

@group(0) @binding(5) var<storage, read> starts: array<u32>;
@group(0) @binding(6) var<storage, read> halves: array<vec2u>;
@group(0) @binding(7) var<storage, read> order: array<u32>;
@group(0) @binding(8) var<storage, read> prints: array<vec4u>;
@group(0) @binding(9) var<storage, read_write> count: atomic<u32>;
@group(0) @binding(10) var<storage, read_write> near: array<Near>;

const ACROSS = 1u;
const DOWN = ACROSS + 36u;
const COLUMNS = DOWN + 36u;
const ROWS = COLUMNS + 9u;
const GRID = ROWS + 9u;

fn corner(job: Job, across: u32, down: u32) -> f32 {
    let at = job.sums + grids[down] * job.row + grids[across];
    let u = bitcast<f32>(grids[across + 1u]);
    let v = bitcast<f32>(grids[down + 1u]);
    let above = sums[at] * (1.0 - u) + sums[at + 1u] * u;
    let below = sums[at + job.row] * (1.0 - u) + sums[at + job.row + 1u] * u;
    return above * (1.0 - v) + below * v;
}

fn cell(job: Job, grid: u32, column: u32, row: u32) -> f32 {
    let swapped = grids[grid] != 0u;
    let across = grid + ACROSS + select(column, row, swapped) * 4u;
    let down = grid + DOWN + select(row, column, swapped) * 4u;
    let sum = corner(job, across + 2u, down + 2u) - corner(job, across, down + 2u)
        - corner(job, across + 2u, down) + corner(job, across, down);
    let scale = bitcast<f32>(grids[grid + COLUMNS + column])
        * bitcast<f32>(grids[grid + ROWS + row]);
    return abs(sum) * scale;
}

@compute @workgroup_size(64)
fn change(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= counts.jobs { return; }
    let job = jobs[id.x];
    // The first bit is the highest one.
    var print = vec4u();
    var bit = 128u;
    for (var row = 0u; row < 8u; row++) {
        var before = cell(job, job.grids, 0u, row);
        for (var column = 1u; column < 9u; column++) {
            let next = cell(job, job.grids, column, row);
            bit--;
            print[bit / 32u] |= u32(before < next) << (bit % 32u);
            before = next;
        }
    }
    var above: array<f32, 8>;
    for (var column = 0u; column < 8u; column++) {
        above[column] = cell(job, job.grids + GRID, column, 0u);
    }
    for (var row = 1u; row < 9u; row++) {
        for (var column = 0u; column < 8u; column++) {
            let next = cell(job, job.grids + GRID, column, row);
            bit--;
            print[bit / 32u] |= u32(above[column] < next) << (bit % 32u);
            above[column] = next;
        }
    }
    changed[id.x] = print;
}

fn value(print: vec4u, band: u32) -> u32 {
    let first_bit = band * 128u / BANDS;
    let bits = (band + 1u) * 128u / BANDS - first_bit;
    var own = print[first_bit / 32u] >> (first_bit % 32u);
    if first_bit % 32u + bits > 32u {
        own |= print[first_bit / 32u + 1u] << (32u - first_bit % 32u);
    }
    return own & ((1u << bits) - 1u);
}

// Whether an earlier band has found this pair already.
fn is_known(print: vec4u, other: vec4u, band: u32) -> bool {
    for (var earlier = 0u; earlier < band; earlier++) {
        let own = value(print, earlier);
        let all = earlier * VALUES + own;
        if own == value(other, earlier) && starts[all + 1u] - starts[all] <= MAX_NEIGHBORS {
            return true;
        }
    }
    return false;
}

@compute @workgroup_size(64)
fn look_up(@builtin(global_invocation_id) id: vec3u) {
    let band = id.x % BANDS;
    let job = id.x / BANDS;
    if job >= counts.jobs { return; }
    let print = changed[job];
    let own = value(print, band);
    // Each band has its part of these three.
    let first = band * arrayLength(&prints);
    let begin = starts[band * VALUES + own];
    let end = min(starts[band * VALUES + own + 1u], begin + MAX_NEIGHBORS);
    let other_half = select(print.xy, print.zw, band < BANDS / 2u);
    for (var i = first + begin; i < first + end; i++) {
        let far = countOneBits(halves[i] ^ other_half);
        if far.x + far.y > MOST_BITS { continue; }
        let other = order[i];
        let all = countOneBits(prints[other] ^ print);
        if all.x + all.y + all.z + all.w > MOST_BITS || is_known(print, prints[other], band) { continue; }
        let place = atomicAdd(&count, 1u);
        if place < counts.room { near[place] = Near(jobs[job].photo, other); }
    }
}
