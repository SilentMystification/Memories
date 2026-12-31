//! What the user said about a photo, as an `.xmp` file beside it that other programs read.
//! It never says where a photo was taken.

/// What a file says. Empty parts are left out.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Said {
    /// From 1. 0 for none.
    pub stars: u8,
    pub color: Option<String>,
    /// `true` if picked, `false` if rejected.
    pub picked: Option<bool>,
    pub people: Vec<String>,
    /// Words that every program finds: tags, and the names of groups and people.
    pub words: Vec<String>,
    /// The same with what they are, from the outside: `["Group", "Japan", "Tokyo"]`.
    pub paths: Vec<Vec<String>>,
}

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const SPACES: [(&str, &str); 5] = [
    ("xmp", "http://ns.adobe.com/xap/1.0/"),
    ("xmpDM", "http://ns.adobe.com/xmp/1.0/DynamicMedia/"),
    ("dc", "http://purl.org/dc/elements/1.1/"),
    ("lr", "http://ns.adobe.com/lightroom/1.0/"),
    ("Iptc4xmpExt", "http://iptc.org/std/Iptc4xmpExt/2008-02-29/"),
];
const END: &str = "</rdf:RDF>";

enum Property {
    One(String),
    Many(Vec<String>),
}

/// For the text of an element or attribute. Control characters are not allowed in XML.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\u{fffe}' | '\u{ffff}' => {}
            c if c.is_control() => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

impl Said {
    pub fn is_empty(&self) -> bool {
        self.properties().is_empty()
    }

    fn properties(&self) -> Vec<(&'static str, Property)> {
        let mut out = Vec::new();
        if self.stars > 0 {
            out.push(("xmp:Rating", Property::One(self.stars.to_string())));
        }
        if let Some(color) = &self.color {
            out.push(("xmp:Label", Property::One(escaped(color))));
        }
        if let Some(picked) = self.picked {
            let pick = if picked { "1" } else { "-1" };
            out.push(("xmpDM:pick", Property::One(pick.into())));
        }
        let paths = self.paths.iter().map(|path| {
            // The bar stands between the parts, so it cannot be in one.
            let parts = path.iter().map(|part| part.replace('|', "/"));
            parts.collect::<Vec<_>>().join("|")
        });
        let many = [
            ("dc:subject", self.words.clone()),
            ("lr:hierarchicalSubject", paths.collect()),
            ("Iptc4xmpExt:PersonInImage", self.people.clone()),
        ];
        for (name, all) in many {
            let mut unique: Vec<String> = Vec::new();
            for text in all.iter().map(|text| escaped(text)) {
                if !unique.contains(&text) {
                    unique.push(text);
                }
            }
            if !unique.is_empty() {
                out.push((name, Property::Many(unique)));
            }
        }
        out
    }

    /// A whole new file.
    pub fn file(&self) -> String {
        format!(
            "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
             <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n\
             <rdf:RDF xmlns:rdf=\"{RDF}\">\n{}{END}\n\
             </x:xmpmeta>\n\
             <?xpacket end=\"w\"?>\n",
            description(&self.properties())
        )
    }

    /// The text of a file of another program, with what it does not say yet. Everything in it
    /// stays, also where it says something else. `None` if it is not written as expected; then
    /// it is better left alone.
    pub fn added_to(&self, file: &str) -> Option<String> {
        let end = file.rfind(END)?;
        let known = |(prefix, space): (&str, &str)| {
            let bound = |quote| file.contains(&format!("xmlns:{prefix}={quote}{space}{quote}"));
            let other = |quote| file.contains(&format!("xmlns:{prefix}={quote}"));
            let here = bound('"') || bound('\'');
            // The same name for something else, or another name for the same.
            here || !other('"') && !other('\'') && !file.contains(space)
        };
        if !known(("rdf", RDF)) || !SPACES.into_iter().all(known) || file[end..].contains("<!--") {
            return None;
        }
        let mut new = Vec::new();
        let mut inside: Vec<(usize, String)> = Vec::new();
        for (name, property) in self.properties() {
            if !is_in(file, name) {
                new.push((name, property));
                continue;
            }
            let Property::Many(words) = property else {
                continue;
            };
            let from = file.find(&format!("<{name}>"))?;
            let to = from + file[from..].find(&format!("</{name}>"))?;
            let list = &file[from..to];
            let at = list
                .rfind("</rdf:Bag>")
                .or_else(|| list.rfind("</rdf:Seq>"))?;
            let missing = words.iter().filter(|word| !lists(list, word));
            let text: String = missing.map(|word| item(word)).collect();
            if !text.is_empty() {
                inside.push((from + at, text));
            }
        }
        if !new.is_empty() {
            inside.push((end, description(&new)));
        }
        // From the end, so that the other places stay right.
        inside.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        let mut out = file.to_owned();
        for (at, text) in inside {
            out.insert_str(at, &text);
        }
        Some(out)
    }
}

