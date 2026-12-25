# Handoff: debug overlay and a faster build

Written 2026-12-25 for the session that continues on branch `claude/debug-overlay`, made from `main`. Delete this file when the work is done, and put what lasts into `handoff.md`, `architecture.md` and `development.md`.

## What the user asked for
1. "Let's add a debug overlay by pressing f11, it should show how many threads, a memory pie, gpu load over n gpus and disk throughput. This can be displayed in the bottom left." Later: "oh f11 can stay fullscreen and f3 can be the overlay". So **F3** toggles it; F11 and F stay full screen.
2. "Anything else useful we could add?" Wants an answer with suggestions.
3. "This should only run when the overlay is enabled and not run in the background."
4. "with the build pipeline we have to wait for tests to run to get a release, can we have a path to create a faster debug/dev build?"
5. "Also is the build properly multithreaded" Wants an answer, with evidence.

They use Windows 11, on a laptop with two GPUs. Both should be listed.

## Done: the engine half
- `Engine::watch_stats(bool)` and `Event::Stats` (`crates/engine/src/stats.rs`). While on, one job a second on the `work` lane; while off, no sampler exists and nothing wakes up. Test: `measures_only_while_watched`.
- Windows: PDH counters for GPU engines, GPU memory and physical disks, DXGI for names, calls for threads, memory and process I/O. Linux: `/proc` and `/sys`; only AMD's driver reports load. Other systems: nothing yet.
- Also in `Stats`: scheduler jobs running and waiting, and how long the last original took.
- The `windows` crate is a direct dependency of `engine` for Windows now. It was already in the build through `wgpu`; say so in a PR.

`cargo test -p memories-engine` passes on Linux, and `cargo clippy -p memories-engine --all-targets --target x86_64-pc-windows-gnu -- -D warnings` is clean (`rustup target add x86_64-pc-windows-gnu`, `apt-get install gcc-mingw-w64-x86-64`). **The Windows sampler has never run.** Its tests run only on a Windows machine, such as CI's.

## Left to do
- UI: a `Key::Debug` for F3 (`crates/app/src/window.rs`, `crates/ui/src/gesture.rs`, `--keys` in `crates/app/src/screenshot.rs`). A switch in the settings too, because nothing may need a keyboard (`CLAUDE.md`). Not saved between starts. `Shared` calls `watch_stats` and keeps the latest `Stats`; `event` handling in `shared.rs` must take `Event::Stats`.
- Draw it bottom left, above the tab bar and clear of the insets and the line with the photo's text. Ideas for rows: memory pie (this app, other, free) with numbers; threads and jobs; one line per GPU with a load bar and memory, "not reported" where unknown; disk read and write; this app's own I/O (it includes reads from the file cache, so label it so). There is no pie shape yet: add a sector kind to `shape.rs` and `ui.wgsl`.
- Numbers the UI knows itself, cheap and useful for the speed of originals: frame time on the CPU (mean and worst since the last sample), frames drawn per second, originals held in bytes against the limit (`Photos`), originals arriving. Measure them only while the overlay is on. It must not cause frames of its own beyond the one per sample.
- UI tests (toggle by key and by the switch, nothing measured when off, drawn bottom left), a screenshot to look at, `docs/development.md` controls table.
- Ideas to offer the user, not to build unasked: frame time graph, VRAM budget from DXGI's `QueryVideoMemoryInfo`, thumbnails per second during import, read and decode shown apart, copy-to-clipboard of the numbers, a log file.

## The faster build
`.github/workflows/ci.yml`: the release job needs lint, test, build, android and ios. On the run for `4356269` the Windows release build job took 5.3 minutes and the Linux tests 5.2; macOS and iOS jobs wait longest for runners. Not yet built. A suggestion: a separate workflow without tests, started by hand (`workflow_dispatch`, which needs the file on `main`) and by pushes to `dev/**`, that builds Windows (other systems as an option) and uploads an artifact; with a cargo profile that inherits `release` but has `lto = "off"`, `incremental = true` and many codegen units. Keep the tested release on `main` as it is. Document it, and how to build the same locally.

## Multithreading of the build
Not yet measured. No `.cargo/config` and no `CARGO_BUILD_JOBS` limit, so cargo should use every core. Release uses thin LTO. `libsqlite3-sys` is one large C file that nothing can run beside (see the comment in `Cargo.toml`). Check with `cargo build --release -p memories-app --timings` before answering, and remember that CI runners have few cores.

## Rules
Follow `CLAUDE.md`. Run fmt, clippy and the tests with `mesa-vulkan-drivers` and `MEMORIES_REQUIRE_GPU=1`. **Do not open a pull request or merge unless the user asks**; the user has not asked for either for this work. CI only runs for pull requests and `main`, so the user cannot get a build of this branch without one or without the new workflow: tell them.
