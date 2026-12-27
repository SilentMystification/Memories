//! A quick zoom should lead to a photo and not into it. So it stops there, until the user zooms
//! in once more.
//!
//! What is one zoom and what is the next one cannot be told by a pause of a certain length: a
//! wheel is turned in several strokes, and some people turn it slowly all the time. So this
//! follows how quickly the user zooms, which fades by itself. As long as that is quick, it is
//! still the same zoom. A slow one is meant as it is: it meets the stop exactly, and goes on
//! with the next step.
//!
//! And a stop gives way to whoever keeps pushing, or a hand that never slows down would be
//! stuck there.

/// Seconds over which the pace is taken.
const FADING: f64 = 0.4;
/// A pace, as the logarithm of the factor in each second. This is five usual steps of a wheel.
const QUICK: f64 = 1.1;
/// A stop may be met by the first step, when no pace is known yet. Steps closer than this, in
/// seconds, can still turn out to be a quick zoom.
const CLOSE: f64 = 0.15;
/// A quicker one counts as this, or the hardest turn would hold for the longest time.
const MOST: f64 = 3.0;
/// Hands and wheels also go back a little without anybody wanting it. This much is wanted.
const BACK: f64 = 0.93;
/// A stop gives way after this much more zooming, as the logarithm of the factor. This is
/// nine usual steps of a wheel.
const PUSH: f64 = 2.0;
/// Someone who zooms out to this share of a stop has left it, and it holds again.
const LEFT: f64 = 0.6;

#[derive(Clone, Debug)]
pub struct Stops {
    pace: f64,
    /// When that was.
    time: f64,
    /// How far the user went back while it holds, and how much was pushed. `None` if it does
    /// not hold.
    held: Option<(f64, f64)>,
    /// The highest zoom that has held already.
    passed: f64,
}

impl Default for Stops {
    fn default() -> Self {
        Self {
            pace: 0.0,
            time: f64::MIN,
            held: None,
            passed: 0.0,
        }
    }
}

impl Stops {
    fn pace(&self, time: f64) -> f64 {
        self.pace * (-(time - self.time).max(0.0) / FADING).exp()
    }

    /// Whether a zoom by this factor may go on. `zoom` is the present one.
    pub fn lets(&mut self, factor: f32, zoom: f64, time: f64) -> bool {
        if zoom < self.passed * LEFT {
            self.passed = zoom;
        }
        let before = self.pace(time);
        let step = (factor as f64).max(1e-3).ln();
        let close = time - self.time < CLOSE;
        (self.pace, self.time) = ((before + step / FADING).clamp(0.0, MOST), time);
        let quick = before >= QUICK || (close && self.pace >= QUICK);
        self.held = self.held.and_then(|(back, pushed)| {
            let (back, pushed) = (back * (factor as f64).min(1.0), pushed + step.max(0.0));
            (quick && back > BACK && pushed < PUSH).then_some((back, pushed))
        });
        self.held.is_none()
    }

    /// Whether a stop at this zoom would hold: only once.
    pub fn holds_at(&self, zoom: f64) -> bool {
        zoom > self.passed * 1.001
    }

    pub fn reached(&mut self, zoom: f64) {
        (self.held, self.passed) = (Some((1.0, 0.0)), zoom);
    }

    /// Something was stopped a moment ago.
    pub fn holds(&self, time: f64) -> bool {
        self.held.is_some() && self.pace(time) >= QUICK
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Turns the wheel at these times. Returns at which of them the zoom went on, after a
    /// stop at 100 was reached by a quick zoom that ended at the time 0.
    fn after_a_quick_zoom(steps: &[(f64, f32)]) -> Vec<bool> {
        let mut stops = Stops::default();
        for i in (0..12).rev() {
            assert!(stops.lets(1.25, 50.0, i as f64 * -0.04));
        }
        assert!(stops.holds_at(100.0));
        stops.reached(100.0);
        let lets = |(time, factor): &(f64, f32)| stops.lets(*factor, 100.0, *time);
        steps.iter().map(lets).collect()
    }

    #[test]
    fn the_same_zoom_is_held_and_the_next_one_is_not() {
        // The rest of the stroke, and another one that follows at once.
        let same = [0.04, 0.08, 0.12, 0.37, 0.41, 0.45].map(|time| (time, 1.25));
        assert_eq!(after_a_quick_zoom(&same), [false; 6]);
        // After it has come to rest.
        assert_eq!(
            after_a_quick_zoom(&[(0.04, 1.25), (0.5, 1.25)]),
            [false, true]
        );
        // And how a trackpad runs out does not count as another one.
        let out: Vec<_> = (1..60)
            .map(|i| (i as f64 * 0.016, 1.0 + 0.05 * (-0.1 * i as f32).exp()))
            .collect();
        let went = after_a_quick_zoom(&out);
        assert!(went[..20].iter().all(|on| !on), "{went:?}");
    }

    #[test]
    fn a_slow_zoom_is_never_held() {
        let mut stops = Stops::default();
        for i in 0..40 {
            assert!(stops.lets(1.25, 50.0, i as f64 * 0.3), "{i}");
            stops.reached(50.0 + i as f64);
        }
        // Neither are fingers that move slowly all the time.
        let mut stops = Stops::default();
        for i in 0..200 {
            assert!(stops.lets(1.005, 50.0, i as f64 * 0.016), "{i}");
            stops.reached(50.0 + i as f64);
        }
    }

    #[test]
    fn a_stop_met_by_the_first_step_holds_a_quick_zoom() {
        let mut stops = Stops::default();
        assert!(stops.lets(1.28, 50.0, 0.0));
        stops.reached(100.0);
        let went = [0.03, 0.06, 0.09, 0.12].map(|time| stops.lets(1.28, 100.0, time));
        assert_eq!(went, [false; 4]);
    }

    #[test]
    fn nobody_is_stuck() {
        // Someone who turns the wheel all the time without slowing down, with a trembling hand.
        let steps: Vec<_> = (1..30)
            .map(|i| (i as f64 * 0.03, if i % 5 == 0 { 0.99 } else { 1.25 }))
            .collect();
        let went = after_a_quick_zoom(&steps);
        assert!(went[..9].iter().all(|on| !on), "{went:?}");
        assert!(went[12..].iter().all(|on| *on), "{went:?}");
    }

    #[test]
    fn trembling_does_not_catch_anybody() {
        // A little back and forth is still the same zoom.
        let tremble = [(0.03, 0.98), (0.06, 1.05), (0.09, 0.98), (0.12, 1.05)];
        assert_eq!(after_a_quick_zoom(&tremble), [false; 4]);
        // But who wants to go back can do it at once.
        assert_eq!(after_a_quick_zoom(&[(0.05, 0.8)]), [true]);

        // Each stop holds once, until the user has really left it.
        let mut stops = Stops::default();
        for i in 0..10 {
            stops.lets(1.25, 50.0, i as f64 * 0.04);
        }
        stops.reached(100.0);
        for i in 30..40 {
            stops.lets(1.25, 95.0, i as f64 * 0.04);
        }
        assert!(!stops.holds_at(100.0) && stops.holds_at(300.0));
        stops.lets(1.25, 55.0, 1.64);
        assert!(stops.holds_at(100.0));
    }
}
