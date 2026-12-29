//! Plays a video with the decoders of Android, which use the hardware where there is some, and
//! its sound with AAudio. Pictures come as brightness and colors, and become pixels here.
//!
//! Only the functions are used that Android 8 has, or the program would not start there.

use crate::pace::{turn, Pace, Turn};
use crate::player::{Ask, Next, Stage};
use crate::yuv::{in_stereo, upright, Layout, Shape, Standard};
use memories_log::{info, warn};
use ndk_sys as ndk;
use std::ffi::{c_char, CStr, CString};
use std::fs::File;
use std::os::fd::AsRawFd;
use std::path::Path;
use std::ptr::{null_mut, NonNull};
use std::time::{Duration, Instant};

/// Longest side of pictures before anybody has said what is shown.
const USUAL: u32 = 1920;
/// The longest that decoders are left alone while they have something to do.
const BUSY: Duration = Duration::from_millis(5);
/// While it stands still. News wake it at once.
const STILL: Duration = Duration::from_secs(1);
/// A decoder that gives nothing for so long gives nothing more.
const STUCK: Duration = Duration::from_secs(10);
/// Silence that is played at most until a sound begins that begins later than the pictures.
const MOST_SILENCE: i64 = 10_000_000;
/// Any layout that the decoder likes, of those with a color for four pixels.
const FLEXIBLE: i32 = 0x7F42_0888;
const PLANAR: i32 = 19;
/// Two bytes for each value.
const P010: i32 = 54;

type Outcome<T> = Result<T, String>;

fn good(status: ndk::media_status_t, what: &str) -> Outcome<()> {
    match status {
        ndk::media_status_t::AMEDIA_OK => Ok(()),
        other => Err(format!("Android cannot {what} ({})", other.0)),
    }
}

struct Format(NonNull<ndk::AMediaFormat>);

impl Drop for Format {
    fn drop(&mut self) {
        // SAFETY: it is ours, and nobody uses it any more.
        unsafe { ndk::AMediaFormat_delete(self.0.as_ptr()) };
    }
}

impl Format {
    fn number(&self, name: &CStr) -> Option<i32> {
        let mut out = 0;
        // SAFETY: all pointers are valid for the call.
        let found = unsafe { ndk::AMediaFormat_getInt32(self.0.as_ptr(), name.as_ptr(), &mut out) };
        found.then_some(out)
    }

    fn long(&self, name: &CStr) -> Option<i64> {
        let mut out = 0;
        // SAFETY: all pointers are valid for the call.
        let found = unsafe { ndk::AMediaFormat_getInt64(self.0.as_ptr(), name.as_ptr(), &mut out) };
        found.then_some(out)
    }

    fn text(&self, name: &CStr) -> Option<CString> {
        let mut out: *const c_char = std::ptr::null();
        // SAFETY: all pointers are valid for the call, and the text is copied before the
        // format changes.
        unsafe {
            let found = ndk::AMediaFormat_getString(self.0.as_ptr(), name.as_ptr(), &mut out);
            (found && !out.is_null()).then(|| CStr::from_ptr(out).to_owned())
        }
    }

    fn set(&self, name: &CStr, value: i32) {
        // SAFETY: the name is valid for the call.
        unsafe { ndk::AMediaFormat_setInt32(self.0.as_ptr(), name.as_ptr(), value) };
    }
}

/// Reads the parts of one track out of the file.
struct Reader {
    raw: NonNull<ndk::AMediaExtractor>,
    /// Has to stay open.
    _file: File,
}

impl Drop for Reader {
    fn drop(&mut self) {
        // SAFETY: it is ours, and nobody uses it any more.
        unsafe { ndk::AMediaExtractor_delete(self.raw.as_ptr()) };
    }
}

