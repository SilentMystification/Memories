//! HEIC photos on the video decoder of the graphics card, spoken to directly through Direct3D.
//! The codecs of the store of Microsoft are not needed.

use super::{start, text, Decoder};
use crate::dxva;
use crate::heif::{Heif, Planes};
use crate::patient::{GaveUp, Places};
use crate::picture::Failure;
use std::sync::OnceLock;
use std::time::Duration;
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Texture2D, ID3D11VideoContext, ID3D11VideoDecoder, ID3D11VideoDecoderOutputView,
    ID3D11VideoDevice, D3D11_BIND_DECODER, D3D11_BOX, D3D11_CPU_ACCESS_READ,
    D3D11_DECODER_PROFILE_HEVC_VLD_MAIN, D3D11_MAPPED_SUBRESOURCE, D3D11_MAP_READ,
    D3D11_TEX2D_VDOV, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
    D3D11_VDOV_DIMENSION_TEXTURE2D, D3D11_VIDEO_DECODER_BUFFER_BITSTREAM,
    D3D11_VIDEO_DECODER_BUFFER_DESC, D3D11_VIDEO_DECODER_BUFFER_INVERSE_QUANTIZATION_MATRIX,
    D3D11_VIDEO_DECODER_BUFFER_PICTURE_PARAMETERS, D3D11_VIDEO_DECODER_BUFFER_SLICE_CONTROL,
    D3D11_VIDEO_DECODER_BUFFER_TYPE, D3D11_VIDEO_DECODER_CONFIG, D3D11_VIDEO_DECODER_DESC,
    D3D11_VIDEO_DECODER_OUTPUT_VIEW_DESC, D3D11_VIDEO_DECODER_OUTPUT_VIEW_DESC_0,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_SAMPLE_DESC};

const MOST_TIME: Duration = Duration::from_secs(10);
/// Pictures that the card works on beside each other.
const SURFACES: usize = 8;
/// Longest side of what the card can hold.
const MOST_SIDE: u32 = 16_384;
/// A card that is busy is asked so often, with a millisecond between.
const TRIES: u32 = 500;

/// See [`crate::still`].
pub fn still(file: Vec<u8>, stop: &dyn Fn() -> bool) -> Result<Planes, Failure> {
    static PLACES: OnceLock<Places<1>> = OnceLock::new();
    let places = PLACES.get_or_init(|| Places::new([1]));
    match places.run(&[0], MOST_TIME, stop, move |_| decode(&file)) {
        Ok((_, made)) => made.map_err(Failure::Cannot),
        Err((_, GaveUp::Stopped)) => Err(Failure::NotNow("it is not wanted any more")),
        Err((_, why)) => {
            if why == GaveUp::Stuck {
                Decoder::forget();
            }
            Err(Failure::NotNow("the graphics card does not answer"))
        }
    }
}

fn decode(file: &[u8]) -> Result<Planes, String> {
    let heif = Heif::read(file).ok_or("this kind of HEIC is only decoded by the processor")?;
    start()?;
    let card = Decoder::shared()?;
    // SAFETY: all calls get valid values. Memory of the card is only used while it is mapped,
    // and no more of it than there is.
    unsafe { decode_on(&card, file, &heif) }
}

/// How a step failed, so that the log helps with cards that nobody has tried.
fn at(step: &'static str) -> impl Fn(windows::core::Error) -> String {
    move |error| format!("{step}: {}", text(error))
}

