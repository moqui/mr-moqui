# The `ec.ml` bindings' expected values (crates/moqui-ml src/js): each case is a JavaScript expression over named input
# tensors and the PyTorch (torch.nn.functional, torch.nn, torchaudio) computation it ports, run here on small seeded
# inputs. testdata/js/ops.json holds the inputs, the expression and the expected outputs; src/js/ops_tests.rs runs
# every expression through a runtime with `ec.ml` and compares.
# Run: target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/js_ops.py
# CC0 1.0 Universal (see LICENSE.md).
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import numpy as np
import torch
import torch.nn.functional as F
import torchaudio

from common import TESTDATA

torch.manual_seed(1234)
cases = []


def randn(*shape):
    return torch.randn(*shape, dtype=torch.float32)


def dtype_name(t):
    return {
        torch.float32: "float32",
        torch.float64: "float64",
        torch.int64: "int64",
        torch.int32: "int32",
        torch.bool: "uint8",
        torch.uint8: "uint8",
    }[t.dtype]


def short(v):
    """The shortest decimal that reads back as the same float32."""
    f = np.float32(v)
    if not np.isfinite(f):
        return float(f)
    a = np.format_float_positional(f, unique=True, trim="-")
    b = np.format_float_scientific(f, unique=True, trim="-")
    return float(a if len(a) <= len(b) else b)


def enc(t):
    t = torch.as_tensor(t)
    data = t.detach().reshape(-1)
    if t.dtype == torch.bool:
        data = data.to(torch.uint8)
    values = [short(v) if t.is_floating_point() else int(v) for v in data.tolist()]
    return {"shape": list(t.shape), "dtype": dtype_name(t), "data": values}


# Inputs are written once and named by the object they are, however many cases read them.
tensors = {}
names_of = {}


def tensor_ref(value):
    key = id(value)
    if key not in names_of:
        names_of[key] = f"t{len(names_of)}"
        tensors[names_of[key]] = enc(value)
        # keep the object alive so its id is not reused
        tensors_keepalive.append(value)
    return names_of[key]


tensors_keepalive = []


def case(name, js, inputs, expected, atol=1e-5, rtol=1e-4):
    if isinstance(expected, (tuple, list)):
        outs = [enc(e) for e in expected]
    else:
        outs = [enc(expected)]
    cases.append(
        {
            "name": name,
            "js": js,
            "inputs": {k: tensor_ref(v) for k, v in inputs.items()},
            "expected": outs,
            "atol": atol,
            "rtol": rtol,
        }
    )


x = randn(2, 3, 4)
y = randn(2, 3, 4)
a = randn(3, 1)
b = randn(1, 4)
m = randn(4, 5)
v3 = randn(3)
idx = torch.tensor([2, 0, 1, 2])

# ---- making tensors ----
case("arange_int", "ec.ml.arange(5)", {}, torch.arange(5))
case("arange_float", "ec.ml.arange(1, 2, 0.25)", {}, torch.arange(1, 2, 0.25))
case("linspace", "ec.ml.linspace(-1, 1, 5)", {}, torch.linspace(-1, 1, 5))
case("full", "ec.ml.full([2, 3], 1.5)", {}, torch.full((2, 3), 1.5))
case("zeros_ones", "ec.ml.cat([ec.ml.zeros(2, 2), ec.ml.ones([1, 2])])", {}, torch.cat([torch.zeros(2, 2), torch.ones(1, 2)]))
case("eye", "ec.ml.eye(3, 4)", {}, torch.eye(3, 4))
case("nested", "ec.ml.tensor([[1, 2.5], [3, 4]])", {}, torch.tensor([[1, 2.5], [3, 4]]))
case("tensor_shape", "ec.ml.tensor(x.to_array(), {shape: [6, 4]})", {"x": x}, x.reshape(6, 4))
case("cat", "ec.ml.cat([x, y], 1)", {"x": x, "y": y}, torch.cat([x, y], 1))
case("stack", "ec.ml.stack([x, y], -1)", {"x": x, "y": y}, torch.stack([x, y], -1))
case("where", "ec.ml.where(x.gt(0), x, y)", {"x": x, "y": y}, torch.where(x > 0, x, y))
case("where_scalar", "ec.ml.where(x.lt(0), 0, x)", {"x": x}, torch.where(x < 0, 0.0, x))
case("zeros_like", "ec.ml.full_like(x, 2)", {"x": x}, torch.full_like(x, 2))

