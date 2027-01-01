# This software is in the public domain under CC0 1.0 Universal plus a
# Grant of Patent License.
#
# To the extent possible under law, the author(s) have dedicated all
# copyright and related and neighboring rights to this software to the
# public domain worldwide. This software is distributed without any
# warranty.
#
# You should have received a copy of the CC0 Public Domain Dedication
# along with this software (see the LICENSE.md file). If not, see
# <http://creativecommons.org/publicdomain/zero/1.0/>.
"""References for MiniCPM-o 5.5's eyes and ears (ml/lib/minicpm_o.js), for tests/minicpm_o.rs, from its makers' code.

    USE_HUB_KERNELS=NO python -I -B minicpm_o.py CODE GGUF

CODE is a directory with openbmb/MiniCPM-o-5_5's Python and JSON files in a package `minicpmo` (an empty __init__.py
beside them), GGUF the directory of openbmb/MiniCPM-o-5_5-gguf. Their vision tower, audio encoder, processor and
positions run as they are, with the weights of the published GGUF files; the language model is not needed. Needs torch,
transformers 5.27, Pillow and numpy. Writes testdata/minicpm_o/page.png and media.json.
"""

import json
import os
import struct
import sys
import types
import wave

import numpy as np
import torch
from PIL import Image, ImageDraw, ImageFont
from transformers import PreTrainedTokenizerFast, WhisperConfig
from transformers.models.minicpmv4_7.configuration_minicpmv4_7 import MiniCPMV4_7VisionConfig
from transformers.models.minicpmv4_7.modeling_minicpmv4_7 import MiniCPMV4_7VisionModel

CODE, GGUF = sys.argv[1:3]
sys.path.insert(0, CODE)
from minicpmo import modeling_minicpmo as modeling, mrope_canvas, processing_minicpmo as processing, utils as minicpmo_utils  # noqa: E402

TESTDATA = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
OUT = os.path.join(TESTDATA, "minicpm_o")
FILES = os.path.join(CODE, "minicpmo")
CONFIG = json.load(open(os.path.join(FILES, "config.json")))
torch.set_grad_enabled(False)


def gguf(path):
    """The tensors of a GGUF of f32 and f16, as f32."""
    with open(path, "rb") as f:
        read = lambda fmt: struct.unpack("<" + fmt, f.read(struct.calcsize("<" + fmt)))[0]
        text = lambda: f.read(read("Q")).decode("utf-8", "replace")
        plain = {0: "B", 1: "b", 2: "H", 3: "h", 4: "I", 5: "i", 6: "f", 7: "?", 10: "Q", 11: "q", 12: "d"}

        def value(kind):
            if kind == 8:
                return text()
            if kind == 9:
                of, count = read("I"), read("Q")
                return [value(of) for _ in range(count)]
            return read(plain[kind])

        assert f.read(4) == b"GGUF"
        read("I")
        tensors, keys = read("Q"), read("Q")
        meta = {}
        for _ in range(keys):
            key = text()
            meta[key] = value(read("I"))
        infos = []
        for _ in range(tensors):
            name = text()
            dims = [read("Q") for _ in range(read("I"))]
            infos.append((name, dims, read("I"), read("Q")))
        align = meta.get("general.alignment", 32)
        base = (f.tell() + align - 1) // align * align
        out = {}
        for name, dims, kind, offset in infos:
            dtype = {0: np.float32, 1: np.float16}[kind]
            f.seek(base + offset)
            data = np.frombuffer(f.read(int(np.prod(dims)) * dtype().itemsize), dtype).astype(np.float32)
            out[name] = torch.from_numpy(data.reshape(dims[::-1]).copy())
        return out


def load(module, state, missing=()):
    result = module.load_state_dict(state, strict=False)
    assert not result.unexpected_keys and set(result.missing_keys) == set(missing), result
    return module.eval().float()


ATTENTION = {"attn_q": "self_attn.q_proj", "attn_k": "self_attn.k_proj", "attn_v": "self_attn.v_proj", "attn_out": "self_attn.out_proj"}


