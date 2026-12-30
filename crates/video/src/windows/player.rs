//! Plays a video with the media engine of Media Foundation, which also plays the sound and
//! keeps both together. Pictures are decoded by the GPU where it can.

use super::stream::stream;
use super::{open, start, text, Texture};
use crate::card::{that_draws, Card, OnCard, Shared};
use crate::jumps::{Jumps, Now, Step};
use crate::mts::{Hidden, Without};
use crate::player::{Ask, Frame, Next, Stage};
use crate::sound::Wav;
use crate::source::Source;
use crate::{Picture, WITHOUT_DOLBY};
use memories_log::{debug, info, warn};
use std::fs::File;
use std::path::Path;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::{implement, Interface, Result, BSTR, PCWSTR};
use windows::Win32::Foundation::{E_FAIL, HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_DRIVER_TYPE_WARP,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Multithread, ID3D11Query,
    ID3D11Texture2D, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_MAPPED_SUBRESOURCE,
    D3D11_MAP_READ, D3D11_QUERY_DESC, D3D11_QUERY_EVENT, D3D11_RESOURCE_MISC_SHARED,
    D3D11_RESOURCE_MISC_SHARED_NTHANDLE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, IDXGIAdapter, IDXGIFactory1, IDXGIResource1, DXGI_SHARED_RESOURCE_READ,
    DXGI_SHARED_RESOURCE_WRITE,
};
use windows::Win32::Media::MediaFoundation::{
    CLSID_MFMediaEngineClassFactory, IMFAttributes, IMFByteStream, IMFDXGIDeviceManager,
    IMFMediaEngine, IMFMediaEngineClassFactory, IMFMediaEngineEx, IMFMediaEngineNotify,
    IMFMediaEngineNotify_Impl, MFCreateAttributes, MFCreateDXGIDeviceManager,
    MF_MEDIA_ENGINE_AUDIOONLY, MF_MEDIA_ENGINE_CALLBACK, MF_MEDIA_ENGINE_DXGI_MANAGER,
    MF_MEDIA_ENGINE_EVENT_ENDED, MF_MEDIA_ENGINE_EVENT_ERROR,
    MF_MEDIA_ENGINE_EVENT_FIRSTFRAMEREADY, MF_MEDIA_ENGINE_EVENT_LOADEDDATA,
    MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA, MF_MEDIA_ENGINE_EVENT_SEEKED,
    MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};

/// Between two looks for a new picture while it plays, and while it stands still.
const PLAYING: Duration = Duration::from_millis(4);
const STILL: Duration = Duration::from_millis(30);
/// Longest side of pictures before anybody has said what is shown.
const USUAL: u32 = 1920;
const MOST_SIDE: u32 = 16_384;
const BLACK_TRIES: u32 = 15;
/// How far our sound may be from the pictures, in seconds, and how long after it was put right
/// it is left alone, because a jump takes a moment.
const APART: f64 = 0.15;
const SETTLES: Duration = Duration::from_secs(1);
/// The most that our sound is sent ahead of the pictures, in seconds.
const MOST_AHEAD: f64 = 2.0;

/// Passes news of the engine, which come on threads of its own.
#[implement(IMFMediaEngineNotify)]
struct News(Sender<u32>);

impl IMFMediaEngineNotify_Impl for News_Impl {
    fn EventNotify(&self, event: u32, _: usize, _: u32) -> Result<()> {
        let _ = self.0.send(event);
        Ok(())
    }
}

struct Device {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    manager: IMFDXGIDeviceManager,
}

