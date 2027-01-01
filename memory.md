# Memory

**Shelved ideas are all in `docs/shelf.md`.** Nothing there is built until the user takes it up again.


## 2026-12-27: resumed
- The user: "It is correct but do not waste time over testing", on pushing each finished and tested item to `main` without a new question. "You are requiring too much feedback. Get the work done and don't stop".
- Item 7, first part: the menu of a photo has "Device that took this photo…", an own field "Device name" with one value for each photo (search finds it). Left: names from serial numbers and from the import source.
- CI of `main` failed in each finished run since at least 08:35, so no release was made. Look at the run after a push.
- Item 11, for a selection: "Correct the time of N photos…" takes a shift (`+1h`, `-30m`) or the true time of the photo that was pointed at; program only. Left: writing into files (needs the explicit question), and the same from the menu of a group (it has only the camera clock).
- Released: v0.2.9 (`bcbc381`), without a Mac build (GitHub cancelled that job).
- Some UI tests depend on timing and can fail once on CI (camera card offer, videos beside each other, map). Both failures of `bcbc381` passed when the failed jobs were run again (`gh api -X POST .../actions/runs/ID/rerun-failed-jobs`).
- Next, without the user's devices: device names from serial numbers (new format of the catalog), writing a corrected time into files (with the explicit question), tests without waits. HEIC speed, video zoom lag, MTP and Lightroom looks need the laptop, a phone or a test catalog.
- Item 7: cameras that write a body serial number get a name for each body by themselves (format 31, table `body`); renaming stays for new photos. iPhones normally write none.
- Item 11: "Write the time into files…" (after a time was told, or for a camera with a clock correction) asks each time; JPEG dates are changed in place, others get a new `.xmp`. Never tried on real camera files: try on copies first.
- Added: time correction from a group's menu; two limits for recognition in the library settings (processor: share of the processors for looking for faces; graphics card: rests between pieces of work, also for text).
- Measured 2026-12-27 with 1M photos in the cloud: layout 1.5 s, a change to 10,000 photos 0.3 s. "settled" takes 36 s there only because drawing is in software; LIMITS=1 fails for that reason.
- Released: v0.2.10 (`12bd0a1`), all tests passed on Linux and Windows; no Mac build (GitHub cancelled it).
- Left, each needs the user's equipment or a decision: HEIC speed and RAW on the graphics card, video zoom lag, MTP import, Android sync, Lightroom looks (test catalog), Dolby Digital in the player (Windows), search by what a photo shows (a model to agree on). Cloud work left: tests without waits, speed with 1M photos, RAW as shaders, code cleanup. Two `team` tests in `nets` depend on timing and fail at times on macOS.
- Added: the program starts again by itself if the graphics card is lost (not twice within 2 minutes). Never tried with a real loss. The "Original" view for changed photos existed already (item 9, only Lightroom left). Device names from the import source need the phone import (item 5).
- CI tests pass again and `main` released at `df6a2e7`. Watch CI with `gh api`; `gh release list` does not work here.
- Fixed and on `main`: thumbnails that failed while a drive was away are made when it returns. Two tests that were out of date (the full disk warns now; a damaged photo has a notice).
- The stash of the earlier session is gone with its container.
- The newest preferences of the user: never push without explicit approval, and no attribution to an assistant in commits or pull requests. They replace the older lines below that say otherwise.

## Loose ends and suggestions (2026-12-27)
The user: "Finish everything you can do without the computer", "Including any loose ends".
- Loose ends: update `docs/handoff.md`; older lines here conflict with the newest preferences; a library folder on an unplugged drive; `photos_are_on_the_map...` failed once; `large_library` LIMITS=1 "settled" without a graphics card; a release without a Mac build (run the job again).
- The user answered (2026-12-27): build the undo for date writing (DONE: `old-dates.txt` in the library, "Put old dates back…" in the library settings). Phone import and Dolby Digital: write them and release them, although they cannot be tried here. Search by what a photo shows: propose a model first. Delete the two old `claude/` branches (the proxy does not allow it: the user deletes them).
- DONE and on `main`: Dolby Digital sound with our decoder (check CI on Windows); phone import over USB for Windows (never tried with a real phone).
- "You are not done until everything is merged into main" (the user). The `dev/` branches with unmerged commits hold only temporary probes.
- Needs the user: try date writing and the restart after a lost card; measure face recognition; may the branches `claude/drive-thumbnails` and `claude/serial-names` be deleted.
- Suggestions, NOT approved: undo for date writing (keep the old date); a report of changed and unchanged files after writing; a "what changed" note after an update.

## 2026-12-27: work list of the cloud session
All wanted, in any order:
1. DONE (not yet on `main`): critical notifications, allowed by the user: a folder not connected, an import where nothing came in, a change that cannot be saved, a removal of duplicates that stops with an error, damaged photos found by the check, a failed backup, a consolidation that does not copy everything. A nearly full disk is a warning.
2. HEIC sharpening is too slow on both paths. Time it with a large test file.
3. DONE (not yet on `main`): search. Typing "SON" offers the text and every kind of value that matches (camera, lens, person, group, keyword, place, folder, text, year, month, own fields), one of each kind first; accepting writes the whole filter.
4. Tests without waits: jobs on the test thread and a clock the test sets; real threads only for the tests of failures.
5. Import over MTP (Android, iPhone, cameras), without ever changing the device.
6. Wireless sync through the own Android and iOS apps (never run on a real phone; iOS is not signed). Asked: an Apple developer account? one way?
7. Telling identical devices apart: the model stays, each device below it has a name ("Andrew's iPhone 13"). From the import source, a serial number, or by hand. A new library format is approved. To be there before the user imports their own iPhone; the iPhone photos now in the library are of another person's phone.
8. Show pictures as edited in Lightroom (its previews; crop, rotation and flip from the settings). No editing of them. Needs a small test catalog with its `.lrdata`.
9. A toggle "Original / Edited" for every changed photo, crops and rotations too.
10. From the laptop notes: video zoom lag, a drive unplugged and back, faster face recognition.
11. Time correction of a selection or group: by an offset, or by the true time of one photo. Each time the user chooses: keep in the program, or write into the files. "Never do it without prompting the user for an explicit answer." "The less original things we modify the better": program only is the default, a side file for RAW and unsafe formats.

The rule for writing (all features, the latest word of the user): "any modification of files that are not program specific, even xmp should still require an explicit confirm". Only the program's own data is written without asking. No preselected "yes", no "do not ask again", an earlier "yes" does not count. If it cannot be undone, the question says so.

12. The original directory of each photo (asked by the user). DONE: kept for what the program copies or moves (format 30), searchable as `origin:`. For other photos it is where they are. Also done: folder suggestions include subfolders.

Pushing: on 2026-12-27 the user said "You can push as you see fit." Push `main` only after the tests of the changed code pass.

Open: a stash holds a fix for thumbnails after a drive returns, without a working test. Identical device names, time correction for a selection and into files, HEIC speed, MTP, Android sync, tests without waits, video zoom lag. Parallel face recognition is done (not measured; the two limit settings are left). Lightroom looks wait for a test catalog.

No signing for now (iOS cannot go on a real phone). Phone sync is one way, phone to computer.

**Tests** (user: "we're still over-testing"): during a feature only those of the changed code; all of them once before a push to `main`; do not watch a run, wait for its notice.

## 2026-12-27: notification shelf (branch `dev/notice-shelf`)
The words of the user:
- "The design principle here is that the notifications should never pile up and be annoying and always in view." No long run of them after being away. Tests must prove that.
- A card goes into the shelf after 10 seconds. The time only runs while the user is there: the window in front and in use. The shelf is at the top, cards merge up into it, and it has a number badge for each color. Seeing one in the open shelf takes it off the number.
- "Notifications persist until the user dismisses them in the shelf. they should survive relaunches but cease to exist when dismissed". They can be copied.
- Only critical ones stay in view ("a library drive being disconnected, an import failing"). "This must not be overused by lower level errors".
- More than 3 in view is not forbidden, only not useful.
- With notifications off in the settings, there is no shelf, and nothing is collected: stored ones are removed.
- "There" is any interaction: mouse, keyboard "or any other interaction with the program".
- Error messages are written in Simplified Technical English (ASD-STE100), and must be accurate.
- Push and merge into `main` are approved ("everything ends up in main by the time you are done"), for this session's work.

