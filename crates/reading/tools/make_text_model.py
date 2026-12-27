"""Makes text-small.bin, which the program downloads, from two models of PP-OCRv6 as RapidOCR
publishes them (`PP-OCRv6_det_small.onnx` and `PP-OCRv6_rec_small.onnx`).

Weights are stored with 8 bits, each filter with a scale of its own, and expanded when the
model is loaded. The file has `READ1`, then three lengths of four bytes (the lower byte first)
and what they are of: the model that finds lines, the one that reads them, and its letters,
one in each line of a text.

    pip install onnx
    python make_text_model.py det.onnx rec.onnx text-small.bin
"""

import struct
import sys

import numpy as np
import onnx
from onnx import helper, numpy_helper, version_converter


def smaller(path):
    model = onnx.load(path)
    # Scales for each filter came with this version.
    model = version_converter.convert_version(model, 13)
    letters = [p.value for p in model.metadata_props if p.key == "character"]
    graph = model.graph
    used = {}
    for node in graph.node:
        for place, name in enumerate(node.input):
            used.setdefault(name, []).append((node.op_type, place))
    names = {weight.name for weight in graph.initializer}
    inputs = [value for value in graph.input if value.name not in names]
    stored, expand = [], []
    weights = list(graph.initializer)
    # Exports from Paddle keep weights in nodes of their own.
    nodes = []
    for node in graph.node:
        if node.op_type == "Constant" and node.attribute[0].name == "value":
            tensor = node.attribute[0].t
            tensor.name = node.output[0]
            weights.append(tensor)
        else:
            nodes.append(node)
    for weight in weights:
        values = numpy_helper.to_array(weight)
        if values.dtype != np.float32 or values.size <= 2000 or values.ndim < 2:
            stored.append(weight)
            continue
        # One scale for each output: the second side of what is multiplied, else the first.
        axis = 1 if all(use == ("MatMul", 1) for use in used[weight.name]) else 0
        others = tuple(i for i in range(values.ndim) if i != axis)
        scale = np.abs(values).max(others) / 127
        scale[scale == 0] = 1
        shape = [1] * values.ndim
        shape[axis] = -1
        small = np.clip(np.round(values / scale.reshape(shape)), -127, 127).astype(np.int8)
        ends = [weight.name + end for end in ("_q", "_s", "_z")]
        parts = (small, scale.astype(np.float32), np.zeros(len(scale), np.int8))
        stored += [numpy_helper.from_array(part, name) for part, name in zip(parts, ends)]
        expand.append(helper.make_node("DequantizeLinear", ends, [weight.name], axis=axis))
    small = helper.make_graph(expand + nodes, "text", inputs, list(graph.output), stored)
    small = helper.make_model(small, opset_imports=[helper.make_opsetid("", 13)])
    small.ir_version = 8
    onnx.checker.check_model(small)
    return small.SerializeToString(), letters


find, _ = smaller(sys.argv[1])
read, letters = smaller(sys.argv[2])
letters = "\n".join(letters[0].splitlines()).encode()
with open(sys.argv[3], "wb") as out:
    out.write(b"READ1" + struct.pack("<3I", len(find), len(read), len(letters)))
    out.write(find + read + letters)