impl Reader {
    /// The first track whose kind begins like this, with that kind.
    fn open(path: &Path, begins: &str) -> Outcome<Option<(Self, Format, CString)>> {
        let file = File::open(path).map_err(|error| error.to_string())?;
        let length = file.metadata().map_err(|error| error.to_string())?.len();
        // SAFETY: no conditions. Null is checked.
        let raw = NonNull::new(unsafe { ndk::AMediaExtractor_new() });
        let raw = raw.ok_or("Android cannot read videos now")?;
        let reader = Self { raw, _file: file };
        // SAFETY: the file is open as long as the reader is there.
        let opened = unsafe {
            let file = reader._file.as_raw_fd();
            ndk::AMediaExtractor_setDataSourceFd(raw.as_ptr(), file, 0, length as i64)
        };
        good(opened, "read this kind of video")?;
        // SAFETY: the reader is valid, and the tracks are those that it has.
        unsafe {
            for track in 0..ndk::AMediaExtractor_getTrackCount(raw.as_ptr()) {
                let format = ndk::AMediaExtractor_getTrackFormat(raw.as_ptr(), track);
                let Some(format) = NonNull::new(format).map(Format) else {
                    continue;
                };
                let Some(kind) = format.text(c"mime") else {
                    continue;
                };
                if kind.to_bytes().starts_with(begins.as_bytes()) {
                    let chosen = ndk::AMediaExtractor_selectTrack(raw.as_ptr(), track);
                    good(chosen, "read this video")?;
                    return Ok(Some((reader, format, kind)));
                }
            }
        }
        Ok(None)
    }
}

/// What a decoder has ready.
struct Piece {
    index: usize,
    start: usize,
    length: usize,
    /// In millionths of a second.
    time: i64,
}

enum Given {
    Piece(Piece),
    /// The pieces look different from now on.
    Changed,
    Nothing,
    End,
}

/// One track with its decoder.
struct Track {
    // Dropped first.
    decoder: Decoder,
    reader: Reader,
    format: Format,
    kind: CString,
    /// All of the file was given to the decoder.
    fed: bool,
    /// All came back.
    ended: bool,
}

struct Decoder(NonNull<ndk::AMediaCodec>);

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: it is ours, and nobody uses it any more.
        unsafe {
            ndk::AMediaCodec_stop(self.0.as_ptr());
            ndk::AMediaCodec_delete(self.0.as_ptr());
        }
    }
}

impl Track {
    fn open(path: &Path, begins: &str) -> Outcome<Option<Self>> {
        let Some((reader, format, kind)) = Reader::open(path, begins)? else {
            return Ok(None);
        };
        // SAFETY: the kind is valid for the call. Null is checked.
        let decoder = NonNull::new(unsafe { ndk::AMediaCodec_createDecoderByType(kind.as_ptr()) });
        let decoder = decoder.ok_or_else(|| {
            let kind = kind.to_string_lossy();
            format!("this device has no decoder for {kind}")
        })?;
        let decoder = Decoder(decoder);
        if begins.starts_with("video") {
            format.set(c"color-format", FLEXIBLE);
        }
        // SAFETY: decoder and format are valid, and pictures go to no window.
        unsafe {
            let raw = decoder.0.as_ptr();
            let set = ndk::AMediaCodec_configure(raw, format.0.as_ptr(), null_mut(), null_mut(), 0);
            good(set, "decode this video")?;
            good(ndk::AMediaCodec_start(raw), "decode this video now")?;
        }
        Ok(Some(Self {
            decoder,
            reader,
            format,
            kind,
            fed: false,
            ended: false,
        }))
    }

    fn raw(&self) -> *mut ndk::AMediaCodec {
        self.decoder.0.as_ptr()
    }

    /// Gives the decoder as much as it takes now.
    fn feed(&mut self) -> Outcome<()> {
        let reader = self.reader.raw.as_ptr();
        // SAFETY: each buffer is written by the reader within its size, and given back at once.
        unsafe {
            while !self.fed {
                let index = ndk::AMediaCodec_dequeueInputBuffer(self.raw(), 0);
                let Ok(index) = usize::try_from(index) else {
                    break;
                };
                let mut size = 0;
                let buffer = ndk::AMediaCodec_getInputBuffer(self.raw(), index, &mut size);
                if buffer.is_null() {
                    return Err("the decoder has failed".into());
                }
                let read = ndk::AMediaExtractor_readSampleData(reader, buffer, size);
                let time = ndk::AMediaExtractor_getSampleTime(reader).max(0) as u64;
                let end = ndk::AMEDIACODEC_BUFFER_FLAG_END_OF_STREAM;
                let (length, flags) = match usize::try_from(read) {
                    Ok(length) => (length, 0),
                    Err(_) => (0, end),
                };
                self.fed = flags == end;
                let given =
                    ndk::AMediaCodec_queueInputBuffer(self.raw(), index, 0, length, time, flags);
                good(given, "decode this part of the video")?;
                if !self.fed {
                    ndk::AMediaExtractor_advance(reader);
                }
            }
        }
        Ok(())
    }

