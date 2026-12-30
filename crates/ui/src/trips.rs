//! The trips of the user. Beside the list of them, or in a narrow window after it, is everything
//! about one: which photos are in it and which are from the same days, where they were taken or
//! probably were, whose clock was wrong, and which devices tell the places of the others.

use crate::appear::{Fade, Scroll};
use crate::counted::counted;
use crate::icons::Icon;
use crate::photos::Place;
use crate::theme::alpha;
use crate::widgets::{Id, Widgets, TARGET};
use crate::{Point, Rect};
use memories_engine::{
    fields, place_name, shift_text, time_text, AboutTrip, Finest, PhotoId, Scene, Trip,
    TripConflict, TripDevice, TripPart, TripPlace, NO_DATE,
};
use std::collections::{BTreeSet, HashMap};

/// Seconds to appear.
const OPENING: f64 = 0.2;

pub const CLOSE: Id = crate::widgets::Id(6500);
pub const BACK: Id = crate::widgets::Id(6501);
pub const NEW: Id = crate::widgets::Id(6502);
pub const PHOTOS: Id = crate::widgets::Id(6503);
const RENAME: Id = crate::widgets::Id(6504);
pub const NO_TRIP: Id = crate::widgets::Id(6505);
/// The photos of the trip, and those beside it.
pub const TABS: [Id; 2] = [crate::widgets::Id(6506), crate::widgets::Id(6507)];
pub const ADD_ALL: Id = crate::widgets::Id(6508);
pub const APPLY: Id = crate::widgets::Id(6509);
/// No places, and then one for each of [`Finest::ALL`].
pub const LEVELS: Id = crate::widgets::Id(6510);
/// With the number of the group.
pub const ROWS: Id = crate::widgets::Id(1 << 50);
/// Four for each device: an hour back, an hour on, two photos, and whether it counts.
pub const DEVICES: Id = crate::widgets::Id(1 << 51);
/// Three for each conflict: the first one, the second one, both.
pub const CONFLICTS: Id = crate::widgets::Id(1 << 52);
/// [`OF_PART`] for each part: its photos, its place, in or out, and one for each clue.
pub const PARTS: Id = crate::widgets::Id(1 << 53);
pub const OF_PART: u64 = 5;
/// Photos to choose from, first those of the clock and from [`OTHERS`] on those of the others.
pub const TILES: Id = crate::widgets::Id(1 << 54);
pub const OTHERS: u64 = 1 << 40;

const HOUR: i64 = 3600;

/// Logical pixels.
const PADDING: f32 = 12.0;
const GAP: f32 = 8.0;
const ROW: f32 = 56.0;
const LIST: f32 = 270.0;
/// The list is beside the trip from this width on, if the window is wider than high.
const BESIDE: f32 = 700.0;
/// Two cards are beside each other from this width on.
const CARDS: f32 = 620.0;
const BUTTON: f32 = 150.0;
const PICTURE: f32 = 76.0;
const TILE: f32 = 104.0;
const LINE: f32 = 20.0;

/// What the user does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Close,
    /// To the list.
    Back,
    Open(u32),
    /// Asks which group becomes a trip.
    New,
    /// Shows all photos of the trip.
    Show(u32),
    /// Shows these.
    View(Vec<PhotoId>, String),
    Rename(u32),
    /// The trip is changed, or an ordinary group again.
    Set(u32, Option<Trip>),
    Tab(bool),
    Clock(u32, u32, i64),
    /// Asks for two photos of the same moment.
    Match(u32),
    Choose(bool, PhotoId),
    Apply,
    /// Asks where these were taken.
    Ask(Vec<PhotoId>),
    Tell(Vec<PhotoId>, [i32; 2]),
    Add(Vec<PhotoId>, String),
    Remove(Vec<PhotoId>, u32),
}

struct Row {
    value: u32,
    name: String,
    note: String,
}

/// A photo that can be chosen, and when it was taken.
type Moment = (PhotoId, i64);

/// Two photos of the same moment say how wrong a clock was.
struct Matching {
    device: u32,
    /// Those of the device, and those of all others.
    photos: [Vec<Moment>; 2],
    chosen: [Option<PhotoId>; 2],
    lists: [Scroll; 2],
    areas: [Rect; 2],
    /// Photos in a line, and how high that is.
    lines: [(usize, f32); 2],
}

impl Matching {
    fn renew(&mut self, scene: &Scene, about: &AboutTrip) {
        let photos = &scene.snapshot.photos;
        self.photos = Default::default();
        for part in about.parts.iter().filter(|part| part.times.is_some()) {
            let side = usize::from(part.device != self.device);
            let taken = |photo: &PhotoId| photos.position(*photo).map(|row| photos.taken[row]);
            let known = part.photos.iter().filter_map(|p| Some((*p, taken(p)?)));
            self.photos[side].extend(known);
        }
        for (own, chosen) in self.photos.iter_mut().zip(&mut self.chosen) {
            own.sort_by_key(|(photo, taken)| (*taken, *photo));
            *chosen = chosen.filter(|photo| own.iter().any(|(other, _)| other == photo));
        }
    }

