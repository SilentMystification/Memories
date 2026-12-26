# Models that the program downloads

They are not part of the program and are only fetched if the user turns on the recognition of people. See `crates/faces/models/README.md` for where they come from.

- `sface-small.onnx`: SFace of the [OpenCV Zoo](https://github.com/opencv/opencv_zoo), **changed** (weights with 8 bits, by `crates/faces/tools/make_face_model.py`). Apache License 2.0, see `LICENSE-sface`.

Programs that are out there look for this file here, with this content. **Never change or remove it.** Another version gets another name.
