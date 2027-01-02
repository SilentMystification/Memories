//! GIF and WebP files with several pictures, one after the other.

use super::{kind, Kind};
use crate::image::over_white;
use gif::DisposalMethod;
use image_webp::WebPDecoder;
use memories_faults::attempt;
use std::io::Cursor;
use std::sync::Arc;

type File = Cursor<Arc<[u8]>>;

/// Pictures that follow each other. They can only be decoded in their order.
pub struct Moving {
    file: Arc<[u8]>,
    pub width: u32,
    pub height: u32,
    /// When each one ends, in milliseconds from the start.
    pub ends: Vec<u32>,
    /// The number of the next one.
    next: usize,
    reader: Reader,
}

enum Reader {
    Gif(Box<Gif>),
    WebP(Box<WebPDecoder<File>>),
}

struct Gif {
    decoder: gif::Decoder<File>,
    /// RGBA of all pictures so far.
    canvas: Vec<u8>,
    /// What to do to a part of it before the next one: nothing, or to fill it with this.
    after: Option<([usize; 4], Option<Vec<u8>>)>,
}

/// Each picture is kept in full, and one that is larger would take too much memory.
const MOST_PIXELS: usize = 50_000_000;

/// Browsers do the same: whoever wrote nearly no time wanted as fast as was usual.
fn time_of(milliseconds: u32) -> u32 {
    if milliseconds <= 10 {
        100
    } else {
        milliseconds
    }
}

fn summed(times: impl Iterator<Item = u32>) -> Vec<u32> {
    let sum = |all: &mut u32, time| {
        *all = all.saturating_add(time_of(time));
        Some(*all)
    };
    times.scan(0, sum).collect()
}

fn read(kind: Kind, file: &Arc<[u8]>) -> Option<Reader> {
    let file = Cursor::new(file.clone());
    Some(match kind {
        Kind::Gif => {
            let mut options = gif::DecodeOptions::new();
            options.set_color_output(gif::ColorOutput::RGBA);
            let decoder = options.read_info(file).ok()?;
            let pixels = decoder.width() as usize * decoder.height() as usize;
            if pixels > MOST_PIXELS {
                return None;
            }
            Reader::Gif(Box::new(Gif {
                decoder,
                canvas: vec![0; pixels * 4],
                after: None,
            }))
        }
        Kind::WebP => Reader::WebP(WebPDecoder::new(file).ok()?.into()),
        _ => return None,
    })
}

impl Moving {
    /// `None` if the file has only one picture, or is of another kind.
    pub fn open(file: Vec<u8>) -> Option<Self> {
        attempt("a moving picture", || Self::read(file))
    }

    fn read(file: Vec<u8>) -> Option<Self> {
        let kind = kind(&mut Cursor::new(&file[..]))?;
        let file: Arc<[u8]> = file.into();
        let reader = read(kind, &file)?;
        let (width, height, ends) = match &reader {
            Reader::Gif(own) => {
                let mut options = gif::DecodeOptions::new();
                options.skip_frame_decoding(true);
                let mut all = options.read_info(Cursor::new(&file[..])).ok()?;
                // One that is cut off plays as far as it goes.
                let times = std::iter::from_fn(|| {
                    let frame = all.next_frame_info().ok()??;
                    Some(frame.delay as u32 * 10)
                });
                let size = (own.decoder.width(), own.decoder.height());
                (size.0.into(), size.1.into(), summed(times))
            }
            Reader::WebP(own) if own.is_animated() => {
                let (width, height) = own.dimensions();
                if width as usize * height as usize > MOST_PIXELS {
                    return None;
                }
                (width, height, summed(times_of_webp(&file).into_iter()))
            }
            Reader::WebP(_) => return None,
        };
        (ends.len() > 1 && width > 0 && height > 0).then_some(Self {
            file,
            width,
            height,
            ends,
            next: 0,
            reader,
        })
    }

    pub fn duration(&self) -> u32 {
        self.ends.last().copied().unwrap_or(0)
    }

    /// The number of the picture at a time.
    pub fn at(&self, time: u32) -> usize {
        let number = self.ends.partition_point(|end| *end <= time);
        number.min(self.ends.len() - 1)
    }

    /// RGBA of a picture on white. This is fast for the next one, but all between the last one
    /// and this one have to be decoded, or all from the start. `stop` ends that.
    pub fn picture(&mut self, number: usize, stop: impl Fn() -> bool) -> Option<Vec<u8>> {
        attempt("a moving picture", || self.decode(number, stop))
    }

