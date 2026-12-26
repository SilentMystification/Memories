//! How many photos there are of each month, and which.

use crate::search::days;
use memories_catalog::{Columns, NO_DATE};
use memories_cluster::{Criterion, Layout};
use memories_core::FolderId;
use std::sync::Arc;

/// Of the whole library, whatever is searched for: so every time can still be reached.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Timeline {
    /// Months since year 0, as in the keys of [`Criterion::Month`].
    pub first: i64,
    /// Pictures of each month from the first one on. A picture with several files counts
    /// once.
    pub counts: Vec<u32>,
    /// Pictures from before and after, which are too few and too far away to show.
    pub outside: u32,
    /// Places in [`Layout::photos`] of all that have a date, by date.
    pub(crate) order: Arc<Vec<u32>>,
}

/// At each end, one of this many photos may be left out...
const ODD: u32 = 100;
/// ...if so many months without any are between them and the others.
const GAP: usize = 24;
/// There are no photos from before 1800, and the bar must not become endless because of a
/// damaged date.
const POSSIBLE: std::ops::Range<i64> = 1800 * 12..2200 * 12;

const DAY: i64 = 86_400;

/// The month of a date.
pub fn month_of(taken: i64) -> i64 {
    Criterion::Month.key(taken, 0, FolderId(0))
}

/// The first second of a month.
pub fn month_start(month: i64) -> i64 {
    days(month.div_euclid(12), month.rem_euclid(12) + 1, 1) * DAY
}

impl Timeline {
    /// `once` has a row for each picture. The order comes later, from [`order`].
    pub(crate) fn count(photos: &Columns, once: &[u32]) -> Self {
        let mut all = vec![0u32; (POSSIBLE.end - POSSIBLE.start) as usize];
        let mut outside = 0;
        for &row in once {
            let taken = photos.taken[row as usize];
            if taken == NO_DATE {
                continue;
            }
            let month = month_of(taken);
            if POSSIBLE.contains(&month) {
                all[(month - POSSIBLE.start) as usize] += 1;
            } else {
                outside += 1;
            }
        }
        let odd = all.iter().sum::<u32>() / ODD;
        let mut out = Self {
            outside,
            ..Default::default()
        };
        // From one end inwards, up to the last large gap before too many are left out.
        fn cut<'a>(counts: impl Iterator<Item = &'a u32>, odd: u32) -> (usize, u32) {
            let (mut before, mut empty, mut cut) = (0, 0, (0, 0));
            for (i, &count) in counts.enumerate() {
                if count == 0 {
                    empty += 1;
                    continue;
                }
                if before == 0 || empty >= GAP {
                    cut = (i, before);
                }
                (empty, before) = (0, before + count);
                if before > odd {
                    break;
                }
            }
            cut
        }
        let (start, early) = cut(all.iter(), odd);
        let (end, late) = cut(all.iter().rev(), odd);
        let end = all.len() - end;
        out.outside += early + late;
        if start < end {
            out.counts = all[start..end].to_vec();
            // Nothing at all would otherwise be a bar of four hundred years.
            if out.counts.iter().all(|count| *count == 0) {
                out.counts.clear();
            }
        }
        out.first = POSSIBLE.start + start as i64;
        out
    }

    /// The month of a photo from 1 on, small enough to give it to the GPU with every photo:
    /// 0 without a date or before the first month, and [`Timeline::LAST`] for all that
    /// come after the others that have a number.
    pub fn number(&self, taken: i64) -> u32 {
        if taken == NO_DATE {
            return 0;
        }
        self.number_of(month_of(taken))
    }

    /// The same for a month.
    pub fn number_of(&self, month: i64) -> u32 {
        (month - self.first + 1).clamp(0, Self::LAST.into()) as u32
    }

    /// More than eighty years.
    pub const LAST: u32 = 1023;

    /// Pictures of some months, counted from the first one.
    pub fn sum(&self, months: std::ops::RangeInclusive<usize>) -> u64 {
        let counts = self.counts.get(months).unwrap_or_default();
        counts.iter().map(|count| *count as u64).sum()
    }

    /// Places in the layout of what was taken from the first second on and before the
    /// last, by date.
    pub(crate) fn taken_in(
        &self,
        photos: &Columns,
        layout: &Layout,
        [from, to]: [i64; 2],
    ) -> &[u32] {
        let taken = |place: &u32| photos.taken[layout.photos[*place as usize].row as usize];
        let start = self.order.partition_point(|place| taken(place) < from);
        let end = self.order.partition_point(|place| taken(place) < to);
        &self.order[start..end.max(start)]
    }
}

