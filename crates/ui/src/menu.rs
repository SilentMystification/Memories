//! What can be done with a photo or group. Opened by a right click, a long press
//! or the menu key.

use crate::appear::Fade;
use crate::emblem;
use crate::frame::fades;
use crate::icons::Icon;
use crate::overlay::bytes;
use crate::people::faces_in;
use crate::shape::Effect;
use crate::theme::{alpha, Color, GROUP_COLORS, LABELS};
use crate::widgets::{Id, Widgets, TARGET};
use crate::{Point, Rect};
use memories_engine::{fields, Criterion, ExportFormat, Flip, Scene, CAN_REMOVE};
use std::path::{Path, PathBuf};

pub struct Menu {
    at: Point,
    /// Where it was drawn.
    pub area: Rect,
    /// Indices into the scene that the entries were made for.
    pub photo: Option<usize>,
    pub group: Option<u32>,
    /// How many photos are chosen, if this is about all of them.
    many: usize,
    entries: Vec<Entry>,
    /// Of the entries, if the window is too small for all of them.
    page: usize,
    /// Offers new windows besides new tabs, and what was copied from another photo.
    offers: [bool; 3],
    /// Groups that photos were added to the last time.
    last: Vec<String>,
    /// It does not depend on the photos.
    fixed: bool,
    fade: Fade,
}

/// A line of the menu.
/// One half of an entry.
struct Part(Id, String, Choice);

enum Entry {
    Button(Id, String, Choice),
    /// Two that belong together, beside each other.
    Pair([Part; 2]),
    /// The same with as much room for each.
    Halves([Part; 2]),
    /// Of a photo, and how many it has.
    Stars(usize, u8),
    Colors(usize, Option<u8>),
    /// Colors for the title of a group: its value, its color, and the first one of five.
    Title(u32, u8, u8),
    /// Turning and flipping.
    Turns(usize),
    /// Picked or rejected.
    Flags(usize, Option<bool>),
}

/// Holds indices into the scene that the menu was opened for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Photo(usize),
    PhotoWindow(usize),
    PhotoTab(usize),
    Details(usize),
    /// All files that show the same picture.
    Copies(usize),
    /// Go through them to remove some.
    Review(usize),
    /// Of a group, or of all chosen photos.
    Slides(u32),
    /// Any photo of this group.
    Random(u32),
    RandomBack,
    OpenLibrary {
        new_window: bool,
    },
    UsualLibrary,
    /// One of the recent libraries, by its place among them.
    Recent(usize),
    BackUp,
    Rescan,
    FindDuplicates,
    CleanUp,
    /// Everything that can be said about a photo, or all chosen ones.
    Metadata(usize),
    /// Where the photo was taken.
    OnMap(usize),
    /// Go through a group, or all chosen photos.
    Sort(u32),
    /// A color for the title of a group, or 0.
    ColorGroup(u32, u8),
    /// One of the emblems from 1.
    EmblemGroup(u32, u8),
    /// The list of all groups, and what can be done with one of them.
    Groups(Option<u32>),
    /// The trips, or one of them. A group that is none becomes one.
    Trips(Option<u32>),
    /// Puts a photo, or all chosen ones, or those of a group into a trip.
    PhotoToTrip(usize),
    GroupToTrip(u32),
    SortChosen(usize),
    SlidesChosen(usize),
    Group(u32),
    GroupWindow(u32),
    GroupTab(u32),
    /// Give a value to a photo, or to all photos of a group.
    AssignPhoto(usize),
    AssignGroup(u32),
    /// To the groups of the last time.
    AssignPhotoAgain(usize),
    AssignGroupAgain(u32),
    /// Out of the groups of the last time, which it is in.
    UnassignLast(usize),
    PeopleInPhoto(usize),
    PeopleInGroup(u32),
    CategoryOfPhoto(usize),
    TagPhoto(usize),
    CategoryOfGroup(u32),
    NewCategory,
    /// Take a value from a photo.
    Unassign(usize, u32),
    /// Clockwise or back.
    Turn(usize, bool),
    Flip(usize, Flip),
    /// Opens the editor.
    Edit(usize),
    CopyEdit(usize),
    PasteEdit(usize),
    ResetEdit(usize),
    /// By what is known about the lens.
    CorrectLens(usize),
    /// Its file is missing.
    FindOriginal(usize),
    /// As `CorrectTime`, for all photos of a group.
    CorrectGroupTime(u32),
    /// Asks whether the dates go into the files.
    WriteTime(usize),
    WriteBeside(usize),
    ExportPhoto(usize, ExportFormat),
    /// Shows its file in the file browser of the system.
    GoToFile(usize),
    /// The path of its file, or of the folder that it is in, as text.
    CopyPath(usize),
    CopyFolder(usize),
    ExportGroup(u32, ExportFormat),
    TagGroup(u32),
    /// Everything that has this keyword.
    Keyword(u32),
    Rename(u32),
    /// Puts a group into another one, or takes it out.
    Nest(u32),
    /// Makes a group part of another one.
    MergeGroup(u32),
    /// Shows what was merged into it.
    Merges(u32),
    /// Puts the files of this photo, or of all chosen ones, where other programs can paste
    /// them. If there are several, a second menu asks which.
    CopyFiles(usize),
    /// The same as JPEG.
    CopyJpeg(usize),
    /// One of those in the second menu, or all of them.
    CopyFile(Option<usize>),
    /// Copies what is written in this photo.
    CopyText(usize),
    /// Shows the faces in this photo.
    Faces(usize),
    /// The camera of this photo had the wrong time.
    Clock(usize),
    Delete(u32),
    /// Picked, rejected, or neither of them.
    Flag(usize, Option<bool>),
    /// All exposures of the same picture.
    Bracket(usize),
    /// The rest of the menu. Never leaves it.
    More,
    /// Shows one picture that is made of all exposures, or not.
    Merge(usize, bool),
    /// All photos of the same burst.
    Burst(usize),
    /// This one stands for its burst.
    BurstTop(usize),
    /// Compare all shots of the same burst.
    BestShot(usize),
    /// 0 takes them away.
    Stars(usize, u8),
    Color(usize, Option<u8>),
}

