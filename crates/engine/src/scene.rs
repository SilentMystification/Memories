use crate::brackets::{self, without_brackets, Brackets};
use crate::grouped::Grouped;
use crate::live::{self, Live};
use crate::near::Near;
use crate::nest;
use crate::reading::{self, Words};
use crate::things::{named_devices, NAMED};
use crate::things::{place_keys, run_searches, spots, Facts, PlaceKeys, Searches, Spot, Spots};
use crate::timeline::{self, Timeline};
use crate::travel::{self, with_guesses, AboutTrip, Trips};
use crate::Numbers;
use crate::{search, DuplicateSet, ViewId};
use memories_catalog::TextLine;
use memories_catalog::{
    fields, Column, Columns, Condition, Folder, Role, Snapshot, Thing, Value, NO_DATE, NO_DEVICE,
    NO_LOCATION,
};
use memories_cluster::{
    grid, layout_with, Calendar, Criterion, Field, Layout, Period, Photos, Places, Shape, Slot,
    GRID_PHOTO, MAX_LEVELS, NO_KEY,
};
use memories_core::{FolderId, PhotoId, ThumbSize};
use memories_profile::scope;
use memories_scheduler::{each, Crew};
use memories_thumbdb::{Info, Reader};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::ops::{Index, Range};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

/// What the base layer needs to draw a photo. Uploaded to the GPU as is.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct BasePhoto {
    /// Center relative to that of its group, in photo units.
    pub x: f32,
    pub y: f32,
    /// Size. The diagonal is 1, or a little more in a grid.
    pub width: f32,
    pub height: f32,
    /// Position of the 8 px image. See [`crate::TinyLines`].
    pub slot: u32,
    /// Size of the 8 px image: the width in the lowest four bits, and the height in those of
    /// the next byte. The rest of both bytes is the color of its group: see [`Self::slot`].
    /// Above them, in three bits each, the color label counted from 1, and the stars. Above
    /// those, [`Timeline::number`].
    pub tiny_size: u32,
    /// Index of the group that directly holds the photo.
    pub group: u32,
    /// Any number that stays the same for a photo. Its movement and tilt follow
    /// from the bits.
    pub seed: u32,
}

impl BasePhoto {
    const SLOT: u32 = 0xF0F0;

    /// The color of its group: see [`crate::group_slot`].
    pub fn slot_of_group(&self) -> u32 {
        self.tiny_size >> 4 & 15 | self.tiny_size >> 8 & 0xF0
    }

    /// The color label from 1, or 0.
    pub fn label(&self) -> u32 {
        self.tiny_size >> 16 & 7
    }

    /// Width and height of the 8 px image.
    pub fn tiny(&self) -> [u32; 2] {
        [self.tiny_size & 15, self.tiny_size >> 8 & 15]
    }

    fn set_marks(&mut self, mark: Option<&Mark>, slot: u8) {
        let slot = slot as u32;
        let slot = (slot & 15) << 4 | (slot & 0xF0) << 8;
        let mark = mark.map_or(0, Mark::bits) << 16;
        self.tiny_size = self.tiny_size & !(63 << 16 | Self::SLOT) | mark | slot;
    }
}

/// What the user thinks of a photo, at a glance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mark {
    /// 0 without a rating.
    pub stars: u8,
    /// Position among the values of [`memories_catalog::fields::COLOR`].
    pub color: Option<u8>,
    /// `true` if picked, `false` if rejected.
    pub picked: Option<bool>,
}

impl Mark {
    /// The color counted from 1, or 0, and the stars above it. Three bits each.
    fn bits(&self) -> u32 {
        let color = self.color.filter(|color| *color < 7).map_or(0, |c| c + 1);
        color as u32 | (self.stars.min(5) as u32) << 3
    }
}

/// Why the user does not see the best that the library had of a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The file shown is damaged, and there is no better one.
    Damaged,
    /// Shown instead of a damaged file.
    OtherDamaged,
    /// Shown instead of a larger file that is gone.
    LargerMissing,
    /// The best file is on a drive that is not connected. Opening the photo
    /// shows another one.
    NotConnected,
}

/// What differs between the photos of two scenes, so that not all have to be sent to the GPU
/// again for one more star.
#[derive(Debug, PartialEq, Eq)]
pub struct Changed {
    /// [`Scene::number`] of the other one.
    pub since: u64,
    /// In [`Scene::base`].
    pub photos: Vec<Range<u32>>,
    /// In [`Scene::glowing`], all from this one on can be others.
    pub glowing: usize,
}

impl Changed {
    /// Photos that are the same between two that are not, and are sent with them.
    const GAP: u32 = 32;
    /// More are sent over several frames, with all others.
    const MOST: u32 = 1 << 16;
    const MOST_RANGES: usize = 1000;

    fn between(last: &Scene, scene: &Scene) -> Option<Self> {
        if last.base.len() != scene.base.len() {
            return None;
        }
        let mut photos: Vec<Range<u32>> = Vec::new();
        let mut all = 0;
        for (i, (old, new)) in (0..).zip(last.base.iter().zip(scene.base.iter())) {
            if old == new {
                continue;
            }
            match photos.last_mut() {
                Some(range) if i <= range.end + Self::GAP => {
                    all += i + 1 - range.end;
                    range.end = i + 1;
                }
                _ => {
                    all += 1;
                    photos.push(i..i + 1);
                }
            }
            if all > Self::MOST || photos.len() > Self::MOST_RANGES {
                return None;
            }
        }
        let both = last.glowing.iter().zip(scene.glowing.iter());
        Some(Self {
            since: last.number,
            photos,
            glowing: both.take_while(|(old, new)| old == new).count(),
        })
    }
}

/// Everything there is to draw. Never changes once published.
#[derive(Debug, Default)]
pub struct Scene {
    pub snapshot: Snapshot,
    pub criteria: Vec<Criterion>,
    /// See [`crate::Preferences::spacing`].
    pub spacing: u8,
    pub layout: Arc<Layout>,
    /// The same number means the same arrangement. 0 if it is not remembered.
    pub arranged: u64,
    /// Name of each group in `layout`.
    pub labels: Vec<String>,
    /// Same order as `layout.photos`.
    pub base: Arc<Vec<BasePhoto>>,
    /// The same number means the same `base` and `glowing`.
    pub number: u64,
    /// What is new in them, if that is little.
    pub changed: Option<Arc<Changed>>,
    /// Where the photos of crowded groups are.
    pub near: Arc<Near>,
    /// Those of them that have stars.
    pub glowing: Arc<Vec<BasePhoto>>,
    /// Same order as `layout.photos`: how many files show the same picture and are for the
    /// same. Only the best of them is shown. See [`Columns::duplicates`].
    pub copies: Vec<u32>,
    /// All files of the pictures that have several, by the photo shown.
    pub versions: HashMap<PhotoId, Vec<PhotoId>>,
    pub troubles: HashMap<PhotoId, Trouble>,
    /// Photos with stars or a color.
    pub marks: Arc<HashMap<PhotoId, Mark>>,
    /// The group that each photo has its color from.
    pub grouped: Arc<Grouped>,
    /// The groups that photos of this scene have their color from, with the number of these
    /// photos. The largest first.
    pub colored: Arc<Vec<(u32, u32)>>,
    /// What is written in photos.
    pub words: Arc<Words>,
    /// Where photos were taken, as far as groups and keywords need it.
    pub places: Arc<PlaceKeys>,
    pub searches: Arc<Searches>,
    pub spots: Arc<Spots>,
    /// What was searched for. Only what was found is shown then.
    pub search: String,
    /// Names for the word that is being typed, with their photos.
    pub hints: Vec<search::Hint>,
    /// No photo has all words that were searched for. These have the most of them.
    pub partly: bool,
    /// Photos taken in quick succession, by the one that is shown for them. That one is
    /// among them.
    pub bursts: HashMap<PhotoId, Vec<PhotoId>>,
    /// Photos of the same scene with different exposures, from the darkest to the brightest, by
    /// the one that is shown for them.
    pub brackets: HashMap<PhotoId, Vec<PhotoId>>,
    /// The videos of Live Photos, by their photo. They are shown nowhere else.
    pub live: Arc<HashMap<PhotoId, PhotoId>>,
    /// Counts all photos of a burst. All zero for a window of its own.
    pub numbers: Numbers,
    /// Empty for a window of its own.
    pub timeline: Timeline,
    /// Only duplicates are shown, one group per picture.
    pub duplicates: bool,
    /// Photos that came later and seem to belong to a trip, by the number of its group. Empty for
    /// a window of its own.
    pub later: Arc<Vec<(u32, Vec<PhotoId>)>>,
    /// Changes when the meaning of [`BasePhoto::slot`] does.
    pub epoch: u32,
    /// In days since 1970, for the searches.
    pub today: i64,
    /// What the next one can use again.
    pub made: Option<Arc<Made>>,
}

/// What takes long with many photos, and stays the same while no file changes: a keyword, a
/// group or a note changes nothing of it. Kept with what it was made from, and used again only
/// for exactly that. To hold on to `from` also keeps it from being changed in place.
#[derive(Debug)]
pub struct Made {
    copies: Arc<Copies>,
    series: Arc<Series>,
    /// What decided where the photos are that a search has found: see [`Sum`]. 0 without one.
    found: u64,
}

/// One photo of each picture that has several files.
#[derive(Debug)]
struct Copies {
    from: Arc<Columns>,
    trips: Trips,
    folders: Vec<Folder>,
    /// Those of the folders that are not hidden.
    shown: Vec<u32>,
    once: Vec<u32>,
    versions: HashMap<u32, Vec<u32>>,
    /// Whether videos of Live Photos are left out of `once`, and what was joined.
    joined: bool,
    live: Arc<Live>,
    /// Rows of these videos.
    films: Vec<u32>,
    /// `from`, with what the best version of a picture has borrowed from the others.
    photos: Arc<Columns>,
    /// Of all in `once`, as soon as somebody needs it. See [`brackets::close_ones`].
    close: OnceLock<Vec<u32>>,
    timeline: OnceLock<Timeline>,
    pictures: OnceLock<search::Pictures>,
}

impl Copies {
    fn of(snapshot: Snapshot, joined: bool, last: Option<&Scene>) -> (Snapshot, Arc<Self>) {
        let known = last
            .and_then(|last| last.made.as_ref())
            .map(|made| &made.copies);
        let trips = travel::trips(&snapshot);
        let same = |known: &&Arc<Self>| {
            Arc::ptr_eq(&known.from, &snapshot.photos)
                && known.folders[..] == snapshot.folders[..]
                && known.trips == trips
                && known.joined == joined
        };
        if let Some(known) = known.filter(same) {
            let mut snapshot = snapshot;
            snapshot.photos = known.photos.clone();
            return (snapshot, known.clone());
        }
        let shown = snapshot.shown();
        let (mut once, versions) = without_copies(&snapshot, &shown);
        let from = snapshot.photos.clone();
        let folders = snapshot.folders.iter().cloned().collect();
        let snapshot = with_guesses(with_borrowed_facts(snapshot, &versions));
        let (live, films) = match joined {
            true => live::join(&snapshot.photos, &mut once, &versions),
            false => Default::default(),
        };
        let copies = Self {
            from,
            trips,
            folders,
            shown,
            once,
            versions,
            joined,
            live: live.into(),
            films,
            photos: snapshot.photos.clone(),
            close: OnceLock::new(),
            timeline: OnceLock::new(),
            pictures: OnceLock::new(),
        };
        (snapshot, Arc::new(copies))
    }