Choices of the assistant, not yet confirmed: "there" means input in the last 5 seconds; 3 ordinary cards in view; 500 kept in the shelf; a disconnected folder, low space and a camera are not stored, as the program tells them again while they are true.

A text job that waits for a busy graphics card was taken for stuck after 120 s (`nets/src/team.rs` calls `alive()` now). The message no longer says that the drive did not respond, as the cause is not known.

Short notes to find older decisions again. Newest first. Details are in the documents named here.

## 2026-12-27: JPEGs, copy keys and the progress indicator

- A JPEG is never compressed again if nothing was changed about it, except when export asks for lower quality than it has. A file given back as it is keeps location and camera data; the user was told.
- Ctrl+C copies the original file, Ctrl+Shift+C a JPEG.
- The indicator lists every job over a group of things, and backups. Nothing tiny appears and disappears.

## 2026-12-27: HEIC is still slow to sharpen
- The user: "It still feels like HEIC photos take a second to load when zooming in quickly. This is too long and there is visible snapping from thumbnail to full resolution." Not changed yet. Wanted first: "Last original" in F3, and the log line "HEIC photos are decoded by …".

## 2026-12-27: sound of MTS videos begun
- The user: "begin implementation on the mts ac3 sound". State: `docs/handoff.md`. The tables of the decoder come from `filmcraft-ac3` (MIT OR Apache-2.0), as `atsc.org` cannot be reached from the cloud.

## 2026-12-27: order of the search menu
- Replaces the order below. Last search, the three most frequent, a line "suggestions" (small, italic), then Simple, Complex (contains the simple one) and Random. "Earlier" and "From your history" are gone; "Clear search history…" stays. Random is an idea from the library (our reading, not said by the user).
- "Show only" is under the groups, on the right side.
- Sound work "will be merged into main", and this session takes more work, not only cloud work.

## 2026-12-27: search menu, path buttons
- Before anything is typed: the last search, one random idea in words and one with filters, the three most frequent searches, one random past one, earlier ones, and clearing. Each keeps its second line. Ideas come from "the entire pool of search terms including user generated groups", with new combinations, random at every opening.
- Clearing: since the program started, hour, day, month, year or everything, with an "are you sure". It must work with no searches.
- Choosing a search again counts it again.
- Context menu: "Go to file", and "Copy file path / Folder path" as one split entry. "As JPEG" for everything but a plain JPEG. Zooming closes the menu.

## 2026-12-27: what is going on, up close
- "When we hit the fullscreen zoom, the lower left progress indicator should fade mostly. When we zoom in past that point then it can fully disappear. At this point mousing over it should also not bring it back." `STEPS` and `BEYOND` in `ui/src/workers.rs`. This replaces hiding it where it would cover the photo.

## 2026-12-26: export, settings, imports
- Menu of a photo: "export as jpeg and export as png". The settings have a tab for it.
- Grouping belongs with the search, not in the settings: "something that slides out from the top", opened by a caret or a key, with "whatever else we can use to narrow down our photo library like colors and stars".
- Settings in groups that are "visually distinct": UI, System, Library, and Export.
- The user asked whether a cache in RAM is worth anything. Answer: little, because the GPU keeps what was opened and thumbnails are read fast. So there is only a limit for the memory of opened photos.
- "an incomplete import or something where the system / application crashes mid operation should be recoverable next time we start."
- Progress must say what it is doing, also during a scan.
- **"we should display what the user is trying to look at ASAP instead of showing them a grey rectangle."** Clicking or zooming moves photos forward in the import, as "a priority queue" in which "things can be bumped up". "No point in stopping or removing existing work". Areas fill in random order.
- Far out, photos must shrink and not "turn into static noise". Clouds must stay dense after copies are found, and the number beside a cloud is that of different pictures.
- **Numbers of the library** at the bottom while "the whole library is zoomed out", fading in and out, and only then. Asked for: photos, duplicates, size, size of the duplicates, devices, days with photos. Added by the assistant: years and photos with stars. "Gradually center the whole field" while zooming out to that.
- Types of files are "a badge on each photo when zooming in", like the number of duplicates. "A photo can have multiple badges."
- "raw + jpeg shouldn't be counted as a duplicate, but should be a badge signifying both. Same with jpeg+mpo." Duplicates are "multiple duplicate files + converted copies of files". They are one photo in every count, also when the picture was edited and is in another folder. **When removing duplicates is built: "these pairs are meant to exist and should not be pruned".** Keep the best file of each role (`Role` in `crates/catalog/src/columns.rs`): picture, RAW, 3D.
- Asked for: 3D pictures with a toggle between the eyes, and a mode in which they tilt with mouse or touch.
- **Wanted next** (user, 2026-12-26): remove duplicates safely into the recycle bin, videos, a timeline, a map that works offline, correcting wrong clocks of cameras, quick sorting with keys, finding the best of similar photos, "on this day". People by faces "would be nice", if a laptop like this one can do it.
- Making thumbnails, 21 MP photos of the user on the laptop: processor 54 photos/s, RTX 3050 21, both together 66 (`gpu_speed`). JPEGs are already decoded at reduced size. The user wants the GPU used where it helps, also the parts of it that decode pictures (Quick Sync).
- **Versions**: releases are named "Memories v0.2.3". 0 because it is a beta; the first true release will be 1. The second number is raised by hand for much that is new, the third by each release. The format of the catalog is not in it, because the user found that confusing, but is shown beside it.
- Files for 3D (`.mpo`) are photos too. **RAW files must be developed** where the camera stored only a small preview: "Sony RAWs should just be read, we might need to implement a raw reader".

- **The change from the thumbnail to the full photo must never be seen**, also in a quick zoom. The preview inside Sony files is only an extra: "we can't depend on this for our fast zoom in behavior as not everyone will be shooting with a sony camera".
- Clouds were still "incorrectly sparse". Causes: hidden shots of bursts kept their places, and more than 1,000 days were not pressed together. "These kind of edge cases with 1000 days are the kind i'd like to preemptively make sure our UI is able to handle as the library becomes very large with years of backlog from tons of devices": test with many groups, not only with many photos.
- Three stars in the filter mean exactly three, not three or more.
- Videos: "we should absolutely leverage any hardware decode the major platforms / vendors expose". For JPEGs, the blocks of Intel and NVIDIA were tried and are slower than the processor.
- **Changes to photos**, never to the file: turning, flipping, cropping and taking the crop back, straightening, light and color, copying changes, a badge, crops of Lightroom, and an export that makes them permanent. All seven suggestions were approved. Left out: automatic enhancement, removing objects, brushes, filters.
- The start shows a white window, which "does not look good". Wanted: the gradient of the user and "Memories" fading in, and out when loading is done.
- Work goes on in a cloud session. What is wanted next and in which order is in `docs/handoff.md`, "Start here".

## 2026-12-25: location, keywords, zoom (branch `cloud/location-grouping`)
- The user about the wheel, after trying it: "doing 2 zoom ins puts me in a a spot I'm not expecting. Perhaps we need to zoom in on the average of the mouse location and the photo center until it gets larger". Done like that.
- The user explained it later: the first turn moves the picture away from under the mouse, so the second one is "outside of the picture" and does not zoom into it. So the picture must stay under the mouse at every turn. That comes before moving it to the middle. Constant: `MOUSE_INSIDE` in `ui/src/camera.rs`.
- **The user builds locally and only needs work pushed to a branch.** No `dev/` branches for builds unless asked.
- The user asked for "a keywords system that we can tag arbitrary things with that we can click on", for pictures "but we should be able to do it on more than that". Chosen by the assistant: photos and all groups on the screen can have them, a group passes them on to its photos, also later ones, and a click on a keyword shows everything that has it.
- Location: one button and a slider from neighborhood to continent. Coordinates never leave the computer. GeoNames has to be named (CC BY 4.0).
- Chosen by the assistant: districts and suburbs belong to the large city at the level "City", or the Eiffel Tower would be in "Paris 16 Passy".

