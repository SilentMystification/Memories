//! Settings of H.265 pictures in the form that Direct3D wants to have them: the structures
//! `DXVA_PicParams_HEVC`, `DXVA_Qmatrix_HEVC` and `DXVA_Slice_HEVC_Short`, byte by byte and
//! without gaps. Only for pictures that stand alone.

use crate::h265::Settings;

/// Puts numbers into single bits, the lowest first.
fn flags(all: &[(u32, u32)]) -> u32 {
    let (value, used) = all.iter().fold((0, 0), |(value, at), (own, bits)| {
        (value | (own & ((1 << bits) - 1)) << at, at + bits)
    });
    debug_assert!(used <= 32);
    value
}

/// `kind` is that of its slices, by the number of the standard, and `surface` where it goes.
pub fn picture(own: &Settings, kind: u8, surface: u8) -> Vec<u8> {
    let bit = |on: bool| (on as u32, 1);
    let mut out = Vec::with_capacity(232);
    let least = 1 << own.log2_min_cb;
    for side in own.coded {
        out.extend((side.div_ceil(least) as u16).to_le_bytes());
    }
    // Colors for every other pixel, and 8 bits.
    let format = flags(&[
        (1, 2),
        (0, 1),
        (0, 3),
        (0, 3),
        (own.log2_max_poc_lsb.saturating_sub(4), 4),
    ]);
    out.extend((format as u16).to_le_bytes());
    out.push(surface);
    out.extend(
        [
            own.max_dec_pic_buffering.saturating_sub(1),
            own.log2_min_cb - 3,
            own.log2_diff_max_min_cb,
            own.log2_min_tb - 2,
            own.log2_diff_max_min_tb,
            own.max_transform_hierarchy_depth_inter,
            own.max_transform_hierarchy_depth_intra,
            own.num_short_term_ref_pic_sets,
            own.num_long_term_ref_pics,
            own.num_ref_idx[0] - 1,
            own.num_ref_idx[1] - 1,
            (own.init_qp - 26) as u32,
            0,
        ]
        .map(|v| v as u8),
    );
    // Of other pictures, and reserved.
    out.extend([0; 4]);
    let pcm = own.pcm.unwrap_or(crate::h265::Pcm {
        bits: [1; 2],
        log2_min_cb: 3,
        ..Default::default()
    });
    let tools = flags(&[
        bit(own.scaling_list_enabled),
        bit(own.amp),
        bit(own.sao),
        bit(own.pcm.is_some()),
        (pcm.bits[0] - 1, 4),
        (pcm.bits[1] - 1, 4),
        (pcm.log2_min_cb - 3, 2),
        (pcm.log2_diff_max_min_cb, 2),
        bit(pcm.loop_filter_disabled),
        bit(own.long_term_ref_pics),
        bit(own.temporal_mvp),
        bit(own.strong_intra_smoothing),
        bit(own.dependent_slice_segments),
        bit(own.output_flag_present),
        (own.num_extra_slice_header_bits, 3),
        bit(own.sign_data_hiding),
        bit(own.cabac_init_present),
    ]);
    out.extend(tools.to_le_bytes());
    let tiles = own.tiles.as_ref();
    let more = flags(&[
        bit(own.constrained_intra_pred),
        bit(own.transform_skip),
        bit(own.cu_qp_delta.is_some()),
        bit(own.slice_chroma_qp_offsets_present),
        bit(own.weighted_pred),
        bit(own.weighted_bipred),
        bit(own.transquant_bypass),
        bit(tiles.is_some()),
        bit(own.entropy_coding_sync),
        bit(tiles.is_some_and(|tiles| tiles.uniform)),
        bit(tiles.is_some_and(|tiles| tiles.loop_filter)),
        bit(own.loop_filter_across_slices),
        bit(own.deblocking_override),
        bit(own.deblocking_disabled),
        bit(own.lists_modification_present),
        bit(own.slice_header_extension),
        // A picture that one can begin with, one that forgets all others, and one that
        // stands alone.
        bit(true),
        bit(matches!(kind, 19 | 20)),
        bit(true),
    ]);
    out.extend(more.to_le_bytes());
    out.extend(own.chroma_qp_offsets.map(|v| v as i8 as u8));
    let count = tiles.map_or([1; 2], |tiles| tiles.count);
    out.extend(count.map(|v| (v - 1) as u8));
    let sizes = [
        (tiles.map(|tiles| &tiles.columns), 19),
        (tiles.map(|tiles| &tiles.rows), 21),
    ];
    for (sizes, room) in sizes {
        let sizes = sizes.into_iter().flatten().copied();
        let sizes = sizes.chain(std::iter::repeat(0)).take(room);
        out.extend(sizes.flat_map(|v| (v as u16).to_le_bytes()));
    }
    out.push(own.cu_qp_delta.unwrap_or(0) as u8);
    out.extend(own.deblocking_offsets.map(|v| v as i8 as u8));
    out.push((own.log2_parallel_merge_level - 2) as u8);
    // Its own number, and no others.
    out.extend([0; 4]);
    out.extend([0xFF; 15]);
    out.push(0);
    out.extend([0; 60]);
    out.extend([0xFF; 24]);
    out.extend([0; 4]);
    // Any number but 0.
    out.extend((surface as u32 + 1).to_le_bytes());
    out
}

