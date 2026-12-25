Memories is a high performance photo viewer. It shoudl be able to easily handle an arbitrary amount of pictures exceeding 10k, 100k or 1m photos in a library.

The goal is to utilize modern hardware like high performance CPUs, GPUs and NVME storage to be snappy and show tons of photos very quickly. Things should be cached in ram accordingly but we should aim to not have a uber massive memory footprint. 10s of GB of RAM is probably the reasonable upper limit but we should give a slider to configure how much max to use.

It should be written in a platform agnostic way in something like C or Rust for performance. Our initial support should be Windows, macOS and Linux but this should theoretically be portable to anything. 

It should utilize modern hardware features like GPU rendering and offloading compute to GPUs wherever possible. 
* If a system has multiple graphics cards like a modern gaming laptop it should be able to utilize both
* We should support CUDA, OpenCL, Metal or whatever other modern GPU programing languages are availble that I may have missed.
* We should be able to support offloading tasks to NVidia AMD and Intel GPUs (perhaps some high level API to simplify the interaction with these 3 different things?)
* Intense work should be submitted to a central job queue that can parallelize and prioritize things arbitrarily 
* Multithreading is the name of the game. The UI should always be responsive.

Terminology I will be using to describe things:
* Node - typically a photo but with how things can be nested, technically a node could be multiple things
* Cluster - a group of nodes
* Photo Cloud - a cluster of photos that is organized by some criteria
* Group - Similar to a photo cloud, might actually be the same thing, to be consolidated at a later point potentially

The primary data structure to organize most photo data will be a node / graph system:
* Each node is a photo with connections to other nodes based on various CRITERIA like
    * Device it was shot on
    * Time it was shot
    * Date it was shot
    * Camera settings
    * other metadata to be captured in the future
* Nodes can be arbitrarily CLUSTERED based on that criteria and CLUSTERS can be nested
    * ie we should be able to do something like a top level device CLUSTER and an internal date CLUSTERING GROUPS by day
    * ie we should be able to do something like CLUSTERING by day and then seeing which devices were used to take those pictures 

Some important features:
* It will not always be immediately apparent what device a photo comes from, we should have mechanisms to try to figure this out. For example, 
* Some cameras shoot both RAW and JPEG. We should intelligently combine this
* Thumbnail generation and decoding needs to be fast and should probably be done on the GPU

Some important design decisions:
* Hardware hops should be minimized. Sometimes multiple systems need to interact but we should strictly avoid design decisions that involve multiple hops back and forth. 
* Large jobs should be batched and multithreaded. Parellization is the name of the game
* We need to support modern development paradigms. Good unit / integration testing is a must to ensure code quality and prevent regressions.
* CICD is a goal for the repo, it should be building and outputting releases on Github
* Our build pipeline should be fast and efficient, we should not be spending massive amounts of Time
* This repo will be built almost entirely by AI, sometimes in parallel by multiple agents. Work needs to be properly divided and sectioned off, however we should not reinvent the wheel with any git actions for managing parallel workstreams.
* The UI should always be quick and responsive regardless of what background work is happening. Ensure the UI is NEVER blocked by anything.
* Think of limitations of hardware when designing high level architecture. Something like NVME storage has high sequential read speeds and this should be leveraged to get throughput in the GB/s. Avoid small reads /writes where possible.
* The UI should be self written, IDK if i want to depend on someone else's libraries for this. 
* The UI should be entirely GPU rendered with minimal draws being done by the CPU.
* The UI should be as composable as possible, reusing components wherever possible. 
* Perhaps this program is implemented as a high performance API to make it portable. Althoguh if this gets in the way of achieving the performance targets I want then maybe not.
* The UI should have some FS watchers to see if new files appeared. We should also have a manual scan button to rescan our folder.
* We should aim to have minimal to no UI assets. Prebaked textures are explicitly not allowed for anything other than the app icon. (let me know where this may not be possible) 
    * The reason for this is so we dont have to bundle these things plus this will help with supporting arbitrary resolutions. All icons shuld be vectors and generated here if possible.

The UI as I currently envision it:
It will be node / graph oriented, showing photos CLUSTERED by whatever criteria are set in something like a photo cloud (a group of photos all visible and scattered in a defined area)
The background should be something like a radial gradient of 2 colors. Help me do some color theory to think of some good combos, but I can imagine the following:
    * white outside grey inside
    * dark blue outside dark purple inside
    * dark red outside dark purple inside

What the UI needs:
* Main display window
* ability to either import or select a root photo folder
* ability to pop out a seperate window for any number of photos (right click > Open in New Window)


High level architectural overview I'm currently imagining (please push back if you see problems)
* Windowing system to display everything
* High speed photo ingestor
* High speed photo processor
* ThumbnailDB

The initial test should be us loading the window, importing a folder or selecting an existing folder for import. The internal folder structure can help us figure out connections but doesnt actually matter, the photo metadata and what we create in our internal DBs is what will be used to show the shape of data. We should be able to import multiple folders and have a

Let's also create a settings menu where we can set and view setting. I'm thinking it shoudl be something like a slide out from the right side after clicking a gear in the top right corner

as of now, this application should only be able to read data outside of its own internal data stores (no modifications of photos or deleting currently allowed. This WILL be lifted in the future.)


What open questions do you have for me?