# A safetensors file written by the reference writer (crates/moqui-ml src/weights): bf16, f16, f32 and i64 tensors with
# __metadata__, and their values (exact in bf16) in tiny.json.
# Run: target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/weights.py
# CC0 1.0 Universal (see LICENSE.md).
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import torch
from safetensors.torch import save_file

from common import TESTDATA

out = os.path.join(TESTDATA, "weights")
os.makedirs(out, exist_ok=True)
values = {
    "model.layers.0.weight": ([[0.5, -1.25, 3.0], [2.0, -0.125, 1024.0]], torch.bfloat16),
    "model.layers.0.bias": ([1.5, -2.5], torch.float16),
    "model.norm.weight": ([0.1, 0.2, 0.3, 0.4], torch.float32),
    "model.position_ids": ([0, 1, 2], torch.int64),
}
tensors = {name: torch.tensor(v, dtype=dtype) for name, (v, dtype) in values.items()}
save_file(tensors, os.path.join(out, "tiny.safetensors"), metadata={"format": "pt", "source": "gen/weights.py"})
with open(os.path.join(out, "tiny.json"), "w") as f:
    json.dump({name: v for name, (v, _) in values.items()}, f, indent=1)
    f.write("\n")
print(out, os.path.getsize(os.path.join(out, "tiny.safetensors")), "bytes", file=sys.stderr)