# ---- shape ----
case("view", "x.view(-1, 6)", {"x": x}, x.view(-1, 6))
case("reshape_list", "x.reshape([4, 6])", {"x": x}, x.reshape(4, 6))
case("transpose", "x.transpose(0, 2)", {"x": x}, x.transpose(0, 2))
case("permute", "x.permute(2, 0, 1)", {"x": x}, x.permute(2, 0, 1))
case("unsqueeze", "x.unsqueeze(-1)", {"x": x}, x.unsqueeze(-1))
case("squeeze", "a.squeeze()", {"a": a}, a.squeeze())
case("squeeze_dim", "a.squeeze(1)", {"a": a}, a.squeeze(1))
case("expand", "a.expand(2, -1, 4)", {"a": a}, a.expand(2, -1, 4))
case("repeat", "a.repeat(2, 1, 3)", {"a": a}, a.repeat(2, 1, 3))
case("flatten", "x.flatten(1)", {"x": x}, x.flatten(1))
case("chunk", "x.chunk(3, -1)", {"x": x}, x.chunk(3, -1))
case("split_sizes", "x.split([1, 2], 1)", {"x": x}, x.split([1, 2], 1))
case("split_size", "x.split(3, 2)", {"x": x}, x.split(3, 2))
case("flip", "x.flip([0, 2])", {"x": x}, x.flip([0, 2]))
case("roll_dim", "x.roll(1, 2)", {"x": x}, x.roll(1, 2))
case("roll_flat", "x.roll(-3)", {"x": x}, x.roll(-3))
case("t", "m.t()", {"m": m}, m.t())

# ---- indexing ----
case("narrow", "x.narrow(1, 1, 2)", {"x": x}, x.narrow(1, 1, 2))
case("select", "x.select(1, -1)", {"x": x}, x.select(1, -1))
case("slice_step", "x.slice(2, 1, null, 2)", {"x": x}, x[:, :, 1::2])
case("slice_neg", "x.slice(1, -2)", {"x": x}, x[:, -2:])
case("index_select", "x.index_select(2, idx)", {"x": x, "idx": idx}, x.index_select(2, idx))
case(
    "index_select_int32",
    "x.index_select(2, ec.ml.tensor(new Int32Array([3, 1])))",
    {"x": x},
    x.index_select(2, torch.tensor([3, 1])),
)
gidx = torch.randint(0, 4, (2, 3, 2))
case("gather", "x.gather(2, gidx)", {"x": x, "gidx": gidx}, x.gather(2, gidx))
sidx = torch.tensor([[0, 1, 2, 0], [2, 0, 1, 1]])
src = randn(2, 4)
base = torch.zeros(3, 4)
case("scatter", "base.scatter(0, sidx, src)", {"base": base, "sidx": sidx, "src": src}, base.scatter(0, sidx, src))
case(
    "scatter_add",
    "base.scatter_add(0, sidx, src)",
    {"base": base, "sidx": sidx, "src": src},
    base.scatter_add(0, sidx, src),
)
mask = x > 0.5
case("masked_fill", "x.masked_fill(mask, -1e9)", {"x": x, "mask": mask}, x.masked_fill(mask, -1e9))
case("tril", "m.tril()", {"m": m}, m.tril())
case("triu", "m.triu(1)", {"m": m}, m.triu(1))
case("tril_neg", "x.tril(-1)", {"x": x}, x.tril(-1))

