# Qwen4's vision tower: the test image, its recording from llama.cpp, and the same arithmetic in f64 (tests/qwen4_vision.rs,
# plans/archive/Qwen4-Local.md, Vision).
#   qwen4_vision.py images <dir>          synthetic screens of several sizes, as <name>.png and <name>.rgb (needs Pillow)
#   qwen4_vision.py pack <rec dir>        testdata/qwen4/vision_small.safetensors from a recording of `small` on the CPU
#                                         (TENSORS below, by qwen4_vision.cpp)
#   qwen4_vision.py exact <rec dir> <mmproj-F32.gguf> <rows> <cols>   exact_<part>.f32 beside a recording, from the
#                                         published model's arithmetic in f64, and how far the recording is from it
# CC0 1.0 Universal (see LICENSE.md).
import json
import math
import os
import struct
import sys

import numpy as np

TESTDATA = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "qwen4")
SIZES = {"small": (200, 136), "vga": (640, 480), "wxga": (1280, 800), "hd": (1920, 1080), "max": (2560, 1440),
         "uhd": (3840, 2160), "tall": (300, 2000)}
TENSORS = {"patch": "patch_bias", "positioned": "inp_pos_emb", "post_norm": "norm_b-27",
           **{f"block.{i}": f"layer_out-{i}" for i in (0, 1, 8, 13, 20, 26)}}
ROWS = [0, 37, 95]


