# The opt-in reference of the speech to text script (framework ml/qwen3_asr.js; plans/archive/Machine-Learning.md
# §2.1.3, §2.6, D32), made once with the reference environment from the real model and written to
# testdata/qwen3_asr/reference.json: for testdata/audio/fogg16k.wav (16 kHz) and tts_ryan.wav (24 kHz, resampled
# by librosa as the reference does), qwen_asr's transcription on the CPU at f32 with greedy decoding (its own default),
# with the language detected and forced to English: the prompt's token ids (the audio pads as a count), the generated
# token ids, the raw decoded text, and the parsed language and text.
#
# Needs runtime/models/qwen3-asr-0.6b. Run: target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/qwen3_asr.py
# MOQUI_ML_ASR_MODEL names another model of runtime/models (qwen3-asr-1.7b), written to reference-<model>.json.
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


AUDIO_PAD = 151676
MODEL = os.environ.get("MOQUI_ML_ASR_MODEL") or "qwen3-asr-0.6b"
REFERENCE = "reference.json" if MODEL == "qwen3-asr-0.6b" else f"reference-{MODEL}.json"


def runs(ids):
    """The prompt ids with the audio pads as one entry: [before, count, after]."""
    ids = [int(i) for i in ids]
    first = ids.index(AUDIO_PAD)
    last = len(ids) - 1 - ids[::-1].index(AUDIO_PAD)
    return {"before": ids[:first], "pads": last - first + 1, "after": ids[last + 1 :]}


def main():
    import librosa
    from qwen_asr import Qwen3ASRModel
    from qwen_asr.inference.utils import normalize_audio_input, parse_asr_output

    model = Qwen3ASRModel.from_pretrained(
        find_up(f"runtime/models/{MODEL}"), dtype=torch.float32, device_map="cpu", max_new_tokens=512
    )
    window_audio_encoder(model.model.thinker.audio_tower)
    out = {}
    for name in ["fogg16k.wav", "tts_ryan.wav"]:
        path = os.path.join(TESTDATA, "audio", name)
        wav = normalize_audio_input(path)
        entry = {"samples": int(wav.shape[0])}
        for label, language in [("auto", None), ("english", "English")]:
            prompt = model._build_text_prompt(context="", force_language=language)
            inputs = model.processor(text=[prompt], audio=[wav], return_tensors="pt", padding=True)
            inputs = inputs.to(model.model.device).to(model.model.dtype)
            with torch.inference_mode():
                result = model.model.generate(**inputs, max_new_tokens=512)
            prompt_len = inputs["input_ids"].shape[1]
            generated = result.sequences[0, prompt_len:].tolist()
            raw = model.processor.batch_decode(
                result.sequences[:, prompt_len:], skip_special_tokens=True, clean_up_tokenization_spaces=False
            )[0]
            lang, text = parse_asr_output(raw, user_language=language)
            whole = model.transcribe(audio=(wav, 16000), language=language)[0]
            assert whole.text == text, (whole.text, text)
            entry[label] = {
                "prompt": runs(inputs["input_ids"][0].tolist()),
                "generated": [int(i) for i in generated],
                "raw": raw,
                "language": lang,
                "text": text,
            }
            print(f"{name} {label}: {lang!r} {text!r}", file=sys.stderr)
        out[name] = entry
    path = os.path.join(TESTDATA, "qwen3_asr", REFERENCE)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        json.dump(out, f, indent=1, ensure_ascii=False)
        f.write("\n")
    print(f"{path}: {os.path.getsize(path)} bytes", file=sys.stderr)


if __name__ == "__main__":
    main()
