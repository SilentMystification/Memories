use crate::calendar::weekday;
pub(crate) use memories_core::date::civil;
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
    /// Only made for the calendar: nobody chooses them.
    Week,
    Hour,
    /// The same by when the file was made, which a copy can set anew.
    CreatedYear,
    CreatedMonth,
    CreatedDay,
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
    pub const ALL: [Self; 8] = [
        Self::Device,
        Self::Folder,
        Self::Year,
        Self::Month,
        Self::Day,
        Self::CreatedYear,
        Self::CreatedMonth,
        Self::CreatedDay,
    ];

    /// Stable name, used in saved data.
    pub fn name(self) -> Cow<'static, str> {
        let name = match self {
            Self::Device => "device",
            Self::Folder => "folder",
            Self::Year => "year",
            Self::Month => "month",
            Self::Day => "day",
            Self::Week => "week",
            Self::Hour => "hour",
            Self::CreatedYear => "created-year",
            Self::CreatedMonth => "created-month",
            Self::CreatedDay => "created-day",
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
        if let Some(own) = [Self::Week, Self::Hour]
            .into_iter()
            .find(|c| c.name() == name)
        {
            return Some(own);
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

    /// By a date, of the photo or of its file.
    pub fn is_date(self) -> bool {
        self.is_created()
            || matches!(
                self,
                Self::Year | Self::Month | Self::Week | Self::Day | Self::Hour
            )
    }

    /// Reads the date of the file in place of that of the photo.
    pub fn is_created(self) -> bool {
        matches!(
            self,
            Self::CreatedYear | Self::CreatedMonth | Self::CreatedDay
        )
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
                    Self::Year | Self::CreatedYear => year,
                    Self::Month | Self::CreatedMonth => year * 12 + month - 1,
                    // Its Monday.
                    Self::Week => day - weekday(day),
                    Self::Hour => taken.div_euclid(3600),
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
            Self::Year | Self::CreatedYear => Some(format!("{key}")),
            Self::Month | Self::CreatedMonth => Some(format!(
                "{}-{:02}",
                key.div_euclid(12),
                key.rem_euclid(12) + 1
            )),
            Self::Day | Self::CreatedDay => Some(day_name(key)),
            Self::Week => Some(format!("{} \u{2013} {}", day_name(key), day_name(key + 6))),
            Self::Hour => {
                let (day, hour) = (key.div_euclid(24), key.rem_euclid(24));
                Some(format!("{} {hour:02}:00", day_name(day)))
            }
        }
    }
}

fn day_name(day: i64) -> String {
    let (year, month, day) = civil(day);
    format!("{year}-{month:02}-{day:02}")
}

/// Identifies an ordered list of criteria in saved data, such as `device/day`.
pub fn layout_name(criteria: &[Criterion]) -> String {
    let names: Vec<_> = criteria.iter().map(|c| c.name()).collect();
    names.join("/")
}