impl Device {
    fn new(kind: D3D_DRIVER_TYPE, card: Option<Card>) -> Result<Self> {
        let adapter = card.map(adapter).transpose()?;
        let kind = if adapter.is_some() {
            D3D_DRIVER_TYPE_UNKNOWN
        } else {
            kind
        };
        let (mut device, mut context) = (None, None);
        // The one that only uses the processor has no decoder, and on many systems it cannot be
        // made at all if one is asked for. Media Foundation decodes without it then.
        let flags = match kind == D3D_DRIVER_TYPE_WARP || card == Some(SOFTWARE) {
            true => D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            false => D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
        };
        // SAFETY: all pointers are valid for the calls.
        unsafe {
            D3D11CreateDevice(
                adapter.as_ref(),
                kind,
                HMODULE::default(),
                flags,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device: ID3D11Device = device.ok_or_else(windows::core::Error::empty)?;
            let context: ID3D11DeviceContext = context.ok_or_else(windows::core::Error::empty)?;
            // The engine uses it on its own threads.
            let _ = device
                .cast::<ID3D11Multithread>()?
                .SetMultithreadProtected(true);
            let (mut token, mut manager) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager: IMFDXGIDeviceManager = manager.ok_or_else(windows::core::Error::empty)?;
            manager.ResetDevice(&device, token)?;
            Ok(Self {
                device,
                context,
                manager,
            })
        }
    }

    /// A texture that other systems can open on the same card.
    fn shared(&self, size: [u32; 2]) -> Result<Arc<Shared>> {
        let texture = self.texture(size, Kind::Shared)?;
        let access = DXGI_SHARED_RESOURCE_READ.0 | DXGI_SHARED_RESOURCE_WRITE.0;
        // SAFETY: no conditions. Whoever gets the handle closes it.
        let handle = unsafe {
            texture
                .cast::<IDXGIResource1>()?
                .CreateSharedHandle(None, access, PCWSTR::null())
        }?;
        Ok(Shared::new(size, handle.0 as isize, Texture(texture)))
    }

    fn texture(&self, [width, height]: [u32; 2], kind: Kind) -> Result<ID3D11Texture2D> {
        let staging = kind == Kind::Read;
        let about = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: match staging {
                true => D3D11_USAGE_STAGING,
                false => D3D11_USAGE_DEFAULT,
            },
            BindFlags: match staging {
                true => 0,
                false => (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            },
            CPUAccessFlags: match staging {
                true => D3D11_CPU_ACCESS_READ.0 as u32,
                false => 0,
            },
            MiscFlags: match kind {
                Kind::Shared => {
                    (D3D11_RESOURCE_MISC_SHARED.0 | D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0) as u32
                }
                _ => 0,
            },
        };
        let mut out = None;
        // SAFETY: all pointers are valid for the call.
        unsafe { self.device.CreateTexture2D(&about, None, Some(&mut out)) }?;
        out.ok_or_else(windows::core::Error::empty)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Drawn,
    /// By the processor.
    Read,
    /// Others can open it.
    Shared,
}

/// Where pictures are copied to, and from there to whoever shows them.
struct Target {
    size: [u32; 2],
    drawn: ID3D11Texture2D,
    way: Way,
}

enum Way {
    /// To the memory of the processor.
    Pixels(ID3D11Texture2D),
    /// Stays on the card. In turn, because the last ones are still drawn.
    OnCard(Vec<Arc<Shared>>, ID3D11Query),
}

/// Textures that are in use at the same time: one is drawn, one is about to be, and one is
/// written. One more, because the card is late sometimes.
const IN_TURN: usize = 4;
/// Longer than the card ever needs for a copy.
const COPYING: Duration = Duration::from_millis(200);

impl Target {
    fn new(device: &Device, size: [u32; 2], on_card: bool) -> Result<Self> {
        let way = match on_card {
            true => {
                let about = D3D11_QUERY_DESC {
                    Query: D3D11_QUERY_EVENT,
                    MiscFlags: 0,
                };
                let mut query = None;
                // SAFETY: all pointers are valid for the call.
                unsafe { device.device.CreateQuery(&about, Some(&mut query)) }?;
                let query = query.ok_or_else(windows::core::Error::empty)?;
                let shared = (0..IN_TURN).map(|_| device.shared(size));
                Way::OnCard(shared.collect::<Result<_>>()?, query)
            }
            false => Way::Pixels(device.texture(size, Kind::Read)?),
        };
        Ok(Self {
            size,
            drawn: device.texture(size, Kind::Drawn)?,
            way,
        })
    }

    /// `None` if all textures are still in use. The next picture will do.
    fn take(&self, device: &Device, engine: &IMFMediaEngine) -> Result<Option<Frame>> {
        match &self.way {
            Way::Pixels(read) => Ok(Some(Frame::Pixels(self.read(device, engine, read)?))),
            Way::OnCard(shared, query) => {
                let Some(free) = shared.iter().find_map(OnCard::take) else {
                    return Ok(None);
                };
                self.keep(device, engine, &free, query)?;
                Ok(Some(Frame::OnCard(free)))
            }
        }
    }

    fn all(&self) -> RECT {
        RECT {
            left: 0,
            top: 0,
            right: self.size[0] as i32,
            bottom: self.size[1] as i32,
        }
    }

    /// Copies the picture on the card, and waits until it is there.
    fn keep(
        &self,
        device: &Device,
        engine: &IMFMediaEngine,
        to: &Shared,
        query: &ID3D11Query,
    ) -> Result<()> {
        // SAFETY: the textures have the same size, and nobody else uses `to` now.
        unsafe {
            engine.TransferVideoFrame(&self.drawn, None, &self.all(), None)?;
            device.context.CopyResource(&to.texture.0, &self.drawn);
            device.context.End(query);
            device.context.Flush();
            let start = Instant::now();
            let mut done = windows::core::BOOL(0);
            let size = size_of_val(&done) as u32;
            while !done.as_bool() {
                // Says nothing about it as long as it is not done.
                let at = (&raw mut done).cast();
                device.context.GetData(query, Some(at), size, 0)?;
                if start.elapsed() > COPYING {
                    return Err(windows::core::Error::new(
                        E_FAIL,
                        "the graphics card is stuck",
                    ));
                }
                if !done.as_bool() {
                    std::thread::sleep(Duration::from_micros(300));
                }
            }
        }
        Ok(())
    }

    fn read(
        &self,
        device: &Device,
        engine: &IMFMediaEngine,
        read: &ID3D11Texture2D,
    ) -> Result<Picture> {
        let [width, height] = self.size;
        let all = self.all();
        let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
        // SAFETY: the textures have this size, and the memory is only read while it is
        // mapped, row by row with the distance that the system tells.
        unsafe {
            engine.TransferVideoFrame(&self.drawn, None, &all, None)?;
            device.context.CopyResource(read, &self.drawn);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            device
                .context
                .Map(read, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            for y in 0..height as usize {
                let row = mapped
                    .pData
                    .cast::<u8>()
                    .add(y * mapped.RowPitch as usize)
                    .cast_const();
                let row = std::slice::from_raw_parts(row, width as usize * 4);
                let pixels = row.as_chunks::<4>().0.iter();
                rgba.extend(pixels.flat_map(|&[b, g, r, _]| [r, g, b, 255]));
            }
            device.context.Unmap(read, 0);
        }
        Ok(Picture {
            width,
            height,
            rgba,
        })
    }
}

/// The engine has to be told that it ends, whatever happens.
struct Engine(IMFMediaEngine);

impl Drop for Engine {
    fn drop(&mut self) {
        // SAFETY: no conditions.
        let _ = unsafe { self.0.Shutdown() };
    }
}

impl Engine {
    /// `hidden` is left out of the file.
    fn new(
        device: &Device,
        path: &Path,
        hidden: Option<&Hidden>,
    ) -> std::result::Result<(Self, Receiver<u32>), String> {
        let (news, events) = channel();
        let file = match hidden {
            None => open(path)?,
            Some(hidden) => {
                let file = File::open(path).map_err(|error| error.to_string())?;
                let length = file.metadata().map_err(|error| error.to_string())?.len();
                stream(Box::new(Without::new(file, hidden.clone())), length)?
            }
        };
        // The name only tells what kind of file it is.
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let engine = Self::of(Some(device), &file, &name, news).map_err(text)?;
        Ok((engine, events))
    }

    /// Without a device it plays only sound.
    fn of(
        device: Option<&Device>,
        file: &IMFByteStream,
        name: &str,
        news: Sender<u32>,
    ) -> Result<Self> {
        // SAFETY: all calls get valid values, which the engine keeps by itself.
        unsafe {
            let factory: IMFMediaEngineClassFactory =
                CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
            let mut attributes = None;
            MFCreateAttributes(&mut attributes, 3)?;
            let attributes: IMFAttributes = attributes.ok_or_else(windows::core::Error::empty)?;
            let notify: IMFMediaEngineNotify = News(news).into();
            attributes.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &notify)?;
            let mut flags = MF_MEDIA_ENGINE_AUDIOONLY.0 as u32;
            if let Some(device) = device {
                flags = 0;
                attributes.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &device.manager)?;
                let format = DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32;
                attributes.SetUINT32(&MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT, format)?;
            }
            let engine = Self(factory.CreateInstance(flags, &attributes)?);
            let more: IMFMediaEngineEx = engine.0.cast()?;
            more.SetSourceFromByteStream(file, &BSTR::from(name))?;
            Ok(engine)
        }
    }

    /// Why it cannot go on.
    fn error(&self) -> String {
        // SAFETY: no conditions.
        let error = unsafe { self.0.GetError().map(|error| error.GetExtendedErrorCode()) };
        match error {
            Ok(Err(error)) => text(error),
            _ => "Windows cannot play this kind of video".into(),
        }
    }
}

/// The sound that we decode ourselves, played beside the pictures, which have none then.
/// What happens to the one is done to the other.
struct OurSound {
    engine: Engine,
    events: Receiver<u32>,
    failed: bool,
    put_right: Instant,
    /// Seconds that it lands behind where it is sent, as far as that is known.
    late: f64,
}

/// What `late` is, after a jump has left the sound this far from the pictures.
fn lateness(late: f64, apart: f64) -> f64 {
    (late - apart).clamp(0.0, MOST_AHEAD)
}

impl OurSound {
    /// `None` if we cannot decode it either.
    fn new(path: &Path) -> Option<Self> {
        let wav = Wav::new(File::open(path).ok()?)?;
        let length = wav.length();
        let (news, events) = channel();
        let made = stream(Box::new(wav), length)
            .and_then(|file| Engine::of(None, &file, "sound.wav", news).map_err(text));
        match made {
            Ok(engine) => Some(Self {
                engine,
                events,
                failed: false,
                put_right: Instant::now(),
                late: 0.0,
            }),
            Err(error) => {
                warn!("our sound of a video cannot be played: {error}");
                None
            }
        }
    }

