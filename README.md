# Memories
Memories is a high performance photo viewer meant to quickly and easily see your entire collection at a glance and focus in trivially

It draws everything on the GPU, is written in Rust, and runs on Windows, macOS and Linux. Android and iOS builds are experimental. It changes your files only after you confirm it, and never sends anything about your photos.

```
git clone https://github.com/SilentMystification/Memories.git
cd Memories
cargo run --release -p memories-app
```

This needs [Rust](https://rustup.rs) and a C compiler. [docs/building.md](docs/building.md) explains every step on each system, starting from an empty machine.

| Document | About |
|---|---|
| [docs/building.md](docs/building.md) | Installing the tools, building, first test, what to do if it fails |
| [docs/development.md](docs/development.md) | Daily work, measurements, controls |
| [docs/architecture.md](docs/architecture.md) | How the parts fit together, and why |
| [docs/terms.md](docs/terms.md) | The words that we use, and what they mean |
| [docs/shelf.md](docs/shelf.md) | Ideas that wait, and what is agreed next |
| [docs/handoff.md](docs/handoff.md) | What is done, what is not verified, open questions |
| [CLAUDE.md](CLAUDE.md) | Rules for everyone who changes the code, people and agents |

MIT license. Names of places come from [GeoNames](https://www.geonames.org), licensed under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). What is known about lenses (`crates/lenses/data`) comes from [Lensfun](https://lensfun.github.io), licensed under [CC BY-SA 3.0](https://creativecommons.org/licenses/by-sa/3.0/). The models for faces come from the [OpenCV Zoo](https://github.com/opencv/opencv_zoo): YuNet (MIT) and SFace (Apache 2.0). [AuraFace](https://huggingface.co/fal/AuraFace-v1) (Apache 2.0), which can be chosen instead, comes from fal. The model that reads text is PP-OCRv6 of [PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR) (Apache 2.0).