/// Identifiers of the entries.
const PHOTO: Id = crate::widgets::Id(910);
const PHOTO_WINDOW: Id = crate::widgets::Id(911);
const DETAILS: Id = crate::widgets::Id(912);
const GROUP: Id = crate::widgets::Id(913);
const GROUP_WINDOW: Id = crate::widgets::Id(914);
const COPIES: Id = crate::widgets::Id(915);
const REVIEW: Id = crate::widgets::Id(1413);
const ASSIGN_PHOTO: Id = crate::widgets::Id(916);
const ASSIGN_GROUP: Id = crate::widgets::Id(917);
const TAG_PHOTO: Id = crate::widgets::Id(1789);
const CATEGORY_OF_PHOTO: Id = crate::widgets::Id(1798);
const CATEGORY_OF_GROUP: Id = crate::widgets::Id(1799);
const PHOTO_AGAIN: Id = crate::widgets::Id(1796);
const GROUP_AGAIN: Id = crate::widgets::Id(1797);
const PEOPLE_IN_PHOTO: Id = crate::widgets::Id(1794);
const PEOPLE_IN_GROUP: Id = crate::widgets::Id(1795);
const RENAME: Id = crate::widgets::Id(918);
pub const NEST: Id = crate::widgets::Id(1720);
pub const MERGE_GROUP: Id = crate::widgets::Id(1729);
pub const MERGES: Id = crate::widgets::Id(1733);
pub const FACES: Id = crate::widgets::Id(1734);
pub const COPY_TEXT: Id = crate::widgets::Id(1736);
pub const COPY_FILES: Id = crate::widgets::Id(1737);
pub const COPY_JPEG: Id = crate::widgets::Id(1738);
pub const GO_TO_FILE: Id = crate::widgets::Id(1739);
pub const COPY_PATH: Id = crate::widgets::Id(1718);
pub const COPY_FOLDER: Id = crate::widgets::Id(1719);
/// One for each file, after that for all.
pub const FILES: Id = crate::widgets::Id(1760);
/// More of them do not fit.
const MOST_FILES: usize = 12;
const MORE: Id = crate::widgets::Id(1724);
pub const BRACKET: Id = crate::widgets::Id(1721);
pub const MERGE: Id = crate::widgets::Id(1722);
const DELETE: Id = crate::widgets::Id(919);
const PHOTO_TAB: Id = crate::widgets::Id(908);
const GROUP_TAB: Id = crate::widgets::Id(909);
/// One for each level of groups.
const UNASSIGN: Id = crate::widgets::Id(920);
const STARS: Id = crate::widgets::Id(930);
const COLORS: Id = crate::widgets::Id(940);
const TAG_GROUP: Id = crate::widgets::Id(951);
const PICK: Id = crate::widgets::Id(952);
const REJECT: Id = crate::widgets::Id(953);
const CLEAN_UP: Id = crate::widgets::Id(4395);
pub const BEST_SHOT: Id = crate::widgets::Id(4397);
const BURST: Id = crate::widgets::Id(954);
pub const BURST_TOP: Id = crate::widgets::Id(1735);
/// One for each format.
const EXPORT: Id = crate::widgets::Id(956);
/// One for each keyword of the photo, then of the group.
const KEYWORDS: Id = crate::widgets::Id(960);
pub const SLIDES: Id = crate::widgets::Id(1730);
pub const RANDOM: Id = crate::widgets::Id(1790);
pub const RANDOM_BACK: Id = crate::widgets::Id(3346);
pub const OPEN_LIBRARY: Id = crate::widgets::Id(3340);
pub const SECOND_WINDOW: Id = crate::widgets::Id(3341);
pub const USUAL_LIBRARY: Id = crate::widgets::Id(3342);
pub const BACK_UP: Id = crate::widgets::Id(3343);
pub const RESCAN: Id = crate::widgets::Id(3344);
pub const DUPLICATES: Id = crate::widgets::Id(3345);
pub const GROUPS: Id = crate::widgets::Id(3348);
pub const TRIPS: Id = crate::widgets::Id(6600);
pub const PHOTO_TO_TRIP: Id = crate::widgets::Id(6601);
pub const GROUP_TO_TRIP: Id = crate::widgets::Id(6602);
pub const TRIP_OF_GROUP: Id = crate::widgets::Id(6603);
pub const NEW_CATEGORY: Id = crate::widgets::Id(3349);
pub const EMBLEM: Id = crate::widgets::Id(3347);
/// And the numbers after it, one for each recent library.
pub const RECENT: u64 = 3350;
pub const METADATA: Id = crate::widgets::Id(1791);
pub const ON_MAP: Id = crate::widgets::Id(1731);
pub const SORT: Id = crate::widgets::Id(1732);
/// One for each color of a title.
const GROUP_COLOR: Id = crate::widgets::Id(1740);
pub const EDIT: Id = crate::widgets::Id(1710);
pub const COPY_EDIT: Id = crate::widgets::Id(1711);
pub const PASTE_EDIT: Id = crate::widgets::Id(1712);
pub const RESET_EDIT: Id = crate::widgets::Id(1713);
pub const CORRECT_LENS: Id = crate::widgets::Id(1723);
pub const FIND_ORIGINAL: Id = crate::widgets::Id(1728);
pub const GROUP_TIME: Id = crate::widgets::Id(1793);
pub const WRITE_TIME: Id = crate::widgets::Id(1792);
pub const WRITE_BESIDE: Id = crate::widgets::Id(4348);
/// Turn left and right, flip sideways and over.
pub const TURNS: Id = crate::widgets::Id(1714);
const GROUP_CLOCK: Id = crate::widgets::Id(1701);
const GROUP_KEYWORDS: Id = crate::widgets::Id(970);
/// More of them are only in the details, or the menu would fill the window.
const MOST_KEYWORDS: usize = 4;
const FORMATS: [ExportFormat; 2] = [ExportFormat::Jpeg, ExportFormat::Png];
/// Photos of phones are no files that other apps could paste.
const HAS_FILES: bool = !cfg!(any(target_os = "android", target_os = "ios"));
/// Phones have no folders to choose from.
const CAN_EXPORT: bool = !cfg!(any(target_os = "android", target_os = "ios"));
/// Logical pixels.
const WIDTH: f32 = 300.0;
const GAP: f32 = 6.0;
/// Of a column, at least. In a window that is not wide, the others are on another page.
const LEAST: f32 = 200.0;
/// Least width of a column in a small window.
const NARROWEST: f32 = 66.0;
/// Seconds to open completely.
const OPENING: f64 = 0.22;
/// Size when it starts to appear.
const SMALLEST: f32 = 0.8;

