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
"""References for a Qwen3.5 MoE GGUF (`qwen35moe`) run by ops/qwen4, for tests/qwen35_moe.rs, from transformers.

    USE_HUB_KERNELS=NO python -I -B qwen35_moe.py                              testdata/qwen35_moe/tiny.json
    USE_HUB_KERNELS=NO python -I -B qwen35_moe.py BODY.gguf TOKENIZER.json     testdata/qwen35_moe/real.json

The tiny model's weights come from their names, as qwen3_text.py's do, the experts' rounded as Q8_0 rounds them, since
the GGUF the test writes holds those so. The real one is the GGUF's own weights at f32, a layer at a time on the GPU, so
that what differs is the running and not the quantization: MiniCPM-o 5.5's language model.

Without USE_HUB_KERNELS=NO transformers may fetch compiled kernels and run them.
"""
import json
import os
import struct
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import numpy as np
import torch
from transformers import Qwen3_5MoeForCausalLM, Qwen3_5MoeTextConfig
from transformers.models.qwen3_5_moe.modeling_qwen3_5_moe import Qwen3_5MoeDecoderLayer, Qwen3_5MoeTextRotaryEmbedding

from common import TESTDATA, weights

OUT = os.path.join(TESTDATA, "qwen35_moe")
CONFIG = {
    "vocab_size": 48,
    "hidden_size": 32,
    "num_hidden_layers": 4,
    "num_attention_heads": 2,
    "num_key_value_heads": 1,
    "head_dim": 32,
    "hidden_act": "silu",
    "max_position_embeddings": 512,
    "rms_norm_eps": 1e-6,
    "layer_types": ["linear_attention", "linear_attention", "linear_attention", "full_attention"],
    "linear_conv_kernel_dim": 4,
    "linear_key_head_dim": 8,
    "linear_value_head_dim": 8,
    "linear_num_key_heads": 2,
    "linear_num_value_heads": 4,
    "num_experts": 4,
    "num_experts_per_tok": 2,
    "moe_intermediate_size": 32,
    "shared_expert_intermediate_size": 32,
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
TEXT = (
    "The lighthouse keeper wrote the same three things in the log every night: the weather, the ships that passed, and "
    "whether the lamp had needed oil. On the ninth of March he wrote a fourth. \"Heard singing from the north rocks,\" "
    "it said, and under it, in a smaller hand, \"17 + 25 = 42, so I am awake.\" Nobody read the log until spring."
)


def q8_0(x):
    """`x` as ggml's Q8_0 rounds it: blocks of 32, a scale at f16, halves away from zero."""
    b = x.reshape(-1, 32).double()
    d = b.abs().amax(1, keepdim=True).float() / 127
    q = b.float() * torch.where(d > 0, 1 / d, 0)
    q = torch.sign(q) * torch.floor(q.abs() + 0.5)
    return (q * d.half().float()).reshape(x.shape)


def tiny():
    model = Qwen3_5MoeForCausalLM._from_config(Qwen3_5MoeTextConfig(**CONFIG), attn_implementation="eager")
    model = model.eval().float()
    made = {name: weights(name, list(t.shape)) for name, t in model.state_dict().items()}
    used = {name: q8_0(t) if ".experts." in name else t for name, t in made.items()}
    model.load_state_dict(used, strict=True)
    with torch.no_grad():
        logits = model(torch.tensor([IDS]), use_cache=False).logits[0]
    out = {
        "config": CONFIG,
        "tensors": {name: list(t.shape) for name, t in made.items()},
        "ids": IDS,
        "logits": [[round(float(v), 6) for v in row] for row in logits],
    }
    save("tiny.json", out)


def save(name, out):
    os.makedirs(OUT, exist_ok=True)
    with open(os.path.join(OUT, name), "w") as f:
        json.dump(out, f, separators=(",", ":"))
        f.write("\n")


class Gguf:
    KINDS = {0: "B", 1: "b", 2: "H", 3: "h", 4: "I", 5: "i", 6: "f", 7: "?", 10: "Q", 11: "q", 12: "d"}

    def __init__(self, path):
        self.f = open(path, "rb")
        assert self.f.read(4) == b"GGUF"
        self.one("I")
        tensors, keys = self.one("Q"), self.one("Q")
        self.meta = {}
        for _ in range(keys):
            key = self.text()
            self.meta[key] = self.value(self.one("I"))
        self.infos = {}
        for _ in range(tensors):
            name = self.text()
            dims = [self.one("Q") for _ in range(self.one("I"))]
            kind = self.one("I")
            self.infos[name] = (dims[::-1], kind, self.one("Q"))
        self.data = (self.f.tell() + 31) // 32 * 32

    def one(self, kind):
        return struct.unpack("<" + kind, self.f.read(struct.calcsize("<" + kind)))[0]

    def text(self):
        return self.f.read(self.one("Q")).decode("utf-8", "replace")

    def value(self, kind):
        if kind == 8:
            return self.text()
        if kind == 9:
            of = self.one("I")
            return [self.value(of) for _ in range(self.one("Q"))]
        return self.one(self.KINDS[kind])

    def tensor(self, name):
        """The tensor at f32 on the GPU, from F32, Q4_K or Q6_K."""
        shape, kind, offset = self.infos[name]
        count = int(np.prod(shape))
        self.f.seek(self.data + offset)
        if kind == 0:
            return torch.from_numpy(np.fromfile(self.f, "<f4", count)).cuda().reshape(shape)
        size = {12: 144, 14: 210}[kind]
        b = torch.from_numpy(np.fromfile(self.f, np.uint8, count // 256 * size)).cuda().reshape(-1, size)
        half = lambda x: x.contiguous().view(torch.float16).float()
        if kind == 12:
            c = b[:, 4:16].int()
            scale = torch.cat([c[:, 0:4] & 63, (c[:, 8:12] & 15) | ((c[:, 0:4] >> 6) << 4)], 1)
            low = torch.cat([c[:, 4:8] & 63, (c[:, 8:12] >> 4) | ((c[:, 4:8] >> 6) << 4)], 1)
            q = b[:, 16:].reshape(-1, 4, 32)
            q = torch.cat([q & 15, q >> 4], 2).reshape(-1, 8, 32).float()
            v = q * (scale * half(b[:, 0:2]))[:, :, None] - (low * half(b[:, 2:4]))[:, :, None]
        else:
            lo, hi = b[:, :128].reshape(-1, 2, 64), b[:, 128:192].reshape(-1, 2, 32)
            lo = torch.cat([lo & 15, lo >> 4], 2).reshape(-1, 256)
            hi = torch.cat([(hi >> s) & 3 for s in (0, 2, 4, 6)], 2).reshape(-1, 256)
            scale = b[:, 192:208].contiguous().view(torch.int8).float() * half(b[:, 208:210])
            v = ((lo | (hi << 4)).float() - 32).reshape(-1, 16, 16) * scale[:, :, None]
        return v.reshape(shape)


def layer_weights(g, il, linear, heads):
    """Layer `il` by transformers' names, llama.cpp's converter undone: its value heads are in another order."""
    k_heads, v_heads = heads
    t = lambda name: g.tensor(f"blk.{il}.{name}")
    # value head h of the file is transformers' head (h % k_heads) * (v_heads / k_heads) + h / k_heads
    order = [(h % k_heads) * (v_heads // k_heads) + h // k_heads for h in range(v_heads)]
    back = torch.tensor(np.argsort(order)).cuda()
    by_head = lambda x: x.reshape(v_heads, -1, *x.shape[1:])[back].reshape(x.shape)
    out = {
        "input_layernorm.weight": t("attn_norm.weight") - 1,
        "post_attention_layernorm.weight": t("post_attention_norm.weight") - 1,
        "mlp.gate.weight": t("ffn_gate_inp.weight"),
        "mlp.experts.gate_up_proj": torch.cat([t("ffn_gate_exps.weight"), t("ffn_up_exps.weight")], 1),
        "mlp.experts.down_proj": t("ffn_down_exps.weight"),
        "mlp.shared_expert_gate.weight": t("ffn_gate_inp_shexp.weight").reshape(1, -1),
    }
    for part in ("gate", "up", "down"):
        out[f"mlp.shared_expert.{part}_proj.weight"] = t(f"ffn_{part}_shexp.weight")
    if not linear:
        for ours, theirs in (("q", "q_proj"), ("k", "k_proj"), ("v", "v_proj"), ("output", "o_proj")):
            out[f"self_attn.{theirs}.weight"] = t(f"attn_{ours}.weight")
        for part in ("q", "k"):
            out[f"self_attn.{part}_norm.weight"] = t(f"attn_{part}_norm.weight") - 1
        return out
    qkv, conv = t("attn_qkv.weight"), t("ssm_conv1d.weight")
    keys = qkv.shape[0] // 2
    apart = lambda x: torch.cat([x[:keys], by_head(x[keys:])])
    out |= {
        "linear_attn.in_proj_qkv.weight": apart(qkv),
        "linear_attn.conv1d.weight": apart(conv).unsqueeze(1),
        "linear_attn.in_proj_z.weight": by_head(t("attn_gate.weight")),
        "linear_attn.in_proj_a.weight": by_head(t("ssm_alpha.weight")),
        "linear_attn.in_proj_b.weight": by_head(t("ssm_beta.weight")),
        "linear_attn.dt_bias": by_head(t("ssm_dt.bias")),
        "linear_attn.A_log": by_head((-t("ssm_a")).log()),
        "linear_attn.norm.weight": t("ssm_norm.weight"),
        "linear_attn.out_proj.weight": by_head(t("ssm_out.weight").T).T,
    }
    return out


def real(path, tokenizer):
    from tokenizers import Tokenizer

    g = Gguf(path)
    m = lambda key: g.meta["qwen35moe." + key]
    layers, width = m("block_count"), m("embedding_length")
    kinds = ["full_attention" if (i + 1) % m("full_attention_interval") == 0 else "linear_attention" for i in range(layers)]
    heads = (m("ssm.group_count"), m("ssm.time_step_rank"))
    config = Qwen3_5MoeTextConfig(
        vocab_size=len(g.meta["tokenizer.ggml.tokens"]), hidden_size=width, num_hidden_layers=layers,
        num_attention_heads=m("attention.head_count"), num_key_value_heads=m("attention.head_count_kv"),
        head_dim=m("attention.key_length"), hidden_act="silu", layer_types=kinds,
        rms_norm_eps=m("attention.layer_norm_rms_epsilon"), linear_conv_kernel_dim=m("ssm.conv_kernel"),
        linear_key_head_dim=m("ssm.state_size"), linear_value_head_dim=m("ssm.state_size"),
        linear_num_key_heads=heads[0], linear_num_value_heads=heads[1], num_experts=m("expert_count"),
        num_experts_per_tok=m("expert_used_count"), moe_intermediate_size=m("expert_feed_forward_length"),
        shared_expert_intermediate_size=m("expert_shared_feed_forward_length"), attention_bias=False,
        rope_parameters={
            "rope_type": "default", "rope_theta": m("rope.freq_base"), "mrope_interleaved": True,
            "partial_rotary_factor": m("rope.dimension_count") / m("attention.key_length"),
            "mrope_section": m("rope.dimension_sections")[:3],
        },
    )
    config._attn_implementation = "eager"
    ids = Tokenizer.from_file(tokenizer).encode(TEXT, add_special_tokens=False).ids
    n = len(ids)
    with torch.no_grad():
        x = g.tensor("token_embd.weight")[torch.tensor(ids).cuda()][None]
        turns = Qwen3_5MoeTextRotaryEmbedding(config).cuda()(x, torch.arange(n).cuda()[None, None].expand(3, 1, n))
        mask = torch.full((n, n), float("-inf")).triu(1).cuda()[None, None]
        for il, kind in enumerate(kinds):
            with torch.device("meta"):
                layer = Qwen3_5MoeDecoderLayer(config, il).eval()
            linear = kind == "linear_attention"
            made = layer_weights(g, il, linear, heads)
            assert {k: v.shape for k, v in made.items()} == {k: v.shape for k, v in layer.state_dict().items()}, il
            layer.load_state_dict(made, strict=True, assign=True)
            x = layer(x, position_embeddings=turns, attention_mask=None if linear else mask)
            x = x[0] if isinstance(x, tuple) else x
            del layer, made
        x = x * torch.rsqrt(x.pow(2).mean(-1, keepdim=True) + config.rms_norm_eps) * g.tensor("output_norm.weight")
        logits = x[0] @ g.tensor("output.weight").T
        loss = torch.nn.functional.cross_entropy(logits[:-1], torch.tensor(ids[1:]).cuda())
        top = logits.topk(8)
    print(f"{n} tokens, a loss of {loss:.4f} a token")
    out = {
        "text": TEXT,
        "ids": ids,
        "loss": round(float(loss), 4),
        "top": [[[int(i), round(float(v), 4)] for i, v in zip(*row)] for row in zip(top.indices, top.values)],
    }
    save("real.json", out)


if len(sys.argv) > 1:
    real(sys.argv[1], sys.argv[2])
else:
    tiny()
