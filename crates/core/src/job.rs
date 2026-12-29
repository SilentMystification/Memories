/// Scheduler priority. Later variants compare greater and run first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Priority {
    Maintenance,
    Import,
    NearViewport,
    Visible,
}
