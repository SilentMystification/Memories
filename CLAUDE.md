# Memories

GPU-rendered photo viewer in Rust for libraries of 1M+ photos. Read `docs/architecture.md` before changing a crate boundary.

## Commands
- New machine: `docs/building.md`. State of the work and what is unverified: `docs/handoff.md`. Decisions of the user: `memory.md`. Words to use on the screen and in documents: `docs/terms.md`. Shelved ideas, and what is agreed next: `docs/shelf.md`
- **Fast build to try something: `packaging/quick.sh`**, which makes `target/quick/memories`. It finds `cargo` by itself, and if the program is open, it waits until the user closes it. Run it in the background. Optimized, and again after an edit in seconds. Building never runs tests. Use `--release` only to measure speed or to publish
- **Alpha, beta, release: `docs/releasing.md`.** Every push is built as an alpha. A push to `beta/...` publishes a pre-release: do that without asking when something is worth trying. Only the user merges a pull request from `beta/...` into `main` or pushes there, which publishes the release; tests have to pass for that, and for nothing else
- Build and run checks: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `packaging/test.sh` (all tests side by side, under a minute; `packaging/test.sh viewer engine` only these)
- Run the app, look at the UI without a window, edit shaders live: see `docs/development.md`
- Test one crate: `cargo test -p memories-core`

## Rules
- **Never write to a file of the user without an explicit confirmation.** Only the program's own data is written without asking. Every other change needs the user's clear "yes" first, also a side file such as `.xmp`: say how many files, what changes, and what cannot be undone. No preselected "yes", no "do not ask again", and an earlier "yes" does not count. Open files outside our own data directory read-only otherwise, and treat a change that keeps the original as the default. What writes today: `crates/engine/src/prune.rs` moves duplicates to the recycle bin of the system, after the user has confirmed their number and size, and only beside a good copy that stays; it never deletes a file for good. `crates/engine/src/bring.rs` copies or moves new files, when the user chooses "Copy" or "Move into the library": it never replaces a file, and removes an original only after its copy was compared with it. `crates/engine/src/write_times.rs` writes a corrected date into JPEG files, only the bytes of the date, after the user has confirmed how many; all other files get a new `.xmp` beside them, never over one. Before each change it notes the old date in `old-dates.txt` of the library, and after another confirmation puts it back and removes the `.xmp` files that it made, only those that nobody has changed. `crates/engine/src/export.rs` writes only into a folder outside the library that the user chose, and never replaces a file.
- **An upgrade never loses what the user said.** `crates/catalog/tests/formats` has a library of each released format, written by the program of that time. They never change. A new format needs one too, or the tests fail; see the top of `tests/catalog/formats.rs`.
- **Never block the UI thread.** No file or database access, no waiting on locks, channels or the GPU. Send a command and read the latest snapshot.
- **Heavy work goes through the scheduler** with a `Priority`. Do not start your own thread pools.
- **No file may end the program.** Everything that reads the contents of a photo or video runs in `decoding` (`work.rs` in `engine`) or `memories_scheduler::isolate`, and holds no lock that others need. See "A file never ends the program" in `docs/architecture.md`.
- **No thread that hangs or fails may stop the program.** Each kind of job has an answer in `crates/engine/src/failing.rs` for whoever waits for it, and the user gets a notice. Long work calls `memories_scheduler::alive()`. Never wait for a driver without a limit, and never for a thread on the UI thread.
- **Keep one photo's GPU stages on one GPU.** Avoid reading results back to the CPU between stages.
- **Treat photo files as untrusted input.** Malformed files return errors; they must not panic or allocate without limits.
- **Touch and mouse with keyboard are equal.** No action may need hovering or a right click; a long press does the same as a right click. Tappable areas are at least 48 logical pixels.
- **No bundled images or fonts** except the app icon. Icons are vector shapes in code.
- **Pages, cards and side panels use `crates/ui/src/frame.rs`** for title, close button, spacing and fading, and `Viewer::usual_key` for Tab, Enter, Escape and F11. Do not draw your own.
- **All logging goes through `memories_log`**, never `println!` or `eprintln!`. Never log coordinates or search words.
- **No coordinate of a photo may leave the computer.** Names of places come from the table in `crates/places`.
- New third-party dependencies need a reason in the PR description. Do not add UI toolkits.

## Working in parallel
- Work in one crate per branch where possible. Changes to `crates/core` affect everyone: put them in their own small PR and merge it first.
- Use normal git branches, worktrees and PRs.
- **No tests of time.** A test waits for an event and never asserts how long something takes, nor that a pause was long enough: a busy computer makes that fail. For "nothing happens", ask the engine when all is done (`settle` in the engine tests, `finish` in the viewer tests) and look then. Code that depends on time gets the time from the test, as in `crates/scheduler/src/watch.rs`. Speed is measured with the examples.
- **A test that fails on a slow computer is a wrong test.** `until` returns once all work is done and the condition is true. `during` is only for a test that stops the work in the middle, and that test has to hold the work itself, for example with a channel, and never hope to be quick enough.
- **No test can run forever.** No loop that ends only if the program is right: use a fixed number of steps (`for _ in 0..9`), or a count or `HANGS` with an `assert!` that says what did not happen. Rather than to get somewhere in steps, go there at once (`Input::Magnify` with the exact factor) and check that it arrived.
- **Tests of the viewer begin with a ready library in memory.** `Test::new` gives each test a copy of its own, with nothing on the disk. Only a test about files (export, backups, moved or damaged files, videos) uses `Test::with_files`.
- **A test that sometimes fails is understood by reading, not by running it again and again.** Ask what each wait guarantees and what the test takes for granted beyond that. Repair it, and run it once.
- **Nothing from outside in a test.** Use stand-ins for what the system does: `Engine::undisturbed` watches no folders and sees no devices, `Engine::pretend_changed` reports a changed file, and `FakeAlbum`, `with_phones`, `with_volumes`, `with_bin`, `with_faces`, `with_reader`, `with_looker` and `Gpu::pretend` stand for the rest. Test our reaction, not the system.
- **Few tests, for what matters:** the logic, what the user could lose, and damaged files. All together take less than a minute (`packaging/test.sh`). Share what is slow to make, add to a test with the same setup rather than begin another one, and tell a long story once. After a failure run only the test that failed.
- **Every change that users can see gets one line in `CHANGES.md`**, in Simplified Technical English (rules at its top). GitHub makes the notes of each version from it.
- Every behavior change comes with a test. Tests needing a real GPU must skip cleanly when none is available.