    fn taken(&self, side: usize) -> Option<i64> {
        let chosen = self.chosen[side]?;
        let mut own = self.photos[side].iter();
        own.find(|(photo, _)| *photo == chosen).map(|own| own.1)
    }

    /// How much later the clock has to be.
    fn shift(&self) -> Option<i64> {
        Some(self.taken(1)? - self.taken(0)?)
    }

    fn choose(&mut self, side: usize, photo: PhotoId) {
        let again = self.chosen[side] == Some(photo);
        self.chosen[side] = (!again).then_some(photo);
        let other = 1 - side;
        let (Some(taken), None) = (self.taken(side), self.chosen[other]) else {
            return;
        };
        // The other one is probably near, unless the clock was very wrong.
        let near = self.photos[other].iter().enumerate();
        let Some((at, _)) = near.min_by_key(|(_, own)| own.1.abs_diff(taken)) else {
            return;
        };
        let (columns, high) = self.lines[other];
        let top = (at / columns.max(1)) as f32 * high;
        let window = self.areas[other].h;
        self.lists[other].show(top, top + high, window);
    }
}

pub struct TripsView {
    rows: Vec<Row>,
    open: Option<u32>,
    trip: Trip,
    name: String,
    about: AboutTrip,
    devices: HashMap<u32, String>,
    sizes: HashMap<PhotoId, (u32, u32)>,
    /// Those that are not in the trip are shown.
    beside: bool,
    matching: Option<Matching>,
    list: Scroll,
    body: Scroll,
    /// Where the list and the trip were drawn.
    areas: [Rect; 2],
    /// Pictures, and how much of each can be seen.
    pub places: Vec<(Place, f32)>,
    fade: Fade,
}

fn day(taken: i64) -> String {
    time_text(taken)[..].split(' ').next().unwrap_or("").into()
}

fn days((first, last): (i64, i64)) -> String {
    match (day(first), day(last)) {
        (first, last) if first == last => first,
        (first, last) => format!("{first} to {last}"),
    }
}

/// From when to when, with the day only once.
fn hours((first, last): (i64, i64)) -> String {
    let (from, to) = (time_text(first), time_text(last));
    if from == to {
        return from;
    }
    match day(first) == day(last) {
        true => format!("{from} to {}", to.split(' ').nth(1).unwrap_or("")),
        false => format!("{from} to {to}"),
    }
}

impl TripsView {
    pub fn new(scene: &Scene, open: Option<u32>) -> Self {
        let mut out = Self {
            rows: Vec::new(),
            open,
            trip: Trip::default(),
            name: String::new(),
            about: AboutTrip::default(),
            devices: HashMap::new(),
            sizes: HashMap::new(),
            beside: false,
            matching: None,
            list: Scroll::default(),
            body: Scroll::default(),
            areas: [Rect::default(); 2],
            places: Vec::new(),
            fade: Fade::new(OPENING),
        };
        out.renew(scene);
        out
    }

    /// The library has changed.
    pub fn renew(&mut self, scene: &Scene) {
        let photos = &scene.snapshot.photos;
        let values = scene.snapshot.fields.values_of(fields::GROUP);
        let trips = values.into_iter().filter(|value| value.trip.is_some());
        let mut rows: Vec<(Option<i64>, Row)> = trips
            .map(|value| {
                let rows = value.photos.iter().filter_map(|id| photos.position(*id));
                let taken = rows.map(|row| photos.taken[row]);
                let times = taken
                    .filter(|taken| *taken != NO_DATE)
                    .fold(None, |all, one| {
                        let (first, last) = all.unwrap_or((one, one));
                        Some((one.min(first), one.max(last)))
                    });
                let count = scene.grouped.count(value.id) as usize;
                let count = counted(count, "photo");
                let note = match times {
                    Some(times) => format!("{}  ·  {count}", days(times)),
                    None => count,
                };
                let row = Row {
                    value: value.id,
                    name: value.name.clone(),
                    note,
                };
                (times.map(|times| times.0), row)
            })
            .collect();
        // The latest first.
        rows.sort_by_key(|(first, row)| (std::cmp::Reverse(*first), row.value));
        self.rows = rows.into_iter().map(|(_, row)| row).collect();
        self.open = self.open.filter(|open| scene.trip(*open).is_some());
        self.read(scene);
    }

    /// What is known about the open trip.
    fn read(&mut self, scene: &Scene) {
        let snapshot = &scene.snapshot;
        let open = self.open.and_then(|open| {
            let value = snapshot.fields.value(open)?;
            Some((value.name.clone(), value.trip.clone()?, scene.trip(open)?))
        });
        let Some((name, trip, about)) = open else {
            self.about = AboutTrip::default();
            self.matching = None;
            return;
        };
        (self.name, self.trip, self.about) = (name, trip, about);
        let all = || self.about.parts.iter().chain(&self.about.beside);
        self.devices = all()
            .map(|part| {
                let name = snapshot.device_name(part.device);
                (part.device, name.unwrap_or("Unknown camera").to_owned())
            })
            .collect();
        let sizes = all().flat_map(|part| &part.photos).filter_map(|photo| {
            let row = snapshot.photos.position(*photo)?;
            Some((*photo, snapshot.photos.whole(row)))
        });
        self.sizes = sizes.collect();
        if let Some(own) = &mut self.matching {
            own.renew(scene, &self.about);
            if own.photos.iter().any(Vec::is_empty) {
                self.matching = None;
            }
        }
    }

