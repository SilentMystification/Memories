//! Dates as they are written in files and in their names.

/// Seconds since 1970 of a date in the Gregorian calendar. `None` if there is no such date.
pub fn seconds([year, month, day, hour, minute, second]: [i64; 6]) -> Option<i64> {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 => 28 + leap as i64,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    let fits = (1..=9999).contains(&year)
        && (1..=12).contains(&month)
        && (1..=days).contains(&day)
        && (0..24).contains(&hour)
        && (0..60).contains(&minute)
        && (0..=60).contains(&second);
    if !fits {
        return None;
    }
    // Counting years from March.
    let year = year - (month <= 2) as i64;
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = year * 365 + year / 4 - year / 100 + year / 400 + day_of_year - 719_468;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}

/// The next number of up to `most` digits, and the rest.
fn number(text: &[u8], most: usize) -> Option<(i64, &[u8])> {
    let digits = text.iter().take(most).take_while(|c| c.is_ascii_digit());
    let count = digits.count();
    let value = text[..count]
        .iter()
        .fold(0, |n, c| n * 10 + (c - b'0') as i64);
    (count > 0).then(|| (value, &text[count..]))
}

/// A date such as `2024-06-03T12:30:05+0200`, and whether it has a time zone. What it says
/// is what a clock showed there, and that is what counts. Only `Z` gives none.
pub fn written(text: &str) -> Option<(i64, bool)> {
    let mut rest = text.trim().as_bytes();
    let mut parts = [0; 6];
    for (i, part) in parts.iter_mut().enumerate() {
        if i > 0 {
            let first = rest.first()?;
            rest = &rest[!first.is_ascii_digit() as usize..];
        }
        (*part, rest) = number(rest, if i == 0 { 4 } else { 2 })?;
    }
    // Parts of a second.
    if rest.first() == Some(&b'.') {
        let digits = rest[1..].iter().take_while(|c| c.is_ascii_digit()).count();
        rest = &rest[1 + digits..];
    }
    let zone = matches!(rest.first(), Some(b'+' | b'-'));
    Some((seconds(parts)?, zone))
}

/// As the C library writes dates: `Fri Oct 12 13:14:15 2007`.
pub fn of_c(text: &str) -> Option<i64> {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let words: Vec<&str> = text.split_whitespace().take(5).collect();
    let [_, month, day, clock, year] = words[..] else {
        return None;
    };
    let month = MONTHS.iter().position(|m| month.eq_ignore_ascii_case(m))?;
    let mut clock = clock.split(':').map(|part| part.parse().ok());
    let mut next = || clock.next().flatten();
    let (hour, minute, second) = (next()?, next()?, next()?);
    let (year, day) = (year.parse().ok()?, day.parse().ok()?);
    seconds([year, month as i64 + 1, day, hour, minute, second])
}

/// The date in the name of a file, as phones write it: `VID_20240603_123005.mp4` or
/// `2024-06-03 12.30.05.mov`. `None` if the name is known to be in world time.
pub fn in_name(name: &str) -> Option<i64> {
    // Phones of Google.
    if name.starts_with("PXL_") {
        return None;
    }
    let name = name.as_bytes();
    let starts = (0..name.len()).filter(|&i| {
        let first = i == 0 || !name[i - 1].is_ascii_digit();
        first && name[i].is_ascii_digit()
    });
    starts.take(8).find_map(|start| {
        let mut rest = &name[start..];
        let mut parts = [0; 6];
        for (i, part) in parts.iter_mut().enumerate() {
            let between = |c: &&u8| b"-_. ".contains(c);
            if i > 0 && rest.first().as_ref().is_some_and(between) {
                rest = &rest[1..];
            }
            let digits = if i == 0 { 4 } else { 2 };
            let (value, after) = number(rest, digits)?;
            if rest.len() - after.len() != digits {
                return None;
            }
            (*part, rest) = (value, after);
        }
        let likely = (1970..2200).contains(&parts[0]);
        likely.then(|| seconds(parts)).flatten()
    })
}

/// What a clock showed when it was `world` elsewhere, if the name of the file tells it.
/// Time zones differ by quarters of an hour. Between the beginning of the recording, which
/// is in the name, and the time in the file can be all of the `duration`, in milliseconds.
pub fn by_name(world: i64, name: &str, duration: u32) -> Option<i64> {
    const QUARTER: i64 = 15 * 60;
    let local = in_name(name)?;
    let difference = local - world;
    let zone = (difference + QUARTER / 2).div_euclid(QUARTER) * QUARTER;
    let late = 120 + duration as i64 / 1000;
    let fits = zone.abs() <= 14 * 3600 && (difference - zone).abs() <= late;
    fits.then_some(local)
}

/// World time in the time zone of this computer, as it was on that day. Unchanged if the
/// system does not know.
pub fn here(world: i64) -> i64 {
    offset(world).map_or(world, |offset| world + offset)
}

