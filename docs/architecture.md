# Architecture

```
UI (render thread) --commands--> Engine --> Scheduler --> CPU workers / I/O / GPU 0..n
       ^                           |
       +---- snapshots, events ----+--> Catalog (metadata) + ThumbDB (pixels)
```

Cargo workspace; each crate has one owner at a time, so agents can work in parallel:

| Crate | Responsibility |
|---|---|
| `core` | IDs, shared types, traits, errors, settings |
| `scheduler` | Priorities, cancellation, batching, backpressure |
| `gpu` | Device discovery, memory budgets, compute batches |
| `codec` | JPEG parser, GPU JPEG decoder, CPU fallback, RAW previews, HEIC |
| `catalog` | Photo metadata, folders, inferred values |
| `thumbdb` | Packed thumbnail storage |
| `ingest` | Scan, EXIF, change detection, RAW+JPEG pairing |
| `cluster` | Nested grouping and scatter layout |
| `places` | Names for coordinates, from a table inside the program |
| `lightroom` | Reading catalogs of Lightroom Classic |
| `duplicates` | Recognizing copies of the same picture |
| `lenses` | What lenses do to photos, by their names. A table, no lookups elsewhere |
| `faces` | Finding faces and telling them apart, and guessing who somebody is |
| `reading` | Finding lines of text in a picture and reading them |
| `nets` | Running small neural networks on graphics cards, with the processor as judge and helper |
| `online` | The only crate that opens a connection: new versions and models, if the user wants them |
| `engine` | UI-independent API over everything above |
| `ui` | Renderer, text, vector icons, widgets, photo canvas |
| `log` | All logging, to the console and a file |
| `profile` | Recording how long parts of the program take; used by all others |
| `app` | Executable, windows, native folder picker |
| `testkit` | Synthetic libraries, image comparison, benchmarks |

`engine` is the portable API the prompt asks about. It runs in-process, so it adds no serialization cost.

**Scheduler.** Priority order: visible now, near the viewport, import, maintenance. Off-screen requests are cancelled. `wgpu` shares one queue per device between drawing and compute, so background GPU batches are kept to a few milliseconds.

**Two GPUs.** One GPU renders. A second takes whole import batches, and every stage for a photo stays on one GPU. A short startup benchmark decides whether the second GPU is worth using. Single-GPU systems use the same path.

**GPU JPEG decoder** (highest-risk component)
1. CPU parses headers and packs many files into one upload.
2. Shaders do parallel Huffman decoding (self-synchronizing subsequences, or restart markers when present), then DC prefix sum, dequantization, inverse DCT and color conversion.
3. Thumbnails use a reduced-size inverse DCT, then resize and texture compression on the same GPU.
4. Any validation failure sends that file to the CPU decoder. One bad file cannot fail its batch.

Photos are decoded at 1/8, 1/4, 1/2 or full size, whichever just covers the largest thumbnail, and only the coefficients that size needs are kept. A 24 MP photo keeps 6 of 64 for 512 px. If the file has a smaller version of the photo with twice the pixels of the largest thumbnail, as Sony cameras add it, that is decoded instead (`mpo::smaller`). It has to have the same shape, and the list in the file has to agree with where the pictures end, because a program that changed the photo may have left it as it was.

**Trusting a GPU.** For the first batch on each GPU, the CPU makes some of the same thumbnails. The GPU is used only if they look alike. One that is faster than all CPU cores together gets every photo. One with at least a quarter of their speed helps: it gets photos while it has room for them, the CPU makes the others at the same time, and the CPU alone makes what the user looks at, because a batch takes long. A slower one is not used. Anything it cannot handle, such as progressive or damaged files, goes to the CPU. Imports use their own `wgpu` device, so their submissions never hold a lock that drawing needs. With two GPUs, each takes whole batches.

EXIF orientation is applied, and color profiles are converted to sRGB: embedded ones made of curves and a matrix, which covers Display P3, Adobe RGB and ProPhoto, and Adobe RGB that a camera marked only in EXIF.

**ThumbDB.** Append-only pack files plus an index, written in large sequential blocks. Thumbnails are stored GPU-compressed (BC1), so viewing needs no decode step.

The longest side is a power of two. The user picks the maximum, from 8 up to the hard cap `ThumbSize::MAX` (currently 1024). The default is 512. Every smaller power of two down to 8 px is stored too. Photos are never upscaled.

| Maximum | Per 3:2 photo, all sizes | 100k photos | 1M photos |
|---|---|---|---|
| 256 px | about 29 KB | 3 GB | 29 GB |
| 512 px | about 117 KB | 12 GB | 117 GB |
| 1024 px | about 465 KB | 47 GB | 465 GB |

The 8 px size always stays in memory; larger sizes stream in as needed.

**Originals when zoomed in.** Once a photo covers more screen pixels than its largest thumbnail, the original file is decoded and replaces it. Decoding takes long, so it is chosen for where the camera is heading, not for what is on screen.
- While the user zooms in or opens a photo, loading starts with the movement. The one or two photos nearest what is zoomed in on are asked for, and the one in the middle of it already from 0.3 of its thumbnail's size on. A photo that was clicked or opened with a double click is loaded at once, however small it still is.
- A photo that is about to be large is decoded for the longest side of the window at least. What is asked for is an eighth, a quarter, a half or all of its pixels, because decoders give these.
- With four processors or more, a JPEG over 3 megapixels is decoded by all of them (`jpeg/cpu.rs`, `split.rs`), one photo at a time. They begin at several places of the compressed data and correct themselves, as the decoder on the GPU does. Whatever it does not know, and damaged files, go to the usual decoder on one processor.
- A running load is not restarted when the zoom goes on; a sharper one follows it if needed.
- Loads are cancelled when the view turns away or zooms back out. Panning and flinging start none; where they come to rest, the photos in view are loaded.
- Once an opened photo is there, the ones before and after it are loaded at a lower priority, if there is room for them.
- Once an opened photo is at rest and its neighbors are asked for, all of its pixels are decoded in the background. So zooming in, out and in again reads its file no second time. The last photos stay on the GPU, up to 1 GiB on discrete GPUs, 512 MiB on integrated ones and 160 MiB on phones; the longest unused go first. A photo that would take more than a quarter of that is decoded only as far as it is needed: over 50, 25 and 7 megapixels.
- A JPEG is decoded straight to RGBA, and drawing applies the EXIF orientation. It is copied to the GPU over several frames and gets mipmaps there.
- The original fades in over the thumbnail, which stays opaque until the original is, and both cover the same pixels. The fade takes 0.18 s from when the original is first drawn, also while the camera moves. A sharper original fades in over the softer one the same way.
- Decoded originals live only in the cache on the GPU and are never stored on disk: up to 1 GiB on discrete GPUs, 512 MiB on others and 160 MiB on phones.
- If the original is offline or unreadable, the largest thumbnail stays.

**Catalog.** SQLite with one writer thread, loaded into compact in-memory columns for grouping. ThumbDB can always be rebuilt; the catalog holds state worth keeping. Photos on a disconnected drive are marked offline, not removed. The positions of photos are most of the file: one row per photo and grouping, with a number for the grouping and no second index. Groupings that were not shown for 180 days are forgotten, except the last twelve.

