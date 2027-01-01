# Terms

One word for one thing. Use these words on the screen, in documents, in issues and in requests.
The third column gives the word in the code, where it is different.

## Photos

| Term | Meaning | In the code |
|---|---|---|
| **Photo** | One picture or video, as you see it. It can have more than one file. | `PhotoId` |
| **File** | One file on a disk. | |
| **Duplicate** | A second file with the same picture. | `copies` |
| **Burst** | Photos taken quickly one after the other. One of them stands for all. | `bursts` |
| **Stop** | Photos of a trip that were taken one after the other around one place. | `Stop` |
| **Live Photo** | A photo of a phone and the short video that it made with it. | `live` |
| **Camera** | The camera or phone that took a photo. The search also accepts `device:`. | `Criterion::Device` |
| **Folder** | A folder on a disk. | `source`, `folder` |
| **Library** | All photos that the program knows, and all that you said about them. | `catalog` |
| **Import** | One time that photos came into the library. | |

## What you say about photos

| Term | Meaning | In the code |
|---|---|---|
| **Group** | A set of photos that you make and name. Other programs call this an **album** or a **collection**. A photo can be in many groups, and a group can be in a group. | a value of `fields::GROUP` |
| **Trip** | A group with a period of time, places, and clocks of cameras. | `trip` of a value |
| **Tag** | A word that describes a photo, such as `beach`. Other programs call this a **keyword**. | `KEYWORDS` |
| **Category** | The word before the colon in a search, such as `person:` or `camera:`. You can make your own. Do not say *filter*. | `field`, `filter` |
| **Value** | What a category says about one photo, such as `anna` in `person:anna`. | `value` |
| **Label** | One of the colors that you give to a photo, as in Lightroom. | `color` |
| **Stars**, **flag** | How good a photo is; picked or rejected. | `rating`, `flag` |
| **Emblem** | The small sign of a group. | |
| **Search** | Words and categories that select photos. A **saved search** always shows what fits now. Other programs call this a **smart album**. | |

## How the library looks

| Term | Meaning | In the code |
|---|---|---|
| **View** | One of the three ways to arrange photos: cloud, grid or calendar. | `Layout`, `Shape` |
| **Cloud** | Photos in circles. Circles can be in circles. | |
| **Grid** | Photos in rows, from top to bottom. | `Preferences::grid` |
| **Calendar** | Photos in cells for dates. | `Preferences::calendar` |
| **Period** | What one part of the calendar shows: a year, a month, a week or a day. | `Period` |
| **Cell** | One date in the calendar. | `Cell` |
| **Grouping** | The rule that divides the photos, such as "by camera, then by day". | `criteria` |
| **Set** | The photos that a grouping puts together, such as one day or one camera. The program makes it, and it changes with the grouping. | `Group` in `cluster` |
| **Timeline** | The bar at the bottom with a column for each month. | |

## Parts of the window

| Term | Meaning | In the code |
|---|---|---|
| **Page** | Covers the whole window, such as all groups or all trips. | `frame::Page` |
| **Card** | Is in front of the view, such as a question or a list to select from. | `frame::Card` |
| **Side panel** | Comes from an edge of the window, such as the settings. | `frame::SidePanel` |
| **Menu** | The list that a right click or a long press opens. | `Menu` |
| **Notification** | A short message from the program, below the bell. | `notices` |

## Old words

Do not use these in new text: *node* and *cluster* (say **photo** and **set**), *photo cloud* (say
**cloud**), *album* and *collection* (say **group**), *keyword* (say **tag**), *filter* (say **category**), *device* (say **camera**; a device is only the
computer or phone that Memories is on, or a disk or card that you connect), *notice* (say
**notification**), and *folder* for a set. The search still accepts `keyword:` and `device:`.
