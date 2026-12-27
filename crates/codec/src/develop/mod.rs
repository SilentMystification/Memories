//! Develops the sensor data in RAW files of Sony cameras, which hold only a small preview.
//!
//! The camera's own preview says how the picture has to look: colors and brightness are
//! chosen so that both look alike (`look.rs`). What the camera corrects because of the
//! lens is corrected here as well (`lens.rs`), so that both show the same place at the
//! same spot.
//!
//! Everything goes row by row. For a photo that the user waits for, bands of rows are worked
//! out beside each other, with the same result.

mod lens;
mod lines;
mod look;
mod sensor;

pub use sensor::Sensor;

use crate::color::Profile;
use crate::image::{self, Error, Image, Rgba};
use crate::jpeg::cpu::Split;
use lens::Field;
use lines::{Lines, Mosaic, Plane, PAD, PART};
use look::Look;
use std::array::from_fn;
use std::io::{Read, Seek};
use std::ops::Range;
use std::sync::{Mutex, PoisonError};

/// More than any real lens needs. For damaged files.
const MAX_KEPT: usize = 256 << 20;

/// Whether the picture is not needed any more. Asked from several threads.
pub type Stop<'a> = &'a (dyn Fn() -> bool + Sync);

/// Whether the sensor data shows clearly more than the preview, by the longest sides.
pub fn is_worth(sensor: (u32, u32), preview: (u32, u32)) -> bool {
    let [sensor, preview] = [sensor, preview].map(|(w, h)| w.max(h) as u64);
    sensor * 4 > preview * 5
}

/// The sensor data of a RAW file, if it can be developed and that is worth it. `preview` is
/// the size of the largest picture in the file. Reads only small parts of it.
pub fn worthy<T: Read + Seek>(file: &mut T, preview: (u32, u32)) -> Option<Sensor> {
    Sensor::read(file).filter(|sensor| is_worth(sensor.size(), preview))
}

/// Develops a photo. The longest side has at least `longest` pixels, or all there are.
/// `preview` is the JPEG that the camera has made, and gives the look. The result is
/// sRGB. The orientation is not applied. Fails with [`Error::Stopped`] soon after `stop`
/// says so.
pub fn develop(
    sensor: &Sensor,
    file: &[u8],
    preview: Option<(&[u8], Option<&Profile>)>,
    longest: u32,
    stop: Stop,
) -> Result<Image, Error> {
    let (width, height, rgb) = pixels::<3>(sensor, file, preview, longest, stop, &one_by_one)?;
    Ok(Image { width, height, rgb })
}

/// The same with four bytes for each pixel.
pub fn develop_rgba(
    sensor: &Sensor,
    file: &[u8],
    preview: Option<(&[u8], Option<&Profile>)>,
    longest: u32,
    stop: Stop,
    split: Split,
) -> Result<Rgba, Error> {
    let (width, height, pixels) = pixels::<4>(sensor, file, preview, longest, stop, split)?;
    Ok(Rgba {
        width,
        height,
        pixels,
    })
}

fn pixels<const N: usize>(
    sensor: &Sensor,
    file: &[u8],
    preview: Option<(&[u8], Option<&Profile>)>,
    longest: u32,
    stop: Stop,
    split: Split,
) -> Result<(u32, u32, Vec<u8>), Error> {
    let look =
        preview.and_then(|(jpeg, profile)| look_of(sensor, file, jpeg, profile, stop, split));
    if stop() {
        return Err(Error::Stopped);
    }
    let look = look.unwrap_or_else(|| Look::usual(sensor.matrix));
    let (width, height) = sensor.size();
    let divisors = [16, 8, 4, 2];
    let enough = |divisor: &u32| width.max(height) / divisor >= longest;
    let divisor = divisors.into_iter().find(enough).unwrap_or(1);
    let size = (width.div_ceil(divisor), height.div_ceil(divisor));
    let pairs = divisor as usize / 2;
    let mut out = vec![255; size.0 as usize * size.1 as usize * N];
    let row = size.0 as usize * N;
    let rows = band(size.1 as usize);
    let parts: Vec<Mutex<&mut [u8]>> = out.chunks_mut(row * rows).map(Mutex::new).collect();
    let whole = in_bands(size.1 as usize, rows, stop, split, |number, range| {
        let mut part = parts[number].lock().unwrap_or_else(PoisonError::into_inner);
        let mut rows = part.chunks_exact_mut(row);
        render(sensor, file, (pairs, pairs), size, range, |colors| {
            if let Some(row) = rows.next() {
                look.apply::<N>(colors, row);
            }
        })
    });
    whole.ok_or(Error::Stopped)?;
    drop(parts);
    Ok((size.0, size.1, out))
}