unsafe fn decode_on(card: &Decoder, file: &[u8], heif: &Heif) -> Result<Planes, String> {
    let whole = [heif.columns * heif.tile[0], heif.rows * heif.tile[1]];
    let whole = whole.map(|side| side.next_multiple_of(2));
    if whole.iter().any(|side| *side > MOST_SIDE) {
        return Err("it is too large for the graphics card".into());
    }
    // SAFETY: as the function that calls this.
    unsafe {
        let device = &card.device;
        let video: ID3D11VideoDevice = device.cast().map_err(at("video device"))?;
        let context = device.GetImmediateContext().map_err(at("context"))?;
        let talk: ID3D11VideoContext = context.cast().map_err(at("video context"))?;
        let profile = D3D11_DECODER_PROFILE_HEVC_VLD_MAIN;
        let known = video.CheckVideoDecoderFormat(&profile, DXGI_FORMAT_NV12);
        if !known.map_err(at("H.265"))?.as_bool() {
            return Err("the graphics card does not know H.265".into());
        }
        let [width, height] = heif.settings.coded;
        let about = D3D11_VIDEO_DECODER_DESC {
            Guid: profile,
            SampleWidth: width,
            SampleHeight: height,
            OutputFormat: DXGI_FORMAT_NV12,
        };
        let count = video.GetVideoDecoderConfigCount(&about);
        let mut config = None;
        for i in 0..count.map_err(at("kinds of decoders"))? {
            let mut one = D3D11_VIDEO_DECODER_CONFIG::default();
            let known = video.GetVideoDecoderConfig(&about, i, &mut one).is_ok();
            // With short tables of slices, as all have it.
            if known && one.ConfigBitstreamRaw == 1 {
                config = config.or(Some(one));
            }
        }
        let config = config.ok_or("the graphics card has no usual decoder")?;

        let count = heif.tiles.len().min(SURFACES);
        let texture = |[width, height]: [u32; 2], count: usize, read: bool| {
            let about = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: count as u32,
                Format: DXGI_FORMAT_NV12,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: if read {
                    D3D11_USAGE_STAGING
                } else {
                    D3D11_USAGE_DEFAULT
                },
                BindFlags: if read { 0 } else { D3D11_BIND_DECODER.0 as u32 },
                CPUAccessFlags: if read {
                    D3D11_CPU_ACCESS_READ.0 as u32
                } else {
                    0
                },
                MiscFlags: 0,
            };
            let mut made: Option<ID3D11Texture2D> = None;
            device.CreateTexture2D(&about, None, Some(&mut made))?;
            made.ok_or_else(windows::core::Error::empty)
        };
        // Decoders write in blocks of this size.
        let rounded = [width, height].map(|side| side.next_multiple_of(128));
        let surfaces = texture(rounded, count, false).map_err(at("surfaces"))?;
        let out = texture(whole, 1, true).map_err(at("memory for the photo"))?;
        let mut views = Vec::with_capacity(count);
        for i in 0..count as u32 {
            let about = D3D11_VIDEO_DECODER_OUTPUT_VIEW_DESC {
                DecodeProfile: profile,
                ViewDimension: D3D11_VDOV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_DECODER_OUTPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VDOV { ArraySlice: i },
                },
            };
            let mut view: Option<ID3D11VideoDecoderOutputView> = None;
            video
                .CreateVideoDecoderOutputView(&surfaces, &about, Some(&mut view))
                .map_err(at("views"))?;
            views.push(view.ok_or("there is no view")?);
        }
        let decoder = video.CreateVideoDecoder(&about, &config);
        let decoder: ID3D11VideoDecoder = decoder.map_err(at("decoder"))?;

        let weights = heif.settings.scaling_list_enabled.then(dxva::weights);
        for (number, slices) in heif.tiles.iter().enumerate() {
            let surface = number % count;
            begin(&talk, &decoder, &views[surface])?;
            let kind = file[slices[0].start] >> 1 & 63;
            let picture = dxva::picture(&heif.settings, kind, surface as u8);
            let parts = slices.iter().map(|at| &file[at.clone()]);
            let (data, table) =
                dxva::slices(parts, usize::MAX).ok_or("a picture in it is empty")?;
            let mut buffers = vec![(D3D11_VIDEO_DECODER_BUFFER_PICTURE_PARAMETERS, &picture)];
            if let Some(weights) = &weights {
                let kind = D3D11_VIDEO_DECODER_BUFFER_INVERSE_QUANTIZATION_MATRIX;
                buffers.push((kind, weights));
            }
            buffers.push((D3D11_VIDEO_DECODER_BUFFER_BITSTREAM, &data));
            buffers.push((D3D11_VIDEO_DECODER_BUFFER_SLICE_CONTROL, &table));
            let given = buffers
                .iter()
                .map(|(kind, data)| give(&talk, &decoder, *kind, data));
            let given = given.collect::<Result<Vec<_>, String>>();
            let sent = given.and_then(|given| {
                let sent = talk.SubmitDecoderBuffers(&decoder, &given);
                sent.map_err(at("a picture"))
            });
            // It has to end in any case.
            let ended = talk.DecoderEndFrame(&decoder);
            sent?;
            ended.map_err(at("the end of a picture"))?;
            let [column, row] = [number as u32 % heif.columns, number as u32 / heif.columns];
            let shown = D3D11_BOX {
                left: 0,
                top: 0,
                front: 0,
                right: heif.tile[0].next_multiple_of(2),
                bottom: heif.tile[1].next_multiple_of(2),
                back: 1,
            };
            let [x, y] = [column * heif.tile[0], row * heif.tile[1]];
            context.CopySubresourceRegion(
                &out,
                0,
                x,
                y,
                0,
                &surfaces,
                surface as u32,
                Some(&shown),
            );
        }

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        context
            .Map(&out, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .map_err(at("reading the photo"))?;
        let (stride, lines) = (whole[0] as usize, whole[1] as usize);
        let mut data = Vec::with_capacity(stride * lines * 3 / 2);
        for line in 0..lines * 3 / 2 {
            let from = mapped
                .pData
                .cast::<u8>()
                .add(line * mapped.RowPitch as usize);
            data.extend_from_slice(std::slice::from_raw_parts(from, stride));
        }
        context.Unmap(&out, 0);
        Ok(Planes {
            width: heif.width,
            height: heif.height,
            stride,
            lines,
            data,
            colors: heif.colors,
            turns: heif.turns,
        })
    }
}