    pub fn close(&mut self) {
        self.fade.close();
    }

    pub fn is_open(&self) -> bool {
        self.fade.is_open()
    }

    pub fn is_gone(&self) -> bool {
        self.fade.is_gone()
    }

    /// Nothing behind it can be seen.
    pub fn covers(&self) -> bool {
        self.fade.is_open() && self.fade.shown() == 1.0
    }

    pub fn shown(&self) -> f32 {
        self.fade.shown()
    }

    /// The trip that is shown.
    pub fn trip(&self) -> Option<u32> {
        self.open
    }

    /// Returns whether it is still moving.
    pub fn update(&mut self, seconds: f64) -> bool {
        let mut moving = self.fade.update(seconds);
        moving |= self.list.update(seconds);
        moving |= self.body.update(seconds);
        for list in self.matching.iter_mut().flat_map(|own| &mut own.lists) {
            moving |= list.update(seconds);
        }
        moving
    }

    /// The list at a place that can be moved.
    pub fn list_at(&mut self, at: Point) -> Option<&mut Scroll> {
        if let Some(own) = &mut self.matching {
            let side = own.areas.iter().position(|area| area.contains(at))?;
            return Some(&mut own.lists[side]);
        }
        match self.areas.iter().position(|area| area.contains(at))? {
            0 => Some(&mut self.list),
            _ => Some(&mut self.body),
        }
    }

    /// For the keys.
    pub fn main_list(&mut self) -> &mut Scroll {
        match (&mut self.matching, self.open) {
            (Some(own), _) => &mut own.lists[0],
            (None, Some(_)) => &mut self.body,
            (None, None) => &mut self.list,
        }
    }

    pub fn open(&mut self, scene: &Scene, value: Option<u32>) {
        self.open = value;
        (self.beside, self.matching) = (false, None);
        self.body.rewind();
        self.read(scene);
    }

    /// One step back. `false` if there is none.
    pub fn back(&mut self, scene: &Scene) -> bool {
        if self.matching.take().is_some() {
            return true;
        }
        let open = self.open.is_some();
        self.open(scene, None);
        open
    }

    pub fn tab(&mut self, beside: bool) {
        self.beside = beside;
    }

    pub fn match_photos(&mut self, scene: &Scene, device: u32) {
        let mut own = Matching {
            device,
            photos: Default::default(),
            chosen: [None; 2],
            lists: Default::default(),
            areas: [Rect::default(); 2],
            lines: [(1, 1.0); 2],
        };
        own.renew(scene, &self.about);
        self.matching = Some(own);
    }

    pub fn choose(&mut self, other: bool, photo: PhotoId) {
        if let Some(own) = &mut self.matching {
            own.choose(usize::from(other), photo);
        }
    }

    /// The clock and how much later it has to be, if both photos are chosen. The question ends.
    pub fn matched(&mut self) -> Option<(u32, i64)> {
        let own = self.matching.as_ref()?;
        let found = (own.device, own.shift()?);
        self.matching = None;
        Some(found)
    }

    /// What was before and after these photos, as places to choose from.
    pub fn clues(&self, photos: &[PhotoId]) -> Vec<(String, String, [i32; 2])> {
        let first = photos.first();
        let mut parts = self.about.parts.iter().chain(&self.about.beside);
        let part = parts.find(|part| part.photos.first() == first);
        let clues = part.into_iter().flat_map(|part| &part.clues);
        let named = clues.filter(|clue| !clue.name.is_empty());
        named
            .map(|clue| {
                let note = format!("{}, {}", when(clue.after), self.device(clue.device));
                (clue.name.clone(), note, clue.at)
            })
            .collect()
    }

    fn device(&self, device: u32) -> &str {
        let known = self.devices.get(&device);
        known.map_or("Unknown camera", String::as_str)
    }

    /// The devices whose places count, if the user changes something about that.
    fn counting(&self) -> BTreeSet<u32> {
        match self.trip.masters.is_empty() {
            false => self.trip.masters.clone(),
            true => {
                let devices = self.about.devices.iter();
                let known = devices.filter(|device| device.located > 0);
                known.map(|device| device.device).collect()
            }
        }
    }

    /// `Set` with these devices. If all count and nobody disagrees, nothing has to be chosen.
    fn with_masters(&self, value: u32, masters: BTreeSet<u32>) -> Act {
        let all = self.about.devices.iter().filter(|own| own.located > 0);
        let all = all.map(|own| own.device).collect::<BTreeSet<u32>>();
        let usual = masters == all && self.about.conflicts.is_empty();
        let masters = if usual { BTreeSet::new() } else { masters };
        let trip = Trip {
            masters,
            ..self.trip.clone()
        };
        Act::Set(value, Some(trip))
    }

