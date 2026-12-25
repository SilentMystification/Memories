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

pub fn by_name(name: &str) -> &'static Theme {
    THEMES.iter().find(|t| t.name == name).unwrap_or(&THEMES[0])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG contrast ratio.
    fn contrast(a: Color, b: Color) -> f32 {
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
