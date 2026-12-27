//! The settings of H.265 pictures, as graphics cards want to have them.

use crate::h264::Bits;

/// From both parameter sets, by the names of the standard.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    /// As coded, and what is shown of it from the upper left.
    pub coded: [u32; 2],
    pub shown: [u32; 2],
    pub log2_max_poc_lsb: u32,
    pub max_dec_pic_buffering: u32,
    pub log2_min_cb: u32,
    pub log2_diff_max_min_cb: u32,
    pub log2_min_tb: u32,
    pub log2_diff_max_min_tb: u32,
    pub max_transform_hierarchy_depth_inter: u32,
    pub max_transform_hierarchy_depth_intra: u32,
    pub num_short_term_ref_pic_sets: u32,
    pub num_long_term_ref_pics: u32,
    pub scaling_list_enabled: bool,
    pub amp: bool,
    pub sao: bool,
    pub pcm: Option<Pcm>,
    pub long_term_ref_pics: bool,
    pub temporal_mvp: bool,
    pub strong_intra_smoothing: bool,

    pub dependent_slice_segments: bool,
    pub output_flag_present: bool,
    pub num_extra_slice_header_bits: u32,
    pub sign_data_hiding: bool,
    pub cabac_init_present: bool,
    pub num_ref_idx: [u32; 2],
    pub init_qp: i32,
    pub constrained_intra_pred: bool,
    pub transform_skip: bool,
    pub cu_qp_delta: Option<u32>,
    pub chroma_qp_offsets: [i32; 2],
    pub slice_chroma_qp_offsets_present: bool,
    pub weighted_pred: bool,
    pub weighted_bipred: bool,
    pub transquant_bypass: bool,
    pub tiles: Option<Tiles>,
    pub entropy_coding_sync: bool,
    pub loop_filter_across_slices: bool,
    pub deblocking_override: bool,
    pub deblocking_disabled: bool,
    pub deblocking_offsets: [i32; 2],
    pub lists_modification_present: bool,
    pub log2_parallel_merge_level: u32,
    pub slice_header_extension: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pcm {
    pub bits: [u32; 2],
    pub log2_min_cb: u32,
    pub log2_diff_max_min_cb: u32,
    pub loop_filter_disabled: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tiles {
    pub uniform: bool,
    /// Less one, and without the last one, which has the rest.
    pub columns: Vec<u32>,
    pub rows: Vec<u32>,
    pub count: [u32; 2],
    pub loop_filter: bool,
}

/// What the pictures say about their colors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vui {
    pub matrix: u16,
    pub full: bool,
}

/// Without the bytes that only keep it apart from the next, and without its head.
fn content(unit: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(unit.len());
    for &byte in unit.iter().skip(2) {
        if !(byte == 3 && out.ends_with(&[0, 0])) {
            out.push(byte);
        }
    }
    out
}

/// `None` for what is damaged, and for the kinds that are rare: more than 8 bits, other
/// colors than every other pixel, several layers, and own tables of weights.
pub fn read(sequence: &[u8], picture: &[u8]) -> Option<(Settings, Vui)> {
    let mut out = Settings::default();
    let vui = read_sequence(&content(sequence), &mut out)?;
    read_picture(&content(picture), &mut out)?;
    Some((out, vui))
}

