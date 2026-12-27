//! Guesses whether the photo below the mouse is opened next, so that it is loaded before.
//!
//! Most of the time a mouse only passes, and each wrong guess reads and decodes a whole photo
//! for nothing. So the mouse has to stand still on a photo that one can really see, and the
//! more guesses were wrong, the longer it takes until the next one.

/// Seconds that the mouse has to stand still for the first guess, and at most.
const FIRST: f64 = 0.3;
const LONGEST: f64 = 5.0;
/// A photo has to cover this share of the window's shorter side. Nobody looks at one of many
/// small ones.
const LEAST: f32 = 0.125;

#[derive(Default)]
pub struct Pointing {
    on: Option<usize>,
    /// Seconds without a movement.
    still: f64,
    /// Guesses since the user has opened a photo.
    wrong: i32,
    guessed: bool,
}

impl Pointing {
    /// `on` is the photo below the mouse, with its longest side as a share of the window's
    /// shorter one. `moved` if the mouse or the camera did. Returns whether time has to go on.
    pub fn update(&mut self, on: Option<(usize, f32)>, moved: bool, seconds: f64) -> bool {
        let on = on.filter(|(_, share)| *share >= LEAST).map(|(i, _)| i);
        if moved || on != self.on || on.is_none() {
            (self.on, self.still, self.guessed) = (on, 0.0, false);
            return on.is_some();
        }
        if self.guessed {
            return false;
        }
        self.still += seconds;
        if self.still >= (FIRST * 2f64.powi(self.wrong)).min(LONGEST) {
            self.guessed = true;
            // Beyond this it would not get longer anyway.
            self.wrong = (self.wrong + 1).min(10);
        }
        true
    }

    /// The user opens a photo, so guessing makes sense.
    pub fn opened(&mut self) {
        self.wrong = 0;
    }

    /// The photo that is likely to be opened next.
    pub fn guess(&self) -> Option<usize> {
        self.on.filter(|_| self.guessed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: f64 = 1.0 / 60.0;

    /// Seconds until there is a guess about a photo the mouse stands still on.
    fn wait(pointing: &mut Pointing, photo: usize) -> f64 {
        pointing.update(Some((photo, 0.3)), true, STEP);
        let mut time = 0.0;
        while pointing.guess().is_none() {
            assert!(pointing.update(Some((photo, 0.3)), false, STEP));
            time += STEP;
            assert!(time < 20.0);
        }
        assert_eq!(pointing.guess(), Some(photo));
        assert!(!pointing.update(Some((photo, 0.3)), false, STEP), "at rest");
        time
    }

    #[test]
    fn a_mouse_that_moves_or_is_far_out_guesses_nothing() {
        let mut pointing = Pointing::default();
        for i in 0..2000 {
            // Over one photo after the other, with short stops.
            let moved = i % 12 == 0;
            pointing.update(Some((i / 12, 0.5)), moved, STEP);
            assert_eq!(pointing.guess(), None);
        }
        for _ in 0..2000 {
            assert!(!pointing.update(Some((7, 0.1)), false, STEP));
            assert_eq!(pointing.guess(), None, "too small to look at");
        }
    }

    #[test]
    fn wrong_guesses_make_it_careful() {
        let mut pointing = Pointing::default();
        let waits: Vec<f64> = (0..8).map(|i| wait(&mut pointing, i)).collect();
        assert!((waits[0] - FIRST).abs() < 0.05, "{waits:?}");
        assert!((waits[1] - 2.0 * FIRST).abs() < 0.05, "{waits:?}");
        assert!((waits[7] - LONGEST).abs() < 0.05, "{waits:?}");
        pointing.opened();
        assert!((wait(&mut pointing, 1) - FIRST).abs() < 0.05);
    }
}