/// Seconds that clocks here are ahead of world time.
#[cfg(unix)]
fn offset(world: i64) -> Option<i64> {
    use std::ffi::{c_int, c_long};

    /// `tm` of Linux, Android, macOS and iOS, with room for more.
    #[repr(C)]
    struct Broken {
        parts: [c_int; 9],
        offset: c_long,
        rest: [usize; 8],
    }
    extern "C" {
        fn localtime_r(time: *const c_long, out: *mut Broken) -> *mut Broken;
    }
    let mut out = Broken {
        parts: [0; 9],
        offset: 0,
        rest: [0; 8],
    };
    let world = c_long::try_from(world).ok()?;
    // SAFETY: both point to valid memory, and `Broken` is no smaller than the real one.
    let done = unsafe { localtime_r(&world, &mut out) };
    // It has 32 bits on some systems.
    #[allow(clippy::unnecessary_cast)]
    (!done.is_null()).then_some(out.offset as i64)
}

#[cfg(windows)]
fn offset(world: i64) -> Option<i64> {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

    // Counted in 100 ns since 1601.
    let ticks = world
        .checked_add(11_644_473_600)?
        .checked_mul(10_000_000)
        .filter(|ticks| *ticks >= 0)?;
    let time = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    let (mut there, mut here) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    // SAFETY: all of them are valid for the calls.
    unsafe {
        FileTimeToSystemTime(&time, &mut there).ok()?;
        SystemTimeToTzSpecificLocalTime(None, &there, &mut here).ok()?;
    }
    let parts = [
        here.wYear,
        here.wMonth,
        here.wDay,
        here.wHour,
        here.wMinute,
        here.wSecond,
    ];
    Some(seconds(parts.map(i64::from))? - world)
}

#[cfg(not(any(unix, windows)))]
fn offset(_: i64) -> Option<i64> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 19_877 * 86_400;
    const TAKEN: i64 = DAY + 12 * 3600 + 30 * 60 + 5;

    #[test]
    fn dates_in_many_forms() {
        assert_eq!(seconds([1970, 1, 1, 0, 0, 0]), Some(0));
        assert_eq!(seconds([2000, 2, 29, 0, 0, 1]), Some(951_782_401));
        assert_eq!(seconds([2023, 2, 29, 0, 0, 0]), None);
        for (text, zone) in [
            ("2024-06-03T12:30:05+0200", true),
            ("2024-06-03T12:30:05-04:00", true),
            ("2024-06-03T12:30:05.000Z", false),
            ("2024:06:03 12:30:05", false),
            (" 20240603123005 ", false),
        ] {
            assert_eq!(written(text), Some((TAKEN, zone)), "{text}");
        }
        for text in ["", "2024", "2024-06-03", "2024-13-03T12:30:05Z", "x"] {
            assert_eq!(written(text), None, "{text}");
        }
        assert_eq!(of_c("Mon Jun  3 12:30:05 2024\n"), Some(TAKEN));
        assert_eq!(of_c("Mon Jun"), None);
        assert_eq!(of_c("Mon Jun 3 12:30 2024"), None);
    }

    #[test]
    fn dates_in_names() {
        for name in [
            "VID_20240603_123005.mp4",
            "20240603_123005.mp4",
            "2024-06-03 12.30.05.mov",
            "2024-06-03-123005.mp4",
            "Clip 7 20240603-123005 - Copy.mp4",
            "20240603_123005_01.mp4",
        ] {
            assert_eq!(in_name(name), Some(TAKEN), "{name}");
        }
        for name in [
            "C0237.MP4",
            "20241303_123005.mp4",
            "PXL_20240603_123005.mp4",
            "é",
        ] {
            assert_eq!(in_name(name), None, "{name}");
        }
    }

    #[test]
    fn a_name_gives_the_time_zone() {
        let name = "VID_20240603_123005.mp4";
        // The file has the end of a recording of one minute.
        assert_eq!(by_name(TAKEN - 2 * 3600 + 61, name, 60_000), Some(TAKEN));
        assert_eq!(by_name(TAKEN - 19_800, name, 0), Some(TAKEN));
        // Copied on another day, for example.
        assert_eq!(by_name(TAKEN + 3 * 86_400, name, 0), None);
        assert_eq!(by_name(TAKEN + 7 * 60, name, 0), None);
        assert_eq!(by_name(TAKEN, "C0237.MP4", 0), None);
    }

    #[test]
    fn the_time_zone_here_is_possible() {
        for world in [0, TAKEN, TAKEN + 180 * 86_400] {
            assert!((here(world) - world).abs() <= 14 * 3600);
        }
        for world in [i64::MIN, i64::MAX, -1 << 40] {
            here(world);
        }
    }
}