/// Compares a small version with the preview.
fn look_of(
    sensor: &Sensor,
    file: &[u8],
    preview: &[u8],
    profile: Option<&Profile>,
    stop: Stop,
    split: Split,
) -> Option<Look> {
    const LONGEST: u32 = 200;
    let mut preview = image::decode_reduced(preview, LONGEST).ok()?;
    let longest = preview.width.max(preview.height);
    if longest > 2 * LONGEST {
        let side = |v: u32| (v * LONGEST / longest).max(1);
        preview = preview.shrunk(side(preview.width), side(preview.height));
    }
    if let Some(profile) = profile {
        profile.apply(&mut preview);
    }
    let size = (preview.width, preview.height);
    let (width, height) = sensor.size();
    // A preview of another shape shows another part of the picture.
    let [a, b] = [(width, size.1), (size.0, height)].map(|(a, b)| a as f32 * b as f32);
    if !(0.97..1.03).contains(&(a / b)) {
        return None;
    }
    let pairs = (width.max(height) / size.0.max(size.1) / 2).max(1) as usize;
    let (used, height) = (pairs.div_ceil(4), size.1 as usize);
    // A quarter of the rows is enough for this.
    let parts = in_bands(height, band(height), stop, split, |_, range| {
        let mut cells: [Vec<f32>; 3] = Default::default();
        render(sensor, file, (pairs, used), size, range, |colors| {
            for (cells, row) in cells.iter_mut().zip(colors) {
                cells.extend(row);
            }
        })?;
        Some(cells)
    })?;
    let cells: [Vec<f32>; 3] =
        from_fn(|n| parts.iter().flat_map(|part| &part[n]).copied().collect());
    Look::fit(&cells, &preview, sensor.matrix)
}

/// Where green, red and blue of a pixel are in their rows.
type Places = [[f32; 2]; 3];

/// Does everything on this thread.
fn one_by_one(count: usize, run: &(dyn Fn(usize) + Sync)) {
    (0..count).for_each(run);
}

/// Rows in one band: enough that what each has to work out beforehand does not count, and
/// that there are some for each processor.
fn band(height: usize) -> usize {
    height.div_ceil(48).max(32)
}

/// Divides a photo into bands of so many rows, which are worked out beside each other. `None`
/// if it was stopped, or if one of them is not possible.
fn in_bands<T: Send>(
    height: usize,
    rows: usize,
    stop: Stop,
    split: Split,
    work: impl Fn(usize, Range<usize>) -> Option<T> + Sync,
) -> Option<Vec<T>> {
    let made: Vec<Mutex<Option<T>>> = (0..height.div_ceil(rows))
        .map(|_| Mutex::new(None))
        .collect();
    split(made.len(), &|number| {
        if !stop() {
            let range = number * rows..((number + 1) * rows).min(height);
            let done = work(number, range);
            *made[number].lock().unwrap_or_else(PoisonError::into_inner) = done;
        }
    });
    let made = made.into_iter();
    made.map(|one| one.into_inner().unwrap_or_else(PoisonError::into_inner))
        .collect()
}

