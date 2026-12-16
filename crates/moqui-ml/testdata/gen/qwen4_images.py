# The recording of llama.cpp that tests/qwen4_images.rs checks the decoder against (testdata/qwen4/image_small.*): a
# 320 by 224 picture of three lines and a question on it, through qwen4_images.cpp.
# Run, with numpy and Pillow, on a machine with the model's files and a llama.cpp built with its multimodal tools:
#   python3 -I crates/moqui-ml/testdata/gen/qwen4_images.py <llama.cpp> <build dir in it> <the GGUFs' dir> <work dir>
# The work dir keeps the whole recording, which MOQUI_QWEN4_IMAGES=<work dir>/small runs the same test on.
# CC0 1.0 Universal (see LICENSE.md).
import glob
import json
import os
import subprocess
import sys

import numpy as np
from PIL import Image, ImageDraw, ImageFont

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(os.path.dirname(HERE), "qwen4")
ASK = (
    "<|im_start|>user\n<__media__>What is the order number and the total in this image? Answer in one short sentence."
    "<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n"
)
LAYERS = [0, 1, 3, 7]


def picture(path):
    font = glob.glob("/usr/share/fonts/truetype/**/DejaVuSans-Bold.ttf", recursive=True)[0]
    image = Image.new("RGB", (320, 224), "white")
    draw = ImageDraw.Draw(image)
    font = ImageFont.truetype(font, 40)
    lines = [("ORDER 7315", "black"), ("SHIPPED", "darkgreen"), ("Total $42.80", "navy")]
    for i, (text, color) in enumerate(lines):
        draw.text((16, 18 + 54 * i), text, fill=color, font=font)
    image.save(path)


def main():
    llama, build, models, work = sys.argv[1:5]
    lib = os.path.join(llama, build, "bin")
    small = os.path.join(work, "small")
    os.makedirs(small, exist_ok=True)
    record = os.path.join(work, "record")
    include = [f"-I{os.path.join(llama, d)}" for d in ("include", "ggml/include", "tools/mtmd")]
    libs = ["-lmtmd", "-lllama", "-lggml", "-lggml-base", f"-Wl,-rpath,{lib}", f"-Wl,-rpath-link,{lib}"]
    source = os.path.join(HERE, "qwen4_images.cpp")
    subprocess.run(["g++", "-O2", "-std=c++17", source, "-o", record, *include, f"-L{lib}", *libs], check=True)
    image, ask = os.path.join(work, "small.png"), os.path.join(work, "small.txt")
    picture(image)
    with open(ask, "w") as f:
        f.write(ASK)
    body = os.path.join(models, "Qwen4-35B-A3B-UD-Q4_K_XL-00001-of-00002.gguf")
    tower = os.path.join(models, "mmproj-F32.gguf")
    layers = "0,1,2,3,7,15,23,31,38"
    subprocess.run([record, body, tower, small, "2048", "24", layers, ask, image], check=True)

    with open(os.path.join(small, "meta.json")) as f:
        meta = json.load(f)
    np.fromfile(os.path.join(small, "image0.f32"), "<f4").astype("<f2").tofile(os.path.join(OUT, "image_small.f16"))
    tokens = sum(len(c.get("tokens", c.get("thw"))) for c in meta["chunks"])
    meta["steps"] = [[[token, round(lp, 4)] for token, lp in step] for step in meta["steps"]]
    # the first 8 values of each token's residual after some layers
    meta["layers"] = {
        str(n): [
            [float(f"{v:.5g}") for v in row[:8]]
            for row in np.fromfile(os.path.join(small, f"l_last-{n}.f32"), "<f4").reshape(tokens, -1)
        ]
        for n in LAYERS
    }
    about = "llama.cpp on UD-Q4_K_XL and mmproj-F32 over a 320 by 224 picture (testdata/gen/qwen4_images.py)"
    with open(os.path.join(OUT, "image_small.json"), "w") as f:
        json.dump({"about": about, **meta}, f, separators=(",", ":"))


main()
