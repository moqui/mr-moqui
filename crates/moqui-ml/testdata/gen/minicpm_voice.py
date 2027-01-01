#!/usr/bin/env python3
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
"""What MiniCPM-o 5.5's makers' code gives for its voice, for tests/minicpm_voice.rs.

Writes testdata/minicpm_o/voice.json: the speech tokens of a sentence said twice, the mel frames and samples their streaming Token2wav makes of them in
the voice of the published prompt cache, and the speech tokens their speech decoder makes of a text whose hidden states are
made up. Every random number is a formula that the test repeats.

Needs torch, torchaudio, transformers, numpy, scipy, soundfile, onnxruntime, pyyaml, tqdm, and two of the makers' packages as directories, run on the CPU:

  minicpm_voice.py UTILS CODE GGUF

UTILS is `src` of the package minicpmo-utils 2.0.7, CODE the parent of a package `minicpmo` with the Python files of
openbmb/MiniCPM-o-5_5, and GGUF the published files of openbmb/MiniCPM-o-5_5-gguf.
"""
import json
import math
import os
import sys
import types

import numpy as np
import torch
import torch._dynamo  # noqa: F401  (it looks for modules that are stood in for below)

UTILS, CODE, GGUF = sys.argv[1:4]
HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(os.path.dirname(HERE), "minicpm_o")

# what their modules import and this does not use
for name in ("s3tokenizer", "hyperpyyaml"):
    sys.modules[name] = types.ModuleType(name)
sys.modules["hyperpyyaml"].load_hyperpyyaml = None
einops = types.ModuleType("einops")
einops.pack = lambda tensors, _: (torch.cat(tensors, 1), None)
einops.repeat = lambda x, _, t: x[:, :, None].expand(-1, -1, t)
einops.rearrange = None
sys.modules["einops"] = einops
# their packages' own __init__ import all the rest
for name in ("stepaudio2", "stepaudio2.cosyvoice2", "stepaudio2.cosyvoice2.flow", "stepaudio2.cosyvoice2.transformer",
             "stepaudio2.cosyvoice2.utils", "stepaudio2.causal_vocoder", "stepaudio2.flashcosyvoice",
             "stepaudio2.flashcosyvoice.modules", "stepaudio2.flashcosyvoice.utils"):
    package = types.ModuleType(name)
    package.__path__ = [os.path.join(UTILS, *name.split("."))]
    sys.modules[name] = package
for name, member in (("stepaudio2.flashcosyvoice.modules.hifigan", "HiFTGenerator"),
                     ("stepaudio2.flashcosyvoice.utils.audio", "mel_spectrogram")):
    sys.modules[name] = types.ModuleType(name)
    setattr(sys.modules[name], member, None)
torch.compile = lambda *a, **k: a[0] if a and callable(a[0]) else (lambda fn: fn)

from stepaudio2 import token2wav as makers  # noqa: E402
from torch.nn.utils import parametrize  # noqa: E402
from transformers import PreTrainedTokenizerFast  # noqa: E402

sys.path.insert(0, CODE)
from minicpmo import configuration_minicpmo as configuration  # noqa: E402
from minicpmo import modeling_minicpmo as modeling  # noqa: E402
from minicpmo import utils as duplex  # noqa: E402

STEPS, DEPTH = 5, 16
# "Let me look that up for you.", as the whole model said it
SAID = [1462, 2031, 6202, 4403, 1152, 4070, 4823, 6094, 3475, 4754, 1815, 1977, 130, 5111, 135, 2216, 3323, 2166, 6537, 6534,
        3872, 5426, 2753, 224, 200, 2777, 3495, 4215, 4218, 4218, 4137, 3894]
PROMPT = 302


