# The label prompt of qwen3_rerank.js (runtime/components/base/framework/ml), measured: 32 short texts over four label
# sets with clear gold labels (support routing, topic, sentiment, intent), each scored by runtime/models/qwen3-reranker-0.6b
# (f32, CPU) with a few Instruct and Query wordings; prints how often each picks the gold label and the margins. Not a
# fixture and not a test: run it again when the prompt is reconsidered. On 2026-12-06:
#   A  Classify the document by its topic, kind or intent / Does the document belong to the category: {label}?  27/32
#   B  Given a category, judge whether the document belongs to it / {label}                                       27/32
#   D  Classify the document by its topic, kind or intent / Is this document about {label}?                     28/32
#   G  Given a category, judge whether the document belongs to it / Does the document belong to the category: {label}?
#                                                                                                                30/32
# G, the script's default, also had the widest margins: best minus second P(yes) 0.095 (A 0.085), and 0.72 for a
# softmax over the labels' log-odds (A 0.65), the script's `scores_mode` `softmax`.
# Run: target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/qwen3_rerank_prompts.py
# CC0 1.0 Universal (see LICENSE.md).
import math
import os
import sys

import torch
from transformers import AutoModelForCausalLM, AutoTokenizer

REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))))
path = sys.argv[1] if len(sys.argv) > 1 else os.path.join(REPO, "runtime", "models", "qwen3-reranker-0.6b")
tok = AutoTokenizer.from_pretrained(path, padding_side="left")
model = AutoModelForCausalLM.from_pretrained(path, dtype=torch.float32).eval()
yes = tok.convert_tokens_to_ids("yes")
no = tok.convert_tokens_to_ids("no")
P = (
    "<|im_start|>system\nJudge whether the Document meets the requirements based on the Query and the Instruct "
    'provided. Note that the answer can only be "yes" or "no".<|im_end|>\n<|im_start|>user\n'
)
S = "<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n"


def score(items):
    rows = [
        tok.encode(P, add_special_tokens=False)
        + tok.encode(f"<Instruct>: {i}\n<Query>: {q}\n<Document>: {d}", add_special_tokens=False)
        + tok.encode(S, add_special_tokens=False)
        for i, q, d in items
    ]
    w = max(map(len, rows))
    ids = torch.full((len(rows), w), tok.pad_token_id)
    m = torch.zeros((len(rows), w), dtype=torch.long)
    for b, r in enumerate(rows):
        ids[b, w - len(r) :] = torch.tensor(r)
        m[b, w - len(r) :] = 1
    with torch.no_grad():
        l = model(input_ids=ids, attention_mask=m).logits[:, -1, :]
    return torch.stack([l[:, no], l[:, yes]], 1).log_softmax(1)[:, 1].exp().tolist()


