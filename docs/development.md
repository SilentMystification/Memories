# Development

To set up a machine first, see `building.md`.

## Quick changes
`cargo run -p memories-app` rebuilds only the crates that changed. On the 4-core cloud machine that took 3 s after an edit in `ui` and 1 s after one in `cluster`. The dev profile optimizes our code lightly, dependencies fully, and keeps only line numbers for debugging.

**Shaders reload while the app runs.** Save a file in `crates/ui/src/shaders` and a development build shows it within half a second. Errors go to the terminal and the old shader stays.

To check on every save: `cargo install bacon`, then `bacon clippy` or `bacon test`.

## Try it without your own photos
```
cargo run --release -p memories-testkit --example make_library -- /tmp/photos 1500
cargo run -p memories-app -- --data-dir /tmp/library /tmp/photos
```
`--data-dir` keeps test data apart from your real library.

## The welcome screen
The text that new users see is in `crates/ui/src/welcome.txt`. It is a placeholder. Only that file has to be edited: the first line is the heading, the others are paragraphs, and those that start with `!` are at the bottom of the screen. To see it, start with a new `--data-dir`.

## See the UI without a window
```
cargo run -p memories-app -- --data-dir /tmp/library --screenshot out.png --keys settings
```
`--search TEXT` types into the search first. This works on machines without a display, so agents can look at their changes. `--help` lists the keys.

## Random tests
Some tests do random things and check what must always be true: `chaos.rs` in `catalog` and `engine`, `whatever_the_user_does_nothing_is_lost` in `prune.rs`, and those in `unions.rs`. `MEMORIES_CHAOS=10 cargo test -p memories-engine --test engine chaos` tries ten times as much. A failure names its seed. After a change to what they cover, run them with more.

## GPU tests
The tests of the viewer check all drawing calls on a pretended card (`Gpu::pretend`), which draws nothing. A test that looks at pixels begins with `Test::with_pixels`. `MEMORIES_PICTURES=<folder>` saves pictures of the tests that make some, drawn by the real card.

`MEMORIES_GPU=intel` leaves only GPUs with that in their name, for the app, tests and measurements.

They skip, and say so, when there is no GPU. `MEMORIES_REQUIRE_GPU=1` makes that a failure. On Debian and Ubuntu, `mesa-vulkan-drivers` provides a software driver: fine for correctness, meaningless for speed.

## Builds
GitHub builds every push: see `releasing.md`. The builds are not signed, so Windows and macOS warn when they are opened. To move to a newer Rust, change `rust-toolchain.toml`.

### Without waiting for the tests
On your own computer: `packaging/quick.sh` (or `cargo build --profile quick -p memories-app`), then start `target/quick/memories`. This is optimized like a release, but without optimization across crates. Do not measure speed with it.

| On 4 cloud cores, Linux | `quick` | `--release` |
|---|---|---|
| Again after an edit in `ui` | 1 s | 56 s |
| All of our crates, dependencies ready | 17 s | 59 s |
| Everything, the first time | 115 s | 105 s |

On GitHub: push to any branch, and the workflow "Alpha" makes that build with no tests and no release.

## Measurements
```
cargo test --release -p memories-cluster -- --ignored --nocapture
cargo test --release -p memories-engine -- --ignored --nocapture --test-threads=1
cargo test --release -p memories-thumbdb -- --ignored --nocapture
cargo run --release -p memories-codec --example gpu_speed -- PHOTOS/*.jpg
cargo run --release -p memories-testkit --example disk_speed -- FOLDER_ON_THE_DRIVE
cargo run --release -p memories-testkit --example copy_speed -- FROM_FOLDER TO_FOLDER
cargo run --release -p memories-duplicates --example altered_speed
cargo test --release -p memories-catalog -- --ignored --nocapture
cargo test --release -p memories-codec -- --ignored --nocapture
cargo test --release -p memories-duplicates -- --ignored --nocapture
cargo run --release -p memories-codec --example sync_passes -- PHOTO.jpg
cargo run --release -p memories-codec --example load_speed -- PHOTO.jpg
cargo run --release -p memories-ui --example zoom_speed -- FOLDER_WITH_A_FEW_PHOTOS
cargo run --release -p memories-ui --example frame_speed
cargo run --release -p memories-ui --example crowd_speed -- 200000
cargo run --release -p memories-codec --example stages
cargo run --release -p memories-codec --example stereo_speed -- PICTURE.mpo
cargo run --release -p memories-ui --example large_library -- 1000000
```

