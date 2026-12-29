# llama.cpp's references for a Qwen4 GGUF (tests/qwen4.rs, plans/archive/Qwen4-Metal.md), asked of a running llama-server: the
# two short prompts' greedy tokens and top 5 log probabilities, printed as the test's constants, and for the long ones
# testdata/qwen4/long_<tokens>_<quant>.json (the prompt stays in long_<tokens>.json).
# Run: <llama.cpp>/build/bin/llama-server -m <body.gguf> -c 16384 --port 8099 ..., then
#   python3 -I crates/moqui-ml/testdata/gen/qwen4_llama.py UD-IQ4_NL "Metal, f16 cache, llama.cpp e43fe3b" [short|long]
# CC0 1.0 Universal (see LICENSE.md).
import json
import os
import sys
import urllib.request

TESTDATA = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "qwen4")
URL = os.environ.get("LLAMA_SERVER", "http://127.0.0.1:8099")

SHORT = {
    "The capital of France is": [760, 6511, 314, 9338, 369],
    "def fibonacci(n): ...": [727, 73111, 1393, 1590, 198, 262, 4071, 5423, 279, 307, 7324, 76938, 1324, 71483, 198],
}


def ask(prompt, n):
    body = {
        "prompt": prompt,
        "n_predict": n,
        "temperature": 0,
        "samplers": ["temperature"],
        "n_probs": 5,
        "cache_prompt": False,
        "return_tokens": True,
        "ignore_eos": True,
    }
    req = urllib.request.Request(f"{URL}/completion", json.dumps(body).encode(), {"Content-Type": "application/json"})
    with urllib.request.urlopen(req, timeout=3600) as r:
        out = json.load(r)
    steps = [
        [[p["id"], p["logprob"]] for p in step["top_logprobs"]] for step in out["completion_probabilities"]
    ]
    return out["tokens"], steps, out["timings"]


def main():
    quant, how = sys.argv[1], sys.argv[2]
    which = sys.argv[3] if len(sys.argv) > 3 else "all"
    if which in ("all", "short"):
        for name, prompt in SHORT.items():
            tokens, steps, _ = ask(prompt, 12)
            print(f"{name}\n  generated: {tokens}\n  top: {[(i, round(p, 4)) for i, p in steps[0]]}")
            margins = [round(s[0][1] - s[1][1], 3) for s in steps]
            print(f"  each step's lead over the next: {margins}")
    if which in ("all", "long"):
        for n in (3000, 12000):
            with open(os.path.join(TESTDATA, f"long_{n}.json")) as f:
                prompt = json.load(f)["prompt"]
            tokens, steps, t = ask(prompt, 32)
            out = {
                "about": f"llama.cpp's 32 greedy tokens after long_{n}.json's prompt (generated) with each step's top "
                f"5 (steps), the first step's also as top, on {quant}. {how}.",
                "top": steps[0],
                "generated": tokens,
                "steps": steps,
            }
            path = os.path.join(TESTDATA, f"long_{n}_{quant.lower()}.json")
            with open(path, "w") as f:
                json.dump(out, f)
                f.write("\n")
            print(f"{path}: prompt {t['prompt_per_second']:.0f} tok/s, decode {t['predicted_per_second']:.1f} tok/s")


main()
