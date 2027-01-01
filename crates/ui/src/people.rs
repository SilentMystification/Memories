//! Shows who is in the photos: people with a name, faces that are alike and nobody has named,
//! and guesses that the user confirms or denies. Nothing is decided without the user.

use crate::appear::Fade;
use crate::counted::counted;
use crate::frame::{fades, Fades, Page, Pictures, GAP, NARROWEST, OPENING, PADDING};
use crate::icons::Icon;
use crate::photos::Place;
use crate::theme::alpha;
use crate::widgets::{Id, Widgets, TARGET};
use crate::Rect;
use memories_engine::{
    year, AboutFaces, Face, FaceModelNews, People, PeopleGuess, PhotoId, Scene, NO_DATE,
    PEOPLE_FIELD,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

pub const CLOSE: Id = crate::widgets::Id(5003);
pub const BACK: Id = crate::widgets::Id(1901);
/// The two lists between which one can change.
pub const FIRST_TAB: Id = crate::widgets::Id(1902);
pub const SECOND_TAB: Id = crate::widgets::Id(1903);
const PAGE_BACK: Id = crate::widgets::Id(1904);
const PAGE_NEXT: Id = crate::widgets::Id(1905);
pub const NAME: Id = crate::widgets::Id(1906);
pub const YES: Id = crate::widgets::Id(1907);
pub const NO: Id = crate::widgets::Id(1908);
pub const IGNORE: Id = crate::widgets::Id(1909);
pub const LEAVE_OUT: Id = crate::widgets::Id(1910);
pub const NONE: Id = crate::widgets::Id(1911);
pub const PHOTOS: Id = crate::widgets::Id(1912);
pub const RENAME: Id = crate::widgets::Id(1913);
pub const SAME: Id = crate::widgets::Id(1914);
pub const MERGES: Id = crate::widgets::Id(1915);
/// The person in each year.
pub const YEARS: Id = crate::widgets::Id(1917);
pub const FETCH: Id = crate::widgets::Id(1916);
/// One for each picture that is visible.
pub const TILES: Id = crate::widgets::Id(2000);
const MOST_TILES: usize = 60;

/// Logical pixels.
const TILE: f32 = 116.0;
const LINES: f32 = 44.0;
const WIDEST: f32 = 300.0;
/// How much more than the face is shown.
const AROUND: f32 = 1.5;
/// All of a side of a photo, see [`memories_engine::FoundFace`].
const WHOLE: f32 = 65_535.0;

/// Whose faces are looked at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Who {
    Person(u32),
    /// Nobody has named them. They stay the same while the user looks at them.
    Unknown,
    /// All faces in one photo.
    Photo(PhotoId),
}

/// What the user does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Close,
    /// To everyone, or closes it.
    Back,
    Tab(bool),
    Page(bool),
    /// The picture with this number, on all pages.
    Tile(usize),
    ChooseNone,
    /// Asks for a name for the chosen faces, or for all.
    Name,
    /// Those that are chosen, or all on this page, are this person.
    Yes,
    /// Those that are chosen are not.
    No,
    Ignore,
    /// Not with the others, but nothing is said about them.
    LeaveOut,
    Photos,
    Rename,
    /// One tile for each year.
    Years,
    /// Two people are one.
    Same,
    Merges,
    /// Downloads the model, or stops that.
    Fetch,
}

/// What the window does then.
#[derive(Clone, Debug, PartialEq)]
pub enum Order {
    Tell(Vec<u32>, AboutFaces),
    AskName(Vec<u32>),
    Fetch,
    Search(String),
    Rename(u32),
    Same(u32),
    Merges(u32),
}

/// A person or a group, with one of the faces.
struct Card {
    who: Who,
    faces: Vec<u32>,
    name: String,
    note: String,
}