    fn take(&mut self, wait: Duration) -> Outcome<Given> {
        if self.ended {
            return Ok(Given::End);
        }
        let mut about = ndk::AMediaCodecBufferInfo {
            offset: 0,
            size: 0,
            presentationTimeUs: 0,
            flags: 0,
        };
        let wait = wait.as_micros() as i64;
        // SAFETY: all pointers are valid for the call.
        let index = unsafe { ndk::AMediaCodec_dequeueOutputBuffer(self.raw(), &mut about, wait) };
        let Ok(index) = usize::try_from(index) else {
            return match index as i32 {
                ndk::AMEDIACODEC_INFO_TRY_AGAIN_LATER
                | ndk::AMEDIACODEC_INFO_OUTPUT_BUFFERS_CHANGED => Ok(Given::Nothing),
                ndk::AMEDIACODEC_INFO_OUTPUT_FORMAT_CHANGED => Ok(Given::Changed),
                other => Err(format!("the decoder has failed ({other})")),
            };
        };
        self.ended = about.flags & ndk::AMEDIACODEC_BUFFER_FLAG_END_OF_STREAM != 0;
        let piece = Piece {
            index,
            start: about.offset.max(0) as usize,
            length: about.size.max(0) as usize,
            time: about.presentationTimeUs,
        };
        if piece.length == 0 {
            self.give_back(&piece);
            return Ok(if self.ended {
                Given::End
            } else {
                Given::Nothing
            });
        }
        Ok(Given::Piece(piece))
    }

    /// `None` if the decoder says something that cannot be.
    fn bytes(&self, piece: &Piece) -> Option<&[u8]> {
        let mut size = 0;
        // SAFETY: the piece was not given back yet, so its memory stays as it is. Only what
        // lies in it is read.
        unsafe {
            let data = ndk::AMediaCodec_getOutputBuffer(self.raw(), piece.index, &mut size);
            let end = piece.start.checked_add(piece.length)?;
            // Some decoders tell the size of the piece only.
            let fits = !data.is_null() && (end <= size || piece.length <= size && piece.start == 0);
            fits.then(|| std::slice::from_raw_parts(data.add(piece.start), piece.length))
        }
    }

    fn give_back(&self, piece: &Piece) {
        // SAFETY: the decoder is valid, and refuses numbers that it does not know.
        unsafe { ndk::AMediaCodec_releaseOutputBuffer(self.raw(), piece.index, false) };
    }

    /// How the pieces look from now on.
    fn given_format(&self) -> Option<Format> {
        // SAFETY: the decoder is valid. Null is checked.
        NonNull::new(unsafe { ndk::AMediaCodec_getOutputFormat(self.raw()) }).map(Format)
    }

    /// To the last whole picture before this time. All pieces are void then.
    fn seek(&mut self, to: i64) -> Outcome<()> {
        // SAFETY: both are valid.
        unsafe {
            good(ndk::AMediaCodec_flush(self.raw()), "go to that time")?;
            let way = ndk::SeekMode::AMEDIAEXTRACTOR_SEEK_PREVIOUS_SYNC;
            good(
                ndk::AMediaExtractor_seekTo(self.reader.raw.as_ptr(), to, way),
                "go to that time",
            )?;
        }
        (self.fed, self.ended) = (false, false);
        Ok(())
    }
}

/// Where sound goes.
struct Speaker {
    raw: NonNull<ndk::AAudioStream>,
    rate: i32,
}

impl Drop for Speaker {
    fn drop(&mut self) {
        // SAFETY: it is ours, and nobody uses it any more.
        unsafe { ndk::AAudioStream_close(self.raw.as_ptr()) };
    }
}

