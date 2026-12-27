//! A swipe zooms in by its own length, but no farther than the next stop: where a photo fills the window, where each of
//! its pixels has one of the window, and as close as possible. However hard it was, the rest
//! of it is ignored, and the next swipe goes on.
//!
//! So all that has to be known is where a swipe begins. Fingers that are put on a wheel again
//! leave a gap. A wheel that runs out has longer and longer gaps as well, but none that is
//! suddenly much longer. A trackpad has none, because it sends the end of a swipe until the
//! next one: that is a pace that had fallen and rises again. Fingers on the screen tell it
//! themselves.

/// A gap of so many seconds is a new swipe...
const REST: f64 = 0.35;
/// ...and a shorter one if it is that much longer than the one before.
const LIFTED: f64 = 0.16;
const LONGER: f64 = 2.0;
/// Seconds over which the pace is taken, as the logarithm of the factor in each second.
const FADING: f64 = 0.2;
/// It has fallen at this share of the fastest of a swipe, and rises at this many times the
/// slowest since. Less than the last is only trembling.
const FALLEN: f64 = 0.5;
const RISES: f64 = 2.0;
const LEAST: f64 = 0.5;
/// Hands and wheels also go back a little without anybody wanting it. This much is wanted.
const BACK: f64 = 0.93;
/// Someone who zooms out to this share of a stop has left it, and it holds again.
const LEFT: f64 = 0.6;

#[derive(Clone, Debug)]
pub struct Stops {
    /// When the last step was, and how long after the one before.
    time: f64,
    gap: f64,
    pace: f64,
    fastest: f64,
    /// Since it has fallen.
    slowest: Option<f64>,
    /// How far the user went back while a stop holds. `None` if none does.
    held: Option<f64>,
    /// The highest zoom that has held already.
    passed: f64,
}

impl Default for Stops {
    fn default() -> Self {
        Self {
            time: f64::MIN,
            gap: f64::MAX,
            pace: 0.0,
            fastest: 0.0,
            slowest: None,
            held: None,
            passed: 0.0,
        }
    }
}

impl Stops {
    /// Notes a step, and returns whether a swipe begins with it.
    fn begins(&mut self, step: f64, time: f64) -> bool {
        let gap = (time - self.time).max(0.0);
        let before = self.pace * (-gap / FADING).exp();
        let lifted = gap >= REST || (gap >= LIFTED && gap >= LONGER * self.gap);
        (self.time, self.gap, self.pace) = (time, gap, before + step / FADING);
        let rises = self
            .slowest
            .is_some_and(|slowest| self.pace >= (RISES * slowest).max(LEAST));
        if lifted || rises {
            (self.fastest, self.slowest) = (self.pace, None);
            // The gap before it says nothing about the steps in it.
            self.gap = self.gap.min(LIFTED / LONGER);
            return true;
        }
        self.fastest = self.fastest.max(self.pace);
        self.slowest = match self.slowest {
            Some(slowest) => Some(slowest.min(self.pace)),
            None => (self.pace < FALLEN * self.fastest).then_some(self.pace),
        };
        false
    }

    /// Two fingers were put on the screen.
    pub fn pinch_begins(&mut self) {
        self.held = None;
    }

    /// The same as [`Self::lets`] for fingers on the screen. However long they rest, it is one
    /// swipe until they are lifted.
    pub fn lets_fingers(&mut self, factor: f32, zoom: f64, time: f64) -> bool {
        self.step(factor, zoom, time, true)
    }

    /// Whether a zoom by this factor may go on. `zoom` is the present one.
    pub fn lets(&mut self, factor: f32, zoom: f64, time: f64) -> bool {
        self.step(factor, zoom, time, false)
    }

    fn step(&mut self, factor: f32, zoom: f64, time: f64, fingers: bool) -> bool {
        if zoom < self.passed * LEFT {
            self.passed = zoom;
        }
        let factor = (factor as f64).max(1e-3);
        if factor < 1.0 {
            // Trembling does not begin a swipe, and does not end one.
            self.held = self.held.map(|back| back * factor);
            self.held = self.held.filter(|back| *back > BACK);
        } else if self.begins(factor.ln(), time) && !fingers {
            self.held = None;
        }
        self.held.is_none()
    }

    /// Whether a stop at this zoom would hold. Each does so once.
    pub fn holds_at(&self, zoom: f64) -> bool {
        zoom > self.passed * 1.001
    }

    pub fn reached(&mut self, zoom: f64) {
        (self.held, self.passed) = (Some(1.0), zoom);
    }

