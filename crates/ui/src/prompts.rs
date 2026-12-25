//! Questions that the user can switch off, from the question itself or in the
//! settings. Those about something that cannot be undone are not among them.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Prompt {
    /// Two groups become one.
    Merge,
    /// A saved search goes into a group that is there already.
    Extend,
    /// Very many photos are changed at once.
    Many,
    DeleteGroup,
}

/// For how long a question is not asked again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
    Session,
    Ever,
}

impl Prompt {
    pub const ALL: [Self; 4] = [Self::Merge, Self::Extend, Self::Many, Self::DeleteGroup];

    /// Stable name, used in saved data.
    pub fn key(self) -> &'static str {
        match self {
            Self::Merge => "merge",
            Self::Extend => "extend",
            Self::Many => "many",
            Self::DeleteGroup => "delete_group",
        }
    }

    /// For the list in the settings: what it is about, and when it is asked.
    pub fn texts(self) -> [&'static str; 2] {
        match self {
            Self::Merge => ["Merging groups", "A new name belongs to another group"],
            Self::Extend => [
                "Saving into a group",
                "A saved search gets the name of a group",
            ],
            Self::Many => ["Changing many photos", "More than 100 at once"],
            Self::DeleteGroup => ["Deleting a group", "The photos stay"],
        }
    }
}