`load_speed` times the steps of loading one original. `zoom_speed` runs the viewer without a window at 60 frames per second and times opening and zooming in, from the command until the original shows. `video_speed` times frames while a playing video is opened and zoomed, and counts the pictures that reach the screen; give it a file, or it makes videos of JPEGs. Both make synthetic photos if given none. `stereo_speed` times the search for distances in a picture for 3D, and with `--maps FOLDER` writes them as pictures. To look for errors in the 3D mode, `cargo run --profile quick -p memories-ui --example stereo_views -- FOLDER_WITH_MPO_FILES FOLDER_FOR_THE_PICTURES` draws each picture from six places.

## The log
All logging goes through the crate `log` (`memories_log`). Nothing else may write to the console or to a log file, except measurements and tests.

| | Console | File |
|---|---|---|
| At the start | `--log debug`, or `MEMORIES_LOG=debug` | `--log-file trace` |
| While it runs | end of the settings | end of the settings |

Each has its own level: `off`, `error`, `warn`, `info`, `debug`, `trace`. The settings are remembered, but what is given at the start counts more until they are changed. The file is `log.txt` in the folder of the library. At each start, and after 20 MB, a new one begins and the old one becomes `log-before.txt`. On Windows, a released program takes the console of the terminal it was started from, or opens one; closing that window ends the app.

```rust
use memories_log::{debug, warn};
warn!("no thumbnail for {}", path.display());
```

| Level | For |
|---|---|
| `error` | The app cannot go on, or data was not saved |
| `warn` | Something failed, and the app goes on |
| `info` | What the user did, and what a library or an import came to |
| `debug` | Steps in between, slow frames |
| `trace` | Every job with its duration, every key |

**What it costs.** Off, or below the level: 0.3 ns per line on the cloud machine, a look at one number. The text is not made, and there is no thread and no memory. On: 0.4 µs, for making the text and putting it into a queue. The thread never waits: a full queue (16,384 lines) loses lines and says how many. A thread of its own writes 20 times a second. Work that is only for a log, such as looking at the clock, goes behind `log_enabled!`.

A crash is written to the file even if everything is off. Lines of `wgpu` arrive in the same log, one level lower, without its `trace`.

**Never log coordinates or the words of a search**, because logs are sent to others. Names of files are in it.

## Finding what is slow
**Inside the program.** Press Shift+F3, do what is slow, press Shift+F3 again. A notice says where the recording is: `profiles/profile-1.json` in the folder of the library, and the next number each time.
- The `.json` file is a time line of all threads. Drag it into https://ui.perfetto.dev, which reads it in the browser, or `chrome://tracing`.
- The `.txt` file beside it is a table: how often each part ran, its total, mean and longest time, and "own", which leaves out the parts inside it.

`--profile FILE` records from the start of the program to its end, and works with `--screenshot` too. Shift+F3 ends and saves such a recording early, in the folder of the library.

Any build can do it. Measure speed with `--release`. While nothing is recorded, a measured part costs less than a nanosecond, and about 70 while it is, on the cloud machine. A recording contains the names of parts of the program, thread names, times and numbers, but no names of files, places or people, so it can be sent to others.

To measure another part, add `let _scope = memories_profile::scope("name");` at the start of a block. `.of(count)` notes how many things it is about. Use fixed names only, and not for parts that take less than a microsecond.

