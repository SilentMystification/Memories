# Memory

Short notes to find older decisions again. Newest first. Details are in the documents named here.

## 2026-12-25: debug overlay, faster build (branch `claude/debug-overlay`)
- The user wants F3 for the overlay and F11 for full screen. The overlay is at the bottom left.
- It must not measure anything while it is off. It is off after every start.
- The user has Windows 11 on a laptop with two GPUs. Both must be listed.
- The Windows measurements have never run. See `docs/handoff.md`.
- `quick` is the cargo profile for test builds, "Dev build" the workflow without tests. The tested release on `main` stays as it was. See `docs/development.md`.
- Tried and dropped: 256 codegen units for all crates in `quick`. The first build took longer, not shorter.
- Nobody has asked for a pull request or a merge of this branch.

## Standing wishes of the user
- Ask before every push. No attribution to an assistant in commits and pull requests.
- Simplified Technical English, without praise. Ask if something is not clear.

## Before that
See `docs/handoff.md`: decisions of 2026-12-24, what is missing and what was never verified.