## 2026-12-25: log, backup, database
- The user wants a central log with levels, different ones for the console and the file, no cost while it is off, and never in the way of the UI.
- "we should also have a db backup mechanism to backup the state of the program."
- The user doubts that SQLite is the best fit "for our graph based approach" in the long term, and wants "the overhead to be performant now and in the future after lots of iteration". Explicitly not looking for agreement. **Decided ("do it"):** SQLite stays, with things and typed links instead of texts, and tested limits for the time.
- "we should be sure we gracefully handle very large libraries. If we need a tiered caching structure to do it." The user had asked what happens "when the system doesn't have enough memory for al snapshots".

## 2026-12-25: Lightroom and old computers
- The user has Lightroom Classic, but no catalog to test with "at the moment". On whether to import once or stay linked: "Give the option to choose".
- Chosen by the assistant: only from Lightroom to here, what the user changed here stays, and the root folders are added as a whole.
- The user asked how old a computer or how weak a GPU may be. `frame_speed` measures it; see "Which computers" in `docs/development.md`.

## 2026-12-25: organizing large libraries
- The user agreed to six ideas: search, choosing many photos, pick and reject, bursts as one photo, trips, saved searches. Lightroom import was proposed by the user.
- "our search should be as powerful as possible", and "Typo tolerance is A+".
- The tilde key opens the search. Tab was tried for it and taken back: "tab strictly is for kb movement". The background gets darker behind the search, and an empty field shows examples.
- F1 shows all shortcuts on a panel from the left, "similar to the settings", with a ? button.
- F2 renames a group, if it is not one of the built-in ones. What points to the group has to follow. Merging two groups asks for confirmation first.
- "global ctrl z + ctrl y undo and redo functionality for any action. Certain big actions should prompt the user with are you sure." Chosen by the assistant: more than 100 photos is big.
- The library can be anywhere: chosen in the first setup or the settings, "okay to default there" (AppData). If it is missing, the user is asked to locate it.
- Some questions have "Don't show again this session" and "Don't ever show again", and the settings have "a master list of prompts and their enable status".
- **"I'm hoping everything is made of standardized building blocks that get reused when appropriate and don't just create one off components unless they're truly needed."** Look in `widgets.rs`, `picker.rs` and `welcome.rs` before writing a new one.

- The user asked for a cleanup, for the removal of pointless tests, and to "instrument our code" for performance profiling. Chosen by the assistant: F4 and a switch in the settings, a time line for Perfetto and a table, no names of files in it.

## 2026-12-25: a living cloud (branch `cloud/living-cloud`)
- Goal in the user's words: "the screen is never truly still and theres lots of visual feedback to the user's interactions", but "subtle not in yo face". **Movement belongs to the distance: "when we focus in we shouldnt distract the user with motion".**
- One click selects a photo at any zoom, and the keys act on it. A double click enlarges it to the largest thumbnail size, and the next one fills the window. The full photo is loaded from the first click on, so that the user never sees the change from the thumbnail. A double click beside photos does nothing.
- The wheel zoomed in on the middle of the photo under the mouse. The user tried it: after two quick turns "it's like it's not going where I expect it to". Asked for instead: zoom in on the average of the mouse and the middle of the photo until it gets larger. Constant: `MOUSE_COUNTS` in `ui/src/camera.rs`. Once the photo fills the window, it zooms around the mouse, to see a part of it (chosen by the assistant, the user was told).
- A photo under the mouse gets an outline and shakes once, slower and slower. A click is stronger, a double click the strongest. Buttons do the same, except those inside the settings.
- Settings, "Animation": "Disable All Movement" turns off and greys out "Animated Movement" and "Animated Breathing". What answers in its place, such as the shaking, stays on.
- Photo Density with Min and Max. Photos must not overlap at any density.
- Clouds, and the photos in them, use their space well: no lines, no branches, no large holes, but no regular pattern either.
- Names of groups are bold, counts italic. The user chooses the font and mixes own background colors.
- A debug section can show the first-time setup again, filled with what is set up.
- Builds first, tests after: the user does not want to wait for tests before trying something.

## 2026-12-25: cloud, marks, background
- The user wants each photo to drift back and forth around its own spot, not to turn around a point, and computed efficiently. More chaos in the places, and a slight tilt that straightens while zooming in.
- Color label: outline of that color. Stars: a glow behind the photo that grows with the rating. Both gone when the original replaces the thumbnail.
- Minimized or in the background: no drawing at all. Work such as thumbnails goes on.
- "I really want to avoid creating duplicates under any circumstances."
- Menus must always be on the screen, and the interface must scale with any resolution.
- Edge cases matter: none, some and lots of files, also in imports.

## 2026-12-25: removable disks
- Decided by the user: try the drive letter or mount point first, and use the disk's UUID only if that fails.
- "Fails" means: the folder is missing or empty, or none of its known photos are there.
- Windows: the serial number of the volume, not its GUID, which can name the slot of a card reader.

## 2026-12-25: debug overlay, faster build (branch `claude/debug-overlay`)
- The user wants F3 for the overlay and F11 for full screen. The overlay is at the bottom left.
- It must not measure anything while it is off. It is off after every start.
- The user has Windows 11 on a laptop with two GPUs. Both must be listed.
- The Windows measurements passed their tests in CI. Nobody has compared the numbers with the Task Manager yet.
- `quick` is the cargo profile for test builds, "Dev build" the workflow without tests. The tested release on `main` stays as it was. See `docs/development.md`.
- Tried and dropped: 256 codegen units for all crates in `quick`. The first build took longer, not shorter.
- The user approved the push and asked for the merge: pull request #3.

## Standing wishes of the user
- 2026-12-26: all work in the list "Start here" of `docs/handoff.md` is to be completed and merged into `main`, each item once it is complete and tested. Ask before pushing anything else to `main`.
- 2026-12-26, agreed by the user:
  - Each finished item is merged into `main` on its own, which publishes a release.
  - Exported copies get the corrected date if the clock of a camera was wrong. The photos themselves never change.
  - The offline map shows coasts, borders and names of cities, and is a part of the program. No streets, no downloads.
  - Videos play on Windows first. On other systems, a button opens the player of the system until playing is built there.
  - Faces come last. Ask the user before adding a trained model, because it needs a larger program or a download.
- 2026-12-26: "Consolidate Library" in the settings moves all photos from other folders into that of the library. Only clickable if there are any, and only possible with enough free space. Removing duplicates is a switch in its question, off at first. RAW + JPEG and JPEG + MPO are no duplicates.
- 2026-12-26: texts and questions are one standard component with configurable buttons and texts, which fades in and out smoothly and can always be left without accepting. Use `dialog.rs` in `ui`.
- 2026-12-26: a disk with less than 10% free space is told in a notice, and in the question of "Consolidate Library". That question counts the space again when "Remove duplicates" is switched on. "Hopefully the app can gracefully handle the disk filling up without something corrupting."
- 2026-12-26: notices have a button "Dismiss" and a small switch "Never show again", instead of one large button.
- 2026-12-26: attribution to an assistant in commits and pull requests is fine. Before, it was not wanted.
- 2026-12-26: borders of small circles must not disappear when zooming out ("a jarring visual effect"). They get fainter with their size now: `far_ring` in `ui/src/viewer.rs`.
- Simplified Technical English, without praise. Ask if something is not clear.

