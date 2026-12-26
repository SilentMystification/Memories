/// sRGB color with opacity, each 0 to 1.
pub type Color = [f32; 4];

pub const fn rgb(hex: u32) -> Color {
    [
        (hex >> 16 & 255) as f32 / 255.0,
        (hex >> 8 & 255) as f32 / 255.0,
        (hex & 255) as f32 / 255.0,
        1.0,
    ]
}

pub fn alpha(color: Color, alpha: f32) -> Color {
    [color[0], color[1], color[2], color[3] * alpha]
}

pub fn mix(a: Color, b: Color, t: f32) -> Color {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub name: &'static str,
    pub outside: Color,
    pub inside: Color,
    /// Text and icons, readable on both background colors.
    pub ink: Color,
    /// Floating controls.
    pub surface: Color,
    pub accent: Color,
    /// Thin lines around photos that something is wrong with.
    pub caution: Color,
}

/// For the values of the field "Color", in their order.
pub const LABELS: [Color; 5] = [
    rgb(0xE5484D),
    rgb(0xF5C518),
    rgb(0x46A758),
    rgb(0x3E8BFF),
    rgb(0x9B5DE5),
];

/// Behind photos with stars.
pub const GLOW: Color = rgb(0xFFC53D);

impl Theme {
    /// The line around photos, in linear light. Light on dark backgrounds like the
    /// border of a print, and a fine gray on light ones.
    pub fn outline(&self) -> Color {
        let linear = |c: f32| ((c + 0.055) / 1.055).powf(2.4);
        let [r, g, b, _] = self.ink;
        let light = r + g + b > 1.5;
        [
            linear(r),
            linear(g),
            linear(b),
            if light { 0.8 } else { 0.45 },
        ]
    }
}

const LIGHT: Color = rgb(0xF2F3F5);

pub const THEMES: [Theme; 5] = [
    Theme {
        name: "Midnight",
        outside: rgb(0x0A1230),
        inside: rgb(0x2A1745),
        ink: LIGHT,
        surface: rgb(0x1B1D3C),
        accent: rgb(0x8EA2FF),
        caution: rgb(0xF0B429),
    },
    Theme {
        name: "Ember",
        outside: rgb(0x2E0A12),
        inside: rgb(0x24123A),
        ink: LIGHT,
        surface: rgb(0x38172A),
        accent: rgb(0xFF9A7A),
        caution: rgb(0xF0B429),
    },
    Theme {
        name: "Deep sea",
        outside: rgb(0x06181F),
        inside: rgb(0x123A42),
        ink: LIGHT,
        surface: rgb(0x12323B),
        accent: rgb(0x6FD6D0),
        caution: rgb(0xF0B429),
    },
    Theme {
        name: "Graphite",
        outside: rgb(0x0E0F11),
        inside: rgb(0x2A2C30),
        ink: LIGHT,
        surface: rgb(0x2B2D31),
        accent: rgb(0xB9C4D6),
        caution: rgb(0xF0B429),
    },
    Theme {
        name: "Paper",
        outside: rgb(0xFFFFFF),
        inside: rgb(0xC9CCD1),
        ink: rgb(0x1B1D21),
        surface: rgb(0xFFFFFF),
        accent: rgb(0x2B5FD9),
        caution: rgb(0x8A4B00),
    },
];

/// The background theme that a setting names.
pub fn by_name(name: &str) -> Theme {
    if let Some(own) = Own::from_name(name) {
        return own.theme();
    }
    *THEMES.iter().find(|t| t.name == name).unwrap_or(&THEMES[0])
}

/// A color as the user chooses it. Kept like this, because a black that was made
/// from a red has to stay red when it gets brighter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hsv {
    /// Hue, strength and brightness, in steps from 0 to [`Hsv::STEPS`].
    pub parts: [u8; 3],
}

impl Hsv {
    pub const STEPS: [u8; 3] = [72, 50, 50];

    fn shares(self) -> [f32; 3] {
        std::array::from_fn(|i| self.parts[i] as f32 / Self::STEPS[i] as f32)
    }

    pub fn color(self) -> Color {
        let [hue, strength, brightness] = self.shares();
        let part = |shift: f32| {
            let away = ((hue + shift).fract() * 6.0 - 3.0).abs() - 1.0;
            brightness * (1.0 - strength * (1.0 - away.clamp(0.0, 1.0)))
        };
        [part(0.0), part(2.0 / 3.0), part(1.0 / 3.0), 1.0]
    }

    pub fn nearest([r, g, b, _]: Color) -> Self {
        let (most, least) = (r.max(g).max(b), r.min(g).min(b));
        let range = most - least;
        let sixths = if range == 0.0 {
            0.0
        } else if most == r {
            ((g - b) / range).rem_euclid(6.0)
        } else if most == g {
            (b - r) / range + 2.0
        } else {
            (r - g) / range + 4.0
        };
        let strength = if most == 0.0 { 0.0 } else { range / most };
        let shares = [sixths / 6.0, strength, most];
        Self {
            parts: std::array::from_fn(|i| (shares[i] * Self::STEPS[i] as f32).round() as u8),
        }
    }
}