Not in it: the time that a GPU takes to draw. "frame: draw" is only the processor's share. "GPU: make thumbnails" includes waiting for the GPU. Each thread keeps its first 524,288 parts, about ten minutes of drawing without a pause; the table says how many had no room. What still runs at the end is left out.

**Down to single functions.** `cargo build --profile profiling -p memories-app` is a release with the names of functions. Start `target/profiling/memories` with a sampler, such as `samply record` (all systems) or the Performance Profiler of Visual Studio.

`crowd_speed` times frames while the mouse drags around in one group of very many photos, at several sizes of them, and while it zooms out and in: the mean, the slowest and how many a screen of 120 Hz would miss. With `spread` the photos are as in a real library, and it also times new groupings. The aim is a frame time as low as possible, not a certain number. The photos are only in the catalog, so it reads nothing of anybody. What a frame costs must not grow with the size of the group: whatever looks at photos in a frame takes them from `visible_photos`, not from a whole group.

`frame_speed` times drawing on each GPU of the computer at three window sizes, to see how weak a one is enough. `MEMORIES_GPU=intel` leaves only GPUs with that in their name. With no GPU at all, on 4 cloud cores and 1,000 photos: 5 to 7 ms at 1280x720, 11 to 12 ms at 1920x1080, 43 to 45 ms at 3840x2160.

`large_library` makes a library of any size and opens it twice, with the time, the longest frame and the memory of each step. `SEARCHES=1` opens it once and only searches. `DETAILS=1` shows what took the time. `LIMITS=1` fails if something took much longer than usual on the cloud machine; it is meant for a million photos.

## Which computers
A GPU with Direct3D 12 at feature level 11.0, Vulkan or Metal. OpenGL alone is not enough. Compressed textures (BC1) are used if there are any; without them thumbnails need eight times the memory. No old GPU was tried.