    /// Whether it has just failed.
    fn fails(&mut self) -> bool {
        let before = self.failed;
        while let Ok(event) = self.events.try_recv() {
            self.failed |= event == MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32;
        }
        if self.failed && !before {
            warn!("our sound of a video stopped: {}", self.engine.error());
        }
        self.failed && !before
    }

    fn play(&self, on: bool) {
        // SAFETY: no conditions.
        let done = unsafe {
            match on {
                true => self.engine.0.Play(),
                false => self.engine.0.Pause(),
            }
        };
        if let Err(error) = done {
            warn!("our sound of a video: {}", text(error));
        }
    }

    fn volume(&self, volume: f32) {
        // SAFETY: no conditions.
        let _ = unsafe { self.engine.0.SetVolume(volume.into()) };
    }

    /// In seconds. It takes a moment until it plays there, and the pictures go on.
    fn go(&mut self, to: f64) {
        // SAFETY: no conditions. Before it knows the file this does nothing, and `follow`
        // puts it right.
        let _ = unsafe { self.engine.0.SetCurrentTime(to + self.late) };
        self.put_right = Instant::now();
    }

    /// Keeps it where the pictures are.
    fn follow(&mut self, pictures: f64) {
        if self.failed || self.put_right.elapsed() < SETTLES {
            return;
        }
        // SAFETY: no conditions.
        let (at, ready) = unsafe {
            let engine = &self.engine.0;
            let ready = engine.GetReadyState() > 0 && !engine.IsSeeking().as_bool();
            (
                engine.GetCurrentTime(),
                ready && !engine.IsEnded().as_bool(),
            )
        };
        if ready && (at - pictures).abs() > APART {
            debug!(
                "our sound of a video is {:.3} s from the pictures",
                at - pictures
            );
            self.late = lateness(self.late, at - pictures);
            self.go(pictures);
        }
    }
}

/// What Windows draws with where there is no card.
const SOFTWARE: Card = Card {
    vendor: 0x1414,
    device: 0x8C,
};

/// The card that draws, as Direct3D knows it.
pub(super) fn adapter(card: Card) -> Result<IDXGIAdapter> {
    // SAFETY: no conditions.
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        for i in 0.. {
            // An error once there is no other.
            let adapter = factory.EnumAdapters1(i)?;
            let about = adapter.GetDesc1()?;
            if [about.VendorId, about.DeviceId] == [card.vendor, card.device] {
                return adapter.cast();
            }
        }
    }
    Err(windows::core::Error::empty())
}