# ---- math ----
case("add_broadcast", "a.add(b)", {"a": a, "b": b}, a + b)
case("add_scalar", "x.add(2.5)", {"x": x}, x + 2.5)
case("sub", "x.sub(y)", {"x": x, "y": y}, x - y)
case("mul", "x.mul(a.view(1, 3, 1))", {"x": x, "a": a}, x * a.view(1, 3, 1))
case("div", "x.div(y.abs().add(1))", {"x": x, "y": y}, x / (y.abs() + 1))
case("div_int", "ec.ml.arange(6).div(4)", {}, torch.arange(6) / 4)
case("pow_scalar", "x.pow(3)", {"x": x}, x.pow(3))
case("pow_tensor", "x.pow(ec.ml.tensor([2, 3, 1, 2]))", {"x": x}, x.pow(torch.tensor([2.0, 3, 1, 2])))
case("matmul_batched", "x.matmul(m)", {"x": x, "m": m}, x.matmul(m))
case("matmul_vec", "m.matmul(ec.ml.ones(5))", {"m": m}, m.matmul(torch.ones(5)))
case("matmul_vec_left", "ec.ml.ones(4).matmul(m)", {"m": m}, torch.ones(4).matmul(m))
case("matmul_dot", "v3.matmul(v3)", {"v3": v3}, v3.matmul(v3))
xm = randn(2, 1, 3, 4)
case("matmul_broadcast", "xm.matmul(ec.ml.stack([m, m.mul(2)]))", {"xm": xm, "m": m}, xm.matmul(torch.stack([m, m * 2])))
for name in ["exp", "sin", "cos", "tanh", "sigmoid", "erf", "abs", "neg", "floor", "ceil", "square", "sign", "relu"]:
    case(name, f"x.{name}()", {"x": x}, getattr(x, name)())