    /// Those of `shown` that can be in a series or a burst. What is close among some photos
    /// is close among all.
    fn close_ones(&self, shown: &[u32]) -> Vec<u32> {
        let photos = &self.photos;
        let all = || brackets::close_ones(photos, &self.once, BURST_GAP);
        let all = self.close.get_or_init(all);
        if shown.len() == self.once.len() || all.is_empty() {
            return all.clone();
        }
        let mut is_shown = vec![false; photos.len()];
        shown.iter().for_each(|row| is_shown[*row as usize] = true);
        let all = all.iter().copied();
        all.filter(|row| is_shown[*row as usize]).collect()
    }

    fn timeline(&self) -> Timeline {
        let count = || Timeline::count(&self.photos, &self.once);
        self.timeline.get_or_init(count).clone()
    }

    fn pictures(&self) -> search::Pictures {
        let of = || search::Pictures::of(self.photos.len(), &self.once, &self.versions);
        self.pictures.get_or_init(of).clone()
    }
}

/// Exposure series and bursts among the photos that are shown, and the numbers of those.
#[derive(Debug)]
struct Series {
    copies: Arc<Copies>,
    /// What it was made from.
    shown: Vec<u32>,
    marks: Arc<HashMap<PhotoId, Mark>>,
    bursts_wanted: bool,
    all: bool,
    numbers: Numbers,
    /// Without the photos that another one stands for, which are `others`.
    once: Vec<u32>,
    others: HashSet<u32>,
    brackets: Brackets,
    bursts: HashMap<PhotoId, Vec<PhotoId>>,
}

impl Series {
    fn of(
        copies: &Arc<Copies>,
        shown: Vec<u32>,
        marks: &Arc<HashMap<PhotoId, Mark>>,
        (bursts_wanted, all): (bool, bool),
        last: &[Option<&Scene>],
    ) -> Arc<Self> {
        let known = last.iter().flatten().filter_map(|last| last.made.as_ref());
        let mut known = known.map(|made| &made.series);
        let same = |known: &&Arc<Self>| {
            Arc::ptr_eq(&known.copies, copies)
                && (known.bursts_wanted, known.all) == (bursts_wanted, all)
                && known.shown == shown
                && known.marks == *marks
        };
        if let Some(known) = known.find(same) {
            return known.clone();
        }
        let photos = &copies.photos;
        let step = scope("layout: numbers").of(shown.len());
        let mut numbers = Numbers::count(photos, &shown, &copies.versions, marks);
        if !copies.live.is_empty() {
            let films = shown
                .iter()
                .filter_map(|&row| copies.live.get(&photos.id[row as usize]));
            let films = films.filter_map(|film| photos.position(*film));
            numbers.size += films.map(|row| photos.file_size[row]).sum::<u64>();
        }
        drop(step);
        let _scope = scope("layout: series").of(shown.len());
        let mut once = shown.clone();
        // Always, because each photo of a series is only a part of the picture.
        let mut close = match all {
            true => Vec::new(),
            false => copies.close_ones(&once),
        };
        let (brackets, mut others) = match all {
            true => Default::default(),
            false => without_brackets(photos, &mut once, &close, marks),
        };
        let bursts = if bursts_wanted && !all {
            brackets::hide(&mut close, &others);
            let (bursts, more) = without_bursts(photos, &mut once, &close, (marks, &brackets));
            others.extend(more);
            bursts
        } else {
            Default::default()
        };
        Arc::new(Self {
            copies: copies.clone(),
            shown,
            marks: marks.clone(),
            bursts_wanted,
            all,
            numbers,
            once,
            others,
            brackets,
            bursts,
        })
    }
}

impl Scene {
    /// Whether it is known where the photo was taken.
    /// What is known about a trip, by the number of its group.
    pub fn trip(&self, value: u32) -> Option<AboutTrip> {
        let once = self.made.as_ref().map(|made| &made.copies.once[..]);
        AboutTrip::of(&self.snapshot, once.unwrap_or_default(), value)
    }

    pub fn has_location(&self, index: usize) -> bool {
        let photo = self.layout.photos.get(index);
        photo.is_some_and(|photo| self.snapshot.photos.location[photo.row as usize] != NO_LOCATION)
    }

    pub fn photo_id(&self, index: usize) -> PhotoId {
        self.snapshot.photos.id[self.layout.photos[index].row as usize]
    }

    /// Like [`Scene::photo_id`], for an index that may be out of date.
    pub fn photo_at(&self, index: usize) -> Option<PhotoId> {
        (index < self.layout.photos.len()).then(|| self.photo_id(index))
    }

    /// All files that show the same picture as a photo, the best one first.
    pub fn copies_of(&self, index: usize) -> Vec<PhotoId> {
        let photo = self.photo_id(index);
        self.versions.get(&photo).cloned().unwrap_or(vec![photo])
    }

    /// The files for 3D among those of a photo, the best one first.
    pub fn stereo_files(&self, index: usize) -> Vec<PhotoId> {
        let photos = &self.snapshot.photos;
        let mut files = self.copies_of(index);
        files.retain(|file| {
            let row = photos.position(*file);
            row.is_some_and(|row| photos.kinds[row][0].role() == Role::Stereo)
        });
        files
    }

    /// Types of all files of a photo, RAW files too. That of the file shown comes first.
    pub fn kinds(&self, index: usize) -> Vec<&'static str> {
        let photos = &self.snapshot.photos;
        let files = self.copies_of(index);
        let rows = files.iter().filter_map(|file| photos.position(*file));
        let mut out = Vec::new();
        for kind in rows.flat_map(|row| photos.kinds[row]) {
            if let Some(name) = kind.name().filter(|name| !out.contains(name)) {
                out.push(name);
            }
        }
        out
    }

    /// Whether no file of what is shown at an index can be opened, because their drives are not
    /// connected. The thumbnails are still there.
    pub fn is_absent(&self, index: usize) -> bool {
        let photos = &self.snapshot.photos;
        let offline = |row: usize| {
            let folder = self.snapshot.folder(photos.folder[row]);
            folder.is_none_or(|folder| folder.offline)
        };
        let Some(row) = self
            .layout
            .photos
            .get(index)
            .map(|photo| photo.row as usize)
        else {
            return false;
        };
        if !offline(row) {
            return false;
        }
        let others = self.versions.get(&photos.id[row]).into_iter().flatten();
        let mut others = others.filter_map(|photo| photos.position(*photo));
        others.all(offline)
    }

    /// Whether what is shown at an index is a video.
    pub fn is_video(&self, index: usize) -> bool {
        let row = self.layout.photos.get(index).map(|photo| photo.row);
        row.is_some_and(|row| self.snapshot.photos.is_video(row as usize))
    }
    /// Whether it can play in the window: a video, or a picture of a type that can move. Only
    /// the file says whether it does. One that the user has changed stands still.
    pub fn may_play(&self, index: usize) -> bool {
        let Some(photo) = self.layout.photos.get(index) else {
            return false;
        };
        let photos = &self.snapshot.photos;
        let kind = photos.kinds[photo.row as usize][0].name();
        photos.is_video(photo.row as usize)
            || matches!(kind, Some("GIF" | "WEBP"))
                && !photos.edited.contains_key(&self.photo_id(index))
    }

    /// Rows of all that is shown in the library, each picture and each Live Photo once.
    pub(crate) fn once(&self) -> Vec<u32> {
        match &self.made {
            Some(made) => made.copies.once.clone(),
            None => self.snapshot.shown(),
        }
    }

    /// Whether a short video belongs to the photo.
    pub fn is_live(&self, index: usize) -> bool {
        let photo = self.photo_at(index);
        photo.is_some_and(|photo| self.live.contains_key(&photo))
    }

    /// Milliseconds of a video, or 0 if this is none or nobody knows.
    pub fn duration(&self, index: usize) -> u32 {
        let row = self.layout.photos.get(index).map(|photo| photo.row);
        row.map_or(0, |row| self.snapshot.photos.duration[row as usize])
    }

    /// The groups, tags, stars and color of a photo.
    pub fn values(&self, index: usize) -> Vec<&Value> {
        let files = self.copies_of(index);
        let photos = &self.snapshot.photos;
        let rows = files.iter().filter_map(|file| photos.position(*file));
        let rows: Vec<usize> = rows.collect();
        let has = |value: &&Value| rows.iter().any(|&row| self.facts().has(value, row));
        self.snapshot.fields.values.iter().filter(has).collect()
    }

    /// Where the words that were searched for are in a photo as it is shown: four corners of
    /// each line, as parts of its sides.
    pub fn written_at(&self, photo: PhotoId) -> Vec<[[f32; 2]; 4]> {
        let photos = &self.snapshot.photos;
        let (Some(page), Some(row)) = (self.words.pages.get(&photo), photos.position(photo)) else {
            return Vec::new();
        };
        let wanted = search::written(&self.search);
        let (edit, whole) = (photos.edit(photo), photos.whole(row));
        let has = |line: &&TextLine| {
            let plain = reading::folded(&line.text);
            wanted.iter().any(|(word, phrase)| {
                // A phrase can go on in the next line.
                let parts = || {
                    word.split(' ')
                        .all(|part| reading::has(&plain, part, false))
                };
                reading::has(&plain, word, *phrase) || *phrase && parts()
            })
        };
        let found = page.lines.iter().filter(has);
        let found = found.map(|line| line.corners.map(|at| reading::shown_at(&edit, whole, at)));
        found.collect()
    }

    pub(crate) fn facts(&self) -> Facts<'_> {
        Facts {
            snapshot: &self.snapshot,
            words: &self.words,
            places: &self.places,
            searches: &self.searches,
            spots: &self.spots,
            today: self.today,
        }
    }

    /// Whether the clock of the camera of this photo can be corrected.
    pub fn has_clock(&self, index: usize) -> bool {
        let Some(placed) = self.layout.photos.get(index) else {
            return false;
        };
        let (photos, row) = (&self.snapshot.photos, placed.row as usize);
        photos.device[row] != NO_DEVICE && photos.taken[row] != NO_DATE
    }

    /// If a group is everything of one device: a photo of it whose clock can be corrected.
    pub fn of_device(&self, group: u32) -> Option<usize> {
        let group = self.layout.groups.get(group as usize)?;
        let level = (group.depth as usize).checked_sub(1)?;
        if self.criteria.get(level) != Some(&Criterion::Device) {
            return None;
        }
        let mut photos = group.photos.start as usize..group.photos.end as usize;
        photos.find(|index| self.has_clock(*index))
    }

    /// What a group stands for, to give it a keyword. `None` for everything together
    /// and for groups that are only there at the moment.
    pub fn thing(&self, group: u32) -> Option<Thing> {
        if self.duplicates {
            return None;
        }
        let mut parts = Vec::new();
        let mut next = self.layout.groups.get(group as usize);
        while let Some(group) = next.filter(|group| group.depth > 0) {
            let level = group.depth as usize - 1;
            let own = match *self.criteria.get(level)? {
                Criterion::Inner(..) if group.key == NO_KEY => None,
                Criterion::Inner(field, _) => Some((Criterion::Field(field), group.key)),
                // It is a group, and that is what things are said about.
                Criterion::Trip => {
                    let id = (group.key != NO_KEY).then_some(group.key as u32)?;
                    let field = self.snapshot.fields.value(id)?.field;
                    Some((Criterion::Field(field), id.into()))
                }
                other => Some((other, group.key)),
            };
            // Of groups inside each other, the innermost says all.
            let same = |part: &(Criterion, i64)| own.is_some_and(|own| own.0 == part.0);
            if !parts.last().is_some_and(same) {
                parts.extend(own);
            }
            next = self.layout.groups.get(group.parent as usize);
        }
        parts.reverse();
        (!parts.is_empty()).then(|| Spot(parts).thing())
    }

    /// Keywords of a photo, also those of the things it belongs to.
    pub fn keywords(&self, index: usize) -> Vec<&Value> {
        let field = self.snapshot.fields.keywords();
        let mut values = self.values(index);
        values.retain(|value| Some(value.field) == field);
        values
    }

    /// Keywords that were given to a group itself.
    pub fn keywords_of(&self, group: u32) -> Vec<&Value> {
        let Some(thing) = self.thing(group) else {
            return Vec::new();
        };
        let fields = &self.snapshot.fields;
        let mut values = fields.values_of(fields.keywords().unwrap_or(0));
        values.retain(|value| value.things.binary_search(&thing).is_ok());
        values
    }

    /// Every photo of a group, once.
    pub fn photos_in(&self, group: u32) -> Vec<PhotoId> {
        let photos = self.layout.groups[group as usize].photos.clone();
        let mut photos: Vec<PhotoId> = photos.map(|i| self.photo_id(i as usize)).collect();
        photos.sort_unstable();
        photos.dedup();
        photos
    }

    /// The copies of a photo are identical files, not converted ones.
    pub fn is_identical(&self, index: usize) -> bool {
        let photos = &self.snapshot.photos;
        let content = |photo: PhotoId| Some(photos.content[photos.position(photo)?]);
        let copies = self.copies_of(index);
        let first = content(copies[0]);
        copies.iter().all(|photo| content(*photo) == first)
    }

    /// Indices into `base` of what was taken from one second on and before another, by
    /// date.
    pub fn taken_in(&self, span: [i64; 2]) -> &[u32] {
        let photos = &self.snapshot.photos;
        self.timeline.taken_in(photos, &self.layout, span)
    }

    /// Pixels of the photo at an index into `base`.
    pub fn photo_size(&self, index: usize) -> (u32, u32) {
        let row = self.layout.photos[index].row as usize;
        let photos = &self.snapshot.photos;
        (photos.width[row], photos.height[row])
    }
}