    pub fn draw(&mut self, ui: &mut Widgets, window: Rect, inside: Rect) -> Option<Act> {
        self.places.clear();
        self.areas = [Rect::default(); 2];
        ui.surface(window, 0.0);
        ui.steady = true;
        let s = ui.scale;
        let (padding, gap, target) = (PADDING * s, GAP * s, TARGET * s);
        let inside = Rect::new(
            inside.x + padding,
            inside.y + padding,
            inside.w - 2.0 * padding,
            inside.h - 2.0 * padding,
        );
        let close = Rect::new(inside.x + inside.w - target, inside.y, target, target);
        let mut act = ui
            .icon_button(CLOSE, close, Icon::Close)
            .then_some(Act::Close);
        let wide = inside.w >= BESIDE * s && inside.w > inside.h;
        let mut body = inside;
        if wide {
            let list = Rect {
                w: LIST * s,
                ..inside
            };
            act = act.or(self.draw_list(ui, list, list.w));
            body.x += list.w + 2.0 * padding;
            body.w -= list.w + 2.0 * padding;
        } else if self.open.is_none() {
            act = act.or(self.draw_list(ui, inside, inside.w - target - gap));
        }
        act = act.or(match self.open {
            Some(_) if self.matching.is_some() => self.draw_matching(ui, body),
            Some(value) => self.draw_trip(ui, value, body, !wide),
            None => None,
        });
        ui.steady = false;
        act
    }

    /// `room` is the width of its title.
    fn draw_list(&mut self, ui: &mut Widgets, area: Rect, room: f32) -> Option<Act> {
        let s = ui.scale;
        let (gap, target) = (GAP * s, TARGET * s);
        let mut act = None;
        let note = match self.rows.len() {
            0 => String::new(),
            count => counted(count, "trip"),
        };
        let mut y = area.y;
        ui.two_lines(area.x + 4.0 * s, y + target / 2.0, room, "Trips", &note);
        y += target + gap;
        let new = Rect::new(area.x, y, area.w, target);
        if ui.button(NEW, new, None, "New trip…", self.rows.is_empty()) {
            act = Some(Act::New);
        }
        y += target + gap;
        let list = Rect::new(area.x, y, area.w, (area.y + area.h - y).max(0.0));
        self.areas[0] = list;
        ui.clip(Some(list));
        let top = self.list.start(list.y);
        let mut y = top;
        for row in &self.rows {
            if y + ROW * s >= list.y && y <= list.y + list.h {
                let rect = Rect::new(list.x, y, list.w, ROW * s);
                let (clicked, reaction) = ui.target(ROWS + row.value as u64, rect);
                let on = if self.open == Some(row.value) {
                    0.12
                } else {
                    0.04
                };
                let back = alpha(ui.theme.ink, on + 0.06 * reaction.max(0.0));
                ui.shapes.rounded(rect, 12.0 * s, back);
                let (x, middle) = (rect.x + 14.0 * s, rect.center()[1]);
                ui.two_lines(x, middle, rect.w - 28.0 * s, &row.name, &row.note);
                if clicked {
                    act = Some(Act::Open(row.value));
                }
            }
            y += (ROW + 4.0) * s;
        }
        if self.rows.is_empty() {
            let text = "There are no trips yet. Choose photos and press \"Add to trip…\" in their \
                 menu, or make a trip of a group here. Photos without a place get the one of \
                 the photo that is nearest in time";
            y = paragraph(ui, text, Rect { y, ..list });
        }
        ui.clip(None);
        self.list.fit(y - top, list.h);
        act
    }

