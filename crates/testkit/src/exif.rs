/// The few EXIF fields the tests need. `taken` is `YYYY:MM:DD HH:MM:SS`.
pub struct Exif<'a> {
    pub make: &'a str,
    pub model: &'a str,
    pub taken: &'a str,
    pub orientation: u16,
    /// Latitude and longitude in degrees.
    pub gps: Option<[f64; 2]>,
}

const ASCII: u16 = 2;
const SHORT: u16 = 3;
const LONG: u16 = 4;
const RATIONAL: u16 = 5;

fn entry(out: &mut Vec<u8>, tag: u16, kind: u16, count: u32, value: [u8; 4]) {
    out.extend(tag.to_le_bytes());
    out.extend(kind.to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend(value);
}

fn ascii_entry(out: &mut Vec<u8>, data: &mut Vec<u8>, data_start: u32, tag: u16, text: &str) {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    let count = bytes.len() as u32;
    let value = if bytes.len() <= 4 {
        bytes.resize(4, 0);
        [bytes[0], bytes[1], bytes[2], bytes[3]]
    } else {
        let offset = data_start + data.len() as u32;
        data.extend(bytes);
        if data.len() % 2 == 1 {
            data.push(0);
        }
        offset.to_le_bytes()
    };
    entry(out, tag, ASCII, count, value);
}

impl Exif<'_> {
    /// Payload of a JPEG APP1 segment, including the `Exif` prefix.
    pub fn to_app1(&self) -> Vec<u8> {
        const IFD0: u32 = 8;
        let entries = 4 + self.gps.is_some() as u16;
        let exif_ifd = IFD0 + 2 + entries as u32 * 12 + 4;
        let gps_ifd = exif_ifd + 2 + 12 + 4;
        let start = gps_ifd + self.gps.map_or(0, |_| 2 + 4 * 12 + 4);

        let mut out = b"II*\0".to_vec();
        out.extend(IFD0.to_le_bytes());
        let mut data = Vec::new();

        out.extend(entries.to_le_bytes());
        ascii_entry(&mut out, &mut data, start, 0x010F, self.make);
        ascii_entry(&mut out, &mut data, start, 0x0110, self.model);
        let [lo, hi] = self.orientation.to_le_bytes();
        entry(&mut out, 0x0112, SHORT, 1, [lo, hi, 0, 0]);
        entry(&mut out, 0x8769, LONG, 1, exif_ifd.to_le_bytes());
        if self.gps.is_some() {
            entry(&mut out, 0x8825, LONG, 1, gps_ifd.to_le_bytes());
        }
        out.extend(0u32.to_le_bytes());

        out.extend(1u16.to_le_bytes());
        ascii_entry(&mut out, &mut data, start, 0x9003, self.taken);
        out.extend(0u32.to_le_bytes());

        if let Some([latitude, longitude]) = self.gps {
            out.extend(4u16.to_le_bytes());
            let directions = [
                if latitude < 0.0 { b'S' } else { b'N' },
                if longitude < 0.0 { b'W' } else { b'E' },
            ];
            for (i, degrees) in [latitude, longitude].into_iter().enumerate() {
                let tag = 2 * i as u16;
                entry(&mut out, tag + 1, ASCII, 2, [directions[i], 0, 0, 0]);
                let offset = start + data.len() as u32;
                entry(&mut out, tag + 2, RATIONAL, 3, offset.to_le_bytes());
                // Whole degrees and minutes, and hundredths of seconds, as cameras do.
                let hundredths = (degrees.abs() * 360_000.0).round() as u32;
                let parts = [
                    (hundredths / 360_000, 1),
                    (hundredths / 6000 % 60, 1),
                    (hundredths % 6000, 100u32),
                ];
                for (number, of) in parts {
                    data.extend(number.to_le_bytes());
                    data.extend(of.to_le_bytes());
                }
            }
            out.extend(0u32.to_le_bytes());
        }

        debug_assert_eq!(out.len() as u32, start);
        out.extend(data);
        [b"Exif\0\0".as_slice(), &out].concat()
    }
}