def images(out):
    from PIL import Image, ImageDraw, ImageFont
    for name, (w, h) in SIZES.items():
        y, x = np.mgrid[0:h, 0:w]
        back = np.stack([235 - x * 30 // w, 240 - y * 25 // h, 250 - (x + y) * 20 // (w + h)], -1).astype(np.uint8)
        im = Image.fromarray(back)
        d, r, s = ImageDraw.Draw(im), np.random.RandomState(w), max(9, h // 34)
        font = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", s)
        d.rectangle([0, 0, w, s * 2], fill=(40, 60, 110))
        d.text((s, s // 2), "Order 100245   Ship  Cancel  Save", font=font, fill=(255, 255, 255))
        for i in range(3, h // (s * 2)):
            at, left = i * s * 2, w * 2 // 3
            text = f"Item {i:03d}  qty {r.randint(1, 99)}  $ {r.randint(100, 99999) / 100:.2f}"
            d.text((s, at), text, font=font, fill=(20, 20, 30))
            color = tuple(int(v) for v in r.randint(40, 220, 3))
            d.rectangle([left, at, left + int(r.randint(5, w // 3 - 4)), at + s + s // 2], fill=color)
        im.save(f"{out}/{name}.png", optimize=True)
        with open(f"{out}/{name}.rgb", "wb") as f:
            f.write(im.tobytes())


def places(rows, cols):
    """The row and column of each patch, in the order of the tokens."""
    return [(r * 2 + i // 2, c * 2 + i % 2) for r in range(rows) for c in range(cols) for i in range(4)]


def patches(rec, rows, cols):
    px = np.fromfile(f"{rec}/inp_raw.f32", np.float32).reshape(3, rows * 32, cols * 32)
    return np.stack([px[:, y * 16:y * 16 + 16, x * 16:x * 16 + 16].ravel() for y, x in places(rows, cols)])


def pack(rec):
    parts = {k: np.fromfile(f"{rec}/{v}.f32", np.float32).reshape(96, 1152)[ROWS] for k, v in TENSORS.items()}
    parts["pixels"] = patches(rec, 4, 6)[ROWS]
    parts["output"] = np.fromfile(f"{rec}/output.f32", np.float32).reshape(24, 2048)
    head = {"__metadata__": {"from": "llama.cpp 08c00f2 tools/mtmd on the CPU, unsloth's mmproj-F32.gguf",
                             "rows": "0, 37 and 95 of the 96 patches; the output whole"}}
    body = b""
    for name, a in parts.items():
        data = a.astype("<f4").tobytes()
        head[name] = {"dtype": "F32", "shape": list(a.shape), "data_offsets": [len(body), len(body) + len(data)]}
        body += data
    text = json.dumps(head).encode()
    text += b" " * (-len(text) % 8)
    with open(f"{TESTDATA}/vision_small.safetensors", "wb") as f:
        f.write(struct.pack("<Q", len(text)) + text + body)


def gguf(path):
    """A reader of a GGUF's f32 tensors, as f64."""
    f, formats = open(path, "rb"), {0: "B", 1: "b", 2: "H", 3: "h", 4: "I", 5: "i", 6: "f", 7: "?", 10: "Q", 11: "q",
                                    12: "d"}

    def number(fmt):
        return struct.unpack("<" + fmt, f.read(struct.calcsize("<" + fmt)))[0]

    def text():
        return f.read(number("Q")).decode()

    def value(kind):
        if kind == 8:
            return text()
        if kind == 9:
            of, n = number("I"), number("Q")
            return [value(of) for _ in range(n)]
        return number(formats[kind])

    f.read(8)
    tensors, keys, infos = number("Q"), number("Q"), {}
    for _ in range(keys):
        text(), value(number("I"))
    for _ in range(tensors):
        name, dims = text(), [number("Q") for _ in range(number("I"))]
        assert number("I") == 0, f"{name} is not f32"
        infos[name] = (dims[::-1], number("Q"))
    start, data = (f.tell() + 31) // 32 * 32, np.memmap(path, np.uint8, "r")

    def tensor(name):
        dims, at = infos[name]
        raw = data[start + at:start + at + 4 * int(np.prod(dims))]
        return np.frombuffer(raw, np.float32).astype(np.float64).reshape(dims)

    return tensor


def exact(rec, path, rows, cols):
    w = gguf(path)

    def keep(part, x, recorded):
        x.astype(np.float32).tofile(f"{rec}/exact_{part}.f32")
        if os.path.exists(f"{rec}/{recorded}.f32"):
            r = np.fromfile(f"{rec}/{recorded}.f32", np.float32).astype(np.float64).reshape(x.shape)
            cosine = (x * r).sum(-1) / np.sqrt((x * x).sum(-1) * (r * r).sum(-1))
            print(f"{part:10} recorded: largest difference {abs(x - r).max():.2e} of {abs(r).max():.1f}, relative "
                  f"{np.sqrt(((x - r) ** 2).sum() / (r * r).sum()):.1e}, least cosine {cosine.min():.7f}")

    def norm(x, name):
        return (x - x.mean(-1, keepdims=True)) / np.sqrt(x.var(-1, keepdims=True) + 1e-6) * w(name + ".weight") \
            + w(name + ".bias")

    def linear(x, name):
        return x @ w(name + ".weight").T + w(name + ".bias")

    def gelu_tanh(x):
        return 0.5 * x * (1 + np.tanh(math.sqrt(2 / math.pi) * (x + 0.044715 * x ** 3)))

    def gelu(x):
        return 0.5 * x * (1 + np.vectorize(math.erf)(x / math.sqrt(2)))

    at = places(rows, cols)
    kernels = (w("v.patch_embd.weight") + w("v.patch_embd.weight.1")).reshape(1152, -1)
    x = patches(rec, rows, cols).astype(np.float64) @ kernels.T + w("v.patch_embd.bias")
    keep("patch", x, TENSORS["patch"])
    table, positions = w("v.position_embd.weight").reshape(48, 48, -1), []
    for row, col in at:
        a, b = row * 47 / (rows * 2 - 1), col * 47 / (cols * 2 - 1)
        i, j = min(int(a), 46), min(int(b), 46)
        a, b = a - i, b - j
        positions.append((1 - a) * ((1 - b) * table[i, j] + b * table[i, j + 1])
                         + a * ((1 - b) * table[i + 1, j] + b * table[i + 1, j + 1]))
    x = x + np.stack(positions)
    keep("positioned", x, TENSORS["positioned"])
    inverse = 1e4 ** (-np.arange(18) / 18)
    angles = np.stack([np.concatenate([row * inverse, col * inverse]) for row, col in at])
    cos, sin, n = np.cos(angles), np.sin(angles), len(at)

    def rotated(t):
        a, b = t[..., :36], t[..., 36:]
        return np.concatenate([a * cos - b * sin, b * cos + a * sin], -1)

    for i in range(27):
        b = f"v.blk.{i}."
        q, k, v = linear(norm(x, b + "ln1"), b + "attn_qkv").reshape(n, 3, 16, 72).transpose(1, 2, 0, 3)
        s = rotated(q) @ rotated(k).transpose(0, 2, 1) / math.sqrt(72)
        s = np.exp(s - s.max(-1, keepdims=True))
        s /= s.sum(-1, keepdims=True)
        x = x + linear((s @ v).transpose(1, 0, 2).reshape(n, -1), b + "attn_out")
        x = x + linear(gelu_tanh(linear(norm(x, b + "ln2"), b + "ffn_up")), b + "ffn_down")
        if f"block.{i}" in TENSORS:
            keep(f"block.{i}", x, f"layer_out-{i}")
    x = norm(x, "v.post_ln")
    keep("post_norm", x, TENSORS["post_norm"])
    x = linear(x.reshape(n // 4, -1), "mm.0")
    print("with llama.cpp's GELU in the merger, ", end="")
    keep("output_tanh", linear(gelu_tanh(x), "mm.2"), "output")
    keep("output", linear(gelu(x), "mm.2"), "output")


if __name__ == "__main__":
    what, args = sys.argv[1], sys.argv[2:]
    if what == "exact":
        exact(args[0], args[1], int(args[2]), int(args[3]))
    else:
        {"images": images, "pack": pack}[what](*args)