impl Speaker {
    fn open(rate: i32) -> Option<Self> {
        let (mut builder, mut stream) = (null_mut(), null_mut());
        // SAFETY: all pointers are valid for the calls, and the builder is given back.
        unsafe {
            if ndk::AAudio_createStreamBuilder(&mut builder) != 0 || builder.is_null() {
                return None;
            }
            ndk::AAudioStreamBuilder_setFormat(builder, ndk::AAUDIO_FORMAT_PCM_I16);
            ndk::AAudioStreamBuilder_setChannelCount(builder, 2);
            ndk::AAudioStreamBuilder_setSampleRate(builder, rate);
            let opened = ndk::AAudioStreamBuilder_openStream(builder, &mut stream);
            ndk::AAudioStreamBuilder_delete(builder);
            if opened != 0 {
                warn!("no sound for a video ({opened})");
                return None;
            }
        }
        let speaker = Self {
            raw: NonNull::new(stream)?,
            rate,
        };
        speaker.play(true).then_some(speaker)
    }

    fn play(&self, on: bool) -> bool {
        // SAFETY: the stream is valid.
        let done = unsafe {
            match on {
                true => ndk::AAudioStream_requestStart(self.raw.as_ptr()),
                false => ndk::AAudioStream_requestPause(self.raw.as_ptr()),
            }
        };
        done == 0
    }

    /// Takes as many of these samples as there is room for. `None` if it is gone, such as
    /// headphones that were pulled out.
    fn write(&self, samples: &[i16]) -> Option<usize> {
        let frames = (samples.len() / 2).min(1 << 16) as i32;
        // SAFETY: there are so many frames of two samples.
        let written = unsafe {
            ndk::AAudioStream_write(self.raw.as_ptr(), samples.as_ptr().cast(), frames, 0)
        };
        usize::try_from(written).ok().map(|frames| 2 * frames)
    }

    /// Frames that were heard.
    fn heard(&self) -> i64 {
        let raw = self.raw.as_ptr();
        let (mut frame, mut then) = (0, 0);
        let mut now = ndk::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        let clock = ndk::CLOCK_MONOTONIC as ndk::clockid_t;
        // SAFETY: all pointers are valid for the calls.
        let (read, known) = unsafe {
            let read = ndk::AAudioStream_getFramesRead(raw);
            let known = ndk::AAudioStream_getTimestamp(raw, clock, &mut frame, &mut then) == 0;
            (read, known && ndk::clock_gettime(clock, &mut now) == 0)
        };
        if !known {
            return read.max(0);
        }
        // What was handed over is heard later, over the air much later.
        let passed = (now.tv_sec * 1_000_000_000 + now.tv_nsec).saturating_sub(then);
        let heard = frame + passed.clamp(0, 1_000_000_000) * self.rate as i64 / 1_000_000_000;
        heard.clamp((read - self.rate as i64).max(0), read.max(0))
    }
}

/// The sound of the video.
struct Sound {
    track: Track,
    rate: i32,
    channels: usize,
    speaker: Option<Speaker>,
    /// For the speaker, from `sent` on.
    ready: Vec<i16>,
    sent: usize,
    /// Of the first frame that this speaker got. `None` until there is something to hear.
    begins: Option<i64>,
    /// Frames that this speaker got.
    given: i64,
    /// Nothing before this is heard.
    from: i64,
}

impl Sound {
    fn new(track: Track) -> Self {
        let mut sound = Self {
            rate: 0,
            channels: 0,
            track,
            speaker: None,
            ready: Vec::new(),
            sent: 0,
            begins: None,
            given: 0,
            from: 0,
        };
        let (rate, channels) = Self::about(&sound.track.format);
        (sound.rate, sound.channels) = (rate, channels);
        sound
    }

    fn about(format: &Format) -> (i32, usize) {
        let rate = format.number(c"sample-rate").unwrap_or(48_000);
        let channels = format.number(c"channel-count").unwrap_or(2);
        (rate.clamp(4000, 384_000), channels.clamp(1, 16) as usize)
    }

    fn seek(&mut self, to: i64) -> Outcome<()> {
        self.silence(to);
        self.track.seek(to)
    }

    /// What is on its way to the ear is dropped.
    fn silence(&mut self, from: i64) {
        (self.speaker, self.begins, self.from) = (None, None, from);
        (self.ready, self.sent, self.given) = (Vec::new(), 0, 0);
    }

    fn is_sent(&self) -> bool {
        self.sent >= self.ready.len()
    }

