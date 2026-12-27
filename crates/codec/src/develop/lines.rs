//! From sensor data to rows of green, and of how far red and blue are above it, all in
//! linear light. Rows are made when they are needed and forgotten soon after, so that a
//! photo of 61 megapixels does not need a gigabyte.

use super::lens::Field;
use super::sensor::{Form, Sensor};

/// Pixels around a row, for what looks at neighbors.
pub(super) const PAD: usize = 16;

/// The last rows of one kind, each at its number modulo their count.
pub(super) struct Plane {
    pub width: usize,
    pub height: usize,
    data: Vec<f32>,
    stride: usize,
    kept: usize,
}

impl Plane {
    fn new(width: usize, height: usize, kept: usize) -> Self {
        let stride = (width + 2 * PAD).next_multiple_of(PART);
        let kept = kept.clamp(1, height.max(1));
        Self {
            width,
            height,
            data: vec![0.0; stride * kept],
            stride,
            kept,
        }
    }

    /// A row that was made, with pixels around it. Its first one is at `PAD`.
    pub fn row(&self, y: usize) -> &[f32] {
        &self.data[y % self.kept * self.stride..][..self.stride]
    }

    fn row_mut(&mut self, y: usize) -> &mut [f32] {
        &mut self.data[y % self.kept * self.stride..][..self.stride]
    }
}

/// Reads rows of sensor data, with black at 0, gray as gray, and the brightest value
/// that green can have at 1.
pub(super) struct Mosaic<'a> {
    data: &'a [u8],
    sensor: &'a Sensor,
    /// For each color, what stored values of blocks mean.
    tables: [Vec<f32>; 3],
}

impl<'a> Mosaic<'a> {
    pub fn new(sensor: &'a Sensor, file: &'a [u8]) -> Option<Self> {
        let pixels = sensor.width as usize * sensor.height as usize;
        let size = match sensor.form {
            Form::Blocks => pixels,
            Form::Plain => pixels * 2,
        };
        let start = usize::try_from(sensor.start).ok()?;
        let data = file.get(start..start.checked_add(size)?)?;
        let values: Vec<u32> = match sensor.form {
            Form::Blocks => curve(sensor.curve),
            Form::Plain => Vec::new(),
        };
        let tables = [0, 1, 2].map(|color| {
            let level = |&value: &u32| Self::level(sensor, value as f32, color);
            values.iter().map(level).collect()
        });
        Some(Self {
            data,
            sensor,
            tables,
        })
    }

    /// Where one color ends, the others do not say anything either: without the limit,
    /// white clouds would get the color of the light.
    fn level(sensor: &Sensor, value: f32, color: usize) -> f32 {
        let scale = sensor.gains[color] / (sensor.white - sensor.black);
        ((value - sensor.black) * scale).min(1.0)
    }

    /// One whole row of the sensor.
    fn read(&self, y: usize, out: &mut [f32]) {
        let width = self.sensor.width as usize;
        let colors = if y.is_multiple_of(2) { [0, 1] } else { [1, 2] };
        match self.sensor.form {
            Form::Blocks => {
                let blocks = self.data[y * width..][..width].as_chunks::<16>().0;
                let tables = colors.map(|color| &self.tables[color][..2048]);
                for (pair, out) in blocks
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .zip(out.as_chunks_mut::<32>().0)
                {
                    for (i, block) in pair.iter().enumerate() {
                        for (n, value) in unpack(*block).into_iter().enumerate() {
                            out[n * 2 + i] = tables[i][value as usize & 2047];
                        }
                    }
                }
            }
            Form::Plain => {
                let row = self.data[y * width * 2..][..width * 2].as_chunks::<4>().0;
                for (pair, out) in row.iter().zip(out.as_chunks_mut::<2>().0) {
                    let values = [[pair[0], pair[1]], [pair[2], pair[3]]].map(u16::from_le_bytes);
                    for i in 0..2 {
                        out[i] = Self::level(self.sensor, values[i] as f32, colors[i]);
                    }
                }
            }
        }
    }
}