**Removable disks.** The path of a folder, with its drive letter or mount point, comes first. As long as it leads to known photos, by name and size, nothing else matters. Only if it does not, the disk is looked for: scans note its serial number on Windows, or its UUID on Linux, and the path from its root. If that disk is connected under another letter or mount point, the folder follows it, and so does the library folder. Two disks that swapped their letters swap back in the catalog. If the disk is not connected and another one without any known photo has its place, the folder counts as disconnected, so two USB sticks with a `DCIM` folder are not mixed up. A copy of a disk at the same path is simply used. A folder that the user adds is always what is at that path now. Network drives and macOS have only the path.

**A missing original.** As long as a folder is not connected, `Work::Drives` looks every three seconds whether one is back, by path or by the serial number of its disk (`drives.rs` in `engine`). Then its folders are scanned at once and a notice says that it has returned. The same happens at every start. A photo without its file is shown from its thumbnail: small as all others, and from about 200 logical pixels half transparent with "The original image is missing" behind it (`absent` in `photos.rs`). Opened with a double click it fills the window and is fully visible. "Look for the original" in its menu (`Engine::find_original`) looks at the old place, then for the folder with the same files on all known disks, and otherwise lets the user choose the folder. A folder that moved keeps all groups, stars and notes, because its photos stay the same ones in the catalog.

**Moved photos.** Every photo file is hashed (BLAKE3, 128 bits) while its thumbnails are made, when it is in memory anyway. A new file with the size of a photo whose own file is gone is hashed and compared. On a match the photo keeps its ID, slot and thumbnails, in whichever folder it is now. The user can also point a folder to a new location. RAW files of photos are hashed too, when nothing else is to be done, so one that is sorted into another folder finds its photo again.

**Disk access.** Measured with `disk_speed` on the cloud machine's virtual drive, so repeat it on real ones:

| Pattern | Finding | What the app does |
|---|---|---|
| Whole photos, 5 MB | Direct access, which bypasses the system's file cache, is up to 65% faster | Direct for imports, with normal reads as a fallback |
| Thumbnails, 4 KB | 16 at a time are 2.7 times as fast as 2. Direct access gains nothing | 16 readers, normal access |
| Photo headers, 128 KB | More at a time is faster | 16 readers |
| Thumbnail packs | 1 GB/s with checksums, far more than decoding delivers | Large sequential writes, flushed once per commit |

Import speed was the same with and without direct access, because decoding on the CPU is the limit: a 4-core machine then imported about 22 photos of 24 MP per second, which is 125 MB/s, and 32 since JPEGs are decoded at a reduced size. Drives will matter once the GPU decodes. Direct access still keeps a large import from emptying the file cache.

**RAW.** The app shows the largest preview JPEG inside the file. For Sony files it also develops sensor data, see "RAW files" below. It reads the lists that TIFF-based formats and Fujifilm have, and searches the file if they name nothing large, as in Canon CR3. A RAW file next to a photo of the same name belongs to it and is not shown separately.

**One photo per picture.** Files that show the same picture appear once, with their number in the corner; the menu opens all of them in a window. Damaged files come last. Otherwise the version shown has the most pixels. Of equally large ones, one with a date is preferred, then one in a connected folder, then the larger file, then the oldest in the catalog. If it lost its date or camera, it takes those of a copy, so it is grouped correctly. Identical files are known as soon as their thumbnails are made. Converted ones are searched for quietly when nothing else is to be done, and the result is stored.

**HEIC.** Decoded on the CPU by `zune-heic`, pure Rust. Checked against libheif on 38 files made for the purpose: no value differed by more than 1 of 255. The hardware decoder of macOS is not used, because CI showed that it gives different pixels. Only the still picture is shown, without the gain map for HDR screens.

**Adding photos.** Folders are shown where they are, and single files as well: the catalog then keeps their names with the folder, and the scan takes only those. The user can also have photos copied or moved into the library, by default `Pictures/Memories`. A photo, its RAW file and its `.xmp`, `.aae` or `.thm` file stay together under one name, to which the camera is added if it is taken (`IMG_1_Canon-EOS-R5.JPG`), and then a number. What comes from a camera (anything below a folder `DCIM`, or `Bring::Camera`) and single files get folders by date, `2026/2026-12-27`, or what the user chose (`ImportFolders`); other folders keep their names. On one drive, moving gives the file a second name before the old one is removed. Between drives, the copy is written to a hidden file, compared with the original, and named only then. Everything else in a moved folder stays where it was.

**No duplicates.** One photo must not get into the library twice. A folder inside a known one is not added again, and becomes part of one that is added around it, with its photos, groups and stars. Folders are compared by their real path, so links and other spellings are recognized. Copying and moving into the library skips photos that are in the library folder under any name, and takes a photo that occurs several times in one import once. A size or hash is only a hint: files are compared byte by byte, together with their RAW file and settings, before one is skipped, or its original removed. Photos in other known folders do not count, because their disk may go away.

**Duplicates.** Equal content hashes are identical files. For resized, recompressed or converted copies, a 128-bit fingerprint of the 32 px thumbnail finds candidates, and comparing the 256 px thumbnails decides. Pairs with different capture times are never copies. Pictures that merely look alike, such as burst shots, are left out on purpose. Two files of the same second, camera, size and type that have different names and need about the same space are two shots, whatever they look like (`are_two_shots`), and a copy that fits both joins only one of them. The fingerprint is stored when the thumbnails are made, so a search reads only the thumbnails of candidates, and no originals. "Find duplicates" shows all versions, one group per picture; nothing is deleted.

**Builds.** Work happens on branches. CI attaches builds for Windows, macOS and Linux to every pull request, and a merge into `main` publishes them as a GitHub release. The Rust version is pinned in `rust-toolchain.toml`.

**Clusters.** An ordered list of criteria (for example device, then day) produces nested groups by sorting columns. Clusters are packed as circles that together fill a circle: large ones first, each in the free place closest to the middle, then small ones in the gaps (`pack.rs`). Only pairs of neighbors are looked at for gaps, so 20,000 groups take seconds, not hours. When groups grow, neighbors push each other aside and then all move apart a little (`settle.rs`). Once more than 400 groups need 1.13 times the width of a new arrangement, they are arranged anew. Inside, slots are places in one irregular pattern: points thrown at random from the center outwards, each with its own wish for room. It is the same for all groups and never changes (a test guards that), but each group turns it by another angle and pulls it into clumps of its own. The setting "Photo Density" brings the places closer, down to 65%. Then photos that would touch are moved apart (`tight.rs`), with the room that each needs for its shape, tilt and drift; so nothing overlaps at any density. The circle of a group is centered on its photos and as large as they need. Each photo's slot is saved, and new photos take free outer slots so existing ones keep their places among each other. Places of groups are saved for each density.

**Groups of the user.** Groups, tags, stars and colors are all values of a field: "Rome" in Group, "Anna" in Person, "★★★" in Rating. A field is a criterion like year or folder, goes through the same layout, and can be nested with the others in any order. A photo with several values of a field appears in each of their groups, and counts once in the groups around them. Rating and Color allow one value per photo. If a new name for a group belongs to another one already, the user is asked before the two become one, because they are easily mixed up. The catalog refuses it without that answer. Values belong to a picture, not to a file: assigning gives them to all its versions, and a picture has the values of all of them. The catalog keeps the photos of each value as a sorted list, so a change copies only the lists it touches. Slots are saved per photo and place, so a photo keeps its position in every group it is in. Photo files are never written; these values exist only in the catalog.

