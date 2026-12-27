# Models that the program downloads

They are not part of the program and are only fetched if the user turns on the recognition of people, or the reading of text, and presses the button. See `crates/faces/models/README.md` for where those for faces come from.

- `sface-small.onnx`: SFace of the [OpenCV Zoo](https://github.com/opencv/opencv_zoo), **changed** (weights with 8 bits, by `crates/faces/tools/make_face_model.py`). Apache License 2.0, see `LICENSE-sface`.
- `text-small.bin`: PP-OCRv6 small of [PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR), detection and recognition with its letters, **changed** (weights with 8 bits, and all in one file, by `crates/reading/tools/make_text_model.py`). Apache License 2.0, see `LICENSE-ppocr`.

Programs that are out there look for these files here, with this content. **Never change or remove them.** Another version gets another name.
