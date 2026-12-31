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
"""What transformers gives on a tiny Qwen3.5 text model whose weights come from their names, as qwen3_text.py's do, for
tests/qwen3_text.rs: testdata/qwen3_text/qwen3_5.json.

    USE_HUB_KERNELS=NO python -I -B qwen3_5_text.py

Without USE_HUB_KERNELS=NO transformers may fetch compiled kernels and run them.
"""
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import torch
from transformers import Qwen3_5ForCausalLM, Qwen3_5TextConfig

from common import TESTDATA, weights

CONFIG = {
    "architectures": ["Qwen3_5ForCausalLM"],
    "model_type": "qwen3_5_text",
    "vocab_size": 48,
    "hidden_size": 32,
    "intermediate_size": 48,
    "num_hidden_layers": 4,
    "num_attention_heads": 2,
    "num_key_value_heads": 1,
    "head_dim": 32,
    "hidden_act": "silu",
    "max_position_embeddings": 512,
    "rms_norm_eps": 1e-6,
    "layer_types": ["linear_attention", "linear_attention", "full_attention", "linear_attention"],
    "linear_conv_kernel_dim": 4,
    "linear_key_head_dim": 8,
    "linear_value_head_dim": 8,
    "linear_num_key_heads": 2,
    "linear_num_value_heads": 4,
    "rope_parameters": {
        "rope_type": "default",
        "rope_theta": 10000.0,
        "partial_rotary_factor": 0.25,
        "mrope_interleaved": True,
        "mrope_section": [2, 1, 1],
    },
    "tie_word_embeddings": False,
    "attention_bias": False,
}
IDS = [3, 17, 41, 5, 5, 29, 8, 0, 46, 12, 33, 21]


def main():
    model = Qwen3_5ForCausalLM._from_config(Qwen3_5TextConfig(**CONFIG), attn_implementation="eager").eval().float()
    made = {name: weights(name, list(t.shape)) for name, t in model.state_dict().items()}
    model.load_state_dict(made, strict=True)
    with torch.no_grad():
        logits = model(torch.tensor([IDS]), use_cache=False).logits[0]
    out = {
        "config": CONFIG,
        "tensors": {name: list(t.shape) for name, t in made.items()},
        "ids": IDS,
        "logits": [[round(float(v), 6) for v in row] for row in logits],
    }
    with open(os.path.join(TESTDATA, "qwen3_text", "qwen3_5.json"), "w") as f:
        json.dump(out, f, separators=(",", ":"))
        f.write("\n")
    print(sorted(made)[:14], logits.abs().max())


main()