/// Gives these rows of the photo to `sink`, corrected and in linear light, at this size.
/// `pairs` is how many pairs of sensor pixels become one before, and how many rows of
/// them are used. `None` if the data is not there.
fn render(
    sensor: &Sensor,
    file: &[u8],
    (pairs, used): (usize, usize),
    (width, height): (u32, u32),
    range: Range<usize>,
    mut sink: impl FnMut([&[f32]; 3]),
) -> Option<()> {
    let (width, height) = (width as usize, height as usize);
    let size = sensor.size();
    let steps = [size.0 as f32 / width as f32, size.1 as f32 / height as f32];
    let half = [size.0 as f32 / 2.0, size.1 as f32 / 2.0];
    let field = Field::new(sensor);
    let measure = Lines::new(Mosaic::new(sensor, file)?, pairs, used, 1);
    let place = |x: usize, y: usize| {
        measure.place(field.place([
            (x as f32 + 0.5) * steps[0] - half[0],
            (y as f32 + 0.5) * steps[1] - half[1],
        ]))
    };
    let flat = field.is_flat();
    // Which rows of a color are needed for one of the photo.
    let rows_of = |y: usize, n: usize| {
        let points = if flat { 1 } else { 32 };
        let places = (0..=points).map(|i| place(i * (width - 1) / points, y)[n][1]);
        let ends = places.fold([f32::MAX, f32::MIN], |[a, b], y| [a.min(y), b.max(y)]);
        let last = [measure.green.height, measure.others[0].height][(n > 0) as usize] - 1;
        let [low, high] = [ends[0] - 3.0, ends[1] + 4.0];
        let [low, high] = [low, high].map(|v| v.clamp(0.0, last as f32) as usize);
        (low, high + 1)
    };
    let (mut kept, mut made) = (0, 0);
    for y in range.clone() {
        let (low, end) = rows_of(y, 0);
        made = made.max(end);
        kept = kept.max(made - low);
    }
    if kept * measure.green.width * size_of::<f32>() > MAX_KEPT {
        return None;
    }
    let mut lines = Lines::new(Mosaic::new(sensor, file)?, pairs, used, kept);
    let first = range.start;
    if first > 0 {
        // Those between two of red or blue begin with the one before.
        let before = first.saturating_sub(1);
        let others = rows_of(before, 1).0.min(rows_of(before, 2).0);
        lines.start_at(rows_of(first, 0).0, others);
    }

    let mut out: [Vec<f32>; 3] = from_fn(|_| vec![0.0; width]);
    let mut known = vec![Places::default(); width.div_ceil(PART) + 1];
    let mut line = Vec::new();
    // Only every other pixel of the sensor in both directions is red, or blue. So those
    // are worked out for every other pixel here, and the ones between are their mean.
    let coarse = if pairs == 0 { 2 } else { 1 };
    let mut others = Others {
        coarse,
        known: vec![Places::default(); width.div_ceil(PART * coarse) + 1],
        rows: from_fn(|_| from_fn(|_| vec![0.0; width.div_ceil(coarse) + 1])),
        next: first / coarse,
    };
    // Pixels that are exactly at those of the sensor are only copied.
    let exact = flat && pairs == 0 && steps == [1.0; 2];
    for y in range {
        let others_end = rows_of(y + coarse - 1, 1)
            .1
            .max(rows_of(y + coarse - 1, 2).1);
        lines.make(rows_of(y, 0).1, others_end, &field);
        for (i, known) in known.iter_mut().enumerate() {
            *known = place(i * PART, y);
        }
        let [red, green, blue] = &mut out;
        if exact {
            let [x, y] = known[0][0].map(|v| v.round() as usize);
            green.copy_from_slice(&lines.green.row(y)[PAD + x..][..width]);
        } else {
            follow::<4>(&lines.green, &known, 0, &mut line);
            along::<4>(&line, lines.green.width, &known, 0, green);
        }
        others.go_to(y, &lines, &place, &mut line);
        others.add(y, 0, green, red);
        others.add(y, 1, green, blue);
        sink([&out[0], &out[1], &out[2]]);
    }
    Some(())
}

/// Rows of how far red and blue are above green.
struct Others {
    /// Pixels of the photo from one that is worked out to the next, in both directions.
    coarse: usize,
    known: Vec<Places>,
    /// For each color, those of even and of odd numbers.
    rows: [[Vec<f32>; 2]; 2],
    /// The next one to work out.
    next: usize,
}

