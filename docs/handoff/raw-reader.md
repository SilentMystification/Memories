# Handoff: branch `raw-reader`

Goal: develop Sony RAW files (ARW), because their preview has only 1616x1080 pixels. Based on commit 264d488.

## What works
`crates/codec/src/develop/`, not used by the app yet:
- `sensor.rs`: `Sensor::read` finds size, crop, black, white, white balance and color matrix, also in the scrambled private data (ILCE-6000 has them only there). `Sensor::size` is the real size before the orientation. It reads only small parts of the file.
- `lines.rs`: decodes blocks (ARW2) and plain 16-bit data, and guesses missing green. Rows are kept in rings, so little memory is needed.
- `lens.rs`: corrects bent lines and colored edges with the lists in the file, scaled like the camera does it.
- `look.rs`: fits a curve and a color matrix to the preview.
- `mod.rs`: `develop`, `develop_rgba` (whole, 1/2, 1/4, 1/8 or 1/16 size; `stop` is asked every 32 rows, then `Error::Stopped`) and `is_worth`.
- Tool: `cargo run --profile quick -p memories-codec --example develop_raw -- FILE.ARW` prints times and the distance to the preview. `MEMORIES_OUT=folder` writes PNG files.

Results on real files, of 255 levels, mean distance to the preview: 1.4 (ILCE-7RM4A, small crop), 3.5 (ILCE-6000), 4.1 (ZV-E10). In ten files, an earlier build of the same day had 1.4 to 6.4. Geometry agrees with the preview.

Speed: about 2.5 s for 24 megapixels, 1.2 to 1.4 s for half size, on one thread of a laptop whose processor was fully used by other work (a JPEG of 24 megapixels took 0.2 to 0.4 s there). The goal of clearly less than 1 s is not shown. AVX2 for all of `render` gave nothing.

## Missing
1. **Engine**, `crates/engine/src/work.rs`: `Context::original`, `decode` (export and thumbnails), `prepare`. Develop if `is_worth` and more pixels are wanted than the preview has. Fall back to the preview if it fails, and then say `full: true`, or the UI asks again forever. The result is sRGB: do not apply `profile` to it, but give it to `develop` for the preview. `prepare` must return `None` if the preview is smaller than the largest thumbnail.
2. **Size**, `Metadata::of_raw` in `crates/ingest/src/metadata.rs`: use `Sensor::size` under the same condition as the engine.
3. **Catalog**, not begun: `FORMAT` is still 13. Idea: format 14 sets `located = 0` for photos whose path ends in `.arw`, and the job `find_locations` also stores the size, for the same `source_key`. The snapshot has to change too, and the layout made again. IDs, groups, tags and stars are not touched by that. Needs the upgrade step, `TO_FORMAT_12` in `testkit/src/old.rs`, and a test like those in `catalog/tests/catalog.rs`. Look at `writer/plans.rs`.
4. **Tests: none are written.** Wanted: an encoder of blocks in `testkit/src/raw.rs`, wrong sizes, random damage, flat gray and edges, `stop`, and an engine test for real size and sharp original.
5. `docs/architecture.md`, the note at the top of `raw.rs`, `cargo clippy`, noise.

## Unverified
- Nothing was run with damaged files. The code has limits and checks, but look at the index arithmetic in `Lines::other_row`, `follow` and `along`.
- Plain 16-bit data: no real file was there.
- Files with black level 1024, 12-bit files and Adobe RGB: only some were compared by numbers, not looked at. The tool gives no profile to `develop`.
- High ISO: colored noise is clearly visible at full size in dark parts. The rows in `Lines::others` are the place to smooth it.

## Decisions to know
- The crop is in 0xC61F and 0xC620. 0x74C7 is wrong by 32 pixels for the ILCE-7RM4A.
- The photo is scaled so that its nearest edge just stays filled (`Field::new`). This was measured with several lenses.
- The list for dark corners (0x7032) is not used: with it, nine of ten photos were further from the preview.
- Previews of another shape than the sensor give no look; `Look::usual` is used then.
- Red and blue are worked out for every other pixel at full size (`Others`), for speed.
- Own code only, no new dependency.

## Checks that ran
`cargo check --workspace --all-targets` and `cargo fmt --all --check`: no errors or warnings. Older tests of `image` (9) and `raw` (2) in `memories-codec`: passed. `cargo clippy` and all other tests did not run.
