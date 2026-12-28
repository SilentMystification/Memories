//! Days since 1970-01-01 and the Gregorian calendar, in both directions. Years are counted from
//! March on, so that a February 29 is the last day of one.

/// Year, month and day of a day since 1970. No loop and no overflow, because damaged files can
/// have any date.
pub fn civil(day: i64) -> (i64, i64, i64) {
    // The calendar repeats every 400 years.
    let day = day.saturating_add(719_468);
    let (era, day) = (day.div_euclid(146_097), day.rem_euclid(146_097));
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let of_month = day - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    (year + era * 400 + (month <= 2) as i64, month, of_month)
}

/// Days since 1970 of a day. The month is from 1 to 12.
pub fn days(year: i64, month: i64, day: i64) -> i64 {
    let y = year - (month <= 2) as i64;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    y * 365 + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) + of_year - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_and_dates_are_the_same() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(-1), (1969, 12, 31));
        assert_eq!(civil(11_016), (2000, 2, 29));
        assert_eq!(civil(19_877), (2024, 6, 3));
        for day in -800_000..200_000 {
            let (year, month, of_month) = civil(day);
            assert_eq!(days(year, month, of_month), day);
            assert!((1..=12).contains(&month) && (1..=31).contains(&of_month));
        }
        // Such as that of photos without a date.
        for day in [i64::MIN / 86_400, i64::MIN, i64::MAX] {
            assert!((1..=12).contains(&civil(day).1));
        }
    }
}