/// Values of 11 bits: the largest, the smallest and where they are, then how far the
/// others are above the smallest, in steps that depend on the distance between both.
fn unpack(block: [u8; 16]) -> [u16; 16] {
    let bits = u128::from_le_bytes(block);
    let head = bits as u32;
    let (max, min) = (head & 0x7FF, head >> 11 & 0x7FF);
    let (at_max, at_min) = ((head >> 22 & 15) as usize, (head >> 26 & 15) as usize);
    let distance = max.saturating_sub(min);
    let step = (0..4).take_while(|step| 0x80 << step <= distance).count();
    let mut rest = bits >> 30;
    std::array::from_fn(|i| {
        let value = if i == at_max {
            max
        } else if i == at_min {
            min
        } else {
            let above = (rest as u32 & 0x7F) << step;
            rest >>= 7;
            (min + above).min(0x7FF)
        };
        value as u16
    })
}

/// What the 2048 values in blocks stand for. Steps double at each of the four places.
fn curve(places: [u16; 4]) -> Vec<u32> {
    let ends = places.map(|place| (place as usize >> 2).min(4095));
    let mut value = 0;
    let mut out = Vec::with_capacity(4096);
    out.push(0);
    for i in 1..4096 {
        value += 1 << ends.iter().filter(|&&end| i > end).count();
        out.push(value);
    }
    // One of two, because blocks have no place for the lowest bit.
    out.into_iter().step_by(2).collect()
}

/// Rows of the photo, at the size of the sensor or smaller.
pub(super) struct Lines<'a> {
    mosaic: Mosaic<'a>,
    /// How many pairs of sensor pixels become one, in each direction. 0 for all pixels.
    pairs: usize,
    /// How many are used of each `pairs` rows.
    used: usize,
    /// First sensor pixel, always red.
    left: usize,
    top: usize,

    pub green: Plane,
    /// How far red and blue are above green, at the pixels of the sensor that have the
    /// color. The green there is that which the lens has put elsewhere.
    pub others: [Plane; 2],
    /// Red and blue as they were measured.
    measured: [Plane; 2],
    raw: Plane,
    changes: Plane,

    /// A whole row of the sensor.
    whole: Vec<f32>,
    /// For numbers in between.
    room: [Vec<f32>; 3],
    /// The next row to read, and to make.
    next_raw: usize,
    next_green: usize,
    next_others: [usize; 2],
}

/// Rows of the sensor above and below that one row of green needs: one for the changes
/// next to it, and two for those.
const AROUND: usize = 4;
/// How far, in pixels, red and blue can be from their green.
const APART: f32 = 8.0;
/// Pixels that are worked out together.
pub(super) const PART: usize = 16;

/// Where a place among all sensor pixels is in rows of red or blue, of which each pixel
/// stands for `size` of the sensor.
fn place_of_other(at: f32, color: usize, size: f32) -> f32 {
    // Red is half a pixel to the upper left of the middle of its pair.
    let off = [-0.5, 0.5][color];
    (at + 0.5 - off) / size - 0.5
}

