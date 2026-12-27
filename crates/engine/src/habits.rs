//! What the user searches for, to suggest the most frequent searches first. It stays in the
//! library, is never logged, and can be forgotten in the settings.

/// So many are remembered, and so many letters of each.
const MOST: usize = 200;
const LONGEST: usize = 200;
/// Times of use that are kept of each, to forget those of a period.
const MOST_USES: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Habit {
    pub text: String,
    pub times: u32,
    /// Higher for a later one: the seconds since 1970 of the latest use. Those of older
    /// versions are small numbers without a time.
    pub last: u64,
    /// Of the latest uses, oldest first. It ends with `last`.
    uses: Vec<u64>,
}

/// The most frequent first, and of those the latest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Habits(pub Vec<Habit>);

impl Habits {
    /// From one line for each.
    pub fn read(text: &str) -> Self {
        let line = |line: &str| {
            let mut parts = line.splitn(3, ' ');
            let times = parts.next()?.parse().ok()?;
            let uses: Option<Vec<u64>> =
                parts.next()?.split(',').map(|at| at.parse().ok()).collect();
            let uses = uses?;
            Some(Habit {
                times,
                last: *uses.last()?,
                text: parts.next().filter(|text| !text.is_empty())?.into(),
                uses,
            })
        };
        let mut out = Self(text.lines().filter_map(line).collect());
        out.sort();
        out
    }

    pub fn text(&self) -> String {
        let line = |habit: &Habit| {
            let uses: Vec<String> = habit.uses.iter().map(u64::to_string).collect();
            format!("{} {} {}\n", habit.times, uses.join(","), habit.text)
        };
        self.0.iter().map(line).collect()
    }

    /// The user has searched for this and looked at what was found, at `now` in seconds since
    /// 1970.
    pub fn add(&mut self, text: &str, now: u64) {
        let words: Vec<&str> = text.split_whitespace().collect();
        let text = words.join(" ");
        if text.is_empty() || text.chars().count() > LONGEST {
            return;
        }
        // Later than all before, also if the clock was set back.
        let last = self.0.iter().map(|habit| habit.last).max().unwrap_or(0);
        let last = now.max(last + 1);
        let small = text.to_lowercase();
        let same = |habit: &&mut Habit| habit.text.to_lowercase() == small;
        match self.0.iter_mut().find(same) {
            Some(habit) => {
                habit.times = habit.times.saturating_add(1);
                (habit.last, habit.text) = (last, text);
                habit.uses.push(last);
                let many = habit.uses.len().saturating_sub(MOST_USES);
                habit.uses.drain(..many);
            }
            None => {
                if self.0.len() >= MOST {
                    // The oldest of those that came only once, or else the oldest of all.
                    let oldest = (0..self.0.len()).min_by_key(|i| {
                        let habit = &self.0[*i];
                        (habit.times > 1, habit.last)
                    });
                    oldest.map(|i| self.0.remove(i));
                }
                self.0.push(Habit {
                    text,
                    times: 1,
                    last,
                    uses: vec![last],
                });
            }
        }
        self.sort();
    }

    /// Forgets what was searched for from `since` on. 0 for everything.
    pub fn forget(&mut self, since: u64) {
        if since == 0 {
            return self.0.clear();
        }
        self.0.retain_mut(|habit| {
            let before = habit.uses.len();
            habit.uses.retain(|at| *at < since);
            let gone = (before - habit.uses.len()) as u32;
            if gone > 0 {
                habit.times = habit.times.saturating_sub(gone);
                habit.last = habit.uses.last().copied().unwrap_or(0);
            }
            // Without a time that is left, there is nothing to keep it for.
            habit.times > 0 && !habit.uses.is_empty()
        });
        self.sort();
    }

    fn sort(&mut self) {
        self.0
            .sort_by_key(|habit| std::cmp::Reverse((habit.times, habit.last)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Habits {
        fn add_now(&mut self, text: &str) {
            self.add(text, 0);
        }
    }

    #[test]
    fn periods_are_forgotten() {
        let mut all = Habits::default();
        all.add("old", 100);
        all.add("both", 200);
        all.add("both", 5000);
        all.add("new", 6000);
        all.forget(1000);
        let left: Vec<_> = all.0.iter().map(|h| (&*h.text, h.times, h.last)).collect();
        assert_eq!(left, [("both", 1, 200), ("old", 1, 100)]);
        assert_eq!(Habits::read(&all.text()), all);
        // As older versions wrote it.
        assert_eq!(Habits::read("5 3 rome\n").0[0].times, 5);
        all.forget(0);
        assert_eq!(all, Habits::default());
    }

    #[test]
    fn frequent_searches_come_first() {
        let mut all = Habits::default();
        for text in [
            "rome",
            "cats 2023",
            "Rome ",
            "  ",
            "cats  2023",
            "dogs",
            "cats 2023",
        ] {
            all.add_now(text);
        }
        let texts = |all: &Habits| -> Vec<(String, u32)> {
            all.0.iter().map(|h| (h.text.clone(), h.times)).collect()
        };
        let expected = [("cats 2023", 3), ("Rome", 2), ("dogs", 1)];
        assert_eq!(texts(&all), expected.map(|(text, n)| (text.to_owned(), n)));
        assert_eq!(Habits::read(&all.text()), all);
        assert_eq!(Habits::read("nonsense\n1 x y\n2 3 \n"), Habits::default());
        // Many others do not push out what is searched for often.
        for i in 0..1000 {
            all.add_now(&format!("other {i}"));
        }
        assert_eq!(all.0.len(), MOST);
        assert_eq!(all.0[0].text, "cats 2023");
        assert!(all.0.iter().any(|habit| habit.text == "other 999"));
        all.add_now(&"x".repeat(LONGEST + 1));
        assert_eq!(all.0.len(), MOST);
    }
}