def gguf(path):
    """The tensors of a GGUF file as torch's, by name."""
    import struct

    with open(path, "rb") as f:
        def read(kind):
            return struct.unpack("<" + kind, f.read(struct.calcsize("<" + kind)))[0]

        def text():
            return f.read(read("Q")).decode("utf-8")

        def value(kind):
            if kind == 8:
                return text()
            if kind == 9:
                inner, n = read("I"), read("Q")
                return [value(inner) for _ in range(n)]
            return read({0: "B", 1: "b", 2: "H", 3: "h", 4: "I", 5: "i", 6: "f", 7: "?", 10: "Q", 11: "q", 12: "d"}[kind])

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
            infos.append((name, [read("Q") for _ in range(read("I"))], read("I"), read("Q")))
        align = meta.get("general.alignment", 32)
        base = (f.tell() + align - 1) // align * align
        out = {}
        for name, dims, kind, offset in infos:
            dtype = {0: np.float32, 1: np.float16}[kind]
            f.seek(base + offset)
            data = np.frombuffer(f.read(int(np.prod(dims)) * dtype().itemsize), dtype).astype(np.float32)
            out[name] = torch.from_numpy(data.reshape(dims[::-1]).copy())
        return out


def part(name):
    return gguf(os.path.join(GGUF, "token2wav-gguf", name + ".gguf"))


def noise(n, seed):
    """`n` numbers in 0 to 1: the fraction of 43758.5453 sin(12.9898 (i + seed))."""
    at = np.sin((np.arange(n, dtype=np.float64) + seed) * 12.9898) * 43758.5453
    return at - np.floor(at)


def token2wav():
    flow = makers.CausalMaskedDiffWithXvec(
        input_size=512, output_size=80, spk_embed_dim=192, vocab_size=6561,
        encoder=makers.UpsampleConformerEncoderV2(
            input_size=512, output_size=512, input_layer="linear", pre_lookahead_len=3, num_blocks=6, num_up_blocks=4,
            up_stride=2, up_scale_factor=2, attention_heads=8, pos_enc_layer_type="rel_pos_espnet",
            selfattention_layer_type="rel_selfattn", key_bias=True, linear_units=2048),
        decoder=makers.CausalConditionalCFM(inference_cfg_rate=0.7, estimator=makers.DiT(
            in_channels=320, out_channels=80, mlp_ratio=4.0, depth=DEPTH, num_heads=8, head_dim=64, hidden_size=512)))
    state = dict(part("flow_extra"))
    state |= {"encoder." + k: v for k, v in part("encoder").items()}
    state |= {"decoder." + k: v for k, v in part("flow_matching").items()}
    found = flow.load_state_dict(state, strict=False)
    assert not found.missing_keys and not found.unexpected_keys, found
    flow.eval()
    flow.decoder.rand_noise = torch.from_numpy(noise(80 * 1000, 1.0).reshape(1, 1000, 80) * 2 - 1).transpose(1, 2).float()

    hift = makers.CausalHiFTGenerator(
        in_channels=80, base_channels=512, nb_harmonics=8, sampling_rate=24000, nsf_alpha=0.1, nsf_sigma=0.003,
        nsf_voiced_threshold=10, upsample_rates=[8, 5, 3], upsample_kernel_sizes=[16, 11, 7],
        istft_params={"n_fft": 16, "hop_len": 4}, resblock_kernel_sizes=[3, 7, 11],
        resblock_dilation_sizes=[[1, 3, 5]] * 3, source_resblock_kernel_sizes=[7, 7, 11],
        source_resblock_dilation_sizes=[[1, 3, 5]] * 3, lrelu_slope=0.1, audio_limit=0.99, conv_pre_look_right=4,
        f0_predictor=makers.CausalConvRNNF0Predictor(num_class=1, in_channels=80, cond_channels=512))
    for module in list(hift.modules()):
        if parametrize.is_parametrized(module):
            parametrize.remove_parametrizations(module, "weight")
    found = hift.load_state_dict(part("causal_hift"), strict=False)
    assert not found.missing_keys and not found.unexpected_keys, found
    hift.eval()
    frames = 400
    hift.m_source.l_sin_gen.sine_waves = torch.from_numpy(noise(frames * 480 * 9, 7.0).reshape(1, -1, 9)).float()

    t = makers.Token2wav.__new__(makers.Token2wav)
    t.n_timesteps, t.device, t.float16 = STEPS, torch.device("cpu"), False
    t.vocoder_device = t.device
    t.flow, t.hift, t.bounded_vocoder = flow, hift, makers.BoundedVocoder(hift)
    t.sample_rate, t.hop_samples, t.vocoder_delay_frames, t.source_cache_len = 24000, 480, 8, 8 * 480
    return t