impl<'a> Lines<'a> {
    /// `kept` is how many rows of green have to be there at the same time. `used` can be
    /// less than `pairs`, if noise does not matter.
    pub fn new(mosaic: Mosaic<'a>, pairs: usize, used: usize, kept: usize) -> Self {
        let sensor = mosaic.sensor;
        let crop = sensor.crop;
        // A few more than needed, if there are any.
        let start = |at: u32| (at.saturating_sub(8) & !1) as usize;
        let end = |at: u32, all: u32| ((at + 8).min(all) & !1) as usize;
        let (left, top) = (start(crop.left), start(crop.top));
        let width = end(crop.left + crop.width, sensor.width) - left;
        let height = end(crop.top + crop.height, sensor.height) - top;
        let small = |v: usize| (v / 2 / pairs.max(1)).max(1);
        let (w, h) = (small(width), small(height));
        let whole = pairs == 0;
        let (width, height) = if whole { (width, height) } else { (w, h) };
        let few = |width: usize, kept| Plane::new(if whole { width } else { 0 }, height, kept);
        // Red and blue follow a few rows later.
        let kept = kept + 2 * APART as usize + 4;
        let green = Plane::new(width, height, kept);
        let inner = green.stride - 2 * PAD;
        Self {
            whole: vec![0.0; sensor.width as usize],
            room: [2, 0, 0].map(|more| vec![0.0; inner + more]),
            mosaic,
            pairs,
            used: used.clamp(1, pairs.max(1)),
            left,
            top,
            green,
            others: [(); 2].map(|()| Plane::new(w, h, if whole { kept / 2 + 2 } else { kept })),
            measured: [(); 2].map(|()| Plane::new(w, h, 2 * APART as usize + 4)),
            raw: few(width, 8),
            changes: few(inner * 2 + 2 * PAD, 4),
            next_raw: 0,
            next_green: 0,
            next_others: [0; 2],
        }
    }

    /// Where a pixel of the photo is in the rows of green, red and blue, if `places` are
    /// where the lens has put these colors among all sensor pixels.
    pub fn place(&self, places: [[f32; 2]; 3]) -> [[f32; 2]; 3] {
        let first = [self.left as f32, self.top as f32];
        let [red, green, blue] = places.map(|at| [at[0] - first[0], at[1] - first[1]]);
        let size = 2.0 * self.pairs.max(1) as f32;
        let green = match self.pairs {
            0 => green,
            _ => green.map(|at| (at + 0.5) / size - 0.5),
        };
        [
            green,
            red.map(|at| place_of_other(at, 0, size)),
            blue.map(|at| place_of_other(at, 1, size)),
        ]
    }

    /// Begins with these rows of green, and of red and blue, instead of the first ones. Before
    /// anything was made.
    pub fn start_at(&mut self, green: usize, others: usize) {
        let step = if self.pairs == 0 { 2 } else { 1 };
        // Red and blue look at green around them, which looks at the sensor around it. The
        // colors of the sensor alternate from row to row.
        let first = green.min(others * step).saturating_sub(APART as usize + 2) & !1;
        (self.next_raw, self.next_green) = (first, first);
        self.next_others = [others; 2];
    }

    /// Makes all rows before these that are not there yet.
    pub fn make(&mut self, green: usize, others: usize, field: &Field) {
        let (green, others) = (
            green.min(self.green.height),
            others.min(self.others[0].height),
        );
        while self.next_green < green || self.next_others.iter().any(|&next| next < others) {
            if self.next_green < self.green.height {
                if self.pairs == 0 {
                    self.whole_row();
                } else {
                    self.small_row();
                }
                self.next_green += 1;
            }
            for color in 0..2 {
                while self.other_row(color, field) {}
            }
        }
    }

