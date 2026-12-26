use memories_core::FolderId;
use memories_places::Level;
use std::borrow::Cow;

/// Key of photos for which a criterion is unknown. Sorts last.
pub const NO_KEY: i64 = i64::MAX;

/// What photos are grouped by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Criterion {
    Device,
    Folder,
    Year,
    Month,
    Day,
    /// Days in a row far from home.
    Trip,
    /// Which photos came into the library together.
    Import,
    /// Where photos were taken.
    Location(Level),
    /// A field of the user, by its number in the catalog.
    Field(u32),
    /// Groups inside the groups of a field, so many steps in. Comes directly after the
    /// field, and is made by the engine: nobody chooses it.
    Inner(u32, u8),
}

impl Criterion {
    /// Those that every library has, except trips and the levels of location.
    pub const ALL: [Self; 5] = [
        Self::Device,
        Self::Folder,
        Self::Year,
        Self::Month,
        Self::Day,
    ];

    /// Stable name, used in saved data.
    pub fn name(self) -> Cow<'static, str> {
        let name = match self {
            Self::Device => "device",
            Self::Folder => "folder",
            Self::Year => "year",
            Self::Month => "month",
            Self::Day => "day",
            Self::Trip => "trip",
            Self::Import => "import",
            Self::Location(level) => return format!("location:{}", level.name()).into(),
            Self::Field(id) => return format!("field:{id}").into(),
            Self::Inner(id, step) => return format!("inner:{id}:{step}").into(),
        };
        name.into()
    }

    pub fn from_name(name: &str) -> Option<Self> {
        if let Some(level) = name.strip_prefix("location:") {
            return Level::from_name(level).map(Self::Location);
        }
        if name == "trip" {
            return Some(Self::Trip);
        }
        if name == "import" {
            return Some(Self::Import);
        }
        if let Some(inner) = name.strip_prefix("inner:") {
            let (id, step) = inner.split_once(':')?;
            return Some(Self::Inner(id.parse().ok()?, step.parse().ok()?));
        }
        match name.strip_prefix("field:") {
            Some(id) => id.parse().ok().map(Self::Field),
            None => Self::ALL.into_iter().find(|c| c.name() == name),
        }
    }

    /// The same for [`Criterion::Import`], which is 0 for photos from before there were any.
    pub fn import_key(import: u32) -> i64 {
        match import {
            0 => NO_KEY,
            id => id.into(),
        }
    }

    /// The key of a photo, except for fields, which can have several, and locations,
    /// trips and imports, which have to be looked up.
    pub fn key(self, taken: i64, device: u32, folder: FolderId) -> i64 {
        match self {
            Self::Device if device == u32::MAX => NO_KEY,
            Self::Device => device.into(),
            Self::Folder => folder.0.into(),
            Self::Field(_) | Self::Inner(..) | Self::Location(_) | Self::Trip | Self::Import => {
                NO_KEY
            }
            _ if taken == i64::MIN => NO_KEY,
            _ => {
                let day = taken.div_euclid(86_400);
                let (year, month, _) = civil(day);
                match self {
                    Self::Year => year,
                    Self::Month => year * 12 + month as i64 - 1,
                    _ => day,
                }
            }
        }
    }

    /// Text for a date key, for example `2024-06-03`. `None` for unknown keys
    /// and for all but dates, whose names the catalog has.
    pub fn date_label(self, key: i64) -> Option<String> {
        if key == NO_KEY {
            return None;
        }
        match self {
            Self::Device
            | Self::Folder
            | Self::Location(_)
            | Self::Trip
            | Self::Import
            | Self::Inner(..)
            | Self::Field(_) => None,
            Self::Year => Some(format!("{key}")),
            Self::Month => Some(format!(
                "{}-{:02}",
                key.div_euclid(12),
                key.rem_euclid(12) + 1
            )),
            Self::Day => {
                let (year, month, day) = civil(key);
                Some(format!("{year}-{month:02}-{day:02}"))
            }
        }
    }
}

/// Identifies an ordered list of criteria in saved data, such as `device/day`.
pub fn layout_name(criteria: &[Criterion]) -> String {
    let names: Vec<_> = criteria.iter().map(|c| c.name()).collect();
    names.join("/")
}

/// Days since 1970-01-01 to year, month, day in the Gregorian calendar.
pub(crate) fn civil(days: i64) -> (i64, u32, u32) {
    // Count from 0000-03-01, so that leap days end a year.
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day = days.rem_euclid(146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day_of_month = (day - (153 * month + 2) / 5 + 1) as u32;
    let month = if month < 10 { month + 3 } else { month - 9 } as u32;
    (year + era * 400 + (month <= 2) as i64, month, day_of_month)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(-1), (1969, 12, 31));
        assert_eq!(civil(11_016), (2000, 2, 29));
        assert_eq!(civil(19_877), (2024, 6, 3));
        let taken = 19_877 * 86_400 + 5;
        let label = |c: Criterion| c.date_label(c.key(taken, 0, FolderId(0)));
        assert_eq!(label(Criterion::Day).as_deref(), Some("2024-06-03"));
        assert_eq!(label(Criterion::Month).as_deref(), Some("2024-06"));
        assert_eq!(label(Criterion::Year).as_deref(), Some("2024"));
        assert_eq!(Criterion::Day.date_label(NO_KEY), None);
    }
}