fn read_sequence(data: &[u8], out: &mut Settings) -> Option<Vui> {
    let mut bits = Bits::new(data);
    bits.bits(4)?;
    let layers = bits.bits(3)?;
    bits.bit()?;
    // Profile and level.
    bits.skip(88 + 8)?;
    let present: Vec<[u32; 2]> = (0..layers)
        .map(|_| Some([bits.bit()?, bits.bit()?]))
        .collect::<Option<_>>()?;
    if layers > 0 {
        bits.skip(2 * (8 - layers) as usize)?;
    }
    for [profile, level] in present {
        bits.skip(88 * profile as usize + 8 * level as usize)?;
    }
    bits.number()?;
    if bits.number()? != 1 {
        return None;
    }
    out.coded = [bits.number()?, bits.number()?];
    let [width, height] = out.coded;
    if width == 0 || height == 0 || width.max(height) > 1 << 16 {
        return None;
    }
    out.shown = out.coded;
    if bits.flag()? {
        let [left, right, top, bottom] = [(); 4].map(|()| bits.number());
        // Only what is beside and below is left out.
        if left? != 0 || top? != 0 {
            return None;
        }
        out.shown = [
            width.checked_sub(right?.checked_mul(2)?)?,
            height.checked_sub(bottom?.checked_mul(2)?)?,
        ];
    }
    if [bits.number()?, bits.number()?] != [0, 0] {
        return None;
    }
    out.log2_max_poc_lsb = bits.small(64)? + 4;
    let each = bits.flag()?;
    for _ in if each { 0 } else { layers }..=layers {
        out.max_dec_pic_buffering = bits.small(64)? + 1;
        bits.number()?;
        bits.number()?;
    }
    out.log2_min_cb = bits.small(64)? + 3;
    out.log2_diff_max_min_cb = bits.small(8)?;
    out.log2_min_tb = bits.small(64)? + 2;
    out.log2_diff_max_min_tb = bits.small(8)?;
    if out.log2_min_cb + out.log2_diff_max_min_cb > 6 || out.log2_min_tb > 5 {
        return None;
    }
    out.max_transform_hierarchy_depth_inter = bits.number()?;
    out.max_transform_hierarchy_depth_intra = bits.number()?;
    out.scaling_list_enabled = bits.flag()?;
    if out.scaling_list_enabled && bits.flag()? {
        return None;
    }
    out.amp = bits.flag()?;
    out.sao = bits.flag()?;
    if bits.flag()? {
        out.pcm = Some(Pcm {
            bits: [bits.bits(4)? + 1, bits.bits(4)? + 1],
            log2_min_cb: bits.small(64)? + 3,
            log2_diff_max_min_cb: bits.small(8)?,
            loop_filter_disabled: bits.flag()?,
        });
    }
    out.num_short_term_ref_pic_sets = bits.small(64)?;
    // Pictures that stand alone have none, and reading them is long.
    if out.num_short_term_ref_pic_sets > 0 {
        skip_sets(&mut bits, out.num_short_term_ref_pic_sets)?;
    }
    out.long_term_ref_pics = bits.flag()?;
    if out.long_term_ref_pics {
        out.num_long_term_ref_pics = bits.small(32)?;
        for _ in 0..out.num_long_term_ref_pics {
            bits.skip(out.log2_max_poc_lsb as usize + 1)?;
        }
    }
    out.temporal_mvp = bits.flag()?;
    out.strong_intra_smoothing = bits.flag()?;
    let mut vui = Vui {
        matrix: 2,
        full: false,
    };
    if bits.flag()? {
        // The shape of the pixels, and what a television cuts off.
        if bits.flag()? && bits.bits(8)? == 255 {
            bits.skip(32)?;
        }
        if bits.flag()? {
            bits.bit()?;
        }
        if bits.flag()? {
            bits.bits(3)?;
            vui.full = bits.flag()?;
            if bits.flag()? {
                bits.bits(16)?;
                vui.matrix = bits.bits(8)? as u16;
            }
        }
    }
    Some(vui)
}

/// Sets of other pictures that one may refer to.
fn skip_sets(bits: &mut Bits, count: u32) -> Option<()> {
    let mut before = 0;
    for i in 0..count.min(64) {
        if i > 0 && bits.flag()? {
            bits.bit()?;
            bits.number()?;
            let mut now = 0;
            for _ in 0..=before {
                let used = bits.flag()?;
                if used || bits.flag()? {
                    now += 1;
                }
            }
            before = now;
        } else {
            let (negative, positive) = (bits.number()?, bits.number()?);
            if negative > 16 || positive > 16 {
                return None;
            }
            for _ in 0..negative + positive {
                bits.number()?;
                bits.bit()?;
            }
            before = negative + positive;
        }
    }
    Some(())
}

fn read_picture(data: &[u8], out: &mut Settings) -> Option<()> {
    let mut bits = Bits::new(data);
    bits.number()?;
    bits.number()?;
    out.dependent_slice_segments = bits.flag()?;
    out.output_flag_present = bits.flag()?;
    out.num_extra_slice_header_bits = bits.bits(3)?;
    out.sign_data_hiding = bits.flag()?;
    out.cabac_init_present = bits.flag()?;
    out.num_ref_idx = [bits.small(64)? + 1, bits.small(64)? + 1];
    out.init_qp = bits.signed()?.checked_add(26)?;
    out.constrained_intra_pred = bits.flag()?;
    out.transform_skip = bits.flag()?;
    if bits.flag()? {
        out.cu_qp_delta = Some(bits.number()?);
    }
    out.chroma_qp_offsets = [bits.signed()?, bits.signed()?];
    out.slice_chroma_qp_offsets_present = bits.flag()?;
    out.weighted_pred = bits.flag()?;
    out.weighted_bipred = bits.flag()?;
    out.transquant_bypass = bits.flag()?;
    let tiles = bits.flag()?;
    out.entropy_coding_sync = bits.flag()?;
    if tiles {
        let count = [bits.small(64)? + 1, bits.small(64)? + 1];
        if count[0] > 20 || count[1] > 22 {
            return None;
        }
        let uniform = bits.flag()?;
        let mut all = |count: u32| -> Option<Vec<u32>> {
            let count = if uniform { 0 } else { count - 1 };
            (0..count).map(|_| bits.number()).collect()
        };
        let (columns, rows) = (all(count[0])?, all(count[1])?);
        out.tiles = Some(Tiles {
            uniform,
            columns,
            rows,
            count,
            loop_filter: bits.flag()?,
        });
    }
    out.loop_filter_across_slices = bits.flag()?;
    if bits.flag()? {
        out.deblocking_override = bits.flag()?;
        out.deblocking_disabled = bits.flag()?;
        if !out.deblocking_disabled {
            out.deblocking_offsets = [bits.signed()?, bits.signed()?];
        }
    }
    if bits.flag()? {
        return None;
    }
    out.lists_modification_present = bits.flag()?;
    out.log2_parallel_merge_level = bits.small(64)? + 2;
    out.slice_header_extension = bits.flag()?;
    // More follows only for formats that were refused before.
    let more = bits.flag()?;
    (!more).then_some(())
}
