//! HEIC photos on the video decoder of the graphics card, spoken to directly through Direct3D.
//! The codecs of the store of Microsoft are not needed.

use super::{start, text, Decoder};
use crate::card::{that_draws, Card};
use crate::dxva;
use crate::heif::{Heif, Planes};
use crate::patient::{GaveUp, Places};
use crate::picture::Failure;
use std::ops::Range;
use std::sync::{Mutex, OnceLock, PoisonError};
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
            if matches!(why, GaveUp::Stuck | GaveUp::Crashed) {
                forget();
            }
            Err(Failure::NotNow("the graphics card does not answer"))
        }
    }
}

fn decode(file: &[u8]) -> Result<Planes, String> {
    let heif = Heif::read(file).ok_or("this kind of HEIC is only decoded by the processor")?;
    start()?;
    let side = |count: u32, tile: u32| (count * tile).next_multiple_of(2);
    let [stride, lines] = [
        side(heif.columns, heif.tile[0]),
        side(heif.rows, heif.tile[1]),
    ];
    if stride.max(lines) > MOST_SIDE {
        return Err("it is too large for the graphics card".into());
    }
    let mut data = vec![0; stride as usize * lines as usize * 3 / 2];
    // Rows of tiles of the first half. Those have an even number of pixels.
    let half = heif.rows.div_ceil(2);
    let cards = halves(half < heif.rows)?;
    let (light, both) = data.split_at_mut(stride as usize * lines as usize);
    let above = match cards.len() {
        1 => heif.rows,
        _ => half,
    };
    let bytes = light
        .len()
        .min((above * heif.tile[1]).next_multiple_of(2) as usize * stride as usize);
    let (first, second) = light.split_at_mut(bytes);
    let (first_both, second_both) = both.split_at_mut(bytes / 2);
    // SAFETY: all calls get valid values. Memory of the card is only used while it is mapped,
    // and no more of it than there is.
    let run = |card: &Decoder, rows, light, both| unsafe {
        decode_on(card, file, &heif, rows, [light, both])
    };
    std::thread::scope(|scope| {
        let other = cards.get(1).map(|card| {
            let (run, rows) = (&run, above..heif.rows);
            let helper = memories_faults::fall::helper();
            scope.spawn(move || {
                helper.run(|| {
                    start()?;
                    run(card, rows, second, second_both)
                })
            })
        });
        run(&cards[0], 0..above, first, first_both)?;
        let _waiting = memories_faults::fall::waiting();
        match other.map(|other| other.join()) {
            Some(Err(_)) => Err("one half of it".into()),
            Some(Ok(result)) => result,
            None => Ok(()),
        }
    })?;
    Ok(Planes {
        width: heif.width,
        height: heif.height,
        stride: stride as usize,
        lines: lines as usize,
        data,
        colors: heif.colors,
        turns: heif.turns,
    })
}

/// Each half of a photo has its own way to the card. A driver waits for each picture before it
/// takes the next one, so two at a time are done in half of the time or less.
static HALVES: Mutex<Halves> = Mutex::new((None, Vec::new()));

/// For the card that draws, if it is known.
type Halves = (Option<Card>, Vec<Decoder>);

fn halves(two: bool) -> Result<Vec<Decoder>, String> {
    let mut held = HALVES.lock().unwrap_or_else(PoisonError::into_inner);
    let draws = that_draws();
    // SAFETY: no conditions.
    let works = |own: &Decoder| unsafe { own.device.GetDeviceRemovedReason() }.is_ok();
    if held.0 != draws || !held.1.iter().all(works) {
        *held = (draws, Vec::new());
    }
    let count = 1 + two as usize;
    while held.1.len() < count {
        let new = Decoder::on(draws).or_else(|_| Decoder::on(None));
        held.1.push(new.map_err(text)?);
    }
    Ok(held.1[..count].to_vec())
}

/// They do not answer any more. As [`Decoder::forget`].
fn forget() {
    if let Ok(mut held) = HALVES.try_lock() {
        std::mem::forget(std::mem::take(&mut *held));
    }
}

/// How a step failed, so that the log helps with cards that nobody has tried.
fn at(step: &'static str) -> impl Fn(windows::core::Error) -> String {
    move |error| format!("{step}: {}", text(error))
}

/// Decodes some rows of tiles, and writes the brightness and both colors of them.
unsafe fn decode_on(
    card: &Decoder,
    file: &[u8],
    heif: &Heif,
    rows: Range<u32>,
    out: [&mut [u8]; 2],
) -> Result<(), String> {
    let tiles =
        &heif.tiles[(rows.start * heif.columns) as usize..(rows.end * heif.columns) as usize];
    let whole = [
        heif.columns * heif.tile[0],
        rows.len() as u32 * heif.tile[1],
    ];
    let whole = whole.map(|side| side.next_multiple_of(2));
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

        let count = tiles.len().min(SURFACES);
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
        let photo = texture(whole, 1, true).map_err(at("memory for the photo"))?;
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
        for (number, slices) in tiles.iter().enumerate() {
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
                &photo,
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
            .Map(&photo, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .map_err(at("reading the photo"))?;
        let (stride, lines) = (whole[0] as usize, whole[1] as usize);
        let [light, both] = out;
        let out = light.chunks_exact_mut(stride).take(lines);
        let out = out.chain(both.chunks_exact_mut(stride).take(lines / 2));
        for (line, out) in out.enumerate() {
            let from = mapped
                .pData
                .cast::<u8>()
                .add(line * mapped.RowPitch as usize);
            out.copy_from_slice(std::slice::from_raw_parts(from, stride));
        }
        context.Unmap(&photo, 0);
        Ok(())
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
