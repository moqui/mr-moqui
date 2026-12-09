# References for a GGUF run by lib/transformer.js (plans/archive/Machine-Learning.md §2.11; tests/chat.rs):
# testdata/chat/tiny.json holds three tiny decoder models, a Qwen3 (q_norm and k_norm, tied), a Qwen2 (q, k and v
# biases) and a Llama (grouped-query heads, an untied head and Llama 3's rotary scaling), each as transformers' config
# and tensor names and shapes, whose values the Rust test makes with the hash of tests/qwen3_text.rs keyed by the
# transformers name; and the logits transformers computes for a few token ids at every position.
#
# The test writes each as llama.cpp's converter would (its tensor names and metadata; a Llama's Q and K rows permuted,
# and its scaling as the `rope_freqs` factors this script gives), and checks that the GGUF runs to these logits. This
# script checks its own GGUF writing the same way against transformers' GGUF loader (`gguf_file=`), which reverses the
# permutation itself, so the permutation the test applies is the converter's.
#
# With --real, testdata/chat/real.json: the token ids of a short chat prompt and, at each position, the top 20 logits
# transformers computes on runtime/models/qwen3-1.7b-q8_0/Qwen3-1.7B-Q8_0.gguf (its GGUF loader, the weights
# dequantized to f32, CPU), for the opt-in test.
# Run: target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/chat_gguf.py [--real]
# CC0 1.0 Universal (see LICENSE.md).
import json
import math
import os
import sys
import tempfile

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import numpy as np
import torch
from transformers import AutoModelForCausalLM, LlamaConfig, LlamaForCausalLM, Qwen2Config, Qwen2ForCausalLM
from transformers import Qwen3Config, Qwen3ForCausalLM

from common import TESTDATA

OUT = os.path.join(TESTDATA, "chat")
IDS = [1, 5, 9, 2, 7, 30, 11]
VOCAB = 64

BASE = {
    "vocab_size": VOCAB,
    "hidden_size": 32,
    "intermediate_size": 48,
    "num_hidden_layers": 2,
    "num_attention_heads": 4,
    "num_key_value_heads": 2,
    "hidden_act": "silu",
    "max_position_embeddings": 512,
    "rms_norm_eps": 1e-6,
    "bos_token_id": 1,
    "eos_token_id": 2,
}

MODELS = {
    "qwen3": (Qwen3Config, Qwen3ForCausalLM, dict(BASE, model_type="qwen3", head_dim=16, rope_theta=1000000.0,
                                                 tie_word_embeddings=True, attention_bias=False)),
    "qwen2": (Qwen2Config, Qwen2ForCausalLM, dict(BASE, model_type="qwen2", rope_theta=10000.0,
                                                 tie_word_embeddings=True, use_sliding_window=False)),
    "llama": (LlamaConfig, LlamaForCausalLM, dict(BASE, model_type="llama", rope_theta=500000.0,
                                                 tie_word_embeddings=False, attention_bias=False, mlp_bias=False,
                                                 rope_scaling={"rope_type": "llama3", "factor": 8.0,
                                                               "low_freq_factor": 1.0, "high_freq_factor": 4.0,
                                                               "original_max_position_embeddings": 64})),
}


def fnv1a(text):
    h = 0x811C9DC5
    for b in text.encode():
        h = ((h ^ b) * 0x01000193) & 0xFFFFFFFF
    return h


def weights(name, shape):
    """A tensor's values from its name: qwen3_text.py's `weights`, as the Rust tests make them."""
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


