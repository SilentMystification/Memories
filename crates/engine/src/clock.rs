//! Times as text, for a camera whose clock was wrong.

use crate::onthisday::civil;
use crate::search::days;

const DAY: i64 = 86_400;

/// Such as `2024-06-03 14:30`.
pub fn time_text(seconds: i64) -> String {
    let (year, month, day) = civil(seconds.div_euclid(DAY));
    let minutes = seconds.rem_euclid(DAY) / 60;
    let (hour, minute) = (minutes / 60, minutes % 60);
    format!("{year}-{month:02}-{day:02} {hour:02}:{minute:02}")
}

/// Reads what [`time_text`] writes, also with seconds. What was left out stays as it is in
/// `now`: the date, the time of the day, or the seconds.
pub fn parse_time(text: &str, now: i64) -> Option<i64> {
    let numbers = |text: &str, sign: char| -> Option<Vec<i64>> {
        let number = |(i, part): (usize, &str)| {
            // While it is still being typed, "14:3" is no time yet.
            let whole = match (i, sign) {
                (0, ':') => (1..=2).contains(&part.len()),
                (0, _) => part.len() == 4,
                _ => part.len() == 2,
            };
            let digits = whole && part.bytes().all(|b| b.is_ascii_digit());
            part.parse::<u16>().ok().filter(|_| digits).map(i64::from)
        };
        text.split(sign).enumerate().map(number).collect()
    };
    let (mut day, mut time) = (now.div_euclid(DAY), now.rem_euclid(DAY));
    let parts: Vec<&str> = text.split_whitespace().collect();
    if parts.is_empty() || parts.len() > 2 {
        return None;
    }
    let (mut dated, mut timed) = (false, false);
    for part in parts {
        if part.contains(':') && !timed {
            timed = true;
            let (hour, minute, second) = match numbers(part, ':')?[..] {
                [hour, minute] => (hour, minute, time % 60),
                [hour, minute, second] => (hour, minute, second),
                _ => return None,
            };
            if hour > 23 || minute > 59 || second > 59 {
                return None;
            }
            time = hour * 3600 + minute * 60 + second;
        } else if !dated && !timed {
            dated = true;
            let [year, month, of_month] = numbers(part, '-')?[..] else {
                return None;
            };
            let known = (1800..2200).contains(&year) && (1..=12).contains(&month);
            if !known || !(1..=31).contains(&of_month) {
                return None;
            }
            day = days(year, month, of_month);
            // There is no February 30.
            if civil(day) != (year, month, of_month) {
                return None;
            }
        } else {
            return None;
        }
    }
    Some(day * DAY + time)
}

/// Such as `2 hours later` or `1 day and 3 hours earlier`. At most two units.
pub fn shift_text(seconds: i64) -> String {
    if seconds == 0 {
        return "as it is".into();
    }
    let all = seconds.unsigned_abs();
    let units = [
        (all / 86_400, "day"),
        (all / 3600 % 24, "hour"),
        (all / 60 % 60, "minute"),
        (all % 60, "second"),
    ];
    let first = units.iter().position(|(count, _)| *count > 0).unwrap_or(3);
    let shown = units[first..]
        .iter()
        .take(2)
        .filter(|(count, _)| *count > 0);
    let shown: Vec<String> = shown
        .map(|(count, name)| format!("{count} {name}{}", if *count == 1 { "" } else { "s" }))
        .collect();
    let way = if seconds > 0 { "later" } else { "earlier" };
    format!("{} {way}", shown.join(" and "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_read_as_they_are_written() {
        let now = days(2024, 6, 3) * DAY + 14 * 3600 + 30 * 60 + 5;
        assert_eq!(time_text(now), "2024-06-03 14:30");
        assert_eq!(parse_time("2024-06-03 14:30", now), Some(now));
        assert_eq!(parse_time(" 16:30 ", now), Some(now + 7200));
        assert_eq!(parse_time("2024-06-04", now), Some(now + DAY));
        assert_eq!(parse_time("2024-06-03 14:30:00", now), Some(now - 5));
        assert_eq!(parse_time("1969-12-31 23:59:59", now), Some(-1));
        for wrong in [
            "",
            "2024",
            "2024-06",
            "2023-02-29",
            "2024-13-01",
            "24:00",
            "14:3",
            "2024-6-3",
            "1:2:3:4",
            "14:30 2024-06-03",
            "2024-06-03 2024-06-03",
            "14:30 15:30",
            "2024-06-0x",
            "+1:30",
            "99999-01-01",
        ] {
            assert_eq!(parse_time(wrong, now), None, "{wrong}");
        }
    }

    #[test]
    fn shifts_are_said_in_words() {
        assert_eq!(shift_text(7200), "2 hours later");
        assert_eq!(shift_text(-97_200), "1 day and 3 hours earlier");
        assert_eq!(shift_text(86_401), "1 day later");
        assert_eq!(shift_text(-1), "1 second earlier");
    }
}