/// How many files show this picture, with RAW files.
fn files_of(scene: &Scene, index: usize) -> usize {
    let photos = &scene.snapshot.photos;
    let files = scene.copies_of(index).into_iter().map(|photo| {
        let raw = photos.position(photo).map(|row| photos.raw_size[row] > 0);
        1 + raw.unwrap_or(false) as usize
    });
    files.sum()
}

fades!(Menu);

impl Menu {
    /// For the photo and the group at a place. `None` if there is neither.
    pub fn new(
        at: Point,
        scene: &Scene,
        photo: Option<usize>,
        group: Option<u32>,
        many: usize,
        offers: [bool; 3],
        last: &[String],
    ) -> Option<Self> {
        let entries = Self::entries(scene, photo, group, many, offers, last);
        (!entries.is_empty()).then_some(Self {
            at,
            area: Rect::default(),
            photo,
            group,
            many,
            entries,
            page: 0,
            offers,
            last: last.to_vec(),
            fixed: false,
            fade: Fade::new(OPENING),
        })
    }

    /// What concerns the whole program and library. `usual` if there is a usual library
    /// to go back to, and `random` if there is a random photo to go back to.
    pub fn of_program(at: Point, usual: bool, random: bool, recent: &[PathBuf]) -> Self {
        let mut entries = Vec::new();
        let mut add = |id, label: &str, choice| {
            entries.push(Entry::Button(id, label.to_owned(), choice));
        };
        if random {
            let label = "Back to the last random photo";
            add(RANDOM_BACK, label, Choice::RandomBack);
        }
        let open = |new_window| Choice::OpenLibrary { new_window };
        // A phone keeps the one library that it has.
        if !cfg!(any(target_os = "android", target_os = "ios")) {
            add(OPEN_LIBRARY, "Open or create a library…", open(false));
            add(
                SECOND_WINDOW,
                "Open a library in a second window…",
                open(true),
            );
        }
        if usual {
            add(
                USUAL_LIBRARY,
                "Open the usual library",
                Choice::UsualLibrary,
            );
        }
        for (i, folder) in recent.iter().enumerate() {
            let label = format!("Open {}", folder.display());
            add(Id(RECENT + i as u64), &label, Choice::Recent(i));
        }
        add(GROUPS, "All groups…", Choice::Groups(None));
        add(TRIPS, "Trips…", Choice::Trips(None));
        add(NEW_CATEGORY, "New category…", Choice::NewCategory);
        add(BACK_UP, "Back up the library now", Choice::BackUp);
        add(RESCAN, "Look for new and changed files", Choice::Rescan);
        add(DUPLICATES, "Find duplicates", Choice::FindDuplicates);
        add(CLEAN_UP, "Clean up…", Choice::CleanUp);
        Self {
            at,
            area: Rect::default(),
            photo: None,
            group: None,
            many: 0,
            entries,
            page: 0,
            offers: [false; 3],
            last: Vec::new(),
            fixed: true,
            fade: Fade::new(OPENING),
        }
    }

    /// Asks which of these files to copy.
    pub fn of_files(at: Point, files: &[(PathBuf, u64)]) -> Self {
        let mut entries = Vec::new();
        let all = format!("All {} files", files.len());
        entries.push(Entry::Button(FILES, all, Choice::CopyFile(None)));
        let name = |path: &Path| path.file_name().map(|n| n.to_string_lossy().into_owned());
        for (i, (path, size)) in files.iter().enumerate().take(MOST_FILES) {
            let own = name(path).unwrap_or_default();
            let same = files
                .iter()
                .filter(|(other, _)| name(other).as_ref() == Some(&own));
            // Copies often have the same name, and then their folders tell them apart.
            let folder = path.parent().and_then(name).filter(|_| same.count() > 1);
            let label = match folder {
                Some(folder) => format!("{folder} / {own}, {}", bytes(*size)),
                None => format!("{own}, {}", bytes(*size)),
            };
            let id = FILES + 1 + i as u64;
            entries.push(Entry::Button(id, label, Choice::CopyFile(Some(i))));
        }
        Self {
            at,
            area: Rect::default(),
            photo: None,
            group: None,
            many: 0,
            entries,
            page: 0,
            offers: [false; 3],
            last: Vec::new(),
            fixed: true,
            fade: Fade::new(OPENING),
        }
    }

    /// The library has changed, and the photo and group have new indices.
    pub fn renew(&mut self, scene: &Scene, photo: Option<usize>, group: Option<u32>) {
        if self.fixed {
            return;
        }
        self.entries = Self::entries(scene, photo, group, self.many, self.offers, &self.last);
        (self.photo, self.group) = (photo, group);
    }

