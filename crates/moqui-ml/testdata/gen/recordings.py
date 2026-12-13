# The speech recordings the opt-in tests and references hear, made once and committed to testdata/audio/ (see its
# NOTICE):
#
# - fogg16k.wav: a sentence of LibriVox's public domain reading of Jules Verne's "Around the World in Eighty Days"
#   (Towle's translation; version 0908, section 01, read by Alex Foster) from 25.30 s to 35.00 s: "Mr. Phileas Fogg lived, in 1872, at No. 7,
#   Saville Row, Burlington Gardens, the house in which Sheridan died in 1814." 16 kHz mono 16-bit, resampled by
#   librosa from the 64 kbit/s MP3 of
#   https://archive.org/download/around_the_world_in_eighty_days_0908_librivox/80days_01_verne_64kb.mp3
# - tts_ryan.wav: Qwen3-TTS-12Hz-0.6B-CustomVoice speaking TTS_TEXT in the voice "ryan" (torch seed 7), 24 kHz mono
#   16-bit (needs runtime/models/qwen3-tts-0.6b-customvoice).
#
# Run: target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/recordings.py [<section 01's mp3>] [fogg] [ryan]
# (fogg needs the mp3; with neither named, both are made).
# CC0 1.0 Universal (see LICENSE.md).
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import numpy as np
import soundfile as sf

from common import TESTDATA

OUT = os.path.join(TESTDATA, "audio")
FOGG_START, FOGG_END = 25.30, 35.00
TTS_TEXT = "Hello, this is the built-in voice of the server. Your meeting starts in five minutes."


def fogg(mp3):
    import librosa

    y, _ = librosa.load(mp3, sr=16000, mono=True, offset=FOGG_START, duration=FOGG_END - FOGG_START)
    sf.write(os.path.join(OUT, "fogg16k.wav"), y, 16000, subtype="PCM_16")
    print("fogg16k.wav:", len(y), "samples", file=sys.stderr)


def ryan():
    import torch
    from qwen_tts import Qwen3TTSModel

    root = os.path.abspath(os.path.join(TESTDATA, "..", "..", ".."))
    tts = Qwen3TTSModel.from_pretrained(
        os.path.join(root, "runtime/models/qwen3-tts-0.6b-customvoice"), dtype=torch.float32, device_map="cpu"
    )
    torch.manual_seed(7)
    wavs, fs = tts.generate_custom_voice(text=TTS_TEXT, speaker="ryan", language="English")
    wav = np.asarray(wavs[0], dtype=np.float32)
    sf.write(os.path.join(OUT, "tts_ryan.wav"), wav, fs, subtype="PCM_16")
    print("tts_ryan.wav:", len(wav), "samples at", fs, file=sys.stderr)


if __name__ == "__main__":
    args = sys.argv[1:]
    mp3 = next((a for a in args if a.endswith(".mp3")), None)
    which = [a for a in args if a in ("fogg", "ryan")] or ["fogg", "ryan"]
    if "fogg" in which:
        if mp3 is None:
            raise SystemExit("fogg needs section 01's mp3")
        fogg(mp3)
    if "ryan" in which:
        ryan()