case("log", "x.abs().add(0.5).log()", {"x": x}, (x.abs() + 0.5).log())
case("sqrt", "x.abs().sqrt()", {"x": x}, x.abs().sqrt())
case("rsqrt", "x.abs().add(0.1).rsqrt()", {"x": x}, (x.abs() + 0.1).rsqrt())
case("reciprocal", "x.add(5).reciprocal()", {"x": x}, (x + 5).reciprocal())
ties = torch.tensor([0.5, 1.5, 2.5, -0.5, -1.5, 2.4, 2.6])
case("round", "ties.round()", {"ties": ties}, ties.round())
case("clamp", "x.clamp(-0.5, 0.5)", {"x": x}, x.clamp(-0.5, 0.5))
case("clamp_min", "x.clamp(0)", {"x": x}, x.clamp(min=0))
case("clamp_max", "x.clamp(null, 0.2)", {"x": x}, x.clamp(max=0.2))
case("maximum", "x.maximum(y)", {"x": x, "y": y}, torch.maximum(x, y))
case("minimum", "x.minimum(y)", {"x": x, "y": y}, torch.minimum(x, y))
case("sum_all", "x.sum()", {"x": x}, x.sum())
case("sum_dim", "x.sum(1)", {"x": x}, x.sum(1))
case("sum_dims_keep", "x.sum([0, 2], true)", {"x": x}, x.sum([0, 2], keepdim=True))
case("mean_keep", "x.mean(-1, true)", {"x": x}, x.mean(-1, keepdim=True))
case("mean_all", "x.mean()", {"x": x}, x.mean())
case("std", "x.std(1)", {"x": x}, x.std(1))
case("var_biased", "x.var(1, false)", {"x": x}, x.var(1, unbiased=False))
case("var_correction", "x.var(-1, {correction: 0, keepdim: true})", {"x": x}, x.var(-1, correction=0, keepdim=True))
case("norm", "x.norm()", {"x": x}, x.norm())
case("norm_dim", "x.norm(2, 1)", {"x": x}, x.norm(2, 1))
case("norm_l1", "x.norm(1, -1, true)", {"x": x}, x.norm(1, -1, keepdim=True))
case("max_all", "x.max()", {"x": x}, x.max())
case("max_dim", "x.max(1)", {"x": x}, tuple(x.max(1)))
case("min_dim_keep", "x.min(0, true)", {"x": x}, tuple(x.min(0, keepdim=True)))
case("argmax", "x.argmax(-1)", {"x": x}, x.argmax(-1))
case("argmax_all", "x.argmax()", {"x": x}, x.argmax())
case("argmin", "x.argmin(1)", {"x": x}, x.argmin(1))
case("cumsum", "x.cumsum(1)", {"x": x}, x.cumsum(1))
case("cumsum_int", "ec.ml.arange(5).cumsum(0)", {}, torch.arange(5).cumsum(0))
case("softmax", "x.softmax(-1)", {"x": x}, x.softmax(-1))
case("log_softmax", "x.log_softmax(1)", {"x": x}, x.log_softmax(1))
case("topk", "x.topk(3)", {"x": x}, tuple(x.topk(3)))
case("topk_smallest", "x.topk(2, 1, false)", {"x": x}, tuple(x.topk(2, 1, largest=False)))
case("sort_desc", "x.sort(1, true)", {"x": x}, tuple(x.sort(1, descending=True)))
case("sort_opts", "x.sort({dim: 0})", {"x": x}, tuple(x.sort(dim=0)))
case("argsort", "x.argsort(-1)", {"x": x}, x.argsort(-1))
case("eq", "x.round().eq(0)", {"x": x}, (x.round() == 0).to(torch.uint8))
case("ne", "x.round().ne(y.round())", {"x": x, "y": y}, (x.round() != y.round()).to(torch.uint8))
case("gt", "x.gt(y)", {"x": x, "y": y}, (x > y).to(torch.uint8))
case("ge", "x.ge(0.1)", {"x": x}, (x >= 0.1).to(torch.uint8))
case("lt", "x.lt(a.view(1, 3, 1))", {"x": x, "a": a}, (x < a.view(1, 3, 1)).to(torch.uint8))
case("le", "x.le(-0.2)", {"x": x}, (x <= -0.2).to(torch.uint8))
q = randn(1, 2, 3, 4)
k = randn(1, 2, 5, 4)
case("einsum_attention", "ec.ml.einsum('bhqd,bhkd->bhqk', q, k)", {"q": q, "k": k}, torch.einsum("bhqd,bhkd->bhqk", q, k))
case("einsum_matmul", "ec.ml.einsum('ij,jk->ik', [m.t(), m])", {"m": m}, torch.einsum("ij,jk->ik", m.t(), m))
case("einsum_rowdot", "ec.ml.einsum('bi,bi->b', m, m)", {"m": m}, torch.einsum("bi,bi->b", m, m))
case("einsum_outer", "ec.ml.einsum('i,j->ij', v3, v3)", {"v3": v3}, torch.einsum("i,j->ij", v3, v3))
case("einsum_ellipsis", "ec.ml.einsum('...ij,jk->...ik', x, m)", {"x": x, "m": m}, torch.einsum("...ij,jk->...ik", x, m))
case("einsum_implicit", "ec.ml.einsum('bij', x)", {"x": x}, torch.einsum("bij", x))
case("einsum_sum", "ec.ml.einsum('bij->ji', x)", {"x": x}, torch.einsum("bij->ji", x))
case("einsum_three", "ec.ml.einsum('ij,jk,kl->il', m.t(), m, m.t())", {"m": m}, torch.einsum("ij,jk,kl->il", m.t(), m, m.t()), atol=1e-4)

