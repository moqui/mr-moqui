# References for the Qwen3 text model scripts (runtime/components/base/framework/ml: lib/transformer.js,
# qwen3_embed.js, qwen3_rerank.js; tests/qwen3_text.rs):
# - testdata/qwen3_text/tokenizer.json: the tiny byte-level BPE of testdata/tokenizer with the tokens "yes" and "no"
#   and Qwen3-Embedding's post-processor (every text ends with <|endoftext|>);
# - testdata/qwen3_text/tiny.json: a tiny Qwen3 config, the tensor names and shapes of an embedder (no `model.`
#   prefix, as Qwen3-Embedding) and a reranker (Qwen3ForCausalLM, tied), whose values the test makes with the same
#   hash as weights() here, and what transformers computes on them: embeddings of a few texts and P(yes) of the
#   reranker's prompts;
# - with --real, testdata/qwen3_text/real.json: runtime/models/qwen3-embedding-0.6b's vectors for a few queries and
#   documents (sentence-transformers, f32, CPU) and runtime/models/qwen3-reranker-0.6b's P(yes) for a few pairs and
#   for a classification by labels (the model card's transformers code, f32, CPU), for the opt-in tests.
# Run: target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/qwen3_text.py [--real]
# CC0 1.0 Universal (see LICENSE.md).
import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import numpy as np
import torch
from tokenizers import Tokenizer
from transformers import Qwen3Config, Qwen3ForCausalLM, Qwen3Model

from common import TESTDATA

OUT = os.path.join(TESTDATA, "qwen3_text")
REPO = os.path.dirname(os.path.dirname(os.path.dirname(TESTDATA)))
MODELS = os.path.join(REPO, "runtime", "models")

TASK = "Given a web search query, retrieve relevant passages that answer the query"
PREFIX = (
    "<|im_start|>system\nJudge whether the Document meets the requirements based on the Query and the Instruct "
    'provided. Note that the answer can only be "yes" or "no".<|im_end|>\n<|im_start|>user\n'
)
SUFFIX = "<|im_end|>\n<|im_start|>assistant\n<think>\n\n</think>\n\n"
LABEL_TASK = "Given a category, judge whether the document belongs to it"
YES_NO_TASK = "Answer the query about the document with yes or no"

TINY = {
    "architectures": ["Qwen3ForCausalLM"],
    "model_type": "qwen3",
    "vocab_size": 430,
    "hidden_size": 32,
    "intermediate_size": 48,
    "num_hidden_layers": 2,
    "num_attention_heads": 4,
    "num_key_value_heads": 2,
    "head_dim": 16,
    "hidden_act": "silu",
    "max_position_embeddings": 512,
    "rms_norm_eps": 1e-6,
    "rope_theta": 10000.0,
    "rope_scaling": None,
    "tie_word_embeddings": True,
    "attention_bias": False,
    "bos_token_id": 422,
    "eos_token_id": 422,
}


# The tiny tokenizer's ids (tokenizer() below): its 420 tokens, "yes" and "no", then the added tokens.
YES, NO, EOT = 420, 421, 422


def fnv1a(text):
    h = 0x811C9DC5
    for b in text.encode():
        h = ((h ^ b) * 0x01000193) & 0xFFFFFFFF
    return h


def weights(name, shape):
    """A tensor's values from its name, as the Rust test makes them (tests/qwen3_text.rs, `values`)."""
    n = int(np.prod(shape))
    i = np.arange(n, dtype=np.uint64)
    m = np.uint64(0xFFFFFFFF)
    x = (i * np.uint64(2654435761) + np.uint64(fnv1a(name)) * np.uint64(40503) + np.uint64(12345)) & m
    x ^= x >> np.uint64(15)
    x = (x * np.uint64(2246822519)) & m
    x ^= x >> np.uint64(13)
    u = x.astype(np.float64) / 4294967296.0 - 0.5
    if name.endswith("norm.weight"):
        v = 1.0 + u * 0.5
    elif "embed_tokens" in name:
        v = u * 2.0
    else:
        v = u * 0.4
    return torch.from_numpy(v.astype(np.float32).reshape(shape))