    /// The next row of red or blue, if the green for it is there.
    fn other_row(&mut self, color: usize, field: &Field) -> bool {
        let y = self.next_others[color];
        let out = &mut self.others[color];
        let (width, height) = (out.width, out.height);
        if y >= height {
            return false;
        }
        let pairs = self.pairs.max(1);
        // Pixels of green for one of red or blue.
        let step = if self.pairs == 0 { 2 } else { 1 };
        let size = 2.0 * pairs as f32;
        let green = &self.green;
        let last = green.height - 1;
        let furthest = (y * step + 2 + APART as usize).min(last);
        if furthest >= self.next_green {
            return false;
        }
        self.next_others[color] += 1;
        let measured = &self.measured[color].row(y)[PAD..][..width];
        let out = out.row_mut(y);
        let off = [-0.5, 0.5][color];
        let sensor_place = |v: usize| (v as f32 + 0.5) * size - 0.5 + off;
        for start in (0..width).step_by(PART) {
            let count = PART.min(width - start);
            // Green is as far away for all of these.
            let at = [
                sensor_place(start) + size * PART as f32 / 2.0 + self.left as f32,
                sensor_place(y) + self.top as f32,
            ];
            let [apart_x, apart_y] = field.apart(at, color);
            let place = |v: usize, apart: f32| {
                let at = sensor_place(v) + apart;
                match self.pairs {
                    0 => at,
                    _ => (at + 0.5) / size - 0.5,
                }
            };
            let far = (y * step) as f32;
            let y = place(y, apart_y).clamp((far - APART).max(0.0), far + APART);
            let y = y.min(last as f32);
            let x = place(start, apart_x) - (start * step) as f32;
            let x = x.clamp(-APART, APART) + (PAD + start * step) as f32;
            let (left, top) = (x as usize, y as usize);
            let (across, down) = (x - left as f32, y - top as f32);
            let rows = [top, (top + 1).min(last)].map(|y| green.row(y));
            let shares = [
                (1.0 - across) * (1.0 - down),
                across * (1.0 - down),
                (1.0 - across) * down,
                across * down,
            ];
            let out = &mut out[PAD + start..][..count];
            let measured = &measured[start..][..count];
            let [a, b] = rows;
            for (i, (out, measured)) in out.iter_mut().zip(measured).enumerate() {
                let at = left + i * step;
                let green = a[at] * shares[0]
                    + a[at + 1] * shares[1]
                    + b[at] * shares[2]
                    + b[at + 1] * shares[3];
                *out = measured - green;
            }
        }
        repeat(out, width);
        true
    }

    fn small_row(&mut self) {
        let y = self.next_green;
        let (pairs, used) = (self.pairs, self.used);
        self.green.row_mut(y).fill(0.0);
        let scale = 1.0 / (pairs * used) as f32;
        for (line, own) in self.measured.iter_mut().enumerate() {
            let own = own.row_mut(y);
            own.fill(0.0);
            for part in 0..used {
                // Spread over the height of the row.
                let pair = y * pairs + part * pairs / used;
                self.mosaic
                    .read(self.top + pair * 2 + line, &mut self.whole);
                let from = &self.whole[self.left..][..self.green.width * pairs * 2];
                let out = own[PAD..].iter_mut().zip(&mut self.green.row_mut(y)[PAD..]);
                for (from, (own, green)) in from.chunks_exact(pairs * 2).zip(out) {
                    let mut sums = [0.0; 2];
                    for pair in from.as_chunks::<2>().0 {
                        sums[0] += pair[line];
                        sums[1] += pair[1 - line];
                    }
                    *own += sums[0] * scale;
                    *green += sums[1] * scale * 0.5;
                }
            }
        }
        let width = self.green.width;
        repeat(self.green.row_mut(y), width);
    }

    fn whole_row(&mut self) {
        while self.next_raw < self.next_green + 2 * AROUND {
            self.advance();
        }
    }

    /// Reads the next row of the sensor, and works out what can be known with it. Rows
    /// are numbered from `AROUND` rows before the first; those are mirrored, which keeps
    /// their colors.
    fn advance(&mut self) {
        let next = self.next_raw;
        self.next_raw += 1;
        let (width, last) = (self.green.width, self.green.height - 1);
        let mut inside = next.abs_diff(AROUND);
        if inside > last {
            inside = (2 * last).saturating_sub(inside);
        }
        self.mosaic.read(self.top + inside, &mut self.whole);
        let whole = &self.whole[self.left..][..width];
        let row = self.raw.row_mut(next);
        row[PAD..PAD + width].copy_from_slice(whole);
        mirror(row, width);
        if (AROUND..=last + AROUND).contains(&next) {
            let color = inside % 2;
            let own = &mut self.measured[color].row_mut(inside / 2)[PAD..];
            for (own, pair) in own.iter_mut().zip(whole.as_chunks::<2>().0) {
                *own = pair[color];
            }
        }
        if next >= 4 {
            let rows = [0, 1, 2, 3, 4].map(|i| self.raw.row(next - 4 + i));
            find_changes(rows, self.changes.row_mut(next - 2));
        }
        let y = next.wrapping_sub(3);
        if next >= 3 + AROUND && y <= last + AROUND {
            let rows = [0, 1, 2, 3, 4].map(|i| self.raw.row(y - 2 + i));
            let changes = [0, 1, 2].map(|i| self.changes.row(y - 1 + i));
            // Red is in even rows, and green beside it at odd places.
            let red_row = y.is_multiple_of(2);
            let green = self.green.row_mut(y - AROUND);
            find_green(rows, changes, red_row, green, &mut self.room);
            mirror(green, width);
        }
    }
}

