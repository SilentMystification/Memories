# Models that the program downloads

The one for faces is not part of the program and is only fetched if the user turns on the recognition of people and presses the button. The one for text is part of the program, because it is small; versions before 0.2.8 fetched it from here. See `crates/faces/models/README.md` for where those for faces come from.

- `sface-small.onnx`: SFace of the [OpenCV Zoo](https://github.com/opencv/opencv_zoo), **changed** (weights with 8 bits, by `crates/faces/tools/make_face_model.py`). Apache License 2.0, see `LICENSE-sface`.
- `text-small.bin`: PP-OCRv6 small of [PaddleOCR](https://github.com/PaddlePaddle/PaddleOCR), detection and recognition with its letters, **changed** (weights with 8 bits, and all in one file, by `crates/reading/tools/make_text_model.py`). Apache License 2.0, see `LICENSE-ppocr`.

Programs that are out there look for these files here, with this content. **Never change or remove them.** Another version gets another name.
