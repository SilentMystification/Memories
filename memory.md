# Memory

Short notes to find older decisions again. Newest first. Details are in the documents named here.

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
- Ask before every push. No attribution to an assistant in commits and pull requests.
- Simplified Technical English, without praise. Ask if something is not clear.

## Before that
See `docs/handoff.md`: decisions of 2026-12-24, what is missing and what was never verified.
