# Audio analysis's expected values (crates/moqui-ml src/audio), computed by PyTorch, torchaudio, librosa and
# transformers' WhisperFeatureExtractor for a seeded synthetic signal. With --real, also the summary of Qwen3-ASR's
# features of target/ml-ref/audio/fox16k.wav for the opt-in test (needs runtime/models/qwen3-asr-0.6b).
# Run: target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/audio.py [--real]
# CC0 1.0 Universal (see LICENSE.md).
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import librosa
import numpy as np
import torch
import torchaudio
from transformers import WhisperFeatureExtractor

from common import TESTDATA, Fixture

fx = Fixture("audio")
rng = np.random.default_rng(1234)
t = np.arange(4000) / 16000.0
signal = 0.6 * np.sin(2 * np.pi * 440 * t) + 0.3 * np.sin(2 * np.pi * 3000 * t + 0.5) + 0.05 * rng.standard_normal(4000)
signal = fx.array("signal", signal)
st = torch.from_numpy(signal)
short = st[:1000]

# STFT: n_fft 64, hop 16, a periodic Hann of 48 padded to 64, centered with reflection; and uncentered, rectangular.
window = torch.hann_window(48)
spec = torch.stft(short, 64, hop_length=16, win_length=48, window=window, center=True, return_complex=True)
fx.array("stft_re", spec.real)
fx.array("stft_im", spec.imag)
fx.array("istft", torch.istft(spec, 64, hop_length=16, win_length=48, window=window, center=True, length=1000))
plain = torch.stft(short, 32, hop_length=8, center=False, return_complex=True, normalized=True)
fx.array("stft_plain_re", plain.real)
fx.array("stft_plain_im", plain.imag)

# The FFT of 50 samples and back.
spectrum = torch.fft.rfft(short[:50])
fx.array("rfft_re", spectrum.real)
fx.array("rfft_im", spectrum.imag)
fx.array("irfft", torch.fft.irfft(spectrum, n=50))

# Filter banks: torchaudio's (HTK, no norm; and a band), librosa's (Slaney scale and norm), torchaudio's Slaney.
fx.array("fb_htk", torchaudio.functional.melscale_fbanks(65, 0.0, 8000.0, 16, 16000, norm=None, mel_scale="htk"))
fx.array("fb_htk_band", torchaudio.functional.melscale_fbanks(65, 100.0, 6000.0, 16, 16000, mel_scale="htk"))
fx.array("fb_slaney", librosa.filters.mel(sr=16000, n_fft=128, n_mels=16, fmin=0.0, fmax=8000.0, htk=False, norm="slaney").T)
fx.array(
    "fb_slaney_torch",
    torchaudio.functional.melscale_fbanks(65, 0.0, 8000.0, 16, 16000, norm="slaney", mel_scale="slaney"),
)

# torchaudio's MelSpectrogram with its defaults but n_fft 128, hop 32, 16 mels.
fx.array("melspec", torchaudio.transforms.MelSpectrogram(sample_rate=16000, n_fft=128, hop_length=32, n_mels=16)(st))

# Whisper's features as Qwen3-ASR configures them (preprocessor_config.json): 128 mels, n_fft 400, hop 160, and the
# processor's padding=True, truncation=False (no padding to 30 s for one signal).
fe = WhisperFeatureExtractor(feature_size=128, sampling_rate=16000, hop_length=160, n_fft=400, chunk_length=30)
feats = fe(signal, sampling_rate=16000, padding=True, truncation=False, return_tensors="np")["input_features"][0]
fx.array("whisper", feats)
fx.save()

if "--real" in sys.argv:
    root = os.path.dirname(os.path.dirname(os.path.dirname(TESTDATA)))
    from transformers import AutoFeatureExtractor

    real_fe = AutoFeatureExtractor.from_pretrained(os.path.join(root, "runtime/models/qwen3-asr-0.6b"))
    wav, sr = librosa.load(os.path.join(root, "target/ml-ref/audio/fox16k.wav"), sr=None)
    assert sr == 16000
    real = real_fe(wav, sampling_rate=16000, padding=True, truncation=False, return_tensors="np")["input_features"][0]
    flat = real.reshape(-1)
    summary = {
        "shape": list(real.shape),
        "mean": float(flat.mean()),
        "std": float(flat.std()),
        "stride": 97,
        "samples": [round(float(v), 6) for v in flat[::97]],
    }
    with open(os.path.join(TESTDATA, "audio", "fox16k_whisper.json"), "w") as f:
        json.dump(summary, f)
        f.write("\n")
    print("fox16k:", summary["shape"], len(summary["samples"]), "samples", file=sys.stderr)