def llama3_rope_factors(c):
    """llama.cpp's converter (LlamaModel.generate_extra_tensors): the factor each rotary frequency is divided by."""
    s = c["rope_scaling"]
    dim = c["hidden_size"] // c["num_attention_heads"]
    freqs = 1.0 / (c["rope_theta"] ** (torch.arange(0, dim, 2, dtype=torch.float32) / dim))
    low_wavelen = s["original_max_position_embeddings"] / s["low_freq_factor"]
    high_wavelen = s["original_max_position_embeddings"] / s["high_freq_factor"]
    out = []
    for f in freqs.tolist():
        wavelen = 2 * math.pi / f
        if wavelen < high_wavelen:
            out.append(1.0)
        elif wavelen > low_wavelen:
            out.append(s["factor"])
        else:
            smooth = (s["original_max_position_embeddings"] / wavelen - s["low_freq_factor"]) / (
                s["high_freq_factor"] - s["low_freq_factor"])
            out.append(1.0 / ((1 - smooth) / s["factor"] + smooth))
    return out


GGUF_PARTS = {
    "input_layernorm": "attn_norm", "self_attn.q_proj": "attn_q", "self_attn.k_proj": "attn_k",
    "self_attn.v_proj": "attn_v", "self_attn.o_proj": "attn_output", "self_attn.q_norm": "attn_q_norm",
    "self_attn.k_norm": "attn_k_norm", "post_attention_layernorm": "ffn_norm", "mlp.gate_proj": "ffn_gate",
    "mlp.up_proj": "ffn_up", "mlp.down_proj": "ffn_down",
}


def gguf_name(name):
    if name == "model.embed_tokens.weight":
        return "token_embd.weight"
    if name == "model.norm.weight":
        return "output_norm.weight"
    if name == "lm_head.weight":
        return "output.weight"
    rest = name[len("model.layers."):]
    layer, rest = rest.split(".", 1)
    part, kind = rest.rsplit(".", 1)
    return f"blk.{layer}.{GGUF_PARTS[part]}.{kind}"