/// Places in a layout by the date of their photos, without those that have none.
pub(crate) fn order(photos: &Columns, layout: &Layout) -> Arc<Vec<u32>> {
    let taken = |(place, row): (usize, u32)| (photos.taken[row as usize], place as u32);
    let placed = layout.photos.iter().map(|placed| placed.row).enumerate();
    let mut all: Vec<(i64, u32)> = placed.map(taken).filter(|(at, _)| *at != NO_DATE).collect();
    all.sort_unstable();
    Arc::new(all.into_iter().map(|(_, place)| place).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counted(months: &[(i64, i64, usize)]) -> Timeline {
        let taken = months.iter().flat_map(|&(year, month, count)| {
            let start = month_start(year * 12 + month - 1);
            (0..count as i64).map(move |i| start + i % 28 * DAY)
        });
        let photos = Columns {
            taken: taken.chain([NO_DATE]).collect(),
            ..Default::default()
        };
        let all: Vec<u32> = (0..photos.taken.len() as u32).collect();
        Timeline::count(&photos, &all)
    }

    #[test]
    fn months_have_their_photos() {
        let timeline = counted(&[(2019, 11, 3), (2020, 2, 5)]);
        assert_eq!(timeline.first, 2019 * 12 + 10);
        assert_eq!(timeline.counts, [3, 0, 0, 5]);
        assert_eq!(timeline.outside, 0);
        assert_eq!(counted(&[]).counts, []);
        assert_eq!(counted(&[(2020, 2, 1)]).counts, [1]);
    }

    #[test]
    fn wrong_clocks_do_not_squeeze_the_rest() {
        let real = [(2004, 1, 3), (2015, 1, 500), (2018, 6, 500)];
        let all = [&[(1980, 1, 4), (1998, 3, 2)], &real[..], &[(2048, 2, 6)]].concat();
        let timeline = counted(&all);
        // A few early photos are cut off as well: they are as few and as far away.
        assert_eq!(timeline.first, 2015 * 12);
        assert_eq!(timeline.counts.len(), 42);
        assert_eq!(timeline.outside, 15);
        // Few photos right before the others stay.
        let timeline = counted(&[(2013, 6, 3), (2015, 1, 500), (2018, 6, 500)]);
        assert_eq!((timeline.first, timeline.outside), (2013 * 12 + 5, 0));
        // Many are never left out, however far away they are.
        let timeline = counted(&[(1980, 1, 60), (2015, 1, 500)]);
        assert_eq!((timeline.first, timeline.outside), (1980 * 12, 0));
        // Nor is anything of a small library.
        let timeline = counted(&[(1999, 1, 1), (2015, 1, 5)]);
        assert_eq!((timeline.first, timeline.outside), (1999 * 12, 0));
    }

    #[test]
    fn dates_that_cannot_be_do_not_matter() {
        let photos = Columns {
            taken: vec![i64::MIN + 1, i64::MAX, 0].into(),
            ..Default::default()
        };
        let timeline = Timeline::count(&photos, &[0, 1, 2]);
        assert_eq!((timeline.first, timeline.outside), (1970 * 12, 2));
        assert_eq!(timeline.counts, [1]);
    }

    #[test]
    fn photos_know_their_month() {
        let timeline = counted(&[(2019, 11, 3), (2020, 2, 5)]);
        let number = |year: i64, month: i64| timeline.number(month_start(year * 12 + month - 1));
        assert_eq!((number(2019, 11), number(2020, 2)), (1, 4));
        assert_eq!((number(2019, 10), timeline.number(NO_DATE)), (0, 0));
        assert_eq!(number(2199, 1), Timeline::LAST);
        assert_eq!((timeline.sum(0..=3), timeline.sum(1..=2)), (8, 0));
    }

    #[test]
    fn months_begin_where_the_one_before_ends() {
        for month in 1900 * 12..2100 * 12 {
            assert_eq!(month_of(month_start(month)), month);
            assert_eq!(month_of(month_start(month) - 1), month - 1);
        }
    }
}