def fill(model):
    sd = {name: weights(name, list(t.shape)) for name, t in model.state_dict().items()}
    if "lm_head.weight" in sd:
        sd["lm_head.weight"] = sd["model.embed_tokens.weight"]  # tied
    model.load_state_dict(sd, strict=True)
    return {name: list(t.shape) for name, t in sd.items() if name != "lm_head.weight"}


def tokenizer():
    with open(os.path.join(TESTDATA, "tokenizer", "tiny.tokenizer.json")) as f:
        t = json.load(f)
    vocab = t["model"]["vocab"]
    # "yes" and "no" join the model's vocabulary right after its last id and the added tokens move up by two: the
    # vocabulary stays contiguous below the added tokens, as the real ones are (tokenizers misnumbers a gap)
    base = len(vocab)
    assert (base, base + 1) == (YES, NO)
    vocab["yes"] = base
    vocab["no"] = base + 1
    for added in t["added_tokens"]:
        added["id"] += 2
    eot = {"id": "<|endoftext|>", "type_id": 0}
    t["post_processor"] = {
        "type": "Sequence",
        "processors": [
            {"type": "ByteLevel", "add_prefix_space": False, "trim_offsets": False, "use_regex": False},
            {
                "type": "TemplateProcessing",
                "single": [{"Sequence": {"id": "A", "type_id": 0}}, {"SpecialToken": eot}],
                "pair": [
                    {"Sequence": {"id": "A", "type_id": 0}},
                    {"Sequence": {"id": "B", "type_id": 0}},
                    {"SpecialToken": eot},
                ],
                "special_tokens": {"<|endoftext|>": {"id": "<|endoftext|>", "ids": [EOT], "tokens": ["<|endoftext|>"]}},
            },
        ],
    }
    path = os.path.join(OUT, "tokenizer.json")
    with open(path, "w") as f:
        json.dump(t, f, ensure_ascii=False, separators=(",", ":"))
    return Tokenizer.from_file(path)


def left_pad(rows, pad_id):
    width = max(len(r) for r in rows)
    ids = torch.full((len(rows), width), pad_id, dtype=torch.long)
    mask = torch.zeros((len(rows), width), dtype=torch.long)
    for b, r in enumerate(rows):
        ids[b, width - len(r) :] = torch.tensor(r)
        mask[b, width - len(r) :] = 1
    return ids, mask


def rerank_rows(encode, instruct_query_doc):
    prefix = encode(PREFIX)
    suffix = encode(SUFFIX)
    return [prefix + encode(f"<Instruct>: {i}\n<Query>: {q}\n<Document>: {d}") + suffix for i, q, d in instruct_query_doc]


def p_yes(model, rows, pad_id, yes, no):
    ids, mask = left_pad(rows, pad_id)
    with torch.no_grad():
        logits = model(input_ids=ids, attention_mask=mask).logits[:, -1, :]
    pair = torch.stack([logits[:, no], logits[:, yes]], dim=1)
    return torch.nn.functional.log_softmax(pair, dim=1)[:, 1].exp().tolist()


