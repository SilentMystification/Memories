//! The settings in the catalog: for each, its name, how it is written and how it is read.
//! A value that cannot be read leaves the usual one.

use super::*;

struct Setting {
    name: &'static str,
    write: fn(&Preferences) -> String,
    read: fn(&mut Preferences, &str),
}

macro_rules! setting {
    ($name:literal, $write:expr, $read:expr) => {
        Setting {
            name: $name,
            write: $write,
            read: $read,
        }
    };
}

macro_rules! flag {
    ($name:literal, $($field:ident).+) => {
        setting!($name, |p| p.$($field).+.to_string(), |p, value| {
            if let Ok(on) = value.parse() {
                p.$($field).+ = on;
            }
        })
    };
}

macro_rules! text {
    ($name:literal, $($field:ident).+) => {
        setting!($name, |p| p.$($field).+.clone(), |p, value| {
            p.$($field).+ = value.into();
        })
    };
}

macro_rules! list {
    ($name:literal, $($field:ident).+) => {
        setting!($name, |p| p.$($field).+.join("\n"), |p, value| {
            let lines = value.lines().filter(|line| !line.is_empty());
            p.$($field).+ = lines.map(str::to_owned).collect();
        })
    };
}

macro_rules! path {
    ($name:literal, $($field:ident).+) => {
        setting!(
            $name,
            |p| {
                let path = p.$($field).+.as_ref();
                path.map_or(String::new(), |path| path.to_string_lossy().into())
            },
            |p, value| {
                p.$($field).+ = Some(value).filter(|path| !path.is_empty()).map(PathBuf::from);
            }
        )
    };
}

const SETTINGS: &[Setting] = &[
    flag!("slides_shuffled", slides.shuffled),
    flag!("export_plain", export.plain),
    flag!("ask_cameras", ask_cameras),
    flag!("group_bursts", bursts),
    flag!("remember_searches", habits),
    // Not `look_for_updates` any more, which was off until the user wanted it.
    flag!("tell_versions", updates),
    text!("passed_version", passed_version),
    setting!("update_track", |p| p.track.name().to_owned(), |p, value| {
        if let Some(track) = memories_online::update::Track::ALL
            .into_iter()
            .find(|track| track.name() == value)
        {
            p.track = track;
        }
    }),
    flag!("recognize_people", people),
    flag!("read_text", texts),
    flag!("show_documents", documents),
    flag!("join_live_photos", live),
    flag!("search_content", looks),
    flag!("still", still),
    flag!("motion", motion),
    flag!("breathing", breathing),
    flag!("smooth", smooth),
    flag!("vsync", frames.vsync),
    flag!("triple_buffering", frames.triple),
    flag!("low_latency", frames.low_latency),
    flag!("notices", notices),
    flag!("system_notices", system_notices),
    flag!("screen_on", screen_on),
    flag!("screen_always_on", screen_always_on),
    text!("theme", theme),
    text!("choosing", choosing),
    text!("font", font),
    text!("drawing_gpu", drawing_gpu),
    list!("last_groups", last_groups),
    list!("recent_values", recent_values),
    list!("silenced", silenced),
    list!("screens", screens),
    list!("skipped", skipped),
    list!("spared_gpus", spared_gpus),
    path!("export_folder", export.folder),
    path!("library", library),
    path!("backup", backup),
    setting!(
        "max_thumb",
        |p| p.settings.max_thumb.px().to_string(),
        |p, value| {
            if let Some(size) = value.parse().ok().and_then(ThumbSize::new) {
                p.settings.max_thumb = size;
            }
        }
    ),
    setting!(
        "photo_memory",
        |p| p.settings.photo_memory.to_string(),
        |p, value| {
            if let Some(memory) = number(value, |n| Settings::PHOTO_MEMORY.contains(n)) {
                p.settings.photo_memory = memory;
            }
        }
    ),
    setting!(
        "export_quality",
        |p| p.export.quality.to_string(),
        |p, value| {
            if let Some(quality) = number(value, |n| ExportChoices::QUALITIES.contains(n)) {
                p.export.quality = quality;
            }
        }
    ),
    setting!(
        "export_longest",
        |p| p.export.longest.to_string(),
        |p, value| {
            if let Some(longest) = number(value, |n| ExportChoices::SIZES.contains(n)) {
                p.export.longest = longest;
            }
        }
    ),
    setting!(
        "slide_seconds",
        |p| p.slides.seconds.to_string(),
        |p, value| {
            if let Ok(seconds) = value.parse::<u16>() {
                p.slides.seconds = seconds.clamp(1, 3600);
            }
        }
    ),
    setting!(
        "slides_places",
        |p| slides_text(&p.slides.places),
        |p, value| p.slides.places = slides_places(value)
    ),
    setting!(
        "cameras",
        |p| cameras::rules_text(&p.cameras),
        |p, value| p.cameras = cameras::read_rules(value)
    ),
    setting!("criteria", |p| layout_name(&p.criteria), |p, value| {
        let criteria = value.split('/').filter_map(Criterion::from_name);
        let criteria = criteria.filter(|criterion| !matches!(criterion, Criterion::Inner(..)));
        p.criteria = criteria.take(MOST_CRITERIA).collect();
    }),
    setting!("spacing", |p| p.spacing.to_string(), |p, value| {
        if let Some(spacing) = number(value, |n| Preferences::SPACINGS.contains(n)) {
            p.spacing = spacing;
        }
    }),
    setting!("grid", |p| (p.grid as u8).to_string(), |p, value| p.grid =
        value == "1"),
    setting!(
        "calendar",
        |p| p.calendar.map_or("", Period::name).to_owned(),
        |p, value| p.calendar = Period::from_name(value)
    ),
    setting!(
        "group_colors",
        |p| (p.group_colors as u8).to_string(),
        |p, value| p.group_colors = value == "1"
    ),
    setting!(
        "processor_limit",
        |p| p.processor_limit.to_string(),
        |p, value| {
            if let Some(limit) = number(value, |n| Preferences::LIMITS.contains(n)) {
                p.processor_limit = limit;
            }
        }
    ),
    setting!("card_limit", |p| p.card_limit.to_string(), |p, value| {
        if let Some(limit) = number(value, |n| Preferences::LIMITS.contains(n)) {
            p.card_limit = limit;
        }
    }),
    setting!("face_model", |p| p.face_model.clone(), |p, value| p
        .face_model =
        memories_faces::model(value).id.into()),
    setting!("look_model", |p| p.look_model.clone(), |p, value| p
        .look_model =
        memories_looking::model(value).id.into()),
    setting!(
        "timeline",
        |p| p.timeline.map_or(String::new(), |on| on.to_string()),
        |p, value| p.timeline = value.parse().ok()
    ),
    setting!("log_console", |p| p.log.console.to_string(), |p, value| {
        p.log.console = value.parse().unwrap_or(LevelFilter::Off);
    }),
    setting!("log_file", |p| p.log.file.to_string(), |p, value| {
        p.log.file = value.parse().unwrap_or(LevelFilter::Off);
    }),
    setting!("import_folders", |p| p.folders.name().into(), |p, value| {
        p.folders = ImportFolders::from_name(value).unwrap_or_default()
    }),
];

