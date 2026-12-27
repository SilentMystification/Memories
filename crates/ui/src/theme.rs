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

/// Letters that can be read on a color.
pub fn readable_on(color: Color) -> Color {
    let [light, dark] = [LIGHT, rgb(0x1B1D21)];
    match contrast(light, color) >= contrast(dark, color) {
        true => light,
        false => dark,
    }
}

/// Of the notice that only a part of the photos is shown.
pub const FILTER: Color = rgb(0xB3323A);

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

/// Colors that say what kind of news something is. See [`Theme::tone`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tone {
    Gray,
    Green,
    Orange,
    Red,
    DeepRed,
    Blue,
    Violet,
    Gold,
    Crimson,
}

/// For the values of the field "Color", in their order.
pub const LABELS: [Color; 5] = [
    rgb(0xE5484D),
    rgb(0xF5C518),
    rgb(0x46A758),
    rgb(0x3E8BFF),
    rgb(0x9B5DE5),
];

/// For titles of groups, in two rows. Their lightness follows from the background: see
/// [`Theme::readable`].
pub const GROUP_COLORS: [Color; 10] = [
    rgb(0xE5484D),
    rgb(0xF2783C),
    rgb(0xF5C518),
    rgb(0x9BC53D),
    rgb(0x46A758),
    rgb(0x1FB5A8),
    rgb(0x3E8BFF),
    rgb(0x6E6BF5),
    rgb(0xB15DE5),
    rgb(0xE85AA8),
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

    /// Everything else follows from the background, so that it can be read. A bright one looks
    /// like the light mode of other programs, and any other like a dark mode: sheets are
    /// brighter than what is below them, and nearly white in a light one.
    pub fn theme(self) -> Theme {
        let [inside, outside] = self.0.map(Hsv::color);
        let own = [inside, outside].map(Lch::from);
        // Neighbors on the circle of colors go together. Nearly gray has no neighbors.
        let strong = if own[0].chroma >= own[1].chroma {
            own[0]
        } else {
            own[1]
        };
        let tint = strong.chroma.min(0.05);
        let hue = strong.hue;
        let inks = [(0.965, 0.25 * tint), (0.17, 0.4 * tint)];
        let inks = inks.map(|(light, chroma)| Lch { light, chroma, hue }.color());
        let worst = |ink: Color| contrast(ink, inside).min(contrast(ink, outside));
        let light = worst(inks[1]) > worst(inks[0]);
        let ink = inks[light as usize];
        let brightest = own[0].light.max(own[1].light);
        let middle = (own[0].light + own[1].light) / 2.0;
        let sheet = if light {
            Lch {
                light: (brightest + 0.6 * (1.0 - brightest)).max(0.93),
                chroma: 0.25 * tint,
                hue,
            }
        } else {
            Lch {
                light: middle + 0.05,
                chroma: tint,
                hue,
            }
        };
        // Away from the text if the background is neither dark nor bright.
        let surface = sheet.until(light, |color| contrast(color, ink) >= 9.0);
        let accent = Lch {
            light: if light { 0.52 } else { 0.78 },
            chroma: 0.12,
            hue: if strong.chroma < 0.02 {
                265.0
            } else {
                hue + 20.0
            },
        };
        Theme {
            name: "",
            outside,
            inside,
            ink,
            surface,
            accent: accent.until(!light, |color| contrast(color, surface) >= 5.0),
            caution: THEMES[if light { 4 } else { 0 }].caution,
        }
    }
}

/// A color as people see it: how light it is from 0 to 1, how strong, and its place on the
/// circle of colors in degrees. Steps of the same size look the same everywhere, unlike in
/// [`Hsv`], where a yellow is far brighter than a blue of the same brightness. Known as OKLCH.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lch {
    pub light: f32,
    pub chroma: f32,
    pub hue: f32,
}

impl From<Color> for Lch {
    fn from([r, g, b, _]: Color) -> Self {
        let linear = |c: f32| match c {
            ..=0.04045 => c / 12.92,
            _ => ((c + 0.055) / 1.055).powf(2.4),
        };
        let [r, g, b] = [r, g, b].map(linear);
        let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
        let b = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
        Self {
            light: 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
            chroma: a.hypot(b),
            hue: b.atan2(a).to_degrees().rem_euclid(360.0),
        }
    }
}