pub struct PeopleView {
    guess: Arc<PeopleGuess>,
    /// `None` for everyone.
    who: Option<Who>,
    /// It was opened for that only.
    only: bool,
    /// The second list: of everyone, those without a name; of a person, the guesses.
    second: bool,
    named: Vec<Card>,
    unnamed: Vec<Card>,
    /// Of the person that is shown: confirmed ones, and guesses.
    known: Vec<u32>,
    maybe: Vec<u32>,
    /// Of the person that is shown, one for each year in which there are photos, and whether
    /// they are shown.
    years: Vec<Card>,
    by_year: bool,
    /// Of an unknown group or a photo.
    faces: Vec<u32>,
    chosen: BTreeSet<u32>,
    names: HashMap<u32, String>,
    first: usize,
    fitting: usize,
    pub places: Vec<Place>,
    fade: Fade,
    pictures: Pictures,
    /// Whether the model that finds them is there, and its size in bytes.
    pub model: Option<FaceModelNews>,
    pub model_size: u64,
}

/// How the search finds a person.
fn search_for(name: &str) -> String {
    let name = name.replace('"', "");
    match name.contains(char::is_whitespace) {
        true => format!("person:\"{name}\""),
        false => format!("person:{name}"),
    }
}

/// The square around a face in a photo of this size, as parts of its sides. It is moved
/// rather than cut at the edges.
fn square(rect: [u16; 4], (width, height): (u32, u32)) -> [u16; 4] {
    let [x, y, w, h] = rect.map(|part| part as f32 / WHOLE);
    let (width, height) = (width.max(1) as f32, height.max(1) as f32);
    let side = (w * width).max(h * height) * AROUND;
    let side = side.min(width).min(height).max(1.0);
    let place = |at: f32, size: f32, whole: f32| {
        let start = ((at + size / 2.0) * whole - side / 2.0).clamp(0.0, whole - side);
        [start / whole, (start + side) / whole]
    };
    let ([left, right], [top, bottom]) = (place(x, w, width), place(y, h, height));
    [left, top, right, bottom].map(|part| (part * WHOLE).round() as u16)
}

/// Where a face is in its photo.
fn place(scene: &Scene, face: &Face, rect: Rect) -> Option<Place> {
    let photos = &scene.snapshot.photos;
    let row = photos.position(face.photo)?;
    let edited = photos.edited.get(&face.photo);
    let pixels = edited.map_or((photos.width[row], photos.height[row]), |own| own.whole);
    Some(Place {
        photo: face.photo,
        pixels,
        rect,
        part: Some(square(face.found.rect, pixels)),
    })
}

/// The faces that are known in a photo, by their place from left to right.
pub fn faces_in(scene: &Scene, photo: PhotoId) -> Vec<u32> {
    let faces = scene.snapshot.photos.faces.iter();
    let own = faces.filter(|(_, face)| face.photo == photo && !face.told.ignored);
    let mut own: Vec<(u16, u32)> = own.map(|(id, face)| (face.found.rect[0], *id)).collect();
    own.sort_unstable();
    own.into_iter().map(|(_, id)| id).collect()
}

/// The photos of a person by year, from the first one on, each with the clearest confirmed face.
fn years(scene: &Scene, person: u32, known: &[u32]) -> Vec<Card> {
    let photos = &scene.snapshot.photos;
    let year_of = |photo: PhotoId| {
        let taken = photos.taken[photos.position(photo)?];
        (taken != NO_DATE).then(|| year(taken))
    };
    let mut all: BTreeMap<i64, (usize, Vec<(u64, u32)>)> = BTreeMap::new();
    let value = scene.snapshot.fields.value(person);
    for photo in value.iter().flat_map(|value| value.photos.iter()) {
        if let Some(year) = year_of(*photo) {
            all.entry(year).or_default().0 += 1;
        }
    }
    for id in known {
        let Some(face) = photos.faces.get(id) else {
            continue;
        };
        let own = year_of(face.photo).and_then(|year| all.get_mut(&year));
        if let (Some(own), Some(row)) = (own, photos.position(face.photo)) {
            let [_, _, w, h] = face.found.rect.map(u64::from);
            let size = (w * photos.width[row] as u64).min(h * photos.height[row] as u64);
            own.1.push((size * face.found.sure as u64, *id));
        }
    }
    let card = |(year, (count, mut faces)): (i64, (usize, Vec<(u64, u32)>))| {
        faces.sort_unstable_by(|a, b| b.cmp(a));
        Card {
            who: Who::Person(person),
            faces: faces.into_iter().map(|(_, id)| id).collect(),
            name: year.to_string(),
            note: counted(count, "photo"),
        }
    };
    all.into_iter().map(card).collect()
}

