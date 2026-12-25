// The algorithm of entropy.rs, one entry point per dispatch. Keep them in step.

struct Params {
    // Word offsets into `input`. Huffman tables start at 0.
    images: u32,
    segments: u32,
    subsequences: u32,
    mcu_segments: u32,
    data: u32,
    subsequence_count: u32,
    mcu_count: u32,
    padding: u32,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> input: array<u32>;
// Decoder states: bit position, then block in MCU << 8 | next coefficient.
@group(0) @binding(2) var<storage, read_write> starts: array<vec2u>;
@group(0) @binding(3) var<storage, read> ends_in: array<vec2u>;
@group(0) @binding(4) var<storage, read_write> ends_out: array<vec2u>;
// Blocks completed per subsequence, later their exclusive prefix sum. One longer.
@group(0) @binding(5) var<storage, read_write> counts: array<u32>;
// Two 16-bit coefficients per word. Neighbors may write halves of one word.
@group(0) @binding(6) var<storage, read_write> coefficients: array<atomic<u32>>;
@group(0) @binding(7) var<storage, read_write> status: array<atomic<u32>>;
// DC sum per component for each MCU, later their exclusive prefix sum.
@group(0) @binding(8) var<storage, read_write> dc: array<vec4i>;

const TABLE_WORDS = 96u; // limit[16], offset[16], values[256] packed
// Data offset, blocks per MCU, words kept per block, tables of 10 blocks.
const IMAGE_WORDS = 13u;
const SEGMENT_WORDS = 8u;
const SUBSEQUENCE_WORDS = 3u;

const BAD_CODE = 1u;
const NOT_SYNCHRONIZED = 2u;
const MISSING_BLOCKS = 4u;

struct Segment {
    image: u32,
    end_bit: u32,
    first_word: u32,
    blocks: u32,
    first_subsequence: u32,
    subsequences: u32,
    first_mcu: u32,
}

struct Image {
    index: u32,
    offset: u32,
    data: u32,
    blocks_per_mcu: u32,
    // Two coefficients each. Higher frequencies are decoded but not stored.
    block_words: u32,
}

struct Symbol {
    next: vec2u,
    position: u32,
    value: i32,
    has_value: bool,
    block_done: bool,
    valid: bool,
}

fn load_segment(index: u32) -> Segment {
    let i = params.segments + index * SEGMENT_WORDS;
    return Segment(
        input[i], input[i + 1u], input[i + 2u], input[i + 3u],
        input[i + 4u], input[i + 5u], input[i + 6u],
    );
}

fn load_image(index: u32) -> Image {
    let i = params.images + index * IMAGE_WORDS;
    return Image(index, i, params.data + input[i], input[i + 1u], input[i + 2u]);
}

// DC table | AC table << 8 | component << 16
fn block_info(image: Image, block: u32) -> u32 {
    return input[image.offset + 3u + block];
}

fn peek16(image: Image, bit: u32) -> u32 {
    let i = image.data + bit / 32u;
    let shift = bit % 32u;
    var word = input[i] << shift;
    if shift > 16u { word |= input[i + 1u] >> (32u - shift); }
    return word >> 16u;
}

// Length << 8 | value, or 0 if there is no such code.
fn lookup(table: u32, bits: u32) -> u32 {
    for (var i = 0u; i < 16u; i++) {
        if bits < input[table + i] {
            let index = i32(bits >> (15u - i)) + bitcast<i32>(input[table + 16u + i]);
            let word = input[table + 32u + (u32(index) & 255u) / 4u];
            return ((i + 1u) << 8u) | ((word >> ((u32(index) & 3u) * 8u)) & 255u);
        }
    }
    return 0u;
}

fn step(image: Image, state: vec2u) -> Symbol {
    let bit = state.x;
    let block = state.y >> 8u;
    let coefficient = state.y & 255u;
    let info = block_info(image, block);
    let is_dc = coefficient == 0u;
    let table = select((info >> 8u) & 255u, info & 255u, is_dc);
    let decoded = lookup(table * TABLE_WORDS, peek16(image, bit));
    let symbol = decoded & 255u;
    if decoded == 0u || select((symbol & 15u) > 10u, symbol > 11u, is_dc) {
        // Expected while out of step: skip a bit and carry on.
        return Symbol(vec2u(bit + 1u, state.y), 0u, 0, false, false, false);
    }
    let run = symbol >> 4u;
    let size = symbol & 15u;
    let after_code = bit + (decoded >> 8u);
    let position = coefficient + select(run, 0u, is_dc);
    let end_of_block = !is_dc && size == 0u && run != 15u;
    let overflow = !end_of_block && position > 63u;

    var value = 0;
    if size > 0u {
        value = i32(peek16(image, after_code) >> (16u - size));
        if value < (1 << (size - 1u)) { value += 1 - (1 << size); }
    }
    let block_done = end_of_block || position >= 63u;
    var next = (block << 8u) | (position + 1u);
    if block_done { next = ((block + 1u) % image.blocks_per_mcu) << 8u; }
    return Symbol(
        vec2u(after_code + size, next),
        position,
        value,
        size > 0u && !overflow,
        block_done,
        !overflow && (!end_of_block || run == 0u),
    );
}

// Decodes subsequence `index` from `start` and stores its end and block count.
fn skim(index: u32, start: vec2u) {
    let i = params.subsequences + index * SUBSEQUENCE_WORDS;
    let image = load_image(load_segment(input[i]).image);
    let end_bit = input[i + 2u];
    var state = start;
    var blocks = 0u;
    while state.x < end_bit {
        let symbol = step(image, state);
        blocks += u32(symbol.block_done);
        state = symbol.next;
    }
    ends_out[index] = state;
    counts[index] = blocks;
}

@compute @workgroup_size(64)
fn guess(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= params.subsequence_count { return; }
    let start = vec2u(input[params.subsequences + id.x * SUBSEQUENCE_WORDS + 1u], 0u);
    starts[id.x] = start;
    skim(id.x, start);
}

fn is_first(index: u32) -> bool {
    let segment = input[params.subsequences + index * SUBSEQUENCE_WORDS];
    return load_segment(segment).first_subsequence == index;
}

@compute @workgroup_size(64)
fn synchronize(@builtin(global_invocation_id) id: vec3u) {
    let index = id.x;
    if index >= params.subsequence_count { return; }
    if !is_first(index) {
        let start = ends_in[index - 1u];
        if any(starts[index] != start) {
            starts[index] = start;
            skim(index, start);
            return;
        }
    }
    ends_out[index] = ends_in[index];
}

@compute @workgroup_size(64)
fn write(@builtin(global_invocation_id) id: vec3u) {
    let index = id.x;
    if index >= params.subsequence_count { return; }
    let i = params.subsequences + index * SUBSEQUENCE_WORDS;
    let segment = load_segment(input[i]);
    let image = load_image(segment.image);
    let end_bit = input[i + 2u];
    if index == segment.first_subsequence {
        let total = counts[index + segment.subsequences] - counts[index];
        if total < segment.blocks { atomicOr(&status[segment.image], MISSING_BLOCKS); }
    } else if any(starts[index] != ends_in[index - 1u]) {
        atomicOr(&status[segment.image], NOT_SYNCHRONIZED);
        return;
    }
    var state = starts[index];
    var block = counts[index] - counts[segment.first_subsequence];
    while state.x < end_bit && block < segment.blocks {
        let symbol = step(image, state);
        if !symbol.valid || symbol.next.x > segment.end_bit {
            atomicOr(&status[segment.image], BAD_CODE);
            return;
        }
        if symbol.has_value && symbol.position / 2u < image.block_words {
            let word = segment.first_word + block * image.block_words + symbol.position / 2u;
            let half = (u32(symbol.value) & 0xFFFFu) << ((symbol.position & 1u) * 16u);
            atomicOr(&coefficients[word], half);
        }
        block += u32(symbol.block_done);
        state = symbol.next;
    }
}

// `value` in one component, zero in the others. Direct3D's compiler rejects
// writing to a component chosen at run time.
fn in_component(component: u32, value: i32) -> vec4i {
    return select(vec4i(), vec4i(value), vec4u(0u, 1u, 2u, 3u) == vec4u(component));
}

fn low_half(word: u32) -> i32 {
    return bitcast<i32>(word << 16u) >> 16u;
}

@compute @workgroup_size(64)
fn sum_dc(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= params.mcu_count { return; }
    let segment = load_segment(input[params.mcu_segments + id.x]);
    let image = load_image(segment.image);
    let mcu_words = image.blocks_per_mcu * image.block_words;
    let first = segment.first_word + (id.x - segment.first_mcu) * mcu_words;
    var sum = vec4i();
    for (var b = 0u; b < image.blocks_per_mcu; b++) {
        let component = block_info(image, b) >> 16u;
        sum += in_component(component, low_half(atomicLoad(&coefficients[first + b * image.block_words])));
    }
    dc[id.x] = sum;
}

@compute @workgroup_size(64)
fn apply_dc(@builtin(global_invocation_id) id: vec3u) {
    if id.x >= params.mcu_count { return; }
    let segment = load_segment(input[params.mcu_segments + id.x]);
    let image = load_image(segment.image);
    let mcu_words = image.blocks_per_mcu * image.block_words;
    let first = segment.first_word + (id.x - segment.first_mcu) * mcu_words;
    var sum = dc[id.x] - dc[segment.first_mcu];
    for (var b = 0u; b < image.blocks_per_mcu; b++) {
        let component = block_info(image, b) >> 16u;
        let word = atomicLoad(&coefficients[first + b * image.block_words]);
        sum += in_component(component, low_half(word));
        atomicStore(
            &coefficients[first + b * image.block_words],
            (word & 0xFFFF0000u) | (u32(sum[component]) & 0xFFFFu),
        );
    }
}
