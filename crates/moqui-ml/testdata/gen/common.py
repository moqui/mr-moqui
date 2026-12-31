# Shared by the fixture generators of crates/moqui-ml (plans/archive/Machine-Learning.md §4: fixtures made once, outside
# the test run, with the reference environment target/ml-ref/venv). The arrays of an area are written one after another
# as little-endian f32 to <area>/data.bin, and each one's shape and offset (in f32s) to <area>/manifest.json, with the
# area's other values; the Rust tests read them (src/testdata.rs).
# CC0 1.0 Universal (see LICENSE.md).
import json
import os
import sys

import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
TESTDATA = os.path.dirname(HERE)


class Fixture:
    def __init__(self, area):
        self.dir = os.path.join(TESTDATA, area)
        os.makedirs(self.dir, exist_ok=True)
        self.manifest = {}
        self.data = []
        self.offset = 0

    def array(self, name, value):
        a = np.asarray(value, dtype=np.float32)
        self.manifest[name] = {"shape": list(a.shape), "offset": self.offset}
        self.data.append(a.reshape(-1))
        self.offset += a.size
        return a

    def value(self, name, value):
        self.manifest[name] = value

    def save(self):
        np.concatenate(self.data).astype("<f4").tofile(os.path.join(self.dir, "data.bin"))
        with open(os.path.join(self.dir, "manifest.json"), "w") as f:
            json.dump(self.manifest, f, indent=1, sort_keys=True)
            f.write("\n")
        size = os.path.getsize(os.path.join(self.dir, "data.bin"))
        print(f"{self.dir}: {len(self.manifest)} entries, {size} bytes of data", file=sys.stderr)


def window_audio_encoder(tower):
    """Qwen3-ASR's audio tower as its flash attention path runs it: attention within windows of n_window_infer frames.

    qwen_asr's encoder works out the windows (`cu_seqlens`) but passes them only to flash attention; on the CPU (sdpa or
    eager) it attends across the whole input, so past 800 frames (8 s) the reference would not be the model as served.
    The tower's own `_prepare_attention_mask` gives the windows as a mask."""
    for layer in tower.layers:
        attn = layer.self_attn
        forward = attn.forward

        def windowed(hidden_states, cu_seqlens=None, attention_mask=None, _forward=forward, **kwargs):
            if attention_mask is None and cu_seqlens is not None:
                attention_mask = tower._prepare_attention_mask(hidden_states, cu_seqlens)
            return _forward(hidden_states=hidden_states, cu_seqlens=cu_seqlens, attention_mask=attention_mask, **kwargs)

        attn.forward = windowed
    return tower


def fnv1a(text):
    h = 0x811C9DC5
    for b in text.encode():
        h = ((h ^ b) * 0x01000193) & 0xFFFFFFFF
    return h


def weights(name, shape):
    """A tensor's values from its name, as the Rust test makes them (tests/qwen3_text.rs, `values`)."""
    import torch

    n = int(np.prod(shape))
    i = np.arange(n, dtype=np.uint64)
    m = np.uint64(0xFFFFFFFF)
    x = (i * np.uint64(2654435761) + np.uint64(fnv1a(name)) * np.uint64(40503) + np.uint64(12345)) & m
    x ^= x >> np.uint64(15)
    x = (x * np.uint64(2246822519)) & m
    x ^= x >> np.uint64(13)
    u = x.astype(np.float64) / 4294967296.0 - 0.5
    if name.endswith("norm.weight"):
        v = 1.0 + u * 0.5
    elif "embed_tokens" in name:
        v = u * 2.0
    else:
        v = u * 0.4
    return torch.from_numpy(v.astype(np.float32).reshape(shape))
