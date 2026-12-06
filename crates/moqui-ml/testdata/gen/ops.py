# The fused blocks' expected values (crates/moqui-ml src/ops), computed by PyTorch and transformers for small seeded
# inputs. Run: target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/ops.py
# CC0 1.0 Universal (see LICENSE.md).
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import torch
import torch.nn.functional as F
from transformers.generation.logits_process import (
    RepetitionPenaltyLogitsProcessor,
    TemperatureLogitsWarper,
    TopKLogitsWarper,
    TopPLogitsWarper,
)
from transformers.models.qwen3.modeling_qwen3 import apply_rotary_pos_emb

from common import Fixture

torch.manual_seed(1234)
fx = Fixture("ops")


def randn(*shape):
    return torch.randn(*shape, dtype=torch.float32)


# Attention: plain, causal, grouped-query (4 query heads on 2 key/value heads), a float mask, a boolean mask, a causal
# mask shifted for a cache (2 queries at the end of 6 keys), and a scale of our own.
q = fx.array("sdpa_q", randn(1, 4, 5, 8))
k = fx.array("sdpa_k", randn(1, 4, 5, 8))
v = fx.array("sdpa_v", randn(1, 4, 5, 6))
qt, kt, vt = map(torch.from_numpy, (q, k, v))
fx.array("sdpa_plain", F.scaled_dot_product_attention(qt, kt, vt))
fx.array("sdpa_causal", F.scaled_dot_product_attention(qt, kt, vt, is_causal=True))
fx.array("sdpa_scale", F.scaled_dot_product_attention(qt, kt, vt, scale=0.5))
kg = fx.array("sdpa_kg", randn(1, 2, 5, 8))
vg = fx.array("sdpa_vg", randn(1, 2, 5, 6))
fx.array(
    "sdpa_gqa_causal",
    F.scaled_dot_product_attention(qt, torch.from_numpy(kg), torch.from_numpy(vg), is_causal=True, enable_gqa=True),
)
mask = fx.array("sdpa_float_mask", randn(1, 1, 5, 5))
fx.array("sdpa_float", F.scaled_dot_product_attention(qt, kt, vt, attn_mask=torch.from_numpy(mask)))
bool_mask = torch.rand(5, 5) > 0.4
bool_mask[:, 0] = True  # no row fully masked
fx.array("sdpa_bool_mask", bool_mask.float())
fx.array("sdpa_bool", F.scaled_dot_product_attention(qt, kt, vt, attn_mask=bool_mask))
q2 = fx.array("sdpa_q2", randn(1, 4, 2, 8))
k6 = fx.array("sdpa_k6", randn(1, 2, 6, 8))
v6 = fx.array("sdpa_v6", randn(1, 2, 6, 6))
offset_mask = torch.ones(2, 6, dtype=torch.bool).tril(diagonal=4)
fx.array(
    "sdpa_offset",
    F.scaled_dot_product_attention(
        torch.from_numpy(q2), torch.from_numpy(k6), torch.from_numpy(v6), attn_mask=offset_mask, enable_gqa=True
    ),
)

# RoPE: transformers' Qwen3 (rotate_half) with theta 1e6 at positions 3..7, and GPT-J's interleaved pairs.
x = fx.array("rope_x", randn(1, 2, 4, 8))
theta, dim, positions = 1_000_000.0, 8, torch.arange(3, 7)
inv_freq = 1.0 / (theta ** (torch.arange(0, dim, 2, dtype=torch.int64).float() / dim))
freqs = positions.float()[:, None] * inv_freq[None, :]
emb = torch.cat((freqs, freqs), dim=-1)
cos, sin = emb.cos()[None], emb.sin()[None]
xt = torch.from_numpy(x)
fx.array("rope_half", apply_rotary_pos_emb(xt, xt, cos, sin)[0])
xc = torch.view_as_complex(xt.reshape(1, 2, 4, 4, 2))
rot = torch.polar(torch.ones_like(freqs), freqs)
fx.array("rope_interleaved", torch.view_as_real(xc * rot[None, None]).reshape(1, 2, 4, 8))
# Partial rotary: the first 4 of 8 dims rotated (half style), the rest passed through.
inv4 = 1.0 / (theta ** (torch.arange(0, 4, 2, dtype=torch.int64).float() / 4))
f4 = positions.float()[:, None] * inv4[None, :]
e4 = torch.cat((f4, f4), dim=-1)
head = apply_rotary_pos_emb(xt[..., :4], xt[..., :4], e4.cos()[None], e4.sin()[None])[0]
fx.array("rope_partial", torch.cat((head, xt[..., 4:]), dim=-1))
# Partial rotary of 0.75 (6 of 8 dims), with Hugging Face's full-width cos and sin as Phi and StableLM make them.
inv6 = 1.0 / (theta ** (torch.arange(0, 6, 2, dtype=torch.int64).float() / 6))
f6 = positions.float()[:, None] * inv6[None, :]
e6 = torch.cat((f6, f6), dim=-1)
head6 = apply_rotary_pos_emb(xt[..., :6], xt[..., :6], e6.cos()[None], e6.sin()[None])[0]
fx.array("rope_partial75", torch.cat((head6, xt[..., 6:]), dim=-1))

# Norms.
nx = fx.array("norm_x", randn(2, 3, 16) * 3 + 1)
w = fx.array("norm_w", randn(16))
b = fx.array("norm_b", randn(16))
nxt, wt, bt = map(torch.from_numpy, (nx, w, b))
fx.array("rms_norm", F.rms_norm(nxt, (16,), wt, eps=1e-6))
fx.array("rms_norm_plain", F.rms_norm(nxt, (16,), None, eps=1e-6))
fx.array("layer_norm", F.layer_norm(nxt, (16,), wt, bt, eps=1e-5))
gx = fx.array("group_x", randn(2, 6, 10))
gw = fx.array("group_w", randn(6))
gb = fx.array("group_b", randn(6))
fx.array("group_norm", F.group_norm(torch.from_numpy(gx), 3, torch.from_numpy(gw), torch.from_numpy(gb), eps=1e-5))

# Softmax with large logits (stability) over dim 1 and the last dim.
sx = fx.array("softmax_x", randn(3, 4, 5) * 40)
sxt = torch.from_numpy(sx)
fx.array("softmax_d1", torch.softmax(sxt, dim=1))
fx.array("softmax_last", torch.softmax(sxt, dim=-1))
fx.array("log_softmax_last", torch.log_softmax(sxt, dim=-1))

# Sampling: the distribution after transformers' processors, in generate's order.
logits = fx.array("sample_logits", randn(1, 32) * 2)
previous = [3, 5, 5, 9]
fx.value("sample_previous", previous)
lt = torch.from_numpy(logits)
ids = torch.tensor([previous])
scores = RepetitionPenaltyLogitsProcessor(1.3)(ids, lt.clone())
scores = TemperatureLogitsWarper(0.7)(ids, scores)
scores = TopKLogitsWarper(10)(ids, scores)
scores = TopPLogitsWarper(0.8)(ids, scores)
fx.array("sample_probs", torch.softmax(scores, dim=-1))
fx.value("sample_greedy", int(RepetitionPenaltyLogitsProcessor(1.3)(ids, lt.clone()).argmax(-1)))

fx.save()
