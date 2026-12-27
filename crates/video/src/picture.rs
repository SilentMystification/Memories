//! One picture that stands for a video.

/// Pixels in sRGB, with a fourth channel that is always opaque.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Why there is no picture of a video.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// Something is wrong with the file, or the system does not know its kind. For people.
    Cannot(String),
    /// This says nothing about the file. It may work another time.
    NotNow(&'static str),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Self::Cannot(why) => why,
            Self::NotNow(why) => why,
        })
    }
}

impl From<String> for Failure {
    fn from(why: String) -> Self {
        Self::Cannot(why)
    }
}

/// The first picture stands for a video, because no other is found as quickly. If it shows
/// nothing, the one after so many milliseconds may be better.
pub const LATER: u32 = 1000;

/// Hardly shows anything: black, or nearly the same dark color everywhere.
pub fn is_dark<const N: usize>(pixels: &[[u8; N]]) -> bool {
    const { assert!(N >= 3) };
    let step = (pixels.len() / 4096).max(1);
    let light = |pixel: &[u8; N]| (2 * pixel[0] as u32 + 5 * pixel[1] as u32 + pixel[2] as u32) / 8;
    let some = pixels.iter().step_by(step).map(light);
    let (mut count, mut bright) = (0, 0);
    for light in some {
        count += 1;
        bright += (light > 40) as u32;
    }
    // Lamps at night are enough.
    bright * 50 < count
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(pixel: impl Fn(u32) -> u8) -> Vec<[u8; 3]> {
        (0..10_000).map(|i| [pixel(i); 3]).collect()
    }

    #[test]
    fn black_pictures_are_recognized() {
        assert!(is_dark(&picture(|i| (i % 20) as u8)));
        assert!(!is_dark(&picture(|_| 128)));
        // The moon.
        assert!(!is_dark(&picture(|i| (i < 400) as u8 * 200)));
    }
}
