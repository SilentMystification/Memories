//! Coasts, borders, countries and cities, for a map that needs no network.
//!
//! `data/map.bin` is made by `tools/make_map.mjs`. Coasts and borders are from Natural Earth
//! (public domain), cities from GeoNames (CC BY 4.0). All numbers are little-endian. After
//! eight bytes that name the form come two levels, the coarse one first:
//! - `u32`: number of points, lines, areas, and corners of triangles
//! - three parts, each with its length in bytes before it, of numbers with 7 bits per byte:
//!   the points as differences to the one before; for each line twice its number of points, and
//!   one more for a border; for each area its number of triangles and their corners
//!
//! Then the countries and the cities, each with their number before them, the most important
//! first: `u32` for x, y, and width or twice the population, and the name after its length.

use std::ops::Range;

static DATA: &[u8] = include_bytes!("../data/map.bin");
const MAGIC: &[u8; 8] = b"map1\0\0\0\0";

/// The world is a square with this side, in the projection of Mercator.
pub const SIDE: u32 = 1 << 18;

/// To be shown on the map.
pub const CREDIT: &str = "Natural Earth, GeoNames";

/// Left, top, right, bottom.
pub type Bounds = [u32; 4];

const NOTHING: Bounds = [u32::MAX, u32::MAX, 0, 0];

fn include(bounds: &mut Bounds, [x, y]: [u32; 2]) {
    let [left, top, right, bottom] = *bounds;
    *bounds = [left.min(x), top.min(y), right.max(x), bottom.max(y)];
}

/// A line along points that follow each other.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub points: Range<u32>,
    /// Between two countries, and not a coast.
    pub border: bool,
}

/// A piece of land.
#[derive(Clone, Debug, PartialEq)]
pub struct Area {
    /// Its part of [`Level::corners`].
    pub corners: Range<u32>,
    pub bounds: Bounds,
}

/// The land with some amount of detail.
#[derive(Debug, Default, PartialEq)]
pub struct Level {
    pub points: Vec<[u32; 2]>,
    pub lines: Vec<Line>,
    pub areas: Vec<Area>,
    /// Positions in `points`, three for each triangle.
    pub corners: Vec<u32>,
}

#[derive(Debug, PartialEq)]
pub struct Country {
    pub name: String,
    pub at: [u32; 2],
    /// About how wide it is.
    pub width: u32,
}

#[derive(Debug, PartialEq)]
pub struct City {
    pub name: String,
    pub at: [u32; 2],
    pub people: u32,
    pub capital: bool,
}

#[derive(Debug, Default, PartialEq)]
pub struct Map {
    /// The coarse one for all of the world, and the fine one.
    pub levels: [Level; 2],
    /// The largest first.
    pub countries: Vec<Country>,
    /// Those with the most people first.
    pub cities: Vec<City>,
}

