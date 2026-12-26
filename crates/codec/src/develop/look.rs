//! Makes a developed picture look like the one that the camera has made of it.

use crate::image::Image;

/// Brightness is looked up in a table with this many steps, over the square root of the
/// light, which is finer where it is dark.
const KNOTS: usize = 64;
const TABLE: usize = 1 << 14;

/// How light becomes brightness, at `KNOTS + 1` places over the square root of light.
type Tone = [f32; KNOTS + 1];

pub(super) struct Look {
    /// From colors of the sensor to those of the picture.
    matrix: [[f32; 3]; 3],
    table: Box<[u8; TABLE]>,
}

/// Pixels that are compared: colors of the sensor, colors of the preview, and how much
/// they count.
struct Cell {
    light: [f32; 3],
    shown: [f32; 3],
    weight: f32,
}

impl Look {
    /// For photos without a preview that helps.
    pub fn usual(matrix: [[f32; 3]; 3]) -> Self {
        Self::new(matrix, &usual_tone())
    }

    fn new(matrix: [[f32; 3]; 3], tone: &Tone) -> Self {
        let mut table = Box::new([0; TABLE]);
        for (i, shown) in table.iter_mut().enumerate() {
            *shown = (at(tone, i as f32 / (TABLE - 1) as f32) + 0.5) as u8;
        }
        Self { matrix, table }
    }

    pub fn apply<const N: usize>(&self, light: [&[f32]; 3], out: &mut [u8]) {
        const PART: usize = 64;
        // Above this, numbers have no places for fractions, and the last bits are the
        // whole number. Unlike the usual conversion, this is done for many at once.
        const WHOLE: f32 = (1 << 23) as f32;
        let table: &[u8; TABLE] = &self.table;
        let mut parts = [[0u32; PART]; 3];
        let pixels = out.as_chunks_mut::<N>().0;
        for (at, out) in (0..).step_by(PART).zip(pixels.chunks_mut(PART)) {
            let [red, green, blue] = light.map(|row| &row[at..][..out.len()]);
            for (part, m) in parts.iter_mut().zip(&self.matrix) {
                for (i, part) in part[..out.len()].iter_mut().enumerate() {
                    let (r, g, b) = (red[i].min(1.0), green[i].min(1.0), blue[i].min(1.0));
                    let value = (m[0] * r + m[1] * g + m[2] * b) * TABLE as f32;
                    let value = value.max(0.0).min((TABLE - 1) as f32);
                    *part = (value + WHOLE).to_bits();
                }
            }
            for (i, out) in out.iter_mut().enumerate() {
                for c in 0..3 {
                    out[c] = table[parts[c][i] as usize % TABLE];
                }
            }
        }
    }

    /// `None` if the preview says too little.
    pub fn fit(light: &[Vec<f32>; 3], preview: &Image, usual: [[f32; 3]; 3]) -> Option<Self> {
        let cells = cells(light, preview)?;
        let mut matrix = usual;
        let mut tone = fit_tone(&cells, &matrix)?;
        for _ in 0..4 {
            matrix = fit_matrix(&cells, &tone, &usual);
            tone = fit_tone(&cells, &matrix)?;
        }
        Some(Self::new(matrix, &tone))
    }
}

/// Where a curve is for this much light.
fn at(tone: &Tone, light: f32) -> f32 {
    let place = light.clamp(0.0, 1.0).sqrt() * KNOTS as f32;
    let low = (place as usize).min(KNOTS - 1);
    tone[low] + (tone[low + 1] - tone[low]) * (place - low as f32)
}

/// How much light gives this brightness.
fn light_for(tone: &Tone, shown: f32) -> f32 {
    let high = tone.partition_point(|&v| v < shown).clamp(1, KNOTS);
    let (from, to) = (tone[high - 1], tone[high]);
    let part = ((shown - from) / (to - from).max(1e-3)).clamp(0.0, 1.0);
    let root = (high as f32 - 1.0 + part) / KNOTS as f32;
    root * root
}

fn usual_tone() -> Tone {
    std::array::from_fn(|i| {
        let root = i as f32 / KNOTS as f32;
        let light = root * root;
        let c = 1.0 - (-3.2 * light).exp() * (1.0 - light);
        255.0
            * if c <= 0.0031308 {
                c * 12.92
            } else {
                1.055 * c.powf(1.0 / 2.4) - 0.055
            }
    })
}

fn mixed(matrix: &[[f32; 3]; 3], light: &[f32; 3]) -> [f32; 3] {
    matrix.map(|row| row[0] * light[0] + row[1] * light[1] + row[2] * light[2])
}