def prompt(t):
    """The published cache of the voice as their Token2wav holds its own."""
    c = {k.split(".")[1]: v for k, v in part("prompt_cache").items()}
    att, cnn = c["estimator_att_cache"], c["estimator_cnn_cache"]
    # (2, steps * depth * heads, frames, 128) and (2, steps * depth, 2, 1024)
    att = att.reshape(2, STEPS, DEPTH, 8, PROMPT, 128).permute(1, 2, 0, 3, 4, 5)
    cnn = cnn.reshape(2, STEPS, DEPTH, 2, 1024).permute(1, 2, 0, 4, 3)
    return {"conformer_cnn_cache": c["conformer_cnn_cache"].transpose(1, 2), "conformer_att_cache": c["conformer_att_cache"][:, None],
            "estimator_cnn_cache": cnn, "estimator_att_cache": att}, c["spk_cb"].reshape(1, 192)


def ordered(t, cache):
    """How far each layer's and step's cached keys and inputs are from a layer norm's output under that layer's own
    norm: near nothing only where the cache is ordered as `prompt` reads it."""
    worst = 0.0
    times = 1 - torch.cos(torch.linspace(0, 1, STEPS + 1) * 0.5 * torch.pi)
    for step in range(STEPS):
        c = t.flow.decoder.estimator.t_embedder(times[step : step + 1])[:, None]
        for i, block in enumerate(t.flow.decoder.estimator.blocks):
            keys = cache["estimator_att_cache"][step, i, ..., :64]
            keys = (keys - block.attn.k_norm.bias) / block.attn.k_norm.weight
            shift, scale = block.adaLN_modulation(c).chunk(9, dim=-1)[6:8]
            seen = (cache["estimator_cnn_cache"][step, i, :, :512].transpose(1, 2) - shift) / (1 + scale)
            worst = max(worst, float(keys.mean(-1).abs().max()), float((seen.std(-1, correction=0) - 1).abs().max()))
    return worst


def speak(t, cache, speaker, tokens):
    """The mel frames and the samples of a turn's speech tokens, streamed as their full duplex mode does it."""
    policy = duplex.T2WFlushPolicy(first_flush_min=None, short_turn_pad_to=0, left_pad_non_final_to_1s=False,
                                   flush_empty_final_chunk=False, arm_mel_floor_mode="on_reset")
    t.cache = {"voice": (None, None, speaker, torch.zeros(1, PROMPT, 80), None)}
    t._stream_prompt, t.stream_cache = "voice", dict(cache)
    t.prefix_mel_floor_frames = policy.mel_flat_frames
    t.prefix_wave_notch = duplex.t2w_notch_spec(policy.silence_prefix, policy.seam_notch_half_ms)
    t.bounded_vocoder.reset()
    t.hift_cache_dict = t.bounded_vocoder.cache
    t.hift_cache_dict["first_chunk"] = torch.ones(1, dtype=torch.long)
    t.hift_cache_dict["gate_pos"] = torch.zeros(1, dtype=torch.long)
    mels = []
    inside = t._apply_prefix_mel_floor

    def flattened(mel):
        mels.append(inside(mel).clone())
        return mels[-1]

    t._apply_prefix_mel_floor = flattened
    left = [duplex.T2W_SILENCE_TOKEN] * policy.silence_prefix + tokens
    sound = []
    while len(left) >= 28:
        sound.append(torch.from_numpy(t.stream(left[:28], return_waveform=True)[0]))
        left = left[25:]
    sound.append(torch.from_numpy(t.stream(left, last_chunk=True, return_waveform=True)[0]))
    return torch.cat(mels, 2)[0], [len(s) for s in sound], torch.cat(sound)


