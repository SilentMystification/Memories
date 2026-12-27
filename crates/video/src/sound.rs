//! The sound of an MTS file in Dolby Digital, as a WAV file that is made while it is read. One
//! can read at any place of it: each frame of sound says when it is heard.

use crate::ac3::{head, Decoder, LONGEST, SAMPLES};
use crate::mts::{packets, shown, video, Hidden, HEAD, TAIL};
use crate::source::{Source, MOST};
use std::collections::VecDeque;
use std::io::{Read, Seek, SeekFrom};

/// Packets that are read at once.
const PACKETS: usize = 1024;
/// Before the first sample: what a WAV file says about itself.
const ABOUT: u64 = 44;
/// Of a sample: two channels of 16 bits.
const SAMPLE: u64 = 4;
/// The times of the streams start again from zero here.
const AROUND: u64 = 1 << 33;
/// No video is longer, in seconds. A WAV file cannot say more than 4 GiB.
const MOST_SECONDS: u64 = 5 * 3600;

/// Frames of sound, one after the other from somewhere in the file.
struct Frames {
    layout: [usize; 2],
    stream: u16,
    /// Where to read on.
    next: u64,
    /// The stream as far as it is read and not used.
    data: Vec<u8>,
    /// Where in `data` something begins that says its time.
    times: VecDeque<(usize, u64)>,
    /// Of the next frame, if the stream does not say it.
    time: Option<u64>,
    begun: bool,
}

impl Frames {
    fn new(layout: [usize; 2], stream: u16, from: u64) -> Self {
        Self {
            layout,
            stream,
            next: from / layout[1] as u64 * layout[1] as u64,
            data: Vec::new(),
            times: VecDeque::new(),
            time: None,
            begun: false,
        }
    }

    /// `false` at the end of the file.
    fn more<R: Read + Seek>(&mut self, file: &mut Source<R>) -> bool {
        let part = file.up_to(self.next, PACKETS * self.layout[1]);
        self.next += part.len() as u64;
        for packet in packets(&part, self.layout).filter(|p| p.stream == self.stream) {
            let mut data = packet.data;
            if packet.start {
                // A packet of the stream of sound: its head says its length.
                let Some(&[0, 0, 1, _, _, _, _, _, length]) = data.first_chunk() else {
                    self.begun = false;
                    continue;
                };
                if let Some(time) = shown(&packet) {
                    self.times.push_back((self.data.len(), time));
                }
                data = data.get(9 + usize::from(length)..).unwrap_or_default();
                self.begun = true;
            }
            if self.begun {
                self.data.extend_from_slice(data);
            }
        }
        !part.is_empty()
    }

    fn drop_first(&mut self, count: usize) {
        self.data.drain(..count);
        for (at, _) in &mut self.times {
            *at = at.saturating_sub(count);
        }
    }

    /// The next frame and when it is heard, in 1/90000 s.
    fn next<R: Read + Seek>(&mut self, file: &mut Source<R>) -> Option<(u64, Vec<u8>)> {
        loop {
            let found = head(&self.data);
            match found {
                Some(frame) if frame.size <= self.data.len() => {
                    // The time of a packet is that of the first frame that begins in it.
                    let mut said = None;
                    while self.times.front().is_some_and(|&(at, _)| at == 0) {
                        said = self.times.pop_front().map(|(_, time)| time);
                    }
                    let data = self.data[..frame.size].to_vec();
                    self.drop_first(frame.size);
                    let Some(time) = said.or(self.time) else {
                        continue;
                    };
                    let lasts = SAMPLES as u64 * 90_000 / u64::from(frame.rate);
                    self.time = Some((time + lasts) % AROUND);
                    return Some((time, data));
                }
                // Not where a frame begins: look on.
                None if self.data.len() >= 6 => {
                    let next = self.data[1..].windows(2).position(|w| w == [0x0B, 0x77]);
                    self.drop_first(next.map_or(self.data.len() - 1, |next| next + 1));
                }
                _ => {
                    if self.data.len() > 4 * LONGEST + PACKETS * self.layout[1] || !self.more(file)
                    {
                        return None;
                    }
                }
            }
        }
    }
}

/// A WAV file with the sound of an MTS file. It begins with the pictures.
pub struct Wav<R> {
    file: Source<R>,
    /// The time of the first picture.
    start: u64,
    rate: u32,
    /// Pairs of samples.
    count: u64,
    at: u64,
    frames: Frames,
    decoder: Decoder,
    /// Decoded and kept, from the sample `first` on.
    pcm: VecDeque<[i16; 2]>,
    first: u64,
}

/// From one time to another, also across the start from zero.
fn since(start: u64, time: u64) -> i64 {
    let after = (time + AROUND - start) % AROUND;
    match after < AROUND / 2 {
        true => after as i64,
        false => after as i64 - AROUND as i64,
    }
}

