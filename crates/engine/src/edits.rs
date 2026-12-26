//! What the user can do to photos without changing their files: see [`Edit`].

use memories_catalog::Columns;
use memories_core::{Edit, Flip, Light, PhotoId};
use memories_duplicates::same_shape;

/// For [`crate::Engine::edit`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditChange {
    /// By a quarter, clockwise or back.
    Turn(bool),
    Flip(Flip),
    /// The same as another photo, but for what belongs to that one alone: a merged picture and
    /// what is known about its lens.
    Set(Edit),
    /// Exactly this, from the editor.
    Edited(Edit),
    /// The colors only.
    Light(Light),
    /// Shows the picture that was merged from several exposures, or the photo itself again.
    Merged(bool),
    /// The photo as it is in its file.
    Reset,
}

impl EditChange {
    fn apply(&self, edit: Edit, whole: (u32, u32)) -> Edit {
        match *self {
            Self::Turn(clockwise) => edit.turned(clockwise),
            Self::Flip(flip) => edit.flipped(flip),
            // It may come from a photo of another shape.
            Self::Set(new) | Self::Edited(new) => new.fitted(whole),
            Self::Light(light) => Edit { light, ..edit },
            Self::Merged(merged) => Edit { merged, ..edit },
            Self::Reset => Edit::default(),
        }
    }

    /// For the list of what can be undone.
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Self::Turn(true) => "Turned right",
            Self::Turn(false) => "Turned left",
            Self::Flip(_) => "Flipped",
            Self::Set(_) | Self::Edited(_) => "Edited",
            Self::Light(_) => "Colors",
            Self::Merged(true) => "Exposures merged",
            Self::Merged(false) => "Without merging",
            Self::Reset => "Back to the original",
        }
    }
}

/// All changes, before and after.
pub(crate) type Changes = [Vec<(PhotoId, Edit)>; 2];

/// What a change does to these photos. Those that stay as they are, are not in it. Videos
/// cannot be changed.
pub(crate) fn plan(photos: &Columns, chosen: &[Vec<PhotoId>], change: EditChange) -> Changes {
    let mut out = Changes::default();
    let row = |photo: &PhotoId| photos.position(*photo).filter(|row| !photos.is_video(*row));
    for files in chosen {
        // All files that show the same picture, the one that is shown first. Another one may
        // take its place one day.
        let Some(first) = files.first().and_then(row) else {
            continue;
        };
        let whole = photos.whole(first);
        if whole.0 == 0 || whole.1 == 0 {
            continue;
        }
        let edit = change.apply(photos.edit(photos.id[first]), whole);
        for file in files {
            let Some(row) = row(file) else {
                continue;
            };
            let before = photos.edit(*file);
            // Only one of the files has a merged picture, and pasting does not make one.
            let merged = match change {
                EditChange::Merged(merged) => merged && *file == photos.id[first],
                EditChange::Reset => false,
                _ => before.merged,
            };
            let mut edit = Edit { merged, ..edit };
            if let EditChange::Set(_) = change {
                edit.lens.known = before.lens.known;
            }
            if before != edit && same_shape(whole, photos.whole(row)) {
                out[0].push((*file, before));
                out[1].push((*file, edit));
            }
        }
    }
    for side in &mut out {
        side.sort_unstable_by_key(|(photo, _)| *photo);
        side.dedup_by_key(|(photo, _)| *photo);
    }
    out
}
