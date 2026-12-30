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
