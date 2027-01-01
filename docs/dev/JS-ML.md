# ec.ml: the model script API

What a model script has: `ec.ml`, PyTorch's names on candle, and `ec.logger`. It is for someone writing or porting a
model script (an embedding model, speech to text, text to speech, a small chat model) from a Python reference. The
design is [Machine-Learning §2.1](../../plans/archive/Machine-Learning.md#21-the-engine-moqui-ml-and-ecml); the bindings
are
`crates/moqui-ml/src/js` and the declarations (`MoquiMlEc`, `MoquiMl`, `MoquiTensor`) are in `moqui-host.d.ts`
([JS-Types-Tooling](JS-Types-Tooling.md)).

Contents: [The rules](#the-rules) · [Model scripts](#model-scripts) · [Making tensors](#making-tensors) ·
[A tensor](#a-tensor) · [Shape](#shape) · [Indexing](#indexing) · [Math](#math) · [Out](#out) · [ec.ml.F](#ecmlf) ·
[ec.ml.nn](#ecmlnn) · [Weights](#weights) · [Generating](#generating) · [Audio](#audio) · [Tokens](#tokens) ·
[Files](#files) · [Libraries](#libraries) · [Devices](#devices) · [Memory](#memory) · [Errors](#errors) ·
[Differences from PyTorch](#differences-from-pytorch)

## The rules

- **PyTorch's names and meaning**, snake_case included: broadcasting, `dim` with negative dims, `keepdim`,
  `torch.nn.functional`'s names. A reference implementation ports line by line. Our additions use the same style
  (`to_array`, `slice`, `chat_template`, `rope`).
- **Methods, not operators**: `a.add(b)`, `a.matmul(b)`. A binary method takes a tensor or a number.
- **Keyword arguments** go in PyTorch's positional order, or in a trailing options object:
  `F.conv1d(x, w, b, 2, 1)` and `F.conv1d(x, w, b, {stride: 2, padding: 1})` are the same.
- **Data crosses only at the edges**, as typed arrays, one copy each way: `ec.ml.tensor(float32Array)` in,
  `x.to_array()` out. Nothing loops over elements in the script; what candle lacks is native (`einsum`, `topk`,
  `sort` along any dim, `pad`'s modes, `interpolate`, the LSTM, ...).
- **Inference only**: no autograd, no optimizer. `F.dropout` is the identity.
- **No complex numbers**: `audio.stft` gives `{real, imag}` and `audio.istft` takes them.

## Model scripts

A model script is a file whose value is an object of functions, `({ load(weights, conf) {...}, embed(model, texts)
{...} })`, run in a runtime of its own with a global `ec` that has only `ml` and `logger`: no transaction, entity,
resource or network access, and weight files only inside the model's directory. The contract by mode (§2.1.3):

| Mode | Functions |
| --- | --- |
| all | `load(weights, conf) -> model`, run once per session over weights the process already holds |
| `embed` | `embed(model, texts, {kind}) -> [Float32Array]` |
| `classify` | `classify(model, text, {labels, schema}) -> {label, scores}`, `labels(model)` |
| `stt` | `transcribe(model, pcm16k, {language, timestamps})`, or `open(model, opts)` giving `push(pcm)` and `finish()` |
| `tts` | `voices(model)`, `speak(model, text, {voice, rate}, onFrame)` |
| `vad` | `open(model)` giving `push(pcm)` |
| `live` | `open(model, {instructions, tools, silent})` giving `hear(pcm16k, notes) -> {events, slots, used, pcm}` and `finish()`: a conversation, `notes` being `{tell: 'user' or 'tool', text}`, `{heard: reply}` or `{see: false}`, and the events those in the header of `ml/amphionlive.js`. One that speaks itself, unless `silent`, has events `{type: 'speech', reply, samples}`, whose 24 kHz sound is in `pcm` one after the other. One that sees has `see(file)`. A session has one at a time; `reset` ends one left open. A `chat` script with the same `open` holds conversations beside its chats, one a session, where its settings say `live: {speaks, sees}`: `finish()` is called when the session ends |
| `image` | `generate_image(model, prompt, {width, height, steps, seed, images}, onStep) -> {pixels, width, height, seed}`, `pixels` RGB bytes row by row; `images`, the files' bytes of the images to change, only for a model whose settings have `max_images` (`ml/z_image.js`, `ml/flux2_klein.js`) |
| `video` | `generate_video(model, prompt, {width, height, frames, seed}, onPart) -> {width, height, frames, fps, seed}`; `onPart` gets each step (`{step, steps}`), then the frames in order, as many at a time as the script likes (`{pixels, frames, width, height}`, `pixels` RGB bytes) (`ml/wan_video.js`) |
| `chat` | `info(model)` giving `{context, template, tool_format}`, `generate(model, messages, {max_tokens, temperature, top_k, top_p, stop, tools, schema, grammar, enable_thinking, cache}, onToken)` (`ml/chat.js`, `ml/qwen4.js`; their text side is `lib/chat_text.js`) |

A callback that returns `false` ends a `speak`, `generate`, `generate_image` or `generate_video` loop. A `generate_video` whose
callback answered `false` counts as stopped, and its frames are not kept; it says `stopped: false` in its result when its last
frame was already out. A script may have `reset(model)`, which gives the
next caller of the session its model (the framework's chat script keeps its conversations' caches there).

A script whose model places itself over the GPUs and the RAM (its settings' `places_itself`) may have three functions more,
called between its steps: `held(model)`, giving what it holds now, which admission counts, as `{mapped_bytes, parked, gpus:
[{device, bytes, movable, steps, back}], aside: {layers, of, rate, rate_before}}`; `make_room(model, device, bytes)`, which moves a part of it
to RAM until so much of the GPU is free; and `move_back(model, device, keep)`, which takes a part back and says
whether it did, so that it is called again ([Built-in models, Room on a GPU](../ai/Built-In-Models.md#room-on-a-gpu)).

A chat model whose catalog settings say `batches` (Qwen4) is shared: up to `contexts` sessions (with none set, as many
as its loaded model says as its own `contexts`, one until it has loaded: Qwen4's plan's number) hold one loaded model
at once (their callers join it rather than load another; past them a caller waits for a place), and its script steps
their calls together. It has `start(model, messages, opts, onToken)`, which takes a call's prompt (Qwen4's queues it,
to run a piece a step) and gives back a job of its own, and `step(model, jobs)`, a step of every running call that
streams each one's tokens through its own `onToken` and answers, aligned with the jobs, a finished call's result or
`null` for one that goes on; calls start between steps. A job whose prompt still runs says so (`prompting: true`): a step
may then leave it out, while speech runs on the same GPU. A result of `{error: "..."}` alone fails that call and no other;
a `step` that throws fails every running call, so a script catches what is one call's fault. A call's stop or deadline reaches it alone (its `onToken`
answers `false`, the script ends it at the next step; past its deadline its answer is an interruption), and its tokens
go to its caller without waiting on a slow one. `onToken()` with no token sends nothing and answers the same, so a
call still in its prompt is ended there. The model's `reset` runs when the last session leaves. The session's
interrupt stops a script that does not return. Wrap each step of a loop in `ec.ml.scope` ([Memory](#memory)).

```js
({
  load(weights, conf) {
    return {
      embed: new ec.ml.nn.Embedding(weights, 'model.embed_tokens'),
      norm: new ec.ml.nn.RMSNorm(weights, 'model.norm', {eps: conf.rms_norm_eps}),
      tok: ec.ml.tokenizer('.'),
    };
  },
  embed(model, texts) {
    return texts.map((text) => ec.ml.scope(() => {
      const ids = ec.ml.tensor(model.tok.encode(text)).unsqueeze(0);
      const h = model.norm.forward(model.embed.forward(ids));
      return ec.ml.F.normalize(h.mean(1), {dim: -1}).squeeze(0).to_array();
    }));
  },
})
```

## Making tensors

| `ec.ml` | PyTorch | Notes |
| --- | --- | --- |
| `tensor(data, {dtype, device, shape})` | `torch.tensor` | a typed array or `ArrayBuffer` (one copy; `shape` reshapes it), nested arrays, a number, or a tensor (copied) |
| `zeros(...size, opts)`, `ones`, `full(size, value, opts)` | the same | size as numbers or one array |
| `zeros_like(x)`, `ones_like(x)`, `full_like(x, v)` | the same | |
| `arange(end)`, `arange(start, end, step)` | `torch.arange` | int64 when every bound is a whole number |
| `linspace(start, end, steps)` | the same | |
| `randn(...size, {seed})`, `rand` | the same | seeded by `manual_seed(n)` or `{seed}` |
| `eye(n, m)` | the same | |
| `cat(tensors, dim)`, `stack(tensors, dim)` | the same | dtypes promoted |
| `where(cond, x, y)` | `torch.where` | `x`, `y` tensors or numbers |
| `einsum(eq, ...tensors)` | `torch.einsum` | `...`, implicit output; not a repeated label within one operand |
| `hann_window(n, {periodic})` | `torch.hann_window` | |

A typed array keeps its kind: `Float32Array` float32, `Float64Array` float64, `Int32Array` int32, `Int16Array`
int16, `Uint8Array` uint8, `Uint32Array` uint32, `BigInt64Array` int64. The dtype names are PyTorch's
(`'float32'`, `'float16'`, `'bfloat16'`, `'float64'`, `'int64'`, `'int32'`, `'int16'`, `'uint8'`, `'uint32'`;
`'bool'` is `'uint8'`), also as constants (`ec.ml.float16`). A device is `'cpu'`, `'metal'`, `'cuda:1'`, `'vulkan'` or
`'auto'`, of the session's engine ([Devices](#devices)); the session's device is the default.

## A tensor

`shape` (an array), `dtype`, `device`, `ndim`, `dim()`, `size(d)`, `numel()`, `to(dtype | device | {dtype, device} |
tensor)`, `float()`, `half()`, `bfloat16()`, `double()`, `long()`, `int()`, `bool()`, `contiguous()`,
`is_contiguous()`, `clone()`, `detach()`, `dispose()`, `toString()`.

## Shape

`view(...size)` (as `reshape`: it copies when the layout needs it), `reshape`, `transpose(d0, d1)`, `t()`,
`permute(...dims)`, `unsqueeze(d)`, `squeeze(d?)`, `expand(...size)` (`-1` keeps a dim), `repeat(...times)`,
`flatten(start, end)`, `chunk(n, dim)` and `split(size | sizes, dim)` (arrays of tensors), `flip(dims)`,
`roll(shifts, dims)`.

## Indexing

`narrow(dim, start, length)`, `select(dim, index)`, `slice(dim, start, end, step)` (ours: `x[:, a:b:s]` with Python's
bounds, negative and clamped; a step above 1 copies), `index_select(dim, index)`, `gather(dim, index)`,
`scatter(dim, index, src)` and `scatter_add` (out of place, `src` a tensor or a number), `masked_fill(mask, value)`,
`tril(diagonal)`, `triu(diagonal)`, `where(cond, other)`. An index may be int64, int32, uint32 or uint8.

## Math

- Elementwise with broadcasting: `add`, `sub`, `mul`, `div` (integers divide to float32), `pow` (negative bases
  work; integers to integer powers stay integers, a negative one is refused), `maximum`, `minimum`; comparisons `eq`, `ne`, `gt`, `ge`, `lt`, `le` give uint8.
- `matmul` with PyTorch's rules for 1-d operands and broadcast batch dims.
- Unary: `exp`, `log`, `sqrt`, `rsqrt`, `sin`, `cos`, `tanh`, `sigmoid`, `erf`, `abs`, `neg`, `floor`, `ceil`,
  `round` (ties to even), `sign`, `square`, `reciprocal`, `relu`, `clamp(min, max)` (either may be `null`).
- Reductions: `sum` (of integers or bool: int64), `mean` (floating point only, as in PyTorch) (`dim` a number, a
  list or none; `keepdim`), `std` and `var` (`unbiased`, or
  `{correction, keepdim}`), `norm(p, dim, keepdim)` (`p` 2, 1, any number, `Infinity`), `max` and `min` (no dim: a
  0-d tensor; a dim: `[values, indices]`; a tensor: elementwise), `argmax`, `argmin`, `cumsum`.
- `softmax(dim)`, `log_softmax(dim)`, `topk(k, dim, largest, sorted)`, `sort(dim, descending)` (stable),
  `argsort`, `multinomial(n, replacement, {seed})`.

`max(dim)`, `min(dim)`, `topk` and `sort` give `[values, indices]`, an array that also reads as `.values` and
`.indices`; indices are int64.

## Out

`to_array()` gives the elements, row-major, as a typed array of their kind (float16 and bfloat16 as `Float32Array`,
int64 as `BigInt64Array`; `x.int().to_array()` for an `Int32Array`). `item()` gives a number, `tolist()` nested arrays.

## ec.ml.F

| `ec.ml.F` | Notes |
| --- | --- |
| `linear(x, weight, bias)` | |
| `conv1d`, `conv2d(x, w, b, stride, padding, dilation, groups)` | padding a number, a pair, `'same'` or `'valid'`; unbatched input; conv2d's stride and dilation equal in both dims; a stride-1 f32 `conv1d`, dense or depthwise, is one matrix multiply (no im2col) or a sum over taps |
| `conv_transpose1d(x, w, b, stride, padding, output_padding, groups, dilation)` | |
| `layer_norm(x, shape, w, b, eps)`, `rms_norm(x, shape, w, eps)`, `group_norm(x, groups, w, b, eps)` | |
| `batch_norm(x, mean, var, w, b, training=false, momentum, eps)` | inference only: `training` true is refused |
| `embedding(ids, weight)` | |
| `silu_mul(gate, up)` | `silu(gate) * up`, in one step on a GPU |
| `gelu(x, {approximate})`, `silu`, `relu`, `sigmoid`, `tanh`, `elu(x, alpha)`, `leaky_relu(x, slope)`, `glu(x, dim)` | gelu exact unless `'tanh'` |
| `softmax(x, dim)`, `log_softmax`, `normalize(x, p, dim, eps)`, `dropout(x)` | dropout is the identity |
| `pad(x, pads, mode, value)` | constant (negative pads crop), reflect, replicate, circular |
| `interpolate(x, {size, scale_factor, mode, align_corners})` | nearest, linear, bilinear, trilinear |
| `scaled_dot_product_attention(q, k, v, attn_mask, {is_causal, causal, scale, half})` | fused; grouped-query heads; a float or boolean mask; `causal: 'bottom_right'` for a step over a cache; a fully masked row stays finite; `half: true` says that keys, values and scaled queries stay under 65504, which lets CUDA take the products in f16 on its tensor cores, several times as fast for thousands of queries |
| `rope(x, cos, sin, {style, layout})` | ours: `'half'` (Qwen3, Llama in transformers) or `'interleaved'`; cos and sin per pair or Hugging Face's full width (told by width) |
| `rope_cos_sin(positions, rot, {theta, offset})` | ours: `[cos, sin]`, `(positions, rot / 2)` |
| `snake_beta(x, alpha, beta, {logscale, eps})` | ours: a vocoder's SnakeBeta, `x + sin(x * exp(alpha))^2 / (exp(beta) + eps)` per channel (dim 1); `logscale: false` takes `alpha` and `beta` as they are; `eps` 1e-9 |

## ec.ml.nn

Each class is made from a state dict and a weight prefix, as `load_state_dict` would fill it, and has `forward(x)`,
`weight` and `bias`: `new ec.ml.nn.Linear(sd, 'model.layers.0.mlp.up_proj')` (`new` is optional). What the weights do
not tell is an option.

| Class | Weights | Options |
| --- | --- | --- |
| `Linear` | `weight`, `bias` | a GGUF's quantized weight, or a quantizing load's, gives a quantized Linear (its `weight` is `null`); `rows(ids)` gives the Linear of only those outputs (a vocabulary's few rows of an output head), a quantized weight's rows taken as they are |
| `Conv1d`, `Conv2d` | `weight`, `bias` | `stride`, `padding`, `dilation`, `groups` |
| `ConvTranspose1d` | `weight`, `bias` | the same and `output_padding` |
| `Embedding` | `weight` | a quantized table (a GGUF's) stays quantized, only the rows looked up dequantized (its `weight` is `null`); `hold: 'file'`: the table at the file's dtype in a quantizing load (bf16, half of f32's bytes), its rows given at the load's dtype; another load gives what it holds |
| `LayerNorm`, `RMSNorm` | `weight`, `bias` | `eps` |
| `GroupNorm` | `weight`, `bias` | `num_groups`, `eps` |
| `BatchNorm1d` | `running_mean`, `running_var`, `weight`, `bias` | `eps` |
| `LSTM` | `weight_ih_l{k}`, `weight_hh_l{k}`, `bias_ih_l{k}`, `bias_hh_l{k}`, `_reverse` | `batch_first`, `num_layers`; `forward(x, [h0, c0])` gives `[output, [h, c]]` |
| `DecoderLayer` | Hugging Face's Llama and Qwen names under the layer's prefix (below) | `heads`, `kv_heads`, `head_dim`, `eps`, `act`, `gated`, `norm_offset`, `names`; `forward(h, {cos, sin, layout, cache, attn_mask, chunk, style})` |
| `DeltaLayer` | Hugging Face's Qwen3.5 names under the layer's prefix (below) | `k_heads`, `v_heads`, `head_dim`, `eps`, `norm_offset`; `forward(h, {state})` |

Weight norm (`weight_g` and `weight_v`, or `parametrizations.weight.original0` and `original1`) is folded into the
weight when the module is made, along the dim `weight_g` keeps (the one it does not reduce to 1).

`Linear` and `F.linear` multiply up to four rows of float32 on the CPU (a decoder step's token, a few tokens) by
reading each weight row once, the rows split over the compute threads; more rows, other dtypes and the GPU go to
candle's matrix multiply. A step is bound by reading the weights, which candle's multiply does at a third of the speed
for one row. `F.scaled_dot_product_attention` likewise computes up to four queries per head of float32 on the CPU
directly over the keys and values where they are (a `KVCache`'s view), without copying them.

`DecoderLayer` is a whole pre-norm decoder layer in one call (Llama, Qwen2, Qwen3, Mistral without sliding windows),
for a hot path a script would otherwise make from about thirty calls: `h + attn(rms_norm(h))`, then `a +
down(act(gate(y)) * up(y))` with `y = rms_norm(a)`. The attention is the query, key and value projections (biases
where the checkpoint has them), RMSNorm over each head's queries and keys where it has `q_norm` and `k_norm`, rotary
positions from `cos` and `sin` (`layout` `'pairs'`, one angle per rotated pair, or `'full'`, Hugging Face's width;
without it the width tells, full when it is the head size; rotary dims short of the head's leave the rest as it is;
`style` `'half'` by default), the append to
`cache` (a `KVCache` along dim 2, which `forward` grows and sizes), scaled dot product attention with grouped-query
heads (`attn_mask` over the cache and the new positions, causal below the cache, a prefill longer than `chunk` in
chunks of queries) and the output projection. The parts are `input_layernorm`, `self_attn.q_proj`, `k_proj`,
`v_proj`, `o_proj`, `self_attn.q_norm`, `k_norm`, `post_attention_layernorm`, `mlp.gate_proj`, `up_proj` and
`down_proj`; `names: {q_proj: 'attention.wq', ...}` renames any of them. `heads` is required; `kv_heads` defaults to
it, `head_dim` to the query projection's features over `heads`, `eps` to 1e-6 and `act` to `'silu'` (`'gelu'`,
`'gelu_tanh'`). `gated: true` is for a query projection that gives a gate beside each head's query, whose sigmoid
multiplies the attention's output; `norm_offset: 1` for norms that scale by `1 + weight` (Qwen3.5 has both). Another
option (capped scores, a sliding window) is refused, not ignored. A call that fails after the append leaves the cache's length as it was. It holds the checkpoint's own tensors (it declares no bytes) and computes what the separate calls
compute, in the same order. `lib/transformer.js` builds one per layer unless its `fused` setting is `false`.

`DeltaLayer` is the same with linear attention, a Gated DeltaNet, in the place of the full one: three layers in four of
Qwen3.5. In the place of a cache it moves on `state`, a `new ec.ml.DeltaState()` for each layer and sequence (`bytes`,
`reset()`), which has the same size however long the sequence is. The state has no positions: it cannot go back, and a
call takes one sequence with no padding. `k_heads`, `v_heads` and `head_dim` are required.

## Weights

`ec.ml.load(files, {dtype, device, verify, quantize, quantize_gpu, only})` reads one or more `.safetensors` files, a
`model.safetensors.index.json` or one `.gguf` and gives a state dict: `get(name)`, `has(name)`, `is_quantized(name)`,
`shape(name)`, `keys()`, `prefix(p)`, `meta(key?)`, `config()`, and `format`, `dtype`, `device`, `quantize`.
`only: 'decoder.'` loads only the tensors whose names start with it (a speech codec's decoder without its encoder). A relative name is under the model's directory; an
absolute one must be inside it too. A session with no model directory opens no file. Loads go through a process-wide cache, so every session shares one copy
([moqui-ml](../../crates/moqui-ml/README.md)); floating point loads at float32 on the CPU unless a dtype is asked for.
The session holds each whole load (not only what its layers use) until it ends, so a script may drop the state dict
once its layers are made and the layers' weights stay the shared copy
([Built-In-Models, Sessions](../ai/Built-In-Models.md#sessions)). What a session loads only accumulates until then:
load in `load()`, not per request.
A pickle (`.bin`, `.pt`) is refused. `ec.ml.state_dict({name: tensor})` makes one from tensors (tests, derived
weights).

A GGUF of the `llama`, `qwen2` or `qwen3` architecture reads by transformers' names, as its safetensors would
(`model.layers.3.self_attn.q_proj.weight` for llama.cpp's `blk.3.attn_q.weight`, `model.embed_tokens.weight`,
`model.norm.weight`, `lm_head.weight`); its own names answer too, and `keys()` lists transformers'. llama.cpp's
converter permutes a Llama's query and key rows for its interleaved rotary embedding; they are put back at load, a
quantized tensor's rows moved whole, so the half style applies as to the safetensors (Qwen2 and Qwen3 are not
permuted). `config()` gives the `config.json` the metadata stands for: `model_type`, layers, heads, key/value heads,
`head_dim`, hidden and FFN sizes, `rms_norm_eps`, `rope_theta` and any `rope_scaling` the file names,
`max_position_embeddings` (the file's context length), `vocab_size`, `tie_word_embeddings` (no `output.weight`), and
the BOS, EOS and padding ids; `null` for another architecture or a safetensors load. Llama 3's rotary scaling is in a
GGUF as the factors of `rope_freqs.weight` (kept by that name), which `lib/transformer.js` divides by. A quantized
weight stays quantized: `nn.Linear` multiplies it so, and `nn.Embedding` looks rows up in it, dequantizing only those.

`quantize: 'q8_0'` multiplies linear weights at 8 bits on candle's CPU, where a decode step is bound by reading its
weights, and holds them only so. A quantizing safetensors load reads no tensor up front: each is read at its first use
from the file the load opened (kept open: a file replaced or deleted since still reads as it was, one changed in place
is refused) and kept. A matrix that `nn.Linear` or `nn.DecoderLayer` takes, whose rows are whole blocks of 32, is
quantized straight from the file's bytes (a few rows at a time in f32) and only the q8_0 copy is kept (1.0625 bytes a
weight against f32's 4); `get` reads the dense tensor at the load's dtype and keeps it, or for a weight a layer took
quantized gives a copy it does not keep; `nn.Embedding`'s `hold: 'file'` keeps a table at the file's bf16 (a tied
output head keeps both, the table and the q8_0 head); a tensor nothing takes is never read. `is_quantized` answers true once a
layer took the weight quantized. A quantizing load is its own in the cache: a session loading the same files dense
does not share it. `quantize` is for the CPU: on a GPU it changes nothing. `quantize_gpu` does the same on a GPU (the
blocks made on the CPU, then held there), for a model too large for the card at its files' dtype. Either may be `q4_k`
too (blocks of 256, 0.5625 bytes a weight), which is less faithful than a published GGUF of that size, made as it is with
no importance matrix. For a GGUF neither changes anything. Nothing is written: the publisher's
files are read as they are. Qwen3-ASR's step is about twice as fast with the same transcripts, in about a quarter of
f32's memory; Qwen3-TTS keeps up in real time on a CPU but speaks less faithfully (plans/archive/Machine-Learning.md
D35, D40); the catalog sets it for both.

## Generating

- `new ec.ml.KVCache({dim: 2, max_len})`: `append(k, v)` gives the keys and values so far, grown in place (buffers
  that double as they fill, up to `max_len`); `k`, `v`, `length`, `max_len`, `capacity` (the positions the buffers
  have room for), `bytes` (the buffers' bytes, keys and values), `truncate(n)`, `reset()`, `clone()`. After
  `truncate(n)` the next append copies the kept positions into new buffers (no longer than the old ones, never
  doubled), so a view taken before is never written; `truncate(n, {in_place: true})` appends into the same buffers
  with no copy, for a script that holds no view past `n` (a chat's cache between turns).
- `ec.ml.sample(logits, {temperature, top_k, top_p, min_p, repetition_penalty, presence_penalty, history, seed})`: a token id for `(vocab,)`,
  an array for `(batch, vocab)`; temperature 0 is greedy. Without `seed` it draws from `manual_seed`'s generator;
  `new ec.ml.Sampler(seed).sample(logits, opts)` keeps a generator of its own for a decoding loop.
- `new ec.ml.Grammar(tokenizer, spec)` holds the output to a JSON schema (`{schema}`) or to a tool call (`{tools:
  [{name, parameters}], name_key, args_key}`, the tools also as Chat Completions' `{type, function}`; the keys `name`
  and `arguments` by default, Llama 3's `parameters`): `mask(logits)` gives the logits `(..., vocab)` with every token
  that cannot continue the value at minus infinity, `accept(id)` and `accept_text(text)` take the output (false, the
  state unchanged, when not allowed), `done` says the value is complete, `reset()` starts again. Where the grammar
  allows no token (the alternatives that could go on were past its limit of 64 kept at once) `mask` gives the logits
  unmasked, and `accept` then refuses the token sampled. A schema with an object of more than 64 required properties
  is refused (a `RangeError`). A tool call is
  `{"<name_key>": <one of the names>, "<args_key>": <that tool's parameters>}`. The schema subset: `object` (its
  `properties` only, each at most once in any order, the `required` ones before the close; one of no `properties` is
  any object), `array` (`items`, `minItems`, `maxItems`), `string`, `number`, `integer`, `boolean`, `null`, a list of
  types, `enum` and `const` of any values, `anyOf` and `oneOf`, OpenAPI's `nullable`. Anything else (`$ref`, `allOf`,
  `pattern`, `format`, lengths, ranges, `additionalProperties`) is not held: that part is any JSON value. At most 12
  bytes of whitespace in a row between parts, numbers of at most 24 characters, strings of whole UTF-8 characters
  with JSON's escapes. A special token (one with no text, `<|im_end|>`) is never allowed; a script stops masking once
  `done`. The mask walks a trie of the vocabulary's token bytes, made once per tokenizer, so a step costs the tokens
  that can start as the schema allows (inside a free string, every token of plain text passes at once).
- `ec.ml.chat_template(template, messages, {tools, add_generation_prompt, ...extra})` renders a Hugging Face chat
  template as transformers' `apply_chat_template` does (minijinja with `trim_blocks`, `lstrip_blocks`, loop controls,
  `namespace`, Python's string and dict methods, `raise_exception`, `strftime_now`, and Python's `tojson`). Every
  extra option is a template variable (`enable_thinking`, `bos_token`). A template is downloaded data and renders
  natively, so a render is bounded: minijinja's fuel (2,000,000: one per instruction and per 64 bytes made), 50
  levels of recursion and 4 MiB of output; past any of them it throws. transformers' own `{% generation %}` tag
  (it marks the assistant's text for training; Qwen4's template has it) renders its body as it is.

## Whole models in Rust

A model whose forward pass, sampling and drafting run whole in Rust, the script rendering, keeping and streaming
(plans/archive/Qwen4-Local.md §5; `ml/qwen4.js`).

- `new ec.ml.NemoChonk(first, second, options)` opens the two MXFP4_MOE GGUF shards in order.
  For Concise v2 Q3_K pass the ordered pair and set `expert_quant: "Q3_K"`.
  A single file with IQ1_M experts (none in the catalog) takes `null` as the second path and `expert_quant: "IQ1_M"`.
  The loader checks the requested type against the routed weights. The optional prediction block uses
  Q3_K for that variant and MXFP4 for the other two. Set `mtp_drafts` to 1–3 to load it. The default is 0.
  The text model keeps one active context. Options include `max_tokens` (65,536), `prefill_chunk`
  (1–512), `reserve_mb`, `parked_mb` and `second_device` (another Vulkan GPU, disabled by default).
  Experts that do not fit on Vulkan run on the CPU. Inspect `plan`, `held()`, `meta(name)` and
  `tokenizer()`. On a `context(seed)`, `prefill(ids, poll)` returns the last logits. Returning
  `false` from the poll interrupts prefill and returns `null`. Dispose of the interrupted context.
  Sample the first token separately, then call `step(anchor, history, options)`. It returns one
  token unless `options.drafts` requests proposals, capped at the loaded count. `drafts(most)` gives the count
  that pays by how many of the reply's proposals were accepted so far. Consume every
  returned token in order and pass the last one as the next anchor. Only the main model samples.
  Schema-constrained replies use single-token masked logits. `snapshot()` returns a parked copy that shares storage
  until a write. `park()` reports the bytes retained on the original devices. Use `resume(seed?)`
  before advancing a parked context and `dispose()` to release it. See `framework/ml/nemochonk.js`.

- The small speech models compute on the CPU alone, in an engine built with `small-speech`: the ML helper is, the apps' own
  engine is not, and there the constructors are absent. A model that uses one says `"requires": ["small-speech"]` in the
  catalog. Audio goes in as a `Float32Array` or `Int16Array` and comes back as a `Float32Array`, mono. A callback that
  returns `false` stops the call.
  - `new ec.ml.TinyAsr({recognizer, vad, detector})` opens TinyASR's `.tzf.gz`, Silero's `.onnx.gz` and, to tell the
    language, TinyLID's `tinylid.bin.gz`. `languages` lists the recognizer's. `detect(pcm)` gives `{language, probability}`,
    or `null` where nobody speaks. `transcribe(pcm, {language, beam, phrases}, on_piece)` gives each piece of a recording as
    its words, `{text, start, end, join}` in seconds (`join`: no space before it). `open({language, beam, phrases, low_cpu})`
    is a live one: `push(pcm)` and `finish()` return `{committed, open}`, the pieces that no longer change and the open
    piece's words (`null`: as they were), and `dispose()` lets it go. Audio is at 16 kHz.
  - `new ec.ml.VoiceDetector({file})` opens Silero's detector alone. `open()` gives one sound, whose `push(pcm)` answers how
    likely a voice is, from 0 to 1: the most of the 32 ms windows that end in it, or `null` when none does.
  - `new ec.ml.Phonon({config, weights, tokenizer, language, quantize})`: `sample_rate`, `add_voice(name, file)`, and
    `speak(text, {voice, temperature, seed, max_tokens}, on_audio)`, which returns whether it came to its end. It puts
    numbers in words by itself.
  - `new ec.ml.PocketTts({weights, tokenizer, config, quantize})`: the same with `count_tokens(text)`, and
    `speak(text, {voice, temperature, seed, frames_after_end}, on_audio)`, which returns `"end"`, `"max_frames"` or
    `"stopped"`. It says one piece of text of about 50 tokens, in words: `ml/pocket_tts.js` cuts a longer one, and
    `ml/lib/spoken_numbers.js` puts its numbers in words.

- `new ec.ml.Glimmer(body, options)` opens the Muse Glimmer target GGUF. Options include `draft`,
  `vision`, `max_tokens`, `contexts`, `kv_cache`, `second_device`, `layer_split` and `prefill_chunk`.
  The catalog selects `primary` to keep as many layers as fit on the first device. Omitting
  `layer_split` in a script keeps the previous `balanced` memory distribution. For the global
  layers, `kv_cache` accepts `auto`, `f16`, `fp8` (E4M3 on compatible GPUs) and `int4`. See
  `framework/ml/glimmer.js` for template and ATEM handling. `tokenizer()`, `meta(name)`, `plan`,
  `contexts` and `held()` describe the loaded model. When `vision` is true, `encode(bytes)` produces
  image embeddings, one row for each of the `image_tokens(bytes)` that the image's headers alone
  tell. Each `context(seed)` owns its own position and attention state. `forward(ids,
  embeds?, offset?, length?)` returns the next-token logits. `vision_seconds(tokens)` is about how long an image
  of so many rows takes where the projector runs on the CPU, by the last one encoded there, and null on a GPU. When the model's `pipeline` is true,
  `prefill(ids, poll)` can overlap text chunks on two Vulkan devices. It polls the caller before
  each configured chunk. Returning `false` interrupts prefill, which returns `null` instead of logits.
  Dispose of an interrupted context and avoid accessing it from `poll`.
  `step(anchor, options, history)` verifies
  drafts and returns accepted tokens and the correction or bonus token. The model's `step(contexts,
  anchors, options, histories)` combines target verification for concurrent callers. A context's
  `snapshot()` makes an independent parked copy of just its live prefix, including the drafter's
  state. Use `park()` to move a context to host memory and report its bytes, `resume(seed?)` to
  restore it, and `dispose()` to release it.

- `new ec.ml.Qwen4(body, engram, {device, second_device, context, contexts, contexts_least, kv_cache, mtp, prefill_chunk,
  cpu_expert_layers, engram_cache_mb, reserve_mb, reserve_others_mb, decode_threads, drafts, vision})`: Qwen4 (`qwen4exp`) from its body's and its
  engram's GGUF, or a Qwen3.5 MoE (`qwen35moe`, MiniCPM-o 5.5's language model) from its one, with null for the engram and
  no drafting block, placed by its own plan on `device` (the session's by default), `second_device`
  (`auto` for another CUDA or discrete Vulkan GPU by default, `none`, `cuda:N` or `vulkan:N`) and RAM.
  An automatic Vulkan split respects `cpu_expert_layers` and keeps experts in RAM if the peer lacks room.
  The attention cache is sized for
  `context` tokens (8192) at `kv_cache` (`auto`, `f32`, `f16`, `fp8`) for each of `contexts` contexts on the device
  (with none given, as many as its plan finds room for beside the weights, 1 to 8, each GPU it uses keeping
  `reserve_others_mb` (8192) free for the other models; `contexts_least` of them (1) also where weights must go elsewhere
  for them), with the multi-token prediction
  block unless `mtp` is false. A plan that does not fit refuses the load. `plan`
  (what went where), `context_length`, `contexts`, `held()` (what it holds now: `mapped_bytes`, its weights
  borrowed from a map of the body, the experts in RAM or on Metal all of them; `gpus`, its bytes on each, what it can
  free there, what its steps need free beside that and what must be free for a layer to come back; `aside`, the layers
  whose experts are in RAM for want of room), `make_room(device, bytes)` (layers' experts moved to RAM until so much of
  the GPU is free; how many), `move_back(device, keep)` (one layer's back, where the GPU then has `keep` more than that),
  `mtp`, `image_token`, `vision`, `encode(bytes)`, `image(embeds, {rows, cols, hash})` and `is_image(value)` (Images,
  below), `meta(key)` (the body's GGUF
  metadata), `tokenizer()` (the body's), `context({seed})`: a `Qwen4Context` for
  the context length, its caches allocated then, and `step(contexts, options)`: a step of each of several contexts (as their own `step`,
  `options` one object for all or an array of one each), the block drafting for all of them a round at a time and the model run once over all of their tokens,
  each one's tokens in order. Two options are this `step`'s alone (`takes_logits` says a helper has them): `logits: true` runs a context's
  pending token with the others' and decides none, for the caller to choose from its `logits()` and `accept`, and `until: id` ends what a step
  decides at that token, drafts past it dropped. The contexts must have caches of their own (not snapshots of one another). On two
  16 GB GPUs four contexts stepped together give about 1.6 times the tokens a second of one at a time, eight about 2
  times. A context with a prompt queued runs a piece of it in the same call and gives no tokens: the step's prompt
  rows are `prefill_chunk` (512) less the others' rows, the shortest prompt first, so the others keep getting tokens
  while a long prompt runs (beside a 100k-token prompt, a decoding context's longest wait about a quarter of a
  second). A model with one slot and no drafting block can overlap up to four consecutive text
  chunks per step on two Vulkan GPUs. The script checks for cancellation between these groups.
  A queued segment containing an image runs one chunk at a time.
- A `Qwen4Context`: `prefill(ids)` runs tokens after the context's (what is queued first); `queue(ids)` queues them
  instead, a prompt its steps run a piece at a time (the model's `step`, or its own), `queued` what is left of it and
  `drop_queued()` dropping that (a call stopped in its prompt); `step({temperature, top_k, top_p, min_p,
  presence_penalty, repetition_penalty, drafts})` decides the next tokens and gives them (one, or with `drafts` the
  block's drafts the model keeps and the token after them, by speculative sampling when sampling, so they follow the
  model's distribution); `logits()` the next token's logits `(vocab,)` and `accept(id)` a caller's own choice of it
  (a grammar's). A step's last token is decided, not yet run: `pending`, after `tokens` (the tokens run); `length`
  both, `max_len`, `hidden()` (the `(1, width)` state of the last token run, as the output layer gets it), `stats` (`{steps, drafted, accepted}` of the block), `drop_pending()`, `reseed(seed)` (a new reply).
  `drafts(most)` is the count of drafts that pays for the next step, by how many of the reply's so far were kept.
  `snapshot()` is a context as this one stands, sharing its caches: of a context and its snapshots only one goes on
  (going on writes the caches past their shared length), so a script makes one context and a snapshot of it for each
  sequence, and keeps a snapshot to go back to (a turn's prompt where the messages end). The recurrent layers'
  state cannot be cut back to a shorter length, so a script goes back only to a snapshot.
- Images: a `Qwen4Image` has its `hash` (its identity), `rows`, `cols` and `tokens`. With the option `vision`, the vision
  tower's GGUF (`mmproj-*.gguf`), the model's `encode(bytes)` gives one of an image's file (a `Uint8Array`: PNG, JPEG, GIF
  or WebP), named and sized at once and encoded when a prompt that has it is run or queued, or before that a turn at a
  time: the image's `run(ms)` goes on for about that long (a part of the tower runs whole) and says whether it is done, so a
  script steps its other calls in between. `vision_seconds(tokens)` is about how long one takes where the tower is on the
  CPU, null on a GPU; `vision` says where the plan
  put the tower, null without one (a tower that does not load is logged and left out). `image(embeds, {rows, cols,
  hash})` gives one of embeddings made elsewhere, a row for each token; with `null` for them it is named now and `fill(embeds)`
gives them before it runs. `{positions, advance, embedded, hash}` in place of the rows and columns lays its tokens out any
other way: the time, row and column of each from the position the first would have as text, how many positions they take, and
which of them have an embedding (as pairs from and to), the others being ordinary tokens between them. So a picture with its
marks is one image, and so is a sound. For a body whose file names no image token the option `image_token` gives its text. Messages are a caller's JSON, so ask
  `is_image(value)`, never an object's shape. A prompt has `image_token` once for each of
  its tokens, between the vision start and end tokens, and `prefill(ids, images)` and `queue(ids, images)` take where
  each is, `[{start, image}]`; an image token that is no image's is refused, and `check(ids, images)`
  refuses the same of a whole prompt before its first piece is queued. **Two images of a size have the same
  tokens**, so never compare `tokens` to see whether a prompt goes on from a context: `common(ids, images)` says how many
  of the context's tokens the prompt starts with, its images' hashes compared and never a part of one counted, and the
  prompt goes on from it when that is all of them. `images` are those it holds (`[{start, tokens, rows, cols, hash}]`).
  `inside_image` is true of a context whose prompt was dropped inside an image: nothing goes on from it. A
  `Qwen4Parked` has `images` and `common` too. Past an image a token's position is less than its place (an image takes
  as many positions as its longer side), which the model sees to.
- `park(sharing)` copies a context to host memory, a `Qwen4Parked`: its recurrent states, pending pairs and logits,
  and its caches as far as it goes. `sharing`, a context of the same caches parked with it (the whole of a
  conversation, this its snapshot), lends its copy of the caches where that holds this context. A `Qwen4Parked` has
  `tokens`, `pending`, `length`, `bytes` (its own), `cache_bytes` (its caches' copy), `shares_caches(other)`, and
  `resume(slot)`: the context back on the device, written into the caches of `slot` (a context, or a snapshot of one)
  and sharing them as a snapshot does. A script keeps conversations past its contexts on the device this way (a
  conversation past QSA's 2048 positions resumes to the token, its sampling's seed and all).

**Dispose of each context you are done with** (`dispose()`): it holds about 66 MB of states on the GPUs, which the
collector does not see, so contexts left to it fill a GPU within some twenty calls. Its snapshots are contexts of their own.
The model and its contexts declare no bytes to the collector: the engine admits such a model by its catalog
settings' `places_itself` (its working memory on the host, and its `parked_mb` for parked conversations; the GPUs its
plan's to check). A `Qwen4Parked` declares its host bytes.

## Audio

`ec.ml.audio`: `decode(bytes, {rate, max_seconds})` (WAV or Ogg Opus to a float32 signal at `rate`, 16000 by
default, from 1000 to 192000; at most `max_seconds`, 600 by default), `resample(x, from, to)` (at 16-bit precision, the call audio's resampler), `mel_spectrogram(x, opts)` and
`mel_filterbank(opts)` (torchaudio's names and defaults; `norm`, `mel_scale`), `stft(x, {n_fft, hop_length,
win_length, window, center, pad_mode, normalized})` giving `{real, imag}`, `istft(real, imag, {..., length})`, and
`whisper_log_mel(x, {n_mels})` (ours: Whisper's and Qwen3-ASR's features).

## Tokens

`ec.ml.tokenizer(source)`: a `tokenizer.json`, a directory (its `tokenizer.json`, or `vocab.json` and `merges.txt`),
a `.gguf`, or a GGUF state dict. Each file a directory's tokenizer reads must resolve inside the model's directory.
`encode(text, {add_special_tokens, split_special_tokens})` gives an `Int32Array`; `split_special_tokens` (Hugging
Face's option) encodes a special token's text inside `text` as ordinary text, so untrusted text (a document, a query)
cannot carry a control token such as `<|im_end|>`, while the template's own special tokens are still added (the first
such call keeps a second copy of the tokenizer). `decode(ids, {skip_special_tokens})` takes an array, a typed array or
a tensor; `token_to_id`, `id_to_token`, `vocab_size`, and `added_tokens`: the text of every added token, special or
not (a GGUF's control and user-defined tokens), which an encode turns into the token wherever it occurs, so a chat
script makes them ordinary text in untrusted messages (`ml/chat.js`).

## Files

`ec.ml.read_text(file)` gives a UTF-8 text file of the model's directory, and `ec.ml.read_json(file)` a JSON file
parsed (a checkpoint's `config.json`), each at most 16 MiB. A file is named as `load` names one: relative to the
model's directory, or absolute inside it.

`ec.ml.read_image(bytes, {max_area, multiple, dtype, device})` is the pixels of an image a call came with, a PNG, JPEG,
GIF or WebP file, as a tensor `(1, 3, height, width)` of -1 to 1. It is brought to at most `max_area` pixels with its
proportions kept (one within them keeps its size), then cut at its middle to sides that are whole multiples of
`multiple` (1), upright, on white where it is transparent. A file past the limits of a chat's images, or
that does not decode, is refused as the caller's mistake. With `{width, height}` in place of those two it is resampled to
just that size, whatever its shape. `ec.ml.image_size(bytes)` is its upright `{width, height}`, from its headers alone, and
`ec.ml.sha256(...parts)` names strings and `Uint8Array`s in 64 hexadecimal digits (an image's identity, above).

## Libraries

`ec.ml.require(name)` loads a shared library (`require('lib/transformer.js')`) from the first of the session's
library roots that has it (a component's `ml/` directory). The name is a plain relative path; the file must resolve
inside its root. It runs once per runtime as a script module whose value is an object, `({ ... })`, and every later
`require` of it gives the same value. A library may require others; a cycle is an error. Libraries run in one global
scope, so the framework's are written `(() => { ...; return {load} })()`, their helpers private.

The framework's audio libraries (`component://framework/ml/lib`), each `load(state_dict, config)` over the checkpoint's
own names and its `config.json`:

- `lib/audio_encoder.js`: Qwen3-ASR's audio tower. `features(pcm16k)` gives the 128 log-mel features (`frames =
  samples / 160`); `encode(features, {start})` the `(tokens_for(frames), 1024)` embeddings that take the place of
  the prompt's `<|audio_pad|>` tokens, 13 per second (`tokens_for`, `tokens_for_samples`). Attention stays within
  windows of 800 frames (104 tokens), so `{start}` at a window boundary encodes only the windows from there. The
  features are not so local: `whisper_log_mel` floors each value against the whole signal's maximum and
  reflect-pads its end, so a streaming caller computes the features once over the audio it has (or with a fixed
  normalization) rather than joining the features of pieces.
- `lib/codec/qwen3_tts_tokenizer.js`: the decoder of Qwen3-TTS's 12 Hz speech tokenizer, codes `(16, frames)` to
  24 kHz, 1920 samples a frame. `decode(codes)` decodes as the reference does: chunks of 300 frames (`chunk_size`),
  each restarted with 25 frames of left context. `stream()` gives `push(codes)`, the new frames' samples, carrying
  every layer's causal state with nothing held back: one causal pass over all that was pushed, equal to `decode()` up
  to `chunk_size` frames and seamless past it, where `decode()` restarts. No frames give an empty result, and a push
  that throws leaves the stream as it was. `finish()` and `reset()` start it again. A push costs a fixed part (every
  layer's weights are read) and a part per frame, so pushing a few frames at a time is cheaper per frame than one.

- `lib/nemotron_encoder.js`: the streaming encoder of NVIDIA's Nemotron 3.5 ASR 0.6B (a cache-aware FastConformer), for a
  model that hears live. `load(state_dict, config, {prime_frames, lag_frames})`, then `open()` gives a stream whose
  `push(pcm16k)` takes sound of any length and gives a row of 1024 for each 80 ms, two at a time, equal however the sound
  is cut. A row hears at most 80 ms past its own. It has no text of its own: the transducer is not here.

- `lib/minicpm_o.js`: MiniCPM-o 5.5's eyes and ears. `load({vision, audio}, {device, vision_dtype, audio_dtype})` opens its
  two GGUF files; `picture(bytes, {slices})`, `sound(bytes, {every})` and `video(frames, sound, {every})` each give the text
  they are in the prompt, their spans of tokens with the positions of each, and `run(ms)`, a turn of encoding them.
  `ml/minicpm_o.js` hands them to `ml/qwen4.js` (its `load`'s third argument, `senses`). `listen()` gives a stream whose
  `hear(pcm)` takes a second of sound and gives its 10 rows. `lib/minicpm_live.js` holds its live conversation, on a context
  that `ml/qwen4.js`'s `lend(model)` takes from its chats and gives back.
- `lib/minicpm_voice.js`: MiniCPM-o 5.5's voice. `load({speech, encoder, flow, extra, vocoder, prompt}, {device, flow_dtype,
  speech_dtype})`, then `turn({seed})` for each reply, whose `say(ids, hidden, last)` takes the reply's tokens and the
  language model's state after each (`hidden()` of its context) and gives 24 kHz sound; `last` ends the reply.

`lib/duplex_heads.js` is what AmphionLive adds to a language model so that it hears while it writes: `project`, `fuse` and
`stop` over a stream's `state()`. `ml/amphionlive.js` is written on both and `lib/transformer.js`.

The framework's `ml/lib/transformer.js` is a decoder-only transformer with settings (Qwen3 first, Llama-like models
and Qwen3.5's text model, with `DeltaLayer`s, by the same settings): `config(json, overrides)` from a checkpoint's `config.json` or a GGUF's `sd.config()` (linear and
Llama 3 rotary scaling; a GGUF's `rope_freqs.weight`), `load(sd, settings)` by the
checkpoint's own weight names, `pad(rows, {pad_id, side})`, and `forward(model, ids, {attention_mask, cache,
logits_at, vocab_rows})` for a batched prefill or a decode step over `new_cache(model)`, with logits only at the
positions and for the token ids asked. A model fed embeddings instead of token ids (a speech model's talker) passes
`inputs_embeds` `(batch, seq, hidden)` with `ids` `null`, and names its embeddings with the `embed` override (`null`
for none). Its header comment is the reference; `ml/qwen3_embed.js`, `ml/qwen3_rerank.js`, `ml/qwen3_tts.js` and `ml/chat.js` (any of its
architectures from a published GGUF, unchanged) are written on it, and `ml/qwen3_asr.js` on it and `lib/audio_encoder.js` (a prefill over embeddings it makes itself: a
view of the model whose `embed.forward` gives them) ([Built-In-Models](../ai/Built-In-Models.md#the-frameworks-models)).

## Devices

`ec.ml.devices()` lists the devices this binary can compute on, each `{name, kind, engine, default, accelerate}`
(`engine`: `candle`); the session's is `default`, and `accelerate` is true for candle's CPU in an Accelerate build. The
hardware detection may add to each entry.

The devices are candle's, as the helper was built: `cpu`, `metal`, `cuda` and `vulkan` (`cuda:1` and `vulkan:1` for
another GPU; [Built-in models, Devices and `auto`](../ai/Built-In-Models.md#devices-and-auto)). A script reads the same
on each: the dtypes (a comparison gives `uint8`), the results within each operation's tolerance, and for a bad
operation (shapes, dtypes, dims, an index past its dim) candle's error. A GPU that lacks a dtype (NVIDIA's Vulkan has
no bfloat16, Metal and Vulkan no float64) refuses a tensor of it, where a load converts to float32. A device the
helper was not built with (`x.to('vulkan')` in a build without Vulkan) is an error.

## Memory

A tensor's storage is outside the script's heap. What holds memory declares it to the collector, so tensors press it
as heap bytes do and count toward the runtime's heap cap:

- **A tensor object** declares its storage's bytes. Every object over one storage declares it (a `narrow`, a
  `reshape` or a `transpose` keeps the whole storage alive however long its base lives), so the count errs high,
  never low.
- **A loaded checkpoint's tensor declares 0**, and so does any view of it (`sd.get(name)`, `w.t()`, a layer's
  `weight`): the weights are the process's shared cache, which the model's admission control accounts for, not each
  session's heap. A tensor computed from a weight (`w.mul(2)`, `w.t().contiguous()`, a dequantized GGUF weight) is
  counted.
- **A `KVCache`** declares its key and value buffers; **a state dict made from tensors** the tensors it holds; **an
  `nn` layer** what it holds that its state dict does not (a folded weight norm, an LSTM's summed biases).
- **An operation whose size the script sets** (`zeros`, `randn`, `full`, `arange`, `repeat`, `pad`,
  `interpolate`, a convolution, a broadcasting `add`, `matmul`, `cat`, `audio.decode`, `audio.resample`) reserves its
  bytes against the cap before it allocates: past it, a `RangeError` names the operation and the size, and nothing is
  allocated. (Below 1 MiB the cap is checked right after.)

Still, free what you are done with:

- **`ec.ml.scope(fn)`** frees every tensor made while `fn` runs when it returns, except those in its result (a
  tensor, or arrays and plain objects holding tensors, own data properties only, at most 64 deep and 10,000
  containers; past that it throws), which pass to the enclosing scope. On a throw it frees them all. Put one around
  every step of a loop.
- **`ec.ml.keep(x)`** takes the tensors in `x` out of every open scope: state that lives across steps (an LSTM's
  `[h, c]`, a stream's buffer).
- **`x.dispose()`** or **`ec.ml.dispose(value)`** frees a tensor object's hold on its storage now; the storage goes
  when nothing else holds it (another view, a cache, a layer). A method of a freed tensor throws
  `<method>: the tensor was disposed`.
- **`ec.ml.memory()`** gives `{tensors, bytes, scopes, calls, native_ms}`: the live tensor objects, the bytes they
  declare and the open scopes. A regression test fails a script whose live tensors or bytes grow per step. `calls`
  and `native_ms` are the `ec.ml` calls the runtime made and the milliseconds spent in them, for measuring a script's
  overhead: they count only while a measurement has turned the count on (`moqui_ml::js::count_calls`, never on in a
  server), and stay 0 until it is. `scope` and `require` are counted but not timed, since they run script code.
- **`ec.ml.synchronize(value?)`** waits until the devices of the tensors in `value` (the session's device without
  any) have run the work queued on them. A GPU's operations return before they run, so a time taken after a model's
  call can end before its work does; the framework's chat scripts call it at a prompt's end, so that `prefill_ms` is the
  prompt's whole time. Nothing on the CPU.

## Errors

Every failure is a JavaScript exception the script can catch. An operation's names the operation, its operands' shapes
and dtypes, and why: `matmul (input [2, 3] f32, other [4, 5] f32): shape mismatch in matmul`. A wrong argument is a
`TypeError` (`add: expected a Tensor or a number`) or a `RangeError` (`transpose: dim 5 is out of range for a tensor
of rank 2`). The session's interrupt and the heap cap are the engine's own (`out of memory` is catchable).

The user of a call is told only that the model failed; the error is in the log and on System's Built-in page. A script that
refuses what the request asks for (a voice the model lacks, a text too long) throws an error that begins with
`request refused: `, and an image one with `image refused: `: the caller is then told the rest of that line.

## Differences from PyTorch

- Nested JavaScript arrays give float32 unless a `dtype` says: JavaScript does not tell `1` from `1.0`. `arange` with
  whole-number bounds gives int64, as in PyTorch.
- `bool` is uint8, and comparisons give uint8.
- `view` copies when the layout needs it, as `reshape` does.
- `randn`, `rand` and `multinomial` are seeded and reproducible, but not PyTorch's stream: the same seed does not
  give PyTorch's numbers.
- `einsum` does not take a label repeated within one operand (a diagonal, `ii->i`).
- `conv2d` needs the same stride and dilation in both dims; `audio.resample` works at 16-bit precision.
- No complex dtype, no autograd, no in-place methods (`add_`).
