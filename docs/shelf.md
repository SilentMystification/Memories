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
| **RAW and HEIC on the graphics card** | Faster full-size photos. | A real graphics card |
| **Search by content on the graphics card** | `shows:cat` works today, on the processor. | A real graphics card |

## Agreed, not built yet

The user agreed to these on 2026-12-31. They are not shelved.

1. ~~**Export to `.xmp`**~~: done on 2026-12-31.
2. **Backup check**: compare the library with a second disk, say which photos exist only once, and copy only those.
3. **All common file types, and the less common ones** (user, 2026-12-31: "We should support all common file types", "Unpopular formats should also be added"):
   - Done: TIFF, WebP, GIF (first picture only), and a count of files that cannot be shown.
   - Simple: BMP, JFIF, JPE, TGA, ICO, PNM, QOI, DDS, HDR, EXR.
   - RAW: RWL, GPR, SR2, SRF, KDC, DCR, MEF, FFF, IIQ, MOS, MRW, CRW, X3F. Samples are needed.
   - New: AVIF (its fast decoder needs an assembler on each build machine, and we have to turn the photo) and JPEG XL.
   - Videos: MKV, WebM, WMV, ASF, MPG, MPEG, VOB, MOD, TOD, FLV, OGV.
   - Editors and others: PSD, PSB, JPEG 2000, SVG, PDF. GIF and WebP that move.
4. **Live Photos**: join an iPhone photo and its short video into one.
5. **Best photo of a burst**: suggest the sharpest one with open eyes. First asked for on 2026-12-26 ("finding the best of similar photos").
6. **Cleanup page**: blurred photos, screenshots, very large videos and duplicates in one place. It only suggests.
7. **Trip story**: a trip as a route on the map, with its photos in order of time.

## Offered, no answer yet

- **Private groups**: hidden from the views, the search and the slideshow until they are unlocked.
- **People over time**: one person by year.
- **New words on the screen**: the table at the end of `terms.md`.
