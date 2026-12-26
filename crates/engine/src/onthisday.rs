//! Photos of the same day in earlier years.

use crate::search::days;
use memories_catalog::NO_DATE;

const DAY: i64 = 86_400;
/// With fewer photos of that day, those of some days around it are shown too.
const FEW: usize = 5;
const AROUND: i64 = 3;
/// The user is only told about at least so many.
pub(crate) const WORTH: usize = 3;

fn is_leap(year: i64) -> bool {
    year % 4 == 0 && year % 100 != 0 || year % 400 == 0
}

/// The same day in another year. In a year without February 29, that is February 28.
fn in_year(year: i64, month: i64, day: i64) -> i64 {
    let day = if (month, day) == (2, 29) && !is_leap(year) {
        28
    } else {
        day
    };
    days(year, month, day)
}

/// Year, month and day of a day since 1970.
pub(crate) fn civil(day: i64) -> (i64, i64, i64) {
    // The calendar repeats every 400 years. Counted from March on, so that a February 29 is
    // the last day of a year. No loop, because damaged files can have any date.
    let day = day.saturating_add(719_468);
    let (era, day) = (day.div_euclid(146_097), day.rem_euclid(146_097));
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let of_month = day - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    (year + era * 400 + (month <= 2) as i64, month, of_month)
}

/// For each photo, whether it was taken on this day in an earlier year. `today` is in days
/// since 1970, and `taken` in seconds, both in local time.
pub(crate) fn find(taken: impl Iterator<Item = i64> + Clone, today: i64) -> Vec<bool> {
    let (this_year, month, day) = civil(today);
    let last_of_february = (month, day) == (2, 28) && !is_leap(this_year);
    // Days away from the nearest one, for each day up to today.
    let first = days(1800, 1, 1);
    let mut away = vec![u8::MAX; (today - first).max(0) as usize];
    let mut set = |at: i64, distance: i64| {
        if let Some(away) = usize::try_from(at - first)
            .ok()
            .and_then(|at| away.get_mut(at))
        {
            *away = (*away).min(distance as u8);
        }
    };
    for year in 1800..this_year {
        let same = in_year(year, month, day);
        for by in -AROUND..=AROUND {
            set(same + by, by.abs());
        }
        if last_of_february && is_leap(year) {
            set(same + 1, 0);
        }
    }
    let within = |most: u8| {
        let fits = |taken: i64| {
            let at = usize::try_from(taken.div_euclid(DAY) - first).ok();
            taken != NO_DATE && at.and_then(|at| away.get(at)).is_some_and(|a| *a <= most)
        };
        taken.clone().map(fits).collect::<Vec<bool>>()
    };
    let found = within(0);
    if found.iter().filter(|found| **found).count() >= FEW {
        return found;
    }
    within(AROUND as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(today: (i64, i64, i64), all: &[(i64, i64, i64)]) -> Vec<usize> {
        let taken: Vec<i64> = all
            .iter()
            .map(|(y, m, d)| days(*y, *m, *d) * DAY + 86_399)
            .collect();
        let rows = find(taken.iter().copied(), days(today.0, today.1, today.2));
        (0..all.len()).filter(|i| rows[*i]).collect()
    }

    #[test]
    fn any_day_is_taken_apart_at_once() {
        // Every day of a thousand years, forth and back.
        for day in days(1500, 1, 1)..days(2500, 1, 1) {
            let (year, month, of_month) = civil(day);
            assert!((1..=12).contains(&month) && (1..=31).contains(&of_month));
            assert_eq!(days(year, month, of_month), day);
        }
        // Such as that of photos without a date.
        for day in [i64::MIN / 86_400, i64::MIN, i64::MAX] {
            assert!((1..=12).contains(&civil(day).1));
        }
    }

    #[test]
    fn days_are_taken_apart() {
        for day in -60_000..60_000 {
            let (year, month, of_month) = civil(day);
            assert_eq!(days(year, month, of_month), day);
            assert!((1..=12).contains(&month) && (1..=31).contains(&of_month));
        }
    }

    #[test]
    fn only_earlier_years_count() {
        let all = [(2026, 5, 3), (2025, 5, 3), (2026, 5, 2), (2027, 5, 3)];
        assert_eq!(found((2026, 5, 3), &all), [1]);
        assert!(find([NO_DATE].into_iter(), days(2026, 5, 3)) == [false]);
    }

    #[test]
    fn days_around_help_out_if_there_are_few() {
        let few = [(2025, 5, 3), (2024, 5, 6), (2023, 4, 30), (2022, 5, 7)];
        assert_eq!(found((2026, 5, 3), &few), [0, 1, 2]);
        let mut many = vec![(2020, 5, 3); 5];
        many.push((2024, 5, 4));
        assert_eq!(found((2026, 5, 3), &many), [0, 1, 2, 3, 4]);
    }

    #[test]
    fn days_around_new_year_belong_together() {
        // The day before today is not of an earlier year in this sense.
        let all = [(2025, 12, 31), (2024, 12, 30), (2025, 1, 2), (2026, 1, 1)];
        assert_eq!(found((2026, 1, 1), &all), [1, 2]);
        assert_eq!(found((2025, 12, 31), &all), [1, 2]);
    }

    #[test]
    fn february_29_is_found_every_year() {
        let mut all = vec![(2024, 2, 29); 5];
        all.extend([(2023, 2, 28), (2024, 2, 28), (2023, 3, 1)]);
        assert_eq!(found((2026, 2, 28), &all), [0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(
            found((2028, 2, 28), &all).len(),
            8,
            "only two, so with others"
        );
        assert_eq!(found((2028, 2, 29), &all), [0, 1, 2, 3, 4, 5]);
    }
}