/// A choice of photos for a window of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    /// Label of the outermost group.
    pub title: String,
    pub photos: Vec<PhotoId>,
    /// Also all that have this value, whenever they get it.
    pub value: Option<u32>,
    pub criteria: Vec<Criterion>,
}

pub(crate) struct Built {
    pub scene: Scene,
    pub views: Vec<(ViewId, Arc<Scene>)>,
    /// Photos whose thumbnails do not exist or are outdated.
    pub missing: Vec<PhotoId>,
    /// Files to look at for damage, because there are others to choose from or
    /// because they were damaged before.
    pub unchecked: Vec<PhotoId>,
}

/// What to build.
#[derive(Clone)]
pub(crate) struct Request {
    pub snapshot: Snapshot,
    pub criteria: Vec<Criterion>,
    pub spacing: u8,
    /// In rows and columns, and not as a cloud.
    pub grid: bool,
    /// In the cells of a calendar, for which `criteria` are made already.
    pub calendar: Option<Period>,
    /// How large photos are in it, for each window that has said so.
    pub shapes: HashMap<ViewId, Shape>,
    pub epoch: u32,
    pub max: ThumbSize,
    /// Shows only these.
    pub duplicates: Option<Arc<Vec<DuplicateSet>>>,
    pub views: Vec<(ViewId, Arc<View>)>,
    /// Shows only what fits. Empty for everything.
    pub search: String,
    /// In days since 1970, where the computer is.
    pub today: i64,
    /// Shows one photo of each burst.
    pub bursts: bool,
    /// Shows a Live Photo as one.
    pub live: bool,
    /// The last one with everything in it. What would be the same is used again.
    pub last: Option<Arc<Scene>>,
    /// What the window shows now. The next letter of a search often finds the same.
    pub before: Option<Arc<Scene>>,
    /// What was read in photos.
    pub words: Arc<Words>,
}

/// [`named_devices`], if these criteria group by device.
fn devices_for(
    snapshot: &Snapshot,
    best: &HashMap<u32, u32>,
    criteria: &[Criterion],
) -> Option<Vec<u32>> {
    let grouped = criteria.contains(&Criterion::Device);
    grouped.then(|| named_devices(snapshot, best)).flatten()
}

/// Sums up what decides where photos go. Not safe against somebody who looks for two
/// inputs with the same result, but nobody gains anything from that.
struct Sum(u64);

impl Sum {
    fn add(&mut self, value: u64) {
        self.0 = (self.0 ^ value).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        self.0 ^= self.0 >> 29;
    }

    fn all(&mut self, values: impl ExactSizeIterator<Item = u64>) {
        self.add(values.len() as u64);
        values.for_each(|value| self.add(value));
    }

    /// Everything that [`layout`] reads, except where photos and groups were before: from
    /// there on, it would put them there again. Without `photos` only for the same ones.
    fn of(
        photos: Option<&Columns>,
        (fields, places, trips): (&[Field], &PlaceKeys, &[i64]),
        // The devices with the names of the user, if grouping reads them.
        named: &[u32],
        shown: &[u32],
        criteria: &[Criterion],
        (spacing, grid): (u8, Option<Shape>),
    ) -> u64 {
        let mut sum = Self((spacing as u64 + 1) | (grid.is_some() as u64) << 8);
        if let Some(shape) = grid {
            let Shape { columns, name, .. } = shape;
            let calendar = shape.calendar.map_or(0, |own| {
                (own.across as u64 + 1) << 8 | (own.names as u64) << 4 | own.period as u64
            });
            sum.all([columns as u64, name.to_bits(), calendar].into_iter());
        }
        for criterion in criteria {
            sum.all(
                criterion
                    .name()
                    .bytes()
                    .map(u64::from)
                    .collect::<Vec<_>>()
                    .into_iter(),
            );
        }
        sum.all(shown.iter().map(|&row| row.into()));
        if let Some(photos) = photos {
            sum.all(photos.id.iter().map(|id| id.0));
            sum.all(photos.taken.iter().map(|&taken| taken as u64));
            sum.all(photos.device.iter().map(|&device| device.into()));
            sum.all(photos.folder.iter().map(|folder| folder.0 as u64));
            if criteria.contains(&Criterion::Folder) {
                sum.all(photos.directory.iter().map(|&key| key as u64));
            }
            let sizes = photos.width.iter().zip(&photos.height);
            sum.all(sizes.map(|(&width, &height)| (width as u64) << 32 | height as u64));
            if criteria.contains(&Criterion::Import) {
                sum.all(photos.import.iter().map(|&id| id.into()));
            }
            if criteria.iter().any(|criterion| criterion.is_created()) {
                sum.all(photos.created.iter().map(|&at| at as u64));
            }
        }
        sum.all(named.iter().map(|&device| device.into()));
        sum.all(trips.iter().map(|&key| key as u64));
        for (level, keys) in places {
            if criteria.contains(&Criterion::Location(*level)) {
                sum.all(keys.iter().map(|&key| key as u64));
            }
        }
        for field in fields {
            sum.add(field.id.into());
            sum.all(field.keys.iter().map(|&key| key as u64));
            for path in &field.paths {
                sum.all(path.iter().map(|&value| value.into()));
            }
            sum.all(
                field
                    .members
                    .iter()
                    .map(|&(row, n)| (row as u64) << 32 | n as u64),
            );
        }
        sum.0.max(1)
    }
}

/// What [`layout`] reads of all photos, each in one piece. Only made when it is needed,
/// because that is a copy.
struct Whole {
    id: Vec<PhotoId>,
    taken: Vec<i64>,
    device: Vec<u32>,
    folder: Vec<FolderId>,
    width: Vec<u32>,
    height: Vec<u32>,
    imports: Vec<u32>,
    created: Vec<i64>,
    directory: Vec<i64>,
}

impl Whole {
    fn of(photos: &Columns) -> Self {
        Self {
            id: photos.id.to_vec(),
            taken: photos.taken.to_vec(),
            device: photos.device.to_vec(),
            folder: photos.folder.to_vec(),
            width: photos.width.to_vec(),
            height: photos.height.to_vec(),
            imports: photos.import.to_vec(),
            created: photos.created.to_vec(),
            directory: photos.directory.to_vec(),
        }
    }

    fn photos<'a>(
        &'a self,
        fields: &'a [Field],
        places: &'a PlaceKeys,
        trips: &'a [i64],
    ) -> Photos<'a> {
        Photos {
            fields,
            places,
            trips,
            imports: &self.imports,
            created: &self.created,
            directory: &self.directory,
            id: &self.id,
            taken: &self.taken,
            device: &self.device,
            folder: &self.folder,
            width: &self.width,
            height: &self.height,
            copies: &[],
        }
    }
}

/// Whether stored thumbnails belong to this version of the file and are large enough.
pub(crate) fn is_current(info: &Info, source_key: u64, max: ThumbSize) -> bool {
    let small = info.max < max && info.width.max(info.height) > info.max.px();
    info.source_key == source_key && !small
}