    fn draw_trip(&mut self, ui: &mut Widgets, value: u32, area: Rect, back: bool) -> Option<Act> {
        let s = ui.scale;
        let (gap, target) = (GAP * s, TARGET * s);
        let mut act = None;
        let mut x = area.x;
        if back {
            if ui.icon_button(BACK, Rect::new(x, area.y, target, target), Icon::Left) {
                act = Some(Act::Back);
            }
            x += target + gap;
        }
        let about = &self.about;
        let mut note = counted(about.photos, "photo");
        if let Some(times) = about.times {
            note = format!("{}  ·  {note}", days(times));
        }
        // Beside the button that closes everything.
        let room = area.x + area.w - target - gap - x;
        ui.two_lines(x + 4.0 * s, area.y + target / 2.0, room, &self.name, &note);

        let top = area.y + target + gap;
        let list = Rect::new(area.x, top, area.w, (area.y + area.h - top).max(0.0));
        ui.clip(Some(list));
        let mut body = std::mem::take(&mut self.body);
        let top = body.start(list.y);
        let buttons = vec![
            (PHOTOS, "Show its photos".into(), true, Act::Show(value)),
            (RENAME, "Rename…".into(), false, Act::Rename(value)),
            (NO_TRIP, "Not a trip".into(), false, Act::Set(value, None)),
        ];
        let (found, mut y) = flow(ui, buttons, Rect { y: top, ..list });
        act = act.or(found);
        y += gap;

        // Beside each other if there is room.
        let two = list.w >= CARDS * s;
        let width = if two {
            (list.w - 2.0 * gap) / 2.0
        } else {
            list.w
        };
        let part = Rect::new(list.x, y, width, 0.0);
        let (found, first) = self.draw_places(ui, value, part);
        act = act.or(found);
        let part = match two {
            true => Rect::new(list.x + width + 2.0 * gap, y, width, 0.0),
            false => Rect::new(list.x, first + gap, width, 0.0),
        };
        let (found, second) = self.draw_devices(ui, value, part);
        act = act.or(found);
        y = first.max(second) + gap;

        let labels = [
            format!("In the trip ({})", self.about.photos),
            format!("From the same days ({})", count(&self.about.beside)),
        ];
        let wide = (list.w - gap) / 2.0;
        for (i, label) in labels.iter().enumerate() {
            let rect = Rect::new(list.x + i as f32 * (wide + gap), y, wide, target);
            let on = self.beside == (i == 1);
            if ui.button(TABS[i], rect, None, label, on) && !on {
                act = Some(Act::Tab(i == 1));
            }
        }
        y += target + gap;
        let shown = match self.beside {
            true => &self.about.beside,
            false => &self.about.parts,
        };
        if self.beside && shown.is_empty() {
            let text = "All photos from these days are in the trip";
            y = paragraph(ui, text, Rect { y, ..list });
        } else if self.beside {
            let all = shown.iter().flat_map(|part| &part.photos).copied();
            let all: Vec<PhotoId> = all.collect();
            let rect = Rect::new(list.x, y, list.w, target);
            let label = format!("Add all {}", counted(all.len(), "photo"));
            if ui.button(ADD_ALL, rect, None, &label, false) {
                act = Some(Act::Add(all, self.name.clone()));
            }
            y += target + 2.0 * gap;
        }
        let mut places = Vec::new();
        for (i, part) in shown.iter().enumerate() {
            let rect = Rect { y, ..list };
            let high = self.height(ui.scale, part, rect.w);
            // Those out of sight only take their room.
            if y + high >= list.y && y <= list.y + list.h {
                let rect = Rect { h: high, ..rect };
                act = act.or(self.draw_part(ui, value, (i, part), rect, list, &mut places));
            }
            y += high + gap;
        }
        ui.clip(None);
        body.fit(y - top, list.h);
        self.body = body;
        self.areas[1] = list;
        self.places.extend(places);
        act
    }

    /// How fine places are guessed, and who disagrees.
    fn draw_places(&self, ui: &mut Widgets, value: u32, area: Rect) -> (Option<Act>, f32) {
        let s = ui.scale;
        let (gap, target) = (GAP * s, TARGET * s);
        let mut act = None;
        let mut y = heading(ui, "Places of photos without GPS", area);
        let about = &self.about;
        let known = about.photos - about.guessed - about.unknown;
        let text = format!(
            "{known} with a place, {} guessed, {} unknown",
            about.guessed, about.unknown
        );
        y = paragraph(ui, &text, Rect { y, ..area });
        let levels = [
            ("None", None),
            ("City", Some(Finest::City)),
            ("State", Some(Finest::State)),
            ("Country", Some(Finest::Country)),
        ];
        let wide = (area.w + 4.0 * s) / levels.len() as f32 - 4.0 * s;
        for (i, (label, finest)) in levels.into_iter().enumerate() {
            let x = area.x + i as f32 * (wide + 4.0 * s);
            let on = self.trip.finest == finest;
            let id = LEVELS + i as u64;
            if ui.button(id, Rect::new(x, y, wide, target), None, label, on) && !on {
                let trip = Trip {
                    finest,
                    ..self.trip.clone()
                };
                act = Some(Act::Set(value, Some(trip)));
            }
        }
        y += target + gap;
        for (i, conflict) in about.conflicts.iter().enumerate() {
            let found;
            (found, y) = self.draw_conflict(ui, value, (i, conflict), Rect { y, ..area });
            act = act.or(found);
        }
        (act, y)
    }

    fn draw_conflict(
        &self,
        ui: &mut Widgets,
        value: u32,
        (i, conflict): (usize, &TripConflict),
        area: Rect,
    ) -> (Option<Act>, f32) {
        let gap = GAP * ui.scale;
        let [a, b] = conflict.devices;
        let place = |n: usize| {
            let name = place_name(conflict.places[n], Finest::City);
            name.unwrap_or_else(|| "an unknown place".into())
        };
        let text = format!(
            "{}: {} was in {}, but {} in {}. Which one tells where the others were?",
            time_text(conflict.times[0]),
            self.device(a),
            place(0),
            self.device(b),
            place(1),
        );
        let y = paragraph(ui, &text, area);
        let masters = &self.trip.masters;
        let now = [a, b].map(|device| masters.contains(&device));
        let of = |in_a: bool, in_b: bool| {
            let mut out = self.counting();
            for (device, counts) in [(a, in_a), (b, in_b)] {
                match counts {
                    true => out.insert(device),
                    false => out.remove(&device),
                };
            }
            self.with_masters(value, out)
        };
        let first = CONFLICTS + 3 * i as u64;
        let buttons = vec![
            (
                first,
                self.device(a).into(),
                now == [true, false],
                of(true, false),
            ),
            (
                first + 1,
                self.device(b).into(),
                now == [false, true],
                of(false, true),
            ),
            (first + 2, "Both".into(), now == [true; 2], of(true, true)),
        ];
        let (act, y) = flow(ui, buttons, Rect { y, ..area });
        (act, y + gap)
    }