/// What the user has chosen, for when another device has to begin anew.
struct Wishes {
    playing: bool,
    volume: f32,
    longest: u32,
    /// Milliseconds.
    at: u32,
    /// Pictures stay on the card.
    on_card: bool,
}

enum Outcome {
    End,
    Failed(String),
    /// It could not even begin.
    Refused(String),
}

pub fn play(path: &Path, stage: &mut Stage) -> std::result::Result<(), String> {
    start()?;
    let mut wishes = Wishes {
        playing: false,
        volume: 1.0,
        longest: USUAL,
        at: 0,
        on_card: false,
    };
    let draws = that_draws();
    let kinds = [
        (
            D3D_DRIVER_TYPE_HARDWARE,
            draws,
            "Media Foundation, and pictures stay on the graphics card",
        ),
        (
            D3D_DRIVER_TYPE_HARDWARE,
            None,
            "Media Foundation on the GPU",
        ),
        (
            D3D_DRIVER_TYPE_WARP,
            None,
            "Media Foundation on the processor",
        ),
    ];
    let kinds = kinds.into_iter().skip(draws.is_none() as usize);
    // The first reason counts. Those of the others are about what they are.
    let mut why: Option<String> = None;
    let file = File::open(path).ok();
    let sound = file.and_then(|file| Hidden::find(&mut Source::new(file)?));
    let mut failed = |name: &str, error: String| {
        warn!("a video does not play with {name}: {error}");
        why.get_or_insert(error);
    };
    for (kind, card, name) in kinds {
        wishes.on_card = card.is_some();
        let device = match Device::new(kind, card) {
            Ok(device) => device,
            Err(error) => {
                failed(name, text(error));
                continue;
            }
        };
        stage.tell(|state| state.decoder = name);
        // One track that Windows cannot decode makes it refuse the whole video. Then it is
        // better to see it without sound.
        let mut ways = vec![None];
        ways.extend(sound.as_ref().map(Some));
        if sound.is_some() && WITHOUT_DOLBY.load(Relaxed) {
            ways.remove(0);
        }
        for hidden in ways {
            let unheard = hidden.map(|_| Hidden::NAME);
            stage.tell(|state| state.unheard = unheard);
            match play_on(&device, path, hidden, stage, &mut wishes) {
                Outcome::End => return Ok(()),
                Outcome::Refused(error) => failed(name, error),
                // Whatever the GPU cannot do, the processor may.
                Outcome::Failed(error) => {
                    failed(name, error);
                    break;
                }
            }
        }
    }
    stage.tell(|state| state.unheard = None);
    Err(why.unwrap_or_default())
}

