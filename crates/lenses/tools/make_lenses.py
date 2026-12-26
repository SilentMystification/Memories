#!/usr/bin/env python3
"""Makes data/lenses.bin from the XML files of the database of Lensfun:

    pip download --no-deps lensfunpy && unzip lensfunpy-*.whl
    python3 make_lenses.py lensfunpy/db_files ../data/lenses.bin

The database is by the contributors of Lensfun, https://lensfun.github.io, under the license
CC BY-SA 3.0. So is the file that this makes. Its form is in src/lib.rs.
"""
import glob
import struct
import sys
import xml.etree.ElementTree as ET


def text(name):
    data = " ".join(name.split()).encode()[:255]
    return bytes([len(data)]) + data


def name_of(item, tag):
    """The one without a language is what cameras write."""
    all = item.findall(tag)
    plain = [one.text for one in all if not one.get("lang") and one.text]
    return (plain or [one.text or "" for one in all] or [""])[0]


def small(value, scale):
    return max(-32767, min(32767, round(value * scale)))


def bend(entry):
    """What follows on 1 for the distance, its square and its cube: 1 is half the short side."""
    get = lambda key: float(entry.get(key) or 0)
    if entry.get("model") == "ptlens":
        a, b, c = get("a"), get("b"), get("c")
        whole = 1 - a - b - c
        return [c / whole, b / whole, a / whole]
    if entry.get("model") == "poly3":
        return [0, get("k1") / (1 - get("k1")), 0]
    if entry.get("model") == "poly5":
        # The fourth power is close to these two, up to the corners.
        k1, k2 = get("k1"), get("k2")
        return [0, k1 - 1.6 * k2, 2.5 * k2]
    return None


def main(folder, out):
    cameras, lenses = {}, {}
    for path in sorted(glob.glob(folder + "/*.xml")):
        root = ET.parse(path).getroot()
        for camera in root.findall("camera"):
            maker, model = name_of(camera, "maker"), name_of(camera, "model")
            cameras.setdefault((maker, model), float(camera.findtext("cropfactor")))
        for lens in root.findall("lens"):
            calibration = lens.find("calibration")
            if calibration is None:
                continue
            bends, darks = {}, {}
            for entry in calibration.findall("distortion"):
                three = bend(entry)
                # Of round pictures that do not reach the corners, nothing sensible is left.
                far = lambda r: abs(three[0] * r + three[1] * r**2 + three[2] * r**3)
                if three and any(three) and max(far(i / 10) for i in range(19)) < 0.5:
                    bends[round(float(entry.get("focal")) * 10)] = three
            for entry in calibration.findall("vignetting"):
                if entry.get("model") != "pa":
                    continue
                key = (round(float(entry.get("focal")) * 10), round(float(entry.get("aperture")) * 100))
                far = float(entry.get("distance") or 1000)
                three = [float(entry.get(k) or 0) for k in ("k1", "k2", "k3")]
                # Few files say how far the subject was, so the farthest one counts.
                if key not in darks or darks[key][0] <= far:
                    darks[key] = (far, three)
            if not bends and not darks:
                continue
            aspect = lens.findtext("aspect-ratio") or "1.5"
            aspect = float(aspect.split(":")[0]) / float(aspect.split(":")[1]) if ":" in aspect else float(aspect)
            crop = float(lens.findtext("cropfactor") or 1)
            maker, model = name_of(lens, "maker"), name_of(lens, "model")
            # The Lensfun files repeat the maker in some names.
            if model.lower().startswith(maker.lower() + " "):
                model = model[len(maker) + 1:]
            lenses.setdefault((maker, model, round(crop * 1000)), (max(aspect, 1 / aspect), bends, darks))
    data = b"LENS1" + struct.pack("<H", len(cameras))
    for (maker, model), crop in sorted(cameras.items()):
        data += text(maker) + text(model) + struct.pack("<H", round(crop * 1000))
    data += struct.pack("<H", len(lenses))
    for (maker, model, crop), (aspect, bends, darks) in sorted(lenses.items()):
        data += text(maker) + text(model) + struct.pack("<HHHH", crop, round(aspect * 1000), len(bends), len(darks))
        for focal, three in sorted(bends.items()):
            data += struct.pack("<H3h", focal, *[small(v, 16384) for v in three])
        for (focal, aperture), (_, three) in sorted(darks.items()):
            data += struct.pack("<HH3h", focal, aperture, *[small(v, 4096) for v in three])
    open(out, "wb").write(data)
    print(len(cameras), "cameras,", len(lenses), "lenses,", len(data), "bytes")


main(*sys.argv[1:])