def tiny():
    tok = tokenizer()
    config = Qwen3Config(**TINY, attn_implementation="eager")
    torch.manual_seed(0)
    embedder = Qwen3Model(config).eval()
    embed_tensors = fill(embedder)
    reranker = Qwen3ForCausalLM(config).eval()
    rerank_tensors = fill(reranker)

    documents = ["Hello, world!", "The quick brown fox jumps over the lazy dog.", "a"]
    query = "where is the fox?"
    texts = documents + [f"Instruct: {TASK}\nQuery:{query}"]
    rows = [tok.encode(t, add_special_tokens=True).ids for t in texts]
    ids, mask = left_pad(rows, EOT)
    with torch.no_grad():
        last = embedder(input_ids=ids, attention_mask=mask).last_hidden_state[:, -1, :]
    vectors = torch.nn.functional.normalize(last, p=2, dim=-1)
    dims16 = torch.nn.functional.normalize(last[:, :16], p=2, dim=-1)

    encode = lambda t: tok.encode(t, add_special_tokens=False).ids
    text = "The quick brown fox jumps over the lazy dog."
    labels = ["animals", "weather", "hello"]
    label_p = p_yes(
        reranker,
        rerank_rows(encode, [(LABEL_TASK, f"Does the document belong to the category: {l}?", text) for l in labels]),
        EOT,
        YES,
        NO,
    )
    question = "Is the fox quick?"
    yes_no_p = p_yes(reranker, rerank_rows(encode, [(YES_NO_TASK, question, text)]), EOT, YES, NO)[0]
    out = {
        "config": TINY,
        "embed": {
            "tensors": embed_tensors,
            "documents": documents,
            "query": query,
            "task": TASK,
            "vectors": vectors.tolist(),
            "vectors_dims16": dims16.tolist(),
        },
        "rerank": {
            "tensors": rerank_tensors,
            "text": text,
            "labels": labels,
            "label_scores": label_p,
            "question": question,
            "yes_no_score": yes_no_p,
        },
    }
    with open(os.path.join(OUT, "tiny.json"), "w") as f:
        json.dump(out, f, indent=1)
        f.write("\n")
    print(f"tiny: labels {label_p}, yes/no {yes_no_p}", file=sys.stderr)


def real():
    from sentence_transformers import SentenceTransformer
    from transformers import AutoModelForCausalLM, AutoTokenizer

    queries = ["What is the capital of China?", "Explain gravity", "How do I reset my password?"]
    documents = [
        "The capital of China is Beijing.",
        "Gravity is a force that attracts two bodies towards each other. It gives weight to physical objects and is "
        "responsible for the movement of planets around the sun.",
        "To reset your password, open Settings, choose Security and press Reset password.",
        "Bananas are rich in potassium and easy to carry.",
        "Die Hauptstadt von Frankreich ist Paris.",
    ]
    st = SentenceTransformer(os.path.join(MODELS, "qwen3-embedding-0.6b"), device="cpu", model_kwargs={"dtype": torch.float32})
    q = st.encode(queries, prompt_name="query", convert_to_tensor=True, normalize_embeddings=True)
    d = st.encode(documents, convert_to_tensor=True, normalize_embeddings=True)
    print("embedding similarity:\n", (q @ d.T).numpy().round(4), file=sys.stderr)

    path = os.path.join(MODELS, "qwen3-reranker-0.6b")
    tok = AutoTokenizer.from_pretrained(path, padding_side="left")
    model = AutoModelForCausalLM.from_pretrained(path, dtype=torch.float32).eval()
    yes = tok.convert_tokens_to_ids("yes")
    no = tok.convert_tokens_to_ids("no")
    encode = lambda t: tok.encode(t, add_special_tokens=False)
    pairs = [(queries[0], documents[0]), (queries[0], documents[3]), (queries[1], documents[1]), (queries[2], documents[2]), (queries[2], documents[4])]
    pair_p = p_yes(model, rerank_rows(encode, [(TASK, qq, dd) for qq, dd in pairs]), tok.pad_token_id, yes, no)
    text = "My invoice shows a double charge for last month. Please refund the second payment."
    labels = ["billing", "technical support", "sales", "spam"]
    label_p = p_yes(
        model,
        rerank_rows(encode, [(LABEL_TASK, f"Does the document belong to the category: {l}?", text) for l in labels]),
        tok.pad_token_id,
        yes,
        no,
    )
    print(f"pairs {pair_p}\nlabels {label_p}", file=sys.stderr)
    out = {
        "embed": {
            "task": TASK,
            "queries": queries,
            "documents": documents,
            "query_vectors": [[round(x, 5) for x in v] for v in q.tolist()],
            "document_vectors": [[round(x, 5) for x in v] for v in d.tolist()],
        },
        "rerank": {
            "task": TASK,
            "pairs": [list(p) for p in pairs],
            "pair_scores": pair_p,
            "text": text,
            "labels": labels,
            "label_scores": label_p,
        },
    }
    with open(os.path.join(OUT, "real.json"), "w") as f:
        json.dump(out, f, separators=(",", ":"))
        f.write("\n")


os.makedirs(OUT, exist_ok=True)
tiny()
if "--real" in sys.argv:
    real()
