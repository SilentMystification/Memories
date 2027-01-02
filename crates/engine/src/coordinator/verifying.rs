//! Reads all photos again, slowly and over weeks, to find those that a disk has damaged without
//! telling. As long as a good copy still exists somewhere, it is not too late then.

use super::*;

/// Not while the user has just begun to do something.
const DELAY: Duration = Duration::from_secs(10 * 60);
/// It rests so many times longer than it works, so that it is never in the way.
const RESTS: u32 = 9;
const SHORTEST_REST: Duration = Duration::from_secs(1);
/// Days between the end of one pass and the next one.
const AGAIN: i64 = 90;
/// The setting with the last photo that was read, or with the day on which all were.
const NAME: &str = "verified";

#[derive(Default)]
pub(super) struct Verifying {
    /// All up to this one were read. `None` if all were, or before the setting was read.
    after: Option<PhotoId>,
    next: Option<Instant>,
    began: Option<Instant>,
}

/// Where to go on. `None` if it is not time yet.
fn resume(setting: Option<&str>, today: i64) -> Option<PhotoId> {
    let Some((what, number)) = setting.and_then(|text| text.split_once(' ')) else {
        return Some(PhotoId(0));
    };
    match (what, number.parse::<i64>()) {
        ("day", Ok(day)) => (today - day >= AGAIN).then_some(PhotoId(0)),
        ("after", Ok(photo)) => Some(PhotoId(photo.max(0) as u64)),
        _ => Some(PhotoId(0)),
    }
}

impl Coordinator {
    pub(super) fn plan_verifying(&mut self) {
        if self.in_memory {
            return;
        }
        let setting = self.catalog.setting(NAME).ok().flatten();
        self.verifying.after = resume(setting.as_deref(), self.today);
        self.verifying.next = Some(Instant::now() + DELAY);
    }

    pub(super) fn verify_now(&mut self) {
        (self.verifying.after, self.verifying.next) = (Some(PhotoId(0)), Some(Instant::now()));
    }

    fn may_verify(&self) -> bool {
        self.verifying.after.is_some()
            && self.verifying.began.is_none()
            && self.is_resting()
            && self.missing.is_empty()
            && self.bringing.is_none()
            && self.exporting.is_empty()
    }

    pub(super) fn next_verifying(&self) -> Option<Instant> {
        self.verifying.next.filter(|_| self.may_verify())
    }

    pub(super) fn verify(&mut self, now: Instant) {
        let due = self.next_verifying().is_some_and(|next| next <= now);
        if let Some(after) = self.verifying.after.filter(|_| due) {
            let submitted = self.submit(Work::Verify(after), Priority::Maintenance, 3);
            self.verifying.began = submitted.map(|_| now);
        }
    }

    pub(super) fn verified(&mut self, last: Option<PhotoId>, changed: bool) {
        let took = self.verifying.began.take();
        let took = took.map_or(Duration::ZERO, |began| began.elapsed());
        self.verifying.after = last;
        self.verifying.next = Some(Instant::now() + (took * RESTS).max(SHORTEST_REST));
        let value = match last {
            Some(photo) => format!("after {}", photo.0),
            None => format!("day {}", self.today),
        };
        self.catalog.save_setting(NAME.into(), value);
        self.layout_needed |= changed;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_goes_on_where_it_was_and_begins_again_after_a_while() {
        assert_eq!(resume(None, 500), Some(PhotoId(0)));
        assert_eq!(resume(Some("after 7"), 500), Some(PhotoId(7)));
        assert_eq!(resume(Some("day 499"), 500), None);
        assert_eq!(resume(Some("day 400"), 500), Some(PhotoId(0)));
        assert_eq!(resume(Some("?"), 500), Some(PhotoId(0)));
    }
}