unsafe fn begin(
    talk: &ID3D11VideoContext,
    decoder: &ID3D11VideoDecoder,
    view: &ID3D11VideoDecoderOutputView,
) -> Result<(), String> {
    let mut last = String::new();
    for _ in 0..TRIES {
        // SAFETY: as the function that calls this.
        match unsafe { talk.DecoderBeginFrame(decoder, view, 0, None) } {
            Ok(()) => return Ok(()),
            // It still works on others.
            Err(error) => last = at("the beginning of a picture")(error),
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    Err(last)
}

/// Copies something to the card, and says where it is.
unsafe fn give(
    talk: &ID3D11VideoContext,
    decoder: &ID3D11VideoDecoder,
    kind: D3D11_VIDEO_DECODER_BUFFER_TYPE,
    data: &[u8],
) -> Result<D3D11_VIDEO_DECODER_BUFFER_DESC, String> {
    let (mut room, mut place) = (0, std::ptr::null_mut());
    // SAFETY: as the function that calls this. No more is written than there is room for.
    unsafe {
        talk.GetDecoderBuffer(decoder, kind, &mut room, &mut place)
            .map_err(at("memory of the decoder"))?;
        let fits = data.len() <= room as usize && !place.is_null();
        if fits {
            std::ptr::copy_nonoverlapping(data.as_ptr(), place.cast(), data.len());
        }
        talk.ReleaseDecoderBuffer(decoder, kind)
            .map_err(at("memory of the decoder"))?;
        if !fits {
            return Err("a picture in it is too large for the graphics card".into());
        }
    }
    Ok(D3D11_VIDEO_DECODER_BUFFER_DESC {
        BufferType: kind,
        DataSize: data.len() as u32,
        ..Default::default()
    })
}
