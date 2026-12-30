//! The time in a video that plays: that of the sound, as far as there is some, and otherwise that
//! of the clock.

use std::time::{Duration, Instant};

/// Times in the video are in millionths of a second.
#[derive(Default)]
pub struct Pace {
    at: i64,
    since: Option<Instant>,
}

impl Pace {
    pub fn go(&mut self, to: i64) {
        (self.at, self.since) = (to, None);
    }

    /// It goes on from here, if it does not already.
    pub fn run(&mut self, now: Instant) {
        self.since.get_or_insert(now);
    }

    pub fn stop(&mut self, now: Instant) {
        self.at = self.at(now);
        self.since = None;
    }

    pub fn at(&self, now: Instant) -> i64 {
        let passed = |since: Instant| now.saturating_duration_since(since).as_micros() as i64;
        self.at + self.since.map_or(0, passed)
    }

    /// The sound is here. Never goes back: pictures wait until the sound is there.
    pub fn follow(&mut self, sound: i64, now: Instant) {
        if self.since.is_some() {
            let before = self.at;
            (self.at, self.since) = (sound.max(before), Some(now));
        }
    }
}

/// What to do with the next picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Show,
    /// Too late for it. The one after it is better.
    Skip,
    Wait(Duration),
}

/// Beyond this, pictures are left out to catch up.
const LATE: i64 = 60_000;
/// But one is shown after so long.
const STARES: Duration = Duration::from_millis(200);

/// `shown` is how long ago the last one was shown.
pub fn turn(picture: i64, at: i64, shown: Duration) -> Turn {
    match picture - at {
        early if early > 0 => Turn::Wait(Duration::from_micros(early as u64)),
        late if late < -LATE && shown < STARES => Turn::Skip,
        _ => Turn::Show,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_follow_the_sound_and_then_the_clock() {
        let start = Instant::now();
        let after = |ms| start + Duration::from_millis(ms);
        let mut pace = Pace::default();
        pace.go(1_000_000);
        assert_eq!(pace.at(after(50)), 1_000_000);
        pace.run(after(100));
        // The sound begins late.
        pace.follow(1_000_000, after(140));
        assert_eq!(pace.at(after(150)), 1_010_000);
        pace.follow(1_005_000, after(150));
        pace.follow(1_090_000, after(240));
        // It has ended, and the pictures go on.
        assert_eq!(pace.at(after(340)), 1_190_000);
        pace.stop(after(340));
        pace.follow(9_000_000, after(400));
        assert_eq!(pace.at(after(900)), 1_190_000);
    }

    #[test]
    fn late_pictures_are_left_out_but_never_all() {
        let ms = Duration::from_millis;
        assert_eq!(turn(40_000, 0, ms(10)), Turn::Wait(ms(40)));
        assert_eq!(turn(0, 20_000, ms(10)), Turn::Show);
        assert_eq!(turn(0, 90_000, ms(10)), Turn::Skip);
        assert_eq!(turn(0, 90_000, ms(300)), Turn::Show);
    }
}