/// Where a place is on the map, from 0 to 1. From millionths of a degree, latitude first.
pub fn project([latitude, longitude]: [i32; 2]) -> [f64; 2] {
    let sin = (latitude as f64 / 1e6)
        .to_radians()
        .sin()
        .clamp(-0.9999, 0.9999);
    let y = 0.5 - ((1.0 + sin) / (1.0 - sin)).ln() / (4.0 * std::f64::consts::PI);
    let x = (longitude as f64 / 1e6 + 180.0) / 360.0;
    [x, y].map(|v| v.clamp(0.0, 1.0))
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (now, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(now)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn part(&mut self) -> Option<Self> {
        let length = self.u32()?;
        Some(Self(self.take(length as usize)?))
    }

    fn number(&mut self) -> Option<u32> {
        let mut out = 0;
        for shift in (0..32).step_by(7) {
            let byte = self.take(1)?[0];
            out |= u32::from(byte & 0x7F) << shift;
            if byte < 0x80 {
                return Some(out);
            }
        }
        None
    }

    /// Adds one that can be negative.
    fn add_to(&mut self, value: u32) -> Option<u32> {
        let n = self.number()?;
        let half = n / 2;
        match n % 2 {
            0 => value.checked_add(half),
            _ => value.checked_sub(half + 1),
        }
    }

    fn text(&mut self) -> Option<String> {
        let length = self.take(1)?[0];
        String::from_utf8(self.take(length.into())?.to_vec()).ok()
    }

    /// With room for that many, but never more than there are bytes.
    fn room<T>(&self, count: u32) -> Vec<T> {
        Vec::with_capacity((count as usize).min(self.0.len()))
    }

    fn level(&mut self) -> Option<Level> {
        let [points, lines, areas, corners] = [self.u32()?, self.u32()?, self.u32()?, self.u32()?];
        let mut out = Level::default();
        let mut part = self.part()?;
        out.points = part.room(points);
        let mut at = [0, 0];
        for _ in 0..points {
            at = [part.add_to(at[0])?, part.add_to(at[1])?];
            if at.iter().any(|v| *v > SIDE) {
                return None;
            }
            out.points.push(at);
        }
        let mut part = self.part()?;
        out.lines = part.room(lines);
        let mut first = 0;
        for _ in 0..lines {
            let n = part.number()?;
            let end = first + n / 2;
            let border = n % 2 == 1;
            out.lines.push(Line {
                points: first..end,
                border,
            });
            first = end;
        }
        if first != points {
            return None;
        }
        let mut part = self.part()?;
        out.areas = part.room(areas);
        out.corners = part.room(corners);
        for _ in 0..areas {
            let from = out.corners.len() as u32;
            let mut bounds = NOTHING;
            let mut a = 0;
            for _ in 0..part.number()? {
                a = part.add_to(a)?;
                let corners = [0, part.number()?, part.number()?];
                for corner in corners {
                    let corner = a.checked_add(corner)?;
                    include(&mut bounds, *out.points.get(corner as usize)?);
                    out.corners.push(corner);
                }
            }
            out.areas.push(Area {
                corners: from..out.corners.len() as u32,
                bounds,
            });
        }
        Some(out)
    }

    fn map(&mut self) -> Option<Map> {
        if self.take(8)? != MAGIC {
            return None;
        }
        let levels = [self.level()?, self.level()?];
        let count = self.u32()?;
        let mut countries = self.room(count);
        for _ in 0..count {
            countries.push(Country {
                at: [self.u32()?, self.u32()?],
                width: self.u32()?,
                name: self.text()?,
            });
        }
        let count = self.u32()?;
        let mut cities = self.room(count);
        for _ in 0..count {
            let at = [self.u32()?, self.u32()?];
            let people = self.u32()?;
            cities.push(City {
                at,
                people: people / 2,
                capital: people % 2 == 1,
                name: self.text()?,
            });
        }
        Some(Map {
            levels,
            countries,
            cities,
        })
    }
}

impl Map {
    /// Takes some hundredths of a second, so not on the thread of the UI. Empty if the table is
    /// damaged, which a test makes sure it is not.
    pub fn load() -> Self {
        Reader(DATA).map().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether a place is on land.
    fn is_land(level: &Level, at: [i32; 2]) -> bool {
        let p = project(at).map(|v| v * SIDE as f64);
        let side = |a: [f64; 2], b: [f64; 2]| {
            (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
        };
        level.corners.chunks(3).any(|corners| {
            let [a, b, c] = [0, 1, 2].map(|i| level.points[corners[i] as usize].map(f64::from));
            let sides = [side(a, b), side(b, c), side(c, a)];
            sides.iter().all(|s| *s > 0.0) || sides.iter().all(|s| *s < 0.0)
        })
    }

    #[test]
    fn land_and_water_are_where_they_should_be() {
        let map = Map::load();
        for level in &map.levels {
            for land in [
                [48_137_000, 11_575_000],
                [-33_000_000, 146_000_000],
                [64_900_000, -18_500_000],
                [-80_000_000, 20_000_000],
                [40_000_000, -100_000_000],
                // On both sides of the date line.
                [66_500_000, 178_000_000],
                [66_500_000, -173_000_000],
            ] {
                assert!(is_land(level, land), "{land:?}");
            }
            for water in [
                [30_000_000, -40_000_000],
                [0, 0],
                [35_000_000, 18_000_000],
                // The Caspian Sea is not land.
                [42_000_000, 50_500_000],
                [-40_000_000, 100_000_000],
            ] {
                assert!(!is_land(level, water), "{water:?}");
            }
            // Nothing goes around the whole world, except in the south.
            for corners in level.corners.chunks(3) {
                let at = [0, 1, 2].map(|i| level.points[corners[i] as usize]);
                let x = at.map(|[x, _]| x);
                let wide = x.iter().max().unwrap() - x.iter().min().unwrap();
                assert!(wide < SIDE / 2 || at[0][1] > SIDE / 4 * 3, "{at:?}");
            }
            let lines: u32 = level
                .lines
                .iter()
                .map(|line| line.points.len() as u32)
                .sum();
            assert_eq!(lines as usize, level.points.len());
            assert!(level.lines.iter().any(|line| line.border));
        }
        assert!(map.levels[1].points.len() > 4 * map.levels[0].points.len());
    }

    #[test]
    fn cities_and_countries_have_their_names_and_places() {
        let map = Map::load();
        // In this projection, those near the poles are large.
        let first = map.countries[..4]
            .iter()
            .map(|country| country.name.as_str());
        assert!(first.into_iter().any(|name| name == "Russia"));
        assert!(map.countries.len() > 200);
        let paris = map.cities.iter().find(|city| city.name == "Paris").unwrap();
        assert!(paris.capital && paris.people > 2_000_000);
        let expected = project([48_853_000, 2_349_000]);
        for (at, expected) in paris.at.iter().zip(expected) {
            assert!((f64::from(*at) / f64::from(SIDE) - expected).abs() < 1e-4);
        }
        assert!(map.cities.is_sorted_by(|a, b| a.people >= b.people));
    }

    #[test]
    fn places_are_projected() {
        assert_eq!(project([0, 0]), [0.5, 0.5]);
        assert_eq!(project([0, -180_000_000])[0], 0.0);
        let [x, y] = project([85_051_129, 180_000_000]);
        assert!((x - 1.0).abs() < 1e-9 && y.abs() < 1e-6, "{x} {y}");
        assert!(project([90_000_000, 0])[1] >= 0.0);
        assert!(project([i32::MIN, i32::MAX])
            .iter()
            .all(|v| (0.0..=1.0).contains(v)));
    }

    #[test]
    fn a_damaged_table_is_no_map() {
        assert!(Reader(DATA).map().is_some());
        for end in [0, 7, 30, 1000, DATA.len() / 2, DATA.len() - 1] {
            assert_eq!(Reader(&DATA[..end]).map(), None, "{end}");
        }
        let mut broken = DATA.to_vec();
        for i in (24..broken.len()).step_by(997) {
            broken[i] ^= 0xFF;
        }
        // Whatever comes out, it does not panic.
        let _ = Reader(&broken).map();
    }
}
