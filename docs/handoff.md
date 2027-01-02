# Handoff: cloud/m1-engine

Written 2026-12-24. The task was the engine; the user then asked to continue to a buildable UI, so `ingest`, `engine`, `ui` and `app` are here too.

## Weak points that are still open, 2027-01-02
The user wants to "minimize the chances of something actually going" wrong, systemwide. These ten were found by reading the code of `465c3fa`; none was caused on purpose. **Nothing of this is built, and the user has not chosen yet:** ask which ones before you begin. Line numbers move, so search for the names.

**Protect the data of the user**

1. **All backups can be on the disk of the library.** The second folder is optional, and nothing recommends it. If that disk fails, the library and its backups are both lost.
   - *Do:* recommend a folder on another disk (`drives.rs` knows serial numbers), and tell the user if the last copy there is old.
2. **The copy in the second folder is not read back.** `back_up` in `engine/src/work.rs` uses `fs::copy` and `rename`, without a sync and without a check.
   - *Do:* sync it, run `backup::check` on it, and then give it its name.
3. **Silent damage to photos is not found.** `unchecked` in `engine/src/scene.rs` gives only pictures with several files of different contents, and shown ones that are known to be bad. A photo with one file is never checked. `check` in `work.rs` decodes files, but does not compare them with the stored BLAKE3 hash.
   - *Do:* read all files slowly in the background and compare hashes. Tell the user if the contents changed and the date did not. Offer a good copy if there is one (`second_disk.rs`). Never write to a file without a confirmation. Changes of other programs are no damage.
4. **A power cut can lose the last changes.** `synchronous` is `NORMAL` in `catalog/src/writer.rs`. The file stays whole, but the last commits (stars, groups, tags) can be missing. The comment there speaks only of photos, which a scan finds again.
   - *Do:* sync commits with changes of the user (`FULL`), and keep `NORMAL` for imports. macOS needs `fullfsync` too. Measure both.
5. **Small files are written in many ways.** Some are renamed without a sync: where the library is (`remember` in `app/src/place.rs`), the recent libraries, `first_look.rs`, `merged.rs`, the list in `write_times.rs`. After a power cut they can be empty.
   - *Do:* one function for all of them: write beside, sync, rename, sync the folder. `unfinished.rs` does most of this already. Forbid `fs::write` with `clippy.toml`, as for `catch_unwind`.

**Always start**

6. **A bad update has no way back.** `clear_up` in `online/src/update.rs` deletes the version before at the start of the new one (`run` in `app/src/lib.rs`), before it is known whether the new one works.
   - *Do:* keep `.old` until the library has shown. After two starts that failed, put it back, tell the user, and do not offer that version again. Consider that the old program cannot open a library with a newer format: then the backup from before the change is needed as well. Not for Android, where the system installs.
7. **A driver that crashes at the start is left out only if the user chose that card.** `trial::begin` in `app/src/trial.rs` returns at once for the automatic choice (an empty key).
   - *Do:* note each card that is tried. After a crash take the next one, and at last drawing without a card, if the system has that.

**Contain and find failures**

8. **A bad file ends the whole program, two times.** Only then does the `Journal` leave it out. Decoders of the system and our `unsafe` code for videos run in the process of the window.
   - *Do:* decode video, HEIC and RAW in a process of its own, which alone ends. This is the largest item, and phones need another way. Do it only if item 9 or real use shows such crashes.
9. **No search for new bad files.** `codec/tests/codec` and the tests of `video` have damaged files of a fixed kind. There is no fuzzing.
   - *Do:* give changed files to all readers each night on GitHub (`cargo fuzz`, or the random numbers of `testkit`). Keep each file that fails as a test.
10. **No test ends the program at random moments.** `trouble.rs` only leaves what such an end leaves, and `a_drive_can_leave_at_any_moment` takes away only the drive.
    - *Do:* end a real process at many moments of imports, moves, edits and backups. Then open the library: it has to be whole, and each photo in one of both places. Few moments in the usual tests, which have to stay fast, and many each night.

**Recommended order:** 1, 2, 4, 5, 6, 7 (small or medium, and they prevent the worst), then 10 and 9 (they find what nobody knows about), then 3, and 8 last.

**Rules for this work:** all failures go through `crates/faults` ("Failures" in `architecture.md`). Commits have no lines that name an assistant (`memory.md`).

## Failures and damaged libraries, 2027-01-01
On the branch `next`; how it works is in `architecture.md`, "Failures" and "A damaged library".
- **Not tried:** pulling out a real disk during an import, a move, an export, a copy to a second disk or a removal. The tests rename the folder that stands for the disk. Notes: an import that was interrupted can show as two imports, and after a restart, writing dates or `.xmp` files and removing duplicates need one click.
- **Not tried:** a real crash in a decoder of Windows, macOS or Android, a disk that is really pulled out for less than six seconds, and the system ending the app on a phone. The tests leave what such an end leaves.
- A forced end by the user (task manager) counts as an end. Two of them at the same large file leave it out until "Refresh library".

## Calendar, terms and shared frames, 2026-12-31
On the branch `beta/0.6`; the reasons are in `memory.md`.
- **Calendar** (year, month, week, day). Seen in pictures of a made-up library of 600 photos, 1280x800 and 720x500. **Not tried** with a real library, with fingers, or with 1M photos. The timeline is not there by itself in windows smaller than 700 x 480, such as a phone standing up, so there the calendar needs "Timeline" in the settings first.
- **Shared frames** (`crates/ui/src/frame.rs`) for six pages, six cards and three side panels. Next, if wanted: one kind of list with rows, which groups, trips and merges each draw themselves.
- **Terms**: `docs/terms.md`. The user has approved the table at its end.
- `packaging/test.sh` stops the viewer tests after 60 s. They need 62 s in the cloud container with 4 cores, where they pass without that limit.

## Trips and the release 0.5.0, 2026-12-31
From the branch `keep-screen-on`; the reasons are in `memory.md`, how trips work is in `architecture.md`.
- **Trips** are groups that the user makes. The program finds none by itself any more. Tried with made-up photos of two devices, in landscape and portrait (`ui/tests/viewer/trips.rs`), **not with a real trip**: whether the clues are enough to find out where photos were taken is for the user to say. The limits of a conflict (`APART_KM`) and how long a place counts (`REACH`) are guesses.
- **Formats 35 and 36** of the library: several masters, the last question, and places by hand. `36.sql` is the library of this release. When the next format comes, add 36 to `RELEASED` in `crates/catalog/tests/catalog/formats.rs`.
- **Colors and emblems of groups, categories, tags, `resolution:`** and a better search for copies came with the betas before.
- **Updates inside the app** on Android have not run on a phone.

## Not tried on a phone yet, 2026-12-30
Written without a phone; only the compiler has checked it for Android (`cargo clippy -p memories-video --target aarch64-linux-android`):
- **Videos in the app** (`video/src/android.rs`): pictures and colors, upright videos, sound together with the pictures, also over Bluetooth, jumps, the end, and 4K at 60 pictures a second. Colors become pixels on the processor; if 4K lags, the way is an `AHardwareBuffer` that the graphics card reads. Thumbnails of videos are not made on Android.
- **The button for updates**: the browser has to open and download the APK. The app had no permission for the internet before, so downloads of models never worked either.
- The search in the settings does not draw a keyboard of its own for touch screens without one, as the search for photos does.

## Start here: end of the session on the laptop, 2026-12-29
After this was written, `e23959c` (SD cards on Android) was pushed to `main` too; it has not run on a phone.

All work is in `main` on GitHub, last pushed commit `5045c7f`. v0.3.4 is released; the run for `5045c7f` (forward navigation, notices that lead to their photo, the fixed Android signing key) was still going when this was written.

**Check first:**
- That this run published a release (a release needs all tests and the Android job).
- Done: its APK is signed with the fixed key (the certificate is in the file). The user has to uninstall the phone app once before installing it.
- The user keeps the key and its password in `Documents/Memories-signing` on the laptop, outside the repository, and was asked to copy it elsewhere. CI gets them from the secrets `ANDROID_KEYSTORE_BASE64` and `ANDROID_KEYSTORE_PASSWORD`. `gh` is signed in on the laptop.

