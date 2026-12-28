//! Controls are told apart by their numbers, which each part of the interface declares for
//! itself. This finds two that took the same one.

use std::collections::BTreeMap;

/// Numbers of the question and of the picker. Opening a question closes the picker, so they are
/// never there together. Do not add others: what "never" is together too often is.
const SHARED: [u64; 2] = [3000, 3010];
/// The tab bar and the tabs of the editor, which covers it.
const TAB_BARS: u64 = 4000;

#[test]
fn no_two_controls_have_the_same_number() {
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut found = BTreeMap::<u64, Vec<String>>::new();
    let mut folders = vec![source];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if name == "ids.rs" {
                continue;
            }
            for line in text.lines() {
                if let Some((number, constant)) = declared(line) {
                    let all = found.entry(number).or_default();
                    all.push(format!("{constant} in {name}"));
                }
            }
        }
    }
    assert!(found.len() > 200, "only {} numbers were found", found.len());
    found.retain(|number, all| {
        all.len() > 1 && *number != TAB_BARS && !SHARED.contains(number) || all.len() > 2
    });
    assert_eq!(found, BTreeMap::new());
}

/// The number and the name in a line such as `const PLAY: Id = 1500;`.
fn declared(line: &str) -> Option<(u64, &str)> {
    let line = line.strip_prefix("pub ").unwrap_or(line);
    let line = line.strip_prefix("pub(crate) ").unwrap_or(line);
    let (name, rest) = line.strip_prefix("const ")?.split_once(": ")?;
    let (kind, value) = rest.strip_suffix(';')?.split_once(" = ")?;
    if !["Id", "crate::widgets::Id"].contains(&kind) {
        return None;
    }
    let value = value
        .rsplit_once('(')
        .map_or(value, |(_, rest)| rest.trim_end_matches(')'));
    let value = value.replace('_', "");
    let number = match value.strip_prefix("1 << ") {
        Some(shift) => 1u64.checked_shl(shift.parse().ok()?)?,
        None => value.parse().ok()?,
    };
    Some((number, name))
}
