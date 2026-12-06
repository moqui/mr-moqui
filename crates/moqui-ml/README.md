# moqui-ml

The machine learning engine's native core ([Machine-Learning](../../plans/Machine-Learning.md) §2.1, §2.1.1, phase
M5): candle and the small set of native operations model scripts call through `ec.ml`. No framework dependency, so the
server, the desktop app and the Android app link it. Functions take and give `candle_core::Tensor`s with PyTorch's
layouts and meaning; an `Error` names the operation, its operands' shapes and dtypes, and why.

- `src/device.rs`: the CPU, Metal and CUDA as built (features `metal`, `cuda`, `accelerate`; never `mkl`), and `auto`.
- `src/weights`: safetensors (single, or sharded through `model.safetensors.index.json`) and GGUF into a `StateDict`
  (`get`, `prefix`, `has`, `keys`, `meta`, `matmul`). Floating point tensors load at f32 on the CPU unless a dtype is
  asked for; GGUF's quantized tensors stay quantized for `QMatMul`. A process-wide cache keyed by canonical path, size,
  modified time and a header hash shares one copy between sessions (the whole file's SHA-256 is a check when asked).
  Every file, shards included, must resolve inside `LoadOptions::root` when given. Pickles are refused.
- `src/tokenizer.rs`: Hugging Face tokenizers (fancy-regex, no C) from `tokenizer.json`, from `vocab.json` and
  `merges.txt` with `tokenizer_config.json`'s added tokens (as Qwen3-ASR and Qwen3-TTS ship), or from a GGUF's `gpt2`
  vocabulary.
- `src/ops`: the fused blocks: `scaled_dot_product_attention` (causal top left or bottom right, masks, grouped-query;
  a fully masked row stays finite), `rope` (half and interleaved, cos and sin per pair or Hugging Face's full width), `rms_norm`, `layer_norm`, `group_norm`, `softmax`, `log_softmax`, `sample` and `KVCache`.
- `src/audio`: `rfft`/`irfft`, `stft`/`istft` (real and imaginary tensors), `hann_window`, `mel_filterbank` (HTK and
  Slaney), `mel_spectrogram` and `whisper_log_mel` (Qwen3-ASR's features).
- `src/ops` also has what candle lacks that `ec.ml` needs: `einsum`, `topk`, `sort` and `cumsum` along any dim,
  `tril`/`triu`, `pad`'s modes, `interpolate`, an LSTM, batch norm, weight norm, seeded `randn` and `multinomial`.
- `src/js`: the `ec.ml` bindings on quickjs-oxide ([JS-ML](../../docs/dev/JS-ML.md)): `js::install(context, MlEnv)`
  puts a global `ec` with only `ml` and `logger` on a model script's context.

The crate builds at opt-level 3 in dev and test (`.cargo/config.toml`), as its audio loops need.

## Test

```sh
cargo test -p moqui-ml                                  # the regression tests, on fixtures in testdata/
cargo test -p moqui-ml -- --ignored                     # opt-in: the real Qwen3 vocabularies, weights and audio
cargo test -p moqui-ml --features metal -- --ignored    # and the fused blocks on Metal
```

The opt-in tests need `runtime/models/qwen3-asr-0.6b`, `runtime/models/qwen3-embedding-0.6b` and
`target/ml-ref/audio/fox16k.wav`. The fixtures are made once, outside the tests, by the scripts in `testdata/gen` with
the reference environment (PyTorch, torchaudio, librosa, transformers); `--real` also writes the opt-in tests'
summaries from the real models:

```sh
target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/ops.py
target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/audio.py [--real]
target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/tokenizer.py [--real]
target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/weights.py
target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/js_ops.py           # ec.ml against PyTorch
target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/js_chat_template.py # needs qwen3-embedding-0.6b
```