    /// Whose clock was wrong, and whose places count.
    fn draw_devices(&self, ui: &mut Widgets, value: u32, area: Rect) -> (Option<Act>, f32) {
        let s = ui.scale;
        let (gap, target) = (GAP * s, TARGET * s);
        let mut act = None;
        let mut y = heading(ui, "Clocks and devices", area);
        let devices = &self.about.devices;
        let located = devices.iter().filter(|own| own.located > 0).count();
        for (i, own) in devices.iter().enumerate() {
            let first = DEVICES + 4 * i as u64;
            let note = device_note(own);
            let name = self.device(own.device);
            ui.two_lines(area.x + 4.0 * s, y + target / 2.0, area.w, name, &note);
            y += target;
            if own.shift.is_some() {
                let small = (area.w * 0.24).max(target);
                let step = |by| Act::Clock(value, own.device, by);
                let mut x = area.x;
                for (n, label, by) in [(0, "−1 h", -HOUR), (1, "+1 h", HOUR)] {
                    let rect = Rect::new(x, y, small, target);
                    if ui.button(first + n, rect, None, label, false) {
                        act = Some(step(by));
                    }
                    x += small + gap;
                }
                // It needs one that is right to compare with.
                let others = devices
                    .iter()
                    .any(|b| b.device != own.device && b.times.is_some());
                let rect = Rect::new(x, y, area.x + area.w - x, target);
                if others && ui.button(first + 2, rect, None, "Match two photos…", false) {
                    act = Some(Act::Match(own.device));
                }
                y += target + gap;
            }
            if own.located > 0 && located > 1 {
                let rect = Rect::new(area.x, y, area.w, target);
                let label = "Others get their place from it";
                if ui.small_switch(first + 3, rect, label, own.counts) {
                    let mut masters = match self.trip.masters.is_empty() {
                        true => {
                            let on = devices.iter().filter(|own| own.counts);
                            on.map(|own| own.device).collect()
                        }
                        false => self.trip.masters.clone(),
                    };
                    if !masters.remove(&own.device) {
                        masters.insert(own.device);
                    }
                    act = Some(self.with_masters(value, masters));
                }
                y += target + gap;
            }
        }
        (act, y)
    }

    /// The buttons of a part are beside its name if there is room.
    fn is_wide(scale: f32, width: f32) -> bool {
        width >= 560.0 * scale
    }

    fn height(&self, s: f32, part: &TripPart, width: f32) -> f32 {
        let lines = part.clues.len() as f32 * (TARGET + GAP) + PICTURE + GAP;
        let buttons = if Self::is_wide(s, width) {
            0.0
        } else {
            TARGET + GAP
        };
        (2.0 * GAP + TARGET + GAP + lines + buttons) * s
    }