    /// Whether pictures have to wait, because it is about to begin.
    fn is_coming(&self) -> bool {
        self.begins.is_none() && !(self.track.ended && self.is_sent())
    }

    /// Where the ear is, in millionths of a second.
    fn position(&self) -> Option<i64> {
        let speaker = self.speaker.as_ref()?;
        Some(self.begins? + speaker.heard() * 1_000_000 / self.rate as i64)
    }

    /// Decodes and hands over as much as there is room for.
    fn go_on(&mut self, volume: f32) -> Outcome<()> {
        // More follows soon, so there is an end to it.
        for _ in 0..32 {
            if self.is_sent() {
                self.track.feed()?;
                match self.track.take(Duration::ZERO)? {
                    Given::Piece(piece) => {
                        self.accept(&piece);
                        self.track.give_back(&piece);
                    }
                    Given::Changed => {
                        if let Some(format) = self.track.given_format() {
                            (self.rate, self.channels) = Self::about(&format);
                        }
                    }
                    Given::Nothing | Given::End => return Ok(()),
                }
                continue;
            }
            if self.speaker.is_none() {
                let speaker = Speaker::open(self.rate).ok_or("there is no way to play sound")?;
                self.speaker = Some(speaker);
            }
            let rest = &self.ready[self.sent..];
            let part = &rest[..rest.len().min(4096)];
            let louder = |one: &i16| (*one as f32 * volume) as i16;
            let part: Vec<i16> = part.iter().map(louder).collect();
            let written = self.speaker.as_ref().and_then(|to| to.write(&part));
            match written {
                Some(0) => return Ok(()),
                Some(count) => {
                    self.sent += count;
                    self.given += count as i64 / 2;
                }
                // Perhaps there is another speaker now.
                None => {
                    let passed = self.given * 1_000_000 / self.rate as i64;
                    self.begins = self.begins.map(|at| at + passed);
                    (self.speaker, self.given) = (None, 0);
                }
            }
        }
        Ok(())
    }

    fn accept(&mut self, piece: &Piece) {
        let Some(bytes) = self.track.bytes(piece) else {
            return;
        };
        let samples = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|two| i16::from_ne_bytes(*two));
        let samples: Vec<i16> = samples.collect();
        let mut samples = in_stereo(&samples, self.channels);
        if self.begins.is_none() {
            let frames = |time: i64| (time * self.rate as i64 / 1_000_000) as usize;
            let early = self.from - piece.time;
            if early > 0 {
                samples.drain(..(2 * frames(early)).min(samples.len()));
            } else {
                let silence = 2 * frames((-early).min(MOST_SILENCE));
                samples.splice(..0, std::iter::repeat_n(0, silence));
            }
            if samples.is_empty() {
                return;
            }
            self.begins = Some(self.from);
        }
        (self.ready, self.sent) = (samples, 0);
    }
}

/// How the pictures of this decoder are laid out.
fn shape(given: Option<&Format>, track: &Track, rotation: u16) -> Option<Shape> {
    let number = |name: &CStr| {
        let given = given.and_then(|format| format.number(name));
        given.or_else(|| track.format.number(name))
    };
    // The track tells what is meant to be seen, and the decoder also what is around it.
    let side = |name: &CStr| {
        let side = track.format.number(name).or_else(|| number(name))?;
        usize::try_from(side).ok().filter(|side| *side > 0)
    };
    let (width, height) = (side(c"width")?, side(c"height")?);
    let color = given.and_then(|format| format.number(c"color-format"));
    let layout = match color {
        Some(PLANAR) => Layout::Planar,
        Some(P010) => Layout::Wide,
        _ => Layout::Pairs,
    };
    let bytes = if layout == Layout::Wide { 2 } else { 1 };
    let own = |name: &CStr| {
        let value = given.and_then(|format| format.number(name))?;
        usize::try_from(value).ok()
    };
    let stride = own(c"stride").unwrap_or(0).max(width * bytes);
    let rows = own(c"slice-height").unwrap_or(0).max(height);
    let standard = match number(c"color-standard") {
        Some(2 | 4) => Standard::Bt601,
        Some(6) => Standard::Bt2020,
        Some(1) => Standard::Bt709,
        _ if height.min(width) < 720 => Standard::Bt601,
        _ => Standard::Bt709,
    };
    Some(Shape {
        width,
        height,
        stride,
        rows,
        layout,
        standard,
        full: number(c"color-range") == Some(1),
        rotation,
    })
}

