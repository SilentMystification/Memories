# Shelf

All ideas that wait, in one place. Do not build anything from here until the user takes it up
again. When the user shelves something, add it here, and in no other document. When it is taken
up, move it to "Agreed, not built yet" or remove it.

## Shelved by the user

| Idea | What it is | What it waits for |
|---|---|---|
| **Control by another AI (MCP)**, 2026-12-28 | Another AI can search, show and change the library through a known protocol. | The user wants "to think a little deeper on what I want from that". |
| **Share a group or a trip**, 2026-12-31 | Give a group to people who do not have Memories, for example as a folder with a web page and smaller photos, without locations. | "I do want to be able to do something like this down the line but idk what it would look like just yet." |
| **Signing the program**, 2026-12-26 | A certificate, so that Windows and macOS do not warn, and the app can go on a real iPhone. | "No ignore signing for now." It needs paid accounts. |
| **Flatten the library formats**, 2026-12-30 | Remove the old steps that upgrade a library. Older backups cannot be opened after that. | The user says when. First open each library once with the current version. |

**MCP, the shape that the user liked:** off until turned on, and from this computer only.
`memories mcp` passes requests to the running program, so one program writes the library. First
search and show; later, changes that can be undone. Nothing removes, moves or writes into files
without a confirmation in the program. Open: what the first version may do, whether it gets
pictures or only text, and what leaves the computer if the AI runs elsewhere (never coordinates).

## Waiting for a real device

The user agreed to leave these for a session on a real computer or phone.

| Work | What it is | What it needs |
|---|---|---|
| **Wireless sync from a phone** | One way, from the phone to the computer. Not built. | An Android phone; an iPhone also needs signing |
| **Lightroom looks** | Show photos with the edits that were made in Lightroom. | A Lightroom catalog for tests |
| **RAW on the graphics card** | Faster full-size photos. The processor needs 100 ms for 24 MP on the laptop, so it only helps if the picture stays on the card that draws: see "What the processor does" in `architecture.md`. HEIC is done on Windows. | A decision, because the way of opened photos has to change |
| **Search by content on the graphics card** | `shows:cat` works today, on the processor. | A real graphics card |

## Agreed, not built yet

The user agreed to these on 2026-12-31. They are not shelved.

1. ~~**Export to `.xmp`**~~: done on 2026-12-31.
2. ~~**Backup check**~~: done on 2027-01-01. Possible later: a slow check that reads each byte and finds damaged copies.
3. **All common file types, and the less common ones** (user, 2026-12-31: "We should support all common file types", "Unpopular formats should also be added"):
   - Done on 2027-01-01: all pictures, RAW files and videos that were agreed. PDF is a setting that is off at first. `docs/architecture.md` ("Other pictures", "Other videos") says how.
   - Known limits: RAW files of these old cameras show the preview in the file, not the sensor data. IIQ, MOS, MEF, FFF, MRW, SRF, SR2 and GPR were never tried with a real file. CRW of the PowerShot Pro70 and DNG without a preview (some Android phones) cannot be shown. FLV, OGV and DV cannot be played by Windows itself.
4. ~~**Live Photos**~~: done on 2027-01-01, by name, time and length. Not done: the videos that Google and Samsung phones put inside of a JPEG file.
5. ~~**Best photo of a burst**~~: done on 2027-01-01, as a suggestion in the menu of a burst. Not tried with real bursts.
6. ~~**Cleanup page**~~: done on 2027-01-01. Photos blurred by a movement in only one direction are often not found.
7. ~~**Trip story**~~: done on 2027-01-01. Possible later: small pictures at each stop, and a video file of the story.
8. ~~**People over time**~~: done on 2027-01-01, as "Over the years" on the page of a person.
9. ~~**New words on the screen**~~: done on 2027-01-01. `terms.md` has the words.

## Refused by the user

- **Private groups**, 2027-01-01: "no, a user can create a second private library".
