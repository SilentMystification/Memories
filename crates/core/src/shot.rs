/// How a photo was exposed, as its file says it. 0 for what the file does not say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Shot {
    /// Microseconds that the shutter was open.
    pub time: u32,
    /// The aperture as a number after `f/`, times 100.
    pub aperture: u16,
    pub iso: u32,
    /// By how much the user or the camera made it brighter on purpose, in hundredths of a step.
    pub bias: i16,
    /// Tenths of a millimeter.
    pub focal: u16,
    /// The camera took it as one of several with different exposures.
    pub bracket: bool,
}

impl Shot {
    /// How bright the same scene becomes with this exposure, in steps. One more is twice the
    /// light. `None` if the file does not say enough. Lenses without electronics have no
    /// aperture, which is the same for all photos of a series then.
    pub fn light(&self) -> Option<f32> {
        if self.time == 0 || self.iso == 0 {
            return None;
        }
        let aperture = match self.aperture {
            0 => 1.0,
            aperture => aperture as f32 / 100.0,
        };
        let seconds = self.time as f32 / 1e6;
        Some((seconds * self.iso as f32 / 100.0 / (aperture * aperture)).log2())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn light_doubles_with_each_step() {
        let shot = Shot {
            time: 8000,
            aperture: 800,
            iso: 100,
            ..Default::default()
        };
        let light = shot.light().unwrap();
        let more = |other: Shot| other.light().unwrap() - light;
        let (time, iso, aperture) = (16_000, 200, 400);
        assert!((more(Shot { time, ..shot }) - 1.0).abs() < 0.01);
        assert!((more(Shot { iso, ..shot }) - 1.0).abs() < 0.01);
        assert!((more(Shot { aperture, ..shot }) - 2.0).abs() < 0.01);
        assert!(Shot {
            aperture: 0,
            ..shot
        }
        .light()
        .is_some());
        assert_eq!(Shot { iso: 0, ..shot }.light(), None);
        assert_eq!(Shot::default().light(), None);
    }
}