## Before that
See `docs/handoff.md`: decisions of 2026-12-24, what is missing and what was never verified.
- **Imports** (2026-12-26): "Each import should have an id so we can use each import batch as a searchable data point."
  - "Also when we import we should see groups of files with their associated metadata that's intrinsic to the files like camera shot on."
  - "We should be able to set some of that metadata as well, like matching it to a device if none is detected."
- **Full screen on several screens** (2026-12-26): "In full screen mode we should also be able to bind to multiple screens at a time." Probably means a window with its own group on each screen, see the slideshow. One canvas across several screens only if the user says so.
- **Slideshow** (2026-12-26): "We should also have an auto slideshow mode for displaying photos." "And this should work on multiple screens where we can bind one group to a screen. Or rather bind a group to a window."
- **Groups inside groups** (2026-12-26): "I'd also like to be able to nest categories. Like we should be able to make a 'Conventions' group and inside nest individual conventions like 'Magfest' or 'Anime Boston'." With years by the grouping that exists, "to get something like Magfest 2023".
- **All languages and characters** (2026-12-26): "Do we support arbitrary characters more than just letters or will they render as squares". "I want to be able to support arbitrary languages and basically all characters."
- **Importing from cameras and cards by itself** (2026-12-26): "some sort of auto importer when a removable device that looks like a camera storage medium is plugged in". "A device is plugged in and we get a notification asking if we want to import. From there we are given the options to import once, automatically import whenever device is plugged in or ignore the device. Similar to how we do for drives we should attempt to use an identifier to determine if to ask or what the user had previously set."
- **Colors for groups** (2026-12-26): "We should be able to color groups and if we do and they're a sort option the text for that group should be that color. Let's also add a thin outline to the text used for that group."
- **Light and dark** (2026-12-26): "While we don't have an explicit dark or light mode, depending on the color scheme used for the ui we should aim to replicate a dark / light mode experience."
- **Similar photos** (2026-12-26): "similar photos are meant to find recoded or different resolution photos instead of similar photos like a burst of photos that are all shot at slightly different times". So copies of the same picture, not the best of a series.
- **Light and dark** may be computed: "light and dark mode can more or less be computed out of the color triangle or some other color theory to create pleasant mixes".
- **Exposure brackets** (2026-12-26): "do we support opening something like a hdr shot taken with a 5 photo bracketed burst from a Sony camera? They should show up as a single picture".
- **Bursts, duplicates and "best"** (2026-12-26): "bursts should be grouped but are not considered duplicates. Duplicates is strictly for what are just multiple versions of the same picture with different resolutions or compressions or formats. I think finding best picture is too subjective to do algorithmicaly". "You can still try to determine which of a group of duplicates is the best." So: the best version of the same picture is chosen, as before (pixels, format, compression). Between the different photos of a burst nothing is judged, and bursts are grouped without having to turn it on.
- (2026-12-26) "It's just slightly different shots or visually similar shots that aren't from the original source should not be grouped." Photos that only look alike are never put together. Duplicates come from the same original, bursts from the time and the camera.
- **Possible duplicates with a confidence** (2026-12-26): "Pictures can be used if a couple of tricks are used to find visually similar pictures, something like diffing photos that have been shrunk and seeing how different they are as a negative can give pretty close matches. You can give a confidence on duplicates being found and the user can go and resolve them afterwards."
- **Lens correction** (2026-12-26): "Do we also have lens correction built in?" Then "1+2 for lens correction", which means both: (1) sliders for distortion and dark corners in the editor, for every photo; (2) automatic correction by the name of the lens, with the open database Lensfun. After the exposure brackets, because the name of the lens comes into the catalog there.
- **Answers of 2026-12-26:** (1) exposure series: "probably both", RAW and JPEG. (2) Lenses without electronics: "I dont but others might, include the list", so a list to choose the lens from. (3) Details for the catalog: "notes status captions", all three. (4) Faces: "yes, find something thats okay for us to use and that will not interact with the internet at all". Searching is allowed; the user sees the size, license and accuracy of a model before it is added.
- **Faces are strictly opt-in** (2026-12-26): "also facial recognition is strictly an opt in feature". Off by default, never suggested by itself, and no photo is looked at for faces before the user turns it on. Turning it off must also offer to delete everything that was found.
- **Missing originals** (2026-12-26): "When a library item is missing we still display the thumbnail which is good, but when we zoom in it should go slightly transparent to signify that the source is missing with some text behind it saying the original image is missing. if the user double clicks on it, it will full screen the thumbnail".
- **Finding missing originals again** (2026-12-26): "we should be able to right click a missing file and refresh it to check for its original location and then also reattach associations if we find that the library has just shifted spots." "Also if a drive is reattached that went missing it should attempted to be rescanned on the next startup or if its a known drive already it should just be live reattached with a toast displaying that the library drive has returned".
- **Models for faces** (2026-12-26): "If we can offer a few models to use depending on the hardware available that would be fantastic".
- **One interface for all models** (2026-12-26): "Model selector and a common api to make them mesh nicely".
- **Faces get better with use** (2026-12-26): "as we merge people in with facial recognition my idea is that it should get better at recognizing them, although idk if this is feasible or how it will actually work". Answered: feasible without training the model. Each confirmed face is one more example of a person, merging joins the examples, "not this person" is remembered, and each person gets a limit of their own. Only what the user confirmed counts, never what the program guessed.
- **People are groups** (2026-12-26): "Seeing that people are kind of groups we should also be able to merge and separate people." So with everything that groups have, and undo. Separating takes chosen faces to another person or a new one, and is remembered as "not the same".
- **Merges are remembered** (2026-12-26): "For group merging I'd like us to be able to keep track of merges. An example is. Group1 and group2 merge into group1 but we can still sort of see that group2 was merged in without necessarily having group2 be directly searchable". So a merged group says what was merged in and when, and that can be separated again. The same for people.
- **A view of merges** (2026-12-26): "We should have a separate merge visualizer that shows how things were merged and have the ability to manually change how they resolve as well". For groups first, and for people with the same view.
- **Saving merges** (2026-12-26): "In the merge UI we will be making potentially destructive changes to metadata, we should do the merges and have a seperate save button to actually commit the changes with a popup that says "Are you sure? These changes are potentially irreversible."" And: "we need to be very careful with managing merges. Let's unit test to make sure the logic is solid and that we never accidentally break relationships or create invalid relationships or infinite loops."
- **Chaos tests** (2026-12-26): "This kind of chaos testing should be done on a larger scale to find other logical bugs we might have especially in logic heavy areas".
- **Suggestions in the search** (2026-12-26): "The suggested results that are given to you in the search dialog should be terms that are in the library already", not made up ones such as "rome 2023 4 stars".
- **Words for the search** (2026-12-26): `near:paris` is a term, `near` is the filter and `paris` its value. A keyword is only what the user attaches to photos. Filters are badges, each with its own color: "Built in ones will have a standard set of colors (pls color theory this to give us plesant badge colors) and when we add our own filters assign them at near opposite ends / distinct points that are as far away from other points as possible on the color wheel".
- **Agreed list for the search and around it** (2026-12-26, "1,2,3,4,5 all good, visual cohesion is the name of the game", "1-4 handle as suggested"): badges look the same everywhere (suggestions, the red "Filtered by:" box); an × removes one term there; a filter that does not exist gets a wavy line and "Did you mean camera:?"; filters are suggested as badges and then their values; small icons in badges, also for people who cannot tell colors apart. The updater is off until turned on, tells about a new version and installs it after one click, with a backup of the library first. A backup is made just before merges are saved. A switch turns off remembering searches.
- **Releases do not wait for Macs** (2026-12-26): "lets not block releases on a mac not being available".
- **Bursts** (2026-12-26): "best on top is not accurate, middle picture on top." and "middle is default, the user can change it to whichever they want".
- **Also wanted** (2026-12-26): one picture across several screens, and the correction of colored edges. AuraFace is done later on the computer of the user. No catalog of Lightroom for tests now.
- **Start of the program** (2026-12-26): "When the app is starting up / loading, lets have a loading progress indicator and some text to give the user feedback. Additionally the Memories text should have an animated pulse and breathe and move like the rest of the UI. Reuse the functionality that already exists if it makes sense".
- **First setup** (2026-12-26): the promise of the author comes before the setup of the library, then a button "Next". Because of its words, the models for faces are not part of the program: "they are too large to reasonably include with every release so they can be downloaded and updated from within the application".
- **Going online, only these exceptions** (2026-12-26): "We will have a couple of exceptions to never going online. an automatic updater you can enable and the ability to download these models in app will be allowed." So both are off until the user turns them on or presses the button. Nothing about photos, faces or the library is ever sent, and everything else stays offline.
- **Models for faces** (2026-12-26): Only YuNet (0.23 MB) comes with the app; SFace with 8 bits, full SFace and AuraFace are downloaded from inside the app. Compare the 8-bit SFace with the full one before the release and tell the user if it is clearly worse. Since 2026-12-30 the full SFace is the default, by the wish of the user; libraries keep the model that they have.
- **Text in photos** (2026-12-26): "It would need to be both documents and noodles", so documents and ordinary photos. "English Japanese and Chinese first", other languages "if it's not a big ask". Searching by what a photo shows ("noodles" without the word in it) comes later: "for now ocr first".
- **Up close** (2026-12-27): photos "should still be slightly animated, barely bobbing back and forth and rotating", but not the focused one, which stays still. "The others should basically stay in the same place so we cant miss them with the mouse". 3.5 pixels in 5 to 8 seconds was "too quick and too small, slower slightly larger movement". `BOB_PX` and `BOB_LEAN` in `ui/src/motion.rs`.
- **Less movement at about 10 x 10 photos in the window** (2026-12-27): "there is too much movement. Let's reduce motion a bit": `SLOWER` in `ui/src/motion.rs`. And "zoomed out further to a cloud view, there is not enough motion": the speed follows the zoom everywhere now, `QUICKEST` and `CLOUDS`. "I want no jarring motion here. That's visually distracting for the user and makes the motion go from pleasant to annoying": movement no longer stops and starts with each turn of the wheel, and photos lean gradually after zooming out (`SETTLING`, `LEANS`). The words of badges moved from pixel to pixel; they are between two pixels as well now.
- **Ctrl+Delete in the search** (2026-12-27) takes one word at a time, also in quotes, and in `text:ramen` first "ramen" and then "text:". Control can stay held.
- **What is going on** (2026-12-27): one place for all of it, at the bottom left (`ui/src/workers.rs`): "fades in when there are workers that can be expanded upwards", "mostly transparent when zooming into a picture and disappear when the photo itself is in the area it would render. Mousing over it will restore its visibility". Batched: "I dont want it appear and disappearing a ton of times because 10000 things are queued up". Cards are notifications and a separate system; they tell results, not progress.
- **Colors of notices** (2026-12-27): gray for information, green for success, orange for warnings, red for errors, a harsher red for failures, "pleasant colors, not strict RGB values". Added: blue for questions, violet for new versions, gold for memories. `Tone` in `ui/src/theme.rs`.
- **Messages** (2026-12-27): errors are outlined in red, and all text popups have a button that copies them.
- **Photo information** (2026-12-27) shows "when zooming in on a photo to the fullscreen level", not only when it was opened.
- **Keys** (2026-12-27): "ctrl+ and ctrl- should zoom in and out. ctrl+0 should zoom to the fullscreen resolution of that picture": taken as the size at which it fills the window.
- **Badges on photos** (2026-12-27) "should fade in and out on zoom level instead of just appearing and disappearing": and "should be gone around the time the photos are the size where 5-6 of them can fit horizontally or vertically on screen": not a number of photos, and "a relative rate of the UI, not a pixel count as display scaling or high dpi screens are valid use cases too": multiples of the height of a badge, `BADGES_ON`.
- **Own decoders** (2026-12-27): "can we just roll our own decoder?" for videos of MTS cameras. H.264 stays with Windows, which always has it and uses the graphics card. Dolby Digital, which Windows 11 often lacks, gets our own.
- **Text recognition** (2026-12-27): an opt in switch like the one of facial recognition, with the same words. Its model is a part of the program: "Is it something small enough to just bundle and toggle on". The user did not find the switch, so both kinds of recognition are at the top of the library settings.
- **The processor does not help the graphics cards** (2026-12-27): when they are busy, finding faces, telling them apart and finding text wait for a card. The user does not think the overhead for the system is worth it. The processor is only the judge in a trial, and does the work if no card can be used. Reading the lines of text stays on the processor on purpose. Measured by the user, one picture each, card against one thread: RTX 3050 finding faces 40 ms against 131, telling them apart 17 against 56, finding text 61 against 893; Intel UHD finding text 243 against 1754.
- **A graphics card that is lost while the program runs** (2026-12-27): recovering from that "is not something we need to do", "unless its a simple thing to do". Simple would be: notice it (`set_device_lost_callback` of wgpu) and start the program again, as after choosing another card (`Answer::StartAgain`). Not: making everything anew while it runs.
- **Models on the graphics card** (2026-12-26): for reading text, and "Facial recognition on gpu too".
- **Choice of graphics cards** (2026-12-27): "We should be able to select which GPU draws and which ones are used for processing. Only 1 GPU should be selectable for drawing, so maybe a dropdown for that, and then toggles for which get used for compute. Have a greyed out Software Fallback thats always enabled here."
- **Missing originals** (2026-12-27): the text is locked to the photo and "should also only appear as we approach the max zoom of the thumbnail".
- **Buttons** (2026-12-27): "Hovering over a button should give a small piece of text of the button name". A button that turns something on has an outline while it is on.
- **Choosing photos** (2026-12-27): a menu with ways to choose grows down from the button, S turns it on and off, and "we should utilize shift and control as they normally are". So S no longer opens the settings; the comma does.
- **Folders for imports** (2026-12-27): by date first, the camera as a choice. "append the device name to the filename if we get colliding filenames", "avoid spaces in the name", "keep the original filenames if possible".
- **Imports** (2026-12-27): "imports should have a start and end time. A photo will have an import id". No time for each single file.
- **Clean code** (2026-12-27): "those god objects and hand numbered things are a code smell. I'd like to remove as much of that kind of jank as possible". And an "optimization pass over the entire codebase" for "massive libraries, quick photo locating and panning in and out or complex searches".
- **Facial recognition** (2026-12-27): its text is "Facial Recognition using a local model that NEVER sends anything to the internet". A button with a person at the top while it is on, to find faces or to name them. Turning it off asks whether to delete "EVERYTHING", "faces and people", "metadata", "model data" or "training data", then "Are you really sure? This action is destructive and cannot be undone.", with a button that is held for 5 seconds. Then the program starts again.
- **Backups are not pruned** (2026-12-27): "IDK if we should prune backups", and "we should notify the user that backups may still contain this information". So they are left alone unless a switch is turned on, and the question says it.
- **Upgrades** (2026-12-27): "we should be sure to enforce via tests that upgrades dont break these relationships ever", about groups. So there is a library of each released format, and the tests fail without one for a new format.
- **Videos** (2026-12-27): their thumbnail "should just nab a single frame from the start of the video". If that is black, one from a second later is taken. "As you zoom in and go through the transition from thumbnail to actual size, then the video should start autoplaying." "All playing videos should remain playing until they are off screen then they should immediately stop." And "it should smoothly zoom in qualitywise as well".
- **Loading ahead** (2026-12-27): "intelligently figure out what the user is about to do based off of where theyre zooming and preload the content". The faster one zooms, the earlier. "Not get too insane with the preloading": below a mouse only if it stands still on a photo that is large in the window, and more carefully after wrong guesses.
- **Keys of the toolbar** (2026-12-27): every button there has one, and it is shown with its name.
- **Stuck threads** (2026-12-27): "No stuck worker thread should ever hang / crash the application. In the case of a failure, a we should display a notification to the user. Like notifications should stack if 3 or more of them exist and we should have a dismiss all button at the top of the list".
- **Notifications can be switched off completely** (2026-12-27): "a notification master toggle in the settings". On by default. Without them, only the log tells what goes wrong.
- **Another graphics card for drawing** (2026-12-27) needs a new start, which is offered at once. Changing it while the program runs broke the window of the user.
- **Zooming in** (2026-12-27): "zoom towards the photo that is closest to the pointer". A quick zoom stops when the photo nearly fills the window, clear of the controls, "unless there is a second deliberate zoom in". "Second stopping point should be at the max resolution of the file if its larger than the resolution viewport", and after that "significantly further". How it has to be, in the words of the user: "A slow zoom / multiple swipes up gives a stop at the stop point and then the next swipe continues the zoom to the next stop point and then the next swipe digital zooms in. A quick zoom in that would zoom in super deep would stop at the first stop point, the next quick swipe brings us to the next limit, and then the last quick swipe brings us as zoomed in as we can get." So one swipe meets one stop at most: `ui/src/stops.rs` finds where a swipe begins. No time limit and no amount after which a stop gives way; both were tried and felt wrong.
- **Search menu** (2026-12-27): "Show only" is below the suggestions on the left, "Group by" on the right. Stars are golden everywhere.
- **Decoding** (2026-12-27): "All decoding should be multithreaded or offloaded to the GPU." For HEIC, "roll our own heic decoder instead of using the windows one", "for offloading onto the gpu". RAW on the graphics card as well.
- **Typing** (2026-12-27): Ctrl+Delete, and Ctrl+Backspace, removes a word at a time.
- **Copying** (2026-12-27): "a 2 part button that you can click either side": to the clipboard as it is, or as JPEG if it is no JPG.