fades!(PeopleView);

impl PeopleView {
    /// Everyone, or the faces of one photo.
    pub fn new(scene: &Scene, guess: Arc<PeopleGuess>, photo: Option<PhotoId>) -> Self {
        let mut out = Self {
            guess,
            who: photo.map(Who::Photo),
            only: photo.is_some(),
            second: false,
            named: Vec::new(),
            unnamed: Vec::new(),
            known: Vec::new(),
            maybe: Vec::new(),
            years: Vec::new(),
            by_year: false,
            faces: Vec::new(),
            chosen: BTreeSet::new(),
            names: HashMap::new(),
            first: 0,
            fitting: 1,
            places: Vec::new(),
            fade: Fade::new(OPENING),
            pictures: Pictures::default(),
            model: None,
            model_size: 0,
        };
        out.renew(scene);
        out.second = photo.is_none() && out.named.is_empty();
        out
    }

    pub fn guessed(&mut self, guess: Arc<PeopleGuess>, scene: &Scene) {
        self.guess = guess;
        self.renew(scene);
    }

    /// The library or the guesses have changed. Guesses can be older than what the user has
    /// said since.
    pub fn renew(&mut self, scene: &Scene) {
        let snapshot = &scene.snapshot;
        let (all, fields) = (&snapshot.photos.faces, &snapshot.fields);
        let people = People::new(fields);
        let open = |id: &u32| {
            let face = all.get(id)?;
            (!face.told.ignored && people.of(face).is_none()).then_some(face)
        };
        let mut confirmed: HashMap<u32, Vec<u32>> = HashMap::new();
        for (id, face) in all.iter().filter(|(_, face)| !face.told.ignored) {
            if let Some(person) = people.of(face) {
                confirmed.entry(person).or_default().push(*id);
            }
        }
        let maybe = |person: u32| -> Vec<u32> {
            // Two that have become one since both have guesses.
            let own = self.guess.guesses.maybe.iter();
            let own = own.filter(|(id, _)| people.now(**id) == Some(person));
            let own = own.flat_map(|(_, faces)| faces.iter().map(|(face, _)| *face));
            own.filter(|id| open(id).is_some_and(|face| !people.is_not(face, person)))
                .collect()
        };
        self.named.clear();
        self.names.clear();
        let field = fields
            .fields
            .iter()
            .find(|field| field.name == PEOPLE_FIELD);
        for value in field.map_or(Vec::new(), |field| fields.values_of(field.id)) {
            self.names.insert(value.id, value.name.clone());
            let (known, maybe) = (confirmed.remove(&value.id), maybe(value.id));
            let mut faces = known.unwrap_or_default();
            let count = counted(value.photos.len(), "photo");
            let note = match maybe.len() {
                0 => count,
                more => format!("{count}  ·  {more} to check"),
            };
            if faces.is_empty() {
                faces = maybe;
            }
            self.named.push(Card {
                who: Who::Person(value.id),
                faces,
                name: value.name.clone(),
                note,
            });
        }
        self.named
            .sort_by_cached_key(|card| card.name.to_lowercase());
        self.unnamed.clear();
        for group in &self.guess.guesses.unknown {
            let faces: Vec<u32> = group
                .iter()
                .copied()
                .filter(|id| open(id).is_some())
                .collect();
            if !faces.is_empty() {
                self.unnamed.push(Card {
                    who: Who::Unknown,
                    name: "Who is this?".into(),
                    note: counted(faces.len(), "face"),
                    faces,
                });
            }
        }
        match self.who {
            Some(Who::Person(person)) => match people.now(person) {
                Some(person) => {
                    self.who = Some(Who::Person(person));
                    self.maybe = maybe(person);
                    self.known = all
                        .iter()
                        .filter(|(_, face)| people.of(face) == Some(person))
                        .map(|(id, _)| *id)
                        .collect();
                    self.years = years(scene, person, &self.known);
                    self.by_year &= self.years.len() > 1;
                    // All of them are checked.
                    self.second &= !self.maybe.is_empty();
                }
                None => self.leave(false),
            },
            Some(Who::Unknown) => {
                self.faces.retain(|id| open(id).is_some());
                if self.faces.is_empty() {
                    self.leave(true);
                }
            }
            Some(Who::Photo(photo)) => self.faces = faces_in(scene, photo),
            None => {}
        }
        let there: BTreeSet<u32> = self.shown().iter().copied().collect();
        self.chosen.retain(|face| there.contains(face));
    }

