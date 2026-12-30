//! Looks for faces in photos and guesses who they are, if the user has turned that on.
//! Everything happens on this computer. Who a face is, is only ever said by the user.

use memories_catalog::{Face, FaceNumbers, FaceTold, Fields, FoundFace, People, PERSON};
use memories_codec::image::Image;
use memories_core::PhotoId;
use memories_faces::who::{guess, packed, Guesses, One};
use memories_faces::{upright, Cards, Describer, Finder, Model, Picture, Sface, YuNet, SIDE};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Photos are looked at in this size. Faces of a small part of that can be recognized.
pub(crate) const LONGEST: u32 = 1600;
/// Smaller ones, in pixels of that size, say too little.
const SMALLEST: f32 = 28.0;
/// Of one photo. Crowds have more, but nobody names all of them.
const MOST: usize = 60;

/// Folder for models, inside that of the library.
pub const MODELS_FOLDER: &str = "models";

/// Loads the models: what finds faces, and what tells them apart, from this file. Tests have
/// their own. Graphics cards may help.
pub type OpenFaces = Arc<
    dyn Fn(&Model, &Path, &Cards) -> Result<(Box<dyn Finder>, Box<dyn Describer>), String>
        + Send
        + Sync,
>;

pub(crate) fn real_models() -> OpenFaces {
    Arc::new(|model, file, cards| {
        let wanted = memories_online::Wanted {
            hash: model.hash,
            bytes: model.bytes,
        };
        // It is what the program was made for, or nobody knows what it does.
        if !memories_online::is_wanted(file, wanted) {
            return Err("the model is not there".into());
        }
        let finder = YuNet::new(cards).map_err(|error| error.to_string())?;
        let describer = Sface::open(file, model, cards);
        let describer = describer.map_err(|error| error.to_string())?;
        Ok((Box::new(finder), Box::new(describer)))
    })
}

pub(crate) fn file_of(library: &Path, model: &Model) -> PathBuf {
    library.join(MODELS_FOLDER).join(model.file)
}

/// Models that are ready, and the numbers that they have made.
pub(crate) struct Eyes {
    finder: Box<dyn Finder>,
    describer: Box<dyn Describer>,
    pub numbers: FaceNumbers,
}

impl Eyes {
    pub fn open(
        library: &Path,
        model: &Model,
        load: &OpenFaces,
        cards: &Cards,
    ) -> Result<Self, String> {
        let (finder, describer) = load(model, &file_of(library, model), cards)?;
        let numbers = FaceNumbers::open(&library.join(FaceNumbers::FILE), describer.about().id);
        Ok(Self {
            finder,
            describer,
            numbers: numbers.map_err(|error| error.to_string())?,
        })
    }

    /// The faces in an upright photo, with their numbers.
    pub fn look(&self, image: &Image) -> Result<Vec<(FoundFace, Vec<i8>)>, String> {
        let (width, height) = (image.width as usize, image.height as usize);
        let picture = Picture::new(width, height, &image.rgb).ok_or("no picture")?;
        let faces = self.finder.find(picture).map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        let large = |face: &memories_faces::Face| face.rect[2].min(face.rect[3]) >= SMALLEST;
        for face in faces.iter().filter(|face| large(face)).take(MOST) {
            let Some(own) = upright(picture, face) else {
                continue;
            };
            let Some(own) = Picture::new(SIDE, SIDE, &own) else {
                continue;
            };
            let numbers = self.describer.describe(own).map_err(|e| e.to_string())?;
            out.push((placed(face, width as f32, height as f32), packed(&numbers)));
        }
        Ok(out)
    }

    pub fn same(&self) -> f32 {
        self.describer.same()
    }
}