**Location.** Photos can be grouped by neighborhood, town, city, state, country or continent, with a slider in the panel for searching and grouping. **No coordinate leaves the computer:** the crate `places` holds 170,391 places in 4.6 MB, from [GeoNames](https://www.geonames.org) under CC BY 4.0, which that panel names below the slider. A photo belongs to the nearest place, up to 200 km away; without GPS data or farther from everything it is in "Unknown place". Town leaves out what is only a part of a city. City is the nearest place with 100,000 people in the same country; districts and suburbs of a much larger city count as that city. Groups are saved by the numbers of GeoNames, so they stay the same with a newer table. Lookups are done once for each 100 m and kept until the program ends: 1M photos at 40,000 spots took 0.7 s, and 0.03 s after that. Copies without a location take it from another copy, because messengers remove it.

GPS data is read together with the date. Photos of older libraries are looked at again when nothing else is to be done (`Work::Locate`), which reads only their headers. Zeros, values out of range and fractions of zero count as no location.

**Keywords.** Everything that can be clicked on can have keywords: photos, and every group, such as a day, a camera, a place, or a day of a camera. For a group, the catalog stores what it stands for (`device=3/day=19877`, see `things.rs`) and not its photos. So photos that arrive later have the keyword as well, and it does not depend on how the library is grouped at the moment. Groups of keywords can have keywords too, even in a circle. Keywords are a field like Group, so photos can be grouped by them. A click on one in the menu opens a tab with everything that has it, which follows changes.

**Search.** `search.rs` in `engine` finds photos by words, while they are typed. All words have to fit; `or` or a comma, `not` or a minus, brackets and quotes work as expected. A word fits the beginning of a word in names of groups, keywords, cameras, folders and places, and file names if it has a digit in it. Only if nothing fits, small mistakes are accepted: one from four letters on, two from eight on, also while the word is not finished. Then there are dates and ranges (`2019..2022-05`, `before:2020`, `may`, `weekend`, `hour:18..21`), numbers (`4 stars`, `mp>20`, `size>10mb`), single fields (`camera:`, `folder:`, `file:`, `place:`, `country:`, and any field of the user such as `person:`), `near:rome,50km`, `import:`, and `is:` with `picked`, `rejected`, `unrated`, `untagged`, `ungrouped`, `portrait`, `landscape`, `panorama`, `damaged`, `unlocated`, `undated`, `edited`, `noted` or `captioned`. `note:`, `caption:` (or `title:`) and `lens:` look only there. It runs as part of the layout on a worker: 0.3 to 0.4 s for 1M photos with few different places. What is found is laid out anew and close together, and nothing of that is saved, so afterwards everything is where it was.

A search can be saved as a group. The catalog then keeps its words (`search:…`) in place of photos, so it fills itself. Saved searches do not look into other saved searches, which could go in a circle.

**RAW files.** What is shown is the largest JPEG that the camera has put into the file (`raw.rs` in `codec`). Many Sony cameras put only 1616 x 1080 pixels there, so their sensor data is developed (`develop/`) when more pixels are wanted than the preview has: for an open photo, and for exports. Thumbnails come from the preview. Its colors and brightness are the model for the developed picture, so that the change from one to the other is not seen. `develop::worthy` decides for the engine and for the metadata, or the size in the catalog would not be that of the picture. If developing fails, the preview is all there is. Format 15 of the catalog only looks at known ARW files again, for their real size.

**Videos.** They are found and shown among photos. `crates/video` reads what files say about themselves, on every system. A video that is open can be played: a `Player` has one thread, which decodes and keeps the time, and the window takes the latest picture from it without waiting. On Windows the media engine of Media Foundation plays them with sound, on the GPU if it can, and otherwise on the processor. Videos made of JPEGs, as old cameras write them, are played by our own decoder on every system; without sound, unless Windows plays them. For all others there is a button that opens them in another program. Pictures are copied back from the GPU, which costs time with large videos: a texture that Direct3D 11 and wgpu share would avoid it. Not done: VideoToolbox, MediaCodec, VA-API.

**Free space.** `gather.rs` in `engine` looks at the disks of the library and of imported photos every ten minutes, and every 20 seconds while something is being written. With less than a tenth free, the user is told once, until there was enough in between. A full disk harms nothing: files are written under another name until they are whole, a photo is only removed after its copy was compared, and the catalog takes a change completely or not at all. `crates/engine/tests/full_disk.rs` tries all of this on a disk that is really full.

**Possible duplicates.** Copies that were turned, mirrored, cropped a little or made brighter, or that have another time, cannot be told from two shots for certain. "Find duplicates" looks for them too (`possible.rs` in `duplicates` and in `engine`). The fingerprint of each photo is looked up as it would be after such a change, and photos with the same time or name are candidates as well. Then one picture of 256 px is laid on the other, the brightness is evened out where both agree, and what is left of the difference gives a confidence, together with time, name and size. Two cameras, and one camera at two times, are never a pair, except for a shift by a time zone. This took 0.45 ms for each photo with a million of them in the cloud, on one of four busy cores (about 8 minutes), and 0.35 ms for each pair that is compared, of which there are at most 40,000. Pairs from 25 % on are in the table `pair` (format 22), one for all copies of the same two pictures, and at most 1000. Nothing is joined by itself: the user says "The same picture" or "Different" (`resolve.rs` in `ui`), which stays. The same ones are joined like all other copies, whatever their times are.

**Removing duplicates.** The rules for what may go are in `review.rs` of `engine`, which opens no file, and moving files is only in `prune.rs`. The best file of each kind stays: pictures, RAW files and files for 3D are never copies of each other. Each file is compared once more just before it goes, and any doubt means that it stays. Files go to the recycle bin of the system and are never deleted; without one, nothing happens. `review.rs` of `ui` shows the files of a picture side by side in front of everything else. The color of an outline is the version, from the best to the worst and the same for identical files, always with a word beside it; a wide line means that the file stays. Only the answer to a question with their number and size calls `Engine::remove_duplicates`.

**Cameras and memory cards.** Every three seconds, a worker looks at the devices that can be taken away (`cameras.rs`, `Outside::removable`; other disks are not touched, so none wakes up). One with a folder such as `DCIM` is a camera. It is known by what `volumes.rs` finds on it, and `Preferences::cameras` has what the user said: always, or ignore. Otherwise a card asks, if anything on it is new. Photos are copied with `Bring::Camera`, never moved. What was copied is noted in `cameras/` beside the catalog, by place, size and time, so photos that the user removed from the library do not come back.

**Consolidate Library.** A button in the settings moves everything that is shown into the folder of the library (`gather.rs` in `engine`). It uses the same code as "Move into the library" with one difference, `Bring::Gather`: a file that is the same as another one moves as well, because only the user decides that a copy can go. If they want no duplicates, these are removed first, by the rules of the review. The free space is looked up before the question and again before the start; files on the same disk need none. With "Remove duplicates", it is counted without the files that would go. What goes to the recycle bin does not make room on its own disk, so only copies on other disks count. Photos in folders that are switched off or not connected stay. Folders that nothing is left in are forgotten, but not deleted.

**Questions.** All of them are a `Dialog` (`dialog.rs` in `ui`), made from an `Ask`: a title, texts, a warning, switches and buttons. `Ask::new` needs the text of the button that changes nothing, so there is always one, besides the cross in the corner and the Escape key. Enter alone presses it. A button that is not possible now is gray, and the warning says why. It fades in and out, gets the background darker, and nothing behind it can be reached.

**On this day.** `is:onthisday`, or the words "on this day", finds photos of the same day in earlier years (`onthisday.rs` in `engine`). With fewer than five of them, up to three days around it count too. In years without February 29, that day is February 28. The coordinator looks every ten minutes whether a new day has begun, because a sleeping computer does not count the time, and tells the user once a day if there are at least three. The day it did so is a setting, not a preference, which would be a part of undo.

**Wrong clocks.** The clock of a camera can be corrected, for everything it has taken or for one day (`clocks.rs` in `catalog`). The table `photo` keeps the time from the file; `Columns::taken` is the corrected one, so nothing else has to know about it. A later correction counts more than an earlier one, and none is added to another. The user types when one photo was really taken, and the difference to the time in its file is the correction.

**Timeline.** A bar at the bottom shows how many photos there are of each month (`timeline.rs` in `engine` and in `ui`). The worker that makes the layout counts them, one for each picture and not for each file. The bar always has the whole library, also while a search shows only a part of it. Few photos far away from all others, at most one of 100 at each end and at least two years apart, are left out: they come from cameras with a wrong clock, and would squeeze the rest into a corner. The height of a column is the root of its number. A tap on a month, or a finger that slides over the bar, marks it: the view goes to the group that has exactly these photos, or else to the area around them, and all others become faint. Both ends of the marked time can be dragged. "Show only these" writes the time into the search, for example `2019-05..2019-08`, in place of another one. To make photos faint costs nothing per photo: the number of its month is in ten free bits of `BasePhoto::tiny_size`, and the shader compares it with the two numbers of the marked time. The bar is there by itself in windows of at least 700 x 480 logical pixels. The choice of the user is kept.

**Undo.** Ctrl+Z, or the button in the settings, takes back what the user did to groups, keywords, stars, colors, flags and saved searches, also merging and deleting groups, changes of the settings, and hiding folders. `history.rs` keeps the state before and after. All states share the lists of photos that did not change, so this costs little. The catalog writes only the differences (`restore_fields`), and groups get their old numbers back, so their places are the same as well. It lasts until the program ends, for 200 actions. Not part of it: moving around, searching and choosing, adding folders, removing one, and copying or moving files. Changing more than 100 photos at once, merging, and deleting a group ask first.

**Where the library is.** Catalog and thumbnails are in the folder that the system has for data of applications, or in one that the user chose in the first setup or in the settings (`place.rs` in `app`). `library.txt` in the usual folder says where, always, so the program notices when the library is gone. Then it creates nothing and asks: find it, try again, or start a new one. Choosing another folder opens the library in it. If there is none, the present one is copied there, with the catalog last, so that a copy that was interrupted is never taken for a library; the old one stays. It is never put among the photos, and gets a folder of its own if there are other files. Phones and `--data-dir` have no choice.

**Questions.** Every question is a `Question` in the same dialog (`picker.rs`), with the harmless answer chosen first. Those in `prompts.rs` have two boxes, for not being asked again until the program ends or ever, which count only together with "yes". The settings list them all under "Ask me before". What cannot be undone, such as removing a folder, is always asked.

**Picked and rejected.** A field like Rating, with at most one value per photo. Nothing is ever deleted because of it.

**Many photos.** With chosen photos, the menu and the keys act on all of them. A line drawn around photos is turned into a grid once, so its length does not matter. Photos that are no longer shown are not chosen any more, so nobody changes what they do not see.

**Exposure brackets.** Three to nine photos of one camera with different exposures, one after the other, are one picture (`brackets.rs` in `engine`), always, because each is only a part of it. The camera says it in the file (`ExposureMode` in EXIF, as Sony does), or every one has another exposure bias, with at least 0.9 steps in all. The pause may be two seconds, and twice the exposure more. The middle exposure is shown, unless one is picked or has more stars; "Show 5 exposures" in the menu opens all. A series begins anew with an exposure that it has already. Photos that say different exposures are never duplicates. Exposure time, aperture, ISO, bias, focal length and lens are columns of `photo` (`Shot` in `core`, format 23); the files of a library from before are read once more in the background, like those without a known location.

**Lens.** `Edit::lens` takes back what a lens did: lines that bend and corners that are dark. It comes before turning and cropping, around the middle of the photo in its file. The corrected photo is as large as it can be without empty edges, so the arithmetic of the crop does not change. The formulas are in `Lens` in `core`; `edit.rs` in `codec` and the shader of the editor use the same, which a test compares.

**Notes, captions and status.** A photo has a note of the user of up to 2000 characters, and the caption that another program wrote into its file (EXIF, the fields of Windows, XMP), which is only read (`texts.rs` in `catalog`, `caption.rs` in `ingest`, format 24). "Status" is a field with "To edit", "Done" and "Printed" from the start; a photo has one of them at most, and more can be added. Nothing of it is written into a file. A lens without electronics can be told in the menu, from the list of known lenses or by typing any name; it is a `Fact`, as the camera is, and the photo is corrected for it at once.

**Known lenses.** `lenses` has a table of 1291 lenses and 936 cameras from Lensfun (CC BY-SA 3.0, named in the editor), made by `tools/make_lenses.py`. A lens is found by its focal lengths, its opening and the words in its name, because every program writes names a little differently; in doubt there is none. From the focal length, the aperture and the size of the sensor follow twelve numbers for bent lines, dark corners and colored edges (`KnownLens` in `core`), which are stored with the photo, so a newer table does not change how a photo looks. Only on demand: a file does not say whether the camera has corrected it. Developed Sony RAW files that have their own numbers are recognized and left alone. Pasting changes to other photos does not take these numbers along.

**Merging exposures.** "Merge 5 exposures" in the menu makes one picture that is well exposed everywhere (`fuse.rs` in `codec`, `merged.rs` in `engine`). The photos are laid on the middle one: first as a whole in a small version, then by up to 140 parts at each size up to the full one, from which shift, turn and stretch follow; parts that disagree count less. If too few agree, nothing is made and the user is told why. What moved is only taken from the middle one. Small versions (an eighth) are merged at all sizes of structures, where each place takes most from the photo that shows it best, and the fine structures of the full photos are added in the same shares. The result is a JPEG in `merged` in the folder of the library, with the number of the file it stands for in its name. `Edit::merged` says that it is shown instead of the photo, so thumbnails, the editor, exporting and undo work as for any change. If the file in `merged` is gone, the photo itself is shown.

**Bursts.** Three or more photos of the same camera, folder and size with at most one second between them are shown as one, unless that is turned off: a picked one, else the one with the most stars, else the one in the middle. Which shot is the best is for the user to say, so nothing judges them. "Show this one for the burst" in the menu, among all its shots, picks that one instead of any other. What is done to it is done to that photo only. Hidden shots give up their places like copies do, so they leave no holes.

**Trips.** `trips.rs`: home is where most days of a calendar year were spent. Two or more days in a row, with gaps of at most two days, over 80 km from there are a trip, named after its main city, state, country or continent and its month. Photos without a location belong to it by their date.

**One photo in a window.** It loads all pixels, up to the largest texture of the GPU, and can be enlarged to eight window pixels per pixel of the photo. The middle of the window always stays on the photo, so at least half of the window shows it beside an edge and a quarter at a corner.

**Memory.** See "Very large libraries".

**UI.** The render thread does no file, database or lock-waiting work; it reads immutable snapshots. Photos are drawn instanced, with visibility culling and per-zoom tiers.

**Movement.** Movement belongs to the distance: the closer the user looks, the less moves. Every photo has an anchor, its place in the layout, and drifts slowly back and forth around it, and so does every group. Where a photo is follows from a few bits of its own number and one clock. So nothing is simulated or stored per photo: the vertex shader works it out while the whole library is drawn, and the processor only for photos of 12 pixels or more, which it chooses thumbnails for one by one anyway, and for a click. Both have the same formula (`motion.rs`, `photos.wgsl`), and a test compares them on the screen. The layout keeps room for the drift, so nothing can overlap. How far things get is fixed, or they would slide away from the cursor during a zoom; only their speed follows their size on the screen. Zoomed out, clouds are seen to move, and closer in photos, until they come to rest. Photos are also tilted and rock a little; that is gone before one fills the window. "Breathing" makes groups and photos slowly smaller and larger again, never larger than their place. An open photo stays where it is while others drift past. The photo under the mouse gets a line and shakes once, more and more slowly; clicks and double clicks shake more. That fades up close as well, and a zoom that brings a photo below the mouse does not cause it. Buttons do the same, except in the settings. Movement stops while a finger or button is held down and during flights. "Disable All Movement" stops drifting and breathing, not what answers in its place. With "Smooth Animation" slow movement is drawn with every frame of the screen, small photos and labels can be between two pixels, and pictures shown smaller than they are stored get four samples per pixel; without it there are 30 frames per second.

**In the background.** While another program is in front, or all windows are minimized or covered, nothing is drawn. A window that is still visible keeps its last picture. It goes on for one second to come to rest, and also after input, because the wheel and dragged files can reach it. The engine works on: imports, thumbnails, notices of the system. The debug overlay goes on once a second while its window can be seen, and stops when none can.

**What is suggested in the search.** Each time the search opens, a worker looks for searches that find something in this library (`examples` in `search.rs`): first those that the user has completed most often (`habits.rs`, only in the library, can be switched off and forgotten in the settings), then the most frequent place with a year, group, keyword, camera and so on. A term such as `camera:sony` has a filter and a value. `terms.rs` in `ui` draws them the same everywhere: filters as badges with an icon, a wavy line below one that does not exist. `badges.rs` gives each filter a color: the usual ones go around the circle of colors in OKLCH, and one that the user adds gets the point farthest from the others of the user. After `camera:`, the search suggests what there is.

**Merged groups.** Changes in the view are steps (`Step`) that are tried on a copy of the fields and saved together, after a question and a backup. `Fields::fault` checks that everything fits together before anything is stored, and random tests in `unions.rs` try thousands of orders (`MEMORIES_CHAOS=100` for more). A group can become part of another one ("Merge … into another one" in its menu, or a name that exists already). The one that is left has all photos and remembers what was merged into it: name, color, time, photos, and what had been merged into that before (`Union` in `unions.rs` in `catalog`, formats 25 and 26). Those names are not values any more, so the search does not find them, and they can be used again. "What was merged into …" in the menu, or "Merged groups" in the settings, shows it as a tree with the photos of each (`merges.rs` in `ui`). There the user can say from which group photos came, take photos out, use the name of the other group, or separate one again. A separated group gets the photos that came from it and are still there; what both had stays in both. Undo works for all of it. A group is never put into itself by merging: if the other one was inside of it, that one goes to its place. The same works for all values of the user, so it is meant for people as well.

**Groups inside groups.** A group can be put into another one (`nest.rs` in `engine`): "Magfest" into "Conventions". Nothing new is stored for it. A group can have values as a photo can, and an inner one has the outer one as its value, so the search for "Conventions" finds Magfest too. For the layout, the criterion "Group" gets a level for each step (`Criterion::Inner`), up to five. Photos that are in an outer group but in none of the inner ones are in a circle "Others"; if a group has no others inside, that circle is not shown (`Group::alone`). A group is in one other at most, never around itself, and if the outer one is deleted, the inner ones go one step out. `Conventions/Magfest` as a name makes both. Grouped by "Group" and "Year", the years are called "Magfest 2023". Keywords are not shown like this: a photo is shown with each of its keywords.

**Imports.** Everything that the user adds at once is one import with a number (`imports.rs` in `catalog`), and so is what scans find later in known folders. Each photo has that number, and the import has when it began and ended (format 29). It begins with its first new photo and ends when nothing is on its way; one that was interrupted goes on at the next start. A photo keeps its import when its file changes or moves. `import:12`, `import:last`, `import:none` and dates find them, and photos can be grouped by them.
- The overview (`overview.rs` in `engine`, `arrivals.rs` in `ui`) has a card for each camera of an import with what its files say: dates, types, places.
- What files do not say, the user can add for all photos of a card: a camera and a date. This is a `Fact`, in a table of its own, so a new scan does not overwrite it and what the file says comes back when it is taken away. In `Columns`, `device` and `taken` have it already. Several photos get times a minute apart, in their order, so that they are not taken for a burst. A fact counts more than a corrected clock.

**Changes to photos.** The user can turn, flip, straighten and crop a photo and change its light and colors. The file never changes: an `Edit` (`edit.rs` in `core`, 20 bytes) is stored in the catalog, in the table `edit`. In `Columns`, the size of a photo is the one that is shown, so the layout and the shapes follow by themselves; `Columns::whole` is the size of the file.
- Workers apply it (`edit.rs` in `codec`) to thumbnails, to the opened photo and to exports. `Columns::picture_key` changes with the file and with the edit, and thumbnails with another one are made again. Edited photos are not given to the GPU of the import.
- Until the new pictures are there, the old ones are drawn with the new turn, flip and crop (`versions.rs` in `ui`). So a turn is seen at once.
- The editor (`editor.rs` in `ui`) draws all of the photo with a shader that has the same formulas as `Light` in `core`. A test compares what it shows with the photo afterwards.
- All files of the same picture get the change, because another one may be shown one day. Copies are still found by the photo without changes: its fingerprint is made from that, and the comparison decodes changed photos again.
- Undo keeps the edits before and after. Changes can be copied to other photos; a crop is made smaller if it does not fit there. `is:edited` finds changed photos, and they have the label "Edited".
- Pictures for 3D are shown flat once they are changed. Videos cannot be changed.

**The start.** The first window stays hidden until it has a picture: the background in the colors of the user, and then "Memories", drawn with lines because no font is there yet (`start.rs` in `ui`, with a small pipeline of its own). The colors are in `look.txt` beside the catalog (`first_look.rs` in `engine`), because the catalog takes longer to open. Meanwhile a thread opens the library and makes all other pipelines (`App::open`, `App::finish` in `window.rs`). The start screen makes way with the first scene, and after 15 seconds in any case. Input counts once something can be seen.

**Text in all languages.** `text.rs` in `ui` draws simple letters one by one. Everything else is split by direction (`unicode-bidi`), script and font, and shaped by `swash`: letters join, marks sit on their letters, and an emoji of several characters is one picture. Emoji have a texture of their own with colors. If no loaded font has a character, a gap is shown, a thread looks through all fonts of the system (`More::find`), and the text is laid out again. Only what no font has becomes a box. Texts are cut and erased by signs as people see them (`unicode-segmentation`).

**Colors of groups.** A group of the user can have one of ten colors (`Value::color`, `GROUP_COLORS`). It belongs to the group and not to its photos, unlike a color label. The title, and those of what is inside it, are drawn in that color, as light or dark as the background needs (`Theme::readable`), with a thin outline.

**Light and dark.** There is no switch: the background that the user chose decides (`theme.rs` in `ui`). Of dark and light text, the one with more contrast is used, and everything else follows in OKLCH (`Lch`), where equal steps look equal for every hue: panels a little lighter than a dark background or nearly white on a bright one, both with a hint of its hue, and an accent beside it on the circle of colors. Each color is then moved until its contrast is enough. Shadows and veils are weaker in a light look, and the title bar of the window goes with it. The five themes that come with the program have fixed colors.

**The map.** Coasts, borders, countries and cities are a table of 3 MB in the program (`crates/places/src/map.rs`), made from Natural Earth and GeoNames. Nothing is downloaded, and no coordinate leaves the computer or gets into the log.
- The table has a coarse and a fine level, with the land cut into triangles already. `World` (`atlas.rs` in `ui`) puts it on the GPU once, when somebody opens the map, for all windows. Positions are whole numbers, and the shader subtracts the middle of the window from them first, so nothing trembles up close.
- `Pins` (`pins.rs` in `engine`) has the photos of a window sorted by a number that keeps neighbors together. So the photos in each square of the window are a range that two searches find, and their middle and number come from sums. With a million photos it is made in 0.14 s on a worker, and a frame needs 0.5 ms.
- Photos closer together than about a thumbnail are one pin. The map has the photos of its window, so also what was searched for.

**Sorting.** `Sorter` (`sorting.rs` in `ui`) shows one photo at a time and goes on with each decision. It asks for the next two photos before their turn. Decisions are the usual ones (flags, stars, groups), so undo, search and grouping know them. The scene hears of a decision a little later, so the sorter remembers its own until then.

**Slideshows.** A slideshow belongs to a window (`slideshow.rs` in `ui`), so windows on several screens show different groups at once, each at its own time.
- "Slideshow of …" in the menu of a group opens a window for it. The view of a group of the user has its `value`, so photos that are added later are shown too. "Magfest" inside the year 2023 has no value of its own: it shows the photos that are in it now (`whole_value` in `menu.rs`).
- The next photo is loaded while the current one is shown, and comes only once it is sharp; one that is still not there after 12 seconds comes anyway. A video plays to its end. Rejected photos are left out.
- `Preferences::slides` has the seconds, the order, and which group was on which screen. The app (`keep_slides`, `start_slides` in `window.rs`) finds the screens again by name and place, and leaves out those that are not there.
- While one runs, its window is also drawn behind other programs, and the system is asked to leave the screen on (`keep_awake` in `platform`).

**Marks.** A color label is an outline of that color, and stars are a golden glow that reaches further with each star. Both are drawn by the shader, from three bits each beside the size of the 8 px image. They fade while zooming in and are gone when the original takes the place of the largest thumbnail. Up close, small labels in the corners of a photo tell how many files show the same picture, the stars and the color, and the types of all of its files, such as JPG and ARW.

**Files of one shot.** A RAW file, a file for 3D and a picture belong together if they have the same name, second and camera, wherever they are (`Shots` in `scene.rs`), and are one photo. Duplicates are only files with the same role: two pictures, two RAW files or two for 3D. Whatever removes duplicates one day has to keep the best file of each role.

**Debug overlay.** The engine measures the computer once a second, as a job of the scheduler, and sends the numbers as an event. While the overlay is off there is no sampler, no open counter and no clock. The UI adds what only it knows: frames and originals on the GPU. The overlay asks for no frames; the event of the measurement causes one.

**Frame rates.** All movement is computed from the time that has passed, never per frame, so it has the same speed at 30, 144 or 360 frames per second. Tests compare rates from 10 to 360.

**3D pictures.** A file for 3D (`.mpo`) has one JPEG for each eye (`mpo.rs` in `codec`). While such a photo is large in a window, a control below it shows the left eye, the right eye, or 3D. A worker reads the file and compares both pictures: for each pixel it finds how far the same thing has moved between the eyes, which tells how near it is (`stereo.rs` in `codec`). The comparison uses at most 400 pixels, and the result is refined with the colors of the picture. It also finds how the pictures are shifted or turned against each other, and how their brightness differs. The pictures and the distances go to the GPU that draws. For a view between the eyes, the shader (`stereo.wgsl`) follows the line of sight of each pixel through the distances of each eye. What one eye does not see comes from the other. The subject stays in its place, and what is nearer or farther moves. In 3D the sides that only one eye sees are left out. No other photo pays for any of this: the pictures are read only when a photo is open, and four pairs stay on the GPU.

**Falling back.** If a file cannot be opened or decoded, the next best version of the picture is loaded, then the RAW file of the shot, until nothing is left; then the thumbnail stays. What was learned is stored, so the next best takes its place in the library. A file that breaks after its import keeps its thumbnails and its place among its copies. Files with different copies, and photos the user opened, are checked for damage that decoders ignore, when nothing else is to be done. A repaired file is noticed by the next full scan. A thin line marks photos that are shown in place of a better one or are damaged, and the text of the open photo gives the reason. There are no messages about it.

**Notifications.** Cards at the top right of the main window show work that takes longer than a second, results, problems, and folders that are disconnected or return. There is one card per topic: it changes from progress to result, and all problems share one, as do all folders. Notices that come without being asked for can be silenced for good; the settings bring them back. Progress and results close after 6 seconds, but not while the mouse is on them or no window of the app is in front; problems stay until closed. A scan says which folder it looks through and how many photos it has found so far. While work goes on without a card, a small line at the bottom left says what it is and how far. The card returns with the result. If turned on in the settings, results and problems also go to the operating system, only while no window of the app is in front, and imports only if they took 10 seconds or were asked for. Linux uses `notify-send`, macOS `osascript`, Windows its toast interface.

**Nothing is lost by a crash.** Folders are looked through at every start, and files that were not read and thumbnails that were not made are found by that; a catalog of Lightroom stays noted until it was taken over. Copying, moving and exporting are written to `unfinished.txt` beside the catalog before they begin, and go on at the next start (`unfinished.rs`). All steps can be repeated: a file gets its name only when it is whole and on the disk, what is there already is recognized by its contents, and an original is removed last. Files that the earlier process left incomplete have its number in their names, and only those are removed. If the target is not there, for example because its disk is not connected, nothing is written and the user is told. The list is not in the catalog, because a backup of that may be put back much later and must not start to move photos.

**What the user looks at comes first.** The import is a line in which photos are moved forward (`line` in `coordinator.rs`). The interface asks for the thumbnails in view: first the photo that was opened or is under the mouse, then those around it, then what the view is zooming in on, and within that in any order, so that a cloud fills everywhere at once. The latest request comes first, and nothing is taken out: what was looked at before is next, then the rest. Only as many as there are processor cores are handed to the workers at a time, so a new request does not wait long. From 96 pixels on, a photo without a thumbnail is loaded from its file at the same time, and whatever is ready first is shown.

**Far out.** Below 1.5 pixels per photo, only every 2nd, 4th, 8th and so on is drawn, larger. Each of these sets contains the next, the photos that are left out next fade while the view moves out, and each one that stays has the mean color of those it stands for (`thinned` in `photos.rs`, `overall` in `photos.wgsl`). With any other sets, clouds look like noise that changes at each step of the zoom.

**Export.** "Export as JPEG" and "Export as PNG" in the menu of a photo or group write copies in the size and quality from the settings, upright and without data about the camera or the place. A JPEG gets the time the photo was taken, corrected if the clock of the camera was wrong. Never into a folder of the library or beside a photo, and never over another file.

**A place for everything.** The user finds photos by where they are, so positions are kept as far as possible. A photo has a slot in its group, and the catalog also remembers where each group was. A file that was not read yet counts as a copy if its size, second, camera and pixels are those of another. Copies of a picture that is shown give up their slots when they are recognized. If more than one slot in 12 is free then, the outermost photos move into the gaps, and all others stay. When photos are added, everything moves outwards by the same small factor to make room, and then each group takes the free place closest to its old one, large groups first. If that needs over 12% more width than a new arrangement, groups at the edge are pushed inwards until it is about 8%. New groups go near the one before them in time. In a test that adds 600 photos from all over the years to 30,000, half of the photos move by less than 6% of the size of the library and 9 of 10 by less than 17%, mostly far less; packing the groups anew moved half of them by 50 to 75%. Another grouping has its own places. Only after many deletions, when the arrangement needs 1.7 times the space, it is made anew.

**Albums.** Photos that are not files come from an `Album`, which lists them and gives pixels. In the catalog it looks like a folder. On iOS that is the library of the Photos app. Thumbnails use what is on the device; only opening a photo may download it from iCloud.

**Phones.** Android and iOS run the same code; `crates/app/src/platform` holds what differs. They have one window, so views open in tabs only, and controls stay clear of the areas that the system covers. Android takes the surface away while another app is in front, and it is made again afterwards. There the app reads the folders DCIM and Pictures as files, with the permission to read images. On iOS it reads the library of the Photos app, and its own folder, which the Files app shows. Names are typed on keys drawn by the app.

**Windows and tabs.** Photos and groups open in tabs, or in windows of their own where the system has windows. Every window can have tabs. The engine keeps one scene per view, so they follow changes of the library. All windows share one device, one set of images and one list of wanted images.

**Navigation.** The whole window is one continuous pan/zoom canvas, from the entire library at a glance, through clouds and nested clusters, to a single photo. The wheel zooms in between the mouse and the middle of the photo under it. While the photo is small, both count the same; from a fifth of the size of the window on its middle counts more and more, and it is in the middle of the window once it fills it. The photo never leaves the mouse on the way: it gets to the middle only as fast as it grows, or the next turn would be beside it. Quick turns lead to the same place as slow ones. Everywhere else, and once the photo fills the window, the wheel zooms around the cursor. The closer the user gets to seeing everything, the less the view can be away from the middle of it, and at the end it is there (`near_middle` in `camera.rs`). Zooming in from there is never held back by this. While all of the library is in the window, its numbers are at the bottom (`numbers.rs` in the engine, `library.rs` in the interface). They are counted together with the layout, and of what was found during a search. There are no separate pages for these levels. Controls float above the canvas and do not zoom. Touch and mouse with keyboard are equal: the same gestures come from fingers, mouse, trackpad and keys, a right click equals a long press, and tappable areas are at least 48 logical pixels. Photos and labels change level of detail with on-screen size, and a missing thumbnail shows the next smaller one, never a blank or a stall.

**Any window size.** Lengths are logical pixels times the scale of the system. On very large screens that are not scaled, from about 2200 by 1240 logical pixels on, everything grows with the window, and below 320 it shrinks. A new window is never larger than its screen: many laptops have only 1280 by 720 logical pixels. Menus and questions stay inside the window, and on the screen if the window reaches beyond its edge. A test opens every part of the interface in windows from 1 by 1 pixel to 8K, and looks for anything outside.

**Assets.** Icons are vector shapes in code and gradients are shaders. Text is the exception: system fonts are loaded and rasterized at runtime. The app icon is the only bundled image.

**Background themes** (outside / inside), dithered in the shader because dark gradients show banding:

| Theme | Outside | Inside |
|---|---|---|
| Paper | `#FFFFFF` | `#C9CCD1` |
| Midnight | `#0A1230` | `#2A1745` |
| Ember | `#2E0A12` | `#24123A` |
| Deep sea | `#06181F` | `#123A42` |
| Graphite | `#0E0F11` | `#2A2C30` |

Neighboring hues at similar darkness blend cleanly and keep attention on the photos. Strong color affects how photos look, so the single-photo view fades to neutral.

**Dependencies.** `winit`, `wgpu`, `fontdb`, `swash`, `rusqlite` (bundled), `zune-jpeg`, `png`, an EXIF parser, and `rfd` for the native folder picker. `rfd` goes slightly beyond "foundations", but avoids writing a file browser.

## People
Off until the user turns it on. Everything happens on this computer, and no photo or number of a face is ever sent.

- **Models** (`crates/faces`): `YuNet` finds faces and is in the program (0.23 MB). `Sface` turns an upright face into 128 numbers and is downloaded when the user presses the button. Both run on the processor with `rten`, and on graphics cards with `nets` (see below). The rest of the program knows only the traits `Finder` and `Describer`, so another model needs an entry in `MODELS` and nothing else. `Kind` says how it wants a face and from which likeness on two are the same. `sample::Colors` stands for them in tests.
- **Looking** (`people.rs` in `engine`): after the thumbnails are made, photos are looked at in 1600 pixels, a batch of 16 at a time with the lowest priority. Of several files of one picture only the one that is shown.
- **What is stored**: faces, their places and what the user said about them are in the catalog (format 27) and in its backups. The numbers are in `faces.db`, because they can be made again; those of another model are thrown away.
- **People are groups**: a person is a value of the field `Person`, so search, renaming, merging and separating work as for all others. A face keeps the number of the value that the user named, and `People::now` follows merges, so separating two people separates their faces as well.
- **Guessing** (`who.rs`): a face is compared with the ones that the user confirmed, never with guesses, or a mistake would feed itself. Each "this is not Anna" makes the limit for Anna stricter. Faces that are like no known person are put together by likeness.
- **Forgetting** (`erase.rs` in `engine`): turning it off asks whether anything is deleted, and what. A second question has a button that is held for 5 seconds (`Ask::hold`). Then the library is closed, the rows are deleted and the files written anew (`VACUUM`), because deleted rows stay in unused parts of a database, and the program starts again. What was asked for is noted in `erase-faces.txt` first, so an interruption is made good at the next start. Backups are only touched if the user turns that on.

## Text in photos
Off until the user turns it on. Everything happens on this computer; only the model is downloaded.

- **Model** (`crates/reading`, `models/text-small.bin`): PP-OCRv6 small. The first network marks where text is, in a picture of 960 pixels. `lines.rs` makes rectangles of that, which can be tilted. The second one reads each line, in 48 pixels of height, with 18,708 letters: Latin, Japanese, Chinese and more. A column is laid down, and an unsure line is read upside down as well. `tools/make_text_model.py` made the file.
- **When**: after everything else, with the lowest priority and three quarters of the processors, in up to 3200 pixels.
- **What is stored**: the lines and their corners in `texts.db`, because they can be made again. It is not part of the backups.
- **Search** (`reading.rs` in `engine`): a word finds photos by their text as well, `text:ramen` only there, and `is:written` all with text. Capitals, accents and wide letters do not matter. Words of Latin letters count from their beginning, and small mistakes are forgiven as elsewhere in the search.
- **Seen**: what was searched for is marked on the opened photo, and the menu copies all of the text.

## Networks on graphics cards
`crates/nets` reads the ONNX files of the models and makes compute shaders of them (`plan.rs`, `kernels.rs`), for one size of input at a time. Four layers are together in a `vec4f`. A step that treats each pixel alone becomes a part of the shader before it, and buffers are used again. What only changes the order of numbers at the end is done by the processor (`host.rs`). A step that it does not know is an error, and then the processor does everything.

`Team` decides who works. Each card is tried first: it has to find the same as `rten` on the processor, within 1 %, in less time than one thread. If all cards are busy for longer than the processor needs, that does the work, so both work at the same time. After an error, a card is not used again. Finding faces, telling them apart and finding text use it. Reading the lines does not: each has another width, and it takes 28 ms on one thread.

## Which graphics card does what
`Gpu::cards` lists them with a key that is the same at every start (its numbers of maker and model). `Preferences::drawing_gpu` is the one that draws. When it changes, `window.rs` opens the new one on another thread, connects the window with it, and closes and opens the library, because everything that is drawn was made for the old one. That takes a fraction of a second, and no new start. `look.txt` has the key as well, because the window opens before the catalog. `Preferences::spared_gpus` are those that do not compute; `Hands` then begins anew with the others.

## One picture on several screens
The user turns screens on in the settings ("System"); with two or more, F11 uses all of them. There is still one `Viewer`. It draws everything once into a `Canvas` (`screens.rs` in `ui`) that is as large as needed for the screen where F11 was pressed to be in its middle, and a window on each screen shows its part, pixel by pixel (`span.rs` in `app`). So nothing in the viewer has to know about several screens, except that the controls keep away from the edges (`set_insets`, as on phones) and that a photo is fitted into the middle (`set_room`). Pointers of all windows are moved to where they are on the canvas. The other windows do not wait for their screens if the system allows that. If the arrangement of the screens changes, it ends. `MEMORIES_SCREENS=900x600+0+0,700x600+900+0` pretends that there are such screens.

## Going online
Two things, both only if the user wants them: looking for new versions, and downloading a model. All of it goes through `crates/online`, which allows only the hosts of GitHub, limits every size, and checks the SHA-256 of a file before it gets its name. Nothing about the user or the library is in a request.

- **New versions** (`update.rs`): asks GitHub once a day, tells the user, and installs after one click. The program is replaced only by a complete file with the right hash, a backup of the library is made first, and it is used from the next start on. On phones the system does that.

## Lightroom
A catalog (`.lrcat`) can be imported once or stay linked. The user chooses. Photos, stars, color labels, flags, keywords and collections are taken over; collections become groups.

- **It is only read.** SQLite opens it as `immutable`, so that not even a helper file appears beside it. While Lightroom has it open (`.lrcat.lock`, or a `-wal` or `-journal` that is not empty), nothing is read, and the import goes on when Lightroom is closed.
- **One direction only.** Lightroom never learns of anything here.
- **The user is right.** The tables `source`, `given` and `given_photo` keep what each catalog has said, by name. Only the difference to that is applied. So a keyword that was taken away here does not come back, and stars that were given here are not replaced. Stars that are there before the first import stay too.
- **Folders:** the root folders of the catalog are added as a whole, so photos in them that Lightroom does not know appear as well. If one does not exist, the place relative to the catalog is tried. A folder that the user removes here is not added again.
- **When:** after a start, after a rescan has found new photos, and every 30 seconds if the file has changed. The scan of the folders comes first.
- RAW and JPEG of one shot are one photo here: the most stars count, and picked before rejected. Keywords bring those around them, as when Lightroom exports. Virtual copies and smart collections are left out.
- It is one action for Ctrl+Z.

Adobe does not document the format. The tables and columns were compared with the description in the crate `lrcat-extractor` by Hubert Figuière, which covers Lightroom 4 and 6. Nothing of its code is used.

## Backups
Only `catalog.db` is backed up: groups, stars, keywords, settings and where photos are. Thumbnails are made again, and photos are the user's own files.

- **When:** once a day while the app runs and no import is at work, when the user asks for it, before the catalog is changed to a new format, and before going back to a backup. If the one before a new format cannot be made, the library is not opened.
- **How:** SQLite writes a copy of one moment (`VACUUM INTO`) while the catalog is in use. The copy is read and checked, then it gets its name. 1M photos: 0.4 s, 106 MB without hashes and groups.
- **Where:** `backups` in the folder of the library, as `memories-2026-12-25-143205.db`. The user can choose a second folder, which gets a copy of each daily one.
- **Kept:** the latest 5, the latest of each of 4 months, and the latest 3 of those before something risky. Only files with exactly such names are ever deleted.
- **Going back:** the app closes the library, checks the file, backs up the present state, puts the file in its place and opens the library again. If the present catalog is damaged, it is kept as `catalog-damaged.db`. Numbers of photos are never used twice, or thumbnails would show up at the wrong ones.

## The catalog is a graph
Everything that is known besides photos is a row in `thing`: values (groups, keywords, stars, colors, flags), groups that are only on the screen, such as a day or the days of a camera, and saved searches. `link` says how one belongs to another; its `kind` is so far only "has this value". A new kind of thing or link needs no new table. `condition` holds what a group on the screen stands for. If a condition is about a value, that is a reference, so merging two values changes a number, and deleting one takes along what was about it.

Photos stay in tables of their own, `photo` and `member`, because there are millions of them, and one table for everything would make each question slower.

SQLite only stores this. Every question is answered in memory, from snapshots. `Fields` is the graph there: `Value::photos`, and `Value::things` with typed clauses, which the engine reads once per layout (`Spots`).

Other databases were considered with the user. Neo4j is a server that every user would have to run. Embedded key-value stores leave links, cleaning up and upgrades to us. Only the crate `catalog` knows the tables, so this can be changed later.

## Very large libraries
What is known about photos is in memory in full, because everything on the screen depends on it. Pictures are not. From fast to slow:

| Where | What | Limit |
|---|---|---|
| GPU | Originals that were opened last | 1 GB, or 512 MB if the GPU shares the memory of the computer. Less while there is little |
| GPU | Thumbnails on and near the screen, one atlas per size | 24 MB per size |
| GPU | 8 px images of all photos | 32 bytes per photo |
| Memory | Facts about all photos, index of the thumbnails | about 450 bytes per photo, with the layout |
| File cache of the system | Thumbnails and files that were read | the system decides |
| Disk | Thumbnails, catalog, photos | |

- **Snapshots share blocks.** A `Column` holds blocks of 65,536 values. A change copies one block of the columns that changed. With a million photos, five snapshots after five new photos took 684 MB before, and 0.4 MB now.
- **Nothing is arranged again that cannot move.** A sum over everything that decides where photos go (`Sum` in `scene.rs`) tells whether the last arrangement still holds. Then the layout, and what the GPU has, are shared as well.
- **No long frames.** A new scene with more than 400,000 photos, and the 8 px images, are copied to the GPU over several frames. The old scene stays until then. The engine frees the memory of old scenes.
- **Buffers of the GPU have a limit,** often 128 MB, or 4.2 million photos. The base layer has several (`Pieces`).
- **Little memory** (`memory.rs`): below about 1.5 GB free, undo keeps 8 MB instead of 64, a quarter of the thumbnails are made at a time and a quarter of the originals kept. Below 600 MB it is even less, and the user is told. macOS and iOS do not tell how much is free, so nothing happens there.

Measured on 4 cloud cores with a GPU in software, the whole program:

| Photos | First start | Later starts | A keyword for 1% | Memory |
|---|---|---|---|---|
| 1 million | 3 to 4.5 s | 3 s | 0.3 s | 0.6 to 0.8 GB |
| 5 million | 16 s | 16 s | 1.4 s | 2.2 to 2.5 GB |
| 10 million | 30 s | 32 s | 2.4 s | 4.1 to 5.1 GB |