## Controls
| | Touch | Mouse | Keys |
|---|---|---|---|
| Move | drag, flick | drag | arrows |
| Zoom | pinch | wheel | + and - |
| Select a photo, at any zoom | tap | click | |
| Open the selected photo in the whole window | menu | menu | Enter |
| Go to a group | tap beside its photos | click | |
| Show a photo as large as its largest thumbnail, and again: in the whole window. Beside the photos: nothing | double tap | double click | |
| In a window for one photo: its real pixels, or all of it | double tap | double click | + and - |
| Next photo | | | left, right |
| 3D picture: left eye, right eye, or 3D | buttons below the photo | the same | E |
| Tilt a picture in 3D. Beside the picture, this moves the view | drag on it; two fingers move and zoom it | drag on it | Shift+left, Shift+right |
| Back out, or close an extra window | tap the open photo | click it | Escape, which first lets go of a selected photo |
| Search, filter by stars, color or flag, and group | the caret at the top | the same | ~, / or Ctrl+F |
| Play or pause an open video | tap it | click it | Space |
| Another time or volume of a video | drag | drag | Tab to the line, then left and right |
| Possible duplicates | "Possible duplicates…" in the settings, or beside the duplicates that were found | the same | in the window: up for the same picture, down for different ones, left and right for another pair |
| Remove duplicates | "Remove duplicates…" beside the duplicates that were found, or in the menu of a photo with copies | the same | in the review: left and right for the picture, 1 to 9 for its files, Enter to choose, Delete to move, Esc to close |
| Correct the clock of a camera | "Edit metadata" in the menu of a photo, then "Date taken"; "Correct the time of …" in the menu of a camera | the same | |
| Photos of this day in earlier years | "On this day" in the search, and a notice once a day | the same | |
| Change between the cloud and a grid | the button in the lower right corner | the same | V |
| Colors of labels or of groups | the button beside that | the same | H |
| Which color is which group | the button with a key, if groups have colors | the same | Tab |
| All groups: change, show or delete them | "All groups" in that list or below ⋯ | the same | F9 |
| Calendar by year, month, week or day | the buttons on the timeline; the active one again closes it | the same | Tab to them, then Enter; V closes it |
| In the grid and the calendar: scroll | drag | wheel, or drag | Up, Down |
| In the grid and the calendar: larger or smaller photos | pinch | Ctrl and wheel | +, - |
| Show or hide the timeline | the button with bars in the lower right corner, or "Timeline" in the settings | the same | T |
| Go to a month in the timeline | tap it, or slide over the bar | click, or drag | Tab to the bar, then left, right |
| Mark more months | drag an end of the marked time | the same | + and - while the bar has the focus |
| Show only the marked months; mark none | buttons above the bar | the same | Enter; Escape |
| Choose photos: draw around them, a rectangle, a brush or whole groups | button, then one of those below it, and a finger; they add. The button shows the way that is used | the same; dragging begins anew, with Shift it adds, with Ctrl it takes away | S |
| Choose single photos, or a range | tap them while the button is on | Ctrl+click; Shift+click from the last one | |
| Take photos away; choose all; the others instead | buttons below the one for choosing | the same | Ctrl+A, Ctrl+Shift+I |
| What a button does | hold a finger on it | rest on it | |
| Copy the text in a photo | "Copy the text in it" in its menu | the same | |
| Pick, reject; the same again undoes it | menu | menu | P, X. With an open photo it goes on to the next |
| Turn or flip photos | menu | menu | R, Shift+R |
| Crop, straighten, light and colors of a photo | "Crop, turn and colors…" in the menu | the same | C; then Tab, left and right; R turns, Space compares, Enter is done, Escape cancels |
| Copy the changes to other photos; back to the original | menu | menu | Ctrl+C, Ctrl+V |
| Go through photos quickly | the button with a check mark in wide windows, "Sort photos quickly" in the settings, or "Sort …" in the menu of a group or of chosen photos | the same | F8, Q |
| While sorting: pick, reject | buttons, or swipe up and down | buttons | P or up; X or down |
| While sorting: stars, or into a group | buttons | buttons | 1 to 5; 1 to 9 after "Groups"; G for another group |
| While sorting: another photo; real pixels | swipe sideways; double tap or two fingers | buttons; double click or wheel | left and right; Enter |
| Open or create another library, also in a second window; back up, rescan, find duplicates | the button with three dots | the same | Tab to it |
| Import: a folder, single files, a Lightroom catalog, or a connected phone, camera or card | the import button, then the source | the same | Ctrl+I |
| Import from a camera or memory card | a card asks when it is connected: once, always, or ignore. Devices can be forgotten in the settings | the same | Tab to the card |
| Photos on a map | the button with a pin in wide windows, "Photos on the map" in the settings, or "Show on the map" in the menu of a photo | the same | F6, W |
| On the map: choose a place, zoom, all places | tap; two fingers or double tap; button | click; wheel or double click; button | left and right; + and -; Home |
| On the map: what is at a place | "Show" or "Slideshow" on its card | the same | Enter; A |
| Slideshow of the photos of the window, or of the chosen ones | the button with a triangle in wide windows, or the menu of chosen photos | the same | F5, A |
| A random photo of those of the window | the button with a die, or long press a group | the die, or right click a group | F4 |
| Back to the random photo before, and so on | "Back to the last random photo" in the menu with three dots | the same | Shift+F4 |
| Slideshow of a group, in a window of its own | "Slideshow of …" in its menu | the same | |
| In a slideshow: controls | tap | move the mouse | Space pauses, left and right, F for full screen, Escape ends it |
| Start the slideshows of several screens again | "Remember slideshows" in the settings, then "Start the remembered slideshows" | the same | the comma key, then Tab |
| What came with an import; set a camera or date | "What came with each import" in the settings; it opens by itself in large windows | the same | the comma key, then Tab |
| Rename a group that the user made | menu | menu | F2, for the one under the mouse or that of the selected photo |
| A color for the title of a group; the same again takes it away | dots in its menu | the same | |
| Put a group into another one | "Put … into another group…" in its menu, or a name such as Conventions/Magfest | the same | G and the name |
| All shortcuts | | button with ? | F1 |
| Date, camera, lens, status, note and tags of a photo or of all chosen ones, in one window | long press, "Metadata" | right click, the same | |
| Tags | long press, "Tags" | right click, the same | K |
| Trips: make one, places, clocks, photos from the same days | "Trips…" in the menu with three dots; "Add … to trip…" in the menu of a photo or group | the same | J |
| Menu: open, new window, details | long press | right click | M or the menu key |
| Stars, color of the selected or open photo | menu | menu | 0 to 5, 6 to 9 |
| Add the selected or open photo to a group | menu | menu | G |
| Undo, do it again | top of the settings | top of the settings | Ctrl+Z, Ctrl+Y or Ctrl+Shift+Z |
| Next tab, close tab | the bar | the bar | Ctrl+Tab, Ctrl+W |
| Back up, go back to a backup | "Backup" in the settings | the same | the comma key, then Tab |
| Import from Lightroom, once or linked | button in the settings, or drop the catalog | the same | the comma key, then Tab |
| Add files and folders: show, copy or move them | "Import photos" in the settings | drop them onto the window | the comma key, then Tab |
| Show everything | button | button | Home |
| Export as JPEG or PNG | long press | right click | M |
| Settings, add folder, rescan, find duplicates | buttons | buttons | comma, O (import: Ctrl+I), Ctrl+R, D |
| Full screen | | | F11 or F |
| Debug overlay | "System" in the settings | the same | F3 |
| Record the speed; the same again saves it | "System" in the settings | the same | Shift+F3 |
| Reach any control | | | Tab, Enter |