/// Parts of the photo, and only what is inside of it.
fn placed(face: &memories_faces::Face, width: f32, height: f32) -> FoundFace {
    let [x, y, w, h] = face.rect;
    let part = |at: f32, whole: f32| (at / whole).clamp(0.0, 1.0);
    let (left, top) = (part(x, width), part(y, height));
    let (right, bottom) = (part(x + w, width), part(y + h, height));
    let small = |share: f32| (share * 65_535.0).round() as u16;
    FoundFace {
        rect: [
            small(left),
            small(top),
            small(right - left),
            small(bottom - top),
        ],
        sure: (face.sure * 100.0).clamp(0.0, 100.0) as u8,
    }
}

/// What is known and guessed about people.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PeopleGuess {
    pub guesses: Guesses,
    /// Photos that were looked through.
    pub looked: u32,
}

/// Faces that can only be one person: the user has said who is in the photo, and all others of
/// these people and faces are known.
fn likely(faces: &BTreeMap<u32, Face>, fields: &Fields, people: &People) -> HashMap<u32, u32> {
    let mut open: HashMap<PhotoId, Vec<u32>> = HashMap::new();
    let mut named: HashSet<(PhotoId, u32)> = HashSet::new();
    for (id, face) in faces.iter().filter(|(_, face)| !face.told.ignored) {
        match people.of(face) {
            Some(person) => drop(named.insert((face.photo, person))),
            None => open.entry(face.photo).or_default().push(*id),
        }
    }
    let mut missing: HashMap<PhotoId, Vec<u32>> = HashMap::new();
    let field = fields.fields.iter().find(|field| field.name == PERSON);
    for value in field.map_or(Vec::new(), |field| fields.values_of(field.id)) {
        for photo in value.photos.iter() {
            if open.contains_key(photo) && !named.contains(&(*photo, value.id)) {
                missing.entry(*photo).or_default().push(value.id);
            }
        }
    }
    let one = |(photo, who): (PhotoId, Vec<u32>)| match (&open[&photo][..], &who[..]) {
        ([face], [person]) => Some((*face, *person)),
        _ => None,
    };
    missing.into_iter().filter_map(one).collect()
}

pub(crate) fn guess_people(
    eyes: &Eyes,
    faces: &BTreeMap<u32, Face>,
    fields: &Fields,
    stop: &dyn Fn() -> bool,
) -> Option<Guesses> {
    let numbers = eyes.numbers.all().ok()?;
    let people = People::new(fields);
    let likely = likely(faces, fields, &people);
    let mut all = Vec::with_capacity(faces.len());
    for (id, face) in faces.iter().filter(|(_, face)| !face.told.ignored) {
        let Some(numbers) = numbers.get(id) else {
            continue;
        };
        all.push(One {
            face: *id,
            numbers,
            person: people.of(face),
            likely: likely.get(id).copied(),
            not: face
                .told
                .not
                .iter()
                .filter_map(|not| people.now(*not))
                .collect(),
        });
    }
    guess(&all, eyes.same(), stop)
}

/// What the user says about faces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AboutFaces {
    /// They are the person with this name, who can be new.
    Are(String),
    /// They are not this person, by the number of the value.
    AreNot(u32),
    /// Nobody has said who they are.
    Unknown,
    /// They are no faces, or nobody who matters. They are not shown any more.
    Ignore,
}

/// What changes in the groups and at the faces.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Plan {
    /// These photos are of the person.
    pub assign: Vec<PhotoId>,
    /// These are no longer, because no other face in them is that person.
    pub unassign: BTreeMap<u32, Vec<PhotoId>>,
    pub told: Vec<(u32, FaceTold)>,
}