def vision():
    g = gguf(os.path.join(GGUF, "vision/MiniCPM-o-5_5-vision-F16.gguf"))
    config = MiniCPMV4_7VisionConfig(**{k: v for k, v in CONFIG["vision_config"].items() if k != "model_type"})
    config._attn_implementation = "sdpa"
    state = {"embeddings.position_embedding.weight": g["v.position_embd.weight"]}
    for w in ("weight", "bias"):
        state["embeddings.patch_embedding." + w] = g["v.patch_embd." + w]
        state["post_layernorm." + w] = g["v.post_ln." + w]
        for i in range(config.num_hidden_layers):
            ours, theirs = f"v.blk.{i}.", f"encoder.layers.{i}."
            # the file has the names of the MLP's two halves the wrong way round
            names = ATTENTION | {"ln1": "layer_norm1", "ln2": "layer_norm2", "ffn_down": "mlp.fc1", "ffn_up": "mlp.fc2"}
            for a, b in names.items():
                state[f"{theirs}{b}.{w}"] = g[f"{ours}{a}.{w}"]
        names = ATTENTION | {"ln1": "layer_norm1", "ds_ln": "pre_norm", "ds_ffn_up": "linear_1", "ds_ffn_down": "linear_2"}
        for a, b in names.items():
            state[f"vit_merger.{b}.{w}"] = g[f"v.vit_merger.{a}.{w}"]
    tower = load(MiniCPMV4_7VisionModel(config), state)

    class Holder:
        pass

    merger = Holder()
    merger.merge_kernel_size, merger.merger_times, merger.vision_config = (2, 2), 1, config
    merger.text_config = Holder()
    merger.text_config.hidden_size = CONFIG["hidden_size"]
    names = {"input_norm": "pre_norm", "up": "linear_1", "down": "linear_2"}
    state = {f"mlp.0.{b}.{w}": g[f"mm.{a}.{w}"] for a, b in names.items() for w in ("weight", "bias")}
    return tower, load(modeling.BatchedMiniCPMOMerger(merger), state)


def hearing():
    g = gguf(os.path.join(GGUF, "audio/MiniCPM-o-5_5-audio-F16.gguf"))
    config = WhisperConfig(**{k: v for k, v in CONFIG["audio_config"].items() if k not in ("model_type", "architectures")})
    config._attn_implementation = "eager"
    state = {"embed_positions.weight": g["encoder.positional_embedding"]}
    names = {"attn.query": "self_attn.q_proj", "attn.key": "self_attn.k_proj", "attn.value": "self_attn.v_proj",
             "attn.out": "self_attn.out_proj", "attn_ln": "self_attn_layer_norm", "mlp.0": "fc1", "mlp.2": "fc2",
             "mlp_ln": "final_layer_norm"}
    for w in ("weight", "bias"):
        state["layer_norm." + w] = g["encoder.ln_post." + w]
        for conv in ("conv1", "conv2"):
            value = g[f"encoder.{conv}.{w}"]
            state[f"{conv}.{w}"] = value.reshape(-1) if w == "bias" else value
        for i in range(config.encoder_layers):
            for a, b in names.items():
                if f"encoder.blocks.{i}.{a}.{w}" in g:
                    state[f"layers.{i}.{b}.{w}"] = g[f"encoder.blocks.{i}.{a}.{w}"]
    encoder = load(modeling.MiniCPMWhisperEncoder(config), state)
    names = [f"linear{i}.{w}" for i in (1, 2) for w in ("weight", "bias")]
    state = {name: g["audio_projector." + name] for name in names}
    return encoder, load(modeling.MultiModalProjector(config.d_model, CONFIG["hidden_size"]), state)


