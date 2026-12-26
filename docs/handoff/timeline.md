# Branch `timeline`

Three features were asked for, and all are done. The branch begins at 8277d70.

## Timeline: works
- `crates/engine/src/timeline.rs` counts pictures per month, in `scene::build`. `crates/ui/src/timeline.rs` draws the bar and answers to it. `Viewer::show_marked` flies there. The architecture document has a section "Timeline", and `development.md` has the controls.
- Key T, a button at the top left, and a switch in the settings, which narrow windows need because the button has no room there. `Preferences::timeline` is `None` until the user chooses.
- The months of photos are in bits 22 to 31 of `BasePhoto::tiny_size`. No other branch may use these bits.
- The counts are of the whole library, not of what was found. The bar hides while one photo is open.
- Widget numbers 1600 to 1604, 1609 and 1610 are taken.

## On this day, and wrong camera clocks: done
See "On this day" and "Wrong clocks" in `docs/architecture.md`. The corrections are format 14 of the catalog. Exported JPEGs carry the corrected time.

## Not verified
- Speed with 1M photos, and the real app with a finger.
- Midnight itself: the day is only looked up again every ten minutes, and no test waits for it.