def talker():
    config = json.load(open(os.path.join(CODE, "minicpmo", "config.json")))["tts_config"]
    config["attn_implementation"] = "eager"
    model = modeling.MiniCPMTTS(configuration.MiniCPMTTSConfig(**config), None)
    for module in list(model.modules()):
        if parametrize.is_parametrized(module):
            parametrize.remove_parametrizations(module, "weight")
    g = gguf(os.path.join(GGUF, "tts/MiniCPM-o-5_5-tts-F16.gguf"))
    names = {"attn_norm": "input_layernorm", "ffn_norm": "post_attention_layernorm", "attn_q": "self_attn.q_proj",
             "attn_k": "self_attn.k_proj", "attn_v": "self_attn.v_proj", "attn_output": "self_attn.o_proj",
             "ffn_gate": "mlp.gate_proj", "ffn_up": "mlp.up_proj", "ffn_down": "mlp.down_proj"}
    state = {}
    for name, value in g.items():
        if name.startswith("blk."):
            _, i, rest = name.split(".", 2)
            name = f"model.layers.{i}.{names[rest.removesuffix('.weight')]}.weight"
        state[{"output_norm.weight": "model.norm.weight", "token_embd.weight": "model.embed_tokens.weight"}.get(name, name)] = value
    # it turns a head's halves and this file, as llama.cpp's, has a head's pairs beside each other
    for name in state:
        if name.endswith(("q_proj.weight", "k_proj.weight")):
            state[name] = state[name].reshape(12, 32, 2, 768).transpose(1, 2).reshape(768, 768)
    found = model.load_state_dict(state, strict=False)
    assert not [k for k in found.missing_keys if "embed_tokens" not in k], found
    print("not taken:", found.unexpected_keys)
    return model.eval().float()


def decide(model, units):
    """The speech tokens of each unit's text, the likeliest one each time."""
    torch.multinomial = lambda p, num_samples: p.argmax(-1, keepdim=True)
    host = types.SimpleNamespace(model=types.SimpleNamespace(tts=model), device="cpu", tts_temperature=torch.tensor([0.8]),
                                 tts_repetition_penalty=1.05, tts_text_start_pos=0, tts_past_key_values=None)
    out, at = [], 0
    for i, ids in enumerate(units):
        hidden = torch.from_numpy(noise(len(ids) * 2048, 100.0 + at).reshape(len(ids), 1, 1, 2048) * 2 - 1).float()
        at += len(ids) * 2048
        last = i + 1 == len(units)
        condition = duplex.build_tts_condition(host.model, [(t, h, False) for t, h in zip(ids, hidden)], end_of_turn=last)
        out.append(duplex.generate_tts_chunk(host, condition, end_of_turn=last, max_new_token=26)[0].reshape(-1).tolist())
    return out


def rounded(x):
    return [round(float(v), 5) for v in x]


if __name__ == "__main__":
    with torch.inference_mode():
        t = token2wav()
        cache, speaker = prompt(t)
        assert ordered(t, cache) < 1e-3
        tokens = SAID * 2
        mel, chunks, sound = speak(t, cache, speaker, tokens)
        tokenizer = PreTrainedTokenizerFast(tokenizer_file=os.path.join(CODE, "minicpmo", "tokenizer.json"))
        text = ["Good morning, how", " can I help you with", " your order today?"]
        units = [tokenizer.encode(part, add_special_tokens=False) for part in text]
        made = decide(talker(), units)
        with open(os.path.join(OUT, "voice.json"), "w") as f:
            json.dump({"tokens": tokens, "frames": mel.shape[1], "mel": {str(i): rounded(mel[::9, i]) for i in range(0, mel.shape[1], 7)},
                       "chunks": chunks, "samples": rounded(sound[::97]), "units": units, "speech": made}, f, separators=(",", ":"))
            f.write("\n")
        print(mel.shape, float(mel.mean()), chunks, float(sound.abs().max()), units, made)
        if os.environ.get("WAV"):
            from scipy.io import wavfile
            wavfile.write(os.environ["WAV"], 24000, (sound.numpy() * 32767).astype(np.int16))