impl Lch {
    fn linear(self) -> [f32; 3] {
        let (sin, cos) = self.hue.to_radians().sin_cos();
        let (a, b) = (self.chroma * cos, self.chroma * sin);
        let l = (self.light + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
        let m = (self.light - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
        let s = (self.light - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
        [
            4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
            -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
            -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
        ]
    }

    /// As strong as a screen can show it, with the same lightness and hue.
    pub fn color(self) -> Color {
        let fits = |color: &Self| {
            let parts = color.linear();
            parts.iter().all(|part| (-0.0005..=1.0005).contains(part))
        };
        let weaker = |n: u32| Self {
            chroma: self.chroma * (1.0 - n as f32 / 32.0),
            ..self
        };
        let found = (0..=32).map(weaker).find(fits).unwrap_or(weaker(32));
        let encoded = |c: f32| match c.clamp(0.0, 1.0) {
            c @ ..=0.003_130_8 => c * 12.92,
            c => 1.055 * c.powf(1.0 / 2.4) - 0.055,
        };
        let [r, g, b] = found.linear().map(encoded);
        [r, g, b, 1.0]
    }

    /// Lighter or darker, as little as possible, until it is good enough.
    fn until(self, lighter: bool, enough: impl Fn(Color) -> bool) -> Color {
        let goal = lighter as u32 as f32;
        let steps = (0..=40).map(|n| Self {
            light: self.light + (goal - self.light) * n as f32 / 40.0,
            ..self
        });
        let mut colors = steps.map(Self::color);
        colors
            .find(|color| enough(*color))
            .unwrap_or([goal, goal, goal, 1.0])
    }
}

impl Theme {
    /// Dark text on a bright background, as in the light mode of other programs.
    pub fn is_light(&self) -> bool {
        self.ink.iter().take(3).sum::<f32>() < 1.5
    }

    /// Below what is in front. A strong shadow on a bright background looks dirty.
    pub fn shadow(&self) -> Color {
        if self.is_light() {
            let mut color = self.ink;
            color[3] = 0.16;
            color
        } else {
            [0.0, 0.0, 0.0, 0.38]
        }
    }

    /// Over everything that cannot be reached now. `strength` is for a dark background.
    pub fn veil(&self, strength: f32) -> Color {
        let share = if self.is_light() { 0.55 } else { 1.0 };
        [0.0, 0.0, 0.0, strength * share]
    }

    /// Around what tells that something went wrong.
    pub fn alarm(&self) -> Color {
        self.tone(Tone::Red)
    }

    /// Of notices. Soft ones, which can be seen on dark and on light backgrounds.
    pub fn tone(&self, tone: Tone) -> Color {
        rgb(match tone {
            Tone::Gray => 0x8E96A8,
            Tone::Green => 0x57B894,
            Tone::Orange => 0xEBA05A,
            Tone::Red => 0xEC8079,
            Tone::DeepRed => 0xD13B55,
            Tone::Blue => 0x67A5F0,
            Tone::Violet => 0xA48AEE,
            Tone::Gold => 0xDDB65C,
            Tone::Crimson => 0xF0208A,
        })
    }

    /// The same color, as light as it has to be to read text in it on the background.
    pub fn readable(&self, color: Color) -> Color {
        Lch::from(color).until(!self.is_light(), |color| {
            contrast(color, self.inside).min(contrast(color, self.outside)) >= 4.5
        })
    }

    /// Around such text. It sets it apart from photos too.
    pub fn text_outline(&self) -> Color {
        if self.is_light() {
            [1.0, 1.0, 1.0, 0.85]
        } else {
            [0.0, 0.0, 0.0, 0.7]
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
                    // Colors of groups can be read too, as far as any text can.
                    let best = contrast(same.ink, same.inside);
                    for label in LABELS {
                        let ratio = contrast(same.readable(label), same.inside);
                        assert!(ratio >= best.min(4.5) - 0.3, "{own:?}: {ratio} of {best}");
                    }
                }
            }
        }
        for damaged in ["own", "own 1 2 3", "own 1 2 3 4 5 99", "own a b c d e f"] {
            assert_eq!(by_name(damaged), THEMES[0], "{damaged}");
        }
    }

    #[test]
    fn colors_come_back_and_keep_their_hue() {
        for hex in [0xFFFFFF, 0x000000, 0xE5484D, 0x3E8BFF, 0x808080, 0x46A758] {
            let color = rgb(hex);
            let back = Lch::from(color).color();
            let far = (0..3)
                .map(|i| (color[i] - back[i]).abs())
                .fold(0.0, f32::max);
            assert!(far < 0.004, "{hex:06X}: {back:?}");
        }
        let red = Lch::from(rgb(0xE5484D));
        let light = Lch::from(red.until(true, |c| contrast(c, rgb(0x000000)) >= 12.0));
        assert!((light.hue - red.hue).abs() < 4.0 && light.light > red.light);
    }

    #[test]
    fn a_bright_background_makes_a_light_mode() {
        let own = |parts: [u8; 3]| Own([Hsv { parts }; 2]).theme();
        let (paper, night) = (own([40, 3, 48]), own([48, 25, 9]));
        assert!(paper.is_light() && !night.is_light());
        let lightness = |color: Color| Lch::from(color).light;
        assert!(lightness(paper.surface) > 0.93);
        assert!(lightness(night.surface) > lightness(night.inside));
        assert!(paper.shadow()[3] < night.shadow()[3]);
        assert!(THEMES[4].is_light() && !THEMES[0].is_light());
        // A hint of the background, and never a strange color for gray.
        let gray = own([0, 0, 12]);
        assert!(Lch::from(gray.surface).chroma < 0.01);
        assert!(Lch::from(gray.accent).chroma > 0.05);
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
