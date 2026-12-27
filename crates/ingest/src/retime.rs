//! The date and time in a JPEG file, written over in place. Nothing else of the file changes,
//! and it keeps its length. Only for what the user has confirmed; see `CLAUDE.md`.

/// Date and time, date and time when taken, and when digitized.
const TAGS: [u16; 3] = [0x0132, 0x9003, 0x9004];
/// Where the second directory is, with the last two.
const EXIF_DIRECTORY: u16 = 0x8769;
/// `YYYY:MM:DD HH:MM:SS` and a zero.
const LENGTH: usize = 20;

/// The file with this time in it, or `None` if it has no place for one: it is no JPEG, or
/// says no time yet.
pub fn retimed(file: &[u8], taken: i64) -> Option<Vec<u8>> {
    let text = date(taken)?;
    let (start, tiff) = exif(file)?;
    let mut out = file.to_vec();
    let places = places(tiff)?;
    if places.is_empty() {
        return None;
    }
    for at in places {
        let at = start + at;
        out[at..at + text.len()].copy_from_slice(text.as_bytes());
    }
    Some(out)
}

/// The dates in the file as they are, with where they are, to put them back later.
pub fn dates(file: &[u8]) -> Option<Vec<(usize, Vec<u8>)>> {
    let (start, tiff) = exif(file)?;
    let found = places(tiff)?.into_iter().map(|at| {
        let at = start + at;
        Some((at, file.get(at..at + LENGTH - 1)?.to_vec()))
    });
    found.collect()
}

/// The file with the `old` dates of [`dates`] again. Only if `time`, which [`retimed`] has
/// written, is still at all their places.
pub fn put_back(file: &[u8], old: &[(usize, Vec<u8>)], time: i64) -> Option<Vec<u8>> {
    let written = date(time)?;
    let now = dates(file)?;
    let same = now.len() == old.len()
        && now.iter().zip(old).all(|((at, now), (was_at, was))| {
            at == was_at && now == written.as_bytes() && was.len() == written.len()
        });
    if !same {
        return None;
    }
    let mut out = file.to_vec();
    for (at, was) in old {
        out[*at..*at + was.len()].copy_from_slice(was);
    }
    Some(out)
}

/// An `.xmp` file that says this time, for files that are not changed themselves.
pub fn time_beside(taken: i64) -> Option<String> {
    let text = date(taken)?;
    let (day, clock) = text.split_once(' ')?;
    let time = format!("{}T{clock}", day.replace(':', "-"));
    Some(format!(
        "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n\
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n\
         <rdf:Description rdf:about=\"\" xmlns:exif=\"http://ns.adobe.com/exif/1.0/\" \
         xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" \
         exif:DateTimeOriginal=\"{time}\" xmp:CreateDate=\"{time}\"/>\n\
         </rdf:RDF>\n\
         </x:xmpmeta>\n\
         <?xpacket end=\"w\"?>\n"
    ))
}

/// As EXIF writes it. `None` for years that do not fit.
fn date(seconds: i64) -> Option<String> {
    let (days, rest) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    // Days to a date, counted in eras of 400 years that begin in March.
    let z = days.checked_add(719_468)?;
    let era = z.div_euclid(146_097);
    let of_era = z.rem_euclid(146_097);
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    let (hour, minute, second) = (rest / 3600, rest / 60 % 60, rest % 60);
    (0..=9999)
        .contains(&year)
        .then(|| format!("{year:04}:{month:02}:{day:02} {hour:02}:{minute:02}:{second:02}"))
}

/// The part of a JPEG with the EXIF, and where it begins.
fn exif(file: &[u8]) -> Option<(usize, &[u8])> {
    if !file.starts_with(&[0xff, 0xd8]) {
        return None;
    }
    let mut at = 2;
    loop {
        let head = file.get(at..at + 4)?;
        // The picture begins, and nothing is known after it.
        if head[0] != 0xff || head[1] == 0xda {
            return None;
        }
        let length = usize::from(u16::from_be_bytes([head[2], head[3]]));
        let part = file.get(at + 4..at + 2 + length)?;
        if head[1] == 0xe1 && part.starts_with(b"Exif\0\0") {
            return Some((at + 10, &part[6..]));
        }
        at += 2 + length;
    }
}

/// Where the dates are, from the start of the TIFF part.
fn places(tiff: &[u8]) -> Option<Vec<usize>> {
    let little = match tiff.get(..2)? {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let short = |at: usize| {
        let bytes = tiff.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(match little {
            true => u16::from_le_bytes(bytes),
            false => u16::from_be_bytes(bytes),
        })
    };
    let long = |at: usize| {
        let bytes = tiff.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(match little {
            true => u32::from_le_bytes(bytes),
            false => u32::from_be_bytes(bytes),
        } as usize)
    };
    let mut found = Vec::new();
    let mut directories = vec![long(4)?];
    let mut read = 0;
    while let Some(start) = directories.get(read).copied() {
        read += 1;
        for i in 0..usize::from(short(start)?) {
            let entry = start.checked_add(2 + 12 * i)?;
            let tag = short(entry)?;
            // Only the first directory says where the second one is, so none is read twice.
            if tag == EXIF_DIRECTORY && read == 1 {
                directories.push(long(entry + 8)?);
            }
            let text = short(entry + 2)? == 2 && long(entry + 4)? == LENGTH;
            if TAGS.contains(&tag) && text {
                let value = long(entry + 8)?;
                tiff.get(value..value.checked_add(LENGTH)?)?;
                found.push(value);
            }
        }
    }
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Metadata;
    use memories_testkit::exif::Exif;
    use memories_testkit::photo::{jpeg, JpegSpec};

    #[test]
    fn only_the_dates_change() {
        let file = jpeg(&JpegSpec {
            width: 60,
            height: 40,
            exif: Some(Exif {
                make: "Canon",
                model: "EOS R5",
                taken: "2024:06:03 14:30:05",
                orientation: 1,
                gps: None,
                shot: None,
            }),
            ..Default::default()
        });
        let old = Metadata::parse(&file).unwrap().taken.unwrap();
        let new = retimed(&file, old + 3661).unwrap();
        assert_eq!(new.len(), file.len());
        assert_eq!(Metadata::parse(&new).unwrap().taken, Some(old + 3661));
        let changed = file.iter().zip(&new).filter(|(a, b)| a != b).count();
        assert!((1..=3 * 19).contains(&changed), "{changed}");
        assert_eq!(retimed(&new, old).unwrap(), file);
        let before = dates(&file).unwrap();
        assert_eq!(put_back(&new, &before, old + 3661).unwrap(), file);
        // Changed by somebody else since.
        assert_eq!(put_back(&new, &before, old + 1), None);
    }

    #[test]
    fn damaged_files_are_left_alone() {
        assert_eq!(retimed(b"", 0), None);
        assert_eq!(retimed(b"\xff\xd8\xff\xe1\xff\xff", 0), None);
        let broken = b"\xff\xd8\xff\xe1\x00\x10Exif\0\0II*\0\xff\xff\xff\xff";
        assert_eq!(retimed(broken, 0), None);
    }

    #[test]
    fn dates_are_written_as_exif_and_xmp_do() {
        assert_eq!(date(0).unwrap(), "1970:01:01 00:00:00");
        assert_eq!(date(951_827_696).unwrap(), "2000:02:29 12:34:56");
        assert_eq!(date(-1).unwrap(), "1969:12:31 23:59:59");
        let beside = time_beside(0).unwrap();
        assert!(beside.contains("exif:DateTimeOriginal=\"1970-01-01T00:00:00\""));
    }
}
