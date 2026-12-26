# Branch `timeline`

Three features were asked for. One is done, two are not started in code. The branch begins at 8277d70.

## Timeline: works
- `crates/engine/src/timeline.rs` counts pictures per month, in `scene::build`. `crates/ui/src/timeline.rs` draws the bar and answers to it. `Viewer::show_marked` flies there. The architecture document has a section "Timeline", and `development.md` has the controls.
- Key T, a button at the top left, and a switch in the settings, which narrow windows need because the button has no room there. `Preferences::timeline` is `None` until the user chooses.
- The months of photos are in bits 22 to 31 of `BasePhoto::tiny_size`. No other branch may use these bits.
- The counts are of the whole library, not of what was found. The bar hides while one photo is open.
- Widget numbers 1600 to 1604, 1609 and 1610 are taken.

## On this day: not started, only planned
- Add `onthisday` to `IS` in `crates/engine/src/search.rs`, and let the words "on this day" mean the same.
- Local date without a new dependency: SQLite, `strftime('%s', 'now', 'localtime')`, as in `crates/catalog/src/backup.rs`. Pass the day in `Facts`, so that tests can set it.
- Only earlier years. With fewer than 5 photos, also up to 3 days around. In years without 29 February, that day counts as 28 February, and on 28 February of such a year photos of the 29th are shown too. Mind the days around New Year.
- Notice: the coordinator sends an event at most once per day, if `is_settled()` and there are at least 3 photos, and saves the day as a setting. Not as a preference: those are in the undo history. `Card` in `crates/ui/src/notices.rs` needs a button that starts the search. The name for `silenced` can be `onthisday`.
- A new layout is needed at midnight, with a deadline in `next_deadline`.
- Entry in `filters()` of `crates/ui/src/finder.rs`. Widget numbers from 1650.

## Wrong camera clocks: not started, only planned
- A table of corrections in the catalog (device, period in the original time, shift). `photo.taken` keeps the original date. Apply them in `load` and `put_photos` of `crates/catalog/src/writer.rs`: then `Columns::taken` is right for everything that reads it.
- This raises the catalog format. The branch for Sony RAW raises 13 to 14 too, so the step must be a function of its own that can get another number. Also change `use_all` in `writer/plans.rs` and `TO_FORMAT_12` in `crates/testkit/src/old.rs`.
- Keep the list as an `Arc` field of `Snapshot`, not as a column of `Columns`, whose literals are in many tests. Undo: a new `Change` in `history.rs` with the list before and after.
- "Correct the time…" in the menu of a photo and of a device cloud, for the whole device or a period, with a preview. Widget numbers 1700 to 1799.
- Exported JPEGs keep the date they have now. Say so in the user interface.

## Tests
- `memories-ui`: 66 unit tests pass (one more is an ignored measurement), and 80 of 81 in `tests/viewer.rs`. The one that failed was a mistake in the test itself. It was corrected, and it passed in a later run of the timeline tests.
- `memories-engine`: the 5 unit tests of `timeline.rs` pass. No others ran.
- `cargo check --workspace --all-targets` passes.

## Not verified
- All tests of the engine and of the other crates, and clippy after the last changes.
- Speed with 1M photos, and the real app with a finger.
- Only one screenshot was looked at: 300 photos, 1280 x 800, nothing marked. Faint photos, the row above the bar and narrow windows were only tested by code.
