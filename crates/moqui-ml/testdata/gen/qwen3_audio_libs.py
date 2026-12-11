# The opt-in references of the audio libraries (framework ml/lib/audio_encoder.js and
# ml/lib/codec/qwen3_tts_tokenizer.js; plans/archive/Machine-Learning.md §2.1.3 Shared libraries, §2.3), made once with
# the reference environment from the real models, written as small JSON summaries to testdata/qwen3_audio/:
#
# - encoder.json: Qwen3-ASR-0.6B's audio tower on the Whisper features of testdata/audio/fogg16k.wav: the output's
#   shape, its mean and standard deviation, per token its mean, standard deviation and dot product with a fixed probe
#   vector (sin(0.37 * (i + 1))), and three whole rows; and the token counts of a few feature lengths.
# - codec.json: the 16 codebooks Qwen3-TTS-12Hz-0.6B-CustomVoice made for a short sentence in the voice "ryan" (caught
#   at its speech tokenizer's decode, more than 300 frames), and that decode's waveform: its length and RMS, an RMS
#   envelope per 80 ms and four windows of samples, one across the first 300-frame chunk's end.
#
# Needs runtime/models/qwen3-asr-0.6b and runtime/models/qwen3-tts-0.6b-customvoice; the speech (about 26 s of it) takes a few minutes
# on a CPU. Run: target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/qwen3_audio_libs.py [encoder] [codec]
# CC0 1.0 Universal (see LICENSE.md).
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import numpy as np
import torch

from common import TESTDATA, window_audio_encoder



def find_up(rel):
    """The first ancestor of the test data holding rel (a worktree finds the main checkout's models)."""
    d = TESTDATA
    while True:
        if os.path.exists(os.path.join(d, rel)):
            return os.path.join(d, rel)
        parent = os.path.dirname(d)
        if parent == d:
            raise SystemExit(f"no {rel} above {TESTDATA}")
        d = parent

OUT = os.path.join(TESTDATA, "qwen3_audio")
# long enough for more than one of the decoder's 300-frame chunks (24 s), so the reference's chunked decode, the
# transformer's 72-frame window and the stream's carried keys all run on the real weights
SENTENCE = (
    "Good afternoon, and thank you for calling. Your order shipped this morning from our warehouse in Denver, and it "
    "should arrive on Thursday before five in the evening. If nobody is home, the driver will leave the package at the "
    "front desk of your building. You can change the delivery address, pick a different day, or ask for a signature "
    "at any time from your account page, and we will send you a text message when the driver is close. Is there "
    "anything else I can help you with today?"
)
# (start, length) in samples; a negative start counts from the end. The third straddles the first chunk boundary.
WINDOWS = [(4800, 1200), (24000, 1200), (300 * 1920 - 600, 1200), (-3600, 1200)]


def r6(values):
    return [float(f"{float(v):.6g}") for v in np.asarray(values).reshape(-1)]


def save(name, value):
    os.makedirs(OUT, exist_ok=True)
    with open(os.path.join(OUT, name), "w") as f:
        json.dump(value, f, separators=(",", ":"))
        f.write("\n")
    print(f"{OUT}/{name}: {os.path.getsize(os.path.join(OUT, name))} bytes", file=sys.stderr)


def encoder():
    import librosa
    from qwen_asr import Qwen3ASRModel
    from qwen_asr.core.transformers_backend.processing_qwen3_asr import _get_feat_extract_output_lengths

    model = Qwen3ASRModel.from_pretrained(
        find_up("runtime/models/qwen3-asr-0.6b"), dtype=torch.float32, device_map="cpu"
    )
    tower = window_audio_encoder(model.model.thinker.audio_tower.eval())
    wav, sr = librosa.load(os.path.join(TESTDATA, "audio", "fogg16k.wav"), sr=None)
    assert sr == 16000
    fe = model.processor.feature_extractor
    feats = fe(wav, sampling_rate=16000, padding=True, truncation=False, return_attention_mask=True, return_tensors="pt")
    x = feats["input_features"][0]
    n = int(feats["attention_mask"][0].sum())
    with torch.inference_mode():
        out = tower(x[:, :n], feature_lens=torch.tensor([n])).last_hidden_state.numpy()
    probe = np.sin(0.37 * (np.arange(out.shape[1]) + 1)).astype(np.float32)
    rows = [0, out.shape[0] // 2, out.shape[0] - 1]
    lengths = [1, 5, 99, 100, 101, 546, 799, 800, 801, 1650, 3000]
    save(
        "encoder.json",
        {
            "frames": n,
            "shape": list(out.shape),
            "mean": float(out.mean()),
            "std": float(out.std()),
            "token_mean": r6(out.mean(1)),
            "token_std": r6(out.std(1)),
            "token_probe": r6(out @ probe),
            "rows": rows,
            "row_values": [r6(out[i]) for i in rows],
            "lengths": lengths,
            "tokens": [int(_get_feat_extract_output_lengths(torch.tensor(v))) for v in lengths],
        },
    )


def codec():
    from qwen_tts import Qwen3TTSModel

    tts = Qwen3TTSModel.from_pretrained(
        find_up("runtime/models/qwen3-tts-0.6b-customvoice"), dtype=torch.float32, device_map="cpu"
    )
    tok = tts.model.speech_tokenizer
    caught = {}
    decode = tok.decode

    def catch(encoded, *args, **kwargs):
        caught["codes"] = [np.asarray(e["audio_codes"].cpu() if hasattr(e["audio_codes"], "cpu") else e["audio_codes"]) for e in encoded]
        return decode(encoded, *args, **kwargs)

    tok.decode = catch
    torch.manual_seed(7)
    wavs, fs = tts.generate_custom_voice(text=SENTENCE, speaker="ryan", language="English")
    tok.decode = decode
    codes = caught["codes"][0]  # (T, 16)
    assert codes.ndim == 2 and codes.shape[1] == 16, codes.shape
    assert codes.shape[0] > 300, f"only {codes.shape[0]} frames: the sentence must make more than 300"
    # the decode on its own, as the test makes it: the codes alone
    again, fs2 = tok.decode([{"audio_codes": torch.from_numpy(codes)}])
    wav = np.asarray(again[0], dtype=np.float32)
    assert np.allclose(wav, np.asarray(wavs[0], dtype=np.float32), atol=1e-5)
    hop = 1920
    env = np.sqrt(np.mean(wav[: len(wav) // hop * hop].reshape(-1, hop) ** 2, axis=1))
    windows = []
    for start, length in WINDOWS:
        s = start if start >= 0 else len(wav) + start
        windows.append({"start": s, "samples": r6(wav[s : s + length])})
    save(
        "codec.json",
        {
            "sentence": SENTENCE,
            "speaker": "ryan",
            "rate": fs2,
            "frames": int(codes.shape[0]),
            "codes": codes.T.astype(int).tolist(),  # (16, T), codebook-major as the decoder takes them
            "length": int(len(wav)),
            "rms": float(np.sqrt(np.mean(wav**2))),
            "envelope": r6(env),
            "windows": windows,
        },
    )


if __name__ == "__main__":
    which = [a for a in sys.argv[1:] if not a.startswith("-")] or ["encoder", "codec"]
    if "encoder" in which:
        encoder()
    if "codec" in which:
        codec()
