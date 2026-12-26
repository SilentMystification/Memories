//! One picture that stands for a video.

/// Pixels in sRGB, with a fourth channel that is always opaque.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Where to look for a picture, in milliseconds: a little into the video, because many
/// begin with something black, and further on if that is not enough.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn places(duration: u32) -> [u32; 4] {
    let part = |n: u32| (duration as u64 * n as u64 / 100) as u32;
    // Of an unknown length, all that is certain is the beginning.
    let first = if duration == 0 { 0 } else { part(30).min(1000) };
    [first, part(20), part(50), part(80)]
}

/// Hardly shows anything: black, or nearly the same dark color everywhere.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn is_dark(picture: &Picture) -> bool {
    let pixels = picture.rgba.as_chunks::<4>().0;
    let step = (pixels.len() / 4096).max(1);
    let light = |pixel: &[u8; 4]| (2 * pixel[0] as u32 + 5 * pixel[1] as u32 + pixel[2] as u32) / 8;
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

    fn picture(width: u32, height: u32, pixel: impl Fn(u32) -> u8) -> Picture {
        let rgba = (0..width * height).flat_map(|i| [pixel(i), pixel(i), pixel(i), 255]);
        Picture {
            width,
            height,
            rgba: rgba.collect(),
        }
    }

    #[test]
    fn black_pictures_are_recognized() {
        assert!(is_dark(&picture(100, 100, |i| (i % 20) as u8)));
        assert!(!is_dark(&picture(100, 100, |_| 128)));
        // The moon.
        assert!(!is_dark(&picture(100, 100, |i| (i < 400) as u8 * 200)));
    }

    #[test]
    fn looks_a_little_into_the_video() {
        assert_eq!(places(0), [0; 4]);
        assert_eq!(places(1000)[0], 300);
        assert_eq!(places(60_000), [1000, 12_000, 30_000, 48_000]);
        assert!(places(u32::MAX).iter().all(|at| *at < u32::MAX));
    }
}
