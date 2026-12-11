# The opt-in reference of ml/qwen3_tts.js (plans/archive/Machine-Learning.md §2.1.3, §2.6; D32): what
# Qwen3-TTS-12Hz-0.6B-CustomVoice computes for a short sentence in the voice "ryan", made once with the reference
# environment and written as a small JSON summary to testdata/qwen3_audio/tts.json:
#
# - a sampled run (torch seed 7): its codes for the first FRAMES frames, and the raw logits the reference computed on
#   the way to each (before its repetition penalty and suppression), the top five of each: the talker's codec head for
#   codebook 0 and the code predictor's heads for codebooks 1 to 15. Each step's logits depend only on the codes before
#   it, so a script fed the same codes (teacher forcing) must give the same logits whatever its sampler.
# - a greedy run (do_sample and subtalker_dosample off, the repetition penalty kept): its first GREEDY frames.
#
# MOQUI_ML_TTS_MODEL names another model of runtime/models (qwen3-tts-1.7b-customvoice), written to tts-<model>.json.
# Needs runtime/models/qwen3-tts-0.6b-customvoice. Run:
#   target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/qwen3_tts.py
# CC0 1.0 Universal (see LICENSE.md).
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import numpy as np
import torch

from common import TESTDATA
from qwen3_audio_libs import find_up

OUT = os.path.join(TESTDATA, "qwen3_audio")
MODEL = os.environ.get("MOQUI_ML_TTS_MODEL") or "qwen3-tts-0.6b-customvoice"
REFERENCE = "tts.json" if MODEL == "qwen3-tts-0.6b-customvoice" else f"tts-{MODEL}.json"
SENTENCE = "Hello, this is a test of the built-in voice."
SPEAKER = "ryan"
LANGUAGE = "English"
FRAMES = 24
GREEDY = 24


def r6(values):
    return [float(f"{float(v):.6g}") for v in np.asarray(values).reshape(-1)]


def top5(row):
    values, ids = torch.topk(row.float(), 5)
    return {"ids": ids.tolist(), "values": r6(values)}


def main():
    from qwen_tts import Qwen3TTSModel

    tts = Qwen3TTSModel.from_pretrained(
        find_up(f"runtime/models/{MODEL}"), dtype=torch.float32, device_map="cpu"
    )
    talker = tts.model.talker
    heads = []
    groups = [[] for _ in range(len(talker.code_predictor.lm_head))]
    hooks = [talker.codec_head.register_forward_hook(lambda m, i, o: heads.append(o[0, -1].detach().clone()))]
    for g, head in enumerate(talker.code_predictor.lm_head):
        hooks.append(head.register_forward_hook(lambda m, i, o, g=g: groups[g].append(o[0, -1].detach().clone())))
    caught = {}
    decode = tts.model.speech_tokenizer.decode

    def catch(encoded, *args, **kwargs):
        caught["codes"] = np.asarray(encoded[0]["audio_codes"].cpu())
        return decode(encoded, *args, **kwargs)

    tts.model.speech_tokenizer.decode = catch
    torch.manual_seed(7)
    tts.generate_custom_voice(text=SENTENCE, speaker=SPEAKER, language=LANGUAGE, max_new_tokens=FRAMES + 1)
    sampled = caught["codes"][:FRAMES]
    assert sampled.shape == (FRAMES, 16), sampled.shape
    steps = []
    for f in range(FRAMES):
        steps.append({"head": top5(heads[f]), "groups": [top5(groups[g][f]) for g in range(len(groups))]})
    for h in hooks:
        h.remove()
    tts.generate_custom_voice(
        text=SENTENCE,
        speaker=SPEAKER,
        language=LANGUAGE,
        do_sample=False,
        subtalker_dosample=False,
        max_new_tokens=GREEDY,
    )
    greedy = caught["codes"][:GREEDY]
    tts.model.speech_tokenizer.decode = decode
    os.makedirs(OUT, exist_ok=True)
    with open(os.path.join(OUT, REFERENCE), "w") as f:
        json.dump(
            {
                "sentence": SENTENCE,
                "speaker": SPEAKER,
                "language": LANGUAGE.lower(),
                "sampled": sampled.astype(int).tolist(),
                "steps": steps,
                "greedy": greedy.astype(int).tolist(),
            },
            f,
            separators=(",", ":"),
        )


if __name__ == "__main__":
    main()