    fn entries(
        scene: &Scene,
        photo: Option<usize>,
        group: Option<u32>,
        many: usize,
        [windows, copied, of_burst]: [bool; 3],
        last: &[String],
    ) -> Vec<Entry> {
        // Those that are still there, unless it would change nothing.
        let known = &scene.snapshot.fields;
        let last = last
            .iter()
            .filter_map(|name| known.with_name(fields::GROUP, name));
        let last: Vec<_> = last.collect();
        let names: Vec<&str> = last.iter().map(|value| value.name.as_str()).collect();
        let names = names.join(", ");
        let mut entries = Vec::new();
        let mut add = |id, label: &str, choice| {
            entries.push(Entry::Button(id, label.to_owned(), choice));
        };
        let photos = format!("{many} photos");
        let video = many < 2 && photo.is_some_and(|index| scene.is_video(index));
        let (one, named) = if video {
            ("video", "Video")
        } else {
            ("photo", "Photo")
        };
        let what = if many > 1 { &photos } else { one };
        if let Some(index) = photo.filter(|_| many > 1) {
            let choice = Choice::SlidesChosen(index);
            add(SLIDES, &format!("Slideshow of {photos}"), choice);
            add(SORT, &format!("Sort {photos}…"), Choice::SortChosen(index));
            let choice = Choice::PhotoTab(index);
            add(PHOTO_TAB, &format!("{photos} in new tab"), choice);
            if windows {
                let choice = Choice::PhotoWindow(index);
                add(PHOTO_WINDOW, &format!("{photos} in new window"), choice);
            }
        } else if let Some(index) = photo {
            add(PHOTO, &format!("Open {one}"), Choice::Photo(index));
            if scene.is_absent(index) {
                let choice = Choice::FindOriginal(index);
                add(FIND_ORIGINAL, "Look for the original", choice);
            }
            let label = format!("{named} in new tab");
            add(PHOTO_TAB, &label, Choice::PhotoTab(index));
            if windows {
                let choice = Choice::PhotoWindow(index);
                add(PHOTO_WINDOW, &format!("{named} in new window"), choice);
            }
            add(DETAILS, &format!("{named} details"), Choice::Details(index));
            let copies = scene.copies.get(index).copied().unwrap_or(1);
            if copies > 1 {
                let kind = if scene.is_identical(index) {
                    "identical files"
                } else {
                    "versions"
                };
                let label = format!("Show {copies} {kind}");
                add(COPIES, &label, Choice::Copies(index));
                if CAN_REMOVE {
                    add(REVIEW, "Remove duplicates…", Choice::Review(index));
                }
            } else if scene.copies_of(index).len() > 1 {
                let label = format!("Show {}", scene.kinds(index).join(" and "));
                add(COPIES, &label, Choice::Copies(index));
            }
            let bracket = scene.photo_at(index).and_then(|id| scene.brackets.get(&id));
            if let Some(shots) = bracket {
                let label = format!("Show {} exposures", shots.len());
                add(BRACKET, &label, Choice::Bracket(index));
                let photo = scene.photo_id(index);
                let (label, merge) = match scene.snapshot.photos.edit(photo).merged {
                    true => ("Show without merging".to_owned(), false),
                    false => (format!("Merge {} exposures", shots.len()), true),
                };
                add(MERGE, &label, Choice::Merge(index, merge));
            }
            let mark = scene.marks.get(&scene.photo_id(index));
            let picked = mark.is_some_and(|mark| mark.picked == Some(true));
            if of_burst && !picked && many < 2 {
                add(
                    BURST_TOP,
                    "Show this one for the burst",
                    Choice::BurstTop(index),
                );
            }
            if let Some(burst) = scene.photo_at(index).and_then(|id| scene.bursts.get(&id)) {
                let label = format!("Show {} shots", burst.len());
                add(BURST, &label, Choice::Burst(index));
                add(BEST_SHOT, "Suggest the best shot", Choice::BestShot(index));
            }
        }
        if let Some(index) = photo.filter(|_| HAS_FILES) {
            let label = match many {
                0 | 1 if files_of(scene, index) > 1 => "Copy to clipboard…".to_owned(),
                0 | 1 => "Copy to clipboard".to_owned(),
                many => format!("Copy {many} photos"),
            };
            let copy = Part(COPY_FILES, label, Choice::CopyFiles(index));
            // Everybody can open that, so only what is nothing else needs no other form.
            let is_jpeg = || scene.kinds(index) == ["JPG"];
            if many > 1 || !scene.is_absent(index) {
                entries.push(match many > 1 || !video && !is_jpeg() {
                    true => Entry::Pair([
                        copy,
                        Part(COPY_JPEG, "As JPEG".into(), Choice::CopyJpeg(index)),
                    ]),
                    false => Entry::Button(copy.0, copy.1, copy.2),
                });
            }
        }
        let mut add = |id, label: &str, choice| {
            entries.push(Entry::Button(id, label.to_owned(), choice));
        };
        if let Some(index) = photo {
            if HAS_FILES && many < 2 && !scene.is_absent(index) {
                add(GO_TO_FILE, "Go to file", Choice::GoToFile(index));
                entries.push(Entry::Pair([
                    Part(COPY_PATH, "Copy file path".into(), Choice::CopyPath(index)),
                    Part(COPY_FOLDER, "Folder path".into(), Choice::CopyFolder(index)),
                ]));
            }
            let mut add = |id, label: &str, choice| {
                entries.push(Entry::Button(id, label.to_owned(), choice));
            };
            let own = scene.photo_id(index);
            let has = |value: &&memories_engine::Value| value.photos.binary_search(&own).is_ok();
            let choice = Choice::AssignPhoto(index);
            let inside = many < 2 && last.iter().all(has);
            if last.is_empty() {
                add(ASSIGN_PHOTO, &format!("Add {what} to group…"), choice);
            } else {
                let again = Choice::AssignPhotoAgain(index);
                let (label, last) = match inside {
                    true => (format!("Remove from {names}"), Choice::UnassignLast(index)),
                    false => (format!("Add to {names}"), again),
                };
                entries.push(Entry::Halves([
                    Part(ASSIGN_PHOTO, format!("Add {what} to group…"), choice),
                    Part(PHOTO_AGAIN, label, last),
                ]));
            }
            let label = format!("Add {what} to trip…");
            let choice = Choice::PhotoToTrip(index);
            entries.push(Entry::Button(PHOTO_TO_TRIP, label, choice));
            entries.push(Entry::Halves([
                Part(
                    PEOPLE_IN_PHOTO,
                    "People…".into(),
                    Choice::PeopleInPhoto(index),
                ),
                Part(
                    CATEGORY_OF_PHOTO,
                    "Category…".into(),
                    Choice::CategoryOfPhoto(index),
                ),
            ]));
            entries.push(Entry::Halves([
                Part(TAG_PHOTO, "Tags…".into(), Choice::TagPhoto(index)),
                Part(METADATA, "Metadata…".into(), Choice::Metadata(index)),
            ]));
            let mut add = |id, label: &str, choice| {
                entries.push(Entry::Button(id, label.to_owned(), choice));
            };
            let shown = scene.photo_at(index).filter(|_| many < 2);
            if shown.is_some_and(|photo| !faces_in(scene, photo).is_empty()) {
                add(FACES, "Who is in this photo…", Choice::Faces(index));
            }
            let says = shown.is_some_and(|photo| scene.words.pages.contains_key(&photo));
            if says && !cfg!(target_os = "ios") {
                add(COPY_TEXT, "Copy the text in it", Choice::CopyText(index));
            }
            // Only once there is something that the files do not say.
            let photos = &scene.snapshot.photos;
            let told = photos.fact(scene.photo_id(index)).taken.is_some();
            let clocked = photos.position(scene.photo_id(index)).is_some_and(|row| {
                let device = photos.device[row];
                scene.snapshot.clocks.iter().any(|c| c.device == device)
            });
            if told || clocked {
                add(
                    WRITE_TIME,
                    "Write the time into files…",
                    Choice::WriteTime(index),
                );
            }
            // For one photo, the menu is long enough. All of them are in the settings.
            if many > 1 && CAN_EXPORT {
                let label = "Export to .xmp files…";
                add(WRITE_BESIDE, label, Choice::WriteBeside(index));
            }
            if !video && index < scene.layout.photos.len() {
                let chosen = || {
                    let photos = &scene.snapshot.photos;
                    let own = photos.edited.contains_key(&scene.photo_id(index));
                    // Of many, some may be changed.
                    own || many > 1 && !photos.edited.is_empty()
                };
                if many < 2 {
                    add(EDIT, "Crop, turn and colors…", Choice::Edit(index));
                    if chosen() {
                        add(COPY_EDIT, "Copy its changes", Choice::CopyEdit(index));
                    }
                }
                if copied {
                    let label = format!("Paste changes to {what}");
                    add(PASTE_EDIT, &label, Choice::PasteEdit(index));
                }
                // For a single one it is in the editor.
                if many > 1 {
                    let label = format!("Correct the lens of {what}");
                    add(CORRECT_LENS, &label, Choice::CorrectLens(index));
                }
                if chosen() {
                    let choice = Choice::ResetEdit(index);
                    add(RESET_EDIT, "Back to the original", choice);
                }
            }
            if CAN_EXPORT && !video {
                for (id, format) in (0..).map(|i| EXPORT + i).zip(FORMATS) {
                    let label = format!("Export {what} as {}", format.name());
                    add(id, &label, Choice::ExportPhoto(index, format));
                }
            }
            if many < 2 && scene.has_location(index) {
                add(ON_MAP, "Show on the map", Choice::OnMap(index));
            }
            // Only the groups it is in here, which the user sees.
            let around = values_around(scene, index).into_iter();
            // The button beside "Add to group…" may take it out of them already.
            let beside = |value: &u32| inside && last.iter().any(|own| own.id == *value);
            let around = around.filter(|value| many < 2 && !beside(value));
            for (level, value) in around.enumerate() {
                let name = scene.snapshot.fields.value(value).map(|v| v.name.as_str());
                let label = format!("Remove from {}", name.unwrap_or_default());
                let id = UNASSIGN + level as u64;
                add(id, &label, Choice::Unassign(index, value));
            }
            if index < scene.layout.photos.len() {
                let keywords = scene.keywords(index).into_iter().filter(|_| many < 2);
                for (id, value) in (0..)
                    .map(|i| KEYWORDS + i)
                    .zip(keywords.take(MOST_KEYWORDS))
                {
                    let label = format!("# {}", value.name);
                    entries.push(Entry::Button(id, label, Choice::Keyword(value.id)));
                }
                if !video {
                    entries.push(Entry::Turns(index));
                }
                let mark = scene.marks.get(&scene.photo_id(index));
                let mark = mark.copied().unwrap_or_default();
                entries.push(Entry::Flags(index, mark.picked));
                entries.push(Entry::Stars(index, mark.stars));
                entries.push(Entry::Colors(index, mark.color));
            }
        }
        if let Some(index) = group.filter(|_| many < 2) {
            let mut add = |id, label: String, choice| {
                entries.push(Entry::Button(id, label, choice));
            };
            // Names can be long, and are shown where the menu was opened. What the user has
            // made is a group: "Delete folder" would sound like files.
            let name = &scene.labels[index as usize];
            add(GROUP, "Show folder".into(), Choice::Group(index));
            add(SLIDES, "Slideshow of folder".into(), Choice::Slides(index));
            // For fingers in windows too narrow for the button. Beside a photo, the menu
            // is long enough without it.
            if photo.is_none() {
                let label = "Random photo in folder".into();
                add(RANDOM, label, Choice::Random(index));
            }
            add(SORT, "Sort folder…".into(), Choice::Sort(index));
            let choice = Choice::GroupTab(index);
            let tab = Part(GROUP_TAB, "Folder in new tab".into(), choice);
            entries.push(match windows {
                true => {
                    let choice = Choice::GroupWindow(index);
                    Entry::Pair([tab, Part(GROUP_WINDOW, "New window".into(), choice)])
                }
                false => Entry::Button(tab.0, tab.1, tab.2),
            });
            let mut add = |id, label: String, choice| {
                entries.push(Entry::Button(id, label, choice));
            };
            let choice = Choice::AssignGroup(index);
            // Not into itself.
            let others: Vec<&str> = last
                .iter()
                .map(|value| value.name.as_str())
                .filter(|other| *other != name.as_str())
                .collect();
            if others.is_empty() {
                add(ASSIGN_GROUP, "Add folder to group…".into(), choice);
            } else {
                let label = format!("Add to {}", others.join(", "));
                entries.push(Entry::Halves([
                    Part(ASSIGN_GROUP, "Add folder to group…".into(), choice),
                    Part(GROUP_AGAIN, label, Choice::AssignGroupAgain(index)),
                ]));
            }
            // Beside a photo, the menu is long enough without it.
            if photo.is_none() {
                let label = "Add folder to trip…".into();
                let choice = Choice::GroupToTrip(index);
                entries.push(Entry::Button(GROUP_TO_TRIP, label, choice));
            }
            entries.push(Entry::Halves([
                Part(
                    PEOPLE_IN_GROUP,
                    "People…".into(),
                    Choice::PeopleInGroup(index),
                ),
                Part(
                    CATEGORY_OF_GROUP,
                    "Category…".into(),
                    Choice::CategoryOfGroup(index),
                ),
            ]));
            let mut add = |id, label: String, choice| {
                entries.push(Entry::Button(id, label, choice));
            };
            // A camera has its clock to correct, further down.
            if photo.is_none() && scene.of_device(index).is_none() {
                let label = "Correct the time of folder…".into();
                add(GROUP_TIME, label, Choice::CorrectGroupTime(index));
            }
            // Beside a photo, the menu is long enough without it.
            if CAN_EXPORT && photo.is_none() {
                for (id, format) in (0..).map(|i| EXPORT + i).zip(FORMATS) {
                    let label = format!("Export folder as {}", format.name());
                    add(id, label, Choice::ExportGroup(index, format));
                }
            }
            if scene.thing(index).is_some() {
                let label = "Tags of folder…".into();
                add(TAG_GROUP, label, Choice::TagGroup(index));
                let keywords = scene.keywords_of(index).into_iter().take(MOST_KEYWORDS);
                for (id, value) in (0..).map(|i| GROUP_KEYWORDS + i).zip(keywords) {
                    add(id, format!("# {}", value.name), Choice::Keyword(value.id));
                }
            }
            if let Some(photo) = scene.of_device(index).filter(|_| photo.is_none()) {
                let label = "Correct the time of folder…".into();
                add(GROUP_CLOCK, label, Choice::Clock(photo));
            }
            if let Some(value) = own_value(scene, index) {
                add(RENAME, "Rename group…".into(), Choice::Rename(value));
                let known = scene.snapshot.fields.value(value);
                let color = known.map_or(0, |known| known.color);
                entries.push(Entry::Title(value, color, 0));
                entries.push(Entry::Title(value, color, 5));
                let field = scene.snapshot.fields.value(value).map(|value| value.field);
                if field == Some(fields::GROUP) {
                    let trip = match known.is_some_and(|known| known.trip.is_some()) {
                        true => "Its trip…",
                        false => "Make a trip…",
                    };
                    let label = "Emblem and color…".into();
                    entries.push(Entry::Halves([
                        Part(EMBLEM, label, Choice::Groups(Some(value))),
                        Part(TRIP_OF_GROUP, trip.into(), Choice::Trips(Some(value))),
                    ]));
                    let label = "Put group into another one…".into();
                    entries.push(Entry::Button(NEST, label, Choice::Nest(value)));
                }
                let mut add = |id, label: String, choice| {
                    entries.push(Entry::Button(id, label, choice));
                };
                let others = |field| scene.snapshot.fields.values_of(field).len() > 1;
                if field.is_some_and(others) {
                    let label = "Merge group into another one…".into();
                    add(MERGE_GROUP, label, Choice::MergeGroup(value));
                }
                if known.is_some_and(|known| !known.unions.is_empty()) {
                    let label = "What was merged into group…".into();
                    add(MERGES, label, Choice::Merges(value));
                }
                add(DELETE, "Delete group".into(), Choice::Delete(value));
            }
        }
        entries
    }

