//! What other programs have written about a photo into its file: a title and a description, in
//! EXIF, in the fields of Windows, or in XMP.

use exif::{Context, Exif, In, Tag, Value};

/// Longest caption, in characters.
const LONGEST: usize = 2000;
/// Most of a file that is searched for XMP.
const MOST: usize = 4 << 20;

/// What cameras write into each photo without being asked.
const EMPTY: [&str; 12] = [
    "sony dsc",
    "olympus digital camera",
    "digital camera",
    "minolta digital camera",
    "konica minolta digital camera",
    "kodak digital still camera",
    "dcim",
    "default",
    "untitled",
    "image",
    "exif_jpeg_picture",
    "charset=ascii",
];

/// `head` is the beginning of the file.
pub(crate) fn find(exif: Option<&Exif>, head: &[u8]) -> Option<String> {
    let mut all: Vec<String> = Vec::new();
    let mut add = |text: String| {
        let Some(text) = cleaned(&text) else { return };
        // The same is often in several places, and shortened in some of them.
        let known = |own: &String| own.contains(&text);
        if !all.iter().any(known) {
            all.retain(|own| !text.contains(own.as_str()));
            all.push(text);
        }
    };
    let xmp = &head[..head.len().min(MOST)];
    for name in ["dc:title", "dc:description"] {
        xmp_text(xmp, name).into_iter().for_each(&mut add);
    }
    if let Some(exif) = exif {
        let field = |tag| exif.get_field(tag, In::PRIMARY).map(|field| &field.value);
        // Title, comment and subject in Windows, as numbers of two bytes.
        for number in [0x9C9B, 0x9C9C, 0x9C9F] {
            if let Some(Value::Byte(bytes)) = field(Tag(Context::Tiff, number)) {
                let units = bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|b| u16::from_le_bytes(*b));
                let units: Vec<u16> = units.take(LONGEST).collect();
                add(String::from_utf16_lossy(&units));
            }
        }
        if let Some(Value::Ascii(parts)) = field(Tag::ImageDescription) {
            parts
                .iter()
                .take(1)
                .for_each(|part| add(String::from_utf8_lossy(part).into_owned()));
        }
    }
    (!all.is_empty()).then(|| {
        let text = all.join("\n");
        text.chars().take(LONGEST).collect()
    })
}

/// Without signs that cannot be shown. `None` if nothing sensible is left.
fn cleaned(text: &str) -> Option<String> {
    let text = text.split('\0').next().unwrap_or_default();
    let keep = |c: &char| *c == '\n' || !c.is_control() && *c != '\u{FFFD}';
    let text: String = text.chars().take(4 * LONGEST).filter(keep).collect();
    let text = text.trim().to_owned();
    let small = text.to_lowercase();
    let said = text.chars().any(char::is_alphanumeric) && !EMPTY.contains(&small.as_str());
    said.then_some(text)
}

/// The first text of a property in XMP: an attribute, or an element that can have the same in
/// several languages.
fn xmp_text(file: &[u8], name: &str) -> Option<String> {
    let start = position(file, b"<x:xmpmeta").or_else(|| position(file, b"<rdf:RDF"))?;
    let file = &file[start..];
    let end = position(file, b"</rdf:RDF>").unwrap_or(file.len().min(1 << 20));
    let xmp = String::from_utf8_lossy(&file[..end]);
    if let Some(at) = xmp.find(&format!("{name}=\"")) {
        let text = &xmp[at + name.len() + 2..];
        return Some(unescaped(text.split('"').next()?));
    }
    let open = xmp.find(&format!("<{name}>"))?;
    let inside = &xmp[open + name.len() + 2..];
    let inside = &inside[..inside.find(&format!("</{name}>"))?];
    let text = match inside.find("<rdf:li") {
        Some(at) => {
            let item = &inside[at..];
            let from = item.find('>')? + 1;
            // An empty one has no end of its own.
            if item[..from].ends_with("/>") {
                return None;
            }
            &item[from..from + item[from..].find("</rdf:li>")?]
        }
        None => inside,
    };
    (!text.contains('<')).then(|| unescaped(text))
}

fn position(bytes: &[u8], wanted: &[u8]) -> Option<usize> {
    bytes.windows(wanted.len()).position(|part| part == wanted)
}

/// `&amp;`, `&#38;` and `&#x26;` are the same sign.
fn unescaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.bytes().take(12).position(|byte| byte == b';');
        let sign = end.and_then(|end| {
            let name = &rest[1..end];
            let number = name.strip_prefix('#');
            let sign = match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                _ => {
                    let number = number?;
                    let code = match number.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16),
                        None => number.parse(),
                    };
                    char::from_u32(code.ok()?)?
                }
            };
            Some((sign, end + 1))
        });
        let (sign, length) = sign.unwrap_or(('&', 1));
        out.push(sign);
        rest = &rest[length..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xmp(inside: &str) -> Vec<u8> {
        let text = format!(
            "\u{1}\u{2}http://ns.adobe.com/xap/1.0/\0<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF>\
             <rdf:Description {inside}</rdf:Description></rdf:RDF></x:xmpmeta>"
        );
        text.into_bytes()
    }

    #[test]
    fn captions_of_other_programs_are_read() {
        let list = |name: &str, text: &str| {
            format!("<{name}><rdf:Alt><rdf:li xml:lang=\"x-default\">{text}</rdf:li></rdf:Alt></{name}>")
        };
        let both = format!(
            ">{}{}",
            list("dc:title", "Boats &amp; sea"),
            list("dc:description", "Öland, &#x201C;summer&#8221; &lt;3")
        );
        let expected = "Boats & sea\nÖland, “summer” <3";
        assert_eq!(find(None, &xmp(&both)).as_deref(), Some(expected));
        let attribute = find(None, &xmp("dc:title=\"A &quot;boat&quot;\">"));
        assert_eq!(attribute.as_deref(), Some("A \"boat\""));
        // The same twice.
        let same = format!(
            ">{}{}",
            list("dc:title", "Boat"),
            list("dc:description", "Boat")
        );
        assert_eq!(find(None, &xmp(&same)).as_deref(), Some("Boat"));
    }

    #[test]
    fn what_says_nothing_is_no_caption() {
        assert_eq!(cleaned("SONY DSC\0\0"), None);
        assert_eq!(cleaned("   \n"), None);
        assert_eq!(cleaned("----"), None);
        assert_eq!(cleaned(" The sea \0junk"), Some("The sea".into()));
    }

    #[test]
    fn broken_xmp_does_no_harm() {
        for text in [
            "><dc:title>",
            "><dc:title><rdf:li",
            "><dc:title><rdf:Alt><rdf:li xml:lang=\"x\"/></rdf:Alt></dc:title>",
            "><dc:title><b>x</b></dc:title>",
            "dc:title=\"",
            "><dc:title>&#xFFFFFFFF; &; &#; &ä</dc:title>",
        ] {
            find(None, &xmp(text));
        }
        let whole = xmp("><dc:title><rdf:li>Boat &amp; sea ö</rdf:li></dc:title>");
        for end in 0..whole.len() {
            find(None, &whole[..end]);
        }
    }
}