fn item(word: &str) -> String {
    format!("<rdf:li>{word}</rdf:li>\n")
}

/// Whether a list has a word already. Other programs may write a quote as it is.
fn lists(list: &str, word: &str) -> bool {
    let plain = word.replace("&quot;", "\"").replace("&apos;", "'");
    [word, &plain].iter().any(|word| {
        let items = list.split("</rdf:li>");
        items
            .filter_map(|part| part.rsplit_once("<rdf:li"))
            .filter_map(|(_, part)| part.split_once('>'))
            .any(|(_, text)| text.trim() == *word)
    })
}

/// As an attribute or an element.
fn is_in(file: &str, name: &str) -> bool {
    file.match_indices(name).any(|(at, _)| {
        let before = file[..at].chars().next_back();
        let after = file[at + name.len()..].chars().next();
        match before {
            Some('<') => after.is_some_and(|c| c == '>' || c == '/' || c.is_whitespace()),
            Some(c) => c.is_whitespace() && after.is_some_and(|c| c == '=' || c.is_whitespace()),
            None => false,
        }
    })
}

fn description(properties: &[(&str, Property)]) -> String {
    let used = |prefix: &str| {
        let own = |(name, _): &(&str, _)| name.split(':').next() == Some(prefix);
        properties.iter().any(own)
    };
    let spaces = SPACES.iter().filter(|(prefix, _)| used(prefix));
    let spaces: String = spaces
        .map(|(prefix, space)| format!(" xmlns:{prefix}=\"{space}\""))
        .collect();
    let mut out = format!("<rdf:Description rdf:about=\"\"{spaces}>\n");
    for (name, property) in properties {
        out += &match property {
            Property::One(text) => format!("<{name}>{text}</{name}>\n"),
            Property::Many(all) => {
                let items: String = all.iter().map(|word| item(word)).collect();
                format!("<{name}>\n<rdf:Bag>\n{items}</rdf:Bag>\n</{name}>\n")
            }
        };
    }
    out + "</rdf:Description>\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said() -> Said {
        Said {
            stars: 4,
            color: Some("Red".into()),
            picked: Some(true),
            people: vec!["Ann".into()],
            words: vec!["Cats & dogs".into(), "Tokyo".into(), "Ann".into()],
            paths: vec![vec!["Group".into(), "Japan|1".into(), "Tokyo".into()]],
        }
    }

    #[test]
    fn a_new_file_says_everything_once() {
        let text = said().file();
        for part in [
            "<xmp:Rating>4</xmp:Rating>",
            "<xmp:Label>Red</xmp:Label>",
            "<xmpDM:pick>1</xmpDM:pick>",
            "<rdf:li>Cats &amp; dogs</rdf:li>",
            "<rdf:li>Group|Japan/1|Tokyo</rdf:li>",
            "<Iptc4xmpExt:PersonInImage>",
        ] {
            assert_eq!(text.matches(part).count(), 1, "{part} in {text}");
        }
        // It has everything already.
        assert_eq!(said().added_to(&text).as_ref(), Some(&text));
        assert!(Said::default().is_empty() && !said().is_empty());
    }

    #[test]
    fn what_another_program_wrote_stays() {
        let old = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
            <rdf:Description rdf:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" \
            xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\" \
            xmp:Rating=\"2\" crs:Exposure2012=\"+1.00\"><dc:subject><rdf:Bag><rdf:li>Tokyo</rdf:li>\
            <rdf:li>Rain</rdf:li></rdf:Bag></dc:subject></rdf:Description></rdf:RDF></x:xmpmeta>";
        let new = said().added_to(old).unwrap();
        assert!(new.contains("xmp:Rating=\"2\"") && !new.contains("<xmp:Rating>"));
        assert!(new.contains("crs:Exposure2012=\"+1.00\"") && new.contains("Rain"));
        assert_eq!(new.matches("<rdf:li>Tokyo</rdf:li>").count(), 1);
        assert_eq!(new.matches("<dc:subject>").count(), 1);
        assert!(new.contains("<rdf:li>Cats &amp; dogs</rdf:li>"));
        assert!(new.contains("<xmp:Label>Red</xmp:Label>"));
        assert_eq!(said().added_to(&new), Some(new));
    }

    #[test]
    fn unexpected_files_are_left_alone() {
        let whole = said().file();
        for file in [
            String::new(),
            "no xmp".into(),
            whole.replace("rdf:", "r:"),
            whole.replace("xmlns:dc=", "xmlns:other="),
            whole.replace("<rdf:Bag>", "").replace("</rdf:Bag>", ""),
        ] {
            let mut more = said();
            more.words.push("new".into());
            assert_eq!(more.added_to(&file), None, "{file}");
        }
    }
}
