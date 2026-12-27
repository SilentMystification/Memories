//! Colors for the filters of a search, such as `near:` and `camera:`. Every filter has its own.
//!
//! Those that every library has go once around the circle of colors, with those about the same
//! thing beside each other: all places are green to blue, all dates blue to violet. They are
//! light, and neighbors differ in lightness as well. Filters of the user are darker, and each
//! gets the point that is farthest from all colors that are used already.

use crate::theme::{Color, Lch};
use memories_engine::{fields, Fields};
use std::collections::HashMap;

/// Names of the same filter share a line. Their order is that of the colors.
const USUAL: [&[&str]; 33] = [
    &["is"],
    &["flag"],
    &["stars", "star", "rating"],
    &["color"],
    &["status"],
    &["keyword"],
    &["mp", "megapixels"],
    &["mb", "size"],
    &["width"],
    &["height"],
    &["near"],
    &["place", "location"],
    &["town"],
    &["city"],
    &["state"],
    &["country"],
    &["continent"],
    &["date", "taken"],
    &["year"],
    &["before", "until"],
    &["after", "since", "from"],
    &["hour", "time"],
    &["import", "imported"],
    &["camera", "device"],
    &["lens"],
    &["folder"],
    &["origin"],
    &["file", "path"],
    &["note"],
    &["caption", "title"],
    &["text", "says"],
    &["shows"],
    &["group"],
];
/// Where the circle begins, in degrees: with a red.
const FIRST: f32 = 20.0;
const CHROMA: f32 = 0.13;
/// Of neighbors, in turn.
const LIGHT: [f32; 2] = [0.80, 0.70];
/// For those of the user.
const DEEP: f32 = 0.52;

fn usual(index: usize) -> Lch {
    Lch {
        // With an odd number, the last one is between its neighbors.
        light: match index + 1 == USUAL.len() && index.is_multiple_of(2) {
            true => (LIGHT[0] + LIGHT[1]) / 2.0,
            false => LIGHT[index % 2],
        },
        chroma: CHROMA,
        hue: (FIRST + index as f32 * 360.0 / USUAL.len() as f32) % 360.0,
    }
}

/// How different two colors look.
fn distance(a: Lch, b: Lch) -> f32 {
    let place = |c: Lch| {
        let (sin, cos) = c.hue.to_radians().sin_cos();
        [c.light, c.chroma * cos, c.chroma * sin]
    };
    let (a, b) = (place(a), place(b));
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

/// The point on the circle that is farthest from those of the user, and of several the one that
/// looks least like the usual colors.
fn farthest(own: &[Lch]) -> Lch {
    let points = (0..180).map(|step| Lch {
        light: DEEP,
        chroma: CHROMA,
        hue: step as f32 * 2.0,
    });
    let apart = |a: f32, b: f32| {
        let apart = (a - b).abs();
        apart.min(360.0 - apart)
    };
    let worth = |point: Lch| {
        let others = own.iter().map(|other| apart(point.hue, other.hue));
        let others = others.fold(f32::MAX, f32::min);
        let usual = (0..USUAL.len()).map(|index| distance(point, usual(index)));
        // Steps of 2 degrees, so nearly the same counts as the same.
        (
            others.min(360.0).round() as i32,
            usual.fold(f32::MAX, f32::min),
        )
    };
    let best = points.max_by(|a, b| {
        let ((a, near_a), (b, near_b)) = (worth(*a), worth(*b));
        a.cmp(&b).then(near_a.total_cmp(&near_b))
    });
    best.unwrap_or(usual(0))
}

/// The color of each filter by its name in small letters. A filter of the user keeps its color
/// while others are added.
pub fn colors(known: &Fields) -> HashMap<String, Color> {
    let mut out = HashMap::new();
    let mut add = |name: &str, color: Lch| {
        out.insert(format!("{name}s"), color.color());
        out.insert(name.to_owned(), color.color());
    };
    for (index, names) in USUAL.iter().enumerate() {
        names.iter().for_each(|name| add(name, usual(index)));
    }
    let mut own: Vec<_> = known
        .fields
        .iter()
        .filter(|f| f.id > fields::COLOR)
        .collect();
    own.sort_by_key(|field| field.id);
    let mut used = Vec::new();
    for field in own {
        let name = field.name.to_lowercase();
        if !USUAL.iter().any(|names| names.contains(&&*name)) {
            let color = farthest(&used);
            used.push(color);
            add(&name, color);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{contrast, readable_on};
    use memories_engine::{search_filters, Field};

    fn with(names: &[&str]) -> Fields {
        let field = |(i, name): (usize, &&str)| Field {
            id: 10 + i as u32,
            name: (*name).into(),
            exclusive: false,
        };
        Fields {
            fields: names.iter().enumerate().map(field).collect(),
            values: Vec::new(),
        }
    }

    #[test]
    fn every_filter_has_a_color_that_letters_can_be_read_on() {
        let known = with(&["Person", "Event", "Keyword", "Flag", "Status"]);
        let colors = colors(&known);
        for filter in search_filters(&known) {
            let color = colors.get(&filter);
            let color = *color.unwrap_or_else(|| panic!("{filter} has none"));
            let contrast = contrast(color, readable_on(color));
            assert!(contrast >= 4.5, "{filter}: {contrast}");
        }
        assert_eq!(colors["near"], colors["nears"]);
        assert_ne!(colors["near"], colors["place"]);
    }

    #[test]
    fn colors_of_the_user_are_far_from_all_others() {
        let names = ["person", "event", "client", "pet"];
        let color = |known: &Fields, name: &str| Lch::from(colors(known)[name]);
        let all = with(&names);
        // The usual ones among themselves.
        let mut least = f32::MAX;
        for a in 0..USUAL.len() {
            for b in 0..a {
                least = least.min(distance(usual(a), usual(b)));
            }
        }
        assert!(least > 0.045, "{least}");
        for (i, name) in names.iter().enumerate() {
            let own = color(&all, name);
            for usual in 0..USUAL.len() {
                let usual = Lch::from(super::usual(usual).color());
                assert!(distance(own, usual) > 0.15, "{name}");
            }
            // It does not change when others are added.
            assert_eq!(own, color(&with(&names[..=i]), name));
        }
        // The second one is opposite of the first, and the next two are between them.
        let hue = |name| color(&all, name).hue;
        let apart = |a, b| {
            let apart: f32 = (hue(a) - hue(b)).abs();
            apart.min(360.0 - apart)
        };
        assert!(apart("person", "event") > 150.0);
        assert!(apart("client", "person").min(apart("client", "event")) > 60.0);
        assert!(apart("pet", "client") > 120.0);
    }
}