fn number<T: std::str::FromStr>(value: &str, fits: impl Fn(&T) -> bool) -> Option<T> {
    value.parse().ok().filter(|number| fits(number))
}

fn slides_text(places: &[SlidesPlace]) -> String {
    let line = |place: &SlidesPlace| {
        let group = place.group.map_or("-".into(), |id| id.to_string());
        format!("{group} {}", place.screen.replace(['\n', '\r'], " "))
    };
    places.iter().map(line).collect::<Vec<_>>().join("\n")
}

/// One in each line: the number of the group, or a dash, and the name of the screen.
fn slides_places(text: &str) -> Vec<SlidesPlace> {
    let place = |line: &str| {
        let (group, screen) = line.split_once(' ')?;
        Some(SlidesPlace {
            group: match group {
                "-" => None,
                id => Some(id.parse().ok()?),
            },
            screen: screen.to_owned(),
        })
    };
    text.lines().filter_map(place).take(MOST_SHOWS).collect()
}

pub(super) fn load(catalog: &Catalog) -> Preferences {
    read(|name| catalog.setting(name).ok().flatten())
}

fn read(get: impl Fn(&str) -> Option<String>) -> Preferences {
    let mut out = Preferences::default();
    for setting in SETTINGS {
        if let Some(value) = get(setting.name) {
            (setting.read)(&mut out, &value);
        }
    }
    // Its faces were found before there was a choice, and are not looked for again.
    if out.people && get("face_model").is_none() {
        out.face_model = memories_faces::FIRST_MODEL.into();
    }
    out
}

/// The name and the text of each setting.
pub(super) fn written(
    preferences: &Preferences,
) -> impl Iterator<Item = (&'static str, String)> + '_ {
    let settings = SETTINGS.iter();
    settings.map(|setting| (setting.name, (setting.write)(preferences)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(preferences: &Preferences) -> Preferences {
        let written: HashMap<_, _> = written(preferences).collect();
        read(|name| written.get(name).cloned())
    }

    #[test]
    fn every_setting_is_read_back_as_it_was_written() {
        assert_eq!(kept(&Preferences::default()), Preferences::default());
        let mut other = Preferences {
            spacing: Preferences::SPACINGS[0],
            grid: true,
            group_colors: true,
            theme: "Paper".into(),
            choosing: "brush".into(),
            bursts: false,
            screen_on: true,
            screen_always_on: true,
            people: true,
            looks: true,
            timeline: Some(false),
            silenced: vec!["one".into(), "two".into()],
            last_groups: vec!["Alps, 2024".into(), "Best".into()],
            recent_values: vec!["Group: Best".into(), "Cosplay: One, two".into()],
            library: Some("photos".into()),
            ..Preferences::default()
        };
        other.slides.places = vec![SlidesPlace {
            group: Some(4),
            screen: "a screen".into(),
        }];
        other.log.file = LevelFilter::Debug;
        other.frames = crate::Frames {
            vsync: false,
            triple: true,
            low_latency: true,
        };
        assert_eq!(kept(&other), other);
    }

    #[test]
    fn a_library_with_faces_keeps_the_model_that_found_them() {
        let model = |rows: &[(&str, &str)]| {
            let row = |name: &str| rows.iter().find(|row| row.0 == name);
            read(|name| row(name).map(|row| row.1.to_owned())).face_model
        };
        assert_eq!(model(&[]), "sface-2021dec");
        let people = ("recognize_people", "true");
        assert_eq!(model(&[people]), "sface-2021dec-w8");
        let small = ("face_model", "sface-2021dec-w8");
        assert_eq!(model(&[small]), "sface-2021dec-w8");
        assert_eq!(
            model(&[people, ("face_model", "auraface-v1")]),
            "auraface-v1"
        );
    }

    /// Each name is in the catalog of users. A second use of one would overwrite the first.
    #[test]
    fn no_two_settings_have_the_same_name() {
        let names: std::collections::HashSet<_> = SETTINGS.iter().map(|s| s.name).collect();
        assert_eq!(names.len(), SETTINGS.len());
    }
}