/// The pictures of the video.
struct Pictures {
    track: Track,
    rotation: u16,
    shape: Option<Shape>,
    /// Decoded, but it is not time for it yet.
    next: Option<Piece>,
    /// Kept, because it may be wanted again at another size.
    shown: Option<Piece>,
}

impl Pictures {
    fn seek(&mut self, to: i64) -> Outcome<()> {
        (self.next, self.shown) = (None, None);
        self.track.seek(to)
    }

    fn decode(&mut self, wait: Duration) -> Outcome<()> {
        self.track.feed()?;
        if self.next.is_none() {
            match self.track.take(wait)? {
                Given::Piece(piece) => self.next = Some(piece),
                Given::Changed => {
                    let given = self.track.given_format();
                    self.shape = shape(given.as_ref(), &self.track, self.rotation);
                }
                Given::Nothing | Given::End => {}
            }
        }
        Ok(())
    }

    /// Not shown, unless no other follows.
    fn pass(&mut self) {
        if let Some(before) = std::mem::replace(&mut self.shown, self.next.take()) {
            self.track.give_back(&before);
        }
    }

    fn skip(&mut self) {
        if let Some(piece) = self.next.take() {
            self.track.give_back(&piece);
        }
    }

    fn show_next(&mut self, stage: &Stage, longest: u32) -> Outcome<()> {
        let Some(piece) = self.next.take() else {
            return Ok(());
        };
        if let Some(before) = self.shown.replace(piece) {
            self.track.give_back(&before);
        }
        self.show_again(stage, longest)
    }

    fn show_again(&self, stage: &Stage, longest: u32) -> Outcome<()> {
        let Some(piece) = &self.shown else {
            return Ok(());
        };
        let bytes = self.track.bytes(piece);
        let made = self
            .shape
            .and_then(|shape| upright(bytes?, &shape, longest));
        let picture = made.ok_or("the decoder of this device gives pictures of an unknown kind")?;
        stage.show(picture);
        Ok(())
    }
}

fn milliseconds(time: i64) -> u32 {
    (time / 1000).clamp(0, u32::MAX as i64) as u32
}

