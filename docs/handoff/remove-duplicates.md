# Remove duplicates: state of the branch `remove-duplicates`

Goal: review duplicates side by side, then move them to the recycle bin after a question. The engine part is written and tested. **The window is not connected: no button, menu entry or key can start a removal.**

## Works
- `crates/engine/src/review.rs`: rules only. What may go, what is proposed and why.
- `crates/engine/src/prune.rs`: the only file that moves files. Checks each file once more, then moves it. The trait `Bin` lets tests use a folder.
- `coordinator.rs`, `work.rs`, `unfinished.rs`: progress, stop, journal. After a crash only the catalog is brought in line; nothing is moved.
- `Catalog::hand_over`: the file that stays gets the place of the one that goes. No change of the catalog format.
- Scans skip `$RECYCLE.BIN`. Without this, files in the bin of a drive that was added whole would come back.
- `notices.rs`: progress and result (compiled, not tested).

## Half done
- `crates/ui/src/review.rs`: `Reviewing` draws the review and turns actions into an `Order`. It compiles, but nothing uses it. `Photos::plan_at` in `photos.rs` draws its thumbnails.
- `READY` in that file is `false`. It hides the line in `toolbar.rs` and the entry in `menu.rs`. The handlers in `viewer.rs` are empty: `Tool::Review`, `Choice::Review`, `Answer::RemoveDuplicates`, `Key::Remove`. `Shared::poll` drops `Event::Review`.

## Missing
1. `viewer.rs`: a field `review: Option<Reviewing>`; early path in `draw_controls` (review, then `shapes_below`, then the question); `plan_at` instead of `plan` in `frame`; keys; no canvas gestures below it. Send `Order::Ask` through `ask()` with `prompt: None`, text with number and size. Only the answer to that question may call `Engine::remove_duplicates`. Pass `Event::Review` and `Event::Removed` from `Shared::poll`, and ask for a new review after a removal.
2. UI tests by touch and by keys: nothing without the question, stop, a refused file. Tests of the notices.
3. `help.rs` (Delete, 1 to 9, arrows, Enter), `docs/development.md` (controls, the ignored test), `docs/architecture.md` ("Removing duplicates", which `review.rs` names).
4. Then set `READY` to `true` and remove both `allow(dead_code)`.

## Tests
Run on Windows, all passed: engine `--lib` (62) and `--test prune` (10), catalog `--test catalog` (22), ingest `--test scan` (5), ui `--lib` (63). `the_real_recycle_bin_takes_a_file` (ignored by default, uses its own temporary file) passed once. Clippy without warnings for engine, ui, catalog, ingest and app; `cargo check --workspace --all-targets` passed. Not run after the last changes: engine `--test engine`, ui `--test viewer`, tests of the other crates.


## Not verified
- The code for Linux and macOS was never compiled. The date in the trash of Linux is in UTC.
- The size of the Windows bin is taken as 5% of the drive if the system does not tell it.
- Side files (xmp, aae, mov and so on) stay where they are. They keep their photo from going unless an identical one is beside the copy that stays.
- After a larger file was removed on purpose, the mark for a missing larger file can appear.

## Decisions to keep
- RAW + JPEG and JPEG + MPO pairs are never pruned: the best file of each `Role` stays. A RAW file that belongs to a JPEG goes only if an identical one stays.
- Nothing is moved without a question that names number and size. Files are never deleted for good: without a recycle bin, nothing happens.
- Any doubt means that the file stays and is reported. Offline, missing, changed or damaged files never take the place of another.
- `windows-core` is a direct dependency because the `implement` macro of `windows` needs its name. It was a part of `windows` before.
- Widget ids 1400 to 1499 belong to this.

## Wanted by the user on 2026-12-26, not started: colors of the outlines
In the view of duplicates, each picture of a set gets an outline:
- Identical files have the same color, and different versions different ones. The meaning of a color is the same in every set.
- The best pick has a color of its own, perhaps a muted green. From there, the colors go step by step to those for worse and worse quality.
- Muted pastel colors, so that nobody takes them for the color labels of photos (`LABELS` in `crates/ui/src/theme.rs`).

Suggested, not decided: the color follows the rank of the version within its set, for example green, teal, blue, violet, rose, and the last one for all that are worse. Identical files share a rank, so both wishes are one rule. The order comes from the rules in `review.rs`, not from new ones. If a set has two files identical to the best one, only the one that stays should be marked as the pick, with a sign beside the color. Never by color alone: many people cannot tell green from red, so add a short word such as "Best" or "Smaller". Check it on light and dark themes.
