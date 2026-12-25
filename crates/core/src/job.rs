/// Scheduler priority. Later variants compare greater and run first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Priority {
    Maintenance,
    Import,
    NearViewport,
    Visible,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn viewing_outranks_import() {
        assert!(Priority::Visible > Priority::NearViewport);
        assert!(Priority::NearViewport > Priority::Import);
        assert!(Priority::Import > Priority::Maintenance);
    }
}