    /// Returns whether it is still moving.
    pub fn update(&mut self, seconds: f64) -> bool {
        self.fade.update(seconds)
    }

    /// Returns what was chosen. Entries can be chosen from the first moment, at
    /// the place where they will be.
    pub fn draw(&mut self, ui: &mut Widgets, inside: Rect) -> Option<Choice> {
        let Rect { w, h, .. } = inside;
        let s = ui.scale;
        let (gap, row) = (GAP * s, TARGET * s);
        let count = self.entries.len();
        // Beside each other if they do not fit below each other.
        let fitting = ((h - gap) / (row + gap)).floor().max(1.0) as usize;
        // Never narrower than a finger. What does not fit then is on another page.
        // A tiny window has so few rows that words are shortened.
        let least = if fitting < 5 { NARROWEST } else { LEAST };
        let most = ((w - gap) / (least * s + gap)).floor().max(1.0) as usize;
        let pages = match count <= fitting * most {
            true => 1,
            false => count.div_ceil((fitting * most - 1).max(1)),
        };
        let each = count.div_ceil(pages);
        self.page %= pages;
        let first = self.page * each;
        let more = (pages > 1) as usize;
        let count = each.min(count - first) + more;
        let columns = count.div_ceil(fitting).max(1);
        let lines = count.div_ceil(columns);
        let width = (WIDTH * s * columns as f32).min(w);
        let column = (width - gap) / columns as f32;
        let height = lines as f32 * (row + gap) + gap;
        // Beside the pointer, but always completely inside the window.
        let area = Rect::new(
            self.at[0].min(inside.x + w - width).max(inside.x),
            self.at[1].min(inside.y + h - height).max(inside.y),
            width,
            height,
        );
        self.area = area;
        ui.inert = !self.fade.is_open();
        // Out of the point that was pressed.
        let effect = Effect {
            origin: self.at,
            scale: SMALLEST + (1.0 - SMALLEST) * self.fade.shown(),
            opacity: self.fade.shown(),
            turn: 0.0,
        };
        ui.shapes.effect(effect);
        ui.surface(area, 16.0);
        let mut chosen = None;
        let mut turn = false;
        let shown = self.entries.iter().skip(first).take(count - more);
        let last = Entry::Button(MORE, "More…".into(), Choice::More);
        let shown = shown.chain((more > 0).then_some(&last));
        for (i, entry) in shown.enumerate() {
            // One entry after the other, all within the opening time.
            let own = self.fade.shown_after(0.4 * i as f32 / count as f32);
            ui.shapes.effect(Effect {
                opacity: effect.opacity * own,
                ..effect
            });
            let x = area.x + gap + (i / lines) as f32 * column;
            let y = area.y + gap + (i % lines) as f32 * (row + gap);
            let rect = Rect::new(x, y, column - gap, row);
            match entry {
                Entry::Button(id, label, choice) => {
                    if ui.button(*id, rect, None, label, false) {
                        match choice {
                            Choice::More => turn = true,
                            choice => chosen = Some(*choice),
                        }
                    }
                }
                Entry::Pair([first, second]) | Entry::Halves([first, second]) => {
                    // The first of a pair is what is used more often.
                    let share = match entry {
                        Entry::Halves(_) => 0.5,
                        _ => 0.36,
                    };
                    let narrow = ((rect.w - gap) * share).max(row);
                    let wide = (rect.w - gap - narrow).max(row);
                    let last = area.x + area.w - narrow;
                    let left = Rect::new(rect.x, rect.y, wide, rect.h);
                    let right = (rect.x + wide + gap).min(last);
                    let right = Rect::new(right, rect.y, narrow, rect.h);
                    for (Part(id, label, choice), place) in [(first, left), (second, right)] {
                        if ui.button(*id, place, None, label, false) {
                            chosen = Some(*choice);
                        }
                    }
                }
                Entry::Stars(photo, stars) => {
                    let chosen_star = marks(ui, STARS, rect, area, |ui, n, at| {
                        let on = n < *stars as usize;
                        let ink = ui.theme.ink;
                        let color = if on {
                            ui.theme.accent
                        } else {
                            alpha(ink, 0.25)
                        };
                        let size = 24.0 * s;
                        let x = at[0] - size / 2.0;
                        ui.text.draw(ui.shapes, "★", x, at[1], size, color);
                    });
                    // The same number again takes them away.
                    let count = chosen_star.map(|n| n as u8 + 1);
                    let count = count.map(|n| if n == *stars { 0 } else { n });
                    chosen = chosen.or(count.map(|n| Choice::Stars(*photo, n)));
                }
                Entry::Turns(photo) => {
                    let all = [
                        (Icon::TurnLeft, Choice::Turn(*photo, false)),
                        (Icon::TurnRight, Choice::Turn(*photo, true)),
                        (Icon::FlipSideways, Choice::Flip(*photo, Flip::Sideways)),
                        (Icon::FlipOver, Choice::Flip(*photo, Flip::Over)),
                    ];
                    let step = (rect.w + gap) / all.len() as f32;
                    // As with stars, in a narrow column.
                    let wide = (step - gap).max(row);
                    let last = area.x + area.w - wide;
                    for (n, (icon, choice)) in all.into_iter().enumerate() {
                        let x = (rect.x + n as f32 * step).min(last);
                        let part = Rect::new(x, rect.y, wide, rect.h);
                        if ui.icon_field(TURNS + n as u64, part, icon) {
                            chosen = Some(choice);
                        }
                    }
                }
                Entry::Flags(photo, flag) => {
                    let half = (rect.w - gap) / 2.0;
                    // As with stars, in a narrow column.
                    let wide = half.max(row);
                    let last = area.x + area.w - wide;
                    for (n, (id, own, name)) in
                        [(PICK, true, "✓ Pick"), (REJECT, false, "✕ Reject")]
                            .into_iter()
                            .enumerate()
                    {
                        let x = (rect.x + n as f32 * (half + gap)).min(last);
                        let part = Rect::new(x, rect.y, wide, rect.h);
                        let given = *flag == Some(own);
                        if ui.button(id, part, None, name, given) {
                            // The same again takes it away.
                            chosen = Some(Choice::Flag(*photo, (!given).then_some(own)));
                        }
                    }
                }
                Entry::Title(value, color, first) => {
                    let found = marks(ui, GROUP_COLOR + *first as u64, rect, area, |ui, n, at| {
                        let n = *first as usize + n;
                        let line = if *color as usize == n + 1 {
                            3.0 * s
                        } else {
                            0.0
                        };
                        let ink = ui.theme.readable(GROUP_COLORS[n]);
                        ui.shapes.circle(at, 11.0 * s, ink, line, ui.theme.ink);
                    });
                    if let Some(n) = found {
                        let new = first + n as u8 + 1;
                        // The same again takes it away.
                        let new = if new == *color { 0 } else { new };
                        chosen = Some(Choice::ColorGroup(*value, new));
                    }
                }
                Entry::Colors(photo, color) => {
                    let current = color.map(usize::from);
                    let found = marks(ui, COLORS, rect, area, |ui, n, at| {
                        let line = if current == Some(n) { 3.0 * s } else { 0.0 };
                        let ink = ui.theme.ink;
                        ui.shapes.circle(at, 12.0 * s, LABELS[n], line, ink);
                    });
                    let found = found.map(|n| (Some(n) != current).then_some(n as u8));
                    chosen = chosen.or(found.map(|color| Choice::Color(*photo, color)));
                }
            }
        }
        self.page += turn as usize;
        ui.shapes.effect(Effect::NONE);
        ui.inert = false;
        chosen
    }
}