pub(crate) fn build(
    request: Request,
    (slots, places): (&[Slot], &Places),
    reader: &Reader,
    files: search::Files,
) -> Built {
    let Request {
        snapshot,
        criteria,
        spacing,
        grid: in_grid,
        calendar,
        shapes,
        epoch,
        max,
        duplicates,
        views,
        search,
        today,
        bursts,
        live,
        last,
        before,
        words,
    } = request;
    let duplicates = duplicates.as_deref().map(Vec::as_slice);
    let step = scope("layout: versions").of(snapshot.photos.len());
    let (snapshot, copies) = Copies::of(snapshot, live, last.as_deref());
    let (shown, mut once, versions) = (&copies.shown, copies.once.clone(), &copies.versions);
    let photos = Arc::clone(&snapshot.photos);
    let best = best_versions(versions);
    let used = || {
        let views = views.iter().flat_map(|(_, view)| &view.criteria);
        criteria.iter().chain(views)
    };
    drop(step);
    let step = scope("layout: places and trips");
    let spots = Arc::new(spots(&snapshot));
    let located = Arc::new(place_keys(&snapshot, &spots, used()));
    let trip_keys = trip_keys(&criteria, &snapshot);
    drop(step);
    let step = scope("layout: saved searches");
    let mut facts = Facts {
        snapshot: &snapshot,
        words: &words,
        places: &located,
        searches: &Searches::new(),
        spots: &spots,
        today,
    };
    let searches = Arc::new(run_searches(facts, files));
    facts.searches = &searches;
    drop(step);
    let step = scope("layout: marks");
    let fields = used_fields(facts, &criteria, &best);
    let devices = devices_for(&snapshot, &best, &criteria);
    let whole = || {
        let mut whole = Whole::of(&photos);
        if let Some(named) = &devices {
            whole.device.clone_from(named);
        }
        whole
    };
    let share = spacing as f64 / 100.0;
    let all = duplicates.is_some();
    let marks = Arc::new(marks(facts, &best));
    let grouped = Grouped::new(&snapshot.fields, photos.len(), |group| {
        rows_with(facts, group, &best)
    });
    let grouped = Arc::new(grouped);
    drop(step);
    let searching = !all && !search.trim().is_empty();
    let step = scope("layout: timeline").of(once.len());
    let mut timeline = copies.timeline();
    drop(step);
    let (mut hints, mut partly) = (Vec::new(), false);
    if searching {
        let _scope = scope("layout: search");
        let search::Found {
            rows: found,
            hints: names,
            partly: some,
        } = search::find_once(facts, files, &search, copies.pictures());
        (hints, partly) = (names, some);
        // A picture is found with any of its files.
        let mut found = found;
        for (row, all) in versions.iter() {
            let any = all.iter().any(|&one| found[one as usize]);
            found[*row as usize] = any;
        }
        once.retain(|row| found[*row as usize]);
    }
    let known = [last.as_deref(), before.as_deref()];
    let series = Series::of(&copies, once, &marks, (bursts, all), &known);
    let (once, others) = (&series.once, &series.others);
    let (numbers, brackets) = (series.numbers, series.brackets.clone());
    let bursts = series.bursts.clone();
    let finish = |scene: &mut Scene, last: Option<&Scene>| {
        scene.spacing = spacing;
        scene.places = located.clone();
        scene.words = words.clone();
        scene.searches = searches.clone();
        scene.spots = spots.clone();
        scene.today = today;
        scene.live = copies.live.clone();
        set_marks(scene, marks.clone(), grouped.clone(), last);
    };
    let step = scope("layout: arrange").of(once.len());
    let mut arranged = 0;
    let left_out = || {
        let copies = versions.values().flat_map(|rows| &rows[1..]);
        let hidden = others.iter().chain(&series.copies.films);
        let mut copies: Vec<u32> = copies.chain(hidden).copied().collect();
        copies.sort_unstable();
        copies
    };
    // The windows ask for a new shape only after the user has chosen another one.
    let calendar = calendar.filter(|_| !all);
    let shape = |id: ViewId| {
        let known = shapes.get(&id).copied().unwrap_or_default();
        let own = calendar.map(|period| match known.calendar {
            Some(own) if own.period == period => own,
            _ => Calendar::new(period),
        });
        in_grid.then_some(Shape {
            calendar: own,
            ..known
        })
    };
    let own = shape(crate::MAIN_VIEW);
    let style = (share, own);
    let sum = |photos: Option<&Columns>| {
        let other = (&fields[..], &*located, &trip_keys[..]);
        let named = devices.as_deref().unwrap_or_default();
        Sum::of(photos, other, named, once, &criteria, (spacing, own))
    };
    let found = if searching { sum(None) } else { 0 };
    let layout = match duplicates {
        // Close together, and without a trace in the places that are remembered.
        None if searching => Default::default(),
        None => {
            arranged = sum(Some(&photos));
            match last.as_ref().filter(|last| last.arranged == arranged) {
                Some(last) => last.layout.clone(),
                None => 'made: {
                    let whole = whole();
                    let mut input = whole.photos(&fields, &located, &trip_keys);
                    let copies = left_out();
                    input.copies = &copies;
                    if let Some(shape) = own {
                        break 'made Arc::new(grid(input, once, &criteria, share, shape));
                    }
                    Arc::new(on_all_processors(|run| {
                        layout_with(input, once, &criteria, slots, places, share, run)
                    }))
                }
            }
        }
        Some(sets) => {
            let whole = whole();
            let input = whole.photos(&fields, &located, &trip_keys);
            Arc::new(duplicate_layout(input, shown, sets, style))
        }
    };
    drop(step);
    let step = scope("layout: other windows").of(views.len());
    let views = views
        .iter()
        .map(|(id, view)| {
            let mut view = View::clone(view);
            if let Some(period) = calendar {
                view.criteria = by_date(period, &view.criteria);
            }
            let view = &view;
            let mut scene = view_scene(
                facts,
                shown,
                &best,
                view,
                (epoch, None),
                (share, shape(*id)),
            );
            finish(&mut scene, None);
            (*id, Arc::new(scene))
        })
        .collect();
    drop(step);
    let step = scope("layout: missing thumbnails");
    let offline: Vec<_> = snapshot.folders.iter().filter(|f| f.offline).collect();
    let missing = shown
        .iter()
        .map(|&row| row as usize)
        .filter(|&row| !offline.iter().any(|f| f.id == photos.folder[row]))
        .filter(|&row| match reader.info(photos.id[row]) {
            None => true,
            Some(info) => {
                // Making thumbnails is also what hashes a photo.
                photos.content[row] == 0 || !is_current(&info, photos.picture_key(row), max)
            }
        })
        .map(|row| photos.id[row])
        .collect();
    let unchecked = unchecked(&photos, shown, versions)
        .filter(|&row| !offline.iter().any(|f| f.id == photos.folder[row]))
        .map(|row| photos.id[row])
        .collect();
    drop(step);
    let _scope = scope("layout: scene");
    // The same photos were found before, and would be at the same places.
    let same = |before: &&Arc<Scene>| {
        let made = before.made.as_ref();
        let same = |made: &&Arc<Made>| made.found == found && Arc::ptr_eq(&made.copies, &copies);
        searching && before.epoch == epoch && made.filter(same).is_some()
    };
    let before = before.as_ref().filter(same);
    let mut scene = if searching {
        let drawing = (epoch, Some(&timeline));
        match before {
            Some(before) => {
                let base = Some((before.base.clone(), before.near.clone()));
                let layout = before.layout.clone();
                assemble(facts, criteria, layout, base, None, FOUND, drawing)
            }
            None => {
                let of = (once.clone(), &criteria[..], FOUND);
                arranged_scene(facts, &best, of, drawing, style)
            }
        }
    } else {
        let same = |last: &&Arc<Scene>| {
            arranged > 0 && last.arranged == arranged && last.timeline.first == timeline.first
        };
        let base = last.as_ref().filter(same);
        let base = base.map(|last| (last.base.clone(), last.near.clone()));
        let title = "All photos";
        let drawing = (epoch, Some(&timeline));
        assemble(facts, criteria, layout, base, duplicates, title, drawing)
    };
    scene.arranged = arranged;
    let same = |last: &&Arc<Scene>| arranged > 0 && last.arranged == arranged;
    let same = before.or(last.as_ref().filter(same));
    timeline.order = match same {
        Some(last) => last.timeline.order.clone(),
        None => timeline::order(&photos, &scene.layout),
    };
    scene.timeline = timeline;
    scene.later = Arc::new(travel::later(&scene.snapshot, &copies.once));
    finish(&mut scene, same.map(|same| &**same));
    scene.search = if searching { search } else { String::new() };
    (scene.hints, scene.partly) = (hints, partly);
    scene.numbers = numbers;
    scene.bursts = bursts;
    scene.brackets = brackets;
    scene.made = Some(Arc::new(Made {
        copies: copies.clone(),
        series: series.clone(),
        found,
    }));
    if !all {
        scene.add_troubles(versions);
        scene = scene.with_versions(versions.clone());
    }
    Built {
        scene,
        views,
        missing,
        unchecked,
    }
}

/// The criteria for a calendar: the dates of its cells, and what else the user has chosen.
pub(crate) fn by_date(period: Period, criteria: &[Criterion]) -> Vec<Criterion> {
    let others = criteria.iter().filter(|criterion| !criterion.is_date());
    let all = period.criteria().into_iter().chain(others.copied());
    all.take(MAX_LEVELS).collect()
}

fn unchecked<'a>(
    photos: &'a Columns,
    shown: &'a [u32],
    versions: &'a HashMap<u32, Vec<u32>>,
) -> impl Iterator<Item = usize> + 'a {
    let content = |row: u32| photos.content[row as usize];
    // Identical files are equally good, so there is nothing to choose.
    let sets = versions
        .values()
        .filter(move |rows| rows.iter().any(|&row| content(row) != content(rows[0])));
    let new = sets
        .flatten()
        .filter(|&&row| photos.condition[row as usize] == Condition::Unknown);
    // A file can be repaired without looking any different from outside.
    let bad = shown
        .iter()
        .filter(|&&row| photos.condition[row as usize].is_bad());
    new.chain(bad).map(|&row| row as usize)
}

/// The version that is shown, for all others.
fn best_versions(versions: &HashMap<u32, Vec<u32>>) -> HashMap<u32, u32> {
    let sets = versions.iter();
    sets.flat_map(|(best, rows)| rows[1..].iter().map(|row| (*row, *best)))
        .collect()
}

