//! What to do when the computer has little memory left. The system would first use the
//! disk instead, which makes everything slow, and then end a program: maybe this one.

use crate::stats::Memory;

/// How little there is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Shortage {
    #[default]
    None,
    /// What only saves time is given back.
    Low,
    /// Everything that can be done without is, and work in the background waits.
    Severe,
}

const MB: u64 = 1 << 20;

impl Shortage {
    /// The level now, after it was `self`. It takes more memory to get out of one than
    /// to get into it, or giving some back would change it all the time.
    pub fn next(self, memory: Memory) -> Self {
        let share = |part: u64, most: u64, least: u64| (memory.total / part).clamp(least, most);
        let low = share(10, 1500 * MB, 300 * MB);
        let severe = share(25, 600 * MB, 150 * MB);
        let below = |limit: u64, level: Self| {
            let limit = if self >= level { limit * 3 / 2 } else { limit };
            memory.available < limit
        };
        if below(severe, Self::Severe) {
            Self::Severe
        } else if below(low, Self::Low) {
            Self::Low
        } else {
            Self::None
        }
    }

    /// Bytes that the history of undo may hold.
    pub fn history(self) -> usize {
        match self {
            Self::None => 64 << 20,
            Self::Low => 8 << 20,
            Self::Severe => 1 << 20,
        }
    }

    /// Thumbnails that are made at a time, of this many usually.
    pub fn at_once(self, usual: usize) -> usize {
        match self {
            Self::None => usual,
            Self::Low => usual.div_ceil(4),
            Self::Severe => 1,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gives_back_early_and_takes_again_late() {
        let next = |level: Shortage, total: u64, available: u64| {
            level.next(Memory {
                total: total * MB,
                available: available * MB,
                app: 0,
            })
        };
        use Shortage::*;
        // 16 GB, as it goes down and up again.
        let steps = [
            (8000, None),
            (1600, None),
            (1400, Low),
            (2000, Low),
            (590, Severe),
            (800, Severe),
            (1000, Low),
            (2300, None),
        ];
        let mut level = None;
        for (available, expected) in steps {
            level = next(level, 16_000, available);
            assert_eq!(level, expected, "{available}");
        }
        // A small computer always has little.
        assert_eq!(next(None, 4000, 450), None);
        assert_eq!(next(None, 4000, 350), Low);
        assert_eq!(next(None, 2000, 140), Severe);
    }
}