/// Five small targets in a row. Returns the one that was tapped.
pub fn marks(
    ui: &mut Widgets,
    first: Id,
    rect: Rect,
    inside: Rect,
    draw: impl Fn(&mut Widgets, usize, Point),
) -> Option<usize> {
    let side = TARGET * ui.scale;
    let step = (rect.w / 5.0).min(side * 1.2);
    let left = rect.x + (rect.w - 5.0 * step) / 2.0;
    let mut tapped = None;
    for n in 0..5 {
        let wide = step.max(side);
        // In a narrow column they reach into each other, but not out of the menu.
        let x = (left + n as f32 * step).min(inside.x + inside.w - wide);
        let place = Rect::new(x, rect.y, wide, side);
        let (clicked, reaction) = ui.target(first + n as u64, place);
        let (moved, highlight) = ui.alive(place, reaction);
        let ink = alpha(ui.theme.ink, highlight);
        let back = Rect::new(
            moved.center()[0] - step / 2.0,
            moved.center()[1] - side / 2.0,
            step,
            side,
        );
        ui.shapes.rounded(back, 10.0 * ui.scale, ink);
        draw(ui, n, back.center());
        if clicked {
            tapped = Some(n);
        }
    }
    tapped
}

/// The value that a group stands for, if it was made by the user.
pub fn own_value(scene: &Scene, group: u32) -> Option<u32> {
    let value = value_of(scene, group)?;
    let fields = &scene.snapshot.fields;
    let field = fields.field(fields.value(value)?.field)?;
    (!field.exclusive).then_some(value)
}