/// Background colors that the user chose: in the middle and at the edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Own(pub [Hsv; 2]);

impl Own {
    pub fn like(theme: &Theme) -> Self {
        Self([theme.inside, theme.outside].map(Hsv::nearest))
    }

    /// As it is saved, such as `own 50 30 20 48 40 9`.
    pub fn name(self) -> String {
        let parts = self.0.iter().flat_map(|color| color.parts);
        parts.fold("own".into(), |name, part| format!("{name} {part}"))
    }

    pub fn from_name(name: &str) -> Option<Self> {
        let parts = name.strip_prefix("own ")?.split(' ');
        let parts: Vec<u8> = parts.map(|n| n.parse().ok()).collect::<Option<_>>()?;
        let parts: [u8; 6] = parts.try_into().ok()?;
        let color = |from: usize| {
            let parts = [parts[from], parts[from + 1], parts[from + 2]];
            let known = (0..3).all(|i| parts[i] <= Hsv::STEPS[i]);
            known.then_some(Hsv { parts })
        };
        Some(Self([color(0)?, color(3)?]))
    }

    /// Everything else follows from the background, so that it can be read.
    pub fn theme(self) -> Theme {
        let [inside, outside] = self.0.map(Hsv::color);
        let dark = rgb(0x0B0C0E);
        let worst = |ink: Color| contrast(ink, inside).min(contrast(ink, outside));
        let light = worst(LIGHT) >= worst(dark);
        let (ink, far) = if light {
            (LIGHT, rgb(0x000000))
        } else {
            (dark, rgb(0xFFFFFF))
        };
        let away = |color: Color, to: Color, from: Color, ratio: f32| {
            let steps = (0..=20).map(|i| mix(color, to, i as f32 / 20.0));
            steps
                .into_iter()
                .find(|color| contrast(*color, from) >= ratio)
                .unwrap_or(to)
        };
        // A little closer to the text than the background, like a sheet above it.
        let sheet = mix(mix(inside, outside, 0.5), ink, 0.07);
        let surface = away(sheet, far, ink, 9.0);
        let [hue, strength, _] = self.0[0].shares();
        let steps = Hsv::STEPS.map(f32::from);
        let accent = Hsv {
            parts: [
                (hue * steps[0]) as u8,
                (strength.min(0.5) * steps[1]) as u8,
                if light {
                    Hsv::STEPS[2]
                } else {
                    Hsv::STEPS[2] / 2
                },
            ],
        };
        let to = if light { rgb(0xFFFFFF) } else { rgb(0x000000) };
        Theme {
            name: "",
            outside,
            inside,
            ink,
            surface,
            accent: away(accent.color(), to, surface, 5.0),
            caution: THEMES[if light { 0 } else { 4 }].caution,
        }
    }
}

/// WCAG contrast ratio.
pub(crate) fn contrast(a: Color, b: Color) -> f32 {
    let light = |c: Color| {
        let l = |v: f32| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * l(c[0]) + 0.7152 * l(c[1]) + 0.0722 * l(c[2])
    };
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_colors_are_kept_and_readable() {
        let steps = |part: usize| (0..=Hsv::STEPS[part]).step_by(5);
        for hue in steps(0).step_by(2) {
            for strength in steps(1) {
                for brightness in steps(2) {
                    let one = Hsv {
                        parts: [hue, strength, brightness],
                    };
                    let color = Hsv::nearest(one.color()).color();
                    let far = (0..3).map(|i| (color[i] - one.color()[i]).abs());
                    assert!(far.fold(0.0, f32::max) < 0.03, "{one:?}");
                    let own = Own([
                        one,
                        Hsv {
                            parts: [hue, 10, 25],
                        },
                    ]);
                    assert_eq!(Own::from_name(&own.name()), Some(own));
                    let theme = by_name(&own.name());
                    assert_eq!(theme.inside, one.color());
                    assert!(contrast(theme.ink, theme.surface) >= 7.0, "{own:?}");
                    assert!(contrast(theme.accent, theme.surface) >= 4.5, "{own:?}");
                    let same = Own([one; 2]).theme();
                    assert!(contrast(same.ink, same.inside) >= 4.0, "{own:?}");
                }
            }
        }
        for damaged in ["own", "own 1 2 3", "own 1 2 3 4 5 99", "own a b c d e f"] {
            assert_eq!(by_name(damaged), THEMES[0], "{damaged}");
        }
    }

    #[test]
    fn text_is_readable_everywhere() {
        for theme in THEMES {
            for background in [theme.inside, theme.outside, theme.surface] {
                let ratio = contrast(theme.ink, background);
                assert!(ratio >= 7.0, "{}: {ratio}", theme.name);
            }
            let ratio = contrast(theme.caution, theme.inside);
            assert!(ratio >= 3.0, "{}: {ratio}", theme.name);
            // Accents mark state and fill buttons with inverted text.
            assert!(
                contrast(theme.accent, theme.surface) >= 4.5,
                "{}",
                theme.name
            );
        }
    }
}
