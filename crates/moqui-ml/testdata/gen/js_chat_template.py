# The chat template fixture of crates/moqui-ml src/js (ec.ml.chat_template): Qwen3's real chat template (from
# runtime/models/qwen3-embedding-0.6b/tokenizer_config.json, embedded in the fixture so the test needs no model) rendered
# by transformers' apply_chat_template for a few conversations: a system prompt, thinking turns, tools and tool calls.
# Run: target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/js_chat_template.py
# CC0 1.0 Universal (see LICENSE.md).
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from transformers import AutoTokenizer

from common import TESTDATA

ROOT = os.path.abspath(os.path.join(TESTDATA, "..", "..", ".."))
tok = AutoTokenizer.from_pretrained(os.path.join(ROOT, "runtime", "models", "qwen3-embedding-0.6b"))

weather = {
    "type": "function",
    "function": {
        "name": "get_weather",
        "description": "The weather in a city, \"now\" or later — in °C.",
        "parameters": {
            "type": "object",
            "properties": {"city": {"type": "string"}, "days": {"type": "integer", "minimum": 0}},
            "required": ["city"],
        },
    },
}

conversations = [
    {
        "name": "system_and_user",
        "messages": [
            {"role": "system", "content": "You are terse."},
            {"role": "user", "content": "What is 2 + 2?"},
        ],
        "options": {"add_generation_prompt": True},
    },
    {
        "name": "thinking_history_no_think",
        "messages": [
            {"role": "user", "content": "Hi"},
            {"role": "assistant", "content": "<think>\nThe user greets.\n</think>\n\nHello!"},
            {"role": "user", "content": "Tell me a fact."},
        ],
        "options": {"add_generation_prompt": True, "enable_thinking": False},
    },
    {
        "name": "tools_and_calls",
        "messages": [
            {"role": "system", "content": "Use tools when needed."},
            {"role": "user", "content": "Weather in Paris?"},
            {
                "role": "assistant",
                "content": "",
                "tool_calls": [
                    {"type": "function", "function": {"name": "get_weather", "arguments": {"city": "Paris", "days": 2}}}
                ],
            },
            {"role": "tool", "content": "{\"temp\": 21.5}"},
            {"role": "tool", "content": "sunny"},
        ],
        "options": {"tools": [weather], "add_generation_prompt": True},
    },
    {
        "name": "reasoning_content_last",
        "messages": [
            {"role": "user", "content": "Why is the sky blue?"},
            {"role": "assistant", "content": "Rayleigh scattering.", "reasoning_content": "Short light scatters more."},
        ],
        "options": {},
    },
]

template = tok.chat_template
for c in conversations:
    o = c["options"]
    c["expected"] = tok.apply_chat_template(c["messages"], tokenize=False, **o)
    # as JavaScript source, keys in their order (the Rust test's JSON reader sorts them)
    c["js"] = "[" + json.dumps(c["messages"], ensure_ascii=False) + ", " + json.dumps(o, ensure_ascii=False) + "]"

out = os.path.join(TESTDATA, "js", "chat_template.json")
os.makedirs(os.path.dirname(out), exist_ok=True)
with open(out, "w") as f:
    json.dump({"template": template, "conversations": conversations}, f, indent=1, ensure_ascii=False)
    f.write("\n")
print(f"{out}: {len(conversations)} conversations", file=sys.stderr)