/// `last` has the same photos at the same places.
fn set_marks(
    scene: &mut Scene,
    marks: Arc<HashMap<PhotoId, Mark>>,
    grouped: Arc<Grouped>,
    last: Option<&Scene>,
) {
    let equal = |last: &&Scene| last.marks == marks && last.grouped == grouped;
    if let Some(last) = last.filter(equal) {
        (scene.marks, scene.base) = (last.marks.clone(), last.base.clone());
        scene.grouped = last.grouped.clone();
        scene.colored = last.colored.clone();
        scene.near = last.near.clone();
        scene.glowing = last.glowing.clone();
        (scene.number, scene.changed) = (last.number, last.changed.clone());
        return;
    }
    let id = &scene.snapshot.photos.id;
    let marked = |bits: u32| bits & (63 << 16 | BasePhoto::SLOT) != 0;
    if !marks.is_empty()
        || !grouped.is_empty()
        || scene.base.iter().any(|photo| marked(photo.tiny_size))
    {
        // In a group that is shown, a photo has the color of that one.
        let shown = (0..scene.layout.groups.len() as u32).map(|group| scene.group_around(group));
        let shown: Vec<Option<u32>> = shown.collect();
        let mut colored: HashMap<u32, u32> = HashMap::new();
        let base = Arc::make_mut(&mut scene.base);
        /// Photos that one thread looks at at a time.
        const AT_ONCE: usize = 1 << 15;
        let parts = base.chunks_mut(AT_ONCE);
        let parts = parts.zip(scene.layout.photos.chunks(AT_ONCE));
        let parts: Vec<_> = parts.map(Mutex::new).collect();
        let crew = Crew::take(2).filter(|_| parts.len() > 2);
        let threads = crew.as_ref().map_or(1, Crew::threads);
        let counts = each(threads, &parts, |part| {
            let mut colored: HashMap<u32, u32> = HashMap::new();
            let mut part = part.lock().unwrap_or_else(PoisonError::into_inner);
            let (base, placed) = &mut *part;
            for (photo, placed) in base.iter_mut().zip(placed.iter()) {
                let shown = shown.get(photo.group as usize).copied().flatten();
                let group = shown.or(grouped.of(placed.row));
                if let Some(group) = group {
                    *colored.entry(group).or_default() += 1;
                }
                let slot = grouped.slot_of(group);
                let mark = marks.get(&id[placed.row as usize]);
                photo.set_marks(mark, slot);
            }
            colored
        });
        drop((parts, crew));
        for (group, count) in counts.into_iter().flatten() {
            *colored.entry(group).or_default() += count;
        }
        let mut colored: Vec<(u32, u32)> = colored.into_iter().collect();
        colored.sort_unstable_by_key(|(group, count)| (std::cmp::Reverse(*count), *group));
        scene.colored = Arc::new(colored);
        let stars = base.iter().filter(|photo| photo.tiny_size >> 19 & 7 > 0);
        scene.glowing = Arc::new(stars.copied().collect());
    }
    (scene.marks, scene.grouped) = (marks, grouped);
    static NUMBERS: AtomicU64 = AtomicU64::new(1);
    scene.number = NUMBERS.fetch_add(1, Relaxed);
    let changed = last.and_then(|last| Changed::between(last, scene));
    scene.changed = changed.map(Arc::new);
}

fn marks(facts: Facts, best: &HashMap<u32, u32>) -> HashMap<PhotoId, Mark> {
    let flags = facts.snapshot.fields.flags().into_iter();
    let fields = [fields::RATING, fields::COLOR].into_iter().chain(flags);
    let criteria: Vec<Criterion> = fields.map(Criterion::Field).collect();
    let mut out: HashMap<PhotoId, Mark> = HashMap::new();
    let snapshot = facts.snapshot;
    for field in used_fields(facts, &criteria, best) {
        for (row, value) in field.members {
            let mark = out.entry(snapshot.photos.id[row as usize]).or_default();
            if Some(field.id) == snapshot.fields.flags() {
                let name = snapshot.fields.value(field.keys[value as usize] as u32);
                mark.picked = name.and_then(|value| match value.name.as_str() {
                    fields::PICKED => Some(true),
                    fields::REJECTED => Some(false),
                    _ => None,
                });
            } else if field.id == fields::RATING {
                mark.stars = value as u8 + 1;
            } else {
                mark.color = Some(value as u8);
            }
        }
    }
    out
}

/// The fields among some criteria. A picture has the values of all its files.
fn used_fields(facts: Facts, criteria: &[Criterion], best: &HashMap<u32, u32>) -> Vec<Field> {
    let snapshot = facts.snapshot;
    let used = criteria.iter().filter_map(|criterion| match criterion {
        Criterion::Field(id) => snapshot.fields.field(*id),
        _ => None,
    });
    used.map(|field| {
        let values = snapshot.fields.values_of(field.id);
        let mut members = Vec::new();
        for (n, value) in values.iter().enumerate() {
            let rows = rows_with(facts, value, best);
            members.extend(rows.into_iter().map(|row| (row, n as u32)));
        }
        members.sort_unstable();
        members.dedup();
        let paths = nest::paths(&snapshot.fields, field.id, &values, &mut members);
        if field.exclusive {
            // Files that turned out to be copies can have different ones.
            members.reverse();
            members.dedup_by_key(|(row, _)| *row);
            members.reverse();
        }
        Field {
            id: field.id,
            keys: values.iter().map(|value| value.id.into()).collect(),
            paths,
            members,
        }
    })
    .collect()
}

/// Rows that have a value, by themselves or through what they belong to. Of pictures
/// with several files the one that is shown. Not sorted, and can repeat.
fn rows_with(facts: Facts, value: &Value, best: &HashMap<u32, u32>) -> Vec<u32> {
    facts
        .rows(value)
        .map(|row| best.get(&row).copied().unwrap_or(row))
        .collect()
}

/// Positions of some photos among all. Both lists are sorted.
pub(crate) fn rows_of<'a>(
    all: &'a Column<PhotoId>,
    some: &'a [PhotoId],
) -> impl Iterator<Item = u32> + 'a {
    let mut from = 0;
    some.iter().filter_map(move |photo| {
        // Neighbors are often close together, so look near the last one first.
        let mut step = 1;
        while all.get(from + step).is_some_and(|other| other < photo) {
            from += step;
            step *= 2;
        }
        // Between the two last steps.
        let (mut first, mut end) = (from, (from + step + 1).min(all.len()));
        while first < end {
            let middle = first.midpoint(end);
            if all[middle] < *photo {
                first = middle + 1;
            } else {
                end = middle;
            }
        }
        from = first;
        (all.get(from) == Some(photo)).then_some(from as u32)
    })
}

/// Places only the photos of a view. Their positions are not saved.
fn view_scene(
    facts: Facts,
    shown: &[u32],
    best: &HashMap<u32, u32>,
    view: &View,
    drawing: (u32, Option<&Timeline>),
    style: (f64, Option<Shape>),
) -> Scene {
    let snapshot = facts.snapshot;
    let photos = &snapshot.photos;
    let value = view.value.and_then(|value| snapshot.fields.value(value));
    let mut rows: Vec<u32> = view
        .photos
        .iter()
        .filter_map(|photo| photos.position(*photo))
        .map(|row| row as u32)
        .chain(value.map_or(Vec::new(), |value| rows_with(facts, value, best)))
        .filter(|row| shown.binary_search(row).is_ok())
        .collect();
    rows.sort_unstable();
    rows.dedup();
    let of = (rows, &view.criteria[..], view.title.as_str());
    arranged_scene(facts, best, of, drawing, style)
}

/// The name of the group around all that a search has found.
const FOUND: &str = "Found";

/// Of some photos, whose rows are ascending.
fn arranged_scene(
    facts: Facts,
    best: &HashMap<u32, u32>,
    (rows, criteria, title): (Vec<u32>, &[Criterion], &str),
    drawing: (u32, Option<&Timeline>),
    style: (f64, Option<Shape>),
) -> Scene {
    let snapshot = facts.snapshot;
    let photos = &snapshot.photos;
    fn pick<T: Copy>(column: &impl Index<usize, Output = T>, rows: &[u32]) -> Vec<T> {
        rows.iter().map(|&row| column[row as usize]).collect()
    }
    let (id, taken) = (pick(&photos.id, &rows), pick(&photos.taken, &rows));
    let named = devices_for(snapshot, best, criteria);
    let device = match &named {
        Some(named) => pick(named, &rows),
        None => pick(&photos.device, &rows),
    };
    let folder = pick(&photos.folder, &rows);
    let (width, height) = (pick(&photos.width, &rows), pick(&photos.height, &rows));
    let located = facts.places.iter();
    let located: PlaceKeys = located
        .filter(|(level, _)| criteria.contains(&Criterion::Location(*level)))
        .map(|(level, keys)| (*level, pick(keys, &rows)))
        .collect();
    let mut trip_keys = trip_keys(criteria, snapshot);
    if !trip_keys.is_empty() {
        trip_keys = pick(&trip_keys, &rows);
    }
    let imports = pick(&photos.import, &rows);
    let created = pick(&photos.created, &rows);
    let directory = pick(&photos.directory, &rows);
    let mut fields = used_fields(facts, criteria, best);
    for field in &mut fields {
        // Both are sorted, so this keeps the order.
        let members = field.members.iter().filter_map(|&(row, value)| {
            let place = rows.binary_search(&row).ok()?;
            Some((place as u32, value))
        });
        field.members = members.collect();
    }
    let input = Photos {
        fields: &fields,
        id: &id,
        taken: &taken,
        device: &device,
        folder: &folder,
        places: &located,
        trips: &trip_keys,
        imports: &imports,
        created: &created,
        directory: &directory,
        width: &width,
        height: &height,
        copies: &[],
    };
    let all: Vec<u32> = (0..rows.len() as u32).collect();
    let mut layout = passing(input, &all, criteria, style);
    for placed in &mut layout.photos {
        placed.row = rows[placed.row as usize];
    }
    let layout = Arc::new(layout);
    assemble(facts, criteria.to_vec(), layout, None, None, title, drawing)
}

/// An arrangement of which nothing is remembered: a grid, or a cloud with this spacing.
fn passing(
    photos: Photos,
    shown: &[u32],
    criteria: &[Criterion],
    (spacing, shape): (f64, Option<Shape>),
) -> Layout {
    if let Some(shape) = shape {
        return grid(photos, shown, criteria, spacing, shape);
    }
    let mut layout = on_all_processors(|run| {
        layout_with(photos, shown, criteria, &[], &Places::new(), spacing, run)
    });
    layout.new_slots.clear();
    layout
}

/// The user waits for it. On this thread only if something else has the processors.
fn on_all_processors<T>(work: impl FnOnce(memories_cluster::Run) -> T) -> T {
    let crew = Crew::take(2);
    work(&|count, run| match &crew {
        Some(crew) => crew.split(count, run),
        None => (0..count).for_each(run),
    })
}