impl Others {
    /// Works out what is needed for this row of the photo.
    fn go_to(
        &mut self,
        y: usize,
        lines: &Lines,
        place: &dyn Fn(usize, usize) -> Places,
        line: &mut Vec<f32>,
    ) {
        while self.next <= y.div_ceil(self.coarse) {
            for (i, known) in self.known.iter_mut().enumerate() {
                *known = place(i * PART * self.coarse, self.next * self.coarse);
            }
            for (n, plane) in lines.others.iter().enumerate() {
                let out = &mut self.rows[n][self.next % 2];
                follow::<2>(plane, &self.known, n + 1, line);
                along::<2>(line, plane.width, &self.known, n + 1, out);
            }
            self.next += 1;
        }
    }

    /// Red or blue, from green.
    fn add(&self, y: usize, color: usize, green: &[f32], out: &mut [f32]) {
        let rows = [y / self.coarse, y.div_ceil(self.coarse)];
        let [above, below] = rows.map(|row| &self.rows[color][row % 2]);
        if self.coarse == 1 {
            for ((out, green), other) in out.iter_mut().zip(green).zip(above) {
                *out = green + other;
            }
            return;
        }
        let pairs = above.windows(2).zip(below.windows(2));
        for ((out, green), (a, b)) in out.chunks_mut(2).zip(green.chunks(2)).zip(pairs) {
            let here = a[0] + b[0];
            out[0] = green[0] + here * 0.5;
            if let (Some(out), Some(green)) = (out.get_mut(1), green.get(1)) {
                *out = green + (here + a[1] + b[1]) * 0.25;
            }
        }
    }
}

/// How much each of `N` neighbors counts, for a place between the middle two.
#[inline(always)]
fn weights<const N: usize>(t: f32) -> [f32; N] {
    let (a, b) = (t * t, t * t * t);
    from_fn(|i| match (N, i) {
        (2, 0) => 1.0 - t,
        (2, _) => t,
        (_, 0) => (2.0 * a - t - b) * 0.5,
        (_, 1) => (2.0 - 5.0 * a + 3.0 * b) * 0.5,
        (_, 2) => (t + 4.0 * a - 3.0 * b) * 0.5,
        _ => (b - a) * 0.5,
    })
}

/// The first half of finding pixels between those of the rows: follows the line on which
/// the places are through the rows, and gives one pixel for each column. Going along
/// that line afterwards is much faster than looking at all neighbors of each place.
fn follow<const N: usize>(plane: &Plane, known: &[Places], n: usize, line: &mut Vec<f32>) {
    let last = plane.height as i32 - 1;
    let around = |row: i32| -> [&[f32]; N] {
        from_fn(|i| {
            let y = row + i as i32 + 1 - N as i32 / 2;
            plane.row(y.clamp(0, last) as usize)
        })
    };
    let mut at = 0;
    let mut height_at = |column: f32| {
        while at + 2 < known.len() && known[at + 1][n][0] < column {
            at += 1;
        }
        let [from, to] = [0, 1].map(|i| known[at + i][n]);
        let slope = (to[1] - from[1]) / (to[0] - from[0]).max(1e-3);
        (from[1] + slope * (column - from[0])).clamp(0.0, last as f32)
    };
    let mut row = 0;
    let mut rows = around(row);
    let mut from = height_at(-(PAD as f32));
    line.resize(rows[0].len(), 0.0);
    for (part, out) in line.as_chunks_mut::<PART>().0.iter_mut().enumerate() {
        let start = part * PART;
        let to = height_at((start + PART) as f32 - PAD as f32);
        // The same rows for all, unless the line crosses one of them.
        let pieces = if from as i32 == to as i32 { 1 } else { 4 };
        let size = PART / pieces;
        for (i, out) in out.chunks_exact_mut(size).enumerate() {
            let share = |v: usize| from + (to - from) * v as f32 / PART as f32;
            let middle = share(i * size) * 0.5 + share((i + 1) * size) * 0.5;
            if middle as i32 != row {
                row = middle as i32;
                rows = around(row);
            }
            let start = start + i * size;
            let weights: [f32; N] = weights(middle - row as f32);
            if let Ok(out) = <&mut [f32; PART]>::try_from(&mut *out) {
                blend(out, &rows, start, weights);
            } else if let Ok(out) = <&mut [f32; PART / 4]>::try_from(out) {
                blend(out, &rows, start, weights);
            }
        }
        from = to;
    }
}