/// The same, but only if a group shows all that has the value. "Magfest" in the year 2023 does
/// not, and neither does one while something is searched for.
pub fn whole_value(scene: &Scene, group: u32) -> Option<u32> {
    let groups = &scene.layout.groups;
    let own = groups.get(group as usize)?;
    if own.alone || scene.duplicates || !scene.search.is_empty() {
        return None;
    }
    // Around it may only be groups of the same kind, which it is inside of.
    let field = |depth: u8| match scene.criteria.get((depth as usize).checked_sub(1)?)? {
        Criterion::Field(field) | Criterion::Inner(field, _) => Some(*field),
        _ => None,
    };
    let mut around = groups.get(own.parent as usize);
    while let Some(outer) = around.filter(|outer| outer.depth > 0) {
        if field(outer.depth) != field(own.depth) {
            return None;
        }
        around = groups.get(outer.parent as usize);
    }
    own_value(scene, group)
}

/// The color of a group, or of the closest one around it: that the user gave to it, or also the
/// one that it has by itself, while these are shown.
pub fn color_of(scene: &Scene, group: u32, by_group: bool) -> Option<Color> {
    let groups = &scene.layout.groups;
    let mut next = Some(group);
    while let Some(index) = next {
        let value = value_of(scene, index).and_then(|id| scene.snapshot.fields.value(id));
        let color = value.and_then(|value| (value.color as usize).checked_sub(1));
        if let Some(color) = color.and_then(|color| GROUP_COLORS.get(color)) {
            return Some(*color);
        }
        if let Some(color) = value.filter(|_| by_group).and_then(emblem::color) {
            return Some(color);
        }
        let parent = groups.get(index as usize)?.parent;
        next = Some(parent).filter(|parent| (*parent as usize) < groups.len());
    }
    None
}

