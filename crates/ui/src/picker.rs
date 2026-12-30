//! Asks for the name of a group or tag, and suggests those that exist.

use crate::appear::{Fade, Scroll};
use crate::counted::counted;
use crate::icons::Icon;
use crate::shape::Effect;
use crate::terms::{Terms, MEANINGS};
use crate::text::Style;
use crate::text::{erase_last, erase_word};
use crate::theme::alpha;
use crate::widgets::{Id, Widgets, TARGET};
use crate::{Point, Rect};
use memories_engine::{
    complete_search, fields, group_path, groups_around, parse_time, search_filters, shift_text,
    time_text, EditChange, EraseFaces, Example, Fields, FolderId, Forget, Hint, PhotoId, Removal,
    Scene, Telling, Thing, Value, LONGEST_NOTE, PEOPLE_FIELD,
};
use std::cmp::Reverse;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

/// Logical pixels.
const WIDTH: f32 = 440.0;
const PADDING: f32 = 12.0;
const GAP: f32 = 6.0;
const MOST_ROWS: usize = 6;
/// Of the search before anything is typed, where the filters are below it.
const MOST_SEARCH_ROWS: usize = 8;
/// The search never has fewer than these, or one could not see that it goes on.
const FEWEST_ROWS: usize = 3;
/// Height of the line that says where the suggestions begin.
const DIVIDER: f32 = 24.0;
/// Of all that fit. More can be reached by typing more.
const MOST_LENSES: usize = 50;
/// Seconds to appear.
const OPENING: f64 = 0.2;

/// Identifiers of the controls.
const CLOSE: Id = crate::widgets::Id(3000);
const FIELD: Id = crate::widgets::Id(3001);
const ROWS: Id = crate::widgets::Id(3010);
/// From the row on whose number would be that of a key.
const LATER_ROWS: Id = crate::widgets::Id(1 << 36);
/// Beside each row for a group: into this one and others.
const MORE_ROWS: Id = crate::widgets::Id(1 << 37);
const KEYS: Id = crate::widgets::Id(3100);
/// Longest text that can be typed, in characters.
const LONGEST: usize = 80;
/// Of a search, which can be pasted.
const LONGEST_SEARCH: usize = 500;

/// Suggested for the beginning of a name.
const MOST_TOWNS: usize = 30;

/// What the name is for.
#[derive(Clone, Debug, PartialEq)]
pub enum Purpose {
    /// Puts these photos into a group, or into several of them.
    Assign(InPhotos),
    /// Puts these photos into a trip. Without any, only makes a trip of a group.
    Trip(InPhotos),
    /// Where these photos were taken. With the names of places that are likely, why they are,
    /// and where, and whether the user has said it before.
    Place(Vec<PhotoId>, Vec<(String, String, [i32; 2])>, bool),
    /// Choosing one that is there already takes it away.
    Keywords(Target),
    /// Who is in these photos. As `Keywords`, but one that only some of them have goes to
    /// the others too.
    People(InPhotos),
    /// The category that these photos go into, or only the name of a new one.
    Category(Option<InPhotos>),
    /// The names in this category. As `People`.
    InCategory(InPhotos, String),
    Rename(u32),
    /// The right time of a photo, whose camera had another one.
    Clock(Box<WrongClock>),
    /// Shows what fits while it is typed.
    Search,
    /// Which of the searches to forget.
    ForgetSearches,
    /// Names a group for what these words find.
    SaveSearch(String),
    /// Says with which camera these photos were taken. With the names that are known, and
    /// whether the user has said something about them before.
    Camera(Vec<PhotoId>, Vec<String>, bool),
    /// The group that this one goes into, and whether it is inside of one now.
    Nest(u32, bool),
    /// The one that this value becomes part of.
    MergeInto(u32),
    /// Who these faces are.
    Faces(Vec<u32>),
    /// Says when they were taken.
    Taken(Vec<PhotoId>, bool),
    /// Moves the time of these photos by the same amount. With the time of the one that
    /// was pointed at, if it has one, and whether the user has said a time before.
    Time(Vec<PhotoId>, Option<i64>, bool),
    /// Says with which lens they were taken, one of these names. `true` if the user has said
    /// it before.
    Lens(Vec<PhotoId>, Vec<String>, bool),
    /// A note about these photos.
    Note(Vec<PhotoId>),
    /// What the user still wants to do with these photos. With the number of the field, and
    /// whether they have one now.
    Status(Vec<PhotoId>, u32, bool),
    /// Which of the devices of a model took these photos. As `Status`, but the field may not
    /// be there yet, and is 0 then.
    DeviceName(Vec<PhotoId>, u32, bool),
}

/// A photo of a camera whose clock was wrong.
#[derive(Clone, Debug, PartialEq)]
pub struct WrongClock {
    pub photo: PhotoId,
    pub device: u32,
    /// As it is known now.
    pub taken: i64,
    /// How many photos the camera has taken, and how many of them on the same day.
    pub photos: [usize; 2],
    pub is_corrected: bool,
}

/// What is done to many photos at once.
#[derive(Clone, Debug, PartialEq)]
pub enum Deed {
    Edit(EditChange),
    /// A field and a value of it.
    Assign(String, String),
    /// Into all of these groups.
    Group(Vec<String>),
    Unassign(u32),
    Clear(u32),
}

/// Photos that people or groups are assigned to.
#[derive(Clone, Debug, PartialEq)]
pub struct InPhotos {
    /// Sorted.
    files: Vec<PhotoId>,
    /// They are all files of one photo.
    same: bool,
}

impl InPhotos {
    pub fn new(mut files: Vec<PhotoId>, same: bool) -> Self {
        files.sort_unstable();
        files.dedup();
        Self { files, same }
    }

    /// How many of them have this value.
    fn with(&self, value: &Value) -> usize {
        // A person can be in very many photos, and so can be chosen.
        let (few, many) = match self.files.len() < value.photos.len() {
            true => (&self.files[..], &value.photos[..]),
            false => (&value.photos[..], &self.files[..]),
        };
        let both = few.iter().filter(|file| many.binary_search(file).is_ok());
        both.count()
    }
}

/// What gets a keyword.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// All files of a photo.
    Photo(Vec<PhotoId>),
    /// A group, as [`memories_engine::Scene::thing`] names it.
    Thing(Thing),
}