    /// Back to everyone.
    fn leave(&mut self, second: bool) {
        (self.who, self.second, self.first) = (None, second, 0);
        self.by_year = false;
        self.years.clear();
        self.chosen.clear();
        self.faces.clear();
    }

    fn cards(&self) -> &[Card] {
        match self.second {
            _ if self.by_year => &self.years,
            true => &self.unnamed,
            false => &self.named,
        }
    }

    /// The faces that can be chosen now.
    fn shown(&self) -> &[u32] {
        match (self.who, self.second) {
            (None, _) => &[],
            _ if self.by_year => &[],
            (Some(Who::Person(_)), true) => &self.maybe,
            (Some(Who::Person(_)), false) => &self.known,
            (Some(_), _) => &self.faces,
        }
    }

    /// Whose faces the tiles show. `None` if they are cards, which lead to something.
    fn whose(&self) -> Option<Who> {
        self.who.filter(|_| !self.by_year)
    }

    fn count(&self) -> usize {
        match self.whose() {
            None => self.cards().len(),
            Some(_) => self.shown().len(),
        }
    }

    pub fn pictures(&self) -> f32 {
        self.pictures.shown()
    }

    /// Returns whether it is still moving.
    pub fn update(&mut self, seconds: f64) -> bool {
        let moving = self.fade.update(seconds);
        self.pictures.update(self.covers(), seconds) || moving
    }

    fn page(&self) -> std::ops::Range<usize> {
        let count = self.count();
        let first = self.first.min(count);
        first..count.min(first + self.fitting)
    }