/// How much changes across and down at each pixel of the middle row, one after the other.
fn find_changes(rows: [&[f32]; 5], out: &mut [f32]) {
    let stride = rows[0].len();
    let (across, down) = out.split_at_mut(stride);
    let count = stride - 4;
    let [a, b, c, d, e] = [0, 1, 2, 3, 4].map(|i| &rows[2][i..][..count]);
    for (x, out) in across[2..][..count].iter_mut().enumerate() {
        *out = (b[x] - d[x]).abs() + (2.0 * c[x] - a[x] - e[x]).abs();
    }
    let [a, b, c, d, e] = rows.map(|row| &row[2..][..count]);
    for (x, out) in down[2..][..count].iter_mut().enumerate() {
        *out = (b[x] - d[x]).abs() + (2.0 * c[x] - a[x] - e[x]).abs();
    }
}

/// Adds up three rows and three pixels of each.
fn sum_around(rows: [&[f32]; 3], columns: &mut [f32], out: &mut [f32]) {
    let count = out.len();
    let columns = &mut columns[..count + 2];
    let [a, b, c] = rows.map(|row| &row[PAD - 1..][..count + 2]);
    for (x, out) in columns.iter_mut().enumerate() {
        *out = a[x] + b[x] + c[x];
    }
    let [a, b, c] = [0, 1, 2].map(|i| &columns[i..][..count]);
    for (x, out) in out.iter_mut().enumerate() {
        *out = a[x] + b[x] + c[x];
    }
}

/// Guesses green where the sensor has another color, mostly along the direction in which
/// less changes.
fn find_green(
    rows: [&[f32]; 5],
    changes: [&[f32]; 3],
    red_row: bool,
    green: &mut [f32],
    room: &mut [Vec<f32>; 3],
) {
    let stride = rows[0].len();
    let count = stride - 2 * PAD;
    let [columns, across, down] = room;
    sum_around(changes.map(|row| &row[..stride]), columns, across);
    sum_around(changes.map(|row| &row[stride..]), columns, down);
    let (across, down) = (&across[..count], &down[..count]);
    let [a, b, c, d, e] = [0, 1, 2, 3, 4].map(|i| &rows[2][PAD - 2 + i..][..count]);
    let [f, g, _, h, i] = rows.map(|row| &row[PAD..][..count]);
    let green = &mut green[PAD..][..count];
    for (x, out) in green.iter_mut().enumerate() {
        let (h2, v2) = (across[x] * across[x] + 1e-9, down[x] * down[x] + 1e-9);
        let row = (b[x] + d[x]) * 0.5 + (2.0 * c[x] - a[x] - e[x]) * 0.25;
        let column = (g[x] + h[x]) * 0.5 + (2.0 * c[x] - f[x] - i[x]) * 0.25;
        *out = (row * v2 + column * h2) / (h2 + v2);
    }
    for x in (red_row as usize..count).step_by(2) {
        green[x] = c[x];
    }
}

/// Fills the pixels around a row, without repeating the outermost ones.
fn mirror(row: &mut [f32], width: usize) {
    let last = PAD + width - 1;
    for i in 1..=PAD {
        row[PAD - i] = row[PAD + i];
        row[last + i] = row[last - i];
    }
}

/// Fills the pixels around a row with the outermost ones.
fn repeat(row: &mut [f32], width: usize) {
    let last = PAD + width - 1;
    let (first, end) = (row[PAD], row[last]);
    row[..PAD].fill(first);
    row[last + 1..].fill(end);
}