/// Leaves one photo of each picture that has several files, and gives all rows
/// of those pictures by the one that is left, the best first.
///
/// Damaged files come last, and those that cannot be read at all after them.
/// Otherwise the best has the most pixels. Of equally large ones, one with a date is
/// better, then one in a connected folder, then the larger file, because it was
/// compressed less, and then the oldest in the catalog.
///
/// A file that was not read yet counts as a copy if it looks like one. Otherwise a folder
/// and its backup would first be shown twice, and need twice the room.
pub(crate) fn without_copies(
    snapshot: &Snapshot,
    shown: &[u32],
) -> (Vec<u32>, HashMap<u32, Vec<u32>>) {
    let photos = &snapshot.photos;
    // Identical files belong together before any search. If one of them is part
    // of a set already, the others are as well.
    let mut of_content: HashMap<u128, u64> = HashMap::new();
    for &row in shown {
        let (content, picture) = (photos.content[row as usize], photos.picture[row as usize]);
        if content != 0 && picture != 0 {
            of_content.insert(content, picture);
        }
    }
    let mut of_looks: HashMap<Looks, u128> = HashMap::new();
    if shown.iter().any(|&row| photos.content[row as usize] == 0) {
        for &row in shown {
            let content = photos.content[row as usize];
            if let Some(looks) = looks(photos, row as usize) {
                let known = of_looks.entry(looks).or_insert(content);
                if *known == 0 {
                    *known = content;
                }
            }
        }
        // Those of which no file was read get a number that no contents have.
        let unread = of_looks.values_mut().filter(|content| **content == 0);
        for (number, content) in unread.enumerate() {
            *content = u128::MAX - number as u128;
        }
    }
    let key = |row: u32| {
        let (content, picture) = (photos.content[row as usize], photos.picture[row as usize]);
        let content = match content {
            0 => looks(photos, row as usize).map_or(0, |looks| of_looks[&looks]),
            content => content,
        };
        let picture = Some(picture).filter(|picture| *picture != 0);
        // Photo IDs are far below the values of hashes, so the two do not mix.
        match picture.or_else(|| of_content.get(&content).copied()) {
            Some(picture) => picture.into(),
            None => content,
        }
    };
    let offline: Vec<_> = snapshot.folders.iter().filter(|f| f.offline).collect();
    let shots = Shots::find(photos, shown, &key);
    let mut known: Vec<(u128, u32)> = shown
        .iter()
        .map(|&row| (shots.key(row, key(row)), row))
        .filter(|(key, _)| *key != 0)
        .collect();
    known.sort_unstable();
    let mut versions = HashMap::new();
    let mut hidden = HashSet::new();
    for same in known
        .chunk_by(|a, b| a.0 == b.0)
        .filter(|same| same.len() > 1)
    {
        let mut rows: Vec<u32> = same.iter().map(|(_, row)| *row).collect();
        rows.sort_by_key(|&row| {
            let i = row as usize;
            let (width, height) = photos.whole(i);
            let pixels = width as u64 * height as u64;
            // A RAW file has a few more pixels at its edges than the JPEG of the camera,
            // but takes longer to open and has not its colors.
            let raw = photos.kinds[i][0].role() == Role::Raw;
            let pixels = if raw { pixels / 10 * 9 } else { pixels };
            (
                photos.condition[i].max(Condition::Good),
                Reverse(pixels),
                photos.taken[i] == NO_DATE,
                offline.iter().any(|f| f.id == photos.folder[i]),
                Reverse(photos.file_size[i]),
                row,
            )
        });
        hidden.extend(rows[1..].iter().copied());
        versions.insert(rows[0], rows);
    }
    let once = shown.iter().filter(|row| !hidden.contains(row));
    (once.copied().collect(), versions)
}

/// Joins the RAW file of a shot, and the one for 3D, with its picture. They do not have to
/// look alike: the picture is often an edited one in another folder.
#[derive(Default)]
struct Shots {
    /// Keys that count as another one.
    same: HashMap<u128, u128>,
    /// Rows without a key that got one.
    new: HashMap<u32, u128>,
}

impl Shots {
    fn find(photos: &Columns, shown: &[u32], key: &dyn Fn(u32) -> u128) -> Self {
        let role = |row: u32| photos.kinds[row as usize][0].role();
        let shot = |row: u32| {
            let i = row as usize;
            let known = photos.taken[i] != NO_DATE && photos.device[i] != NO_DEVICE;
            known.then_some((photos.name[i], photos.taken[i], photos.device[i]))
        };
        let others = || {
            let others = shown.iter();
            others.filter(|&&row| !matches!(role(row), Role::Picture | Role::Video))
        };
        // What the others of a shot belong to: its first picture, or else the one for 3D.
        let mut main: HashMap<_, Option<(bool, u32)>> = HashMap::new();
        main.extend(others().filter_map(|&row| Some((shot(row)?, None))));
        let mut out = Self::default();
        if main.is_empty() {
            return out;
        }
        let shows = |row: u32| !matches!(role(row), Role::Raw | Role::Video);
        for &row in shown.iter().filter(|&&row| shows(row)) {
            if let Some(main) = shot(row).and_then(|shot| main.get_mut(&shot)) {
                let this = (role(row) != Role::Picture, row);
                *main = Some(main.map_or(this, |main| main.min(this)));
            }
        }
        for &row in others() {
            let main = shot(row).and_then(|shot| main[&shot]);
            let Some((_, main)) = main.filter(|(_, main)| *main != row) else {
                continue;
            };
            let [a, b] = [row, main].map(|row| {
                let key = match key(row) {
                    // Far above the numbers of photos, and no hash is that small.
                    0 => *out.new.entry(row).or_insert(1 << 100 | row as u128),
                    key => key,
                };
                out.root(key)
            });
            if a != b {
                out.same.insert(a, b);
            }
        }
        out
    }

    fn root(&self, mut key: u128) -> u128 {
        while let Some(next) = self.same.get(&key) {
            key = *next;
        }
        key
    }

    fn key(&self, row: u32, key: u128) -> u128 {
        self.root(self.new.get(&row).copied().unwrap_or(key))
    }
}

/// Size of a file, when and with what it was taken, and its pixels.
type Looks = (u64, i64, u32, u32, u32);

/// Two files with the same looks are almost certainly the same: compressed photos hardly
/// ever have the same length, to the byte. `None` if that says nothing, because the file
/// is small, was not compressed, or has no date.
fn looks(photos: &Columns, row: usize) -> Option<Looks> {
    const LARGE: u64 = 100_000;
    let (width, height) = photos.whole(row);
    let (size, taken) = (photos.file_size[row], photos.taken[row]);
    let compressed = photos.is_video(row) || size < width as u64 * height as u64;
    let sure = size >= LARGE && compressed && taken != NO_DATE;
    sure.then_some((size, taken, photos.device[row], width, height))
}

/// Keys for [`Photos::trips`], if they are needed: the trips that the user has made, in the
/// order of their first days. Of several trips of a photo, the one with the fewest photos.
fn trip_keys(criteria: &[Criterion], snapshot: &Snapshot) -> Vec<i64> {
    if !criteria.contains(&Criterion::Trip) {
        return Vec::new();
    }
    let photos = &snapshot.photos;
    let values = snapshot.fields.values.iter();
    let mut trips: Vec<&Value> = values.filter(|value| value.trip.is_some()).collect();
    trips.sort_by_key(|value| (std::cmp::Reverse(value.photos.len()), value.id));
    let mut keys = vec![NO_KEY; photos.id.len()];
    for value in trips {
        let rows = value.photos.iter().filter_map(|id| photos.position(*id));
        let rows: Vec<usize> = rows.collect();
        let dates = rows.iter().map(|&row| photos.taken[row]);
        let first = dates.filter(|taken| *taken != NO_DATE).min();
        // Those without any date come last.
        let day = first.map_or(i32::MAX as i64 - 1, |first| first.div_euclid(86_400));
        for row in rows {
            keys[row] = day << 32 | value.id as i64;
        }
    }
    keys
}

/// Most seconds between two photos of a burst, and the fewest photos in one.
const BURST_GAP: i64 = 1;
const BURST_PHOTOS: usize = 3;

/// Leaves one photo of each burst: of the same camera, in the same size, and hardly
/// any time between them. A picked one stands for it, then the one with the most stars, and
/// else the one in the middle: which shot is the best is for the user to say. Rejected ones
/// are the last choice. Returns the bursts by that photo, and the rows of all others.
fn without_bursts(
    photos: &Columns,
    shown: &mut Vec<u32>,
    close: &[u32],
    (marks, brackets): (&HashMap<PhotoId, Mark>, &Brackets),
) -> (HashMap<PhotoId, Vec<PhotoId>>, HashSet<u32>) {
    let camera = |row: u32| {
        let i = row as usize;
        // A smaller copy of one of them is no shot.
        (photos.device[i], photos.folder[i], photos.whole(i))
    };
    let taken = |row: u32| photos.taken[row as usize];
    let mut rows: Vec<u32> = close
        .iter()
        .copied()
        .filter(|&row| taken(row) != NO_DATE && photos.device[row as usize] != NO_DEVICE)
        .filter(|&row| !photos.is_video(row as usize))
        .filter(|&row| !brackets.contains_key(&photos.id[row as usize]))
        .collect();
    let name = |row: u32| photos.name[row as usize];
    rows.sort_unstable_by_key(|&row| (camera(row), taken(row), name(row), row));
    let near = |a: &u32, b: &u32| camera(*a) == camera(*b) && taken(*b) - taken(*a) <= BURST_GAP;
    let mut out = HashMap::new();
    let mut hidden = HashSet::new();
    for burst in rows.chunk_by(near).filter(|b| b.len() >= BURST_PHOTOS) {
        let id = |row: u32| photos.id[row as usize];
        let middle = (burst.len() - 1) / 2;
        let value = |(place, &row): &(usize, &u32)| {
            let mark = marks.get(&id(row)).copied().unwrap_or_default();
            let flag = mark.picked.map_or(1, |picked| 2 * picked as u8);
            let away = place.abs_diff(middle);
            (flag, mark.stars, Reverse((away, *place)))
        };
        let Some((_, &best)) = burst.iter().enumerate().max_by_key(value) else {
            continue;
        };
        hidden.extend(burst.iter().copied().filter(|&row| row != best));
        out.insert(id(best), burst.iter().map(|&row| id(row)).collect());
    }
    brackets::hide(shown, &hidden);
    (out, hidden)
}

/// The best version of a picture may have lost its date or camera. A copy that
/// still has them tells where the picture belongs.
fn with_borrowed_facts(mut snapshot: Snapshot, versions: &HashMap<u32, Vec<u32>>) -> Snapshot {
    let photos = Arc::clone(&snapshot.photos);
    for (&best, rows) in versions {
        let best = best as usize;
        let rows = || rows.iter().map(|&row| row as usize);
        if photos.taken[best] == NO_DATE {
            let known = rows().map(|row| photos.taken[row]).find(|t| *t != NO_DATE);
            if let Some(taken) = known {
                Arc::make_mut(&mut snapshot.photos).taken[best] = taken;
            }
        }
        if photos.device[best] == NO_DEVICE {
            let known = rows()
                .map(|row| photos.device[row])
                .find(|d| *d != NO_DEVICE);
            if let Some(device) = known {
                Arc::make_mut(&mut snapshot.photos).device[best] = device;
            }
        }
        // Messengers remove it.
        if photos.location[best] == NO_LOCATION {
            let known = rows()
                .map(|row| photos.location[row])
                .find(|at| *at != NO_LOCATION);
            if let Some(at) = known {
                Arc::make_mut(&mut snapshot.photos).location[best] = at;
            }
        }
    }
    snapshot
}

impl Scene {
    /// Finds photos that take the place of a better one. `versions` is by row.
    fn add_troubles(&mut self, versions: &HashMap<u32, Vec<u32>>) {
        let photos = &self.snapshot.photos;
        let pixels = |row: usize| {
            let (width, height) = photos.whole(row);
            width as u64 * height as u64
        };
        let folders = |wanted: &dyn Fn(&Folder) -> bool| -> HashSet<FolderId> {
            let folders = self.snapshot.folders.iter();
            folders.filter(|f| wanted(f)).map(|f| f.id).collect()
        };
        let enabled = folders(&|f| f.enabled);
        let offline = folders(&|f| f.offline);
        // Largest missing file of each picture.
        let mut gone: HashMap<u64, u64> = HashMap::new();
        for row in (0..photos.len()).filter(|&row| photos.missing[row]) {
            if photos.picture[row] != 0 && enabled.contains(&photos.folder[row]) {
                let largest = gone.entry(photos.picture[row]).or_default();
                *largest = pixels(row).max(*largest);
            }
        }
        for placed in &self.layout.photos {
            let row = placed.row as usize;
            if photos.condition[row].is_bad() {
                continue;
            }
            let others = versions.get(&placed.row).map_or(&[][..], |rows| &rows[1..]);
            let others = || others.iter().map(|&row| row as usize);
            let bad = |other: usize| photos.condition[other].is_bad();
            let connected = |other: usize| !offline.contains(&photos.folder[other]);
            let larger_gone = || {
                gone.get(&photos.picture[row])
                    .is_some_and(|&n| n > pixels(row))
            };
            let trouble = if others().any(|other| bad(other) && pixels(other) >= pixels(row)) {
                Trouble::OtherDamaged
            } else if larger_gone() {
                Trouble::LargerMissing
            } else if !connected(row) && others().any(|other| connected(other) && !bad(other)) {
                Trouble::NotConnected
            } else {
                continue;
            };
            self.troubles.insert(photos.id[row], trouble);
        }
    }