## 2026-12-27, evening: state after the cloud session
- On `main`: camera serial names (format 31), writing corrected times and "Put old dates back…", time correction of groups, limits for recognition, restart after a lost graphics card, no import while the drive of a library folder is away, photos from a phone over USB (Windows, read only) with its name as device name.
- Dolby Digital sound in the player ("I just want it to work"): a second, sound-only player beside the pictures. On `main`, never heard yet: GitHub has no sound device.
- **Search by what a photo shows:** the user wants a model proposed first. No code yet.
- Never tried on real devices: phone import, restart after a lost card, writing and putting back dates on real camera files (use copies first).
- To delete by hand on GitHub (the proxy refuses): `claude/drive-thumbnails`, `claude/serial-names`. The `dev/` branches hold temporary probes and are not merged.
- **Search by content** (2026-12-27): the user chose CLIP B/32 ("B32"), "put it behind an [abstraction] so we could use the other ones perhaps an option to choose is best". Built: off by default, downloaded from inside the program, `shows:`.
- 2026-12-28: the map test that failed sometimes gave its photos pictures that the program took for the same. A layout keeps copies, series and numbers while no photo column changes (`Made` in `engine/src/scene.rs`). What is better done on a real machine (GPU speed, JPEG video zoom lag, RAW and search on the card) waits for it: the user agreed.
- **Model results** (2026-12-28, user: "make sure model results are efficiently cached so we can both quickly access results and efficiently store that info"): see search by content in `docs/handoff.md`. UI tests of the windows are now in `crates/ui/tests/viewer/`, a file for each topic.
- **Top buttons** (user, 2026-12-28: "Reorder the top buttons in function key order after the lettered ones"): at the left, buttons with function keys come after the others, F5 to F8.
- **Consolidation** (user, 2026-12-28): the user wants functionality that is implemented more than once to be in one place. Shared now: calendar math (`core/src/date.rs`), counted nouns (`ui/src/counted.rs`), the model list of the settings, the table of keys (`ui/src/commands.rs`), the table of settings (`engine/src/coordinator/settings.rs`). Seen and left: writing a file beside and renaming it (their rules differ on purpose), and `lock().unwrap_or_else(PoisonError::into_inner)`.
- **Version** (user, 2026-12-28): "After we do the code cleanup, the version number should be incremented to 0.3.0."
- **Random interface test and thread check** (user, 2026-12-28): "add another set of chaos tests to simulate interacting with the ui quickly and randomly" and check all multithreading for deadlocks and corruption. During it: "Empty groups are a part of a class of issues that we should really scrutinize for ahead of time". So: for every list, count and view, think of the case with nothing in it. Done and open items are in `docs/handoff.md`.
- **Notifications** (2026-12-29): a bell icon in all versions, not a wide bar.
- **Scrolling** (2026-12-29): "Scrollable things should have momentum."
- **Search box** (2026-12-29): "too wide in landscape on android. More space on left and right".
- **On-screen keyboard** (2026-12-29): the system's own on Android; ours "should only exist if there are no other input devices".
- **Back and forward** (2026-12-29): the forward button returns to where back began.
- **Notices about photos** (2026-12-29): one that mentions a photo leads to it; failures can be tried again.
- **Frame time** (2026-12-29): high refresh rates count, not only 60: "Hitting 120+fps on a giant library should also be a target". Then: "8.3ms per frame isn't really a target, the target is getting a frametime as low as possible". Measured with `crates/ui/examples/crowd_speed.rs`.
- **Work on the graphics card** (user, 2026-12-29): "everything that can be done on the gpu that's more performant there should be done on the gpu. Don't make the cpu do gpu work". So measure both. Whole JPEG pictures of videos were not faster there.
- **Done on 2026-12-29:** HEIC speed, zooming into videos, recognition again for the whole library. Entries above that call them open are old. Numbers are in `docs/handoff.md`.
- **Memory cards on Android** (user, 2026-12-29): importing from them has to work, also with access to all files.
- **Screen on** (user, 2026-12-29): "a keep screen on option when doing large tasks", above all on phones, and "a second option that lets us permanently keep the screen on regardless of background work". Chosen for them: during work is on by default on phones only; always counts while a window can be seen.
- **Turning the view** (user, 2026-12-29): "we should support rotation with multitouch on all platforms", and "a keyboard shortcut where we can click and hold and drag in a direction to rotate the frame. a visual compass should be visible as this happens". Then: "this compass isnt for editing the photo, its just for rotating the live view. We should have a rotate and crop editing functionality also built in." So it never changes a photo. Chosen for them: Alt (Option on a Mac), it stays turned until the compass or Home, and a button for the editor on open photos.
- **Tests** (user, 2026-12-29 and 30): "900+ tests is also probably too much. I really need the tests to be done in under a minute", "We need key tests for ensuring business logic functions as intended", "make sure that tests are efficient and properly reuse appropriate things, make sure that tests are targeted and batched together", "rerun the failing tests, not everything", "we should actually never have any timing tests". The rules are in `CLAUDE.md`.
- **People in the menu** (user, 2026-12-30): "right click and assign people in the context menu. This should be for individual and groups of photos", also new people. "Assign people to …" for a photo, all chosen ones, and a group. Chosen for them: with several photos, only somebody who is in all of them is taken away by choosing them again; otherwise the rest get them too.
- **Search window** (user, 2026-12-30): it "should populate the entire height of the search window and be scrollable if it overflows". With two columns the suggestions fill the left one and are scrolled by themselves; "Save as a group" and "Clear search history" stay below them. "copy the filters in and out as well with copy paste": keys in every text box, and two buttons in the search.
- **Text boxes** (user, 2026-12-30): "ctrl + A should work in any text box".
- **What steps back in front of a photo** (user, 2026-12-30): "Similar to the active tasks fading, other UI elements like the current filter should fade in the same way". Done for the filter and the lines about duplicates. The buttons at the top stay (our reading).
- **The text about a photo** (user, 2026-12-30): "should have the same fade out rule and should also fade out as we start zooming out from the thumbnail view as well. It should only appear as we're around the thumbnail size of it". This is the line at the bottom of the window. Far away it goes together with the badges on the photos. Messages and errors in the same place stay.
- **Choosing photos** (user, 2026-12-30): "Default select should be box", "And then it should be whatever was last selected". Kept in the library as `choosing`.
- **Counting searches** (user, 2026-12-30): counted again when done again, but not "if the user just sends the same query at the same time with nothing changing"; "queries that return the same set should be treated as the same query, the last text used to make the query should be whats displayed". Each text is kept by itself, and those that find the same now are put together only when they are shown: with more photos they may differ later. A search is counted when the search window closes, however it closes.
- **What is missing** (user, 2026-12-30): "negative queries basically across the board, like no location, no device", "maybe ! instead of no tag", "Should basically be the opposite set that the query would normally return". So `person:` without a value is everything with a person, and `!person:` is the opposite. There is no `is:unnamed`: "I want a negation for named people to find unnamed people, not having unnamed people be their own group".
- **Has, and brackets** (user, 2026-12-30): "We should be able to look up has tag has group has color", "using parenthesis as an example: has(person) person(name of person)". Both ways are the same: `has(person)` and `person:`, `person(Anna)` and `person:anna`. Brackets hold everything that is looked for in that filter, so `person(Anna or Bert)` works. `tag` is another word for `keyword`. They are drawn as "a containing block a la how google code building blocks works for visualizing what level everything is at": a frame behind each filter and bracket (`blocks` in `ui/src/terms.rs`).
- **Ideas for searches show every operation** (user, 2026-12-30): "As we add more of these operations, make sure the random examples reflect and have a chance to use them". A new one needs a line in `MAKERS` in `engine/src/search.rs`.
- **Numbers of a search count each picture once** (user, 2026-12-30): "should reflect the unduplicated number".
- **Assigned people help to find faces** (user, 2026-12-30): "can we feed our manual matches back into the facial recognition system to get more matches", "feed that info back in if possible". One open face and one open person in a photo belong together. Chosen for them: the face has to be like the others of that person, because somebody can be assigned to a whole party, and it is still only a guess until confirmed.
- **Several groups at once** (user, 2026-12-30): "ctrl click should let us put a photo into multiple groups in the add to groups menu". The question stays open then, and shows which groups all of the photos are in. A click with Ctrl on one of those takes them out. For a finger there is a button beside each group that does the same.
- **Notices** (user, 2026-12-30): "should be clickable to bring us to that photo and should also have the photo name listed", for a photo that was added to a group: the whole card leads there. "should fade in half the time they currently do and should fade out unless they are moused over towards the end": taken for both, how fast they come (0.12 s) and how long they stay (5 s instead of 10).
- **The last groups again** (user, 2026-12-30): "split the add to group button into 2 with a quick add to the last group(s) option that displays what groups theyre being added to". The last ones are those of the last time that the question for a group was open. They are kept in the library.
- **Searching for combinations** (user, 2026-12-30): "search on any logical combination of any filters including groups".
- **Words without a filter** (user, 2026-12-30): "it gives results in the search bar but both displays "nothing found" at the top and shows no results when there are clearly matches", because "there are multiple folders that match, but nothing is displayed because no exact match is made yet". A word finds the photos in all folders whose names have a word that begins like it, also inside others (`inner_folders` in `engine/src/search.rs`). Kinds such as "video" and the beginning of a year are only found if nothing else is.
- **The search waits for typing to stop** (user, 2026-12-30): "only do the query after typing has stopped for 500ms" (`TYPING_REST` in `ui/src/viewer.rs`). Enter, pasting and choosing a suggestion do not wait.
- **Times in tests** (user, 2026-12-30): "should not be testing against a magical value, there should be a defined notification time". Tests calculate with the constants at the top of `ui/src/notices.rs`.
- **Random photos** (user, 2026-12-30): "shift f4 should go back to the last random folder and keep going back. Each step should be done once per press, so holding doesnt make us go multiple." Recording the speed moved from Shift+F4 to Shift+F3 for it.
- **Menu everywhere** (user, 2026-12-30): "The same context menu in the library should appear in slideshow / popout mode". A slideshow waits while the menu or a question is open; what needs the whole window ends it (`leaves_show` in `ui/src/viewer/shows.rs`).
- **Change of photos in a slideshow** (user, 2026-12-30): "they should both fade to black", because photos of different shapes were seen beside each other. Never two at once.
- **One window for photos and slideshows** (user, 2026-12-30): "Photo in a new window and slideshow mode should basically be merged", "slideshow mode just starts the slideshow and opening the folder just keeps us on that one". Both have the same controls at the bottom (`draw_strip` in `ui/src/slideshow.rs`). A paused photo can be moved and enlarged; the others of its group are behind it.
- **Quick group button** (user, 2026-12-30): "add to group on the left, add to last on the right", and "If its the same photo as last time, it should be a button to remove it from that group".
- **Quick builds** (user, 2026-12-30): "Only generate a quick build if I tell you, work in a testing build folder if you need to test things."
- **Tests bound to time** (user, 2026-12-30): "they are almost always bad", "Find other tests that violate that rule". Those that waited a while to see that nothing happens ask the engine now when everything is done (`Engine::tell_when_done`).
- **Names in the menu** (user, 2026-12-30): "we should use the term Photo or Folder instead of the photo and folder name as they get really messy in the menus". Chosen for them: what the user has made is called "group" where it is renamed, merged or deleted, because "Delete folder" sounds like files; "Add to X" and "Remove from X" keep the names, as asked for before.
- **Everything that has something** (user, 2026-12-30): "has:group: shows the entire library instead of all photos that have been assigned to a group", "I would also expect this to show all the different groups that we have", "pictures might show up in multiple groups here too". So a search for `group:`, `person:` or any other field without a value groups what it finds by that field first, and then as usual (`asked` in `engine/src/search.rs`).
- **Filters of one's own** (user, 2026-12-30): "I want to create a cosplay: filter in the UI and then assign character names to that", "without cosplayer being a preexisting filter". "Add to group…" and then `Cosplay: Name` makes it.
- **Operators** (user, 2026-12-30): "we should support programmer shorthand for logical operators, && || ^^ etc", and "proper short circuiting logic to keep queries reasonable". Cheap parts of a search are looked at first, and nothing more once the answer is known.
- **Order of the groups** (user, 2026-12-30): "The list of groups should be top down order of last assigned". It counts for all that "Add to group…" lists, after how well a name fits what was typed. The order stays while the list is open.
- **A folder in a window** (user, 2026-12-30): "Open a folder in another window should not be the cloud view, it should be a single picture view that we can go left and right". It begins with its first photo. A tab still shows all photos of it at once.
- **Notices lead to their photos** (user, 2026-12-30): "any time a notification refers to a photo it gives a clickable link to it". The number in the text is the link, for those that failed as well.
- **Fast tests** (user, 2026-12-30): "no test should take seconds unless theres an explicit need", "Simulate time for any tests that do something over a duration", "There are very few instances when a test should take more than a few MS".
- **Several words without a filter** (user, 2026-12-30): "searching for 2 unfiltered terms (alpha and beta) with no filter gives no visible results when there are multiple results showing up in the search bar". If no photo has all of the words, the photos with any of them show, and the search field says so.
- **Grid** (user, 2026-12-30): "a button in the bottom right that switches between cloud view and a new grid view. The grid view should be able to grow and shrink arbitrarily like the cloud but be in a grid layout", with groups on a new line below their name. "Reuse as much as possible."
- **Names over clouds** (user, 2026-12-30): "Where would be a good way to see the clouds grouping at a glance?" Chosen: as on a map, in the middle from far away, above the cloud closer in, and at the top of the window inside.
- **Where buttons are** (user, 2026-12-30): "Interactive things like selections, maps, imports, and a lot of what's already in the upper left should remain there. Library view toggles like the grid mode, colors, and whatever else might belong there should go in the bottom right corner."
- **The grid** (user, 2026-12-30, after a first try with columns as in a newspaper): "It was actually closer to how the iPhone photo app does it, in that the grid consumes the entire width of the screen and goes down as far as it needs to."
- **Lower right corner** (user, 2026-12-30): "should also stack upwards when we are in portrait mode and grow to the left instead of the right". "to the left of the bottom right items when in portrait mode and above them in landscape mode. We should have a key icon that is a key of all of the groups being displayed. It should be hidden if there are no groups currently being displayed."
- **Seeing groups in the library** (user, 2026-12-30): a toggle for what colors show, Labels (as in Lightroom, which stay stored) or Groups. A screen to manage groups, with an emblem for each, given at random and changeable. No badges from far away: "they would be visually distracting". `color:` always means the label.
- **Colors of groups** (user, 2026-12-30): "group colors should be assigned programmatically so they don't change and they are unique per group." "it would start on the top, bottom, left, right. And then zigzag at the halfway points to give distinct colors." Done: a lasting number for each group, whose bits in reverse order are the angle.
- **Tags** (user, 2026-12-30): asked for "a tags field where we can put an arbitrary number of tags on an image", not knowing that keywords are that. So they are called tags on the screen, with "Tags…" in the menu of a photo. `keyword:` goes on working.
- **Categories** (user, 2026-12-30): "Groups should remain groups. Filters are what I thought would be categories. I'm not sure how to create new filters." So the word before the colon in the search (`person:`, `camera:`, and one's own such as `cosplayer:`) is a category on the screen, and has nothing to do with "Add to group". The code still says filter and field. Made with "New category…" in the ⋯ menu, from "Category…" in the menu of a photo, or in the search when the word is not known.
- **Three tracks of builds** (user, 2026-12-30): alpha, beta, release; see `docs/releasing.md`. "I would like promotion to be as hands-free as possible without me needing to manually approve alpha and beta builds. I will manually approve release builds." So whoever develops pushes to `beta/...` when it is worth it, and **only the user merges into `main`**; the earlier permission to merge is replaced by this. "I don't see a purpose in wasting so much time running tests for beta software", "Releases will have tests be a blocker. Alpha and betas will not", and then: "Tests should still run in alpha and beta tracks, just so we can be alerted of failing tests and fix them as they come in, instead of all at once at the end." Also: "Stop testing if they're broken. Fix instead."
- **Numbers** (user, 2026-12-30): "0.3.beta-alpha", then "switch the version number to 0.4". Betas are 0.4.1, 0.4.2 and so on, the next release is 0.5.0. The first number stays 0 until the program is really released.
- **"Enforced in code, not just by notes or your memory"** (user, 2026-12-30): the workflow refuses pull requests that do not come from `beta/...`. The user can push to `main` directly: "No, sometimes I will push to main", so no branch protection.
- **Notes of a release** (user, 2026-12-30): "Make sure that they actually reflect the changes that go in. 1 bullet point per feature that was added. Don't be that verbose. format using ASD 100 rules", with "a brief, non-verbose summary of the overall changes" at the top. So `CHANGES.md` and `packaging/notes.sh`.
- **The updater has the same tracks** (user, 2026-12-30), chosen in the settings. GitHub gives artifacts only to those who are signed in (tried: 401), so alphas open in the browser. "Just display that there are no alpha builds if like a week has elapsed".
- **Trips** (user, 2026-12-31): "A trip is a period of time in which the user is traveling somewhere. Trips are basically groups. I don't think we need a separate group for it". The user chooses photos and assigns them to a trip; nothing is detected. Clocks are corrected by hand for a device in a trip ("hey, I forgot to change my time zone"). Photos without GPS get the place of the nearest one in time, as city, state or country, set for each trip and not for the program; nothing finer. Guessed places count everywhere and are marked. When later photos of a device of the trip fit its time, the program asks whether to add them. Two devices in different places at one time, such as those of another person, are a conflict in the trips UI, and the user says which one is the master. Chosen by the assistant, the user was told: the master only decides about photos without GPS.
- **No praise** (user, 2026-12-31): "Do not glaze me. I don't need your praise, and I don't want it."
- **Landscape and portrait** (user, 2026-12-31): the trips UI "should be designed for landscape from the start, but should also fully support portrait mode as a first-class citizen." In portrait, the search, settings, help and "…" "should remain horizontal in the top right" and at the top.
- **The button to choose photos** (user, 2026-12-31): "should update to reflect which selector we're currently using. Keep the check mark inside". "S should toggle it on. Pressing it with the mouse should open the menu, and selecting any of them should turn it on in that selection mode."
- **Updater** (user, 2026-12-31): looks at every start on every platform, with two separate switches: not for this version, not for future versions. On Android it installs without a browser.
- **Format of the library** (user, 2026-12-31): "we should not be using magic numbers to keep track of database versions." So `FORMAT` is counted from `STEPS` in `crates/catalog/src/writer.rs`.
- **Trips need manual work** (user, 2026-12-31): "we should make it as flexible as possible to make this easy for the user to do. Give them the context clues they need to try to figure out where pictures were taken, and then let them quickly and easily put many pictures into a trip while minimizing any repetitive steps." The automatic grouping by trips goes: "Trip" means only those that the user made.
- **Several masters in a trip** (user, 2026-12-31): "Sony cameras support connecting to a phone via Bluetooth to get GPS data and inject it into the files on the Sony camera. In this case, both the Sony camera and the phone would act as masters for deducing location data." So each device has a switch, and of two that count the photo nearest in time decides. Chosen for them: without any choice all devices count, except those of a conflict.
- **The release 0.5.0** (user, 2026-12-31): "If you can, merge it into main and generate a new release." This was for the finished trips only. Later merges are for the user again.
- **Calendar** (user, 2026-12-31): "Let's add year month week day views that use our grouping methodology as a calendar on the bottom bar". Chosen by the user: a real calendar that scrolls, the current grouping inside each cell, and the buttons on the timeline, hidden with it. Chosen by the assistant: a week begins on Monday.
- **Terms** (user, 2026-12-31): "We probably need some term consolidation as there is a lot of verbiage", "document it somewhere to make it easy for you, me and other users to use consistent terminology". So `docs/terms.md`. An album is a **group**. No text on the screen changes before the user approves the table at its end.
- **Shared parts of the UI** (user, 2026-12-31): "Consolidate widely used ui elements into a single common element. This will also make systemwide modifications much simpler". So `crates/ui/src/frame.rs`; a new page, card or side panel uses it and has no title or spacing of its own.
- **Next features** (user, 2026-12-31): export to `.xmp`, a backup check, more file types, Live Photos, the best photo of a burst, a cleanup page and a trip story "should be implemented". Sharing is shelved. "We have had multiple things get shelfed, let's consolidate them to 1 place": so `docs/shelf.md`.
- **Export to `.xmp`** (2026-12-31): for a photo that has a file of another program the user said "skip and then later ask the user what to do". So the export leaves it out, and a question comes after it: leave them, or add what is missing. Chosen by the assistant: groups and people are also written as tags, because most programs read only those; nothing is written into JPEG files.
- **Pushing** (user, 2026-12-31): "push each later feature when tests pass". Then: "Groups of features go into betas. Individual untested features go into alphas." So each agreed feature in `docs/shelf.md` is pushed to the branch `next` (an alpha) once its tests pass, without a new question. A group of them goes to `beta/0.6` when it is finished. About the export, which went to the beta alone: "That's okay. There can be beta incremental versions". Nothing else is covered: ask for other work, and only the user merges into `main`.
- **File types** (user, 2026-12-31): "We should support all common file types" and "Unpopular formats should also be added". The list and the order are in `docs/shelf.md`.
- **All file types** (user, 2027-01-01): "Just do it all", as the answer to the question whether all six groups of types come before the other features, and whether PDF belongs in the library. Chosen by the assistant: PDF is a setting that is off at first, because most PDF files are no photos. SVG is always in.
- **Second disk** (2027-01-01): chosen by the assistant: a quick check by size, name, date and samples, not by each byte, because that takes hours. It is in the settings under Backup.