fn cells(light: &[Vec<f32>; 3], preview: &Image) -> Option<Vec<Cell>> {
    let width = preview.width as usize;
    let pixels = preview.rgb.as_chunks::<3>().0;
    let green = &light[1];
    if green.len() != pixels.len() || width < 8 || preview.height < 8 {
        return None;
    }
    let mut out = Vec::new();
    for y in 1..preview.height as usize - 1 {
        for x in 1..width - 1 {
            let i = y * width + x;
            // At edges, both show different things if they are not exactly alike.
            let around = [i - 1, i + 1, i - width, i + width].map(|i| green[i]);
            let most = around.iter().fold(green[i], |a, &b| a.max(b));
            let least = around.iter().fold(green[i], |a, &b| a.min(b));
            let edge = (most - least) / (most + 0.002);
            out.push(Cell {
                light: [0, 1, 2].map(|c| light[c][i].min(1.0)),
                shown: pixels[i].map(f32::from),
                weight: 1.0 / (1.0 + 40.0 * edge * edge),
            });
        }
    }
    Some(out)
}

/// The curve that brings light closest to the preview. It never falls.
fn fit_tone(cells: &[Cell], matrix: &[[f32; 3]; 3]) -> Option<Tone> {
    let mut sums = [[0f32; 3]; KNOTS + 1];
    for cell in cells {
        let light = mixed(matrix, &cell.light);
        for (&light, &shown) in light.iter().zip(&cell.shown) {
            let root = light.clamp(0.0, 1.0).sqrt() * KNOTS as f32;
            let knot = root.round() as usize;
            let sum = &mut sums[knot];
            sum[0] += cell.weight;
            sum[1] += cell.weight * shown;
            sum[2] += cell.weight * root;
        }
    }
    let usual = usual_tone();
    // How much brighter than usual each part is. Parts without any light in this photo
    // follow from those beside them.
    let known: Vec<(f32, f32)> = (0..=KNOTS)
        .filter(|&i| sums[i][0] > 3.0)
        .map(|i| {
            let [weight, shown, root] = sums[i];
            let root = root / weight / KNOTS as f32;
            (
                root * KNOTS as f32,
                shown / weight / at(&usual, root * root).max(1.0),
            )
        })
        .collect();
    if known.len() < 4 {
        return None;
    }
    let mut tone: Tone = std::array::from_fn(|i| {
        let place = i as f32;
        let high = known.partition_point(|(at, _)| *at < place);
        let ratio = if high == 0 {
            known[0].1
        } else if high == known.len() {
            known[high - 1].1
        } else {
            let ((a, from), (b, to)) = (known[high - 1], known[high]);
            from + (to - from) * (place - a) / (b - a).max(1e-3)
        };
        (usual[i] * ratio).clamp(0.0, 255.0)
    });
    // Neighbors that fall are replaced by their mean.
    let mut parts: Vec<(f32, usize)> = Vec::new();
    for value in tone {
        let mut part = (value, 1);
        while let Some(last) = parts.last().filter(|last| last.0 > part.0) {
            let count = last.1 + part.1;
            let sum = last.0 * last.1 as f32 + part.0 * part.1 as f32;
            part = (sum / count as f32, count);
            parts.pop();
        }
        parts.push(part);
    }
    let values = parts
        .into_iter()
        .flat_map(|(value, count)| (0..count).map(move |_| value));
    for (out, value) in tone.iter_mut().zip(values) {
        *out = value;
    }
    Some(tone)
}

/// The colors that bring light closest to the preview, but close to those that the
/// camera names. Gray stays gray.
fn fit_matrix(cells: &[Cell], tone: &Tone, usual: &[[f32; 3]; 3]) -> [[f32; 3]; 3] {
    let mut out = *usual;
    for (c, row) in out.iter_mut().enumerate() {
        let (a, b) = ((c + 1) % 3, (c + 2) % 3);
        // Two unknown numbers: how much of the other two colors is mixed in.
        let (mut aa, mut ab, mut bb, mut at, mut bt) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for cell in cells {
            let shown = cell.shown[c];
            if !(6.0..245.0).contains(&shown) || cell.light.iter().any(|&v| v >= 0.98) {
                continue;
            }
            let (x, y) = (cell.light[a] - cell.light[c], cell.light[b] - cell.light[c]);
            let target = light_for(tone, shown) - cell.light[c];
            // Differences count as they are seen, less where it is bright.
            let weight = cell.weight / (0.02 + cell.light[c].max(0.0)).powf(1.2);
            aa += weight * x * x;
            ab += weight * x * y;
            bb += weight * y * y;
            at += weight * x * target;
            bt += weight * y * target;
        }
        // Pulls towards the usual ones, if the photo has little color.
        let pull = cells.len() as f32 * 1e-4;
        aa += pull;
        bb += pull;
        at += pull * usual[c][a];
        bt += pull * usual[c][b];
        let whole = aa * bb - ab * ab;
        if whole > 1e-9 {
            let limit = |v: f32, usual: f32| v.clamp(usual - 0.6, usual + 0.6);
            row[a] = limit((at * bb - bt * ab) / whole, usual[c][a]);
            row[b] = limit((bt * aa - at * ab) / whole, usual[c][b]);
            row[c] = 1.0 - row[a] - row[b];
        }
    }
    out
}
