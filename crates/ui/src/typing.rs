//! How fast the user types in the search, to know when they have stopped. Only two numbers are
//! kept in the library: never a letter, nor when one was typed.

/// Seconds between two letters until the user has typed some: 52 words per minute, which is
/// about the average of many people, and how much the time differs from one to the next.
const AVERAGE: f64 = 0.24;
const SPREAD: f64 = 0.06;
/// A shorter time is a key that is held, or letters that have waited for the program. A longer
/// one is a pause, which says nothing about the speed.
const LETTERS: std::ops::Range<f64> = 0.05..1.0;
/// Each letter counts this much, so the latest thirty or so decide.
const SHARE: f64 = 1.0 / 16.0;
/// The search waits at least and at most this long, whatever was measured.
const SHORTEST: f64 = 0.2;
pub const LONGEST_REST: f64 = 0.6;

#[derive(Debug)]
pub(crate) struct Typing {
    average: f64,
    spread: f64,
    /// When the letter before was typed, if nothing else was done since.
    last: Option<f64>,
    changed: bool,
}

impl Default for Typing {
    fn default() -> Self {
        Self {
            average: AVERAGE,
            spread: SPREAD,
            last: None,
            changed: false,
        }
    }
}

impl Typing {
    /// A letter was typed at this time.
    pub fn letter(&mut self, now: f64) {
        let gap = self.last.replace(now).map(|last| now - last);
        if let Some(gap) = gap.filter(|gap| LETTERS.contains(gap)) {
            self.spread += ((gap - self.average).abs() - self.spread) * SHARE;
            self.average += (gap - self.average) * SHARE;
            self.changed = true;
        }
    }

    /// The text has changed in another way, such as by deleting.
    pub fn other(&mut self) {
        self.last = None;
    }

    /// Seconds without a letter after which the user has stopped: what is usual between two
    /// letters, and a little more.
    pub fn rest(&self) -> f64 {
        (self.average + self.spread).clamp(SHORTEST, LONGEST_REST)
    }

    /// What to write down for the next start, once the user has stopped.
    pub fn take_to_keep(&mut self, now: f64) -> Option<String> {
        let stopped = self.last.is_none_or(|last| now - last >= LETTERS.end);
        let keep = stopped && std::mem::take(&mut self.changed);
        keep.then(|| format!("{:.3} {:.3}", self.average, self.spread))
    }

    /// Goes on with what was written down. Anything else is ignored.
    pub fn restore(&mut self, text: &str) {
        let numbers: Option<Vec<f64>> = text.split(' ').map(|n| n.parse().ok()).collect();
        if let Some([average, spread]) = numbers.as_deref() {
            if LETTERS.contains(average) && (0.0..LETTERS.end).contains(spread) {
                (self.average, self.spread) = (*average, *spread);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wait_follows_the_speed_of_the_user() {
        let typed = |gaps: &[f64]| {
            let (mut typing, mut now) = (Typing::default(), 0.0);
            typing.letter(now);
            for gap in gaps.iter().cycle().take(200) {
                now += gap;
                typing.letter(now);
            }
            (typing, now)
        };
        let usual = Typing::default().rest();
        assert!((usual - 0.3).abs() < 1e-9);
        // Steady, uneven, and too fast or too slow to follow.
        assert!((typed(&[0.4]).0.rest() - 0.4).abs() < 0.01);
        let uneven = typed(&[0.3, 0.5]).0.rest();
        assert!((0.47..0.53).contains(&uneven), "{uneven}");
        assert_eq!(typed(&[0.1]).0.rest(), SHORTEST);
        assert_eq!(typed(&[0.9]).0.rest(), LONGEST_REST);
        // Held keys and pauses say nothing.
        assert_eq!(typed(&[0.03, 2.0]).0.rest(), usual);

        // It is written down once, and not while the user types.
        let (mut typing, now) = typed(&[0.4]);
        assert_eq!(typing.take_to_keep(now + 0.1), None);
        let kept = typing.take_to_keep(now + 1.5).unwrap();
        assert_eq!(typing.take_to_keep(now + 3.0), None);
        let mut next = Typing::default();
        next.restore(&kept);
        assert!((next.rest() - typing.rest()).abs() < 0.002);
        for damaged in [
            "",
            "0.3",
            "NaN NaN",
            "0.3 inf",
            "-1 0.1",
            "0.3 0.1 0.1",
            "a b",
        ] {
            next = Typing::default();
            next.restore(damaged);
            assert_eq!(next.rest(), usual, "{damaged}");
        }
    }
}
