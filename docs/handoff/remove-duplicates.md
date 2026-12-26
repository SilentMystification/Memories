# Remove duplicates: state of the branch `remove-duplicates`

Goal: review duplicates side by side, then move them to the recycle bin after a question. Done: see "Removing duplicates" in `docs/architecture.md`.

## Works
- `crates/engine/src/review.rs`: rules only. What may go, what is proposed and why.
- `crates/engine/src/prune.rs`: the only file that moves files. Checks each file once more, then moves it. The trait `Bin` lets tests use a folder.
- `coordinator.rs`, `work.rs`, `unfinished.rs`: progress, stop, journal. After a crash only the catalog is brought in line; nothing is moved.
- `Catalog::hand_over`: the file that stays gets the place of the one that goes. No change of the catalog format.
- Scans skip `$RECYCLE.BIN`. Without this, files in the bin of a drive that was added whole would come back.
- `notices.rs`: progress and result (compiled, not tested).

## Tests
Run on Windows, all passed: engine `--lib` (62) and `--test prune` (10), catalog `--test catalog` (22), ingest `--test scan` (5), ui `--lib` (63). `the_real_recycle_bin_takes_a_file` (ignored by default, uses its own temporary file) passed once. Clippy without warnings for engine, ui, catalog, ingest and app; `cargo check --workspace --all-targets` passed. Not run after the last changes: engine `--test engine`, ui `--test viewer`, tests of the other crates.


## Not verified
- The trash of Linux and macOS was compiled, but only tried with a folder in its place. The date in the trash of Linux is in UTC.
- The size of the Windows bin is taken as 5% of the drive if the system does not tell it.
- Side files (xmp, aae, mov and so on) stay where they are. They keep their photo from going unless an identical one is beside the copy that stays.
- After a larger file was removed on purpose, the mark for a missing larger file can appear.

## Decisions to keep
- RAW + JPEG and JPEG + MPO pairs are never pruned: the best file of each `Role` stays. A RAW file that belongs to a JPEG goes only if an identical one stays.
- Nothing is moved without a question that names number and size. Files are never deleted for good: without a recycle bin, nothing happens.
- Any doubt means that the file stays and is reported. Offline, missing, changed or damaged files never take the place of another.
- `windows-core` is a direct dependency because the `implement` macro of `windows` needs its name. It was a part of `windows` before.
- Widget ids 1400 to 1499 belong to this.

## Colors of the outlines
`ranks`, `pick` and `word` in `review.rs` of `engine`, and `VERSIONS` in `review.rs` of `ui`: green for the best, then teal, blue, violet, rose, and a brown for all that are worse. Each has a word beside it. They get darker on light themes. Nobody has looked at them on a real screen yet.