impl Target {
    fn has(&self, value: &Value) -> bool {
        match self {
            Self::Photo(files) => {
                let known = &value.photos;
                files.iter().any(|file| known.binary_search(file).is_ok())
            }
            Self::Thing(thing) => value.things.binary_search(thing).is_ok(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Assign {
        photos: Vec<PhotoId>,
        field: String,
        value: String,
        /// Others follow, so the question stays.
        more: bool,
    },
    /// The name of the trip, which can be new or that of a group.
    AddToTrip(Vec<PhotoId>, String),
    /// Takes a value from these photos, and stays.
    Unassign(Vec<PhotoId>, u32),
    AddKeyword(Target, String),
    RemoveKeyword(Target, u32),
    AddPerson(Vec<PhotoId>, String),
    /// Goes on with the names in this category, if there are photos for it.
    Category {
        photos: Option<InPhotos>,
        name: String,
        new: bool,
    },
    /// The category, and the name in it.
    AddToCategory(Vec<PhotoId>, String, String),
    RemovePerson(Vec<PhotoId>, u32),
    /// Keep what was found, and close.
    Found,
    /// Go on with this text.
    Search(String),
    /// Ask for the name of a group.
    AskName(String),
    /// Ask which of the searches to forget, then whether it is meant.
    ClearHistory,
    AskForget(Forget),
    Forget(Forget),
    /// The words, the name, and whether an existing group may get them.
    SaveSearch(String, String, bool),
    /// Also whether it may become one with another group.
    Rename(u32, String, bool),
    /// To all of these photos, after the user has confirmed it.
    Do(Vec<PhotoId>, Deed),
    /// When a photo was really taken, and whether only that day was wrong.
    CorrectClock(PhotoId, i64, bool),
    ResetClock(u32),
    /// The camera or date of photos whose files do not say it.
    Tell(Vec<PhotoId>, Telling),
    /// The user has confirmed that their files are written.
    WriteTimes(Vec<PhotoId>),
    RestoreTimes,
    Note(Vec<PhotoId>, String),
    /// Puts a group into the one with this name, or takes it out.
    Nest(u32, Option<String>),
    /// These faces are the person with this name.
    Faces(Vec<u32>, String),
    /// Faces are not looked for any more. What was found stays.
    PeopleOff,
    /// Destroys what is known about faces, after a second question or before it.
    AskErase(EraseFaces),
    /// `true` also in backups.
    Erase(EraseFaces, bool),
    /// Deletes everything that was read in photos.
    ForgetTexts,
    ForgetLooks,
    RecognizeAgain,
    /// Forgets a group.
    Delete(u32),
    ForgetFolder(FolderId),
    /// Asks where a folder is now.
    FindFolder(FolderId),
    /// Goes back to this backup.
    Restore(PathBuf),
    /// Moves files to the recycle bin. `true` if only identical ones may go.
    RemoveDuplicates(Vec<Removal>, bool),
    /// Moves everything into the folder of the library, `true` without duplicates.
    Consolidate(bool),
    /// Closes the editor, or the view of merged groups, without what was changed in it.
    Discard,
    /// Ends the program and starts it again.
    StartAgain,
    /// Saves what was changed in the view of merged groups.
    SaveMerges,
    /// Everything stays as it is.
    Nothing,
}

#[derive(Clone, Debug, PartialEq)]
struct Suggestion {
    /// Empty for one that would be new.
    label: String,
    field: String,
    value: String,
    new: bool,
    /// The value, if what this is about has it already.
    given: Option<u32>,
    /// Smaller text below it.
    note: String,
    /// For a search: what it does.
    answer: Option<Answer>,
    /// The suggestions of the library begin here.
    divided: bool,
}

impl Suggestion {
    fn of(label: String, note: &str, answer: Answer) -> Self {
        Self {
            label,
            field: String::new(),
            value: String::new(),
            new: false,
            given: None,
            note: note.into(),
            answer: Some(answer),
            divided: false,
        }
    }
}

/// What the engine found for a text.
#[derive(Default)]
struct Results {
    text: String,
    photos: u32,
    /// They do not have all of the words.
    partly: bool,
    names: Vec<Hint>,
}

/// The two numbers of a resolution at the end of a search, as far as they are typed: "" or
/// "1920", and after an "x" the second one.
fn dimensions(text: &str) -> Option<(&str, Option<&str>)> {
    let last = text.rsplit(|c: char| c.is_whitespace() || "()|,!-".contains(c));
    let last = last.into_iter().next()?;
    let at = last.find([':', '<', '>', '='])?;
    let (filter, value) = last.split_at(at);
    if !["resolution", "res"].contains(&filter.to_lowercase().as_str()) {
        return None;
    }
    let value = value.trim_start_matches([':', '<', '>', '=']);
    let value = value.rsplit_once("..").map_or(value, |(_, to)| to);
    let (width, height) = match value.split_once('x') {
        Some((width, height)) => (width, Some(height)),
        None => (value, None),
    };
    let number = |text: &str| text.bytes().all(|b| b.is_ascii_digit());
    let known = number(width) && height.is_none_or(|own| number(own) && !width.is_empty());
    known.then_some((width, height))
}

/// What is still to be filled in there.
fn blanks(text: &str) -> Option<&'static str> {
    match dimensions(text)? {
        ("", _) => Some("width x height"),
        (_, None) => Some(" x height"),
        (_, Some("")) => Some("height"),
        _ => None,
    }
}

/// Adds a letter to a search. The "x" between the numbers of a resolution is there already, so
/// a space goes on behind it. Another one, or a word, is for those who want only one number.
fn add_letter(text: &mut String, letter: char) {
    let between = matches!(letter, ' ' | 'x' | 'X' | '*' | '×');
    match dimensions(text) {
        Some((width, None)) if !width.is_empty() && between => text.push('x'),
        Some((_, Some(""))) if letter == ' ' => {
            text.pop();
            text.push(' ');
        }
        Some((_, Some(""))) if between => {}
        Some((_, Some(""))) if letter.is_alphabetic() => {
            text.pop();
            text.extend([' ', letter]);
        }
        _ => text.push(letter),
    }
}

/// Phones have a keyboard of their own, which is shown while text is typed.
const SYSTEM_KEYBOARD: bool = cfg!(any(target_os = "android", target_os = "ios"));

pub struct Picker {
    purpose: Purpose,
    title: String,
    pub text: String,
    /// All of the text is selected, so that the next letter replaces it.
    all: bool,
    suggestions: Vec<Suggestion>,
    /// What was given to photos before this was opened, the latest first. It stays as it is
    /// while this is open, so that nothing moves away under the pointer.
    recent: Vec<String>,
    selected: usize,
    list: Scroll,
    /// Where the suggestions were drawn that can be scrolled.
    list_area: Rect,
    /// The selected one is to be scrolled into view.
    follow: bool,
    /// The Control key is held: whatever is chosen, the question stays for more.
    pub several: bool,
    /// Opened by a finger, so there may be no keyboard.
    keyboard: bool,
    /// The keyboard of the system is to be shown again.
    summon: bool,
    results: Results,
    examples: Arc<Vec<Example>>,
    /// Which of the ideas are shown, for as long as this is open.
    seed: u64,
    terms: Terms,
    fade: Fade,
    /// Seconds since the last letter, for the blinking cursor.
    idle: f64,
}

/// Splits `Person: Anna`. Anything else is the name of a group.
pub fn parse(text: &str) -> Option<(String, String)> {
    let text = text.trim();
    let split = text.split_once(':').map(|(a, b)| (a.trim(), b.trim()));
    // Not the time in "Dinner 18:30".
    let field = |(name, value): &(&str, &str)| {
        name.contains(char::is_alphabetic) && !name.contains(char::is_numeric) && !value.is_empty()
    };
    let (name, value) = split.filter(field).unwrap_or(("Group", text));
    let name = match name.to_lowercase().as_str() {
        "tag" | "tags" => fields::KEYWORD,
        _ => name,
    };
    (!value.is_empty()).then(|| (name.to_owned(), value.to_owned()))
}

/// How well a name fits what was typed. Lower is better.
fn fit(label: &str, value: &str, typed: &str) -> Option<u8> {
    let (label, value) = (label.to_lowercase(), value.to_lowercase());
    if value.starts_with(typed) || label.starts_with(typed) {
        return Some(0);
    }
    let words = value.split(|c: char| !c.is_alphanumeric());
    if words.into_iter().any(|word| word.starts_with(typed)) {
        return Some(1);
    }
    label.contains(typed).then_some(2)
}

/// Keeps the place of what has another name now. It is there once if both were.
pub fn rename_recent(recent: &mut Vec<String>, old: &str, new: &str) {
    let Some(at) = recent.iter().position(|one| one == old) else {
        return;
    };
    recent[at] = new.to_owned();
    let mut seen = false;
    recent.retain(|one| one != new || !std::mem::replace(&mut seen, true));
}

/// Those that were given last come first, of those that fit equally well.
fn suggest(known: &Fields, photos: &InPhotos, recent: &[String], text: &str) -> Vec<Suggestion> {
    let typed = text.trim().to_lowercase();
    let recent: HashMap<String, usize> = recent
        .iter()
        .enumerate()
        .map(|(i, one)| (one.to_lowercase(), i))
        .collect();
    let mut found: Vec<((u8, usize), Suggestion)> = Vec::new();
    for field in &known.fields {
        for value in known.values_of(field.id) {
            let label = match field.id {
                fields::GROUP => value.name.clone(),
                _ => format!("{}: {}", field.shown(), value.name),
            };
            let Some(fit) = fit(&label, &value.name, &typed) else {
                continue;
            };
            // They stay in their places, so that several can be chosen one after the other.
            let given = !photos.files.is_empty() && photos.with(value) == photos.files.len();
            let name = format!("{}: {}", field.name, value.name).to_lowercase();
            let age = recent.get(&name).copied().unwrap_or(usize::MAX);
            found.push((
                (fit, age),
                Suggestion {
                    label,
                    field: field.name.clone(),
                    value: value.name.clone(),
                    new: false,
                    given: given.then_some(value.id),
                    note: String::new(),
                    answer: None,
                    divided: false,
                },
            ));
        }
    }
    // Then groups come before the rest, and otherwise the order stays.
    found.sort_by_key(|(order, _)| *order);
    let mut out: Vec<Suggestion> = found.into_iter().map(|(_, s)| s).collect();
    if let Some((field, value)) = parse(text) {
        let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
        let exists = out
            .iter()
            .any(|s| same(&s.field, &field) && same(&s.value, &value));
        let closed = known
            .fields
            .iter()
            .any(|f| f.exclusive && same(&f.name, &field));
        if !exists && !closed {
            let first = field != "Group" && !known.fields.iter().any(|f| same(&f.name, &field));
            let note = if first { "New category" } else { "" };
            out.push(Suggestion {
                label: String::new(),
                field,
                value,
                new: true,
                given: None,
                note: note.into(),
                answer: None,
                divided: false,
            });
        }
    }
    out
}

/// Those that it has come first. Any text can be a keyword, also with a colon.
fn suggest_keywords(known: &Fields, text: &str, target: &Target) -> Vec<Suggestion> {
    let typed = text.trim().to_lowercase();
    let values = known.values_of(known.keywords().unwrap_or(0));
    let exists = values.iter().any(|v| v.name.to_lowercase() == typed);
    let mut found: Vec<((bool, u8), Suggestion)> = Vec::new();
    for value in values {
        let Some(fit) = fit(&value.name, &value.name, &typed) else {
            continue;
        };
        let given = target.has(value).then_some(value.id);
        let suggestion = Suggestion {
            label: value.name.clone(),
            field: fields::KEYWORD.into(),
            value: value.name.clone(),
            new: false,
            given,
            note: String::new(),
            answer: None,
            divided: false,
        };
        found.push(((given.is_none(), fit), suggestion));
    }
    found.sort_by_key(|(order, _)| *order);
    let mut out: Vec<Suggestion> = found.into_iter().map(|(_, s)| s).collect();
    if !exists && !typed.is_empty() {
        out.push(Suggestion {
            label: String::new(),
            field: fields::KEYWORD.into(),
            value: text.trim().to_owned(),
            new: true,
            given: None,
            note: String::new(),
            answer: None,
            divided: false,
        });
    }
    out
}

/// What can be done with the time that was typed.
fn suggest_times(wrong: &WrongClock, text: &str) -> Vec<Suggestion> {
    let mut out = Vec::new();
    match parse_time(text, wrong.taken) {
        Some(right) if right != wrong.taken => {
            let shift = shift_text(right - wrong.taken);
            let [all, of_day] = wrong.photos.map(|count| counted(count, "photo"));
            let day = &time_text(wrong.taken)[..10];
            for (label, only_day) in [
                (format!("All {all} {shift}"), false),
                (format!("Only {of_day} of {day}"), true),
            ] {
                let answer = Answer::CorrectClock(wrong.photo, right, only_day);
                out.push(Suggestion::of(label, "", answer));
            }
        }
        Some(_) => {}
        None => {
            let label = "Please write it like 2024-06-03 14:30".into();
            out.push(Suggestion::of(label, "", Answer::Search(text.into())));
        }
    }
    if wrong.is_corrected {
        let label = "As the camera had it".into();
        out.push(Suggestion::of(label, "", Answer::ResetClock(wrong.device)));
    }
    if out.is_empty() {
        out.push(Suggestion::of(
            "Leave it as it is".into(),
            "",
            Answer::Nothing,
        ));
    }
    out
}

/// Cameras whose names have the text in them, and the text as a new one.
fn suggest_cameras(
    photos: &[PhotoId],
    names: &[String],
    told: bool,
    text: &str,
) -> Vec<Suggestion> {
    let typed = text.trim();
    let small = typed.to_lowercase();
    let give = |name: &str| Answer::Tell(photos.to_vec(), Telling::Camera(Some(name.into())));
    let same = names.iter().any(|name| name.to_lowercase() == small);
    let fitting = names
        .iter()
        .filter(|name| name.to_lowercase().contains(&small));
    let known = fitting.map(|name| Suggestion::of(name.clone(), "", give(name)));
    let mut out: Vec<Suggestion> = known.take(MOST_ROWS - 1).collect();
    if !typed.is_empty() && !same {
        out.push(Suggestion::of(typed.into(), "New camera", give(typed)));
    }
    if told && typed.is_empty() {
        let answer = Answer::Tell(photos.to_vec(), Telling::Camera(None));
        out.push(Suggestion::of("Only what the files say".into(), "", answer));
    }
    out
}

/// Lenses whose names have all words of the text in them.
fn suggest_lenses(photos: &[PhotoId], names: &[String], told: bool, text: &str) -> Vec<Suggestion> {
    let small = text.to_lowercase();
    let words: Vec<&str> = small.split_whitespace().collect();
    let fits = |name: &&String| {
        let name = name.to_lowercase();
        words.iter().all(|word| name.contains(word))
    };
    let give = |name: &str| Answer::Tell(photos.to_vec(), Telling::Lens(Some(name.into())));
    let known = names.iter().filter(fits);
    let mut out: Vec<Suggestion> = known
        .take(MOST_LENSES)
        .map(|name| Suggestion::of(name.clone(), "", give(name)))
        .collect();
    if told && words.is_empty() {
        let answer = Answer::Tell(photos.to_vec(), Telling::Lens(None));
        out.insert(
            0,
            Suggestion::of("Only what the files say".into(), "", answer),
        );
    }
    if out.is_empty() {
        let label = "No lens has this name".into();
        out.push(Suggestion::of(label, "", Answer::Nothing));
    }
    out
}

/// What there is, the text as something new, and nothing.
fn suggest_status(
    known: &Fields,
    photos: &[PhotoId],
    (field, name): (u32, &str),
    given: bool,
    text: &str,
) -> Vec<Suggestion> {
    let typed = text.trim();
    let small = typed.to_lowercase();
    let give = |value: &str| Answer::Assign {
        photos: photos.to_vec(),
        field: name.into(),
        value: value.into(),
        more: false,
    };
    let values = known.values_of(field);
    let same = values
        .iter()
        .any(|value| value.name.to_lowercase() == small);
    let fitting = values
        .iter()
        .filter(|value| value.name.to_lowercase().contains(&small));
    let mut out: Vec<Suggestion> = fitting
        .map(|value| Suggestion::of(value.name.clone(), "", give(&value.name)))
        .collect();
    if !typed.is_empty() && !same {
        out.push(Suggestion::of(typed.into(), "New", give(typed)));
    }
    if given && typed.is_empty() {
        let answer = Answer::Do(photos.to_vec(), Deed::Clear(field));
        out.push(Suggestion::of("None".into(), "", answer));
    }
    out
}

/// Groups that another one can go into: not itself, and none that is inside of it.
fn suggest_outer(known: &Fields, value: u32, inside: bool, text: &str) -> Vec<Suggestion> {
    let typed = text.trim();
    let small = typed.to_lowercase();
    let around = groups_around(known, fields::GROUP);
    let mut out = Vec::new();
    let mut same = false;
    for group in known.values_of(fields::GROUP) {
        let name = group.name.to_lowercase();
        same |= name == small;
        let fits = name.contains(&small) && !group_path(&around, group.id).contains(&value);
        if fits && around.get(&value) != Some(&group.id) && out.len() < MOST_ROWS - 1 {
            let answer = Answer::Nest(value, Some(group.name.clone()));
            out.push(Suggestion::of(group.name.clone(), "", answer));
        }
    }
    if !typed.is_empty() && !same {
        let answer = Answer::Nest(value, Some(typed.into()));
        out.push(Suggestion::of(typed.into(), "New group", answer));
    }
    if inside && typed.is_empty() {
        let label = "Not inside of another group".into();
        out.push(Suggestion::of(label, "", Answer::Nest(value, None)));
    }
    out
}

/// Those that a value can become part of.
fn suggest_merging(known: &Fields, value: u32, text: &str) -> Vec<Suggestion> {
    let small = text.trim().to_lowercase();
    let Some(own) = known.value(value) else {
        return Vec::new();
    };
    let others = known.values_of(own.field).into_iter();
    let others = others.filter(|other| other.id != value);
    let fitting = others.filter(|other| other.name.to_lowercase().contains(&small));
    let answer = |name: &str| Answer::Rename(value, name.into(), false);
    let out = fitting.map(|other| Suggestion::of(other.name.clone(), "", answer(&other.name)));
    out.collect()
}

/// People that are known, and a new one.
fn suggest_people(known: &Fields, faces: &[u32], text: &str) -> Vec<Suggestion> {
    let typed = text.trim();
    let small = typed.to_lowercase();
    let field = known.fields.iter().find(|field| field.name == PEOPLE_FIELD);
    let mut people = field.map_or(Vec::new(), |field| known.values_of(field.id));
    // Who is in many photos is in more of them.
    people.sort_by_key(|value| Reverse(value.photos.len()));
    let mut found: Vec<(u8, &str)> = people
        .iter()
        .filter_map(|value| Some((fit(&value.name, &value.name, &small)?, value.name.as_str())))
        .collect();
    found.sort_by_key(|(fit, _)| *fit);
    let answer = |name: &str| Answer::Faces(faces.to_vec(), name.into());
    let mut out: Vec<Suggestion> = found
        .into_iter()
        .map(|(_, name)| Suggestion::of(name.into(), "", answer(name)))
        .collect();
    let same = people
        .iter()
        .any(|value| value.name.to_lowercase() == small);
    if !typed.is_empty() && !same {
        // A name that is typed in full is meant, even if longer ones begin with it.
        let new = Suggestion::of(typed.into(), "New person", answer(typed));
        out.push(new);
    }
    out
}

/// The categories that photos can go into, and what is typed as a new one. Without photos only
/// that. What the search could not find by its name is refused.
fn suggest_categories(known: &Fields, photos: &Option<InPhotos>, text: &str) -> Vec<Suggestion> {
    let typed = text.trim();
    let small = typed.to_lowercase();
    let answer = |name: &str, new| Answer::Category {
        photos: photos.clone(),
        name: name.to_owned(),
        new,
    };
    let keywords = known.keywords();
    let own = known.fields.iter().filter(|field| {
        let other = field.id == fields::GROUP || Some(field.id) == keywords;
        photos.is_some() && !field.exclusive && !other
    });
    let mut out: Vec<Suggestion> = own
        .filter(|field| field.name.to_lowercase().contains(&small))
        .map(|field| Suggestion::of(field.name.clone(), "", answer(&field.name, false)))
        .collect();
    if typed.is_empty() || out.iter().any(|own| own.label.to_lowercase() == small) {
        return out;
    }
    let refused = |why: &str| Suggestion {
        answer: None,
        ..Suggestion::of(typed.to_owned(), why, Answer::Nothing)
    };
    let word = typed.chars().count() > 1 && typed.chars().all(char::is_alphabetic);
    out.push(if !word {
        refused("Use one word with letters only")
    } else if search_filters(known).contains(&small) {
        refused("This category is there already")
    } else {
        Suggestion::of(typed.to_owned(), "New category", answer(typed, true))
    });
    out
}

/// Those who are in all of the photos come first, then who is in many photos.
fn suggest_in(known: &Fields, photos: &InPhotos, category: &str, text: &str) -> Vec<Suggestion> {
    let typed = text.trim();
    let small = typed.to_lowercase();
    let field = known.fields.iter().find(|field| field.name == category);
    let people = field.map_or(Vec::new(), |field| known.values_of(field.id));
    let exists = people
        .iter()
        .any(|value| value.name.to_lowercase() == small);
    let mut found = Vec::new();
    for value in people {
        let Some(fit) = fit(&value.name, &value.name, &small) else {
            continue;
        };
        let (with, all) = (photos.with(value), photos.files.len());
        let given = with > 0 && (photos.same || with == all);
        let note = match with > 0 && !given {
            true => format!("In {with} of these {all} photos"),
            false => String::new(),
        };
        let suggestion = Suggestion {
            label: value.name.clone(),
            field: category.into(),
            value: value.name.clone(),
            new: false,
            given: given.then_some(value.id),
            note,
            answer: None,
            divided: false,
        };
        let order = (!given, fit, with == 0, Reverse(value.photos.len()));
        found.push((order, suggestion));
    }
    found.sort_by_key(|(order, _)| *order);
    let mut out: Vec<Suggestion> = found.into_iter().map(|(_, s)| s).collect();
    if !exists && !typed.is_empty() {
        out.push(Suggestion {
            label: String::new(),
            field: category.into(),
            value: typed.to_owned(),
            new: true,
            given: None,
            note: String::new(),
            answer: None,
            divided: false,
        });
    }
    out
}

/// Seconds of a text such as "+1h", "-30m" or "+1d2h30m".
fn parse_shift(text: &str) -> Option<i64> {
    let text: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let (sign, rest) = match text.strip_prefix('+') {
        Some(rest) => (1, rest),
        None => (-1, text.strip_prefix('-')?),
    };
    let mut sum: i64 = 0;
    let mut number = String::new();
    for c in rest.chars() {
        if c.is_ascii_digit() {
            number.push(c);
            continue;
        }
        let unit = match c.to_ascii_lowercase() {
            'd' => 86_400,
            'h' => 3_600,
            'm' => 60,
            's' => 1,
            _ => return None,
        };
        let count: i64 = std::mem::take(&mut number).parse().ok()?;
        sum = sum.checked_add(count.checked_mul(unit)?)?;
    }
    (number.is_empty() && sum != 0).then_some(sign * sum)
}

/// A shift, or the right time of the photo that was pointed at.
fn suggest_correction(
    photos: &[PhotoId],
    taken: Option<i64>,
    told: bool,
    text: &str,
) -> Vec<Suggestion> {
    // Without a time there is nothing to move, only one to give.
    let Some(taken) = taken else {
        return suggest_dates(photos, told, text);
    };
    let right = parse_time(text, taken).filter(|_| !text.trim().is_empty());
    let by = parse_shift(text).or(right.map(|right| right - taken));
    match by.filter(|by| *by != 0) {
        Some(by) => suggest_dates(photos, told, &shift_input(by)),
        None => suggest_dates(photos, told, ""),
    }
}

/// As `parse_shift` reads it.
fn shift_input(by: i64) -> String {
    let sign = if by < 0 { '-' } else { '+' };
    format!("{sign}{}s", by.unsigned_abs())
}

/// Trips first, and then groups that would become one.
fn suggest_trips(known: &Fields, photos: &InPhotos, text: &str) -> Vec<Suggestion> {
    let name = text.trim();
    let typed = name.to_lowercase();
    let answer = |name: &str| Answer::AddToTrip(photos.files.clone(), name.to_owned());
    let mut found = Vec::new();
    for value in known.values_of(fields::GROUP) {
        let Some(fit) = fit(&value.name, &value.name, &typed) else {
            continue;
        };
        let trip = value.trip.is_some();
        // Without photos, there is nothing to do with a trip.
        if trip && photos.files.is_empty() {
            continue;
        }
        let note = if trip {
            "Trip"
        } else {
            "Group, becomes a trip"
        };
        let last = std::cmp::Reverse(value.id);
        let suggestion = Suggestion::of(value.name.clone(), note, answer(&value.name));
        found.push(((!trip, fit, last), suggestion));
    }
    found.sort_by_key(|(order, _)| *order);
    let mut out: Vec<Suggestion> = found.into_iter().map(|(_, one)| one).collect();
    let exists = known.with_name(fields::GROUP, name).is_some();
    if !name.is_empty() && !exists && !photos.files.is_empty() {
        let label = format!("New trip “{name}”");
        out.push(Suggestion::of(label, "", answer(name)));
    }
    if out.is_empty() {
        let label = match photos.files.is_empty() {
            true => "Choose photos first, and add them to a trip in their menu",
            false => "Type a name for the first trip",
        };
        out.push(Suggestion::of(label.into(), "", Answer::Nothing));
    }
    out
}

fn suggest_towns(
    photos: &[PhotoId],
    near: &[(String, String, [i32; 2])],
    told: bool,
    text: &str,
) -> Vec<Suggestion> {
    let give = |at: Option<[i32; 2]>| Answer::Tell(photos.to_vec(), Telling::Place(at));
    let mut out: Vec<Suggestion> = Vec::new();
    if !text.trim().is_empty() {
        let towns = memories_engine::find_towns(text, MOST_TOWNS).into_iter();
        out.extend(towns.map(|(name, at)| Suggestion::of(name, "", give(Some(at)))));
        if out.is_empty() {
            let label = "No town begins like this".into();
            out.push(Suggestion::of(label, "", Answer::Search(text.into())));
        }
        return out;
    }
    if told {
        let label = "Not what I said before".into();
        out.push(Suggestion::of(label, "", give(None)));
    }
    let near = near.iter();
    out.extend(near.map(|(name, why, at)| Suggestion::of(name.clone(), why, give(Some(*at)))));
    if out.is_empty() {
        let label = "Type the name of a town".into();
        out.push(Suggestion::of(label, "", Answer::Search(String::new())));
    }
    out
}

fn suggest_dates(photos: &[PhotoId], told: bool, text: &str) -> Vec<Suggestion> {
    let mut out = Vec::new();
    if let Some(by) = parse_shift(text) {
        let which = match photos.len() {
            1 => "1 photo".to_owned(),
            count => format!("All {count} photos"),
        };
        let label = format!("{which} {}", shift_text(by));
        let answer = Answer::Tell(photos.to_vec(), Telling::Later(by));
        out.push(Suggestion::of(label, "", answer));
        return out;
    }
    // A day is enough for old photos.
    let whole = format!("{} 12:00", text.trim());
    match parse_time(text, 0).or_else(|| parse_time(&whole, 0)) {
        Some(taken) if !text.trim().is_empty() => {
            let label = match photos.len() {
                1 => format!("Taken {}", time_text(taken)),
                count => format!("{count} photos from {} on", time_text(taken)),
            };
            let answer = Answer::Tell(photos.to_vec(), Telling::Taken(Some(taken)));
            out.push(Suggestion::of(label, "", answer));
        }
        _ => {
            let label = "Please write it like 1998-07-04, or +1h to move all".into();
            out.push(Suggestion::of(label, "", Answer::Search(text.into())));
        }
    }
    if told {
        let answer = Answer::Tell(photos.to_vec(), Telling::Taken(None));
        out.push(Suggestion::of("Only what the files say".into(), "", answer));
    }
    out
}

fn seed() -> u64 {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    // Spread out, because clocks count in steps.
    since.map_or(0, |s| {
        (s.as_nanos() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 16
    })
}

/// What of an area can be seen.
fn within(rect: Rect, view: Option<Rect>) -> Rect {
    let Some(view) = view else {
        return rect;
    };
    let (x, y) = (rect.x.max(view.x), rect.y.max(view.y));
    let right = (rect.x + rect.w).min(view.x + view.w);
    let low = (rect.y + rect.h).min(view.y + view.h);
    Rect::new(x, y, (right - x).max(0.0), (low - y).max(0.0))
}

/// A line across with a small word in its middle.
fn divider(ui: &mut Widgets, left: f32, middle: f32, width: f32) {
    let s = ui.scale;
    let (word, size) = ("suggestions", 11.0 * s);
    let wide = ui.text.styled_width(word, size, Style::Italic);
    let at = [left + (width - wide) / 2.0, middle];
    let ink = alpha(ui.theme.ink, 0.6);
    ui.text
        .draw_styled(ui.shapes, word, at, size, ink, Style::Italic, false);
    let line = ((width - wide) / 2.0 - GAP * s).max(0.0);
    for x in [left, left + width - line] {
        let across = Rect::new(x, middle, line, s.max(1.0));
        ui.shapes.rounded(across, 0.0, alpha(ui.theme.ink, 0.2));
    }
}

fn suggest_forgetting() -> Vec<Suggestion> {
    let periods = [
        (Forget::Session, "Since the program started"),
        (Forget::Hour, "The last hour"),
        (Forget::Day, "The last day"),
        (Forget::Month, "The last month"),
        (Forget::Year, "The last year"),
        (Forget::All, "Everything"),
    ];
    let one =
        |(what, label): (Forget, &str)| Suggestion::of(label.into(), "", Answer::AskForget(what));
    periods.into_iter().map(one).collect()
}

impl Picker {
    pub fn new(purpose: Purpose, title: String, text: String, known: &Fields, touch: bool) -> Self {
        let mut picker = Self {
            purpose,
            title,
            text,
            all: false,
            suggestions: Vec::new(),
            recent: Vec::new(),
            selected: 0,
            list: Scroll::default(),
            list_area: Rect::default(),
            follow: false,
            several: false,
            keyboard: touch && !SYSTEM_KEYBOARD,
            summon: false,
            results: Results::default(),
            examples: Default::default(),
            seed: seed(),
            terms: Terms::new(known),
            fade: Fade::new(OPENING),
            idle: 0.0,
        };
        picker.renew(known);
        picker
    }

    pub fn begin_with(&mut self, recent: Vec<String>, known: &Fields) {
        self.recent = recent;
        self.renew(known);
    }

    pub fn is_search(&self) -> bool {
        self.purpose == Purpose::Search
    }

    /// What the text that was typed finds. It can be behind what is typed by now.
    /// What can be searched for in this library.
    pub fn show_examples(&mut self, examples: Arc<Vec<Example>>, known: &Fields) {
        self.examples = examples;
        self.renew(known);
    }

    /// None are shown now.
    pub fn needs_examples(&self) -> bool {
        self.examples.is_empty() || !self.text.trim().is_empty()
    }

    /// Whether this is one of those that are offered, not a step while typing.
    pub fn is_offered(&self, text: &str) -> bool {
        self.examples.iter().any(|example| example.text == text)
    }

    pub fn found(&mut self, scene: &Scene) {
        self.results = Results {
            text: scene.search.clone(),
            photos: scene.layout.groups.first().map_or(0, |all| all.count),
            partly: scene.partly,
            names: scene.hints.clone(),
        };
        self.renew(&scene.snapshot.fields);
    }

    /// Before anything is typed: the last search and the most frequent ones, then from the
    /// library a simple idea, one that narrows that down, and any other one.
    fn first_searches(&self) -> Vec<Suggestion> {
        let all = &self.examples;
        let mut used: Vec<&Example> = all.iter().filter(|e| e.times > 0).collect();
        let of = |example: &Example, note: String| {
            let answer = Answer::Search(example.text.clone());
            Suggestion::of(example.text.clone(), &note, answer)
        };
        let mut out = Vec::new();
        let last = used.iter().enumerate().max_by_key(|(_, e)| e.last);
        if let Some(at) = last.map(|(at, _)| at) {
            let last = used.remove(at);
            out.push(of(last, format!("Your last search · {}", last.note)));
        }
        // They are in the order of how often they came.
        out.extend(used.iter().map(|e| of(e, e.note.clone())));

        let ideas: Vec<&Example> = all.iter().filter(|e| e.times == 0).collect();
        let pick = |from: &[&Example], seed: u64| {
            let at = seed.checked_rem(from.len() as u64)?;
            Some(from[at as usize].clone())
        };
        let narrowing: Vec<&Example> = ideas
            .iter()
            .copied()
            .filter(|e| e.within.is_some())
            .collect();
        let complex = pick(&narrowing, self.seed);
        let within = complex.as_ref().and_then(|e| e.within.as_deref());
        let simple = ideas.iter().find(|e| Some(e.text.as_str()) == within);
        let others: Vec<&Example> = ideas
            .iter()
            .copied()
            .filter(|e| {
                Some(e.text.as_str()) != within && complex.as_ref().is_none_or(|c| c.text != e.text)
            })
            .collect();
        let random = pick(&others, self.seed / 7);
        let begin = out.len();
        let kinds = [
            ("Simple", simple.copied()),
            ("Complex", complex.as_ref()),
            ("Random", random.as_ref()),
        ];
        for (kind, idea) in kinds {
            if let Some(idea) = idea {
                out.push(of(idea, format!("{kind} · {}", idea.note)));
            }
        }
        // All others are there for those who go on.
        let shown = [simple.copied(), complex.as_ref(), random.as_ref()];
        let shown: Vec<&str> = shown.iter().flatten().map(|e| e.text.as_str()).collect();
        let more = ideas.iter().filter(|e| !shown.contains(&e.text.as_str()));
        out.extend(more.map(|e| of(e, e.note.clone())));
        if let Some(first) = out.get_mut(begin) {
            first.divided = true;
        }
        if all.iter().any(|e| e.times > 0) {
            let clear = "Clear search history…".into();
            out.push(Suggestion::of(clear, "", Answer::ClearHistory));
        }
        out
    }

    /// So many rows can be seen at once, if the window has room for them. The others are
    /// scrolled to.
    fn most_rows(&self) -> usize {
        match self.is_search() && self.text.trim().is_empty() {
            true => MOST_SEARCH_ROWS,
            false => MOST_ROWS,
        }
    }

    fn suggest_searches(&self) -> Vec<Suggestion> {
        if self.text.trim().is_empty() {
            return self.first_searches();
        }
        let known = self.results.text == self.text;
        let show = match self.results.photos {
            _ if !known => "Show what is found".into(),
            0 => "Nothing found".into(),
            1 => "Show 1 photo".into(),
            count => format!("Show {count} photos"),
        };
        let note = match known && self.results.partly {
            true => "None has all of the words",
            false => "",
        };
        let mut out = vec![Suggestion::of(show, note, Answer::Found)];
        if let Some((text, name)) = self.terms.corrected(&self.text) {
            let label = format!("Did you mean {name}:?");
            let note = "This category does not exist";
            out.push(Suggestion::of(label, note, Answer::Search(text)));
        }
        if let Some(word) = self.terms.unknown(&self.text) {
            let mut letters = word.chars();
            let first = letters.next().into_iter().flat_map(char::to_uppercase);
            let name: String = first.chain(letters).collect();
            let answer = Answer::Category {
                photos: None,
                name: name.clone(),
                new: true,
            };
            let label = format!("New category “{name}”");
            out.push(Suggestion::of(label, "To put photos into", answer));
        }
        // What the user has searched for before and begins like this.
        let small = self.text.trim_start().to_lowercase().replace('"', "");
        let habits = self.examples.iter().filter(|example| {
            let own = example.text.to_lowercase().replace('"', "");
            example.times > 0 && own.starts_with(&small) && own != small.trim_end()
        });
        for example in habits.take(2) {
            let answer = Answer::Search(example.text.clone());
            out.push(Suggestion::of(example.text.clone(), &example.note, answer));
        }
        // Names in frequent searches come first.
        let used = |name: &str| -> u32 {
            let name = name.to_lowercase();
            let with = self.examples.iter();
            let with = with.filter(|example| example.text.to_lowercase().contains(&name));
            with.map(|example| example.times).sum()
        };
        let mut names: Vec<&Hint> = self.results.names.iter().collect();
        names.sort_by_cached_key(|hint| Reverse(used(&hint.name)));
        // A filter that begins like the last word.
        let start = self.text.rfind(|c: char| !c.is_alphanumeric());
        let start = start.map_or(0, |at| {
            at + self.text[at..].chars().next().map_or(0, char::len_utf8)
        });
        let word = self.text[start..].to_lowercase();
        let quoted = self.text.matches('"').count() % 2 == 1;
        let filter = MEANINGS.iter().filter(|(name, _)| {
            name.starts_with(&word) || *name == "color" && "colour".starts_with(&word)
        });
        for (name, note) in filter
            .filter(|_| word.chars().count() > 1 && !quoted)
            .take(2)
        {
            let text = format!("{}{name}:", &self.text[..start]);
            let label = format!("{name}:");
            out.push(Suggestion::of(label, note, Answer::Search(text)));
        }
        for hint in names.into_iter().filter(|_| known) {
            let text = complete_search(&self.text, &hint.filter, &hint.name);
            let filter = match hint.filter.as_str() {
                "" => String::new(),
                filter => format!("{filter}: "),
            };
            let label = match hint.all {
                true => format!("{filter}all with {}  ·  {}", hint.name, hint.count),
                false => format!("{filter}{}  ·  {}", hint.name, hint.count),
            };
            // It would change nothing.
            if text.trim() != self.text.trim() {
                out.push(Suggestion::of(label, "", Answer::Search(text)));
            }
        }
        let save = "Save as a group that fills itself".into();
        let mut save = Suggestion::of(save, "", Answer::AskName(self.text.trim().into()));
        save.new = true;
        out.push(save);
        out
    }

    /// The text or the known names have changed.
    pub fn renew(&mut self, known: &Fields) {
        self.suggestions = match &self.purpose {
            Purpose::Assign(photos) => suggest(known, photos, &self.recent, &self.text),
            Purpose::Trip(photos) => suggest_trips(known, photos, &self.text),
            Purpose::Place(photos, near, told) => suggest_towns(photos, near, *told, &self.text),
            Purpose::Keywords(target) => suggest_keywords(known, &self.text, target),
            Purpose::People(photos) => suggest_in(known, photos, PEOPLE_FIELD, &self.text),
            Purpose::Category(photos) => suggest_categories(known, photos, &self.text),
            Purpose::InCategory(photos, name) => suggest_in(known, photos, name, &self.text),
            Purpose::Clock(wrong) => suggest_times(wrong, &self.text),
            Purpose::Camera(photos, names, told) => {
                suggest_cameras(photos, names, *told, &self.text)
            }
            Purpose::Nest(value, inside) => suggest_outer(known, *value, *inside, &self.text),
            Purpose::MergeInto(value) => suggest_merging(known, *value, &self.text),
            Purpose::Faces(faces) => suggest_people(known, faces, &self.text),
            Purpose::Taken(photos, told) => suggest_dates(photos, *told, &self.text),
            Purpose::Time(photos, taken, told) => {
                suggest_correction(photos, *taken, *told, &self.text)
            }
            Purpose::Search => self.suggest_searches(),
            Purpose::ForgetSearches => suggest_forgetting(),
            Purpose::Lens(photos, names, told) => suggest_lenses(photos, names, *told, &self.text),
            Purpose::Status(photos, field, given) => {
                let field = (*field, fields::STATUS);
                suggest_status(known, photos, field, *given, &self.text)
            }
            Purpose::DeviceName(photos, field, given) => {
                let field = (*field, fields::DEVICE_NAME);
                suggest_status(known, photos, field, *given, &self.text)
            }
            Purpose::Rename(_) | Purpose::SaveSearch(_) | Purpose::Note(_) => Vec::new(),
        };
        self.selected = self.selected.min(self.suggestions.len().saturating_sub(1));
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

    /// Returns whether it is still moving.
    pub fn update(&mut self, seconds: f64) -> bool {
        self.idle += seconds;
        let coasting = self.list.update(seconds);
        self.fade.update(seconds) || coasting
    }

    pub fn typed(&mut self, text: &str, known: &Fields) {
        if self.all {
            self.text.clear();
        }
        let mut letters = text.chars().filter(|c| !c.is_control());
        match (letters.next(), letters.next()) {
            (Some(letter), None) if self.is_search() => add_letter(&mut self.text, letter),
            (first, second) => self
                .text
                .extend(first.into_iter().chain(second).chain(letters)),
        }
        let longest = match self.purpose {
            Purpose::Note(_) => LONGEST_NOTE,
            Purpose::Search => LONGEST_SEARCH,
            _ => LONGEST,
        };
        self.text = self.text.chars().take(longest).collect();
        self.edited(known);
    }

    pub fn erase(&mut self, known: &Fields) {
        match self.all {
            true => self.text.clear(),
            false => erase_last(&mut self.text),
        }
        self.edited(known);
    }

    pub fn erase_word(&mut self, known: &Fields) {
        match self.all {
            true => self.text.clear(),
            false => erase_word(&mut self.text),
        }
        self.edited(known);
    }

    pub fn set_text(&mut self, text: String, known: &Fields) {
        self.text = text;
        self.edited(known);
    }

    /// For the next name.
    pub fn clear(&mut self, known: &Fields) {
        self.text.clear();
        self.edited(known);
    }

    fn edited(&mut self, known: &Fields) {
        (self.selected, self.idle, self.all) = (0, 0.0, false);
        self.list.rewind();
        self.renew(known);
    }

    /// The suggestions, if this is on them and not all of them fit.
    pub fn list_at(&mut self, at: Point) -> Option<&mut Scroll> {
        let on_it = self.is_open() && self.list_area.contains(at) && self.list.can_move();
        on_it.then_some(&mut self.list)
    }

    /// Selects all of the text, or nothing.
    pub fn select_text(&mut self, all: bool) {
        self.all = all && !self.text.is_empty();
    }

    /// Puts a text there that may have several lines.
    pub fn paste(&mut self, text: &str, known: &Fields) {
        let words: Vec<&str> = text.split(char::is_control).collect();
        self.typed(words.join(" ").trim(), known);
    }

    /// Moves the selection by one.
    pub fn select(&mut self, down: bool) {
        let count = self.suggestions.len().max(1);
        let step = if down { 1 } else { count - 1 };
        self.selected = (self.selected + step) % count;
        self.follow = true;
    }

    /// Takes over the selected suggestion as text.
    pub fn complete(&mut self, known: &Fields) {
        if self.is_search() {
            // On to the second number.
            let first = matches!(dimensions(&self.text), Some((width, None)) if !width.is_empty());
            if first && self.selected == 0 {
                self.text.push('x');
                return self.edited(known);
            }
            // The first one only shows what there is.
            let mut rows = self.suggestions.iter().skip(self.selected.max(1));
            if let Some(Answer::Search(text)) = rows.next().and_then(|row| row.answer.clone()) {
                self.set_text(text, known);
            }
            return;
        }
        if let Some(chosen) = self.suggestions.get(self.selected).filter(|s| !s.new) {
            self.text.clone_from(&chosen.label);
            self.edited(known);
        }
    }

    /// What [`Picker::complete`] would add to the text of a search, if that only goes on.
    pub fn rest(&self) -> Option<String> {
        if self.text.trim().is_empty() {
            return None;
        }
        let row = self.suggestions.get(self.selected.max(1))?;
        let Some(Answer::Search(whole)) = &row.answer else {
            return None;
        };
        // Names of several words get quotation marks, which nobody has to type.
        let plain = |text: &str| text.replace('"', "");
        let (typed, whole) = (plain(&self.text), plain(whole));
        let mut letters = whole.char_indices();
        for typed in typed.chars() {
            let (_, own) = letters.next()?;
            if !own.to_lowercase().eq(typed.to_lowercase()) {
                return None;
            }
        }
        let rest = letters.next().map(|(at, _)| whole[at..].trim_end())?;
        (!rest.is_empty()).then(|| rest.to_owned())
    }

    /// What the Enter key stands for.
    pub fn answer(&self) -> Option<Answer> {
        self.answer_with(self.selected)
    }

    fn answer_with(&self, row: usize) -> Option<Answer> {
        self.answer_for(row, self.several)
    }

    /// `more` if others follow. Then one that is there already is taken away.
    fn answer_for(&self, row: usize, more: bool) -> Option<Answer> {
        match &self.purpose {
            Purpose::Assign(photos) => {
                let chosen = self.suggestions.get(row)?;
                let photos = photos.files.clone();
                Some(match chosen.given.filter(|_| more) {
                    Some(value) => Answer::Unassign(photos, value),
                    None => Answer::Assign {
                        photos,
                        field: chosen.field.clone(),
                        value: chosen.value.clone(),
                        more,
                    },
                })
            }
            Purpose::Keywords(target) => {
                let chosen = self.suggestions.get(row)?;
                let target = target.clone();
                Some(match chosen.given {
                    Some(value) => Answer::RemoveKeyword(target, value),
                    None => Answer::AddKeyword(target, chosen.value.clone()),
                })
            }
            Purpose::People(photos) => {
                let chosen = self.suggestions.get(row)?;
                let files = photos.files.clone();
                Some(match chosen.given {
                    Some(value) => Answer::RemovePerson(files, value),
                    None => Answer::AddPerson(files, chosen.value.clone()),
                })
            }
            Purpose::InCategory(photos, category) => {
                let chosen = self.suggestions.get(row)?;
                let (files, name) = (photos.files.clone(), chosen.value.clone());
                Some(match chosen.given {
                    Some(value) => Answer::RemovePerson(files, value),
                    None => Answer::AddToCategory(files, category.clone(), name),
                })
            }
            Purpose::Search
            | Purpose::Trip(_)
            | Purpose::Place(..)
            | Purpose::Category(_)
            | Purpose::ForgetSearches
            | Purpose::Clock(_)
            | Purpose::Camera(..)
            | Purpose::Nest(..)
            | Purpose::MergeInto(..)
            | Purpose::Faces(..)
            | Purpose::Lens(..)
            | Purpose::Status(..)
            | Purpose::DeviceName(..)
            | Purpose::Taken(..)
            | Purpose::Time(..) => self.suggestions.get(row)?.answer.clone(),
            // An empty one takes it away.
            Purpose::Note(photos) => Some(Answer::Note(photos.clone(), self.text.clone())),
            Purpose::SaveSearch(text) => {
                let name = self.text.trim();
                (!name.is_empty()).then(|| Answer::SaveSearch(text.clone(), name.to_owned(), false))
            }
            Purpose::Rename(value) => {
                let name = self.text.trim();
                (!name.is_empty()).then(|| Answer::Rename(*value, name.to_owned(), false))
            }
        }
    }

    /// Only a text, without anything to choose from.
    fn is_alone(&self) -> bool {
        matches!(
            self.purpose,
            Purpose::Rename(_) | Purpose::SaveSearch(_) | Purpose::Note(_)
        )
    }

    /// Letters, digits and signs on the screen, for those who have no other keyboard.
    fn letters(&self) -> &'static str {
        if matches!(self.purpose, Purpose::Clock(_) | Purpose::Taken(..)) {
            "0123456789-:"
        } else if self.is_search() {
            "abcdefghijklmnopqrstuvwxyz0123456789:-!.,<>()★"
        } else {
            "abcdefghijklmnopqrstuvwxyz0123456789:"
        }
    }

    /// How many keys fit beside each other, with space and erase, and how many rows.
    fn key_grid(&self, inner: f32, s: f32) -> (usize, usize) {
        let row = TARGET * s;
        let columns = ((inner + 4.0 * s) / (row + 4.0 * s)).floor().max(1.0) as usize;
        let count = self.letters().chars().count() + 2;
        let rows = if self.keyboard {
            count.div_ceil(columns)
        } else {
            0
        };
        (columns, rows)
    }

    fn keys_height(&self, inner: f32, s: f32) -> f32 {
        self.key_grid(inner, s).1 as f32 * (TARGET + 4.0) * s
    }

    /// What the search needs of the height, with a few of the suggestions.
    pub fn least_height(&self, inner: f32, s: f32) -> f32 {
        let pinned = self.pinned().is_some() as usize;
        let rows = 1 + self.suggestions.len().min(FEWEST_ROWS + pinned);
        rows as f32 * (TARGET + GAP) * s + DIVIDER * s + self.keys_height(inner, s)
    }

    /// The suggestions are not drawn now, so nothing can scroll them.
    pub fn hide_suggestions(&mut self) {
        self.list_area = Rect::default();
    }

    /// The search as a part of something else, in this height.
    /// Nothing outside of `view` is visible. Returns what was chosen by tapping, and where
    /// it ends.
    pub fn draw_search(
        &mut self,
        ui: &mut Widgets,
        [left, y, inner]: [f32; 3],
        height: f32,
        view: Rect,
        known: &Fields,
    ) -> (Option<Answer>, f32) {
        let s = ui.scale;
        let row = (TARGET + GAP) * s;
        self.draw_field(ui, Rect::new(left, y, inner, TARGET * s));
        self.draw_suggestions(ui, [left, y + row, inner], height - row, view, known)
    }

    /// The same without the text box, which [`Picker::draw_field`] draws at another place.
    pub fn draw_suggestions(
        &mut self,
        ui: &mut Widgets,
        [left, y, inner]: [f32; 3],
        height: f32,
        view: Rect,
        known: &Fields,
    ) -> (Option<Answer>, f32) {
        let s = ui.scale;
        let room = height - self.keys_height(inner, s);
        let (answer, used) = self.draw_rows(ui, [left, y, inner], room, Some(view));
        let y = y + used;
        self.draw_keys(ui, left, y, inner, known);
        (answer, y + self.keys_height(inner, s))
    }

    /// Whether the keyboard of the system was asked for since the last call.
    pub fn take_summon(&mut self) -> bool {
        std::mem::take(&mut self.summon)
    }

    /// There is a keyboard after all, so none is drawn.
    pub fn typed_with_keys(&mut self) {
        self.keyboard = false;
    }

    /// Where text is typed. Returns whether it was tapped.
    pub fn draw_field(&mut self, ui: &mut Widgets, field: Rect) -> bool {
        let s = ui.scale;
        let (left, inner) = (field.x, field.w);
        let tapped = ui.target(FIELD, field).0;
        if tapped {
            if SYSTEM_KEYBOARD {
                self.summon = true;
            } else {
                // For those who have no other keyboard.
                self.keyboard = !self.keyboard;
            }
        }
        let theme = ui.theme;
        ui.shapes.bordered(
            field,
            10.0 * s,
            alpha(theme.ink, 0.06),
            1.5 * s,
            theme.accent,
        );
        let (size, middle) = (16.0 * s, field.center()[1]);
        let search = self.is_search();
        let room = inner - 28.0 * s;
        // The end stays visible, because that is where letters are added.
        let plain = ui.text.width(&self.text, size);
        let more = match search {
            true => self.terms.width(ui.text, &self.text, size, s) - plain,
            false => 0.0,
        };
        let most = (room - more).max(room / 2.0);
        let shown_text = ui.text.last_part(&self.text, size, most);
        let mut end = ui.text.width(shown_text, size);
        let text_x = left + 12.0 * s;
        if shown_text.is_empty() {
            let hint = match self.purpose {
                Purpose::Rename(_) => "New name",
                Purpose::SaveSearch(_) => "Name of the group",
                Purpose::Search => "Places, dates, cameras, tags, stars…",
                Purpose::ForgetSearches => "Choose how far back",
                Purpose::Keywords(_) => "Tag, also a new one",
                Purpose::People(_) | Purpose::InCategory(..) => "Name, also a new one",
                Purpose::Category(Some(_)) => "Category, also a new one",
                Purpose::Category(None) => "One word, such as Cosplayer",
                Purpose::Clock(_) => "Date and time",
                Purpose::Camera(..) => "Name of the camera",
                Purpose::Nest(..) => "Name of the group around it",
                Purpose::MergeInto(..) | Purpose::Faces(..) => "Name",
                Purpose::Taken(..) => "Such as 1998-07-04 14:30",
                Purpose::Lens(..) => "Name, or for example canon 50mm",
                Purpose::Note(_) => "Only in the library, never in the file",
                Purpose::Time(..) => "The right time, or a shift such as +1h",
                Purpose::Status(..) => "Name, also a new one",
                Purpose::DeviceName(..) => "Such as Anna's iPhone 13",
                Purpose::Trip(ref photos) if photos.files.is_empty() => "Name of the group",
                Purpose::Trip(_) => "Name of the trip, also a new one",
                Purpose::Place(..) => "Name of a town",
                Purpose::Assign(_) => "Name of the group, also a new one",
            };
            ui.label(hint, text_x + 4.0 * s, middle, room, 15.0, 0.5);
        }
        if self.all {
            let wide = match search {
                true => self.terms.width(ui.text, shown_text, size, s),
                false => end,
            };
            let edge = 3.0 * s;
            let wide = (wide + 2.0 * edge).min(field.x + field.w - text_x);
            let back = Rect::new(text_x - edge, middle - 13.0 * s, wide, 26.0 * s);
            ui.shapes.rounded(back, 4.0 * s, alpha(theme.accent, 0.35));
        }
        if shown_text.is_empty() {
        } else if search {
            let at = [text_x, middle];
            let x = self.terms.draw(ui, shown_text, at, 16.0, room + 8.0 * s);
            end = x - text_x;
            // What is to be filled in, or what the Tab key would add.
            let blanks = blanks(&self.text).filter(|_| self.selected == 0);
            if let Some(rest) = blanks.map(str::to_owned).or_else(|| self.rest()) {
                let left = (room - end - 4.0 * s).max(0.0);
                let rest = ui.text.fitted(&rest, size, left);
                let ink = alpha(theme.ink, 0.45);
                ui.text
                    .draw(ui.shapes, &rest, x + 2.0 * s, middle, size, ink);
            }
        } else {
            ui.text
                .draw(ui.shapes, shown_text, text_x, middle, size, theme.ink);
        }
        if self.idle % 1.0 < 0.55 {
            let line = Rect::new(text_x + end + s, middle - 10.0 * s, 2.0 * s, 20.0 * s);
            ui.shapes.rounded(line, s, theme.accent);
        }
        tapped
    }

    /// The last row, if it does something else than the others. It stays below them, so that
    /// nobody has to scroll to it.
    fn pinned(&self) -> Option<usize> {
        let last = self.suggestions.last()?;
        let other = matches!(last.answer, Some(Answer::ClearHistory | Answer::AskName(_)));
        (other && self.is_search()).then(|| self.suggestions.len() - 1)
    }

    /// The suggestions in this height, or in less if that is enough. More of them can be
    /// scrolled. Also returns the height.
    fn draw_rows(
        &mut self,
        ui: &mut Widgets,
        [left, y, inner]: [f32; 3],
        room: f32,
        view: Option<Rect>,
    ) -> (Option<Answer>, f32) {
        let s = ui.scale;
        let (gap, row) = (GAP * s, TARGET * s);
        self.list_area = Rect::default();
        if self.is_alone() {
            let saving = !matches!(self.purpose, Purpose::Rename(_));
            let label = if saving { "Save" } else { "Rename" };
            let clicked = ui.button(ROWS, Rect::new(left, y, inner, row), None, label, true);
            let answer = clicked.then(|| self.answer_with(0)).flatten();
            return (answer, row + gap);
        }
        let pinned = self.pinned();
        let count = pinned.unwrap_or(self.suggestions.len());
        let extra = |one: &Suggestion| if one.divided { DIVIDER * s } else { 0.0 };
        // Where each of them ends.
        let mut content = 0.0;
        let ends: Vec<f32> = self.suggestions[..count]
            .iter()
            .map(|one| {
                content += row + gap + extra(one);
                content
            })
            .collect();
        let below = if pinned.is_some() { row + gap } else { 0.0 };
        let window = content.min((room - below).max(row + gap));
        self.list.fit(content, window);
        if std::mem::take(&mut self.follow) {
            if let Some(end) = ends.get(self.selected) {
                self.list.show(end - row - gap, *end, window);
            }
        }
        let start = self.list.start(y);
        let area = Rect::new(left, y, inner, window);
        self.list_area = area;
        let moves = self.list.can_move();
        if moves {
            // With what a row grows when it is hovered.
            let edge = 4.0 * s;
            let around = Rect::new(left - edge, y - gap / 2.0, inner + 2.0 * edge, window);
            ui.clip(Some(within(around, view)));
        }
        let mut answer = None;
        for (at, end) in ends.iter().enumerate() {
            let top = start + end - row - gap;
            let above = extra(&self.suggestions[at]);
            // Those that only a line of would be visible cannot be tapped either.
            if top + row <= y || top - above >= y + window - gap {
                continue;
            }
            if above > 0.0 {
                divider(ui, left, top - above / 2.0 - gap / 2.0, inner);
            }
            answer = answer.or(self.draw_row(ui, at, Rect::new(left, top, inner, row)));
        }
        if moves {
            let (from, to) = self.list.part(content, window);
            let edge = left + inner + 1.0 * s;
            let bar = Rect::new(edge, y + from * window, 3.0 * s, (to - from) * window);
            ui.shapes.rounded(bar, 1.5 * s, alpha(ui.theme.ink, 0.35));
            ui.clip(view);
        }
        if let Some(at) = pinned {
            let rect = Rect::new(left, y + window, inner, row);
            answer = answer.or(self.draw_row(ui, at, rect));
        }
        (answer, window + below)
    }

    /// Returns what it stands for, if it was tapped.
    fn draw_row(&mut self, ui: &mut Widgets, at: usize, rect: Rect) -> Option<Answer> {
        let s = ui.scale;
        let id = match ROWS + at as u64 {
            id if id.0 < KEYS.0 => id,
            _ => LATER_ROWS + at as u64,
        };
        // The same as with the Control key, for a finger.
        let mut rect = rect;
        if matches!(self.purpose, Purpose::Assign(_)) {
            let side = TARGET * s;
            rect.w -= side + GAP * s;
            let own = Rect::new(rect.x + rect.w + GAP * s, rect.y, side, side);
            let given = self.suggestions[at].given.is_some();
            let icon = if given { Icon::Check } else { Icon::Plus };
            if ui.icon_field(MORE_ROWS + at as u64, own, icon) {
                return self.answer_for(at, true);
            }
        }
        let suggestion = &self.suggestions[at];
        let label = match suggestion {
            s if s.given.is_some() => format!("✓  {}", s.label),
            s if !s.new || s.answer.is_some() => s.label.clone(),
            s if ["Group", fields::KEYWORD].contains(&s.field.as_str()) => {
                format!("Create “{}”", s.value)
            }
            s if matches!(self.purpose, Purpose::People(_)) => {
                format!("New person “{}”", s.value)
            }
            s => format!("Create “{}” in “{}”", s.value, s.field),
        };
        let icon = suggestion.new.then_some(Icon::Plus);
        let search = matches!(suggestion.answer, Some(Answer::Search(_)));
        if search && self.is_search() {
            // As it looks where it is typed.
            let (clicked, reaction) = ui.target(id, rect);
            let (rect, highlight) = ui.alive(rect, reaction);
            let fill = alpha(ui.theme.ink, 0.08 + highlight);
            let line = if at == self.selected { 1.5 * s } else { 0.0 };
            ui.shapes
                .bordered(rect, 12.0 * s, fill, line, ui.theme.accent);
            let (x, room) = (rect.x + 14.0 * s, rect.w - 28.0 * s);
            let center = rect.center()[1];
            let up = if suggestion.note.is_empty() {
                0.0
            } else {
                9.0 * s
            };
            self.terms.draw(ui, &label, [x, center - up], 14.0, room);
            if !suggestion.note.is_empty() {
                ui.label(&suggestion.note, x, center + 13.0 * s, room, 11.0, 0.7);
            }
            return clicked.then(|| self.answer_with(at)).flatten();
        }
        let clicked = if suggestion.note.is_empty() {
            ui.button(id, rect, icon, &label, at == self.selected)
        } else {
            ui.choice(id, rect, &label, &suggestion.note)
        };
        clicked.then(|| self.answer_with(at)).flatten()
    }

    /// Letters to tap.
    fn draw_keys(&mut self, ui: &mut Widgets, left: f32, y: f32, inner: f32, known: &Fields) {
        if !self.keyboard {
            return;
        }
        let s = ui.scale;
        let row = TARGET * s;
        let (columns, _) = self.key_grid(inner, s);
        let letters = self.letters();
        let step = row + 4.0 * s;
        let wide = (inner + 4.0 * s) / columns as f32;
        let place = |i: usize| {
            let (column, line) = (i % columns, i / columns);
            let x = left + column as f32 * wide;
            Rect::new(x, y + line as f32 * step, wide - 4.0 * s, row)
        };
        // Names usually start with capital letters.
        let capital = self.text.chars().last().is_none_or(char::is_whitespace);
        let mut typed = None;
        for (i, letter) in letters.chars().enumerate() {
            let letter = if capital {
                letter.to_ascii_uppercase()
            } else {
                letter
            };
            let label = letter.to_string();
            if ui.button(KEYS + i as u64, place(i), None, &label, false) {
                typed = Some(label);
            }
        }
        let count = letters.chars().count();
        if ui.button(KEYS + count as u64, place(count), None, "␣", false) {
            typed = Some(" ".into());
        }
        let erase = place(count + 1);
        if ui.icon_button(KEYS + count as u64 + 1, erase, Icon::Erase) {
            self.erase(known);
        }
        if let Some(text) = typed {
            self.typed(&text, known);
        }
    }

    /// Everything but the search, as a question of its own. Returns what was chosen by
    /// tapping.
    pub fn draw(&mut self, ui: &mut Widgets, inside: Rect, known: &Fields) -> Option<Answer> {
        let Rect { w, h, .. } = inside;
        let s = ui.scale;
        let (gap, row, padding) = (GAP * s, TARGET * s, PADDING * s);
        let width = (WIDTH * s).min(w - 2.0 * padding);
        let inner = width - 2.0 * padding;
        let (_, key_rows) = self.key_grid(inner, s);
        let keys = key_rows as f32 * (row + 4.0 * s);
        let top = padding + 2.0 * (row + gap);
        let room = ((h - 2.0 * padding - top - keys) / (row + gap))
            .floor()
            .max(1.0) as usize;
        let visible = if self.is_alone() {
            1
        } else {
            self.suggestions.len().min(room).min(self.most_rows())
        };
        let height = top + visible as f32 * (row + gap) + keys + padding - gap;
        let area = Rect::new(
            inside.x + (w - width) / 2.0,
            inside.y + ((h - height) * 0.3).max(0.0),
            width,
            height,
        );
        ui.inert = !self.fade.is_open();
        let shown = self.fade.shown();
        ui.shapes.effect(Effect {
            origin: [area.x + width / 2.0, area.y],
            scale: 0.9 + 0.1 * shown,
            opacity: shown,
            turn: 0.0,
        });
        ui.surface(area, 16.0);
        let left = area.x + padding;
        let mut y = area.y + padding / 2.0;
        ui.label(&self.title, left, y + row / 2.0, inner - row, 15.0, 0.85);
        let close = Rect::new(area.x + width - padding / 2.0 - row, y, row, row);
        if ui.icon_button(CLOSE, close, Icon::Close) {
            self.close();
        }
        y += row + gap;

        let field = Rect::new(left, y, inner, row);
        self.draw_field(ui, field);
        y += row + gap;
        let rows = visible as f32 * (row + gap);
        let answer = match visible {
            0 => None,
            _ => self.draw_rows(ui, [left, y, inner], rows, None).0,
        };
        y += rows;

        self.draw_keys(ui, left, y, inner, known);
        ui.shapes.effect(Effect::NONE);
        ui.inert = false;
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use memories_engine::Field;

    #[test]
    fn a_resolution_has_two_numbers_to_fill_in() {
        let typed = |letters: &str| {
            let mut text = String::new();
            letters.chars().for_each(|c| add_letter(&mut text, c));
            text
        };
        for (letters, text, rest) in [
            ("resolution:", "resolution:", Some("width x height")),
            ("rome res>=", "rome res>=", Some("width x height")),
            ("resolution:1920", "resolution:1920", Some(" x height")),
            ("resolution:1920 ", "resolution:1920x", Some("height")),
            ("resolution:1920×", "resolution:1920x", Some("height")),
            ("resolution:1920 x", "resolution:1920x", Some("height")),
            ("resolution:1920 1080", "resolution:1920x1080", None),
            ("resolution:19 10 rome", "resolution:19x10 rome", None),
            // Only one of them.
            ("resolution:1920  rome", "resolution:1920 rome", None),
            ("resolution:1920 rome", "resolution:1920 rome", None),
            ("resolution:4k rome", "resolution:4k rome", None),
            ("width:1920 x", "width:1920 x", None),
        ] {
            assert_eq!(typed(letters), text, "{letters}");
            assert_eq!(blanks(&typed(letters)), rest, "{letters}");
        }
    }

    fn known() -> Fields {
        let field = |id, name: &str, exclusive| Field {
            id,
            name: name.into(),
            exclusive,
        };
        let value = |id, field, name: &str| Value {
            id,
            field,
            name: name.into(),
            photos: Default::default(),
            things: Default::default(),
            color: 0,
            number: 0,
            emblem: 0,
            trip: None,
            unions: Default::default(),
        };
        Fields {
            fields: vec![
                field(1, "Group", false),
                field(3, "Color", true),
                field(4, "Person", false),
            ],
            values: vec![
                value(1, 1, "Trip to Rome"),
                value(2, 1, "Romance"),
                value(3, 3, "Red"),
                value(4, 4, "Roman"),
            ],
        }
    }

    #[test]
    fn tags_have_a_field_and_groups_do_not() {
        let pair = |a: &str, b: &str| Some((a.to_owned(), b.to_owned()));
        assert_eq!(parse(" Rome 2024 "), pair("Group", "Rome 2024"));
        assert_eq!(parse("Person:  Anna B"), pair("Person", "Anna B"));
        assert_eq!(parse("Dinner 18:30"), pair("Group", "Dinner 18:30"));
        assert_eq!(parse("Person:"), pair("Group", "Person:"));
        assert_eq!(parse("  "), None);
    }

    #[test]
    fn keywords_can_be_given_and_taken_away() {
        let mut known = known();
        known.fields.push(Field {
            id: 9,
            name: "Keyword".into(),
            exclusive: false,
        });
        for (id, name, thing) in [
            (10, "Beach", ""),
            (11, "Sea: calm", "day=5"),
            (12, "Sun", ""),
        ] {
            known.values.push(Value {
                id,
                field: 9,
                name: name.into(),
                photos: Default::default(),
                things: std::sync::Arc::new(vec![Thing::Search(thing.to_owned())]),
                color: 0,
                number: 0,
                emblem: 0,
                trip: None,
                unions: Default::default(),
            });
        }
        let target = Target::Thing(Thing::Search("day=5".into()));
        let purpose = Purpose::Keywords(target.clone());
        let mut picker = Picker::new(purpose, "Keywords".into(), String::new(), &known, false);
        let labels = |picker: &Picker| -> Vec<String> {
            let names = picker.suggestions.iter().map(|s| s.value.clone());
            names.collect()
        };
        // What it has is first, and nothing but keywords.
        assert_eq!(labels(&picker), ["Sea: calm", "Beach", "Sun"]);
        let gone = Answer::RemoveKeyword(target.clone(), 11);
        assert_eq!(picker.answer(), Some(gone));
        picker.select(true);
        let add = |name: &str| Some(Answer::AddKeyword(target.clone(), name.into()));
        assert_eq!(picker.answer(), add("Beach"));
        picker.typed("sea", &known);
        assert_eq!(labels(&picker), ["Sea: calm", "sea"]);
        picker.typed(": rough ", &known);
        assert_eq!(picker.answer(), add("sea: rough"));
        picker.clear(&known);
        picker.typed("BEACH", &known);
        assert_eq!(labels(&picker), ["Beach"], "not a second one");
    }

    #[test]
    fn the_filter_for_colors_is_offered_in_both_spellings() {
        let known = known();
        for typed in ["col", "color", "colou"] {
            let title = "Search".to_owned();
            let mut picker = Picker::new(Purpose::Search, title, String::new(), &known, false);
            picker.typed(typed, &known);
            let found = |s: &Suggestion| s.answer == Some(Answer::Search("color:".into()));
            assert!(picker.suggestions.iter().any(found), "{typed}");
        }
    }

    #[test]
    fn frequent_searches_complete_what_is_typed() {
        let known = known();
        let example = |text: &str, times| Example {
            text: text.into(),
            note: String::new(),
            times,
            last: times as u64,
            within: None,
        };
        let title = "Search".to_owned();
        let mut picker = Picker::new(Purpose::Search, title, String::new(), &known, false);
        let all = vec![
            example("rome 2023", 5),
            example("Romeo", 2),
            example("\"New York\"", 1),
            example("is:portrait", 0),
        ];
        picker.show_examples(Arc::new(all), &known);
        // The last one, the other two, an idea, and clearing.
        assert_eq!(picker.suggestions.len(), 5);
        assert_eq!(picker.rest(), None, "nothing is typed");
        picker.set_text("Ro".into(), &known);
        assert_eq!(picker.rest().as_deref(), Some("me 2023"));
        picker.complete(&known);
        assert_eq!(picker.text, "rome 2023");
        assert_eq!(picker.rest(), None);
        picker.set_text("new y".into(), &known);
        assert_eq!(picker.rest().as_deref(), Some("ork"));
        // What was never searched for is only an example.
        picker.set_text("is:por".into(), &known);
        assert_eq!(picker.rest(), None);
    }

    #[test]
    fn what_was_given_last_is_listed_first() {
        let known = known();
        let photos = InPhotos::new(vec![PhotoId(5)], false);
        let mut recent: Vec<String> = ["Person: Roman", "Group: romance", "Group: Gone"]
            .map(Into::into)
            .into();
        let names = |recent: &[String], text: &str| -> Vec<String> {
            let all = suggest(&known, &photos, recent, text).into_iter();
            all.filter(|s| !s.new).map(|s| s.value).collect()
        };
        let all = names(&recent, "");
        assert_eq!(all[..3], ["Roman", "Romance", "Trip to Rome"]);
        // How well it fits counts more.
        recent.insert(0, "Group: Trip to Rome".into());
        assert_eq!(names(&recent, "")[0], "Trip to Rome");
        assert_eq!(names(&recent, "rom")[0], "Roman");
        // What is made is told, a category of the user too.
        let made = |text: &str| suggest(&known, &photos, &recent, text).pop().unwrap();
        let first = made("Cosplayer: Anna");
        assert!(first.new && first.note == "New category");
        assert_eq!((&*first.field, &*first.value), ("Cosplayer", "Anna"));
        for known in ["person: Berta", "Berlin"] {
            assert!(made(known).new && made(known).note.is_empty(), "{known}");
        }
        // Only names that the search can find become categories.
        let photos = Some(photos.clone());
        for (text, new) in [("Cosplayer", true), ("Camera", false), ("Two words", false)] {
            let last = suggest_categories(&known, &photos, text).pop().unwrap();
            assert_eq!(last.answer.is_some(), new, "{text}");
        }
        let there = suggest_categories(&known, &photos, "person");
        assert_eq!(there.len(), 1);
        assert!(suggest_categories(&known, &None, "").is_empty());
        rename_recent(&mut recent, "Group: Gone", "Group: New");
        rename_recent(&mut recent, "Group: Trip to Rome", "Group: New");
        assert_eq!(recent, ["Group: New", "Person: Roman", "Group: romance"]);
    }

    #[test]
    fn typing_selecting_and_completing() {
        let known = known();
        let photos = vec![PhotoId(5)];
        let purpose = Purpose::Assign(InPhotos::new(photos.clone(), false));
        let mut picker = Picker::new(purpose, "Add".into(), String::new(), &known, false);
        picker.typed("ro\nx", &known);
        picker.erase(&known);
        assert_eq!(picker.text, "ro");
        picker.select(true);
        let assign = |field: &str, value: &str| {
            Some(Answer::Assign {
                photos: photos.clone(),
                field: field.into(),
                value: value.into(),
                more: false,
            })
        };
        assert_eq!(picker.answer(), assign("Person", "Roman"));
        picker.complete(&known);
        assert_eq!(picker.text, "Person: Roman");
        picker.typed("a", &known);
        assert_eq!(picker.answer(), assign("Person", "Romana"));
        picker.select(false);
        assert_eq!(picker.answer(), assign("Person", "Romana"), "only one");
    }
}