fn play_on(
    device: &Device,
    path: &Path,
    hidden: Option<&Hidden>,
    stage: &mut Stage,
    wishes: &mut Wishes,
) -> Outcome {
    let (engine, events) = match Engine::new(device, path, hidden) {
        Ok(made) => made,
        Err(error) => return Outcome::Refused(error),
    };
    let player = &engine.0;
    // What is left out of the pictures is decoded by us.
    let mut sound = hidden.and_then(|_| OurSound::new(path));
    if sound.is_some() {
        stage.tell(|state| (state.has_sound, state.unheard) = (true, None));
    }
    let failed = |error: windows::core::Error| Outcome::Failed(text(error));
    let mut target: Option<Target> = None;
    let mut native = [0; 2];
    let mut last = None;
    // The picture that is there is wanted again, at another size.
    let mut again = false;
    let mut jumps = Jumps::default();
    let mut duration = 0;
    // Before that, the engine gives out black.
    let mut has_picture = false;
    // Even then it does so now and then for the first picture. So often it is asked again,
    // and after that the video does begin with black.
    let mut black_left = BLACK_TRIES;
    // It was seen before its end since it began to play, so being there means that it has ended.
    let mut goes_on = false;
    // That was told before Windows did.
    let mut told = false;
    loop {
        let mut over = false;
        let waiting = wishes.playing || jumps.is_busy();
        let wait = if waiting { PLAYING } else { STILL };
        let next = stage.next(wait);
        if sound.as_mut().is_some_and(OurSound::fails) {
            stage.tell(|state| (state.has_sound, state.unheard) = (false, Some(Hidden::NAME)));
        }
        // SAFETY: all calls get valid values.
        unsafe {
            match next {
                Next::End => return Outcome::End,
                Next::Time => {}
                Next::Ask(Ask::Play(on)) => {
                    goes_on = false;
                    wishes.playing = on;
                    let done = if on { player.Play() } else { player.Pause() };
                    if let Err(error) = done {
                        return failed(error);
                    }
                    if let Some(sound) = &mut sound {
                        // From where the pictures are.
                        sound.go(player.GetCurrentTime().max(0.0));
                        sound.play(on);
                    }
                    stage.tell(|state| {
                        state.playing = on;
                        state.ended &= !on;
                    });
                }
                Next::Ask(Ask::Seek(at)) => {
                    goes_on = false;
                    wishes.at = at;
                    jumps.ask(at);
                    stage.tell(|state| (state.position, state.ended) = (at, false));
                    continue;
                }
                Next::Ask(Ask::Volume(volume)) => {
                    wishes.volume = volume.clamp(0.0, 1.0);
                    let _ = player.SetVolume(wishes.volume.into());
                    if let Some(sound) = &sound {
                        sound.volume(wishes.volume);
                    }
                }
                // Begins anew, with pixels.
                Next::Ask(Ask::Pixels) if wishes.on_card => {
                    return Outcome::Failed("its textures cannot be drawn".into());
                }
                Next::Ask(Ask::Pixels) => {}
                Next::Ask(Ask::Longest(longest)) => {
                    let longest = longest.clamp(16, MOST_SIDE);
                    if longest != wishes.longest {
                        wishes.longest = longest;
                        target = None;
                        again = last.is_some();
                    }
                }
            }
            while let Ok(event) = events.try_recv() {
                if event == MF_MEDIA_ENGINE_EVENT_ERROR.0 as u32 {
                    return match native.contains(&0) || last.is_none() {
                        true => Outcome::Refused(engine.error()),
                        false => Outcome::Failed(engine.error()),
                    };
                }
                if event == MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA.0 as u32 {
                    let [width, height] = &mut native;
                    if player
                        .GetNativeVideoSize(Some(width), Some(height))
                        .is_err()
                        || native.contains(&0)
                    {
                        return Outcome::Failed("there are no pictures in it".into());
                    }
                    let length = player.GetDuration();
                    let own = sound.as_ref().is_some_and(|sound| !sound.failed);
                    let heard = own || player.HasAudio().as_bool();
                    stage.tell(|state| {
                        state.has_sound = heard;
                        if length.is_finite() && length > 0.0 {
                            state.duration = (length * 1000.0) as u32;
                        }
                        duration = state.duration;
                    });
                    // As it was on the device before this one.
                    let _ = player.SetVolume(wishes.volume.into());
                    if let Some(sound) = &sound {
                        sound.volume(wishes.volume);
                        if wishes.playing {
                            sound.play(true);
                        }
                    }
                    if wishes.at > 0 {
                        jumps.ask(wishes.at);
                    }
                    if wishes.playing {
                        let _ = player.Play();
                    }
                }
                if event == MF_MEDIA_ENGINE_EVENT_LOADEDDATA.0 as u32
                    || event == MF_MEDIA_ENGINE_EVENT_FIRSTFRAMEREADY.0 as u32
                {
                    has_picture = true;
                }
                if event == MF_MEDIA_ENGINE_EVENT_SEEKED.0 as u32 {
                    jumps.arrived();
                }
                if event == MF_MEDIA_ENGINE_EVENT_ENDED.0 as u32 {
                    over = !std::mem::take(&mut told);
                }
            }
            if native.contains(&0) {
                continue;
            }
            let position = (player.GetCurrentTime().max(0.0) * 1000.0) as u32;
            // Windows does not always tell the end.
            if wishes.playing && !jumps.is_busy() && !player.IsSeeking().as_bool() {
                let at_end = player.IsEnded().as_bool() || duration > 0 && position >= duration;
                if at_end && goes_on && !over {
                    (over, told) = (true, true);
                }
                goes_on |= !at_end;
            }
            if over {
                goes_on = false;
                wishes.playing = false;
                if let Some(sound) = &sound {
                    let at = sound.engine.0.GetCurrentTime();
                    info!("our sound of a video was at {at:.2} s when the pictures ended");
                    sound.play(false);
                }
                stage.tell(|state| {
                    (state.playing, state.ended) = (false, true);
                    // The last picture began before.
                    state.position = state.position.max(state.duration);
                });
            }
            let step = jumps.step(&Now {
                time: Instant::now(),
                seeking: player.IsSeeking().as_bool(),
                position,
                duration,
                playing: wishes.playing,
            });
            match step {
                Step::Go(at) => {
                    let _ = player.SetCurrentTime(at as f64 / 1000.0);
                    if let Some(sound) = &mut sound {
                        sound.go(at as f64 / 1000.0);
                    }
                    continue;
                }
                Step::Arrived => {
                    wishes.at = position;
                    stage.tell(|state| state.position = position);
                }
                Step::Wait | Step::Nothing => {}
            }
            if !has_picture {
                continue;
            }
            if wishes.playing && !jumps.is_busy() && !player.IsSeeking().as_bool() {
                if let Some(sound) = &mut sound {
                    sound.follow(player.GetCurrentTime());
                }
            }
            // Fails if there is no new one, too.
            let new = player.OnVideoStreamTick().ok();
            let new = new.filter(|time| last != Some(*time));
            if new.is_none() && !std::mem::take(&mut again) {
                continue;
            }
            last = new.or(last);
            if target.is_none() {
                target = match Target::new(device, fitted(native, wishes.longest), wishes.on_card) {
                    Ok(target) => Some(target),
                    Err(error) => return failed(error),
                };
            }
            if let Some(target) = &target {
                match target.take(device, player) {
                    Ok(Some(Frame::Pixels(picture))) if black_left > 0 && is_black(&picture) => {
                        black_left -= 1;
                        again = true;
                    }
                    Ok(Some(picture)) => {
                        black_left = 0;
                        stage.show_frame(picture);
                    }
                    // The same one is tried again.
                    Ok(None) => again = true,
                    Err(error) => return failed(error),
                }
            }
            // Until it is there, the place that was asked for counts.
            if !jumps.is_busy() && !player.IsSeeking().as_bool() {
                let now = (player.GetCurrentTime().max(0.0) * 1000.0) as u32;
                wishes.at = now;
                stage.tell(|state| state.position = now);
            }
        }
    }
}

fn is_black(picture: &Picture) -> bool {
    let pixels = picture.rgba.as_chunks::<4>().0;
    pixels.iter().all(|[r, g, b, _]| [*r, *g, *b] == [0; 3])
}

/// The size of a video at which its longest side is not longer than this.
fn fitted([width, height]: [u32; 2], longest: u32) -> [u32; 2] {
    let now = width.max(height).max(1) as u64;
    let longest = (longest as u64).min(now);
    [width, height].map(|side| ((side as u64 * longest / now) as u32).max(1))
}