SUPPORT = ["billing", "technical support", "sales", "spam"]
TOPIC = ["sports", "politics", "technology", "health", "weather"]
SENTIMENT = ["positive", "negative", "neutral"]
INTENT = ["question", "complaint", "praise", "request"]
CASES = [
    (SUPPORT, "billing", "My invoice shows a double charge for last month. Please refund the second payment."),
    (SUPPORT, "billing", "Why was my credit card charged $49 when I cancelled my subscription in May?"),
    (SUPPORT, "technical support", "The app crashes every time I open the settings page on Android 14."),
    (SUPPORT, "technical support", "I can't log in, the page just says error 500 after I enter my password."),
    (SUPPORT, "sales", "We'd like a quote for 200 seats of your enterprise plan for next quarter."),
    (SUPPORT, "sales", "Do you offer volume discounts if we buy licenses for our three offices?"),
    (SUPPORT, "spam", "Congratulations! You have won a free cruise, click here to claim your prize now!!!"),
    (SUPPORT, "spam", "Cheap watches and pills, best prices, visit our site today, limited offer."),
    (TOPIC, "sports", "The home team scored twice in extra time to win the championship final."),
    (TOPIC, "sports", "Il a couru le marathon en moins de trois heures dimanche dernier."),
    (TOPIC, "politics", "The senate passed the budget bill after a long debate over tax cuts."),
    (TOPIC, "politics", "Elections will be held in March after the prime minister resigned."),
    (TOPIC, "technology", "The new chip doubles battery life and runs machine learning models on the phone."),
    (TOPIC, "technology", "Die neue Version des Betriebssystems bringt ein schnelleres Dateisystem."),
    (TOPIC, "health", "Doctors recommend thirty minutes of walking a day to lower blood pressure."),
    (TOPIC, "health", "A new vaccine reduced hospital admissions for flu by half in the trial."),
    (TOPIC, "weather", "Heavy snow is expected tonight with temperatures falling to minus ten."),
    (TOPIC, "weather", "Il fait très beau aujourd'hui à Paris, avec un grand soleil."),
    (SENTIMENT, "positive", "I absolutely love this coffee maker, it makes the best espresso I've had."),
    (SENTIMENT, "positive", "The staff were friendly and the room was spotless. Would stay again!"),
    (SENTIMENT, "negative", "The package arrived broken and nobody answered my emails for a week."),
    (SENTIMENT, "negative", "Worst movie of the year, a total waste of two hours."),
    (SENTIMENT, "neutral", "The store opens at 9 am and closes at 6 pm on weekdays."),
    (SENTIMENT, "neutral", "The report has twelve pages and three appendices."),
    (INTENT, "question", "What time does the pharmacy on Main Street close on Sundays?"),
    (INTENT, "question", "How do I export my contacts to a CSV file?"),
    (INTENT, "complaint", "This is the third time my order has been late and I am very unhappy about it."),
    (INTENT, "complaint", "Your driver blocked my driveway for an hour and was rude when I asked him to move."),
    (INTENT, "praise", "Thank you so much, your support team fixed my problem in minutes. Great job!"),
    (INTENT, "praise", "Fantastic service at the front desk today, Maria was wonderful."),
    (INTENT, "request", "Please send me a copy of my last three invoices."),
    (INTENT, "request", "Could you change my delivery address to 12 Oak Road from next week?"),
]

VARIANTS = {
    "A (category question)": lambda l: (
        "Classify the document by its topic, kind or intent",
        f"Does the document belong to the category: {l}?",
    ),
    "B (label as query)": lambda l: ("Given a category, judge whether the document belongs to it", l),
    "D (about question)": lambda l: ("Classify the document by its topic, kind or intent", f"Is this document about {l}?"),
    "G (category question, category instruct)": lambda l: (
        "Given a category, judge whether the document belongs to it",
        f"Does the document belong to the category: {l}?",
    ),
}

for name, v in VARIANTS.items():
    ok = 0
    best_p = []
    margins_p = []
    margins_soft = []
    for labels, want, text in CASES:
        p = score([(*v(l), text) for l in labels])
        order = sorted(range(len(p)), key=lambda i: -p[i])
        ok += labels[order[0]] == want
        best_p.append(p[order[0]])
        margins_p.append(p[order[0]] - p[order[1]])
        logit = [math.log(max(x, 1e-12) / max(1 - x, 1e-12)) for x in p]
        z = [math.exp(x - max(logit)) for x in logit]
        soft = sorted((x / sum(z) for x in z), reverse=True)
        margins_soft.append(soft[0] - soft[1])
        if labels[order[0]] != want:
            print(f"    miss: {text[:50]!r} -> {labels[order[0]]} ({p[order[0]]:.3f}), gold {want} ({p[labels.index(want)]:.3f})")
    n = len(CASES)
    print(
        f"{name}: {ok}/{n} correct; mean best P(yes) {sum(best_p) / n:.3f}; mean margin P(yes) {sum(margins_p) / n:.3f};"
        f" mean margin of the softmax over log-odds {sum(margins_soft) / n:.3f}"
    )