#[inline(always)]
fn blend<const N: usize, const M: usize>(
    out: &mut [f32; M],
    rows: &[&[f32]; N],
    start: usize,
    weights: [f32; N],
) {
    let mut sums = [0.0; M];
    for (row, weight) in rows.iter().zip(weights) {
        if let Some(pixels) = row[start..].first_chunk::<M>() {
            for i in 0..M {
                sums[i] += pixels[i] * weight;
            }
        }
    }
    *out = sums;
}

/// The second half: pixels between those of the line that [`follow`] has made.
fn along<const N: usize>(line: &[f32], width: usize, known: &[Places], n: usize, out: &mut [f32]) {
    let right = width as f32 - 1.0;
    let first = PAD + 1 - N / 2;
    for (out, ends) in out.chunks_mut(PART).zip(known.windows(2)) {
        let (from, to) = (ends[0][n][0], ends[1][n][0]);
        let step = (to - from) / PART as f32;
        let mut places = [0.0; PART];
        let mut lefts = [0; PART];
        for i in 0..PART {
            places[i] = (from + step * i as i32 as f32).clamp(0.0, right);
            lefts[i] = places[i] as i32;
            places[i] -= lefts[i] as f32;
        }
        for (i, out) in out.iter_mut().enumerate() {
            let pixels = &line[first + lefts[i] as usize..][..N];
            let weights: [f32; N] = weights(places[i]);
            let mut sum = 0.0;
            for k in 0..N {
                sum += pixels[k] * weights[k];
            }
            *out = sum;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_testkit::raw::{sony, Stored, SONY_LENS};

    /// Bands of rows that are worked out beside each other must not be seen, neither where
    /// they meet nor in their colors: each number is the same as if all was done at once.
    #[test]
    fn bands_give_exactly_the_same() {
        let size = (640, 416);
        let scene = |x: u32, y: u32| -> [f32; 3] {
            // Fine lines in all directions, and colors.
            let wave = |v: u32| (v as f32 * 0.7).sin() * 0.2 + 0.4;
            [wave(x + y), wave(3 * x), wave(x + 5 * y)]
        };
        for (stored, bent) in [
            (Stored::Blocks, 0),
            (Stored::Plain, 0),
            (Stored::Blocks, 900),
        ] {
            let mut file = sony(size, stored, &[], 1, scene);
            for i in 0..16 {
                let value = (bent * i as i16 / 16).to_le_bytes();
                file[SONY_LENS + 2 * i..][..2].copy_from_slice(&value);
            }
            let sensor = Sensor::read(&mut std::io::Cursor::new(&file)).unwrap();
            let (width, height) = sensor.size();
            for divisor in [1, 2, 4, 8] {
                let size = (width.div_ceil(divisor), height.div_ceil(divisor));
                let pairs = divisor as usize / 2;
                let rows = |range: Range<usize>| {
                    let mut out: Vec<u32> = Vec::new();
                    render(&sensor, &file, (pairs, pairs), size, range, |colors| {
                        out.extend(
                            colors
                                .iter()
                                .flat_map(|row| row.iter().map(|v| v.to_bits())),
                        );
                    })
                    .unwrap();
                    out
                };
                let whole = rows(0..size.1 as usize);
                for band in [1, 7, 32] {
                    let starts = (0..size.1 as usize).step_by(band);
                    let parts: Vec<u32> = starts
                        .flat_map(|from| rows(from..(from + band).min(size.1 as usize)))
                        .collect();
                    assert!(parts == whole, "{divisor} {band} {bent}");
                }
            }
        }
    }
}
