//! Makes `data/places.bin` from the files of GeoNames.
//!
//!     cargo run --release -p memories-places --example make_table -- FOLDER crates/places/data/places.bin
//!
//! FOLDER holds `cities1000.txt` (unpacked), `admin1CodesASCII.txt` and
//! `countryInfo.txt` from <https://download.geonames.org/export/dump/>. If that cannot
//! be reached, `tools/from_packages.py` makes them from other packages.

#![allow(clippy::disallowed_methods)]

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

/// Position of each name. Equal ones are stored once.
#[derive(Default)]
struct Names {
    data: Vec<u8>,
    known: HashMap<String, u32>,
}

impl Names {
    fn add(&mut self, name: &str) -> u32 {
        let mut name = name.trim().to_owned();
        while name.len() > 255 {
            name.pop();
        }
        let data = &mut self.data;
        *self.known.entry(name).or_insert_with_key(|name| {
            let position = data.len() as u32;
            data.push(name.len() as u8);
            data.extend(name.bytes());
            position
        })
    }
}

/// The same for a state in every version of the data.
fn state_key(code: &str) -> i64 {
    let hash = code.bytes().fold(0xCBF2_9CE4_8422_2325u64, |hash, byte| {
        (hash ^ byte as u64).wrapping_mul(0x0100_0000_01B3)
    });
    1 << 62 | (hash >> 8) as i64
}

/// Kilometers from the middle of a city that belong to it, times the root of its
/// people: 12 for Paris, 24 for New York, 2.5 for 100,000 people.
const REACH: f64 = 0.008;
/// Within this distance, a place named after a large city is a part of it, such as
/// "Paris 16 Passy".
const NAMED_AFTER_KM: f64 = 25.0;

struct Large {
    name: String,
    country: String,
    at: [f64; 2],
    people: f64,
}

impl Large {
    fn away(&self, at: [f64; 2]) -> f64 {
        let narrower = at[0].to_radians().cos();
        111.195 * (self.at[0] - at[0]).hypot((self.at[1] - at[1]) * narrower)
    }
}

fn main() {
    let mut arguments = std::env::args().skip(1);
    let (Some(folder), Some(out)) = (arguments.next(), arguments.next()) else {
        eprintln!("needs a folder with the files of GeoNames, and where to write the table");
        std::process::exit(2);
    };
    let read = |name: &str| {
        let path = Path::new(&folder).join(name);
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
    };
    let lines = |text: &str| -> Vec<Vec<String>> {
        let lines = text.lines().filter(|line| !line.starts_with('#'));
        let split = |line: &str| line.split('\t').map(str::to_owned).collect();
        lines.map(split).collect()
    };
    let mut names = Names::default();
    let mut countries = Vec::new();
    let mut country_index = HashMap::new();
    for line in lines(&read("countryInfo.txt")) {
        let code = |text: &str| -> [u8; 2] { text.as_bytes().try_into().expect("two letters") };
        country_index.insert(line[0].clone(), countries.len() as u8);
        countries.push((code(&line[0]), code(&line[8]), names.add(&line[4])));
    }
    let state_names: HashMap<String, String> = lines(&read("admin1CodesASCII.txt"))
        .into_iter()
        .map(|line| (line[0].clone(), line[1].clone()))
        .collect();

    // Those that places are in, also if they have no name.
    let mut states: Vec<(i64, u8, u32)> = Vec::new();
    let mut state_index: HashMap<String, u16> = HashMap::new();
    let mut cells: BTreeMap<usize, Vec<Vec<u8>>> = BTreeMap::new();
    let mut count = 0u32;
    let all = lines(&read("cities1000.txt"));
    let degrees = |text: &str| text.parse::<f64>().expect("a coordinate");
    let people = |line: &[String]| line[14].parse::<f64>().unwrap_or(0.0);
    let at = |line: &[String]| [degrees(&line[4]), degrees(&line[5])];
    let is_large = |line: &&Vec<String>| people(line) >= 100_000.0 && line[7] != "PPLX";
    let large = all.iter().filter(is_large).map(|line| Large {
        name: line[1].clone(),
        country: line[8].clone(),
        at: at(line),
        people: people(line),
    });
    let large: Vec<Large> = large.collect();
    for line in &all {
        let (latitude, longitude) = (degrees(&line[4]) + 90.0, degrees(&line[5]) + 180.0);
        // The farthest north and east are parts of the last cells.
        let row = (latitude.floor() as usize).min(179);
        let column = (longitude.floor() as usize).min(359);
        let within = |v: f64, cell: usize| ((v - cell as f64) * 65536.0).min(65535.0) as u16;
        let code = format!("{}.{}", line[8], line[10]);
        let state = *state_index.entry(code).or_insert_with_key(|code| {
            let name = state_names.get(code).filter(|name| !name.is_empty());
            let name = name.map_or(u32::MAX, |name| names.add(name));
            states.push((state_key(code), country_index[&line[8]], name));
            u16::try_from(states.len() - 1).expect("few states")
        });
        let around = || large.iter().filter(|city| city.country == line[8]);
        let named_after = around().any(|city| {
            let rest = line[1].strip_prefix(city.name.as_str());
            rest.is_some_and(|rest| rest.starts_with(' ') && rest.contains(char::is_numeric))
                && city.away(at(line)) < NAMED_AFTER_KM
        });
        let part = line[7] == "PPLX" || named_after;
        // Districts and suburbs of a much larger one are not cities of their own.
        let inside = |city: &Large| {
            city.people > 3.0 * people(line) && city.away(at(line)) < REACH * city.people.sqrt()
        };
        let large = people(line) >= 100_000.0 && !around().any(inside);
        let mut place = Vec::new();
        place.extend(within(latitude, row).to_le_bytes());
        place.extend(within(longitude, column).to_le_bytes());
        place.extend(line[0].parse::<u32>().expect("a number").to_le_bytes());
        place.extend(names.add(&line[1]).to_le_bytes());
        place.extend(state.to_le_bytes());
        place.push(part as u8 | (large as u8) << 1);
        cells.entry(row * 360 + column).or_default().push(place);
        count += 1;
    }

    let mut table = b"places1\0".to_vec();
    for number in [count, states.len() as u32, countries.len() as u32] {
        table.extend(number.to_le_bytes());
    }
    let mut before = 0u32;
    for cell in 0..=360 * 180 {
        table.extend(before.to_le_bytes());
        before += cells.get(&cell).map_or(0, |places| places.len() as u32);
    }
    for places in cells.values_mut() {
        places.sort_unstable();
        table.extend(places.concat());
    }
    for (key, country, name) in &states {
        table.extend(key.to_le_bytes());
        table.push(*country);
        table.extend(name.to_le_bytes());
    }
    for (code, continent, name) in &countries {
        table.extend(code);
        table.extend(continent);
        table.extend(name.to_le_bytes());
    }
    table.extend(&names.data);
    std::fs::write(&out, &table).expect("the table can be written");
    println!(
        "{count} places, {} states, {} countries: {} bytes",
        states.len(),
        countries.len(),
        table.len()
    );
}
