# Changes

GitHub makes the notes of each beta and release from this file, with `packaging/notes.sh`. Write for users:

- Add one line for each feature or fix, at the top of its list. Put it in the commit that makes the change.
- Write in Simplified Technical English: active voice, simple tenses, one idea, and 20 words or less.
- Do not list changes that users cannot see, such as tests.
- Keep the old lines. The script finds the lines that the version before did not have.
- Change the summary when it does not describe the next version. Use two sentences or less.

## Summary
You can now see your photos in a calendar, by year, month, week or day. You can also export your stars, tags, groups and people to `.xmp` files.

## Features
- TIFF, WebP and GIF files are now in the library. An animated GIF shows its first picture.
- AVIF, JPEG XL, JPEG 2000 and Photoshop files are in the library too.
- RAW files of Leica, GoPro, Kodak, Minolta, Sigma, Mamiya, Phase One and older Canon cameras are in the library.
- SVG files are in the library too.
- PDF files can be among your photos, each as its first page. Switch this on in the settings.
- If your system cannot play a video, you can open it in another program.
- Videos of more types are in the library: MKV, WebM, WMV, MPEG, VOB, FLV, OGV, DV and those of camcorders.
- Old and rare pictures are in the library too: BMP, TGA, ICO, PNM, QOI, DDS, HDR and EXR.
- The program tells you how many pictures and videos in your folders it cannot show.
- Export stars, colors, tags, groups and people to `.xmp` files for other programs. Use the settings or the photo menu.
- If another program made an `.xmp` file, the export does not change it. The program asks you what to do later.
- You can undo the export in the settings.
- The bar with the months has the buttons Year, Month, Week and Day. They show your photos in a calendar.
- Each date in the calendar keeps your grouping, for example by device or by location.
- Click a month on the bar to go to it in the calendar.
- Click the active button again to close the calendar.
- The cloud stays above the bar with the months, so the bar does not hide photos.
- All pages, questions and lists have the same title, close button and spacing.
- Trips are here. A trip is a group with places and clocks. Use "Trips…" in the menu, or the J key.
- Add photos to a trip from the menu of a photo or a group. The trip also shows other photos from the same days.
- Photos of a trip without GPS get the place of the photo nearest in time. Select city, state or country for each trip.
- Select which devices give their places to the other photos. A phone and a camera can both do this.
- If two devices were in different places at the same time, the trip shows this. You select which one to use.
- Set the place of photos by hand. The trip shows photos with a known place from before and after them.
- Adjust the clock of a camera for one trip, by hours or with two photos of the same moment.
- When new photos fit a trip, the program asks you to add them.
- The map and the metadata of a photo show which places are guesses.
- The search accepts `is:guessed` and `has:trip`.
- The view by trips shows the trips that you made. The program does not make trips by itself.
- The button to choose photos shows the selector that you use. Click it to select a different one.
- The S key starts the selector that you used last.
- The app looks for a new version at each start. You can stop the notices for one version or for all future versions.
- On Android 10 and later, the app downloads and installs new versions without the browser.
- On iPhone and iPad, the app tells you about new versions.
- After `resolution:`, the search shows the places for the width and the height. Press space between them.
- The search accepts `resolution:`, such as `resolution:1920x1080`, `resolution:4k` or `resolution>=12mp`.
- Hold the middle mouse button and move the mouse to pan. This also works while you choose photos.
- The notices for Ctrl+Z and Ctrl+Y now say "Undo" and "Redo".
- Keywords are now called tags. "Tags…" in the menu of a photo, or the K key, adds as many as you want.
- The search accepts `tag:` and `keyword:`.
- Make your own category, such as `cosplayer:`. Use "New category…" in the menu, or type its name in the search.
- "Category…" in the menu of a photo or folder gives it a name in a category. The search then finds it.
- The search now says "category" for words such as `person:` and `camera:`.
- Each group has its own color and emblem. They stay the same, and you can change them.
- A button at the bottom right, or the H key, shows the colors of groups instead of labels.
- A key button shows which color belongs to which group. Select a group there to see only its photos.
- "All groups…" in the menu, or F9, opens a list of your groups. You can search and change groups there.
- `color:` appears in the suggestions of the search. You can also write `colour:`.
- From far away, the name of a group is in the middle of its cloud.
- If the name of a group is out of sight, a line at the top shows it.
- Buttons for the view, such as the timeline, are now at the bottom right.
- A button at the bottom right, or the V key, changes between the cloud and a grid.
- The grid is as wide as the window, and you scroll it. Pinch, or use Ctrl and the wheel, to change the size.
- In the grid, each group starts on a new line below its name.
- In a window that is higher than wide, the buttons are in a column at the left.
- The column becomes faint in front of an open photo. Groups stay beside it.
- Phones in portrait mode also show the buttons for the slideshow, the map and quick sorting.
- SFace is now the default model for faces. Your library keeps the model that it uses now.
- Set each log with a switch and a list of levels.
- The settings have shorter names and descriptions.
- Videos play in the Android app. They do not open another app.
- The settings have a search. Open the settings and type.
- Android can look for new versions. A button in the settings downloads them.
- Select the Release, Beta or Alpha track for updates in the settings.
- Notices contain links to the photos that they describe.
- A search for several words finds photos that have one of the words, if no photo has all of them.
- "Add to group" shows the last used groups first.
- A folder in a new window opens as single photos. Use the left and right keys to move.
- Searches accept `&&`, `||`, `^^`, `!`, `has(...)` and brackets.
- `has:group:` finds all photos in groups and shows each group.
- Assign people to photos and groups from the menu. This helps the program find their faces.
- Put a photo into several groups at the same time.
- A button adds photos to the last used group, or removes them from it.
- Photo windows and slideshows have the same controls and menus.
- Shift+F4 goes back to the previous random photo.
- Turn the view with two fingers, or with Alt and the mouse. A compass shows the direction.
- The screen can stay on during long work, or at all times.

## Fixes
- In portrait mode, the search, the settings, the help and the menu button stay at the top.
- The notice about a new version has its Install button.
- Copies with another resolution or compression are now combined more often, such as photos of a clear sky.
- The program looks for copies one more time in libraries that it searched before.
- One Ctrl+Z is sufficient to undo the last group of a photo. Before, some steps did nothing.
- If a video ends immediately after you press play, the controls show that it ended.
- The figures of the library no longer go below the buttons at the bottom right.
- The menu of a photo no longer shortens its entries in a narrow window. "More…" shows the other entries.
- In a narrow window, quick sorting shows all five stars.
- In a narrow window, the shortcuts and the buttons for duplicates show their full text.
- The button for the map no longer disappears on phones, in portrait and landscape mode.
- In a narrow window or on a phone, the search has tabs for its suggestions and its filters.
- "Back up now" makes a backup also while an automatic backup is in progress.
- Two fingers must turn further before the view rotates. The compass is more transparent.
- Android can now download the models for faces, text and contents.
- Photos that arrive during a scan are now included in the search for faces, text and content.
- Two backups in the same second no longer replace each other.