fn value_of(scene: &Scene, group: u32) -> Option<u32> {
    let group = scene.layout.groups.get(group as usize)?;
    let level = (group.depth as usize).checked_sub(1)?;
    let (Criterion::Field(_) | Criterion::Inner(..)) = scene.criteria.get(level)? else {
        return None;
    };
    let value = u32::try_from(group.key).ok()?;
    scene.snapshot.fields.value(value).map(|value| value.id)
}

/// The group made by the user that is this one, or the closest around it.
pub fn own_group(scene: &Scene, group: u32) -> Option<u32> {
    let mut next = (!scene.duplicates).then_some(group);
    while let Some(index) = next {
        if own_value(scene, index).is_some() {
            return next;
        }
        let parent = scene.layout.groups.get(index as usize)?.parent;
        next = Some(parent).filter(|parent| (*parent as usize) < scene.layout.groups.len());
    }
    None
}

/// Values of the groups that a photo is shown in, the innermost first.
fn values_around(scene: &Scene, photo: usize) -> Vec<u32> {
    let mut out = Vec::new();
    let mut group = scene.base.get(photo).map(|photo| photo.group);
    // Duplicates are grouped by something else.
    while let Some(index) = group.filter(|_| !scene.duplicates) {
        out.extend(own_value(scene, index));
        let parent = scene.layout.groups.get(index as usize).map(|g| g.parent);
        group = parent.filter(|parent| (*parent as usize) < scene.layout.groups.len());
    }
    out
}
