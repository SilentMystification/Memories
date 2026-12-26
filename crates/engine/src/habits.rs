//! What the user searches for, to suggest the most frequent searches first. It stays in the
//! library, is never logged, and can be forgotten in the settings.

/// So many are remembered, and so many letters of each.
const MOST: usize = 200;
const LONGEST: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Habit {
    pub text: String,
    pub times: u32,
    /// Higher for a later one.
    last: u64,
}

/// The most frequent first, and of those the latest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Habits(pub Vec<Habit>);

impl Habits {
    /// From one line for each.
    pub fn read(text: &str) -> Self {
        let line = |line: &str| {
            let mut parts = line.splitn(3, ' ');
            Some(Habit {
                times: parts.next()?.parse().ok()?,
                last: parts.next()?.parse().ok()?,
                text: parts.next().filter(|text| !text.is_empty())?.into(),
            })
        };
        let mut out = Self(text.lines().filter_map(line).collect());
        out.sort();
        out
    }

    pub fn text(&self) -> String {
        let line = |habit: &Habit| format!("{} {} {}\n", habit.times, habit.last, habit.text);
        self.0.iter().map(line).collect()
    }

    /// The user has searched for this and looked at what was found.
    pub fn add(&mut self, text: &str) {
        let words: Vec<&str> = text.split_whitespace().collect();
        let text = words.join(" ");
        if text.is_empty() || text.chars().count() > LONGEST {
            return;
        }
        let last = self.0.iter().map(|habit| habit.last).max().unwrap_or(0) + 1;
        let small = text.to_lowercase();
        let same = |habit: &&mut Habit| habit.text.to_lowercase() == small;
        match self.0.iter_mut().find(same) {
            Some(habit) => {
                habit.times = habit.times.saturating_add(1);
                (habit.last, habit.text) = (last, text);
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
                });
            }
        }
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
            all.add(text);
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
            all.add(&format!("other {i}"));
        }
        assert_eq!(all.0.len(), MOST);
        assert_eq!(all.0[0].text, "cats 2023");
        assert!(all.0.iter().any(|habit| habit.text == "other 999"));
        all.add(&"x".repeat(LONGEST + 1));
        assert_eq!(all.0.len(), MOST);
    }
}