    pub fn act(&mut self, act: Act, scene: &Scene) -> Option<Order> {
        let person = match self.who {
            Some(Who::Person(person)) => Some(person),
            _ => None,
        };
        let chosen: Vec<u32> = self.chosen.iter().copied().collect();
        let name = |id: u32| self.names.get(&id).cloned();
        match act {
            Act::Close => self.close(),
            Act::Fetch => return Some(Order::Fetch),
            Act::Back if self.who.is_none() || self.only => self.close(),
            Act::Back if self.by_year => (self.by_year, self.first) = (false, 0),
            Act::Back => {
                let unknown = self.who == Some(Who::Unknown);
                self.leave(unknown);
            }
            Act::Tab(_) if self.by_year => {}
            Act::Tab(second) => {
                (self.second, self.first) = (second, 0);
                self.chosen.clear();
            }
            Act::Page(next) => {
                let first = match next {
                    true => self.first + self.fitting,
                    false => self.first.saturating_sub(self.fitting),
                };
                if first < self.count() {
                    self.first = first;
                }
            }
            Act::Tile(index) if self.by_year => {
                let year = &self.years.get(index)?.name;
                let text = format!("{} year:{year}", search_for(&name(person?)?));
                self.close();
                return Some(Order::Search(text));
            }
            Act::Years => {
                (self.by_year, self.first) = (true, 0);
                self.chosen.clear();
            }
            Act::Tile(index) if self.who.is_none() => {
                let card = self.cards().get(index)?;
                let (who, faces) = (card.who, card.faces.clone());
                (self.who, self.faces, self.first) = (Some(who), faces, 0);
                self.second = false;
                self.renew(scene);
                // That is what one wants to see first.
                self.second = !self.maybe.is_empty() && matches!(who, Who::Person(_));
            }
            Act::Tile(index) => {
                let face = *self.shown().get(index)?;
                if !self.chosen.remove(&face) {
                    self.chosen.insert(face);
                }
            }
            Act::ChooseNone => self.chosen.clear(),
            Act::LeaveOut => {
                let out = std::mem::take(&mut self.chosen);
                self.faces.retain(|face| !out.contains(face));
                if self.faces.is_empty() {
                    self.leave(true);
                }
            }
            Act::Name => {
                let faces = match chosen.is_empty() {
                    true => self.shown().to_vec(),
                    false => chosen,
                };
                return (!faces.is_empty()).then_some(Order::AskName(faces));
            }
            Act::Yes => {
                let faces = match chosen.is_empty() {
                    true => self.shown()[self.page()].to_vec(),
                    false => chosen,
                };
                self.chosen.clear();
                return Some(Order::Tell(faces, AboutFaces::Are(name(person?)?)));
            }
            Act::No => {
                self.chosen.clear();
                return Some(Order::Tell(chosen, AboutFaces::AreNot(person?)));
            }
            Act::Ignore => {
                let faces = match chosen.is_empty() {
                    true => self.shown().to_vec(),
                    false => chosen,
                };
                self.chosen.clear();
                return Some(Order::Tell(faces, AboutFaces::Ignore));
            }
            Act::Photos => {
                let text = search_for(&name(person?)?);
                self.close();
                return Some(Order::Search(text));
            }
            Act::Rename => return Some(Order::Rename(person?)),
            Act::Same => return Some(Order::Same(person?)),
            Act::Merges => {
                self.close();
                return Some(Order::Merges(person?));
            }
        }
        None
    }

    fn title(&self, scene: &Scene) -> (String, String) {
        let looked = match self.guess.looked {
            0 => "No photos are looked through yet".into(),
            1 => "1 photo is looked through".into(),
            count => format!("{count} photos are looked through"),
        };
        match self.who {
            None => ("People".into(), looked),
            Some(Who::Unknown) => {
                let note = "Leave out those that are somebody else".into();
                ("Who is this?".into(), note)
            }
            Some(Who::Photo(_)) => {
                let count = counted(self.faces.len(), "face");
                let note = match self.faces.is_empty() {
                    true => "No face was found in it".into(),
                    false => format!("{count}. Press one to say who it is"),
                };
                ("Who is in this photo?".into(), note)
            }
            Some(Who::Person(person)) => {
                let name = self.names.get(&person).cloned().unwrap_or_default();
                let value = scene.snapshot.fields.value(person);
                let photos = value.map_or(0, |value| value.photos.len());
                let ends = self.years.first().zip(self.years.last());
                let note = match self.second {
                    _ if self.by_year => ends.map_or(String::new(), |(first, last)| {
                        format!("From {} to {}", first.name, last.name)
                    }),
                    true => "Choose those that are somebody else, or say yes to all".into(),
                    false => counted(photos, "photo"),
                };
                (name, note)
            }
        }
    }

    fn tabs(&self) -> Option<[String; 2]> {
        match self.who {
            None => Some([
                format!("With a name: {}", self.named.len()),
                format!("Not named: {}", self.unnamed.len()),
            ]),
            Some(Who::Person(_)) if !self.maybe.is_empty() && !self.by_year => Some([
                format!("Confirmed: {}", self.known.len()),
                format!("To check: {}", self.maybe.len()),
            ]),
            _ => None,
        }
    }