/// In the order in which they are stored: diagonal by diagonal.
const INTRA: [u8; 64] = [
    16, 16, 16, 16, 16, 16, 16, 16, 16, 16, 17, 16, 17, 16, 17, 18, 17, 18, 18, 17, 18, 21, 19, 20,
    21, 20, 19, 21, 24, 22, 22, 24, 24, 22, 22, 24, 25, 25, 27, 30, 27, 25, 25, 29, 31, 35, 35, 31,
    29, 36, 41, 44, 41, 36, 47, 54, 54, 47, 65, 70, 65, 88, 88, 115,
];
const INTER: [u8; 64] = [
    16, 16, 16, 16, 16, 16, 16, 16, 16, 16, 17, 17, 17, 17, 17, 18, 18, 18, 18, 18, 18, 20, 20, 20,
    20, 20, 20, 20, 24, 24, 24, 24, 24, 24, 24, 24, 25, 25, 25, 25, 25, 25, 25, 28, 28, 28, 28, 28,
    28, 33, 33, 33, 33, 33, 41, 41, 41, 41, 54, 54, 54, 71, 71, 91,
];

/// The weights of the standard, for pictures that use weights without own ones.
pub fn weights() -> Vec<u8> {
    let mut out = vec![16; 6 * 16];
    let six = [INTRA, INTRA, INTRA, INTER, INTER, INTER];
    out.extend(six.iter().flatten());
    out.extend(six.iter().flatten());
    out.extend([INTRA, INTER].iter().flatten());
    out.extend([16; 8]);
    out
}

/// The data of a picture, and where each slice is in it. It has room for `room` bytes.
pub fn slices<'a>(
    parts: impl Iterator<Item = &'a [u8]>,
    room: usize,
) -> Option<(Vec<u8>, Vec<u8>)> {
    let mut data = Vec::new();
    let mut table: Vec<[u32; 2]> = Vec::new();
    for part in parts {
        let start = data.len();
        data.extend([0, 0, 1]);
        data.extend(part);
        table.push([start as u32, (data.len() - start) as u32]);
    }
    // In whole blocks, and the rest belongs to the last one.
    let whole = data.len().next_multiple_of(128);
    if whole > room {
        return None;
    }
    table.last_mut()?[1] += (whole - data.len()) as u32;
    data.resize(whole, 0);
    let table = table.into_iter().flat_map(|[start, length]| {
        let mut entry = [0; 10];
        entry[..4].copy_from_slice(&start.to_le_bytes());
        entry[4..8].copy_from_slice(&length.to_le_bytes());
        entry
    });
    Some((data, table.collect()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::h265::{Pcm, Tiles};

    /// What the compiler makes of the structure of Microsoft with the same values, from
    /// `dxva.h`.
    const EXPECTED: &str = "50003c000108050200030003010200000102fd00000000007d96490384ad0700fa060201030002010000000000000000000000000000000000000000000000000000000000000000000009000000000000000000000000000000000000000000000000000000000000000000000000000000000001fe040300000000ffffffffffffffffffffffffffffff00000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000ffffffffffffffffffffffffffffffffffffffffffffffff0000000006000000";

    #[test]
    fn settings_have_the_form_of_direct3d() {
        let own = Settings {
            coded: [640, 480],
            log2_max_poc_lsb: 8,
            max_dec_pic_buffering: 3,
            log2_min_cb: 3,
            log2_diff_max_min_cb: 3,
            log2_min_tb: 2,
            log2_diff_max_min_tb: 3,
            max_transform_hierarchy_depth_inter: 1,
            max_transform_hierarchy_depth_intra: 2,
            num_ref_idx: [2, 3],
            init_qp: 23,
            scaling_list_enabled: true,
            sao: true,
            pcm: Some(Pcm {
                bits: [8, 7],
                log2_min_cb: 4,
                log2_diff_max_min_cb: 2,
                loop_filter_disabled: true,
            }),
            strong_intra_smoothing: true,
            num_extra_slice_header_bits: 5,
            sign_data_hiding: true,
            cu_qp_delta: Some(1),
            tiles: Some(Tiles {
                uniform: false,
                columns: vec![3, 258],
                rows: vec![9],
                count: [3, 2],
                loop_filter: true,
            }),
            entropy_coding_sync: true,
            loop_filter_across_slices: true,
            deblocking_disabled: true,
            slice_header_extension: true,
            chroma_qp_offsets: [-6, 6],
            deblocking_offsets: [-2, 4],
            log2_parallel_merge_level: 5,
            ..Default::default()
        };
        let made: String = picture(&own, 19, 5)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(made, EXPECTED);
        assert_eq!(weights().len(), 1000);
    }

    #[test]
    fn slices_begin_with_a_mark_and_end_in_whole_blocks() {
        let (data, table) = slices([&[5u8; 10][..], &[6; 200]].into_iter(), 1000).unwrap();
        assert_eq!(data.len(), 256);
        assert_eq!(
            (&data[..4], &data[13..17]),
            (&[0, 0, 1, 5][..], &[0, 0, 1, 6][..])
        );
        let number = |at: usize| u32::from_le_bytes(table[at..at + 4].try_into().unwrap());
        assert_eq!(
            [number(0), number(4), number(10), number(14)],
            [0, 13, 13, 243]
        );
        assert_eq!(table.len(), 20);
        assert!(
            slices([&[6; 200][..]].into_iter(), 200).is_none(),
            "no room"
        );
    }
}