    fn with_versions(mut self, versions: HashMap<u32, Vec<u32>>) -> Self {
        for (copies, placed) in self.copies.iter_mut().zip(&self.layout.photos) {
            *copies = versions.get(&placed.row).map_or(1, |rows| {
                let rows = rows.iter().map(|&row| row as usize);
                self.snapshot.photos.duplicates(rows)
            });
        }
        let id = |row: u32| self.snapshot.photos.id[row as usize];
        self.versions = versions
            .into_iter()
            .map(|(best, rows)| (id(best), rows.into_iter().map(id).collect()))
            .collect();
        self
    }
}

fn assemble(
    facts: Facts,
    criteria: Vec<Criterion>,
    layout: Arc<Layout>,
    base: Option<(Arc<Vec<BasePhoto>>, Arc<Near>)>,
    duplicates: Option<&[DuplicateSet]>,
    title: &str,
    (epoch, timeline): (u32, Option<&Timeline>),
) -> Scene {
    let snapshot = facts.snapshot.clone();
    let photos = Arc::clone(&snapshot.photos);
    let labels = layout
        .groups
        .iter()
        .map(|group| match group.depth.checked_sub(1) {
            None if duplicates.is_some() => "Duplicates".into(),
            Some(_) if duplicates.is_some() => {
                let exact = duplicates.is_some_and(|sets| sets[group.key as usize].exact);
                let kind = if exact { "Identical" } else { "Converted" };
                kind.into()
            }
            None => title.into(),
            Some(level) => {
                let own = label(facts, criteria[level as usize], group.key);
                match (
                    criteria[level as usize],
                    outer_name(facts, &layout, &criteria, group),
                ) {
                    // Such as "Magfest 2023".
                    (Criterion::Year, Some(outer)) if group.key != NO_KEY => {
                        format!("{outer} {own}")
                    }
                    _ => own,
                }
            }
        })
        .collect();
    let new = || {
        /// Photos that one thread makes at a time.
        const AT_ONCE: usize = 1 << 13;
        let leaves = (0..layout.groups.len()).filter(|&i| layout.is_leaf(i as u32));
        let parts = leaves.flat_map(|i| {
            let Range { start, end } = layout.groups[i].photos;
            let starts = (start as usize..end as usize).step_by(AT_ONCE);
            starts.map(move |from| (i, from..(from + AT_ONCE).min(end as usize)))
        });
        let parts: Vec<(usize, Range<usize>)> = parts.collect();
        // Few are done before other threads have begun.
        let many = layout.photos.len() > 4 * AT_ONCE;
        let crew = Crew::take(2).filter(|_| many);
        let threads = crew.as_ref().map_or(1, Crew::threads);
        let parts = each(threads, &parts, |(i, part)| {
            let of = part.clone().map(|photo| {
                let i = *i;
                let (group, placed) = (&layout.groups[i], &layout.photos[photo]);
                let row = placed.row as usize;
                let (w, h) = (photos.width[row].max(1), photos.height[row].max(1));
                // In a grid, all photos are equally long.
                let diagonal = match layout.is_grid() {
                    true => w.max(h) as f32 / GRID_PHOTO as f32,
                    false => (w as f32).hypot(h as f32),
                };
                let (tiny_w, tiny_h) = ThumbSize::MIN.fit(w, h);
                let month = timeline.map_or(0, |all| all.number(photos.taken[row]));
                BasePhoto {
                    x: (placed.x as f64 - group.x) as f32,
                    y: (placed.y as f64 - group.y) as f32,
                    width: w as f32 / diagonal,
                    height: h as f32 / diagonal,
                    slot: placed.row,
                    tiny_size: tiny_w | tiny_h << 8 | month << 22,
                    group: i as u32,
                    seed: memories_cluster::seed(photos.id[row]),
                }
            });
            of.collect::<Vec<_>>()
        });
        parts.concat()
    };
    let (base, near) = base.unwrap_or_else(|| {
        let base: Vec<BasePhoto> = new();
        let near = Near::of(&layout, &base);
        (Arc::new(base), Arc::new(near))
    });

    let rows = layout.photos.iter().map(|placed| placed.row as usize);
    let damaged = rows.filter(|&row| photos.condition[row].is_bad());
    let troubles = damaged.map(|row| (photos.id[row], Trouble::Damaged));
    Scene {
        troubles: troubles.collect(),
        copies: vec![1; layout.photos.len()],
        versions: HashMap::new(),
        timeline: Timeline::default(),
        later: Arc::default(),
        marks: Default::default(),
        grouped: Default::default(),
        colored: Default::default(),
        snapshot,
        criteria,
        spacing: 100,
        layout,
        arranged: 0,
        labels,
        base,
        number: 0,
        changed: None,
        near,
        glowing: Default::default(),
        places: Default::default(),
        words: Default::default(),
        searches: Default::default(),
        spots: Default::default(),
        search: String::new(),
        hints: Vec::new(),
        partly: false,
        bursts: HashMap::new(),
        brackets: HashMap::new(),
        live: Default::default(),
        numbers: Numbers::default(),
        duplicates: duplicates.is_some(),
        epoch,
        today: 0,
        made: None,
    }
}

/// One group per set. Positions are not saved, because sets come and go.
fn duplicate_layout(
    photos: Photos,
    shown: &[u32],
    sets: &[DuplicateSet],
    style: (f64, Option<Shape>),
) -> Layout {
    let mut set_of = vec![u32::MAX; photos.id.len()];
    for (i, set) in sets.iter().enumerate() {
        for photo in &set.photos {
            if let Ok(row) = photos.id.binary_search(photo) {
                set_of[row] = i as u32;
            }
        }
    }
    // Hidden folders can leave a single one, which is no duplicate then.
    let mut counts = vec![0u32; sets.len() + 1];
    let count_at = |row: u32| (set_of[row as usize] as usize).min(sets.len());
    shown.iter().for_each(|&row| counts[count_at(row)] += 1);
    let rows: Vec<u32> = shown
        .iter()
        .copied()
        .filter(|&row| count_at(row) < sets.len() && counts[count_at(row)] > 1)
        .collect();
    // Grouping by device does what is needed, with sets in place of devices.
    let photos = Photos {
        device: &set_of,
        ..photos
    };
    passing(photos, &rows, &[Criterion::Device], style)
}

/// The way to a directory from its folder of the library, whose own name stands for the
/// photos directly in it. With several folders of the library, it comes before the way.
fn folder_label(snapshot: &Snapshot, key: i64) -> Option<String> {
    let (folder, directory) = match snapshot.photos.directories.get(key) {
        Some((folder, directory)) => (folder.0, directory),
        // A group of before, which was all of a folder of the library.
        None => (u32::try_from(key).ok()?, ""),
    };
    let root = snapshot.folders.iter().find(|root| root.id.0 == folder)?;
    let name = match root.path.file_name() {
        Some(name) => name.to_string_lossy().into_owned(),
        None => root.path.display().to_string(),
    };
    Some(match directory {
        "" => name,
        directory if snapshot.folders.len() > 1 => format!("{name}/{directory}"),
        directory => directory.to_owned(),
    })
}

/// The name of the group of the user directly around another one.
fn outer_name(
    facts: Facts,
    layout: &Layout,
    criteria: &[Criterion],
    group: &memories_cluster::Group,
) -> Option<String> {
    let mut next = layout.groups.get(group.parent as usize);
    while let Some(outer) = next.filter(|outer| outer.depth > 0) {
        let criterion = criteria[outer.depth as usize - 1];
        let nested = matches!(criterion, Criterion::Inner(..)) && outer.key == NO_KEY;
        if !nested {
            let own = matches!(criterion, Criterion::Field(_) | Criterion::Inner(..));
            return (own && outer.key != NO_KEY).then(|| label(facts, criterion, outer.key));
        }
        next = layout.groups.get(outer.parent as usize);
    }
    None
}

/// Such as `Import 12, 2026-12-26 14:05`.
pub fn import_label(import: &memories_catalog::Import) -> String {
    format!(
        "Import {}, {}",
        import.id,
        crate::clock::time_text(import.at)
    )
}