    fn buttons(&self, scene: &Scene) -> Vec<(Id, String, bool, Act)> {
        let mut out = Vec::new();
        let mut add = |id, label: String, main, act| out.push((id, label, main, act));
        let chosen = self.chosen.len();
        let count = |count: usize| match count {
            1 => "this face".into(),
            count => format!("these {}", counted(count, "face")),
        };
        match self.who {
            None => {}
            _ if self.by_year => {}
            Some(Who::Person(person)) => {
                let name = self.names.get(&person).cloned().unwrap_or_default();
                if chosen > 0 {
                    if self.second {
                        let label = match chosen {
                            1 => format!("This is {name}"),
                            some => format!("These {some} are {name}"),
                        };
                        add(YES, label, true, Act::Yes);
                    }
                    add(NO, format!("Not {name}"), !self.second, Act::No);
                    add(NAME, "Somebody else…".into(), false, Act::Name);
                    add(
                        IGNORE,
                        format!("Ignore {}", count(chosen)),
                        false,
                        Act::Ignore,
                    );
                } else if self.second {
                    let label = match self.page().len() {
                        1 => format!("This is {name}"),
                        some => format!("All {some} are {name}"),
                    };
                    add(YES, label, true, Act::Yes);
                } else {
                    add(PHOTOS, format!("Photos of {name}"), true, Act::Photos);
                    if self.years.len() > 1 {
                        add(YEARS, "Over the years".into(), false, Act::Years);
                    }
                    add(RENAME, "Rename…".into(), false, Act::Rename);
                    if self.named.len() > 1 {
                        add(SAME, "Same person as…".into(), false, Act::Same);
                    }
                    let value = scene.snapshot.fields.value(person);
                    if value.is_some_and(|value| !value.unions.is_empty()) {
                        add(MERGES, "What was merged…".into(), false, Act::Merges);
                    }
                }
            }
            Some(Who::Unknown) if chosen > 0 => {
                let label = format!("Leave out {}", count(chosen));
                add(LEAVE_OUT, label, true, Act::LeaveOut);
                add(NAME, format!("Name {}…", count(chosen)), false, Act::Name);
                add(
                    IGNORE,
                    format!("Ignore {}", count(chosen)),
                    false,
                    Act::Ignore,
                );
            }
            Some(Who::Unknown) => {
                add(NAME, "Name…".into(), true, Act::Name);
                let all = self.faces.len();
                let label = match all {
                    1 => "Ignore it".into(),
                    all => format!("Ignore all {all}"),
                };
                add(IGNORE, label, false, Act::Ignore);
            }
            Some(Who::Photo(_)) if chosen > 0 => {
                add(NAME, format!("Name {}…", count(chosen)), true, Act::Name);
                add(
                    IGNORE,
                    format!("Ignore {}", count(chosen)),
                    false,
                    Act::Ignore,
                );
            }
            Some(Who::Photo(_)) => {}
        }
        if chosen > 0 {
            add(NONE, "Choose none".into(), false, Act::ChooseNone);
        }
        out
    }

    pub fn draw(
        &mut self,
        ui: &mut Widgets,
        scene: &Scene,
        window: Rect,
        inside: Rect,
    ) -> Option<Act> {
        self.places.clear();
        let least = 2.0 * PADDING + 5.0 * (TARGET + GAP) + TILE + LINES;
        let mut page = Page::begin(ui, CLOSE, window, inside, [NARROWEST, least]);
        let mut act = page.closed.then_some(Act::Close);
        if self.who.is_some() && !self.only && page.back(ui, BACK) {
            act = Some(Act::Back);
        }
        let (title, note) = self.title(scene);
        page.title(ui, &title, &note);
        let s = ui.scale;
        let (padding, gap, target) = (PADDING * s, GAP * s, TARGET * s);
        let (left, right, mut y) = (page.left, page.right, page.y);
        if let Some(tabs) = self.tabs() {
            let width = ((right - left - gap) / 2.0).min(WIDEST * s);
            for (i, label) in tabs.iter().enumerate() {
                let rect = Rect::new(left + i as f32 * (width + gap), y, width, target);
                let now = self.second == (i == 1);
                let id = [FIRST_TAB, SECOND_TAB][i];
                if ui.button(id, rect, None, label, false) && !now {
                    act = Some(Act::Tab(i == 1));
                }
                if now {
                    let line = Rect::new(
                        rect.x + 12.0 * s,
                        y + target - 4.0 * s,
                        width - 24.0 * s,
                        3.0 * s,
                    );
                    let accent = ui.theme.accent;
                    ui.shapes.rounded(line, 1.5 * s, accent);
                }
            }
            y += target + gap;
        }

        // From below.
        let buttons = self.buttons(scene);
        let columns = if inside.w < 700.0 * s { 2 } else { 4 };
        let columns = columns.min(buttons.len()).max(1);
        let width = ((right - left + gap) / columns as f32 - gap).min(WIDEST * s);
        let rows = buttons.len().div_ceil(columns) as f32;
        let end = inside.y + inside.h - padding;
        let start = end - rows * (target + gap) + gap;
        for (i, (id, label, main, what)) in buttons.iter().enumerate() {
            let rect = Rect::new(
                left + (i % columns) as f32 * (width + gap),
                start + (i / columns) as f32 * (target + gap),
                width,
                target,
            );
            if ui.button(*id, rect, None, label, *main) {
                act = Some(*what);
            }
        }
        let area = Rect::new(left, y, right - left, start - y - gap);
        act = match self.who.is_none() && self.named.is_empty() && self.unnamed.is_empty() {
            true => self.draw_beginning(ui, area),
            false => self.draw_tiles(ui, scene, area),
        }
        .or(act);
        page.end(ui);
        act
    }