    fn draw_part(
        &self,
        ui: &mut Widgets,
        value: u32,
        (i, part): (usize, &TripPart),
        rect: Rect,
        seen: Rect,
        places: &mut Vec<(Place, f32)>,
    ) -> Option<Act> {
        let s = ui.scale;
        let (gap, target) = (GAP * s, TARGET * s);
        let first = PARTS + OF_PART * i as u64;
        let mut act = None;
        ui.shapes.rounded(rect, 12.0 * s, alpha(ui.theme.ink, 0.04));
        let area = Rect::new(rect.x + gap, rect.y + gap, rect.w - 2.0 * gap, 0.0);
        let mut y = area.y;
        let title = place_text(part);
        let photos = counted(part.photos.len(), "photo");
        let device = self.device(part.device);
        let note = match part.times {
            Some(times) => format!("{}  ·  {photos}  ·  {device}", hours(times)),
            None => format!("No date  ·  {photos}  ·  {device}"),
        };
        let own = || part.photos.clone();
        let (label, inside) = match self.beside {
            true => ("Add to the trip", Act::Add(own(), self.name.clone())),
            false => ("Take out", Act::Remove(own(), value)),
        };
        let buttons = [("Place…", Act::Ask(own())), (label, inside)];
        let wide = Self::is_wide(s, rect.w);
        let button = match wide {
            true => BUTTON * s,
            false => (area.w - gap) / 2.0,
        };
        let taken = 2.0 * (button + gap);
        let room = if wide { area.w - taken } else { area.w } - 4.0 * s;
        ui.two_lines(area.x + 4.0 * s, y + target / 2.0, room, &title, &note);
        let (mut x, line) = match wide {
            true => (area.x + area.w - taken + gap, y),
            false => (area.x, rect.y + rect.h - gap - target),
        };
        for (n, (label, what)) in (1..).zip(buttons) {
            if ui.button(
                first + n,
                Rect::new(x, line, button, target),
                None,
                label,
                false,
            ) {
                act = Some(what);
            }
            x += button + gap;
        }
        y += target + gap;

        let side = PICTURE * s;
        let fitting = (((area.w + gap) / (side + gap)) as usize).max(1);
        // Spread over all of them, so that they show what it is about.
        let count = part.photos.len().min(fitting);
        let strip = Rect::new(area.x, y, count as f32 * (side + gap) - gap, side);
        let (clicked, reaction) = ui.target(first, strip);
        if clicked {
            act = Some(Act::View(own(), title.clone()));
        }
        for n in 0..count {
            let photo = part.photos[n * part.photos.len() / count];
            let tile = Rect::new(area.x + n as f32 * (side + gap), y, side, side);
            let back = alpha(ui.theme.ink, 0.06 + 0.06 * reaction.max(0.0));
            ui.shapes.rounded(tile, 8.0 * s, back);
            places.extend(self.picture(photo, tile.inset(4.0 * s), seen));
        }
        y += side + gap;

        // One tap says that it was the same place.
        for (n, clue) in (3..).zip(&part.clues) {
            let label = format!(
                "{}: {}, {}",
                if clue.name.is_empty() {
                    "Somewhere"
                } else {
                    &clue.name
                },
                when(clue.after),
                self.device(clue.device)
            );
            let line = Rect::new(area.x, y, area.w, target);
            if ui.button(first + n, line, Some(Icon::Pin), &label, false) {
                act = Some(Act::Tell(own(), clue.at));
            }
            y += target + gap;
        }
        act
    }

    /// Pictures are not cut off at the edge of a list, so they fade there.
    fn picture(&self, photo: PhotoId, rect: Rect, seen: Rect) -> Option<(Place, f32)> {
        let from = rect.y.max(seen.y);
        let to = (rect.y + rect.h).min(seen.y + seen.h);
        let share = ((to - from) / rect.h).clamp(0.0, 1.0);
        let place = Place {
            photo,
            pixels: *self.sizes.get(&photo)?,
            rect,
            part: None,
        };
        // Whatever is not completely inside would be over something else.
        let hidden = rect.h * (1.0 - share);
        let shown = (1.0 - hidden / (6.0 * GAP)).max(0.0);
        (share >= 0.99 || hidden < GAP && shown > 0.0).then_some((place, shown * share))
    }

    fn draw_matching(&mut self, ui: &mut Widgets, area: Rect) -> Option<Act> {
        let mut own = self.matching.take()?;
        let s = ui.scale;
        let (gap, target) = (GAP * s, TARGET * s);
        let mut act = None;
        if ui.icon_button(BACK, Rect::new(area.x, area.y, target, target), Icon::Left) {
            act = Some(Act::Back);
        }
        let device = self.device(own.device).to_owned();
        let x = area.x + target + gap;
        let room = area.x + area.w - target - gap - x;
        let title = "Two photos of the same moment";
        let note = format!("One of {device}, one with the right time");
        ui.two_lines(x + 4.0 * s, area.y + target / 2.0, room, title, &note);

        let end = area.y + area.h - target;
        let shift = own.shift();
        let wide = (BUTTON * s).min(area.w / 2.0);
        let (x, y, room) = (area.x + 4.0 * s, end + target / 2.0, area.w - wide - gap);
        match shift {
            None => ui.label("Choose one photo on each side", x, y, room, 15.0, 0.85),
            Some(0) => ui.label("Both have the same time already", x, y, room, 15.0, 0.85),
            Some(by) => ui.two_lines(x, y, room, &format!("Photos of {device}"), &shift_text(by)),
        };
        let apply = Rect::new(area.x + area.w - wide, end, wide, target);
        match shift.is_some_and(|by| by != 0) {
            true if ui.button(APPLY, apply, None, "Correct it", true) => act = Some(Act::Apply),
            true => {}
            false => ui.blocked_button(apply, "Correct it"),
        }

        // Beside each other, or below each other in a high window.
        let top = area.y + target + gap;
        let all = Rect::new(area.x, top, area.w, (end - gap - top).max(0.0));
        let beside = all.w >= all.h;
        let titles = [device, "The others".to_owned()];
        for side in 0..2 {
            let n = side as f32;
            let half = match beside {
                true => {
                    let w = (all.w - 2.0 * gap) / 2.0;
                    Rect::new(all.x + n * (w + 2.0 * gap), all.y, w, all.h)
                }
                false => {
                    let h = (all.h - gap) / 2.0;
                    Rect::new(all.x, all.y + n * (h + gap), all.w, h)
                }
            };
            let y = heading(ui, &titles[side], half);
            let list = Rect::new(half.x, y, half.w, (half.y + half.h - y).max(0.0));
            own.areas[side] = list;
            ui.clip(Some(list));
            let columns = (((list.w + gap) / (TILE * s + gap)) as usize).max(1);
            let size = (list.w + gap) / columns as f32 - gap;
            let high = size.min(1.4 * TILE * s) + LINE * s;
            own.lines[side] = (columns, high + gap);
            let top = own.lists[side].start(list.y);
            for (i, (photo, taken)) in own.photos[side].iter().enumerate() {
                let y = top + (i / columns) as f32 * (high + gap);
                if y + high < list.y || y > list.y + list.h {
                    continue;
                }
                let x = list.x + (i % columns) as f32 * (size + gap);
                let tile = Rect::new(x, y, size, high);
                let id = TILES + if side == 1 { OTHERS } else { 0 } + i as u64;
                let (clicked, reaction) = ui.target(id, tile);
                let fill = alpha(ui.theme.ink, 0.05 + 0.06 * reaction.max(0.0));
                let chosen = own.chosen[side] == Some(*photo);
                let line = if chosen { 4.0 * s } else { 0.0 };
                ui.shapes
                    .bordered(tile, 10.0 * s, fill, line, ui.theme.accent);
                let picture = Rect {
                    h: high - LINE * s,
                    ..tile
                };
                self.places
                    .extend(self.picture(*photo, picture.inset(7.0 * s), list));
                let text = time_text(*taken);
                // Without the year, which hardly helps here.
                let text = text.get(5..).unwrap_or(&text);
                let middle = tile.y + high - LINE * s / 2.0 - 3.0 * s;
                ui.label(text, x + 8.0 * s, middle, size - 12.0 * s, 13.0, 0.85);
                if clicked {
                    act = Some(Act::Choose(side == 1, *photo));
                }
            }
            ui.clip(None);
            let lines = own.photos[side].len().div_ceil(columns) as f32;
            own.lists[side].fit(lines * (high + gap), list.h);
        }
        self.matching = Some(own);
        act
    }
}

