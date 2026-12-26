//! Photos that are not files, such as the library of an iPhone.

use memories_codec::image::Image;
use std::path::Path;
use std::sync::Arc;

/// A source of photos besides the disk. In the catalog it looks like a folder,
/// whose path is [`Album::root`] and whose files are named by their IDs.
///
/// Called from several threads, which may be kept waiting.
pub trait Album: Send + Sync {
    /// Its name in the library. Not the path of a real folder.
    fn root(&self) -> &Path;

    /// `None` while the user does not allow access.
    fn list(&self) -> Option<Vec<AlbumPhoto>>;

    /// The photo in upright sRGB pixels, with a longest side of about `longest`.
    /// It may be smaller. Only an `original` is worth a download.
    fn image(&self, id: &str, longest: u32, original: bool) -> Option<Image>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AlbumPhoto {
    /// Never changes. At most a few hundred characters.
    pub id: String,
    /// Different after an edit.
    pub modified: i64,
    /// Seconds since 1970 on the clock of the camera.
    pub taken: Option<i64>,
    /// Latitude and longitude in millionths of a degree.
    pub location: Option<[i32; 2]>,
    /// As displayed.
    pub width: u32,
    pub height: u32,
}

/// An album and one of its photos, by the path in the catalog.
pub(crate) fn find<'a>(
    album: &'a Option<Arc<dyn Album>>,
    path: &Path,
) -> Option<(&'a dyn Album, String)> {
    let album = album.as_deref()?;
    let id = path.strip_prefix(album.root()).ok()?;
    // IDs can contain slashes, which are the separator on every system here.
    let parts: Vec<_> = id.iter().map(|part| part.to_string_lossy()).collect();
    (!parts.is_empty()).then(|| (album, parts.join("/")))
}
