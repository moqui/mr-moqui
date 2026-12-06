# Tokenizer fixtures (crates/moqui-ml src/tokenizer.rs):
# - testdata/tokenizer/tiny: a small byte-level BPE trained here with Qwen2's pipeline (vocab.json, merges.txt and a
#   tokenizer_config.json with added tokens, as Qwen3-ASR ships), the tokenizer.json transformers converts it to, and
#   the ids and texts transformers gives for each test string (tiny.json);
# - with --real, testdata/tokenizer/qwen3.json: the ids of the same strings from runtime/models/qwen3-asr-0.6b
#   (vocab.json and merges.txt) and runtime/models/qwen3-embedding-0.6b (tokenizer.json), for the opt-in test.
# Run: target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/tokenizer.py [--real]
# CC0 1.0 Universal (see LICENSE.md).
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from tokenizers import Regex, Tokenizer, decoders, models, normalizers, pre_tokenizers, trainers
from transformers import AutoTokenizer

from common import TESTDATA

QWEN2 = r"(?i:'s|'t|'re|'ve|'m|'ll|'d)|[^\r\n\p{L}\p{N}]?\p{L}+|\p{N}| ?[^\s\p{L}\p{N}]+[\r\n]*|\s*[\r\n]+|\s+(?!\S)|\s+"

STRINGS = [
    "Hello, world!",
    "The quick brown fox jumps over the lazy dog.",
    "Call me at 4:30 on 2026-12-06, ext. 12345.",
    "  leading and trailing spaces  ",
    "line one\nline two\r\n\n\ttabbed",
    "你好，世界！今天天气很好。",
    "日本語のテキストとカタカナ",
    "Emoji: 😀👍🏽 and flags 🇺🇸",
    "<|im_start|>user\nHi there<|im_end|>\n<|im_start|>assistant\n",
    "<|audio_start|><|audio_pad|><|audio_pad|><|audio_end|>language English<asr_text>hello",
    "don't won't I'M you'll they'd",
    "naïve café résumé, é decomposed",
    "Ünïcödé £100 €5 ½",
]

ADDED = ["<|endoftext|>", "<|im_start|>", "<|im_end|>", "<|audio_start|>", "<|audio_end|>", "<|audio_pad|>", "<asr_text>"]


def record(tok):
    out = []
    for s in STRINGS:
        plain = tok.encode(s, add_special_tokens=False)
        out.append(
            {
                "text": s,
                "ids": plain,
                "ids_special": tok.encode(s, add_special_tokens=True),
                "decoded": tok.decode(plain, skip_special_tokens=False),
                "decoded_skip": tok.decode(plain, skip_special_tokens=True),
            }
        )
    return out


def tiny():
    out = os.path.join(TESTDATA, "tokenizer", "tiny")
    os.makedirs(out, exist_ok=True)
    tok = Tokenizer(models.BPE())
    tok.normalizer = normalizers.NFC()
    tok.pre_tokenizer = pre_tokenizers.Sequence(
        [
            pre_tokenizers.Split(Regex(QWEN2), behavior="isolated"),
            pre_tokenizers.ByteLevel(add_prefix_space=False, use_regex=False),
        ]
    )
    tok.decoder = decoders.ByteLevel()
    corpus = STRINGS * 3 + [
        "the cat sat on the mat and the dog ran after the cat",
        "numbers 0 1 2 3 4 5 6 7 8 9 and words like hello there world",
        "中文的句子和日本語の文章",
    ]
    trainer = trainers.BpeTrainer(vocab_size=420, initial_alphabet=pre_tokenizers.ByteLevel.alphabet(), show_progress=False)
    tok.train_from_iterator(corpus, trainer)
    tok.model.save(out)
    vocab_size = tok.get_vocab_size()
    decoder = {}
    for i, content in enumerate(ADDED):
        decoder[str(vocab_size + i)] = {
            "content": content,
            "lstrip": False,
            "normalized": False,
            "rstrip": False,
            "single_word": False,
            "special": content != "<asr_text>",
        }
    config = {
        "add_bos_token": False,
        "add_prefix_space": False,
        "added_tokens_decoder": decoder,
        "bos_token": None,
        "clean_up_tokenization_spaces": False,
        "eos_token": "<|im_end|>",
        "errors": "replace",
        "model_max_length": 1024,
        "pad_token": "<|endoftext|>",
        "split_special_tokens": False,
        "tokenizer_class": "Qwen2Tokenizer",
        "unk_token": None,
    }
    with open(os.path.join(out, "tokenizer_config.json"), "w") as f:
        json.dump(config, f, indent=1)
        f.write("\n")
    hf = AutoTokenizer.from_pretrained(out)
    with open(os.path.join(TESTDATA, "tokenizer", "tiny.tokenizer.json"), "w") as f:
        f.write(hf.backend_tokenizer.to_str())
    with open(os.path.join(TESTDATA, "tokenizer", "tiny.json"), "w") as f:
        json.dump({"vocab_size": vocab_size, "cases": record(hf)}, f, ensure_ascii=False, indent=1)
        f.write("\n")
    print(f"tiny: {vocab_size} tokens, {len(ADDED)} added", file=sys.stderr)


def real():
    root = os.path.dirname(os.path.dirname(os.path.dirname(TESTDATA)))
    result = {}
    for name in ["qwen3-asr-0.6b", "qwen3-embedding-0.6b"]:
        tok = AutoTokenizer.from_pretrained(os.path.join(root, "runtime", "models", name))
        result[name] = record(tok)
        print(f"{name}: {type(tok).__name__}", file=sys.stderr)
    with open(os.path.join(TESTDATA, "tokenizer", "qwen3.json"), "w") as f:
        json.dump(result, f, ensure_ascii=False)
        f.write("\n")


tiny()
if "--real" in sys.argv:
    real()