# ---- F ----
w = randn(5, 4)
bias = randn(5)
case("linear", "ec.ml.F.linear(x, w, bias)", {"x": x, "w": w, "bias": bias}, F.linear(x, w, bias))
case("linear_nobias", "ec.ml.F.linear(m, m)", {"m": m}, F.linear(m, m))
sig = randn(2, 4, 16)
cw = randn(6, 2, 3)
cb = randn(6)
case(
    "conv1d_groups",
    "ec.ml.F.conv1d(sig, cw, cb, 2, 1, 2, 2)",
    {"sig": sig, "cw": cw, "cb": cb},
    F.conv1d(sig, cw, cb, stride=2, padding=1, dilation=2, groups=2),
)
cw4 = randn(3, 4, 4)
case(
    "conv1d_same",
    "ec.ml.F.conv1d(sig, cw4, null, {padding: 'same'})",
    {"sig": sig, "cw4": cw4},
    F.conv1d(sig, cw4, None, padding="same"),
)
case("conv1d_unbatched", "ec.ml.F.conv1d(sig.select(0, 0), cw4)", {"sig": sig, "cw4": cw4}, F.conv1d(sig[0], cw4))
img = randn(1, 2, 7, 6)
kw2 = randn(4, 2, 3, 3)
kb2 = randn(4)
case(
    "conv2d",
    "ec.ml.F.conv2d(img, kw2, kb2, {stride: 2, padding: 1})",
    {"img": img, "kw2": kw2, "kb2": kb2},
    F.conv2d(img, kw2, kb2, stride=2, padding=1),
)
case(
    "conv2d_groups_dilation",
    "ec.ml.F.conv2d(img, kw2.narrow(1, 0, 1), null, 1, [2, 1], 2, 2)",
    {"img": img, "kw2": kw2},
    F.conv2d(img, kw2[:, :1], None, 1, (2, 1), 2, 2),
)
tw = randn(4, 3, 4)
tb = randn(3)
case(
    "conv_transpose1d",
    "ec.ml.F.conv_transpose1d(sig, tw, tb, 2, 1, 1)",
    {"sig": sig, "tw": tw, "tb": tb},
    F.conv_transpose1d(sig, tw, tb, stride=2, padding=1, output_padding=1),
)
twg = randn(4, 2, 3)
case(
    "conv_transpose1d_groups",
    "ec.ml.F.conv_transpose1d(sig, twg, null, {stride: 3, groups: 2})",
    {"sig": sig, "twg": twg},
    F.conv_transpose1d(sig, twg, None, stride=3, groups=2),
)
lw = randn(4)
lb = randn(4)
case("layer_norm", "ec.ml.F.layer_norm(x, [4], lw, lb)", {"x": x, "lw": lw, "lb": lb}, F.layer_norm(x, [4], lw, lb))
lw2 = randn(3, 4)
case("layer_norm_2d", "ec.ml.F.layer_norm(x, [3, 4], lw2, null, 1e-3)", {"x": x, "lw2": lw2}, F.layer_norm(x, [3, 4], lw2, None, 1e-3))
case("rms_norm", "ec.ml.F.rms_norm(x, [4], lw, 1e-6)", {"x": x, "lw": lw}, F.rms_norm(x, [4], lw, 1e-6))
gw = randn(4)
gb = randn(4)
case("group_norm", "ec.ml.F.group_norm(sig, 2, gw, gb)", {"sig": sig, "gw": gw, "gb": gb}, F.group_norm(sig, 2, gw, gb))
rm = randn(4)
rv = torch.rand(4) + 0.5
case(
    "batch_norm",
    "ec.ml.F.batch_norm(sig, rm, rv, gw, gb, false, 0.1, 1e-3)",
    {"sig": sig, "rm": rm, "rv": rv, "gw": gw, "gb": gb},
    F.batch_norm(sig, rm, rv, gw, gb, False, 0.1, 1e-3),
)
emb = randn(10, 3)
ids = torch.tensor([[1, 9, 0], [3, 3, 7]])
case("embedding", "ec.ml.F.embedding(ids, emb)", {"ids": ids, "emb": emb}, F.embedding(ids, emb))
case("gelu", "ec.ml.F.gelu(x)", {"x": x}, F.gelu(x))
case("gelu_tanh", "ec.ml.F.gelu(x, {approximate: 'tanh'})", {"x": x}, F.gelu(x, approximate="tanh"))
case("silu", "ec.ml.F.silu(x)", {"x": x}, F.silu(x))
case("elu", "ec.ml.F.elu(x, 0.7)", {"x": x}, F.elu(x, 0.7))
case("leaky_relu", "ec.ml.F.leaky_relu(x, 0.2)", {"x": x}, F.leaky_relu(x, 0.2))
case("glu", "ec.ml.F.glu(x)", {"x": x}, F.glu(x))
case("glu_dim", "ec.ml.F.glu(sig, 1)", {"sig": sig}, F.glu(sig, 1))
case("F_softmax", "ec.ml.F.softmax(x, 1)", {"x": x}, F.softmax(x, 1))
case("normalize", "ec.ml.F.normalize(x, {dim: -1})", {"x": x}, F.normalize(x, dim=-1))
case("pad_constant", "ec.ml.F.pad(x, [1, 2, 0, 1], 'constant', 0.5)", {"x": x}, F.pad(x, [1, 2, 0, 1], "constant", 0.5))
case("pad_crop", "ec.ml.F.pad(x, [-1, 1])", {"x": x}, F.pad(x, [-1, 1]))
case("pad_reflect", "ec.ml.F.pad(sig, [3, 2], 'reflect')", {"sig": sig}, F.pad(sig, [3, 2], mode="reflect"))
case("pad_replicate", "ec.ml.F.pad(img, [1, 2, 2, 0], {mode: 'replicate'})", {"img": img}, F.pad(img, [1, 2, 2, 0], mode="replicate"))
case("pad_circular", "ec.ml.F.pad(sig, [2, 3], 'circular')", {"sig": sig}, F.pad(sig, [2, 3], mode="circular"))
case("interp_nearest_size", "ec.ml.F.interpolate(sig, {size: 23})", {"sig": sig}, F.interpolate(sig, size=23))
case("interp_nearest_scale", "ec.ml.F.interpolate(img, {scale_factor: 2})", {"img": img}, F.interpolate(img, scale_factor=2))
case("interp_linear", "ec.ml.F.interpolate(sig, {size: 37, mode: 'linear'})", {"sig": sig}, F.interpolate(sig, size=37, mode="linear"))
case(
    "interp_linear_align",
    "ec.ml.F.interpolate(sig, {scale_factor: 1.5, mode: 'linear', align_corners: true})",
    {"sig": sig},
    F.interpolate(sig, scale_factor=1.5, mode="linear", align_corners=True),
)
case(
    "interp_bilinear",
    "ec.ml.F.interpolate(img, {size: [5, 9], mode: 'bilinear'})",
    {"img": img},
    F.interpolate(img, size=(5, 9), mode="bilinear"),
)
sq = randn(1, 4, 3, 8)
sk = randn(1, 4, 5, 8)
sv = randn(1, 4, 5, 6)
case("sdpa", "ec.ml.F.scaled_dot_product_attention(sq, sk, sv)", {"sq": sq, "sk": sk, "sv": sv}, F.scaled_dot_product_attention(sq, sk, sv))
sq5 = randn(1, 4, 5, 8)
case(
    "sdpa_causal",
    "ec.ml.F.scaled_dot_product_attention(sq5, sk, sv, {is_causal: true})",
    {"sq5": sq5, "sk": sk, "sv": sv},
    F.scaled_dot_product_attention(sq5, sk, sv, is_causal=True),
)
skg = randn(1, 2, 5, 8)
svg = randn(1, 2, 5, 6)
case(
    "sdpa_gqa",
    "ec.ml.F.scaled_dot_product_attention(sq5, skg, svg, null, 0, true)",
    {"sq5": sq5, "skg": skg, "svg": svg},
    F.scaled_dot_product_attention(sq5, skg, svg, is_causal=True, enable_gqa=True),
)
amask = randn(1, 1, 3, 5)
case(
    "sdpa_mask_scale",
    "ec.ml.F.scaled_dot_product_attention(sq, sk, sv, amask, {scale: 0.3})",
    {"sq": sq, "sk": sk, "sv": sv, "amask": amask},
    F.scaled_dot_product_attention(sq, sk, sv, attn_mask=amask, scale=0.3),
)
bottom = torch.ones(3, 5, dtype=torch.bool).tril(diagonal=2)
case(
    "sdpa_bottom_right",
    "ec.ml.F.scaled_dot_product_attention(sq, sk, sv, {causal: 'bottom_right'})",
    {"sq": sq, "sk": sk, "sv": sv},
    F.scaled_dot_product_attention(sq, sk, sv, attn_mask=bottom),
)
rx = randn(1, 2, 3, 8)
pos = torch.arange(3, 6).float()
inv = 1.0 / (10000 ** (torch.arange(0, 8, 2).float() / 8))
ang = pos[:, None] * inv[None, :]
full_cos = torch.cat([ang.cos(), ang.cos()], -1)
full_sin = torch.cat([ang.sin(), ang.sin()], -1)