    /// Before any face was found: what is missing for that, or what goes on.
    fn draw_beginning(&self, ui: &mut Widgets, area: Rect) -> Option<Act> {
        let s = ui.scale;
        let size = self.model_size.div_ceil(1_000_000);
        let (text, button) = match &self.model {
            None => ("The model is being loaded", None),
            Some(FaceModelNews::Ready) => (
                "Memories looks through your photos for faces while nothing else is to do. \
                 They appear here, and you can say who they are",
                None,
            ),
            Some(FaceModelNews::Loading(share)) => (
                "The model is being downloaded. Then Memories looks through your photos",
                Some(format!("{:.0} %. Stop", share * 100.0)),
            ),
            Some(FaceModelNews::Missing) => (
                "To find faces, Memories needs a model. It runs on this computer only and \
                 NEVER sends anything to the internet",
                Some(format!("Download it ({size} MB) and look for faces")),
            ),
            Some(FaceModelNews::Failed(_)) => (
                "The model could not be downloaded",
                Some("Try again".to_owned()),
            ),
        };
        let width = (WIDEST * 1.6 * s).min(area.w);
        let lines = ui.text.wrapped(text, 16.0 * s, width, 5);
        let step = 23.0 * s;
        let height = lines.len() as f32 * step + (GAP + TARGET) * s;
        let mut y = area.y + ((area.h - height) * 0.4).max(0.0) + step / 2.0;
        for line in lines {
            let x = area.center()[0] - ui.text.width(&line, 16.0 * s) / 2.0;
            ui.label(&line, x, y, width + 1.0, 16.0, 0.85);
            y += step;
        }
        let label = button?;
        let wide = width.min(WIDEST * 1.2 * s);
        let x = area.center()[0] - wide / 2.0;
        let rect = Rect::new(x, y - step / 2.0 + GAP * s, wide, TARGET * s);
        let main = !matches!(self.model, Some(FaceModelNews::Loading(_)));
        ui.button(FETCH, rect, None, &label, main)
            .then_some(Act::Fetch)
    }