tokenizer = PreTrainedTokenizerFast(tokenizer_file=os.path.join(FILES, "tokenizer.json"))
own = ("auto_map", "image_processor_type", "feature_extractor_type", "processor_class")
settings = {k: v for k, v in json.load(open(os.path.join(FILES, "preprocessor_config.json"))).items() if k not in own}
pictures = processing.MiniCPMVImageProcessor(**settings)
sounds = processing.MiniCPMAAudioProcessor(feature_size=80)
IDS = {"im_start_id": "<image>", "im_end_id": "</image>", "slice_start_id": "<slice>", "slice_end_id": "</slice>"}
IDS = {name: tokenizer.convert_tokens_to_ids(text) for name, text in IDS.items()}
IDS["newline_id"] = tokenizer.encode("\n", add_special_tokens=False)[0]


def layout(width, height, slices):
    """How a picture is cut, and its tokens' positions from the one its first would have as text."""
    parts, grid, whole, each = pictures.get_sliced_images(Image.new("RGB", (width, height)), slices)
    text = pictures.get_slice_image_placeholder(grid or [0, 0], 0, slices, False, whole, each)
    before, after = "Look at this:", "Well?"
    ids = torch.tensor(tokenizer.encode(before + text + after, add_special_tokens=False))
    base = len(tokenizer.encode(before, add_special_tokens=False))
    past = len(tokenizer.encode(after, add_special_tokens=False))
    starts = torch.where((ids == IDS["im_start_id"]) | (ids == IDS["slice_start_id"]))[0] + 1
    ends = torch.where((ids == IDS["im_end_id"]) | (ids == IDS["slice_end_id"]))[0]
    sizes = torch.tensor([(p.size[1] // 14, p.size[0] // 14) for p in parts])
    positions = mrope_canvas._compute_canvas_single(ids, torch.arange(len(ids)), torch.stack([starts, ends], 1), sizes, IDS)
    return {
        "size": [width, height], "slices": slices, "whole": list(parts[0].size), "grid": grid,
        "slice": list(parts[1].size) if grid else None,
        "positions": (positions[:, base:-past] - base).tolist(), "advance": int(positions[0, -past]) - base,
    }


def tokens(samples):
    pieces = [min(480000, samples - at) for at in range(0, samples, 480000)]
    frames = [-(-n // 160) for n in pieces]
    return sum(max(0, ((n - 1) // 2 + 1 - 5) // 5 + 1) for n in frames)


def some(rows):
    """The first eight values of some rows: the first, the last and every seventh."""
    return {str(i): [round(v, 6) for v in rows[i, :8].tolist()] for i in range(len(rows)) if i % 7 == 0 or i == len(rows) - 1}


def see(tower, merger, image, slices):
    made = pictures.preprocess([image], max_slice_nums=slices)
    rows = []
    for pixels, size in zip(made["pixel_values"][0], torch.tensor(np.array(made["tgt_sizes"][0]))):
        seen = tower(torch.tensor(pixels)[None].float(), target_sizes=size[None]).last_hidden_state
        rows += merger(seen, (size // 2)[None])
    rows = torch.cat(rows)
    return {"slices": slices, "tokens": len(rows), "rows": some(rows)}


def hear(encoder, projector, samples):
    made = sounds([samples], sampling_rate=16000, return_attention_mask=True, padding="max_length", return_tensors="pt")
    frames = int(made["attention_mask"].sum())
    size = (frames - 1) // 2 + 1
    sees = modeling.MiniCPMO.subsequent_chunk_mask(size=size, chunk_size=50)
    mask = torch.zeros(1, 1, size, size).masked_fill(~sees, float("-inf"))
    heard = encoder(made["input_features"][:, :, :frames], output_hidden_states=True, attention_mask=mask).hidden_states[-1]
    rows = torch.nn.functional.avg_pool1d(projector(heard).transpose(1, 2), 5, 5).transpose(1, 2)[0]
    assert len(rows) == tokens(len(samples))
    return {"slices": None, "tokens": len(rows), "rows": some(rows)}


def listen(encoder, projector, samples, seconds):
    """The first eight values of three tokens of some of the seconds of a sound as they come, `samples` over and over."""
    host = types.SimpleNamespace(audio_buffer=np.zeros(0, np.float32), audio_chunk_idx=0, FIRST_CHUNK_MS=1035, SAMPLE_RATE=16000,
                                 CHUNK_MS=1000, device="cpu", processor=processing.MiniCPMOProcessor.__new__(processing.MiniCPMOProcessor))
    host.processor._streaming_mel_processor = processing.StreamingMelProcessorExact(
        sounds, chunk_ms=1000, first_chunk_ms=1035, cnn_redundancy_ms=20, enable_sliding_window=True)
    model = types.SimpleNamespace(apm=encoder, audio_projection_layer=projector, audio_past_key_values=None, audio_encoder_layer=-1,
                                  audio_avg_pooler=torch.nn.AvgPool1d(5, stride=5), config=types.SimpleNamespace(audio_pool_step=5))
    model._get_feat_extract_output_lengths = lambda n: modeling.MiniCPMO._get_feat_extract_output_lengths(model, n)
    model.get_audio_embedding_streaming = lambda *a, **k: modeling.MiniCPMO.get_audio_embedding_streaming(model, *a, **k)
    host.model = model
    all_samples = np.resize(samples, max(seconds) * 16000 + 16000)
    out = []
    for i in range(max(seconds) + 1):
        heard = minicpmo_utils.encode_audio_streaming(host, all_samples[i * 16000 : i * 16000 + 16000])
        assert heard.success and heard.n_tokens == 10, heard
        host.audio_buffer = host.audio_buffer[heard.consumed_samples :]
        host.audio_chunk_idx += 1
        if i in seconds:
            out.append([i, [[round(v, 6) for v in heard.embeds[t, :8].tolist()] for t in (0, 5, 9)]])
    return out


def page():
    """A page of plain text, large enough to be read in slices."""
    image = Image.new("RGB", (1000, 620), "white")
    draw = ImageDraw.Draw(image)
    large, small = ImageFont.load_default(44), ImageFont.load_default(20)
    draw.text((60, 50), "Invoice 4711", "black", large)
    for i, line in enumerate(["12 blue widgets, 7.20 each: 86.40", "3 brass hinges, 2.15 each: 6.45", "Total 92.85, due on March 14"]):
        draw.text((60, 180 + 70 * i), line, "black", small)
    draw.rectangle((640, 380, 920, 560), "#2a6fbb")
    draw.text((680, 450), "Paid in part", "white", small)
    image.save(os.path.join(OUT, "page.png"), optimize=True)
    return image


os.makedirs(OUT, exist_ok=True)
image = page()
shapes = [(1000, 620), (320, 224), (448, 448), (449, 449), (720, 420), (1920, 1080), (1080, 1920), (200, 900), (3000, 400),
          (640, 480), (100, 30), (2500, 2500)]
layouts = [layout(w, h, 9) for w, h in shapes] + [layout(1000, 620, 1), layout(1600, 700, 4)]
with wave.open(os.path.join(TESTDATA, "audio/fogg16k.wav")) as f:
    assert (f.getframerate(), f.getnchannels(), f.getsampwidth()) == (16000, 1, 2)
    speech = (np.frombuffer(f.readframes(f.getnframes()), np.int16) / 32768).astype(np.float32)
tower, encoder = vision(), hearing()
embeddings = [see(*tower, image, 1), see(*tower, image, 9), hear(*encoder, speech)]
live = listen(*encoder, speech, [0, 1, 3, 4, 9, 28, 29, 30, 33])
lengths = [1599, 1600, 1601, 16000, 96256, 155200, 480000, 480001, 700000, 960000]
with open(os.path.join(OUT, "media.json"), "w") as f:
    json.dump({"layouts": layouts, "sounds": [[n, tokens(n)] for n in lengths], "embeddings": embeddings, "live": live}, f, separators=(",", ":"))
    f.write("\n")
print([(e["slices"], e["tokens"]) for e in embeddings], [(l["size"], l["grid"], l["advance"]) for l in layouts])