def rotate_half(t):
    t1, t2 = t[..., : t.shape[-1] // 2], t[..., t.shape[-1] // 2 :]
    return torch.cat((-t2, t1), dim=-1)


case(
    "rope_half",
    "(([c, s]) => ec.ml.F.rope(rx, c, s))(ec.ml.F.rope_cos_sin([3, 4, 5], 8))",
    {"rx": rx},
    rx * full_cos + rotate_half(rx) * full_sin,
)
case(
    "rope_full",
    "ec.ml.F.rope(rx, fc, fs)",
    {"rx": rx, "fc": full_cos, "fs": full_sin},
    rx * full_cos + rotate_half(rx) * full_sin,
)

# ---- nn ----
case(
    "nn_linear",
    "new ec.ml.nn.Linear(ec.ml.state_dict({'proj.weight': w, 'proj.bias': bias}), 'proj').forward(x)",
    {"x": x, "w": w, "bias": bias},
    F.linear(x, w, bias),
)
conv = torch.nn.utils.weight_norm(torch.nn.Conv1d(4, 3, 5, padding=2))
case(
    "nn_conv1d_weight_norm",
    "new ec.ml.nn.Conv1d(ec.ml.state_dict({'c.weight_g': g, 'c.weight_v': wv, 'c.bias': cbias}), 'c', {padding: 2})"
    ".forward(sig)",
    {"sig": sig, "g": conv.weight_g.detach(), "wv": conv.weight_v.detach(), "cbias": conv.bias.detach()},
    conv(sig).detach(),
)
convt = torch.nn.ConvTranspose1d(4, 2, 4, stride=2, padding=1)
case(
    "nn_conv_transpose1d",
    "new ec.ml.nn.ConvTranspose1d(ec.ml.state_dict({weight: tw2, bias: tb2}), {stride: 2, padding: 1}).forward(sig)",
    {"sig": sig, "tw2": convt.weight.detach(), "tb2": convt.bias.detach()},
    convt(sig).detach(),
)
lstm = torch.nn.LSTM(4, 3, num_layers=2, bidirectional=True, batch_first=True)
seq = randn(2, 5, 4)
lstm_inputs = {"seq": seq}
names = []
for i, (n, p) in enumerate(lstm.state_dict().items()):
    lstm_inputs[f"p{i}"] = p.detach()
    names.append(f"'rnn.{n}': p{i}")
out, (hn, cn) = lstm(seq)
case(
    "nn_lstm",
    "(([o, [h, c]]) => [o, h, c])(new ec.ml.nn.LSTM(ec.ml.state_dict({" + ", ".join(names) + "}), 'rnn', {batch_first: true})"
    ".forward(seq))",
    lstm_inputs,
    (out.detach(), hn.detach(), cn.detach()),
)
h0 = randn(4, 2, 3)
c0 = randn(4, 2, 3)
out2, (hn2, cn2) = lstm(seq, (h0, c0))
case(
    "nn_lstm_state",
    "(([o, [h, c]]) => [o, h, c])(new ec.ml.nn.LSTM(ec.ml.state_dict({" + ", ".join(names) + "}), 'rnn', {batch_first: true})"
    ".forward(seq, [h0, c0]))",
    dict(lstm_inputs, h0=h0, c0=c0),
    (out2.detach(), hn2.detach(), cn2.detach()),
)
case(
    "nn_embedding_layernorm",
    "new ec.ml.nn.LayerNorm(ec.ml.state_dict({'n.weight': ew, 'n.bias': eb}), 'n').forward("
    "new ec.ml.nn.Embedding(ec.ml.state_dict({'e.weight': emb}), 'e').forward(ids))",
    {"emb": emb, "ids": ids, "ew": torch.ones(3) * 1.5, "eb": torch.ones(3) * 0.1},
    F.layer_norm(F.embedding(ids, emb), [3], torch.ones(3) * 1.5, torch.ones(3) * 0.1),
)
case(
    "nn_groupnorm_batchnorm",
    "new ec.ml.nn.BatchNorm1d(ec.ml.state_dict({running_mean: rm, running_var: rv, weight: gw, bias: gb})).forward("
    "new ec.ml.nn.GroupNorm(ec.ml.state_dict({weight: gw, bias: gb}), {num_groups: 2}).forward(sig))",
    {"sig": sig, "rm": rm, "rv": rv, "gw": gw, "gb": gb},
    F.batch_norm(F.group_norm(sig, 2, gw, gb), rm, rv, gw, gb, False, 0.1, 1e-5),
)
case(
    "nn_rmsnorm",
    "new ec.ml.nn.RMSNorm(ec.ml.state_dict({weight: lw}), {eps: 1e-6}).forward(x)",
    {"x": x, "lw": lw},
    F.rms_norm(x, [4], lw, 1e-6),
)

# ---- audio ----
t_ax = torch.arange(400) / 16000.0
wave = 0.5 * torch.sin(2 * torch.pi * 440 * t_ax) + 0.2 * torch.sin(2 * torch.pi * 2500 * t_ax)
win = torch.hann_window(32)
spec = torch.stft(wave, 32, hop_length=16, window=win, return_complex=True)
case(
    "stft",
    "(r => [r.real, r.imag])(ec.ml.audio.stft(wave, {n_fft: 32, hop_length: 16, window: ec.ml.hann_window(32)}))",
    {"wave": wave},
    (spec.real, spec.imag),
    atol=1e-4,
)
case(
    "istft",
    "ec.ml.audio.istft(re, im, {n_fft: 32, hop_length: 16, window: ec.ml.hann_window(32), length: 400})",
    {"re": spec.real, "im": spec.imag},
    torch.istft(spec, 32, hop_length=16, window=win, length=400),
    atol=1e-4,
)
mel = torchaudio.transforms.MelSpectrogram(sample_rate=16000, n_fft=128, hop_length=32, n_mels=10)
case(
    "mel_spectrogram",
    "ec.ml.audio.mel_spectrogram(wave, {sample_rate: 16000, n_fft: 128, hop_length: 32, n_mels: 10})",
    {"wave": wave},
    mel(wave),
    atol=1e-4,
    rtol=1e-3,
)
case(
    "mel_filterbank",
    "ec.ml.audio.mel_filterbank({n_freqs: 33, n_mels: 6, sample_rate: 8000, norm: 'slaney', mel_scale: 'slaney'})",
    {},
    torchaudio.functional.melscale_fbanks(33, 0.0, 4000.0, 6, 8000, norm="slaney", mel_scale="slaney"),
)
case("hann_window", "ec.ml.hann_window(10, {periodic: false})", {}, torch.hann_window(10, periodic=False))

# weight norm kept along dim 1 of a square weight: g is (1, 4), and the fold must find that dim
wn = torch.nn.utils.weight_norm(torch.nn.Linear(4, 4), dim=1)
case(
    "nn_linear_weight_norm_dim1",
    "new ec.ml.nn.Linear(ec.ml.state_dict({'l.weight_g': g1, 'l.weight_v': v1, 'l.bias': b1}), 'l').forward(x)",
    {"x": x, "g1": wn.weight_g.detach(), "v1": wn.weight_v.detach(), "b1": wn.bias.detach()},
    wn(x).detach(),
)

out_dir = os.path.join(TESTDATA, "js")
os.makedirs(out_dir, exist_ok=True)
path = os.path.join(out_dir, "ops.json")
with open(path, "w") as f:
    json.dump({"tensors": tensors, "cases": cases}, f, separators=(",", ":"))
    f.write("\n")
print(f"{path}: {len(cases)} cases, {os.path.getsize(path)} bytes", file=sys.stderr)