**From the branch `more-loose-ends`, merged into `main` on 2026-12-29:**
- **HEIC on a real card.** What took a second was photos of 48 megapixels: they were converted and made smaller on one thread, and decoded on the Intel graphics although the NVIDIA card draws. Now the photo is decoded in two halves on the card that draws, and made smaller by all processors while it is converted. From the click until it shows: 48 megapixels 814 to 226 ms, 12 megapixels 181 to 129 ms. Both cards gave the same picture as our decoder. The card also takes files that our decoder refuses. The first use of the card takes 0.25 to 0.55 s. Files were made with x265 and Windows, not taken with a phone.
- **Frame time**, a million photos, 1920x1080, RTX 3050, mean of dragging at the worst zoom: 3.5 to about 2.9 ms (2.7 to 3.1 in four runs). Longest frame when a new grouping arrives: trip 14.0 to 10.0 ms, year/month/day 17.2 to 14.7, year 5.7 to 3.1. A visible notice cost 0.3 ms in every frame, because its text was wrapped each time.
- **Intel graphics with a million photos:** 9 to 15 ms a frame far out, 3 to 5 up close (small libraries: 1.5 ms). It is the number of small squares in the window; fewer sines and texture samples changed nothing. Fewer and larger ones (`SMALLEST_PX` 1.5 to 3) give 10 instead of 15 ms, but the cloud looks coarser: a decision of the user.
- **Zooming into videos** (`ui/examples/video_speed.rs`): what Windows plays is smooth, also at 4K (30 pictures a second, about 2 ms a frame). Our own decoder (videos of JPEGs without sound, and all of them on other systems) lagged at 4K: 16.7 ms a frame while playing, up to 41, and 28 pictures a second. Now 3.3 ms, up to 5, and 30 a second; zoomed in at full 4K 24 to 26 a second. Pictures are copied to memory of the card on the thread of the video, and decoded two at a time. Decoding them on the card was tried: 28 against 30 ms for 4K on the RTX 3050, slower below that, and three times slower on Intel, so it stays on the processor.
- **"Look at all photos again…"** in the settings does faces, text and content again for the whole library, and keeps people and what was said about faces.
- **A deadlock in graphics drivers:** two runs of the UI tests hung while a Vulkan instance was given back as others drew. There is one instance for the whole program now (`Gpu::instance`), which is never given back.
- **Tests that failed at times:** in the editor a second notice lay over the photo, the wild hand of `chaos.rs` moved the log levels, and `menus::a_flicked_list_goes_on_and_a_touch_holds_it` took the card of ongoing work for the settings. That last one was the failed run of `2efa902`. Fixed. Two test programs at once share the clipboard folder, so `photos_are_given_as_jpeg_without_touching_them` can fail then.
- **The screen stays on** during long work, or always (System page of the settings, `awake.rs` in `app`). On phones `keep_awake` did nothing before, so slideshows went dark there too. Not tried on a phone or a real screen. It does not help when the user switches the screen off or goes to another app.
- **Touch and turning.** Two fingers turn the view on all systems, as does a drag with Alt, with a compass over it. It first turned the photo itself, which the user did not want: "this compass isnt for editing the photo, its just for rotating the live view". Turning, cropping and straightening a photo is in the editor, which has a button on open photos now. Fingers that Windows takes away no longer stay on the photo; simulated touches (`InjectTouchInput`) in a real window were tried with the first form only. **Not tried:** a real touch screen, a phone, the trackpad of a Mac, and Alt alone, which should no longer open the menu of the window.
- **Two tests that failed at times, one cause:** a notice lay over the photo. In `coming_back_to_a_photo_reads_nothing_again` the double click hit "1 photo added", which comes two seconds after an import; in `colored_edges_are_the_same_in_the_editor` the colors of "Thumbnails are ready" were compared with those of the photo. `quiet` in the tests waits for the news of an import now, and both passed 48 of 48 times (4 of 28 failed before). The second notice was a fault of the program: it came after a change to a single photo and covered it. Now thumbnails that were made again are only told after 10 seconds of work, or if a file could not be read.
- **Fewer and faster tests** (branch `keep-screen-on`, 2026-12-30). The user: "900+ tests is also probably too much. I really need the tests to be done in under a minute", "key tests for ensuring business logic", "we should actually never have any timing tests". About 260 of 887 tests are gone: looks, animations, numbers of the layout, speed, and what others test too. What stays: safety of files, damaged files, upgrades, undo, search, grouping, copies, imports, drives, the scheduler, and one test for each main task of the interface. `packaging/test.sh` runs all test programs side by side: 252 s before, 35 to 50 s now on the laptop. It is in CI too, with one Windows computer instead of five. What was slow: each test opened all graphics cards (`Gpu::for_test` opens the best one now), and waited for drives and cameras as long as a user (`Engine::hurry`). More than 16 windows at once need more memory than a card of 4 GB has.
- **Found by running the tests side by side, and fixed in the program:** the backup of each day could be made while an import was still hashing photos, so that going back to it made all thumbnails again; it waits for them now, up to an hour. A half written export stayed in the folder if a scanner for viruses was reading it. Not tested any more, because it needs real time: that a job waiting for room in the next lane is not taken for stuck.
- **A crash, found and fixed.** Threads that looked for graphics cards at the same time, for the first time in a program, crashed inside the driver of NVIDIA: it loads its part for ray tracing at the first question, and a second thread used it half loaded. `Gpu::ask` in `crates/gpu/src/lib.rs` lets one thread ask at a time. With four programs at once, the start of the viewer tests crashed 13 of 101 times before and 0 of 71 after; `crates/gpu/tests/at_once.rs` alone 11 of 81 before and 0 of 50 after. Version 0.3.7 did not crash in 44 starts, so it most likely came with the one graphics instance (`9436bb2`).
- **Tests that failed on GitHub after the merge** (run 52477318323, nothing was released). Two had faulty checks, corrected: `words_in_photos_are_marked_and_copied` waited for a moment that can pass between two looks, and `a_video_plays_pauses_and_goes_to_any_time` took the picture before for the first one. **Open:** `a_video_of_jpegs_plays_in_time` (engine) once did not learn the length of its video for 20 s while other tests went on. 166 runs here were fine and the cause is not known; it says the state of the video now if it fails again.
- **People, search and groups** (branch `keep-screen-on`, 2026-12-30; the reasons are in `memory.md`). People are assigned from the menu, for one photo, chosen ones or a group. Whom the user assigns to a photo is an example for the faces of that person (`likely` in `engine/src/people.rs`), but only a guess until confirmed; tried with made-up faces, not measured with real ones. Suggestions fill the window and scroll. `person:` finds what has a person, and `!` before a filter or a bracket turns it around. Searches that find the same are shown as one. Filters are copied and pasted. The search begins half a second after the last letter, and a word without a filter finds all folders that it fits. A photo in a new window and a slideshow are one kind of window now (`strip` in `ui/src/viewer.rs`); on two screens this was not tried. The filter and the text about a photo step back while a photo is large, and that text also far away. With Ctrl, or the button beside each group, a photo goes into several groups at once. **Not tried:** pasting on Android (`paste` in `android.rs`, compiled only on GitHub). iOS cannot paste yet.
- **No more tests of time** (branch `keep-screen-on`, 2026-12-30). 24 tests waited a while or needed something to be fast or slow enough. Found by changing them, and fixed in the program: two backups in the same second had one name, and the second replaced the first; and photos that arrived while dates of files, places, RAW hashes, faces, text or content were being looked for could be left out until the next scan, because the answer of the older pass came after them (`Pass` in `engine/src/coordinator.rs`). The second one was the failed Linux run of `cdc3719`. `full_disk.rs` was changed too, but needs a small disk and was not run.
- **Notices, groups and searches** (branch `keep-screen-on`, 2026-12-30). Each notice about photos leads to them: the numbers in its text are links, for what failed as well, and they still work after a restart for up to 5,000 photos (`Event::About` in the engine, `Offer` in `ui/src/notices.rs`). "Add to group…" lists what was assigned last first. A folder in a new window opens at its first photo. Several words that no photo has together find those with any of them (`Found.partly`).
- **Tests draw on a pretended card** (`Gpu::pretend`, wgpu's own "noop"): it checks every call and draws nothing. Only `Test::with_pixels` takes the real card. `Test::for_pictures` is for tests that save pictures to look at.
- **Two Windows tests failed on GitHub** (run 52566689844) and are fixed. In `finds_photos_again_after_everything_moved` a scan during the first import made some thumbnails twice, which costs time and loses nothing; the test counted them. `a_gpu_makes_the_same_thumbnails` had 30 s in all with a card in software; `until` in the engine tests now counts from the last progress.
- **Alpha, beta and release builds** (`releasing.md`). v0.4.1 is the first beta, from a branch then named `beta`. **Not tried yet:** the whole way of a release (pull request from `beta/...`, merge, tests, publishing), installing a beta over a release with the updater, and opening the page of an alpha from the program.
- **Two faulty tests corrected.** `a_video_plays_pauses_and_goes_to_any_time` took the black screen before the first picture for that picture. `everything_can_be_taken_back_and_done_again` noted the state before all was done.
- Tried and taken out: the quicker hash of `photos.rs` (`Numbered`) for `Versions`. It saves about 0.1 ms a frame, only with edited photos and 8,200 of them in view.
- **Seven more tests removed** that repeated a setting or a look: 55 with those before.
- **Memory cards on Android** (asked for twice): importing from a chosen folder did nothing at all there (`pick_folder` is empty on Android); it opens our own chooser now. Cards in a USB reader were not listed. They are asked for with `getStorageVolumes`, and the page of the system for "All files access" opens once if there is a card (new permission `MANAGE_EXTERNAL_STORAGE`). **Not run on a phone, and `android.rs` was not compiled here:** the calls into Java were type-checked alone. To try: a card in the slot and one in a reader, RAW files on them, and saying no.
- Not begun: RAW developed by shaders, search by content on the card, the list under "Android" below, giving back space in `ThumbDB`, thumbnails that do not follow a changed file, and keeping saved places when a library of millions opens (16 s for 5 million).

**From the branch `loose-ends`, merged into `main` on 2026-12-29:**
- Imports from phones come in batches and go on after an interruption (`engine/src/phones.rs`). Never tried with a real phone.
- A paused video stays where a jump led, and one that opens slowly is waited for.
- **Frame time:** the user wants it as low as possible, also on screens of 120 Hz and more. From 12 to 64 px a photo, the base layer drew all photos of each group in view; now it draws ranges around the visible ones (`few_ranges` in `ui/src/photos.rs`). Looking for pictures of a photo is cheaper (`NumberHasher`). A million photos in one group, 1920x1080, RTX 3050, worst zoom: 5.5 to 4.2 ms a frame, the slowest frame while zooming 8.2 to 5.7 ms. As in a library: about 2 ms, slowest 6.7 (before the cheaper look). What is left: `frame: plan` at about 13 px a photo (2 ms), `frame: controls` (0.4 ms in every frame), and one frame of 14 to 17 ms when a new grouping arrives, mostly the graphics card. Thumbnails that arrive while zooming are not in these numbers, and weak graphics were not measured.
- **Settings, System, Frames:** VSync, triple buffering, low latency (`pace` in `app/src/window.rs`). All were shown in a real window with an empty library; tearing and delay were not judged by eye. Without VSync, what only drifts is still drawn no more often than the screen shows it. Other screens of a picture over several screens keep their own way.
- **Tests:** 48 were removed that repeated a text, a color or a curve, or what another test checks. Still to be looked at one by one: most of the long ones in `ui/tests/viewer` and `engine/tests/engine`.

**Asked for and not done:**
- "All of the background tasks that are long running should be resumable through the same mechanism." Everything that copies, writes or removes files resumes through `unfinished`; recognition and the other passes start over from the first photo and skip what is done. Looked at on 2026-12-29: no finished photo is computed again, because each pass saves its result for each photo and asks only for photos without one. Only the walk through the list repeats. An import from a camera or card was forgotten after a crash, because its word was not read back from `unfinished.txt`; it goes on now, and a source that is gone is told.
- Android: copying a photo or its JPEG, sharing, export, restoring from a file, a second library, updating from inside the app (the list under "Android" below).

**Waiting for the user to try or say:**
- On the phone: adding a folder, the top band, the system keyboard (autocomplete and non-Latin input may not work), copying text, videos (new permission).
- On the laptop: the forward button, the links in notices and "Try again", momentum in lists.
- A middle click on the taskbar icon "did nothing"; what they saw is not known.
- A grey wash over photos in nested groups, probably from regrouping while it lagged; not reproduced.
- MTS sound after the fix, and the video viewer test that fails on the laptop (see below).

**Also known:**
- The second library on the laptop has reading of text switched off, and the user said not to switch it on. Never look at its pictures.
- `editor::a_photo_is_changed_in_the_editor` is fixed: a notice came late and lay over the photo (`until_shown`). The same was later found in `colored_edges_are_the_same_in_the_editor`, see above.

## Android, after the first real phone (2026-12-29)
The user installed the APK; the first import worked. Built since, **none of it run on a phone**: a folder chooser drawn by the program (`ui/src/browser.rs`, tested on a computer), space for the bars of the system (`insets` in `app/src/platform/android.rs`), the keyboard of the system instead of our own, the video permission, and "Copy the text in it". `android.rs` cannot be compiled without the Android tools; its calls into Java were type-checked in a scratch crate.

Still missing on Android: copying a photo or its JPEG (needs a content address for the file, so Java code), sharing, export, restoring a backup from a file, a second library, and an update from inside the app. CI signs the APK with the key in the secrets `ANDROID_KEYSTORE_BASE64` and `ANDROID_KEYSTORE_PASSWORD` (the user keeps a copy outside the repository; its certificate begins `E2:CB:99:4E`), so that a new APK installs over an old one. Releases up to v0.3.4 had a new key each time: those have to be uninstalled once.

## For a session on a computer of the user (2026-12-28)
What the cloud cannot do. Do these first, when the program runs on a real machine.

The cloud session of 2026-12-28 ended here (random interface test and thread check, all in `main`). The open faults are under "Next" below, the ones that begin with "Open".

**Old branches:** deleted on 2026-12-28. Only `main` is on GitHub.

**Open, found on the laptop (2026-12-28):** `a_video_plays_pauses_and_goes_to_any_time` times out waiting for the first picture on an RTX 3050 with Vulkan, where "pictures stay on the graphics card". It did so before that day's work too. Not yet tried in the program. `videos_play_beside_each_other...` failed once in the whole set and passed alone.

**MTS sound, heard on the laptop (2026-12-28):** it dropped in and out, because the sound landed 0.6 s behind after each jump that was to put it right, about once a second. It is sent ahead by as much now (`lateness` in `video/src/windows/player.rs`). Measured with one file of the user, not yet heard again. To hear: pause, jumping and several files. That it sounds tinny is the recording: our decoder and ffmpeg give the same, 41 dB apart.

**Never tried on real devices:**
- Sound of an `.mts` video with Dolby Digital: heard at all, together with the picture after pause and jumps, volume.
- Search by content: download, the speed of the first pass, whether `shows:` finds too much or too little.
- Photos from a phone over USB (iPhone and Android).
- Writing corrected dates into files and putting the old ones back (copies first).
- The new start after a lost graphics card.

**Better on a real machine:** see `docs/shelf.md`.

## Next: 2026-12-27, evening, from the laptop to the cloud
The session on the laptop has ended. Everything it finished is in `main`, also videos that stay on the graphics card. Begin from `main`.

**How the user wants it:** push after each step. On 2026-12-27 the user let finished and tested items go to `main` without a new question; ask again in a later session. Run only the tests that a change concerns, and in the background.

**Unfinished, to go on with:**
- **Sound of MTS videos**: where Windows cannot decode Dolby Digital, a second, sound-only media engine plays what our decoder (`video/src/ac3/`) makes, beside the pictures (`OurSound` in `video/src/windows/player.rs`). **Never heard:** the machines of GitHub have no sound device. To try on a computer: a long camera file, pause, jumping, the volume, and whether sound and picture stay together.
- **Photos from a phone over USB** (`crates/phone`, `engine/src/phones.rs`): Windows only, tried with a pretend phone only. To try with an iPhone and an Android phone: whether it is offered, how long the count takes, whether all photos arrive with the right dates, and a locked phone. The photos get the name of the phone as device name.
- **Search by content** (`shows:cat`, off by default): `crates/looking` runs a model behind the trait `Looker`, on the processor (about 40 ms a photo on 4 cores, not on the graphics card yet). Results are in `sights-<model>.db` (one file for each model, so a change of model and back computes nothing again), 512 bytes a photo. In memory they are one block of numbers for each 4096 photos, and what a search found is kept until a photo is added. **To try on a real library:** whether the threshold finds too much or too little (`MARGIN` in `looking/src/clip.rs`, set with 10 sample photos only), and the speed of the first pass. Another model needs a line in `MODELS`, and code if it is not of the kind of CLIP.

**After that:**
- RAW developed by shaders, with the result staying on the card (`develop_raw` in the examples measures it now). Later the same for HEIC, which is still copied to the processor and back.
- The cleanup of the code: one list of commands (name, key, action) for keys, menus, hover texts and F1; numbers of controls as types; `Viewer` and `Coordinator` in smaller parts; one table for settings; smaller test files. Small steps with the same behavior. Done on 2026-12-28: `Viewer` and `Coordinator` are split into `viewer/` and `coordinator/`, and the UI tests into `tests/viewer/`. Also the settings are one table (`coordinator/settings.rs`), and a test (`ui/src/ids.rs`) finds equal control numbers. Then (same day): numbers of controls are a type (`Id` in `widgets.rs`), and all key strokes are one table (`ui/src/commands.rs`). The cleanup is done, and the version is 0.3.
- "timed out: the faces" in `chaos.rs` (seen 2026-12-28) is very likely fixed: faces, texts and looks were not shown if "no more photos" was answered after the last photo was done (`show_faces` and others in `coordinator/scheduling.rs`).
- **The screen could go on to draw without end** (`never came to rest`). A cause is fixed (2026-12-28): a control on top with the number of one that it covers (dialog over picker, editor tabs over the tab bar) never settled while the mouse was on it (`Interaction::animate`). That this is what the random test saw is likely, not proven. Chaos testing is burn-in for finding faults, not a part of the usual work, and not the way to fix them.
IES_CHAOS=30` runs it 30 times as long, `MEMORIES_SEED` chooses other actions. It does not press the key that records the speed: a recording is one for the whole test program.
- Speed with 1M photos (2026-12-28, 4 cores): the first layout takes 1.5 s, about 1 s of it to place the photos, and sorting 0.18 s. A layout after a change of keywords takes 70 ms (before: 280 ms), because copies and series are kept while no file changes. Commands for 10,000 photos take 45 to 65 ms (measured again, the older 0.3 s does not happen here).

**To try on the computer of the user:** the rest of this file, and what is new today: one stop for each swipe while zooming, the movement up close, MTS without sound, Ctrl with + - 0, Ctrl+Delete, the place for what is going on, the colors of notices, and that faces and text wait for the graphics card.

## Start here: 2026-12-26, from the laptop to the cloud
`main` has everything that is finished; a push to it publishes a release if all tests pass (the first with a new name is v0.2.0). Start from `main`. Read `CLAUDE.md`, `memory.md` and this section first.

**How to work:** the items of this list may be merged into `main` once each is complete and tested; ask the user before any other push to `main`. Not testable in the cloud, so say so and leave it for the laptop: a real GPU and its speed, windows of Windows and macOS, Media Foundation, the recycle bin of Windows, and the photos of the user (Sony RAW, MPO).

**Finished on 2026-12-26 and merged:** `stereo-photos` (3D pictures), `timeline` (with "On this day" and wrong camera clocks, format 14), `remove-duplicates`, "Consolidate Library", `raw-reader` (Sony RAW, format 15), `videos` with playing them (format 16), a faster change from the thumbnail to the photo, a smaller catalog (format 17), changes to photos (format 18), and imports with numbers, an overview, and cameras and dates that the user adds (formats 19 and 20), groups inside groups, the slideshow, the start screen, the map, and quick sorting. No branch with features is left. Their notes are in `docs/handoff/`.

**To try on the laptop, because the cloud cannot:**
- 3D pictures by touch and on a real GPU, with files of cameras other than the Nintendo 3DS, and pairs with an EXIF orientation. Thin things in front, such as a wire net, still tear. Finding the distances took 165 to 380 ms, the goal was 100 ms.
- The timeline with a finger and with 1M photos, and how it looks in narrow windows.
- "On this day" over midnight and after the computer slept.
- Correcting the clock with a real camera, and whether other programs read the date in exported JPEGs.
- **Playing videos on Windows** was only run by the tests on GitHub: a small video of JPEGs without sound, decoded on the processor. The pictures and the time were right. Not tried: MP4 and HEVC (Windows may need a package for it), sound and whether it stays in time, upright videos of phones, a real GPU, and the use of the processor with a 4K file. The log says what decodes (`--log info`).
- **The freeze of 2026-12-27** (a video of the user, Windows report "Cross-thread; Deadlock"): a call of Media Foundation did not return, all workers waited for it, and closing waited for the workers. Now each picture of a video has a thread of its own and 20 s, a new decoder is made after the driver was reset, the processor takes over, closing hides the window and ends after 30 s at most. The waiting is tested (`patient.rs`), a driver that is really stuck cannot be made here. In the log: "the GPU is stuck", "something does not end". Also not run here: `TerminateProcess` at the end.
- **Stuck jobs**: a worker whose job gives no sign for 20 s is replaced, after two minutes (20 for work on all of a library) the job is given up and a notice says so (`watch.rs`, `failing.rs`). Look whether a notice comes for something that is only slow, such as a drive in a network or a backup of a very large library. `USUAL` and `LONG` are the times.
- **HEIC on the graphics card** (`windows/still.rs` in `video`) runs on real cards since 2026-12-29 (see the top). Checked before that: how files are taken apart, the settings (the same bytes as from `dxva.h`, and the same values as ffmpeg reads), and how the tiles become a photo (the same pixels as our decoder, in all four orientations). To try: `cargo run --profile quick -p memories-video --example heif_facts -- PHOTO.heic` says what the file is and how long the card takes, or which step fails. In the program, `--log info` says "HEIC photos are decoded by …" with both times. To measure the processor: `-p memories-codec --example heic_speed -- PHOTO.heic`, and `--example develop_raw -- PHOTO.ARW` for RAW. On 4 cores here: 12 MP HEIC 489 → 131 ms, RAW of 24 MP 883 → 265 ms, and 437 → 129 ms for the window.
- **Next for speed:** RAW as shaders, with the result staying on the card. The same for HEIC, which is still copied to the processor and back.
- **Thumbnails of videos** come from the first picture, with `MF_LOW_LATENCY` so that Windows gives it out at once. How long they take is in the log (`--log debug`, "picture of a video in"). Look whether any are wrong or green. Old thumbnails, from one second into the video, stay as they are.
- **Videos that play while one zooms in**, up to four at once with the sound of the last one, whether they get sharper without a jump, and whether opening them early is quick enough and does not disturb zooming on a real GPU.
- Opening a video in another program on macOS and Linux.
- The warning about a nearly full disk, and its number, on Windows.
- Sony RAW: whether the change from the preview to the developed photo is seen, noise at high ISO, and how long it takes (2.5 s for 24 megapixels was measured on a busy laptop, on one thread). Photos taken with the crop of APS-C, and with Adobe RGB.
- The review of duplicates with real copies and the real recycle bin of Windows, and the colors of its outlines on a real screen. The dates in the trash of Linux are in UTC.
- Consolidate Library with real folders on two drives, above all from a USB drive or a memory card: moving between drives was only tested by its parts, because the cloud has one disk. **Have a backup of the photos before the first try.**
- **Opening a photo:** whether the change from the thumbnail is still seen. A large JPEG is decoded by all processors now. In the cloud, on four cores, a 24 MP photo at half size took 54 ms instead of 132, and all of it 131 instead of 133 (4:2:0; with 4:2:2 65 and 138 instead of 177). `one_photo` and `zoom_speed` measure it. Not measured: a real GPU, where the upload of 24 MB per frame and the fade of 0.18 s come on top. Brightness and color were compared on a made photo and are equal.
- **Thumbnails of Sony JPEGs** come from the picture of 1616 x 1080 in the file, if its shape, its end and the list agree (`mpo::smaller`). Tried with made files only. To look at with real ones: is it used (an import is several times faster if the disk can follow; decoding takes 9 ms instead of 83 to 124), and does the photo jump or change its look when it replaces the thumbnail? If so, remove `enough` in `work.rs`.
- The upgrade of the catalog to format 17 with the real library, and its size after it. A copy is made before, as always.
- **Groups inside groups** with real groups. The first time that a group goes into another one, and each time that there is one step more, everything is arranged anew once, because the places are saved for each depth.
- **The overview of an import** (it opens at the left after the user has added something, in windows of 1000 logical pixels or more; else "What came with each import" in the settings): whether it is welcome after each import, and what is missing in it. Photos from before have no import, because nothing noted when they came: `import:none` finds them.
- **Changing photos** on a real GPU: whether the colors in the editor are the same as in the photo afterwards (a test compares them in software, to a few steps of 255), how the sliders feel, dragging the crop with a finger, and how long it takes until a large photo has changed. Whether the names and strengths of the sliders are what the user expects.
- **Slideshows on several screens**, which the cloud does not have: one window with its own group on each, all going on smoothly with large photos, also while another program is in front. "Remember slideshows" and starting them again: whether each comes back on its screen in full screen (the screens are known by the name that the system gives and their place, so moving a screen in the settings of the system makes it unknown). Whether the screen stays on for longer than its usual time on Windows, macOS (`caffeinate`) and Linux (`systemd-inhibit`), and goes dark again afterwards. Whether the mouse pointer goes away and comes back.
- **Sorting quickly** (key Q, the button with a check mark, "Sort …" in the menu of a group or of chosen photos): whether the next photo is there at once with real photos of 24 MP and more, whether swiping up and down is right for pick and reject or happens by accident, and whether one wants to see more about a photo there, such as its sharpness.
- **Text in all languages** on Windows, macOS and phones: emoji in color (the newest kind of colored outlines, COLR version 1, is not drawn; then those of another font or without color appear), Arabic, Hebrew, Hindi, Thai, Chinese, Japanese and Korean in names of groups and files, and how long the gap lasts until a font is found for the first time. Typing them with the input methods of the system. The keys on the screen for touch have only Latin letters.
- **Cameras and memory cards**: whether the card appears for a real one on Windows and macOS (asked every 3 seconds; macOS asks `diskutil`), with the slot of a laptop and with a USB reader, how long counting takes on a full card, pulling it out while it is copied, and whether it can still be ejected. Cameras that connect as a media device (MTP or PTP, as most phones do) have no drive letter and are **not** found: set the camera to "Mass Storage", or use its card. Nothing starts the program when it is closed.
- **Bursts** are shown as one photo from now on without turning it on. Whether that is right for the real photos.
- **Light and dark by the background**: whether the title bar of the window follows on Windows and macOS, and whether the calculated panels please with the colors that the user has mixed. They look different from before.
- **Colors of groups**: the title of a group with a color, and of everything inside it, on a real screen. The catalog has format 21 now, so an older program refuses to open the library.
- **Exposure brackets** with real files of a Sony (format 23): whether the camera writes `ExposureMode` 2 for each kind of bracketing, whether hand-held and slow series are found whole, RAW with JPEG, and white balance or DRO brackets, which must stay apart. After the upgrade all photos with a camera are read once more in the background, only their first part; how long that takes on a slow disk is not known.
- **Merging exposures** ("Merge 5 exposures" in the menu of a series) with real photos: hand-held, with leaves and people that move, against the sun, and from RAW. Only made pictures were tried. How natural the result looks is a matter of taste: the shares are in `quality` and the bright end in `tame` (`fuse.rs`). The result has 8 bits for each color and is no HDR picture for HDR screens. Folders in `merged` are not part of the backups, but can be made again.
- **Correction by the name of the lens** ("Correct the lens of …" in the menu, "Correct this lens" in the editor) with real photos: whether lenses are found by what cameras of all makers write, and whether the corners get right. JPEGs of most cameras are corrected by the camera already, which their files do not say; correcting them again bends lines the other way. Sony RAW with numbers in the file is left alone. Photos that were taken with only a part of a large sensor (APS-C mode) get the numbers for all of it.
- **Colored edges** ("Correct this lens" takes them back as well): whether red and blue lines at the edges of real photos get less, best seen at 100 % in a corner with branches against the sky. Only made pictures were tried. If they get stronger, the direction is wrong: see `apart` in `core/src/edit.rs`.
- **One picture on several real screens** (settings, System; then F11): whether each window lands on its screen on Windows and macOS, also with screens of different sizes, scales (125 % and 100 %) and refresh rates, whether everything moves smoothly on all of them, whether moving the mouse from one to the other works while dragging, what the taskbar and Spaces of macOS do, and what happens when a screen is unplugged. Things have the same size in pixels on all screens, so on one with another scale they look larger or smaller.
- **The sliders for the lens** in the editor with real photos: whether they reach far enough (100 moves the corners by about 18 % and makes them about three times as bright), and how it feels to find a straight line without a grid.
- **Notes, status, captions and telling a lens** (menu of a photo): whether captions from the programs that the user has are read right (tried: made files with EXIF, the fields of Windows and XMP). The first part of every photo is read once more in the background.
- **Missing originals and drives that return**: unplug a real drive and plug it in again while the program runs, also under another letter; it should take about 3 seconds. Whether a sleeping or slow network drive causes trouble. "Look for the original" after a folder was moved by hand. Whether half transparent is the right strength (`VEIL` in `photos.rs`).
- **Merged groups** (format 25): the view with real groups of thousands of photos, and whether the words in it are clear.
- **Possible duplicates** with the real library: whether the pairs above 80 % are right and whether those from 25 to 50 % are worth showing (limits in `confidence`), and how long the search takes. In tests with made pictures, 34 of 40 copies with a small part cut off anywhere were found without help from time or name, and all others that were turned, mirrored, brightened or cropped to a square. Not looked for: less than about half of a picture, straightened by a few degrees, black and white with a filter, frames and text added. The catalog has format 22 now.
- **The map** with the real photos (key W, the button with a pin in windows of 900 logical pixels or more, "Photos on the map" in the settings, or "Show on the map" in the menu of a photo): how smoothly it moves on a real GPU, pinching with fingers, whether pictures that are close together are grouped as one expects, and whether names of cities come at the right size. The table has 560,000 points; the coarse one is used while more than about a sixth of the world is in the window. Only one GPU upload of 12 MB was made in the cloud, in software.
- **The start screen** on Windows and macOS, which the cloud does not have: whether the window appears without any white, also if it is slow to find the GPU, and how long it takes with the real library. `--log info` says "the window shows after", "everything is ready after" and "the library shows after". On Linux with a software GPU it was 0.07 s, 0.2 s and 0.55 s with an empty library. On phones, whether going away during the start does harm.
- **People** with real photos: whether faces are found (28 pixels or more in a photo of 1600), how many guesses are wrong, how many groups one person falls into, and how long it takes (measured here in software only, with one test face). The limits are at the top of `who.rs`. How sharp small faces are in the view; they come from the thumbnail, and up to 24 at a time from the photo. Whether the words are clear.
- **Dolby Digital in MTS** (2026-12-27): the user tested six files of JVC and Sony cameras on Windows 11 26H2. It has no decoder for AC-3, and then Media Foundation refuses the whole video. The sound is hidden from it now (`Hidden` in `video/src/mts.rs`), so that it plays silently, and a message says why. To check in the app: that these videos play, that one can go to any time in them, and the message. Next: an own decoder for AC-3, in time with the pictures.
- **Videos stay on the graphics card** (2026-12-27): the decoder writes four textures in turn that the card which draws opens directly (`video/src/card.rs`, `gpu/src/shared.rs`), instead of sending each picture through the processor. To try with a 4K video of an iPhone, playing and zooming in: whether it is smooth, whether the colors are right, and which way the log names ("a video is decoded by ..."). Once with Vulkan and once with Direct3D (`WGPU_BACKEND=dx12`). GitHub only has a card in software, with Direct3D 12.
- **Work waits for the graphics cards** (2026-12-27, `nets/src/team.rs`): only tried with pretended cards and one in software. To check on a computer with cards: that text and faces go on quickly, that thumbnails of new photos and closing the window do not wait for it, and how busy the processor is.
- **Text in photos** (settings, Library, "Text Recognition"): only made pictures were tried. How much is read right in real photos of signs, menus and documents in English, Japanese and Chinese, which wrong hits a search gives, and how long it takes (0.65 to 1 s for each photo on one processor here). "Copy the text in it" on Windows and macOS.
- **Models on a real graphics card**: `--log info` says for each card "looking for faces on …: 5 ms instead of 80 ms on the processor", or why it is not used. In the cloud only a software card was tried, which gives the same results.
- **Choosing the graphics card** (settings, System, "Graphics cards") on the laptop with two: changing the one that draws without a new start left the user with a dead window (2026-12-27), so now it asks to start again. A card that does not get the library to show is left out at the next start (`trial.rs`). To try: both cards, and whether the ones that are off stay idle in the debug overlay (F3).
- **Choosing photos** with a finger, a pen and Shift and Ctrl; whether the brush has the right size (`BRUSH` in `choosing.rs`).
- **Deleting facial data** (switch off "Facial Recognition"): whether the program starts again by itself on Windows and macOS, and how long it takes with a large library. The database is written anew, which needs as much free space as it has.
- **Folders by date** for a real camera. Videos and files without a date get the day when they were written last.
- **Downloading a model** from inside the program. The addresses were only asked by the test in CI (`github_answers_as_expected`).
- **The updater**: from one published version to the next, on Windows, macOS and Linux. Possible for the first time with the second release that has it.
- The rings of small groups while zooming out: they get fainter with their size now, and never vanish at once.

**List of 2026-12-26, agreed with the user, who said "continue through to completion".** Cross out what is done:
- [x] A. Search: suggestions from the library and from what is searched for often, badges for filters, Escape keeps the search, the red box "Filtered by:". Duplicates on a drive that is away. The middle photo of a burst on top; the user can choose another one. Releases that do not wait for Macs. The promise of the author before the first setup, with "Next". Progress and text at the start, and a title that breathes.
- [x] B. Badges everywhere, × for one term, "Did you mean camera:?", filters as suggestions, icons in badges, a switch for remembering searches, a backup before merges are saved.
- [x] C. Updater (off until turned on; tells, then installs after one click, with a backup first) and downloading the models from inside the app.
- [x] D. Faces: opt-in (settings, Library, "Facial Recognition"), with a view of all people, guesses to confirm, and "Who is in this photo…" in the menu. `crates/faces` has the models (YuNet inside, SFace as a file), people as groups. AuraFace is a choice since 2026-12-27.
- [x] E. Random tests: everything in the catalog against its file, undo and redo, search with odd text, and importing, moving, gathering and removing in any order (`MEMORIES_CHAOS=10` tries more). They found: photos that were moved right after their folder was added stayed as broken doubles; thumbnails that failed during a move were not tried again; a lone sign such as `&` made a search find nothing; "Consolidate Library" without anything to move said nothing; anything with the name of a photo that is no file could block a worker.
- [x] G. Colored edges from Lensfun (format 28).
- [x] F. One picture across several screens: settings, System, "Full screen on several screens", then F11.
- Crops from Lightroom wait: the user cannot give a catalog for tests now.

**Next, in this order:**

   **AuraFace** (fal, Apache 2.0, a ResNet-100, 260 MB from huggingface.co) is in. With 600 pairs of LFW, SFace with 8 bits recognized 99.3 % of the same people and mixed up nobody; AuraFace 98.3 %, and nobody. It needs 0.5 s for a face on one thread, SFace a small part of that. So it is not the usual one. Whether it is better with children, profiles and old photos has to be seen with the photos of the user.

1. **What is left of the changes to photos:** crops from a catalog of Lightroom. Nobody has checked how it stores them, so nothing is taken over. To check with a real catalog on the laptop, with one photo each: only cropped, cropped and straightened, turned and cropped, and flipped. To look at: `orientation` in `Adobe_images` (it seems to have the turns of the user, as `AB`, `BC`, `CD`, `DA`), and `CropLeft`, `CropTop`, `CropRight`, `CropBottom`, `CropAngle` in `text` of `Adobe_imageDevelopSettings`. The questions: do they count from the stored or from the upright photo, and what do the corners mean if there is an angle? Then `compare` in `engine/src/lightroom.rs` can call `edits::plan`.

**The processor and the GPU make thumbnails together** (`gpu_import.rs`, `Verdict::Helps`): tested, but the gain in the app was not measured. `gpu_speed` promised 66 photos/s instead of 54.

**Tried: hardware for JPEGs.** With ffmpeg on the busy laptop, the block of the Intel GPU (Quick Sync) decoded 13 photos of 24 MP per second and the RTX 3050 through CUVID 4.7, against 54 of 21 MP for the processor. Not worth it for thumbnails. For playing videos the user wants the hardware of every platform.

**Stars:** `★★★` finds exactly three now, because that is what the user expected. `stars>=3` finds more.

## Export, settings, imports and recovery
Written 2026-12-26 on the user's laptop, on the branch `cloud/location-grouping`. See "Nothing is lost by a crash", "What the user looks at comes first", "Far out" and "Export" in `docs/architecture.md`, and `memory.md` for what the user asked for.

**Checked on the laptop with copies of real data:**
- The library of the user was upgraded from format 9 to 13 with all 1,654 photos, and with a backup before.
- A real catalog of Lightroom Classic with 1,241 photos: 226 changed, which are the 226 that have a rating there. 138 were not found, all of them videos (`.mts`), which are not supported.
- The two engine tests that failed on this laptop with "Access is denied" pass: Windows does not allow renaming a folder while something in it is watched, so tests with disks do not watch.

**Not verified:**
- Neighborhoods, cities and trips with real photos: only 2 of 1,654 have a location.
- Photos of the iOS library have their location now. Those that were added before keep none until they change.
- An interrupted import after a real power failure. Tests stand for it: a list with half of the work done, and closing in the middle.

**Known limits:**
- If the process ends between the removal of a photo and its RAW file while both are moved under a new number, such as "a (2)", the RAW file can get another number. Nothing is lost.

## Search, location and the catalog as a graph: cloud/location-grouping
Written 2026-12-25 in the cloud. The catalog has format 13 now: **an older version of the app refuses to open a library that this one has opened.** Upgrading from formats 1 and 9 is tested; nothing is lost.

**Done:**
- All tests pass again. Causes of the failures of the day before:
  - The slider for the background and later controls were below the edge of the small test window. The tests scroll now.
  - Two tests used a position from before a photo drifted, or looked for a shake after it was over.
  - `growth_and_new_ones_change_little` was right: large new groups were put at the edge and wasted space. `settle.rs` now pushes the edge inwards (`draw_in`). The worst case grew 1.26 times instead of 1.52. Years inside a device needed up to 1.93 times the width of a new arrangement, now about 1.08.
  - The closest photo density (65%) moves photos a little more than the test allowed: half of them by 0.61 of a photo. Only that limit was raised.
- `the_wheel_zooms_in_on_the_photo_under_the_mouse` never failed in the cloud, so the cause on the laptop is **not proven**. Found on the way and corrected: when the library changed during a zoom, for example at the end of an import, the wheel forgot its photo and took what was under the mouse by then (test: `the_wheel_keeps_its_photo_when_the_library_changes`).
- The wheel zooms between the mouse and the middle of the photo while that is small, and the photo stays under the mouse at every turn.
- Grouping by location, and keywords. See `docs/architecture.md`.

- Search, saved searches, picking and rejecting, choosing many photos, bursts and trips. F1 shows all shortcuts, F2 renames groups. See `docs/architecture.md`.

- Undo and redo, questions that can be switched off, and the choice of where the library is.
- Shift+F3 or a switch in the settings records how long everything takes; see "Finding what is slow" in `docs/development.md`. The crate `profile` has no dependencies.
- The tests of the viewer draw into 8x6 pixels, except those that look at them (`Test::with_pixels`). They took 210 s and now take about 50 s, with the same checks. Three tests were removed or joined with others that check the same.
- Thumbnails were made twice if one was finished while a layout listed the missing ones. In a test on an overloaded computer, 200 photos needed up to 377; now always 200 (`every_thumbnail_is_made_once`). This also made `photos_are_copied_and_moved_into_the_library` fail now and then.
- What a recording of an import of 1,500 small photos showed, on 4 cloud cores without a GPU: 80% of the time for a thumbnail goes into making its sizes, most of that into the compression (BC1), and only 11% into decoding. One attempt to speed up the compression gained nothing and was dropped. With a real GPU this runs on the GPU, except for HEIC, RAW previews and progressive files.

- **Lightroom:** a catalog is imported once or stays linked, as the user chooses. See "Lightroom" in `docs/architecture.md`.
- The catalog has format 13 now, a graph of things and links. See "The catalog is a graph" in `docs/architecture.md`. An upgrade of a library with 5 million photos took about 4 s, with the backup before it.
- **Very large libraries:** a keyword for 1% of a million photos showed after 9 s, now 0.3 s. More than 4.2 million photos ended the program on GPUs with the usual limit for buffers. The example `large_library` with `LIMITS=1` checks how long changes take.
- **Backups:** one each day and before each change of the format, by hand, also into a second folder, and the way back. See "Backups" in `docs/architecture.md`.
- **The log** is in one place, with levels for the console and the file. See "The log" in `docs/development.md`. It replaces the `log.txt` that was always written.
- **Every query has a test.**
  - `crates/catalog/tests/catalog/queries.rs`: each query of the catalog, above all with what it must not find.
  - `crates/catalog/tests/catalog/model.rs`: random changes to groups, keywords, stars and photos, compared after each one with a simple second implementation, and often with the disk. 75,000 changes were tried once; 3,000 run with the tests.
  - `crates/catalog/src/writer/plans.rs`: fails if a new query looks at all photos, except for four that are rare and named there. It only sees queries that `use_all` in the same file runs, so add new functions of the catalog there.
  - `search.rs` in `engine`: each kind of word, and 1,500 random searches compared with looking at each photo.
  - Faults that these found, all corrected: undo failed if two groups had exchanged their names; a keyword for a group that was just deleted was refused but still shown until the next start; things without any keyword stayed in the catalog; each new keyword read all names, because the index of format 13 was not used; `canon,iphone` without a space found nothing; `near:"new york",100` ignored the distance; `Near:"Rome"` with a capital letter found nothing; February 31 was taken for March 3; photos of unknown size counted as portrait.

**Not verified:**
- Very large libraries on a real GPU, and with little memory on a real computer. Shortage was only pretended in tests.
- Choosing a second folder or a file for backups with the dialog of the system.
- The console on Windows (`crates/log/src/console.rs`), and the logs of Android and iOS. The code for Windows compiles, the others were not compiled.
- Lightroom: collections, color labels other than red, and whether `-wal` files stay after Lightroom is closed, which would block the import. The rest was tried with a real catalog.
- Paths of real catalogs on Windows and macOS, above all names with accents on macOS, which can be written in two ways.
- A recording of the speed on a real computer. The files were made and checked on Linux, but not looked at in Perfetto.
- Choosing a library folder with the dialog of the system, and copying a library from inside the running program. The parts are tested, and the program itself was started with a missing library and with one in another folder, on Linux in a virtual screen.
- Bursts with real photos. Their limits (`BURST_GAP`, `BURST_PHOTOS` in `scene.rs`) are guesses.
- The tilde key on real keyboards. On some it is a dead key, where / and Ctrl+F work.
- Search with 1M real photos at many different places. The first one looks up all places, about 0.7 s for 40,000 spots.
- With more than 5,000 chosen photos in view, only that many get a line, but all are chosen.
- Whether the new zoom feels right. Constants: `MOUSE_COUNTS` and `MOUSE_INSIDE` in `ui/src/camera.rs`.
- Locations of real photos: only files made for the tests were read. For Canon CR3 the location comes from the box `CMT4`, tested with a file built like one. If GPS data of a RAW file is beyond its first 128 KB, it is not found, unless the preview has it.
- Speed on a real library.

**Known limits:**
- **Very large libraries:** see that section in `docs/architecture.md`. Not done: a start with millions of photos arranges all of them again (16 s for 5 million), although their places are saved. After the very first start, the places of all photos are saved, and changes wait for that: 42 s with 10 million photos, probably a few with 1 million. Facts about photos are not left on the disk, so the memory grows with the library.
- Taking over what Lightroom says took 19 s for 1M photos and 2.3M values, once. The engine does nothing else during that: photos can be looked at, but new thumbnails wait. When nothing has changed it took 0.9 s.
- Which places are only parts of a city comes from data of 2020, so newer ones count as towns. See "The table of places" in `docs/building.md`.
- `draw_in` took 1 to 2 s for 330 groups in one level that were very loose, on a worker and not the UI. Usual cases took milliseconds.
- Stars, groups and keywords are only in the catalog, not in the photo files.

## In progress: cloud/living-cloud
Written 2026-12-25, at the end of a day on the user's laptop (i7-11800H, RTX 3050 and Intel UHD, 1920x1200 at 60 Hz). The user tried each build and said what to change. The sections "Clusters" and "Movement" in `docs/architecture.md` and "a living cloud" in `memory.md` say what was decided.

**To do next, in this order:**

1. **Group by location.** Done, see "In progress: cloud/location-grouping".
2. **The last viewed photos in memory.** Done. The GPU kept them already. New: an opened photo is decoded completely in the background once it is at rest, unless it needs more than a quarter of the memory for originals. Test: `coming_back_to_a_photo_reads_nothing_again`. **Not verified on the laptop:** a 24 MP photo takes 128 MB, so the Intel GPU (512 MiB) keeps about 4 of them completely, and the RTX 3050 (1 GiB) about 8. Whether the extra decoding can be noticed was not tried.
3. **Speed on the Intel GPU.** The user wants to know how it performs alone. `MEMORIES_GPU=intel` chooses it, also for `zoom_speed`. The numbers have to be measured on the laptop, not in the cloud. The RTX 3050 needed 119 to 151 ms until an opened 24 MP photo showed, and 246 ms for 60 MP. Smooth Animation draws all frames now and takes several samples per pixel: watch its load there.
4. **A rating shows its glow "immediately".** The photo shakes at once as an answer, but the delay of the glow itself was never measured.

**Known:**
- Photos and clouds get new places once with this version.
- The strength of shaking and breathing was lowered several times at the user's wish ("subtle, not in your face"). Constants: `HOVERED`, `CLICKED`, `OPENED`, `BREATH`, `GROUP_BREATH` in `ui/src/motion.rs`, `SHAKE` in `ui/src/widgets.rs`.

## Cloud, marks, background and edge cases
Written 2026-12-25. See "Movement", "In the background", "Marks" and "No duplicates" in `docs/architecture.md`.

- The cloud needs about a fifth more width than before for the same photos, for the drift and the looser places. On the first start with this version, photos get new places inside their groups once. Constants: `DRIFT`, `ROOM` in `pattern.rs`; `TILT` in `motion.rs`; `GLOW_REACH` in `photos.wgsl`. Changing the first two moves all photos again.
- A million photos in a single group take 3 s once per start, to make the pattern. Grouped by day: 0.2 s.
- 30,000 small files were imported in 32 s on 4 cloud cores and drawn with 0.5 ms of processor time per frame, on a software GPU.
- Background: under X11, the app used 100% of a core in front (software GPU), and 0% behind another window and minimized. **Not tried on Windows.**
- Windows of any size: see "Any window size". The new size of the first window and menus in a window beyond the edge of the screen were not tried on Windows. The taskbar can still cover the lower edge of a window that was dragged below it.
- Edge cases with tests: no, one and two photos while every key and gesture is used; empty, damaged, tiny and extremely long or wide files; names in other scripts; links in a circle; nested folders; folders removed during an import; empty, repeated and overlapping imports.
- Bugs found that way and corrected: importing a folder together with something in it copied photos twice; adding the folder around a known one showed each photo as its own copy; folders whose name starts with a dot were imported but never shown.

## Removable disks
Written 2026-12-25. Folders follow their disk to another drive letter or mount point; see "Removable disks" in `docs/architecture.md`. The catalog has format 9 now: **an older version of the app refuses to open a library that this one has opened.**

- Tested with folders that stand for disks. Not tried with a real USB disk, on any system. The Windows code (`crates/engine/src/volumes/windows.rs`) has only a small test, which runs in CI.
- Folders get their note when they are scanned while connected. One whose letter changed before that has to be found with "Find folder" once.
- Connecting a disk is noticed within some seconds while a folder is away. "Refresh library" looks at once. See "Drives that leave" in `docs/architecture.md`. Not tried with a real disk that is pulled out, and a library disk that is out for less than about six seconds is not noticed: then changes may fail to be saved, with a notice.
- macOS has no code for it. There the mount point carries the name of the disk, which rarely changes.

## Debug overlay and a faster build: claude/debug-overlay
Written 2026-12-25. F3 or a switch in the settings shows the overlay; `docs/development.md` explains each number. The user asked for F3, and F11 stays full screen. It is measured only while it is shown.

Tested with lavapipe on Linux: the drawing, both ways to turn it on, and that nothing is measured while it is off.

**Not verified:**
- The Windows sampler (`crates/engine/src/stats/windows.rs`) passed its tests on a CI machine, but **nobody has compared its numbers with a real computer**. To check on the user's laptop: both GPUs are listed, their load and memory agree with the Task Manager, and so does the disk.
- The numbers of a real GPU on Linux, and the overlay with a finger.
- "Dev build" has run once on GitHub, for a push to `dev/debug-overlay`. Starting it by hand, and for Linux and macOS, was not tried.

Not done:
- macOS and iOS report no threads, memory, GPU load or disks.
- Ideas offered to the user, none asked for yet: a graph of frame times, the load of the processor, the VRAM budget of this app (`QueryVideoMemoryInfo`), which GPU draws and which imports, thumbnails per second during an import, reading and decoding shown apart, copying the numbers, a log file.

## Faster originals: cloud/faster-originals
Written 2026-12-25, after the first trial on the user's PC showed a long wait for the full resolution. `docs/architecture.md` describes what happens now.

Measured on 4 cloud cores with lavapipe, a software GPU, synthetic JPEGs of 24 and 60 MP, best of 3 to 5. **This says nothing about a real GPU.** Milliseconds from the command until the original starts to show, with `zoom_speed`:

| | Before | After |
|---|---|---|
| Opening a photo | 980 to 1040 | 210 to 400 |
| Turning the wheel | 1380 to 1480 | 560 to 670 |

The wheel turns a notch every 40 ms there, so the photo outgrows its thumbnail only after 510 to 600 ms; the original now shows 0 to 110 ms after that instead of 850 to 960 ms. The 0.18 s fade follows.

One original on one thread, with `load_speed`: a 24 MP JPEG took 0.1 s to decode and 0.24 s more to convert and turn on its side; now 0.1 s altogether. At 60 MP it was 0.25 s and 0.6 s more; now 0.26 s.

To do on a real PC: run both tools (see `docs/development.md`), and watch whether zooming stutters while a large original is copied to the GPU, which takes 24 MiB per frame.

Not done:
- A cache of decoded originals in RAM.
- Larger or adaptive upload steps: a software GPU cannot show what costs a frame.

Defaults that were chosen without asking: loading starts at 0.6 of the thumbnail's size; at most two photos while the view moves; a large photo is decoded for the window's longer side at least; neighbors of an open photo are loaded ahead; 1 GiB of originals on discrete GPUs; the fade stays linear and 0.18 s.

## Try it first
`cargo run --release -p memories-app`, then choose a folder. `docs/building.md` starts from an empty machine and ends with a list for the first test on a real GPU. `docs/development.md` has controls and tools.

## Done
| Part | State |
|---|---|
| Workspace | Passes fmt, clippy and tests. The untested code compiled as it was; formatting was the only failure. |
| `codec` | Coefficients match zune-jpeg. CPU decoding, orientation, resizing in linear light, BC1. |
| `scheduler` | Priorities, cancellation, batches, bounded queues. Submitting never waits for work. |
| `thumbdb` | Append-only packs and index. Survives truncation at the tested points, damage and a lost index. |
| `catalog` | SQLite with one writer thread; columns in memory. |
| `cluster` | Nested groups, stable slots, no overlaps. |
| `gpu`, GPU JPEG | Complete, from compressed file to BC1, and used for imports after a trial on the user's own photos. Correct on software GPUs; never run on a real one. |
| `ingest`, `engine` | Scan, EXIF, RAW+JPEG pairing, offline drives, folder watching, moved photos, thumbnails, originals. |
| `duplicates` | Finds identical, resized, recompressed and converted copies. Settings, then "Find duplicates". |
| Damaged and missing files | The next best version is shown and marked. |
| CI | Tests on three systems, builds as artifacts on pull requests, a release for each merge into `main`. The release step has never run. |
| `ui`, `app` | Zoomable canvas, settings, five themes, touch, mouse and keyboard. |
| Groups, tags, stars, colors | From the menu, with autocomplete. `Person: Anna` makes a field of its own to group by. |
| Android, iOS | Built by CI, with tabs instead of windows. Both show photos on emulated phones. Never run on a real one. |
| Adding photos | Drop files and folders onto a window, or use "Import photos": show, copy or move them. Dragging two files with a simulated mouse and copying them worked under X11. On Windows only copying was tried, under Wine; **dropping was not tried on Windows and macOS**. Under Wayland the window library does not support it. |
| Welcome screen | Shown until there is a folder. **The text in `crates/ui/src/welcome.txt` is a placeholder for the user to write.** |
| Docker build | `packaging/docker/build.sh` made the Windows and Linux programs here. `build.cmd` for Windows was not run. |
| Notifications | Cards in the app; optionally those of the system, off by default. |

## Checks that passed
Linux x86-64, Rust 1.100.1, Mesa lavapipe (a software GPU):
- `cargo fmt --all --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo test --workspace`
- The app opened a window under Xvfb and drew a library of 1,500 synthetic photos.
- System notifications: under Xvfb, `notify-send` delivered them to a stand-in D-Bus service, only while another window was in front.
- Windows, from Linux with MinGW, commit `7c7b24f`: `cargo clippy --workspace --all-targets --target x86_64-pc-windows-gnu -- -D warnings` and the release build. That program ran under Wine 9 with Vulkan (lavapipe): it opened its window, imported 60 synthetic photos and showed them, wrote `log.txt`, and explained a wrong option in a message. Wine needs fonts in `C:\Windows\Fonts`, or there is no text. Direct3D 12 was not part of this. The MSVC build in `building.md` was last done by CI, for `e2511fc`.
- The Linux steps of `building.md` from a fresh clone, on a machine that had the tools already. The installation commands for Windows and macOS were not tried.

CI for `cf2e0af`: lint, the tests on Windows and macOS, the builds and both phone trials passed. The Linux tests crashed in the Vulkan loader, which is solved, see "Decisions to know about".
- Android: 60 photos on an emulator, it survives switching apps, and a long press opens the menu.
- iOS simulator: 78 photos, of which 18 come from the Photos library; 12 copies are then hidden behind their best version. It survives switching apps. The access was granted by the script, so nobody has pressed "Allow" yet.

## Measured
4 virtual cores of an Intel Xeon at 2.3 GHz, release build. Nothing here says anything about GPU speed.

| What | Result |
|---|---|
| Layout of 1M photos | 0.15 to 0.24 s depending on grouping |
| Loading a catalog of 1M photos | 0.23 s |
| Inserting 1M photos into the catalog | 6.0 s |
| Thumbnails of one 24 MP JPEG on one core | 0.14 s: decoding 0.10 s, resizing and BC1 0.05 s |
| Layout of 1M photos by tags, several per photo | 0.3 to 0.7 s |
| Choosing the version to show, 1M photos | 0.16 s |
| Comparing 1M fingerprints for duplicates | 9.6 s, without reading thumbnails |
| Synchronization passes, synthetic 4:2:0 at quality 95 | 18 with 1024-bit subsequences, 10 with 2048 |

At 0.14 s per photo, 1M photos need about 39 core-hours, or 5 hours on 8 such cores. That is why imports use the GPU. `gpu_speed` shows what yours can do.

## Not verified
- **Any real GPU**, and any speed on one. Everything was drawn by lavapipe. The user has since run a release build on Windows; the changes above were not tried there.
- Windows and macOS: windows, folder dialog, touch, high-DPI screens. Touch was tested by feeding the viewer events, not with a touchscreen.
- System notifications on Windows and macOS: the code compiles for both, but nobody has seen one.
- Real photos, except one from an iPhone 14 Pro (HEIC) that came with another library. **No real RAW file of any camera was tested**, only files built like them.
- The app with 1M photos. Only layout and catalog were measured at that size.
- Direct3D 12 and Metal run only in CI, on the virtual or software GPUs of its machines.

## Missing
- Photos from the iOS library have no camera name, because that would mean reading each file. Their time is that of the phone's time zone.
- On phones: system notifications, the system's keyboard (names are typed on keys of the app, without accents), choosing other folders, and compressed textures for GPUs without BC1.
- System notifications appear under the name of PowerShell on Windows and of the Script Editor on macOS, because the app is not installed there. Their titles start with "Memories:". Clicking one does not open the app.
- Thumbnails made before color profiles were supported are not made again. Delete the `thumbs` folder in the data directory to redo them; photos and their positions are kept.
- On Windows, watching keeps an imported folder open, so a USB drive may refuse to eject while the app runs.
- GPU decoding of originals for viewing, and of progressive files.
- Selecting any set of photos. A photo or a whole group can be opened in a window or added to a group.
- Stars and groups are written to `.xmp` files only when the user exports them, and are never read from them. Removing a folder from the library forgets them. Lightroom reads `.xmp` files of RAW files only, not those beside a JPEG. The export was never tried with another program.
- The memory slider. RAM and VRAM percentages are stored but not used; the UI has fixed cache sizes, so no slider is shown.
- Wide-gamut screens: photos are converted to sRGB, so colors beyond it are clipped.
- Color profiles based on lookup tables, and CMYK.
- Developing RAW data. Only the preview inside a RAW file is shown.
- Photos imported but not yet turned into thumbnails have no hash, so they are not recognized if they move before that.
- Reclaiming space in ThumbDB after photos are removed or replaced.
- Thumbnails on screen are not refreshed when the photo file changes, until they leave the cache.

## Duplicates: limits
- The limits were tuned on synthetic pictures. Please try them on real ones, burst shots above all.
- Cropped, rotated or edited copies are not found, by intention.
- A copy whose capture time was changed is not found.
- Two burst shots of the same second that differ only in tiny details could be taken for copies.
- Damage check, 200 synthetic JPEGs each: 512 lost bytes were found every time, 30 changed bytes in 64%, one changed bit in 22%. No false alarm on 36 intact files of other programs. In progressive JPEGs only a missing end is found, and not always.
- A larger file that was deleted on purpose is marked as missing at its smaller copies until its folder is removed from the library.
- The view does not update by itself. Search again after adding photos.
- Converted copies are hidden behind the best version without being asked. If a burst shot is ever taken for a copy, it is hidden as well, until the marker is opened.

## Decisions to know about
- GPU objects have no debug names unless `WGPU_DEBUG=1`. With names, the Vulkan loader of Ubuntu 26.04 crashed when several threads used GPUs: `crates/gpu/tests/threads.rs` failed 8 of 8 times with them and never without. Only development builds were affected.
- Small and large thumbnails are in separate packs, so zoomed-out views read little.
- One worker per lane is kept free of import work, so viewing stays responsive.
- `ThumbDb` starts a new pack after a crash instead of cutting the old one.
- An empty folder that used to have photos counts as disconnected, not as everything deleted.
- JPEGs with components named R, G, B go to the CPU decoder.

## Decided by the user, 2026-12-24
- The UI of this branch is the one to keep.
- HEIC and lone RAW files are shown. Every picture appears once with a marker, in its version with the most pixels.
- RAW files are recognized by content after they move.
- The first grouping is year, then day.
- Photos can be moved into the library, which removes the originals after a check. This is the only exception to the rule that photos are never changed.

## Questions for the user
1. Could you run `gpu_speed` and `disk_speed` on your machines? See `docs/development.md`. They decide the block size of the decoder, the number of parallel reads, and whether the second GPU helps.
2. Do RAW files of your cameras show the right preview, upright and with date and camera?
