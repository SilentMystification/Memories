# Models for faces

`yunet.onnx` is part of the program. SFace is too large for that and is downloaded by the user from inside the program, if the user wants faces to be recognized. Both come from the [OpenCV Zoo](https://github.com/opencv/opencv_zoo). They run on the computer of the user and send nothing anywhere.

| File | What it is | License | SHA-256 of the original |
|---|---|---|---|
| `yunet.onnx` | YuNet (`face_detection_yunet_2023mar.onnx`), unchanged. Finds faces | MIT, `LICENSE-yunet` | `8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4` |
| `sface_small.onnx` | SFace (`face_recognition_sface_2021dec.onnx`), **changed**: its weights are stored with 8 bits instead of 32, and the step that is only for training is gone, by `tools/make_face_model.py`. It is in the folder `models` of the repository, with the SHA-256 `be61b4b78fd3afc0c9045d21ae2fb674012e08b096a32f6628256ebd0ac28552`. Tells faces apart | Apache 2.0 | `0ba9fbfa01b5270c96627c4ef784da859931e02f04419c829e83484087c34e79` |

The version with 8 bits from the OpenCV Zoo is not used: it needs an operation that no library in Rust has, is slower, and differs more from the original. For one face, the numbers of that one had a likeness of 0.9585 with those of the original, and ours 0.9995. Nobody has compared them with many people yet.
