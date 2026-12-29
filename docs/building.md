# Building from scratch

From an empty machine to a running app. For daily work afterwards, see `development.md`.

Nothing has to be configured, and no keys are needed. The first build downloads the Rust version pinned in `rust-toolchain.toml` and the libraries pinned in `Cargo.lock`, so it needs the internet. SQLite is compiled from source, which is why a C compiler is needed.

## Which build
| For | Do this | Tests | Result |
|---|---|---|---|
| Trying a change on your computer | `cargo run --profile quick -p memories-app` | none | `target/quick/memories` |
| Errors with details, live shaders | `cargo run -p memories-app` | none | `target/debug/memories` |
| Measuring speed | `cargo run --release -p memories-app` | none | `target/release/memories` |
| Windows, built by GitHub | push to a branch `dev/...`, workflow "Dev build" | none | "Artifacts" of the run |
| All systems, built by GitHub | open a pull request | all, beside the builds | "Artifacts" of the run |
| A release | merge into `main` | all, before the release | GitHub release |

`cargo build` and `cargo run` never run tests; only `cargo test` does. The wait of ten minutes and more is that of a release on GitHub. The first `quick` build takes as long as any other, because it compiles all dependencies. After that an edit takes seconds, where `--release` optimizes everything together again. Measured times are in `development.md`, "Without waiting for the tests".

A fast build is no replacement for the checks below: run them before a pull request.

## Windows
Windows 10 or 11, 64 bit, with a graphics driver that supports Direct3D 12 or Vulkan. In PowerShell:

```powershell
winget install --id Git.Git -e
winget install --id Rustlang.Rustup -e
winget install --id Microsoft.VisualStudio.2022.BuildTools -e --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

The last one is the C++ compiler and the Windows SDK. Skip it if Visual Studio with "Desktop development with C++" is installed. Then open a **new** PowerShell, so that it finds the programs:

```powershell
git clone https://github.com/SilentMystification/Memories.git
cd Memories
cargo run --release -p memories-app
```

The program is `target\release\memories.exe`. It is one file and can be copied anywhere. It is not signed, so Windows warns when it was downloaded: "More info", then "Run anyway".

## With Docker
Builds the Windows and the Linux program on any computer with [Docker](https://docs.docker.com/get-docker/), without installing Rust or a compiler.

- **Windows:** start Docker Desktop, then double-click `packaging\docker\build.cmd`.
- **macOS and Linux:** `packaging/docker/build.sh`

The results are `dist/windows/memories.exe` and `dist/linux/memories`. The first time took 3 minutes on 4 cores; later builds compile only what has changed. Docker cannot build the macOS and iOS apps, because Apple's tools run only on a Mac. On computers with an ARM processor the Linux program is for ARM as well, which was not tried.

The Windows program is made with MinGW here, not with Microsoft's compiler as in CI. Behind a company proxy, see the comments in `packaging/docker/Dockerfile`.

## macOS
```
xcode-select --install
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
git clone https://github.com/SilentMystification/Memories.git
cd Memories
cargo run --release -p memories-app
```

CI builds and tests on Apple silicon. GitHub often has no free Mac, so a release appears without the builds for macOS and iOS, and they are added when they are ready. Intel Macs were never tried.

## Linux
Debian and Ubuntu; other systems have the same packages under similar names.

```
sudo apt install build-essential curl git libvulkan1 mesa-vulkan-drivers libxkbcommon-x11-0 xdg-desktop-portal
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
git clone https://github.com/SilentMystification/Memories.git
cd Memories
cargo run --release -p memories-app
```

NVIDIA cards need NVIDIA's own driver for Vulkan. The folder dialog comes from the desktop, through `xdg-desktop-portal` and the backend of your desktop. Folders can also be given on the command line.

## Android
Works on Linux and macOS. Needs a JDK (17 or newer), `zip`, and the Android SDK in `ANDROID_HOME` with these parts:

```
sdkmanager "platform-tools" "platforms;android-34" "build-tools;35.0.0" "ndk;27.2.12479018"
packaging/android/build.sh memories.apk
adb install memories.apk
```

Other versions work too; the script takes the newest. The build tools have to be 35 or newer. `packaging/android/try.sh memories.apk pictures` runs an app built for `x86_64` in an emulator, on Linux with KVM.

## iPhone and iPad
Needs a Mac with Xcode, opened once to accept its license.

```
packaging/ios/build.sh memories.ipa                       # for devices, not signed
packaging/ios/build.sh Memories.app simulator             # for the simulator
packaging/ios/try.sh Memories.app pictures                # runs that with test photos
```

Sign the `.ipa` with your own Apple account to install it, for example with Sideloadly.

## Check that it works
```
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
packaging/test.sh   # all tests; `cargo test` does the same, but slower
```

CI runs the same (`.github/workflows/ci.yml`). Tests that need a GPU skip if there is none.

Then try the app with photos made for the purpose. In PowerShell, write `$env:TEMP\photos` instead of `/tmp/photos`, and so on.

```
cargo run --release -p memories-testkit --example make_library -- /tmp/photos 1500
cargo run --release -p memories-app -- --data-dir /tmp/library /tmp/photos
```

## Without building
Every merge into `main` publishes a release for all systems, named "Memories v0.2.3" and so on. The first number is 0 while the program is a beta, and 1 will be the first real release. The second is changed by hand in `Cargo.toml` when there is much that is new. The third counts the releases since then, and GitHub makes it. The format of the catalog has a number of its own, in the settings and in the notes of each release: a program upgrades catalogs with an older one, but cannot open newer ones. The settings show the number. A build of your own says where it stands: `0.2.6+25 (da71219)` is 25 commits after release 0.2.6, and the last of them is `da71219`. It is made by `crates/app/build.rs` from the tags; `git fetch --tags` gets those of newer releases. Runs of pull requests and of "Dev build" keep their builds at the bottom of the page, under "Artifacts".

## Where the app keeps its data
| System | Folder |
|---|---|
| Windows | `%LOCALAPPDATA%\Memories` |
| macOS | `~/Library/Application Support/Memories` |
| Linux | `~/.local/share/memories` |

The user can choose another folder in the first setup or in the settings; then `library.txt` in this one says where it is. It holds the catalog, the thumbnails and `log.txt`. To start over, quit the app and delete the folder. Photos are never in it and are never changed, but **groups, tags, stars and colors exist only there**.

## How long it takes
Cargo compiles on all processors by itself, and nothing has to be set. On 4 cores a complete release build took under 2 minutes; its longest step, the final optimization, kept 3.6 of them busy. Another build of 105 s kept 3.8 of 4 busy on average, and fewer than four jobs ran for only 4 s, at the end. The one part that cannot be divided is SQLite, a single C file of about 60 s, and the rest is compiled beside it. `cargo build --release -p memories-app --timings` writes a chart of what waited for what. To leave room for other programs, use `cargo build -j 4`.

## The table of places
`crates/places/data/places.bin` is part of the repository, so nothing has to be done to build. To make it from newer data, unpack `cities1000.zip` and put it into one folder with `admin1CodesASCII.txt` and `countryInfo.txt`, all from https://download.geonames.org/export/dump/:

```
cargo run --release -p memories-places --example make_table -- FOLDER crates/places/data/places.bin
```

The present table was made where that server could not be reached. `crates/places/tools/from_packages.py` made the three files from packages that carry data of GeoNames: `geonamescache` 3.0.2 (PyPI), `cities.json` 1.1.67 and `all-the-cities` 3.1.0 (npm).

## The map
`crates/places/data/map.bin` is part of the repository too. To make it anew, with Node.js:

```
npm install world-atlas@2.0.2 earcut@3.3.0 all-the-cities@3.1.0
node crates/places/tools/cities.cjs node_modules/all-the-cities > cities.jsonl
node crates/places/tools/make_map.mjs node_modules/world-atlas node_modules/earcut cities.jsonl crates/places/data/map.bin
```

Coasts and borders are from Natural Earth 4.1 (public domain), cities from GeoNames (CC BY 4.0). The map names both.

## The table of lenses
`crates/lenses/data/lenses.bin` comes from the database of Lensfun, as it is in the package `lensfunpy` 1.18.0. To make it anew, with Python:

```
pip download --no-deps lensfunpy && unzip lensfunpy-*.whl -d lensfun
python3 crates/lenses/tools/make_lenses.py lensfun/lensfunpy/db_files crates/lenses/data/lenses.bin
```

## If something goes wrong
- **The app does not start:** on Windows it shows the reason. On every computer, `log.txt` in the folder of the library has the reason for a crash. Start with `--log-file debug` for more; see "The log" in `docs/development.md`. The one before is kept as `log-before.txt`.
- **Wrong picture or crash in the graphics driver:** update the driver, then try the other interface: `WGPU_BACKEND=vulkan` or `WGPU_BACKEND=dx12`. In PowerShell: `$env:WGPU_BACKEND = "vulkan"`.
- **`link.exe` not found on Windows:** the C++ build tools are missing, or the terminal is older than their installation.
- **Another Rust version is used:** run `cargo` inside the repository, and not from a Rust that was installed without `rustup`.

## First test on a real GPU
Nothing of this was ever checked on real hardware. In this order:

1. Start the release build and add a small folder of real photos, also with RAW and HEIC files.
2. Start with `--log-file info` and look at `log.txt`: the line starting with `window` names the GPU.
3. Zoom, drag and flick with mouse and touchscreen. Right click and long press must open the same menu.
4. Open a photo in a new window and zoom to its pixels. Open a second window on a screen with another scale.
5. Measure on your own files, and send the output along with `log.txt`:

```powershell
cargo run --release -p memories-codec --example gpu_speed -- (Get-ChildItem D:\Photos -Recurse -Filter *.jpg | Select-Object -First 100).FullName
cargo run --release -p memories-testkit --example disk_speed -- D:\Photos
```

`disk_speed` writes one large file into that folder and deletes it at the end. Any folder on the same drive will do.

`handoff.md` lists everything that is unverified or missing.