/// How many photos are in all of them.
fn count(parts: &[TripPart]) -> usize {
    parts.iter().map(|part| part.photos.len()).sum()
}

fn when(after: i64) -> String {
    match after {
        0 => "at the same time".into(),
        after => shift_text(after),
    }
}

/// Where the photos of a part were taken, and how sure that is.
fn place_text(part: &TripPart) -> String {
    let name = part.name.as_deref();
    match (part.place, name) {
        (TripPlace::Unknown, _) => "Unknown place".into(),
        (TripPlace::Guessed(_), Some(name)) => format!("Probably {name}"),
        (TripPlace::Told, Some(name)) => format!("{name}, as you said"),
        (TripPlace::Known, Some(name)) => name.into(),
        (_, None) => "Far from any town".into(),
    }
}

fn device_note(own: &TripDevice) -> String {
    let photos = counted(own.photos, "photo");
    let located = match own.located {
        0 => "no places".to_owned(),
        all if all == own.photos => "all with a place".to_owned(),
        some => format!("{some} with a place"),
    };
    match own.shift.unwrap_or(0) {
        0 => format!("{photos}, {located}"),
        by => format!("{photos}, {located}  ·  clock {}", shift_text(by)),
    }
}

fn heading(ui: &mut Widgets, text: &str, area: Rect) -> f32 {
    let s = ui.scale;
    let (x, middle) = (area.x + 4.0 * s, area.y + 13.0 * s);
    ui.label(text, x, middle, area.w - 4.0 * s, 13.0, 0.7);
    area.y + 26.0 * s
}

fn paragraph(ui: &mut Widgets, text: &str, area: Rect) -> f32 {
    let s = ui.scale;
    let mut y = area.y;
    for line in ui.text.wrapped(text, 15.0 * s, area.w - 8.0 * s, 8) {
        ui.label(&line, area.x + 4.0 * s, y + 11.0 * s, area.w, 15.0, 0.85);
        y += 21.0 * s;
    }
    y + GAP * s
}

/// Buttons beside each other, in as many lines as they need. Returns where they end.
fn flow(ui: &mut Widgets, buttons: Vec<(Id, String, bool, Act)>, area: Rect) -> (Option<Act>, f32) {
    let s = ui.scale;
    let (gap, target) = (GAP * s, TARGET * s);
    let fitting = ((area.w + gap) / (BUTTON * 0.6 * s + gap)) as usize;
    let columns = fitting.clamp(1, buttons.len().max(1));
    let wide = (area.w + gap) / columns as f32 - gap;
    let lines = buttons.len().div_ceil(columns) as f32;
    let mut act = None;
    for (i, (id, label, main, what)) in buttons.into_iter().enumerate() {
        let rect = Rect::new(
            area.x + (i % columns) as f32 * (wide + gap),
            area.y + (i / columns) as f32 * (target + gap),
            wide,
            target,
        );
        if ui.button(id, rect, None, &label, main) {
            act = Some(what);
        }
    }
    (act, area.y + lines * (target + gap))
}
