"""Makes sface_small.onnx, which the program downloads, from the model of the OpenCV Zoo.

The weights are stored with 8 bits, each filter with a scale of its own, and expanded
when the model is loaded. So it is a fourth of the size, and as fast as before.

    pip install onnx
    python make_face_model.py face_recognition_sface_2021dec.onnx sface_small.onnx
"""

import sys

import numpy as np
import onnx
from onnx import helper, numpy_helper

model = onnx.load(sys.argv[1])
graph = model.graph
weights = {weight.name for weight in graph.initializer}
inputs = [value for value in graph.input if value.name not in weights]

nodes, renamed = [], {}
for node in graph.node:
    if node.op_type == "Dropout":  # Only for training.
        renamed[node.output[0]] = renamed.get(node.input[0], node.input[0])
        continue
    for i, name in enumerate(node.input):
        node.input[i] = renamed.get(name, name)
    nodes.append(node)

stored, expand = [], []
for weight in graph.initializer:
    values = numpy_helper.to_array(weight)
    if values.dtype != np.float32 or values.size <= 2000 or values.ndim < 2:
        stored.append(weight)
        continue
    scale = np.abs(values).reshape(len(values), -1).max(1) / 127
    scale[scale == 0] = 1
    each = scale.reshape(-1, *[1] * (values.ndim - 1))
    small = np.clip(np.round(values / each), -127, 127).astype(np.int8)
    names = [weight.name + end for end in ("_q", "_s", "_z")]
    zero = np.zeros(len(scale), np.int8)
    parts = (small, scale.astype(np.float32), zero)
    stored += [numpy_helper.from_array(part, name) for part, name in zip(parts, names)]
    expand.append(helper.make_node("DequantizeLinear", names, [weight.name], axis=0))

small = helper.make_graph(expand + nodes, graph.name, inputs, list(graph.output), stored)
small = helper.make_model(small, opset_imports=[helper.make_opsetid("", 13)])
small.ir_version = 8
onnx.save(small, sys.argv[2])