impl<R: Read + Seek> Wav<R> {
    /// `None` if it is no MTS file with Dolby Digital.
    pub fn new(file: R) -> Option<Self> {
        let mut file = Source::new(file)?;
        let (stream, layout) = Hidden::find(&mut file)?.first();
        let head_of_file = file.up_to(0, HEAD);
        let (picture, _) = video(&head_of_file, layout)?;
        let start = packets(&head_of_file, layout)
            .filter(|packet| packet.stream == picture)
            .find_map(|packet| shown(&packet));
        let mut frames = Frames::new(layout, stream, 0);
        let (time, data) = frames.next(&mut file)?;
        let rate = head(&data)?.rate;
        // Without pictures that say a time, the sound begins the file.
        let start = start.unwrap_or(time);

        let mut last = Frames::new(layout, stream, file.length.saturating_sub(TAIL as u64));
        let mut end = 0;
        while let Some((time, _)) = last.next(&mut file) {
            end = since(start, time).max(end);
        }
        let count = (end as u64 * u64::from(rate) / 90_000 + SAMPLES as u64)
            .min(MOST_SECONDS * u64::from(rate));
        Some(Self {
            file,
            start,
            rate,
            count,
            at: 0,
            frames: Frames::new(layout, stream, 0),
            decoder: Decoder::default(),
            pcm: VecDeque::new(),
            first: 0,
        })
    }

    /// Of the whole WAV file, in bytes.
    pub fn length(&self) -> u64 {
        ABOUT + SAMPLE * self.count
    }

    fn about(&self) -> [u8; ABOUT as usize] {
        let data = (self.count * SAMPLE) as u32;
        let mut out = [0; ABOUT as usize];
        let parts: [&[u8]; 11] = [
            b"RIFF",
            &(data + 36).to_le_bytes(),
            b"WAVEfmt ",
            &16u32.to_le_bytes(),
            &1u16.to_le_bytes(),
            &2u16.to_le_bytes(),
            &self.rate.to_le_bytes(),
            &(self.rate * SAMPLE as u32).to_le_bytes(),
            &[SAMPLE as u8, 0, 16, 0],
            b"data",
            &data.to_le_bytes(),
        ];
        let bytes = parts.into_iter().flatten();
        out.iter_mut()
            .zip(bytes)
            .for_each(|(out, byte)| *out = *byte);
        out
    }

    /// Where the frame at this time belongs, in samples.
    fn place(&self, time: u64) -> i64 {
        since(self.start, time) * i64::from(self.rate) / 90_000
    }

    /// Goes to a part of the file before `sample`, by halving it again and again.
    fn jump(&mut self, sample: u64) {
        let (layout, stream) = (self.frames.layout, self.frames.stream);
        // Two frames earlier, as each one needs the end of the one before.
        let wanted = sample.saturating_sub(2 * SAMPLES as u64) as i64;
        let (mut low, mut high) = (0, self.file.length);
        while high - low > (PACKETS * layout[1]) as u64 {
            let middle = low + (high - low) / 2;
            let mut frames = Frames::new(layout, stream, middle);
            match frames.next(&mut self.file) {
                Some((time, _)) if self.place(time) <= wanted => low = middle,
                _ => high = middle,
            }
        }
        self.frames = Frames::new(layout, stream, low);
        self.decoder = Decoder::default();
        self.pcm.clear();
        self.first = wanted.max(0) as u64;
    }

    /// Decodes until the sample `sample` is there.
    fn reach(&mut self, sample: u64) {
        let second = u64::from(self.rate);
        let end = self.first + self.pcm.len() as u64;
        if sample < self.first || sample > end + second {
            self.jump(sample);
        }
        let mut decoded = Vec::with_capacity(SAMPLES);
        while self.first + self.pcm.len() as u64 <= sample {
            let end = self.first + self.pcm.len() as u64;
            let Some((time, frame)) = self.frames.next(&mut self.file) else {
                // Silence where the file has no more sound.
                self.pcm.resize((sample - self.first + 1) as usize, [0; 2]);
                return;
            };
            decoded.clear();
            self.decoder.decode(&frame, &mut decoded);
            let place = self.place(time);
            // Times are not exact to the sample. More than this is a hole or a repeat.
            let off = place - end as i64;
            let place = if off.abs() < 64 { end as i64 } else { place };
            if place > end as i64 {
                // A hole, at most as long as what is asked for.
                let hole = (place as u64).min(sample + SAMPLES as u64) - end;
                self.pcm.extend((0..hole).map(|_| [0; 2]));
            }
            let used = (end as i64 - place).clamp(0, SAMPLES as i64) as usize;
            self.pcm.extend(&decoded[used..]);
            // Nobody goes back further than this without a jump.
            let old = self.pcm.len().saturating_sub(2 * second as usize);
            let old = old.min(sample.saturating_sub(self.first) as usize);
            self.pcm.drain(..old);
            self.first += old as u64;
        }
    }
}

impl<R: Read + Seek> Read for Wav<R> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let left = self.length().saturating_sub(self.at);
        let count = (out.len().min(MOST) as u64).min(left) as usize;
        let about = self.about();
        let mut done = 0;
        while done < count {
            if self.at < ABOUT {
                out[done] = about[self.at as usize];
                (done, self.at) = (done + 1, self.at + 1);
                continue;
            }
            let data = self.at - ABOUT;
            let (sample, part) = (data / SAMPLE, (data % SAMPLE) as usize);
            self.reach(sample);
            let [left, right] = self.pcm[(sample - self.first) as usize];
            let [a, b] = left.to_le_bytes();
            let [c, d] = right.to_le_bytes();
            let take = (count - done).min(SAMPLE as usize - part);
            out[done..done + take].copy_from_slice(&[a, b, c, d][part..part + take]);
            (done, self.at) = (done + take, self.at + take as u64);
        }
        Ok(count)
    }
}

impl<R: Read + Seek> Seek for Wav<R> {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        let to = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::Current(by) => self.at.checked_add_signed(by),
            SeekFrom::End(by) => self.length().checked_add_signed(by),
        };
        self.at = to.ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "before the beginning")
        })?;
        Ok(self.at)
    }
}