    fn decode(&mut self, number: usize, stop: impl Fn() -> bool) -> Option<Vec<u8>> {
        if number < self.next {
            let kind = match self.reader {
                Reader::Gif(_) => Kind::Gif,
                Reader::WebP(_) => Kind::WebP,
            };
            self.reader = read(kind, &self.file)?;
            self.next = 0;
        }
        let mut pixels = Vec::new();
        while self.next <= number {
            if stop() {
                return None;
            }
            pixels = match &mut self.reader {
                Reader::Gif(own) => own.advance(self.width as usize, self.height as usize)?,
                Reader::WebP(own) => {
                    let mut pixels = vec![0; own.output_buffer_size()?];
                    own.read_frame(&mut pixels).ok()?;
                    match own.has_alpha() {
                        true => pixels,
                        false => {
                            let rows = pixels.as_chunks::<3>().0.iter();
                            rows.flat_map(|&[r, g, b]| [r, g, b, 255]).collect()
                        }
                    }
                }
            };
            self.next += 1;
        }
        let rgb = over_white::<4>(&pixels);
        let rgb = rgb.as_chunks::<3>().0.iter();
        Some(rgb.flat_map(|&[r, g, b]| [r, g, b, 255]).collect())
    }
}

/// The library tells the time of a picture only with its pixels.
fn times_of_webp(file: &[u8]) -> Vec<u32> {
    let mut times = Vec::new();
    let mut at = 12;
    while let Some(head) = file.get(at..at + 8) {
        let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        if &head[..4] == b"ANMF" {
            let Some(time) = file.get(at + 20..at + 23) else {
                break;
            };
            times.push(u32::from_le_bytes([time[0], time[1], time[2], 0]));
        }
        at = at
            .saturating_add(8)
            .saturating_add(size.next_multiple_of(2));
    }
    times
}

impl Gif {
    fn advance(&mut self, width: usize, height: usize) -> Option<Vec<u8>> {
        if let Some(([left, top, right, bottom], old)) = self.after.take() {
            let across = (right - left) * 4;
            for y in top..bottom {
                let to = (y * width + left) * 4;
                let to = &mut self.canvas[to..to + across];
                match &old {
                    Some(old) => to.copy_from_slice(&old[(y - top) * across..][..across]),
                    None => to.fill(0),
                }
            }
        }
        let frame = self.decoder.read_next_frame().ok()??;
        let (left, top) = (frame.left as usize, frame.top as usize);
        let (left, top) = (left.min(width), top.min(height));
        let right = (left + frame.width as usize).min(width);
        let bottom = (top + frame.height as usize).min(height);
        let part = [left, top, right, bottom];
        let across = (right - left) * 4;
        self.after = match frame.dispose {
            DisposalMethod::Background => Some((part, None)),
            DisposalMethod::Previous => {
                let lines = (top..bottom).map(|y| (y * width + left) * 4);
                let old = lines.flat_map(|at| &self.canvas[at..at + across]);
                Some((part, Some(old.copied().collect())))
            }
            _ => None,
        };
        let lines = frame.buffer.chunks_exact((frame.width as usize * 4).max(1));
        for (y, line) in (top..bottom).zip(lines) {
            let to = (y * width + left) * 4;
            let to = self.canvas[to..to + across].as_chunks_mut::<4>().0;
            for (to, from) in to.iter_mut().zip(line.as_chunks::<4>().0) {
                if from[3] > 0 {
                    *to = *from;
                }
            }
        }
        Some(self.canvas.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corners(moving: &mut Moving, number: usize) -> [[u8; 3]; 2] {
        let pixels = moving.picture(number, || false).unwrap();
        assert_eq!(pixels.len(), (moving.width * moving.height * 4) as usize);
        let end = pixels.len() - 4;
        [0, end].map(|at| [pixels[at], pixels[at + 1], pixels[at + 2]])
    }

    /// Red everywhere, then green in the lower right half that goes again, then blue in the
    /// upper left.
    #[test]
    fn pictures_are_put_over_each_other() {
        let (red, green, blue) = ([255, 0, 0], [0, 255, 0], [0, 0, 255]);
        let gif = include_bytes!("../../tests/data/play.gif");
        let webp = include_bytes!("../../tests/data/play.webp");
        for file in [&gif[..], webp] {
            let mut moving = Moving::open(file.to_vec()).unwrap();
            assert_eq!((moving.width, moving.height), (16, 8));
            assert_eq!(moving.ends, [200, 500, 600]);
            assert_eq!(
                [0, 199, 200, 599, 900].map(|t| moving.at(t)),
                [0, 0, 1, 2, 2]
            );
            for _ in 0..2 {
                assert_eq!(corners(&mut moving, 0), [red, red]);
                assert_eq!(corners(&mut moving, 1), [red, green]);
                assert_eq!(corners(&mut moving, 2), [blue, red]);
            }
            assert!(moving.picture(1, || true).is_none());
            for end in 0..file.len() {
                let Some(mut moving) = Moving::open(file[..end].to_vec()) else {
                    continue;
                };
                for number in 0..moving.ends.len() {
                    let _ = moving.picture(number, || false);
                }
            }
        }
        let still = include_bytes!("../../tests/data/photo.webp");
        assert!(Moving::open(still.to_vec()).is_none());
    }
}