def permute(w, heads):
    """convert_hf_to_gguf.py's LlamaModel.permute."""
    return w.reshape(heads, 2, w.shape[0] // heads // 2, *w.shape[1:]).swapaxes(1, 2).reshape(w.shape)


def check_with_transformers(arch, c, sd, factors, expected):
    """Writes the GGUF as the Rust test does and loads it with transformers' GGUF loader: the same logits."""
    import gguf

    with tempfile.TemporaryDirectory() as tmp:
        path = os.path.join(tmp, "tiny.gguf")
        w = gguf.GGUFWriter(path, arch)
        w.add_block_count(c["num_hidden_layers"])
        w.add_vocab_size(VOCAB)
        w.add_context_length(c["max_position_embeddings"])
        w.add_embedding_length(c["hidden_size"])
        w.add_feed_forward_length(c["intermediate_size"])
        w.add_head_count(c["num_attention_heads"])
        w.add_head_count_kv(c["num_key_value_heads"])
        w.add_layer_norm_rms_eps(c["rms_norm_eps"])
        w.add_rope_freq_base(c["rope_theta"])
        if "head_dim" in c:
            w.add_key_length(c["head_dim"])
            w.add_value_length(c["head_dim"])
        w.add_tokenizer_model("gpt2")
        w.add_token_list([f"t{i}" for i in range(VOCAB)])
        w.add_token_merges([])
        w.add_bos_token_id(1)
        w.add_eos_token_id(2)
        for name, t in sd.items():
            a = t.numpy()
            if arch == "llama" and ".self_attn.q_proj." in name:
                a = permute(a, c["num_attention_heads"])
            if arch == "llama" and ".self_attn.k_proj." in name:
                a = permute(a, c["num_key_value_heads"])
            w.add_tensor(gguf_name(name), np.ascontiguousarray(a))
        if factors:
            w.add_tensor("rope_freqs.weight", np.array(factors, dtype=np.float32))
        w.write_header_to_file()
        w.write_kv_data_to_file()
        w.write_tensors_to_file()
        w.close()
        try:
            m = AutoModelForCausalLM.from_pretrained(tmp, gguf_file="tiny.gguf", torch_dtype=torch.float32)
        except Exception as e:  # a transformers without this architecture's GGUF loader
            print(f"{arch}: transformers' GGUF loader did not load it ({e}); not checked")
            return
        if arch == "llama":
            # transformers' loader does not read rope_freqs: check the permutation without the scaling
            m.config.rope_scaling = None
            plain = MODELS[arch][1](MODELS[arch][0](**dict(MODELS[arch][2], rope_scaling=None))).eval()
            plain.load_state_dict(sd, strict=True)
            with torch.no_grad():
                expected = plain(torch.tensor([IDS])).logits[0]
            m = AutoModelForCausalLM.from_pretrained(tmp, gguf_file="tiny.gguf", torch_dtype=torch.float32,
                                                     config=plain.config)
        with torch.no_grad():
            got = m.eval()(torch.tensor([IDS])).logits[0]
        diff = (got - expected).abs().max().item()
        print(f"{arch}: transformers' GGUF loader gives the same logits (max diff {diff:.2e})")
        assert diff < 1e-4, f"{arch}: the GGUF as written does not load to the same model"


def main():
    torch.manual_seed(0)
    out = {"ids": IDS, "models": {}}
    for arch, (config_cls, model_cls, c) in MODELS.items():
        model = model_cls(config_cls(**c)).eval()
        sd = {name: weights(name, list(t.shape)) for name, t in model.state_dict().items()}
        if c["tie_word_embeddings"]:
            sd["lm_head.weight"] = sd["model.embed_tokens.weight"]
        model.load_state_dict(sd, strict=True)
        with torch.no_grad():
            logits = model(torch.tensor([IDS])).logits[0]
        factors = llama3_rope_factors(c) if c.get("rope_scaling") else None
        written = {k: v for k, v in sd.items() if not (c["tie_word_embeddings"] and k == "lm_head.weight")}
        check_with_transformers(arch, c, written, factors, logits)
        out["models"][arch] = {
            "config": c,
            "tensors": {name: list(t.shape) for name, t in written.items()},
            "rope_freqs": factors,
            "logits": [[round(float(x), 6) for x in row] for row in logits.tolist()],
        }
    os.makedirs(OUT, exist_ok=True)
    with open(os.path.join(OUT, "tiny.json"), "w") as f:
        json.dump(out, f, indent=1)
    print("wrote", os.path.join(OUT, "tiny.json"))


def models_dir():
    d = os.path.abspath(TESTDATA)
    while True:
        candidate = os.path.join(d, "runtime", "models")
        if os.path.isdir(os.path.join(candidate, "qwen3-1.7b-q8_0")):
            return candidate
        parent = os.path.dirname(d)
        if parent == d:
            raise SystemExit("no runtime/models/qwen3-1.7b-q8_0 above " + TESTDATA)
        d = parent


def real():
    from transformers import AutoTokenizer

    folder = os.path.join(models_dir(), "qwen3-1.7b-q8_0")
    name = "Qwen3-1.7B-Q8_0.gguf"
    tok = AutoTokenizer.from_pretrained(folder, gguf_file=name)
    # no <think>: the tokenizer transformers makes of the GGUF splits it
    prompt = "<|im_start|>user\nWhat is the capital of France? Answer in one word.<|im_end|>\n<|im_start|>assistant\n"
    ids = tok(prompt, add_special_tokens=False)["input_ids"]
    model = AutoModelForCausalLM.from_pretrained(folder, gguf_file=name, dtype=torch.float32).eval()
    with torch.no_grad():
        logits = model(torch.tensor([ids])).logits[0]
    top = []
    for row in logits:
        values, idx = row.topk(20)
        top.append([[int(i), round(float(v), 5)] for v, i in zip(values.tolist(), idx.tolist())])
    print("next token:", tok.decode([top[-1][0][0]]))
    out = {"model": name, "revision": "90862c4b9d2787eaed51d12237eafdfe7c5f6077", "prompt": prompt, "ids": ids,
           "top": top}
    with open(os.path.join(OUT, "real.json"), "w") as f:
        json.dump(out, f)
    print("wrote", os.path.join(OUT, "real.json"))


if __name__ == "__main__":
    if "--real" in sys.argv:
        real()
    else:
        main()