pub fn play(path: &Path, stage: &mut Stage) -> Result<(), String> {
    let track = Track::open(path, "video/")?.ok_or("there are no pictures in it")?;
    let known = File::open(path).ok().and_then(crate::read);
    let rotation = match track.format.number(c"rotation-degrees") {
        Some(degrees) => degrees.rem_euclid(360) as u16,
        None => known.map_or(0, |known| known.rotation),
    };
    let duration = milliseconds(track.format.long(c"durationUs").unwrap_or(0));
    let mut sound = match Track::open(path, "audio/") {
        Ok(track) => track.map(Sound::new),
        Err(error) => {
            warn!("a video plays without its sound: {error}");
            stage.tell(|state| state.unheard = Some("its sound"));
            None
        }
    };
    info!(
        "plays {} with the decoders of Android",
        track.kind.to_string_lossy()
    );
    stage.tell(|state| {
        state.duration = duration;
        state.has_sound = sound.is_some();
        state.decoder = "MediaCodec";
    });
    let mut pictures = Pictures {
        shape: shape(None, &track, rotation),
        track,
        rotation,
        next: None,
        shown: None,
    };
    let mut pace = Pace::default();
    let (mut playing, mut volume, mut longest) = (false, 1.0f32, USUAL);
    // The next picture from this time on is shown at once.
    let mut going = Some(0i64);
    // Only one at a time, or a finger on the line would never let one arrive.
    let mut wanted: Option<u32> = None;
    let mut last_shown = Instant::now();
    let mut last_news = Instant::now();
    let mut wait = Duration::ZERO;
    let mut told = 0;
    loop {
        match stage.next(wait) {
            Next::End => return Ok(()),
            Next::Time => {}
            Next::Ask(ask) => {
                wait = Duration::ZERO;
                match ask {
                    Ask::Play(on) => {
                        let mut ended = false;
                        stage.tell(|state| {
                            ended = std::mem::take(&mut state.ended) && on;
                            state.playing = on;
                        });
                        if ended && wanted.is_none() {
                            wanted = Some(0);
                        }
                        playing = on;
                        if !on {
                            pace.stop(Instant::now());
                        }
                        if let Some(speaker) = sound.as_ref().and_then(|own| own.speaker.as_ref()) {
                            speaker.play(on);
                        }
                    }
                    Ask::Seek(at) => {
                        wanted = Some(at);
                        stage.tell(|state| (state.position, state.ended) = (at, false));
                    }
                    Ask::Volume(to) => volume = to.clamp(0.0, 1.0),
                    Ask::Longest(to) => {
                        let before = std::mem::replace(&mut longest, to.max(1));
                        if before != longest && !playing {
                            pictures.show_again(stage, longest)?;
                        }
                    }
                    Ask::Pixels => {}
                }
                // Whatever else was asked counts first.
                continue;
            }
        }

        if let Some(to) = wanted.take_if(|_| going.is_none()) {
            let to = to as i64 * 1000;
            pictures.seek(to)?;
            if let Some(sound) = &mut sound {
                sound.seek(to)?;
            }
            pace.go(to);
            going = Some(to);
            last_news = Instant::now();
        }

        let hungry = pictures.next.is_none() && !pictures.track.ended;
        pictures.decode(if going.is_some() {
            BUSY
        } else {
            Duration::ZERO
        })?;
        if pictures.next.is_some() || !hungry {
            last_news = Instant::now();
        } else if last_news.elapsed() > STUCK {
            return Err("the decoder does not answer".into());
        }

        if let Some(to) = going {
            wait = Duration::ZERO;
            let ended = pictures.track.ended;
            match &pictures.next {
                Some(piece) if piece.time >= to => {
                    pictures.show_next(stage, longest)?;
                    last_shown = Instant::now();
                    going = None;
                }
                Some(_) => pictures.pass(),
                // The last one before the end is as good as it gets.
                None if ended => {
                    pictures.show_again(stage, longest)?;
                    going = None;
                }
                None => {}
            }
            continue;
        }

        if !playing {
            // One more is decoded ahead, so that playing begins at once.
            wait = match wanted.is_some() {
                true => Duration::ZERO,
                false if pictures.next.is_none() && !pictures.track.ended => BUSY,
                false => STILL,
            };
            continue;
        }

        let now = Instant::now();
        if let Some(own) = &mut sound {
            if let Err(error) = own.go_on(volume) {
                warn!("the sound of a video ends: {error}");
                sound = None;
                stage.tell(|state| (state.has_sound, state.unheard) = (false, Some("its sound")));
            }
        }
        if !sound.as_ref().is_some_and(Sound::is_coming) {
            pace.run(now);
        }
        // Once the last of it was handed over, the clock is good enough.
        let sounding = sound
            .as_ref()
            .filter(|own| !own.track.ended || !own.is_sent());
        if let Some(at) = sounding.and_then(Sound::position) {
            pace.follow(at, now);
        }
        let at = pace.at(now);
        wait = BUSY;
        if let Some(piece) = &pictures.next {
            match turn(piece.time, at, last_shown.elapsed()) {
                Turn::Wait(time) => wait = time.min(BUSY),
                Turn::Skip => {
                    pictures.skip();
                    wait = Duration::ZERO;
                }
                Turn::Show => {
                    pictures.show_next(stage, longest)?;
                    last_shown = Instant::now();
                    wait = Duration::ZERO;
                }
            }
        } else if pictures.track.ended {
            // The last picture stays until the sound has ended too.
            let more = sound
                .as_ref()
                .is_some_and(|own| !own.track.ended || !own.is_sent());
            if !more && milliseconds(at) >= duration {
                playing = false;
                pace.stop(now);
                if let Some(own) = &mut sound {
                    own.silence(at);
                }
                stage.tell(|state| {
                    (state.playing, state.ended, state.position) = (false, true, duration);
                });
                continue;
            }
        }
        let position = match duration {
            0 => milliseconds(at),
            _ => milliseconds(at).min(duration),
        };
        // Often enough for the line below the video.
        if position.abs_diff(told) >= 30 {
            told = position;
            stage.tell(|state| state.position = position);
        }
    }
}
