/// The few EXIF fields the tests need. `taken` is `YYYY:MM:DD HH:MM:SS`.
pub struct Exif<'a> {
    pub make: &'a str,
    pub model: &'a str,
    pub taken: &'a str,
    pub orientation: u16,
}

const ASCII: u16 = 2;
const SHORT: u16 = 3;
const LONG: u16 = 4;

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
        const EXIF_IFD: u32 = IFD0 + 2 + 4 * 12 + 4;
        const DATA: u32 = EXIF_IFD + 2 + 12 + 4;

        let mut out = b"II*\0".to_vec();
        out.extend(IFD0.to_le_bytes());
        let mut data = Vec::new();

        out.extend(4u16.to_le_bytes());
        ascii_entry(&mut out, &mut data, DATA, 0x010F, self.make);
        ascii_entry(&mut out, &mut data, DATA, 0x0110, self.model);
        let [lo, hi] = self.orientation.to_le_bytes();
        entry(&mut out, 0x0112, SHORT, 1, [lo, hi, 0, 0]);
        entry(&mut out, 0x8769, LONG, 1, EXIF_IFD.to_le_bytes());
        out.extend(0u32.to_le_bytes());

        out.extend(1u16.to_le_bytes());
        ascii_entry(&mut out, &mut data, DATA, 0x9003, self.taken);
        out.extend(0u32.to_le_bytes());

        debug_assert_eq!(out.len() as u32, DATA);
        out.extend(data);
        [b"Exif\0\0".as_slice(), &out].concat()
    }
}
