# Videos: state of the branch `videos`

Started from `8277d70`. Playback does not exist yet.

## What works
- The scan finds MP4, M4V, MOV, 3GP, AVI and MTS. Size, length, date, device and place come from our own bounded parser, `crates/video` (`mp4.rs`, `avi.rs`, `mts.rs`), on every system.
- Videos have a type badge, their length, `Role::Video` (never part of a shot, never a copy of a photo) and the searches `is:video` and `is:photo`. The numbers of the library count them separately.
- Pictures that stand for videos: `engine/src/video.rs`, `poster`. AVI files made of JPEGs use our decoder everywhere. The rest uses Media Foundation (`crates/video/src/windows/picture.rs`): on the GPU, and again on the processor if that fails. Elsewhere, a sign drawn in code.
- No export of videos. Copies only if they are identical. The check for damage only reads their headers.

## Missing
1. **Playback**, a requirement of the user: play and pause (tap, space), a seek bar with at least 48 logical pixels to touch, time, volume and mute, no loop, stop when closed or when another photo opens. Widget ids 1500 to 1599. New keys go into `help.rs`. Space is the same as Enter in the app's `window.rs` now.
2. **Hardware decoding wherever the system has it**, also required:
   - Windows: Media Foundation with a D3D11 device manager and hardware transforms (Intel, NVIDIA, AMD, Arm).
   - macOS and iOS: VideoToolbox through AVFoundation. Android: MediaCodec. Linux: VA-API or Vulkan video.
   - If the hardware refuses a file, decode in software without an error for the user. Log which one is used with `memories_log`, without file names, coordinates or search words.
   - Copying pictures back from the GPU is fine at first. Say in the docs what is missing for none (on Windows: a texture shared between D3D11 and the device of wgpu).
   - Measure the use of the processor with a 4K file, with and without hardware.
3. "Open in the system's player" as a button where playing is not possible.
4. Pictures of videos on macOS, iOS, Android and Linux: `picture` in `crates/video/src/lib.rs` returns an error there.
5. Tests: a picture through Media Foundation (needs a small H.264 sample, must skip cleanly), and the texts for videos in `menu.rs`.
6. `architecture.md`, `development.md` and `handoff.md` do not mention videos.

## Plan for playback, not started in code
- Windows: `IMFMediaEngine` as a frame server in one thread per open video (`OnVideoStreamTick`, `TransferVideoFrame` into a BGRA texture as large as the window, copy back, channel with at most two pictures). It plays the sound and keeps it in time. `implement` needs `windows-core` as a direct dependency. After an error, try again with a WARP device.
- UI in `crates/ui/src/video.rs`: get the path with `engine.locate`, draw the picture as one more `PhotoQuad` over the photo after `photos.plan`, return `Next::Smooth` while playing. Tabs in the background have to pause (`window.rs`, where it calls `shared.hide`). `Widgets::slider` draws a dot for each step, so seeking needs a plain one.

## To know
- **Catalog format 14** adds the column `duration` (`add_durations` in `writer.rs`). Another branch also makes a format 14. Whichever is merged second has to become 15, with `testkit/src/old.rs`.
- Videos above 8.5 MB are hashed in 17 parts and by their length (`hash_file` in `disk.rs`). **Compare all bytes before removing a copy.**
- The sign is stored as the thumbnail. It is only made again if the file or the size of thumbnails changes. Once another system gets pictures, those have to be made again.
- Dates in world time become local by the name of the file, or else by the time zone of this computer.
- Windows turns pictures itself. Do not turn them again.
- `memories-video` uses the crate `windows`, already in the build through wgpu, with the features for Media Foundation and D3D11.

## Tests
On Windows, with other work on the same computer:
- Passed: all of `memories-video`, `memories-ingest` and `memories-catalog`; of `memories-engine` the library tests and `tests/engine.rs`. `memories-ui` passed before the last change to pictures, which does not touch it. `cargo check --workspace --all-targets` has no errors or warnings.
- **Failed: `a_large_library_stays_fast`** (`engine/tests/large.rs`): a keyword for a tenth of the photos took 8.1 s, the limit is 2.5 s. It ran once, on a busy computer, and not on `8277d70`. Find out whether this branch causes it.
- `there_is_a_backup_each_day_and_one_can_go_back` failed once (thumbnails were made again) and passed in the next run. The cause is not known.
- 20 real videos of seven kinds of devices: all got a picture, in 0.2 to 3 s each. All 20 were looked at, before the correction for upright ones; of the five upright ones, two were looked at again after it.
- Not run: clippy, the tests of `memories-app`, any other system, the app itself with videos. Not checked: the colors of HDR videos, videos turned by 180 degrees, dates and devices of a large sample.
