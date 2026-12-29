//! Jumps to other times in a player that can lose them.
//!
//! The media engine of Windows does a jump on its own threads. It says only a little later that
//! it is on its way, and another one that begins before that can get lost. A finger on the line
//! sends many. So only one is on its way, the newest one follows, and the arrival is checked.
//!
//! A player that was paused a moment before can still go on by a picture after it has arrived.
//! So it is brought back as long as it stands still.

use std::time::{Duration, Instant};

/// A jump whose arrival is not reported by then has arrived, or was lost.
const PATIENCE: Duration = Duration::from_millis(500);
/// So many milliseconds beside the place are good enough.
const NEAR: u32 = 250;
const MOST_TRIES: u32 = 4;

struct Going {
    at: u32,
    since: Instant,
    arrived: bool,
    tries: u32,
}

/// Times are in milliseconds.
#[derive(Default)]
pub struct Jumps {
    wanted: Option<(u32, u32)>,
    going: Option<Going>,
    /// Where the last jump led, and how often it was tried, until it plays from there.
    stands: Option<(u32, u32)>,
}

/// What the player says about itself.
pub struct Now {
    pub time: Instant,
    pub seeking: bool,
    pub position: u32,
    /// 0 if it is not known.
    pub duration: u32,
    pub playing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    /// Begin this one.
    Go(u32),
    Wait,
    /// One has just come to its end.
    Arrived,
    Nothing,
}

impl Jumps {
    pub fn ask(&mut self, at: u32) {
        self.wanted = Some((at, 1));
        self.stands = None;
    }

    /// The player has reported an arrival.
    pub fn arrived(&mut self) {
        if let Some(going) = &mut self.going {
            going.arrived = true;
        }
    }

    pub fn is_busy(&self) -> bool {
        self.wanted.is_some() || self.going.is_some()
    }

    pub fn step(&mut self, now: &Now) -> Step {
        if now.playing {
            self.stands = None;
        }
        if !self.is_busy() {
            let (at, tries) = match self.stands {
                Some(stands) if !now.seeking => stands,
                _ => return Step::Nothing,
            };
            if tries >= MOST_TRIES || is_there(at, now, 0) {
                return Step::Nothing;
            }
            self.wanted = Some((at, tries + 1));
        }
        if now.seeking {
            return Step::Wait;
        }
        let mut ended = false;
        if let Some(going) = &self.going {
            let passed = now.time.saturating_duration_since(going.since);
            if !going.arrived && passed < PATIENCE {
                return Step::Wait;
            }
            let further = if now.playing {
                passed.as_millis() as u32
            } else {
                0
            };
            if !is_there(going.at, now, further)
                && self.wanted.is_none()
                && going.tries < MOST_TRIES
            {
                self.wanted = Some((going.at, going.tries + 1));
            }
            self.stands = (!now.playing).then_some((going.at, going.tries));
            self.going = None;
            ended = true;
        }
        match self.wanted.take() {
            Some((at, tries)) => {
                self.going = Some(Going {
                    at,
                    since: now.time,
                    arrived: false,
                    tries,
                });
                Step::Go(at)
            }
            None if ended => Step::Arrived,
            None => Step::Nothing,
        }
    }
}

/// `further` is what it may have played since then.
fn is_there(at: u32, now: &Now, further: u32) -> bool {
    let goal = match now.duration {
        0 => at,
        end => at.min(end),
    };
    let latest = goal.saturating_add(further).saturating_add(NEAR);
    now.position.saturating_add(NEAR) >= goal && now.position <= latest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(start: Instant, passed: u64, seeking: bool, position: u32) -> Now {
        Now {
            time: start + Duration::from_millis(passed),
            seeking,
            position,
            duration: 3000,
            playing: false,
        }
    }

    #[test]
    fn only_the_newest_jump_follows_and_a_lost_one_is_repeated() {
        let start = Instant::now();
        let mut jumps = Jumps::default();
        assert_eq!(jumps.step(&at(start, 0, false, 0)), Step::Nothing);
        jumps.ask(2000);
        assert_eq!(jumps.step(&at(start, 0, false, 0)), Step::Go(2000));
        // The player does not say yet that it is on its way.
        for next in [1500, 700, 0] {
            jumps.ask(next);
            assert_eq!(jumps.step(&at(start, 4, false, 0)), Step::Wait);
        }
        assert_eq!(jumps.step(&at(start, 8, true, 0)), Step::Wait);
        jumps.arrived();
        assert_eq!(jumps.step(&at(start, 20, false, 2000)), Step::Go(0));
        // Lost: nothing is reported, and it is still where it was.
        assert_eq!(jumps.step(&at(start, 300, false, 2000)), Step::Wait);
        assert_eq!(jumps.step(&at(start, 600, false, 2000)), Step::Go(0));
        jumps.arrived();
        assert_eq!(jumps.step(&at(start, 620, false, 0)), Step::Arrived);
        assert_eq!(jumps.step(&at(start, 630, false, 0)), Step::Nothing);
    }

    /// Windows does so if it was paused just before.
    #[test]
    fn one_that_goes_on_after_it_has_arrived_is_brought_back() {
        let start = Instant::now();
        let mut jumps = Jumps::default();
        jumps.ask(0);
        assert_eq!(jumps.step(&at(start, 0, false, 0)), Step::Go(0));
        jumps.arrived();
        assert_eq!(jumps.step(&at(start, 4, false, 0)), Step::Arrived);
        assert_eq!(jumps.step(&at(start, 30, false, 300)), Step::Go(0));
        jumps.arrived();
        assert_eq!(jumps.step(&at(start, 60, false, 0)), Step::Arrived);
        assert_eq!(jumps.step(&at(start, 90, false, 0)), Step::Nothing);
        // Once it plays, it may go anywhere, and stays where it is paused.
        let playing = Now {
            playing: true,
            ..at(start, 120, false, 10)
        };
        assert_eq!(jumps.step(&playing), Step::Nothing);
        assert_eq!(jumps.step(&at(start, 900, false, 800)), Step::Nothing);
    }

    #[test]
    fn a_player_that_never_arrives_is_not_asked_forever() {
        let start = Instant::now();
        let mut jumps = Jumps::default();
        jumps.ask(0);
        let mut asked = 0;
        for passed in (0..10_000).step_by(100) {
            let step = jumps.step(&at(start, passed, false, 2900));
            asked += matches!(step, Step::Go(_)) as u32;
        }
        assert_eq!(asked, MOST_TRIES);
        assert!(!jumps.is_busy());
    }

    #[test]
    fn a_place_after_the_end_and_a_film_that_goes_on_are_fine() {
        let start = Instant::now();
        let mut jumps = Jumps::default();
        jumps.ask(9000);
        assert_eq!(jumps.step(&at(start, 0, false, 0)), Step::Go(9000));
        jumps.arrived();
        assert_eq!(jumps.step(&at(start, 50, false, 3000)), Step::Arrived);
        jumps.ask(1000);
        assert_eq!(jumps.step(&at(start, 0, false, 0)), Step::Go(1000));
        let playing = Now {
            playing: true,
            ..at(start, 900, false, 1900)
        };
        assert_eq!(jumps.step(&playing), Step::Arrived);
    }
}