The list on the F1 panel is in `crates/ui/src/help.rs` and has to be changed together with `key` in `crates/app/src/window.rs`.

**One library, one program.** While a library is open, the program holds a lock on `in-use.lock` in its folder, and keeps `in-use.txt` there with the name of the computer, written again every 30 seconds. A second window of the program asks for another library. A note of another computer counts for three minutes after it was last written. Versions from before 2026-12 do neither.

## The debug overlay
F3, or the last switch in the settings, shows numbers at the bottom left of all windows. They are new once a second. Nothing is measured while it is off, and it is off after every start.

| Row | Meaning |
|---|---|
| Pie | The computer's memory: this app, all other programs, and what is free |
| Threads, Jobs | Threads of this app. Work of its scheduler that runs or waits |
| One block per GPU | Load by all programs. On Windows the busiest part of the GPU counts, as in the Task Manager. "Its own memory" leaves out what it borrows from the computer |
| Disks | All drives, all programs |
| This app, with file cache | What this app reads and writes, also if it never reached a drive |
| Frames, on the CPU | Frames per second of all windows, and the time the processor took for one: mean and longest. A view at rest needs one frame per second, for the overlay. The time that the GPU takes is not in it |
| Originals | Memory of the GPU that decoded photos take, and the limit |
| Last original | Time to read and decode it, and its size |

"Not reported" means that the system does not tell: under Linux only AMD's driver reports load, and macOS and phones report little yet. To see it without a window: `--keys debug`.

## Phones
`memories --one-window` behaves like the app on a phone, in a window on a computer.

- Android: `packaging/android/build.sh memories.apk` needs the Android SDK and NDK. `adb logcat -s Memories` shows errors.
- iPhone and iPad: `packaging/ios/build.sh memories.ipa` needs a Mac with Xcode. The result is not signed, so sign it with your own Apple account to install it.

`packaging/*/try.sh` starts the app in an emulator with synthetic photos and takes pictures of the screen. CI does this for every pull request and keeps the pictures as artifacts.

For Android builds that can replace each other, make a key once with `keytool -genkeypair` and set `ANDROID_KEYSTORE` and `ANDROID_KEYSTORE_PASSWORD`. Without them, every build has another key, and Android only installs it after the old one was removed, together with its library.