    fn draw_tiles(&mut self, ui: &mut Widgets, scene: &Scene, area: Rect) -> Option<Act> {
        let s = ui.scale;
        let (gap, target) = (GAP * s, TARGET * s);
        let count = self.count();
        let faces = &scene.snapshot.photos.faces;
        let people = People::new(&scene.snapshot.fields);
        let lines = match self.whose() {
            None => LINES * s,
            Some(Who::Photo(_)) => LINES * 0.6 * s,
            Some(_) => 0.0,
        };
        let mut act = None;
        let columns = (((area.w + gap) / (TILE * s + gap)) as usize).max(2);
        // A few do not have to fill the whole width.
        let size = ((area.w + gap) / columns as f32 - gap).min(1.5 * TILE * s);
        let high = area.h - target - gap;
        let rows = (((high + gap) / (size + lines + gap)) as usize).max(1);
        // In a low window, one row that is less high.
        let tall = (size + lines).min(high).max(lines);
        self.fitting = (columns * rows).clamp(1, MOST_TILES);
        self.first = self.first.min(count.saturating_sub(1)) / self.fitting * self.fitting;
        for (i, index) in self.page().enumerate() {
            let tile = Rect::new(
                area.x + (i % columns) as f32 * (size + gap),
                area.y + (i / columns) as f32 * (tall + gap),
                size,
                tall,
            );
            let (face, name, note) = match self.whose() {
                None => {
                    let card = &self.cards()[index];
                    (
                        card.faces.first().copied(),
                        card.name.clone(),
                        card.note.clone(),
                    )
                }
                Some(Who::Photo(_)) => {
                    let id = self.faces[index];
                    let who = faces.get(&id).and_then(|face| people.of(face));
                    let name = who.and_then(|who| self.names.get(&who)).cloned();
                    (
                        Some(id),
                        name.unwrap_or_else(|| "Who is this?".into()),
                        String::new(),
                    )
                }
                Some(_) => (Some(self.shown()[index]), String::new(), String::new()),
            };
            let (clicked, reaction) = ui.target(TILES + i as u64, tile);
            let theme = ui.theme;
            let chosen = self.whose().is_some() && face.is_some_and(|id| self.chosen.contains(&id));
            let fill = alpha(theme.ink, 0.05 + 0.06 * reaction.max(0.0));
            let line = if chosen { 4.0 * s } else { 0.0 };
            ui.shapes.bordered(tile, 10.0 * s, fill, line, theme.accent);
            let picture = Rect {
                h: tile.h - lines,
                ..tile
            }
            .inset(7.0 * s);
            let known = face.and_then(|id| faces.get(&id));
            match known.and_then(|face| place(scene, face, picture)) {
                Some(place) => self.places.push(place),
                // Somebody whom the user has named without a face.
                None => {
                    let ink = alpha(theme.ink, 0.35);
                    let r = picture.w.min(picture.h) * 0.25;
                    crate::icons::draw(ui.shapes, Icon::Person, picture.center(), r, 0.0, ink);
                }
            }
            if lines > 0.0 {
                let middle = tile.y + tile.h - lines / 2.0 - 3.0 * s;
                let width = tile.w - 16.0 * s;
                ui.two_lines(tile.x + 8.0 * s, middle, width, &name, &note);
            }
            if clicked {
                act = Some(Act::Tile(index));
            }
        }
        let y = area.y + area.h - target;
        let mut end = area.x + area.w;
        if count > self.fitting {
            for (id, icon, next) in [(PAGE_NEXT, Icon::Down, true), (PAGE_BACK, Icon::Up, false)] {
                end -= target;
                if ui.icon_button(id, Rect::new(end, y, target, target), icon) {
                    act = Some(Act::Page(next));
                }
                end -= gap;
            }
        }
        let hint = match (self.who, self.second) {
            _ if self.by_year => "Press a year to see its photos",
            (None, true) if count == 0 => "Nobody has to be named",
            (None, false) if count == 0 => "Nobody has a name yet",
            (None, true) => "The most frequent ones come first",
            (Some(Who::Person(_)), false) if count == 0 => {
                "No face is confirmed. The photos were put into the group by hand"
            }
            _ => "",
        };
        let page = self.page();
        let text = match (count > self.fitting, hint) {
            (true, "") => format!("{} to {} of {count}", page.start + 1, page.end),
            (true, hint) => format!("{} to {} of {count}  ·  {hint}", page.start + 1, page.end),
            (false, hint) => hint.to_owned(),
        };
        ui.label(&text, area.x, y + target / 2.0, end - area.x, 14.0, 0.75);
        act
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_person_is_searched_for_by_the_whole_name() {
        assert_eq!(search_for("Anna"), "person:Anna");
        assert_eq!(
            search_for("Anna \"Bee\" Miller"),
            "person:\"Anna Bee Miller\""
        );
    }
}