    /// Something was stopped a moment ago.
    pub fn holds(&self, time: f64) -> bool {
        self.held.is_some() && time - self.time < REST
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Steps of a wheel at these times. Returns which of them went on, after a stop was
    /// reached by the last of `before`.
    fn after(before: &[f64], steps: &[f64]) -> Vec<bool> {
        let mut stops = Stops::default();
        for time in before {
            stops.lets(1.25, 50.0, *time);
        }
        assert!(stops.holds_at(100.0));
        stops.reached(100.0);
        let lets = |time: &f64| stops.lets(1.25, 100.0, *time);
        steps.iter().map(lets).collect()
    }

    fn swipe(from: f64, every: f64, steps: usize) -> Vec<f64> {
        (0..steps).map(|i| from + i as f64 * every).collect()
    }

    #[test]
    fn the_rest_of_a_swipe_is_held_and_the_next_one_goes_on() {
        // Slow and quick ones, reached by any step of them, also the first.
        for every in [0.01, 0.03, 0.06, 0.1] {
            for reached in 1..6 {
                let all = swipe(0.0, every, 8);
                let (before, rest) = all.split_at(reached);
                assert!(
                    after(before, rest).iter().all(|on| !on),
                    "{every} {reached}"
                );
                let next = all[7] + 2.5 * every.max(0.08);
                let next = [rest, &swipe(next, every, 3)].concat();
                let went = after(before, &next);
                let (rest, next) = went.split_at(rest.len());
                assert!(rest.iter().all(|on| !on) && next.iter().all(|on| *on));
            }
        }
        // One step at a time.
        assert_eq!(after(&[0.0, 0.4, 0.8], &[1.2, 1.6]), [true; 2]);
    }

    #[test]
    fn a_wheel_that_runs_freely_is_one_swipe() {
        // Two hundred steps, and at the end it gets slower.
        let mut time = 0.0;
        let steps: Vec<f64> = (0..200)
            .map(|i| {
                time += 0.008 * (1.0 + (i as f64 / 60.0).powi(3)).min(30.0);
                time
            })
            .collect();
        assert!(after(&steps[..5], &steps[5..]).iter().all(|on| !on));
    }

    #[test]
    fn a_trackpad_leaves_no_gap_between_swipes() {
        // Each gets quicker for a moment, and runs out.
        let factor = |i: usize| {
            let at = (i % 40) as f32;
            1.0 + 0.09 * (at / 6.0).min(1.0) * (-(at - 6.0).max(0.0) / 9.0).exp()
        };
        let mut stops = Stops::default();
        let mut went = Vec::new();
        for i in 0..120 {
            let on = stops.lets(factor(i), 50.0, i as f64 * 0.016);
            if i % 40 == 8 {
                assert!(on, "swipe {}", i / 40);
                stops.reached(100.0 + i as f64);
            }
            went.push(on);
        }
        for held in [9..40, 49..80, 89..120] {
            assert!(went[held].iter().all(|on| !on), "{went:?}");
        }
    }

    #[test]
    fn a_pinch_is_one_swipe_until_the_fingers_are_lifted() {
        let mut stops = Stops::default();
        stops.pinch_begins();
        assert!(stops.lets_fingers(1.1, 50.0, 0.0));
        stops.reached(100.0);
        for time in [0.02, 0.04, 0.9, 0.92, 3.0] {
            assert!(!stops.lets_fingers(1.1, 100.0, time), "{time}");
        }
        assert!(stops.lets_fingers(0.8, 100.0, 3.1), "but it can go back");
        stops.reached(300.0);
        stops.pinch_begins();
        assert!(stops.lets_fingers(1.1, 300.0, 3.2));
    }

    #[test]
    fn trembling_changes_nothing() {
        let mut stops = Stops::default();
        for i in 0..5 {
            stops.lets(1.25, 50.0, i as f64 * 0.03);
        }
        stops.reached(100.0);
        for (time, factor) in [(0.15, 0.98), (0.18, 1.05), (0.21, 0.99), (0.24, 1.2)] {
            assert!(!stops.lets(factor, 100.0, time));
        }
        // The next swipe goes on, trembling or not.
        for (time, factor) in [(0.5, 1.2), (0.53, 0.98), (0.56, 1.2)] {
            assert!(stops.lets(factor, 100.0, time), "{time}");
        }
        // Who wants to go back can do it at once.
        stops.reached(300.0);
        assert!(stops.lets(0.8, 300.0, 0.6));
        // Each stop holds once, until the user has really left it.
        assert!(!stops.holds_at(300.0) && stops.holds_at(900.0));
        stops.lets(0.8, 150.0, 0.7);
        assert!(stops.holds_at(300.0));
    }
}