fn label(facts: Facts, criterion: Criterion, key: i64) -> String {
    let snapshot = facts.snapshot;
    let name = match criterion {
        Criterion::Trip if key != NO_KEY => {
            let value = snapshot.fields.value(key as u32);
            value.map(|value| value.name.clone())
        }
        Criterion::Import => {
            let mut known = snapshot.imports.iter();
            let known = known.rfind(|import| import.id as i64 == key);
            known.map(import_label)
        }
        Criterion::Field(_) | Criterion::Inner(..) => {
            let value = u32::try_from(key)
                .ok()
                .and_then(|id| snapshot.fields.value(id));
            value.map(|value| value.name.clone())
        }
        // A name of the user, see `named_devices`.
        Criterion::Device if key != NO_KEY && key as u32 >= NAMED => {
            let value = snapshot.fields.value(key as u32 & !NAMED);
            value.map(|value| value.name.clone())
        }
        Criterion::Device => snapshot.device_name(key as u32).map(str::to_owned),
        Criterion::Folder => folder_label(snapshot, key),
        Criterion::Location(_) => memories_places::name(key).map(str::to_owned),
        _ => criterion.date_label(key),
    };
    name.unwrap_or_else(|| {
        match criterion {
            Criterion::Device => "Unknown camera",
            Criterion::Folder => "Unknown folder",
            Criterion::Location(_) => "Unknown place",
            Criterion::Trip => "Not on a trip",
            Criterion::Inner(..) => "Others",
            Criterion::Import => "Before imports were counted",
            Criterion::Field(id) => {
                let field = snapshot.fields.field(id).map(|f| f.shown().to_lowercase());
                return format!("No {}", field.unwrap_or_default());
            }
            _ => "Unknown date",
        }
        .into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The quick look at first must not lose any series or burst.
    #[test]
    fn close_photos_are_all_that_can_be_together() {
        let mut random = memories_testkit::Rng(7);
        for round in 0..60 {
            let count = 40 + random.below(200) as usize;
            // Few seconds for many photos, or many.
            let span = [30, 300, 3000][round % 3];
            let mut pick = |n: u64| random.below(n);
            let kind = [Kind::of("a.jpg"), Default::default()];
            let photos = Columns {
                created: Default::default(),
                directory: Default::default(),
                directories: Default::default(),
                id: (1..=count as u64).map(PhotoId).collect(),
                folder: (0..count).map(|_| FolderId(1 + pick(2) as u32)).collect(),
                taken: (0..count)
                    .map(|_| match pick(20) {
                        0 => NO_DATE,
                        _ => 1_700_000_000 + pick(span) as i64,
                    })
                    .collect(),
                device: (0..count)
                    .map(|_| [NO_DEVICE, 1, 2, 2][pick(4) as usize])
                    .collect(),
                width: vec![600; count].into(),
                height: (0..count)
                    .map(|_| [400, 400, 300][pick(3) as usize])
                    .collect(),
                kinds: vec![kind; count].into(),
                name: (0..count).map(|_| pick(50) as _).collect(),
                shot: (0..count)
                    .map(|_| memories_core::Shot {
                        time: [1000, 4000, 16_000, 5_000_000, 30_000_000][pick(5) as usize],
                        bias: [-200, 0, 200][pick(3) as usize],
                        bracket: pick(2) == 0,
                        aperture: 800,
                        iso: 100,
                        focal: 240,
                    })
                    .collect(),
                ..Default::default()
            };
            let all: Vec<u32> = (0..count as u32).filter(|_| pick(9) > 0).collect();
            let find = |mut close: Vec<u32>| {
                let (mut shown, marks) = (all.clone(), HashMap::new());
                let (series, hidden) = without_brackets(&photos, &mut shown, &close, &marks);
                brackets::hide(&mut close, &hidden);
                let bursts = without_bursts(&photos, &mut shown, &close, (&marks, &series));
                (series, hidden, bursts, shown)
            };
            let close = brackets::close_ones(&photos, &all, BURST_GAP);
            assert!(span < 3000 || close.len() < all.len());
            let found = find(close);
            assert!(find(all.clone()) == found, "round {round}");
            // A search needs only those of all photos that it has found.
            let every: Vec<u32> = (0..count as u32).collect();
            let mut close = brackets::close_ones(&photos, &every, BURST_GAP);
            close.retain(|row| all.contains(row));
            assert!(find(close) == found, "round {round}");
        }
    }
    use memories_catalog::{shot_name, Kind};
    use memories_testkit::Rng;

    /// A keyword changes nothing of what takes long. A file, a hidden folder or a star does.
    #[test]
    fn copies_and_series_are_used_again_only_while_nothing_of_them_changes() {
        let mut snapshot = library(300);
        snapshot.folders = Arc::new(vec![Folder {
            id: FolderId(1),
            path: "photos".into(),
            enabled: true,
            offline: false,
            only: None,
            volume: None,
        }]);
        let marks = Arc::new(HashMap::new());
        let make = |snapshot: Snapshot, marks: &Arc<_>, bursts, last: Option<&Scene>| {
            let (_, copies) = Copies::of(snapshot, true, last);
            let once = copies.once.clone();
            let series = Series::of(&copies, once, marks, (bursts, false), &[last]);
            let found = 0;
            Scene {
                made: Some(Arc::new(Made {
                    copies,
                    series,
                    found,
                })),
                ..Default::default()
            }
        };
        let first = make(snapshot.clone(), &marks, true, None);
        let again = |scene: &Scene| {
            let (new, old) = (scene.made.as_ref().unwrap(), first.made.as_ref().unwrap());
            (
                Arc::ptr_eq(&new.copies, &old.copies),
                Arc::ptr_eq(&new.series, &old.series),
            )
        };
        let same = make(snapshot.clone(), &marks, true, Some(&first));
        assert_eq!(again(&same), (true, true));
        let no_bursts = make(snapshot.clone(), &marks, false, Some(&first));
        assert_eq!(again(&no_bursts), (true, false));
        let mark = Mark {
            stars: 3,
            ..Mark::default()
        };
        let starred = Arc::new(HashMap::from([(PhotoId(5), mark)]));
        let marked = make(snapshot.clone(), &starred, true, Some(&first));
        assert_eq!(again(&marked), (true, false));
        let mut changed = snapshot.clone();
        Arc::make_mut(&mut changed.photos).missing.set(0, true);
        let changed = make(changed, &marks, true, Some(&first));
        assert_eq!(again(&changed), (false, false));
        let made = changed.made.as_ref().unwrap();
        assert_eq!(made.copies.shown.len(), 299);
    }

    fn library(count: usize) -> Snapshot {
        let mut rng = Rng(2);
        let photos = Columns {
            created: Default::default(),
            directory: Default::default(),
            directories: Default::default(),
            id: (1..=count as u64).map(PhotoId).collect(),
            folder: vec![FolderId(1); count].into(),
            taken: vec![5; count].into(),
            device: vec![1; count].into(),
            location: vec![NO_LOCATION; count].into(),
            width: vec![6000; count].into(),
            height: vec![4000; count].into(),
            source_key: vec![0; count].into(),
            content: (0..count)
                .map(|_| (rng.next_u64() as u128) << 64 | 1)
                .collect(),
            file_size: vec![1000; count].into(),
            raw_size: vec![0; count].into(),
            duration: vec![0; count].into(),
            kinds: vec![Default::default(); count].into(),
            name: vec![0; count].into(),
            fingerprint: vec![0; count].into(),
            picture: vec![0; count].into(),
            condition: vec![Condition::Unknown; count].into(),
            missing: vec![false; count].into(),
            edited: Default::default(),
            facts: Default::default(),
            pairs: Default::default(),
            import: vec![0; count].into(),
            shot: vec![Default::default(); count].into(),
            lens: vec![0; count].into(),
            notes: Default::default(),
            faces: Default::default(),
            captions: Default::default(),
            origins: Default::default(),
            guessed: Default::default(),
        };
        Snapshot {
            photos: Arc::new(photos),
            ..Default::default()
        }
    }

    #[test]
    fn chooses_the_best_version() {
        let mut snapshot = library(7);
        let photos = Arc::make_mut(&mut snapshot.photos);
        photos.picture = vec![1, 1, 1, 0, 0, 1, 0].into();
        photos.width = vec![3000, 6000, 6000, 100, 100, 6000, 100].into();
        photos.taken[1] = NO_DATE;
        photos.file_size[5] = 2000;
        // Row 6 is identical to row 0, but came after the last search.
        photos.content[6] = photos.content[0];
        let (once, versions) = without_copies(&snapshot, &[0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(once, [3, 4, 5]);
        // Largest file of the dated ones, then the undated one, then smaller ones.
        assert_eq!(versions[&5], [5, 2, 1, 0, 6]);
        // Damaged files are the last choice, but better than unreadable ones.
        let mut worse = snapshot.clone();
        let photos = Arc::make_mut(&mut worse.photos);
        photos.condition[5] = Condition::Unreadable;
        photos.condition[2] = Condition::Damaged;
        photos.condition[1] = Condition::Good;
        let (_, versions) = without_copies(&worse, &[0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(versions[&1], [1, 0, 6, 2, 5]);
        // Hidden ones do not count.
        let (once, versions) = without_copies(&snapshot, &[0, 3]);
        assert_eq!((once, versions.len()), (vec![0, 3], 0));
    }

    #[test]
    fn files_of_a_shot_are_one_photo_wherever_they_are() {
        let mut snapshot = library(7);
        let photos = Arc::make_mut(&mut snapshot.photos);
        let paths = [
            "raw/DSC_1.NEF",
            "edited/dsc_1.jpg",
            "backup/DSC_1.NEF",
            // Another shot with the same name, and one with another name.
            "old/DSC_1.jpg",
            "raw/DSC_2.NEF",
            "3d/HNI_3.MPO",
            "3d/HNI_3.JPG",
        ];
        photos.name = paths.map(shot_name).to_vec().into();
        photos.kinds = paths
            .map(|path| [Kind::of(path), Kind::default()])
            .to_vec()
            .into();
        photos.taken[3] = 99;
        // The backup is identical, and the picture was not read yet.
        photos.content[2] = photos.content[0];
        photos.content[1] = 0;
        let all: Vec<u32> = (0..7).collect();
        let (once, versions) = without_copies(&snapshot, &all);
        assert_eq!(once, [1, 3, 4, 5]);
        assert_eq!(versions[&1], [1, 0, 2]);
        assert_eq!(versions[&5], [5, 6]);
        let numbers = Numbers::count(&snapshot.photos, &once, &versions, &HashMap::new());
        assert_eq!((numbers.photos, numbers.copies), (4, 1));
    }

    #[test]
    fn a_raw_file_or_one_for_3d_is_no_duplicate() {
        let mut snapshot = library(4);
        let photos = Arc::make_mut(&mut snapshot.photos);
        photos.picture = vec![1; 4].into();
        let kind = |name| [Kind::of(name), Kind::default()];
        photos.kinds = vec![kind("a.jpg"), kind("a.arw"), kind("a.mpo"), kind("a.heic")].into();
        photos.width[1] = 6048;
        let photos = photos.clone();
        assert_eq!(photos.duplicates([0, 1, 2].into_iter()), 1);
        assert_eq!(photos.duplicates([0, 1, 2, 3].into_iter()), 2);
        let set = |rows: &[usize]| DuplicateSet {
            photos: rows.iter().map(|row| photos.id[*row]).collect(),
            exact: false,
        };
        assert_eq!(set(&[0, 1, 2]).present(&photos), None);
        assert!(set(&[0, 1, 3]).present(&photos).is_some());
        // The RAW file has more pixels, but only because of its edges.
        let (once, versions) = without_copies(&snapshot, &[0, 1]);
        assert_eq!((once, &versions[&0][..]), (vec![0], &[0, 1][..]));
        let numbers = Numbers::count(&photos, &[0], &versions, &HashMap::new());
        assert_eq!((numbers.photos, numbers.copies), (1, 0));
        assert_eq!((numbers.size, numbers.copies_size), (2000, 0));
    }

    #[test]
    fn a_copy_tells_where_the_best_version_was_taken() {
        let mut snapshot = library(3);
        let at = [52_000_000, 13_000_000];
        Arc::make_mut(&mut snapshot.photos).location = vec![NO_LOCATION, at, [1, 1]].into();
        let versions = HashMap::from([(0, vec![0, 1])]);
        let new = with_borrowed_facts(snapshot, &versions);
        assert_eq!(new.photos.location, [at, at, [1, 1]]);
    }

    /// Run with: cargo test --release -p memories-engine -- --ignored --nocapture
    #[test]
    #[ignore = "measurement"]
    fn measure_a_million_photos() {
        let mut snapshot = library(1_000_000);
        let photos = Arc::make_mut(&mut snapshot.photos);
        for i in 0..100_000 {
            photos.picture[i] = (i as u64 / 2) * 2 + 1;
        }
        let shown: Vec<u32> = (0..1_000_000).collect();
        let start = std::time::Instant::now();
        let (once, versions) = without_copies(&snapshot, &shown);
        println!("choosing versions: {:?}", start.elapsed());
        assert_eq!((once.len(), versions.len()), (950_000, 50_000));
    }
}