/// `person` is the number of the one with the name, for [`AboutFaces::Are`].
pub(crate) fn plan(
    faces: &BTreeMap<u32, Face>,
    fields: &Fields,
    chosen: &[u32],
    about: &AboutFaces,
    person: Option<u32>,
) -> Plan {
    let people = People::new(fields);
    let mut out = Plan::default();
    for id in chosen {
        let Some(face) = faces.get(id) else { continue };
        let mut told = face.told.clone();
        match about {
            AboutFaces::Are(_) => {
                told.person = person;
                told.ignored = false;
                let now = person.and_then(|person| people.now(person));
                told.not.retain(|not| people.now(*not) != now);
                out.assign.push(face.photo);
            }
            AboutFaces::AreNot(person) => {
                if people.of(face) == Some(*person) {
                    told.person = None;
                }
                told.not.insert(*person);
            }
            AboutFaces::Unknown => {
                told.person = None;
                told.ignored = false;
            }
            AboutFaces::Ignore => {
                told.person = None;
                told.ignored = true;
            }
        }
        if told != face.told {
            out.told.push((*id, told));
        }
    }
    // Who was in a photo before and is not any more.
    let new: HashMap<u32, &FaceTold> = out.told.iter().map(|(id, told)| (*id, told)).collect();
    let mut left: BTreeMap<(u32, PhotoId), bool> = BTreeMap::new();
    for (id, _) in &out.told {
        let face = &faces[id];
        if let Some(before) = people.of(face) {
            left.insert((before, face.photo), false);
        }
    }
    if !left.is_empty() {
        for (id, face) in faces {
            let told = new.get(id).map_or(&face.told, |told| *told);
            let now = told.person.and_then(|person| people.now(person));
            if let Some(there) = now.and_then(|now| left.get_mut(&(now, face.photo))) {
                *there = true;
            }
        }
    }
    for ((person, photo), there) in left {
        if !there {
            out.unassign.entry(person).or_default().push(photo);
        }
    }
    out.assign.sort_unstable();
    out.assign.dedup();
    out
}

/// The name of the field, for those who show it.
pub const PEOPLE_FIELD: &str = PERSON;

/// News about a model.
#[derive(Clone, Debug, PartialEq)]
pub enum FaceModelNews {
    /// How much of it is there, from 0 to 1.
    Loading(f32),
    /// It is there and used.
    Ready,
    /// It has to be downloaded first.
    Missing,
    Failed(String),
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_catalog::{Field, Value};

    /// Only a face that can be nobody else is taken for the one who was assigned.
    #[test]
    fn who_is_in_a_photo_says_whose_face_it_is() {
        let face = |photo, person| Face {
            photo: PhotoId(photo),
            told: FaceTold {
                person,
                ..FaceTold::default()
            },
            found: FoundFace {
                rect: [0; 4],
                sure: 0,
            },
        };
        let ignored = |photo| {
            let mut face = face(photo, None);
            face.told.ignored = true;
            face
        };
        let value = |id, photos: &[u64]| Value {
            id,
            field: 4,
            name: format!("Person {id}"),
            photos: Arc::new(photos.iter().map(|id| PhotoId(*id)).collect()),
            things: Default::default(),
            color: 0,
            number: 0,
            emblem: 0,
            trip: None,
            unions: Default::default(),
        };
        let fields = Fields {
            fields: vec![Field {
                id: 4,
                name: PERSON.into(),
                exclusive: false,
            }],
            // Anna is in all of them, and Bert in the third.
            values: vec![value(1, &[1, 2, 3, 4, 6]), value(2, &[3])],
        };
        let faces = [
            (10, face(1, None)),
            // Two faces, and nobody knows which of them is hers.
            (20, face(2, None)),
            (21, face(2, None)),
            // Bert is known, so the other one is Anna.
            (30, face(3, Some(2))),
            (31, face(3, None)),
            // She is known, so the other one is somebody else.
            (40, face(4, Some(1))),
            (41, face(4, None)),
            // Nobody was assigned.
            (50, face(5, None)),
            (60, face(6, None)),
            (61, ignored(6)),
        ];
        let people = People::new(&fields);
        let found = likely(&faces.into(), &fields, &people);
        assert_eq!(found, [(10, 1), (31, 1), (60, 1)].into());
    }
}
