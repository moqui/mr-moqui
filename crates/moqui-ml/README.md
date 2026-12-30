# moqui-ml

The machine learning engine's native core ([Machine-Learning](../../plans/archive/Machine-Learning.md) §2.1, §2.1.1,
phase M5): a tensor engine and the small set of native operations model scripts call through `ec.ml`. No framework
dependency, so the server's engine helper ([moqui-ml-helper](../moqui-ml-helper/README.md), plans/archive/ML-Helper.md
H1), the desktop app and the Android app link it; the server itself does not. Functions take and give `tensor::Tensor`s
with PyTorch's layouts and meaning; an `Error` names the operation, its operands' shapes and dtypes, and why.

- `src/tensor`: the one tensor type the crate uses: `Tensor`, `DType`, `Device` and the shape vocabulary with
  candle's names and semantics, `Tensor` wrapping candle's. What reaches past the facade into candle (the CPU fast
  paths' storage reads, `snake`'s `CustomOp1`, quantized weights, the GGUF reader) goes through `Tensor::as_candle` and
  `Tensor::from_candle`, each with a general path beside it. A second engine under it, Burn's, was removed once candle
  had Vulkan; [ML-Burn-Engine](../../plans/archive/ML-Burn-Engine.md) records the design and the commit that last had
  it.

- `src/device.rs`: the devices as built: the CPU, Metal, CUDA and Vulkan (features `metal`, `cuda`, `vulkan`,
  `accelerate`; never `mkl`; plans/archive/Candle-Vulkan.md); and `auto`: CUDA, Metal, a discrete Vulkan GPU, then an
  integrated one that won its probe against the CPU (`src/device_probe.rs`, kept in the kernel cache), else the CPU.
  `gpu_memory`: a GPU's free and total memory for admission (CUDA and Metal by their own reading, Vulkan by its budget
  or estimated; plans/archive/ML-Helper.md H-6).
- `src/weights`: safetensors (single, or sharded through `model.safetensors.index.json`) and GGUF into a `StateDict`
  (`get`, `prefix`, `has`, `keys`, `meta`, `matmul`). Floating point tensors load at f32 on the CPU unless a dtype is
  asked for; GGUF's quantized tensors stay quantized for `QMatMul`. A quantizing load (`quantize`, candle's CPU) reads
  each tensor at its first use and holds a linear weight only at q8_0, quantized from the file's bytes; `only` keeps
  the tensors under a prefix. A process-wide cache keyed by canonical path, size, modified time, a header hash, the
  dtype, device, quantization and prefix shares one copy between sessions (the whole file's SHA-256 is a check when
  asked).
  Every file, shards included, must resolve inside `LoadOptions::root` when given. Pickles are refused. A llama, Qwen2
  or Qwen3 GGUF reads by transformers' names, a Llama's Q and K rows unpermuted, with `StateDict::config` the
  `config.json` its metadata stands for (`src/weights/hf.rs`, plans §2.11).
- `src/grammar`: output held to a JSON schema or a tool call (`ec.ml.Grammar`): the schema subset tool calls use,
  compiled to a pushdown matcher over bytes, and the mask of a step's logits by a trie of the vocabulary's token bytes.
- `src/tokenizer.rs`: Hugging Face tokenizers (fancy-regex, no C) from `tokenizer.json`, from `vocab.json` and
  `merges.txt` with `tokenizer_config.json`'s added tokens (as Qwen3-ASR and Qwen3-TTS ship), or from a GGUF's `gpt2`
  vocabulary.
- `src/ops`: the fused blocks: `scaled_dot_product_attention` (causal top left or bottom right, masks, grouped-query;
  a fully masked row stays finite), `rope` (half and interleaved, cos and sin per pair or Hugging Face's full width), `rms_norm`, `layer_norm`, `group_norm`, `softmax`, `log_softmax`, `sample` and `KVCache`.
  For a decoder step: `linear` (a few rows of f32 on the CPU by weight rows over the compute pool, at memory speed,
  where candle's matmul is a third of it), attention computed directly for a few queries on the CPU, and
  `DecoderLayer`, a whole pre-norm decoder layer in one call (`ec.ml.nn.DecoderLayer`).
- `src/session`: model scripts in sessions (a thread and a quickjs-oxide runtime each, `ec.ml` and `ec.logger` only),
  the mode contracts typed at the boundary, failures kept in their session (`catch_unwind`, a deadline, a stop), and
  the `Engine`: session threads, bounded per-mode queues with a fair share per caller, the compute pool (`ml@threads`,
  low priority), memory admission (on a GPU against its free memory, at the dtype the files load at there), load at
  first use and idle unload. `reply.rs`: a call's events, at most 64 chunks waiting for the caller (the script waits
  for room).
- The catalog, the model store, the memory need and hardware detection are
  [moqui-ml-meta](../moqui-ml-meta/README.md)'s, which has no candle, re-exported here at their old paths
  (`moqui_ml::catalog`, `store`, `hardware`, and `device::DeviceKind`); `src/store/need.rs` adds where an opened device
  holds a model's weights (`held_on`), and `src/hardware.rs` this binary's `detect` (its build, and in a metal build the
  Metal device).
- `src/wire.rs`: the session's and engine's types to and from the helper protocol's
  ([moqui-ml-proto](../moqui-ml-proto/README.md), plans/archive/ML-Helper.md §2.1).
- `src/js`: `ec.ml` and `ec.logger` on a model script's runtime.
- `src/audio`: `rfft`/`irfft`, `stft`/`istft` (real and imaginary tensors), `hann_window`, `mel_filterbank` (HTK and
  Slaney), `mel_spectrogram` and `whisper_log_mel` (Qwen3-ASR's features).
- `src/ops/qwen4`: Qwen4 (`qwen4exp`, Qwen4-35B-A3B) from a GGUF: the n-gram hash and its engram table read a row
  at a time, hyper-connections, the per-layer n-gram embedding, Gated DeltaNet, gated attention and the experts
  (stacked, on a GPU or the CPU per layer: `Placement`; whole on a Mac's GPU), and the whole text model (`model.rs`).
  Images in a prompt (`positions.rs`): their tokens' three-part positions, their embeddings, and what a context holds,
  its tokens and its images' hashes. It needs candle at moqui's fork ([Build-Test,
  Forks](../../docs/Build-Test.md#forks)).
- `src/ops/qwen4/vision`: the images of a Qwen4 prompt: one decoded, sized and resampled as llama.cpp does
  (`prepare`, within `ImageLimits` and one budget of memory for the process), the vision tower of the `mmproj` GGUF
  (`Tower`, held at f16 on a GPU; `check_body` says whether it is the model's own), and the encoded image
  and its place in a prompt, which the decoder takes ([Qwen4-Local](../../plans/archive/Qwen4-Local.md#8-vision)).
- `src/ops` also has what candle lacks that `ec.ml` needs: `einsum`, `topk`, `sort` and `cumsum` along any dim,
  `tril`/`triu`, `pad`'s modes, `interpolate`, an LSTM, batch norm, weight norm, seeded `randn` and `multinomial`.
  For the speech codecs' vocoders: a `conv1d` without candle's im2col (dense and depthwise, stride 1) and
  `snake_beta`.
- `src/speech` (feature `small-speech`, which the ML helper turns on and the apps do not): TinyASR, Phonon and Pocket TTS on
  their authors' CPU runtimes, for a machine with no GPU
  ([Built-In-Models](../../docs/ai/Built-In-Models.md#small-speech-models)). TinyASR's source is in
  [`vendor`](vendor/README.md).
- `src/js`: the `ec.ml` bindings on quickjs-oxide ([JS-ML](../../docs/dev/JS-ML.md)): `js::install(context, MlEnv)`
  puts a global `ec` with only `ml` and `logger` on a model script's context.

The crate builds at opt-level 3 in dev and test (`.cargo/config.toml`), as its audio loops need.

## Test

```sh
cargo test -p moqui-ml                                  # the regression tests, on fixtures in testdata/
cargo test -p moqui-ml -- --ignored                     # opt-in: the real Qwen3 vocabularies, weights and audio
cargo test -p moqui-ml --features metal -- --ignored    # and the fused blocks on Metal
MOQUI_ML_TEST_DEVICE=vulkan cargo test -p moqui-ml --features vulkan --lib     # the lib tests on a Vulkan GPU
MOQUI_ML_TEST_DEVICE=vulkan:0 cargo test -p moqui-ml --release --features vulkan --test qwen3_text -- --ignored --nocapture
                                                        # the real embedder and reranker on candle's Vulkan GPU 0
cargo test -p moqui-ml --test qwen3_text                # the framework's Qwen3 text scripts (tests/qwen3_text.rs)
cargo test -p moqui-ml --test qwen3_asr                 # the speech to text script (tests/qwen3_asr.rs)
cargo test -p moqui-ml --test qwen3_tts                 # the framework's text to speech script (tests/qwen3_tts.rs)
cargo test -p moqui-ml --test small_speech              # the small speech models' scripts, on stand-ins
cargo test -p moqui-ml --release --features small-speech --test small_speech -- --ignored --nocapture   # and the models
cargo test -p moqui-ml --test live                      # the live conversation's script, on a tiny model; its header has the real one
cargo test -p moqui-ml --test chat                      # GGUFs on lib/transformer.js and ml/chat.js (tests/chat.rs)
cargo test -p moqui-ml --release --test chat -- --ignored --nocapture   # the real Qwen3 GGUFs, and their timings
cargo test -p moqui-ml --release --test candle_bench -- --ignored --nocapture   # timings of candle's CPU matmul
cargo test -p moqui-ml --release --test decoder_bench -- --ignored --nocapture  # a decoder step's projections and layer
cargo test -p moqui-ml --test qwen4_tiny                # Qwen4's contexts and script with images, on made-up weights
MOQUI_QWEN4_GGUF=<dir> cargo test -p moqui-ml --release --test qwen4 -- --ignored --nocapture # Qwen4 against llama.cpp
MOQUI_QWEN4_GGUF=<dir> cargo test -p moqui-ml --release --test qwen4_images -- --ignored --nocapture # and with an image
MOQUI_QWEN4_MMPROJ=<file> cargo test -p moqui-ml --release --test qwen4_vision agrees -- --ignored --nocapture # its tower
```

The catalog, store, session and engine design and settings, and the framework's model scripts
(`runtime/components/base/framework/ml`), are in [Built-In-Models](../../docs/ai/Built-In-Models.md).

`tests/qwen3_audio_libs.rs` runs the framework's audio libraries (`runtime/components/base/framework/ml/lib`, see
[JS-ML, Libraries](../../docs/dev/JS-ML.md#libraries)) on tiny random weights, and with `--ignored` on the real ones
against `testdata/qwen3_audio`, printing timings (`MOQUI_ML_TEST_DEVICE=metal` with `--features metal` for the GPU).

The model tests (`tests/qwen3_*.rs`, `tests/m0b.rs`) share `tests/common`: the tiny-weight tests on
`MOQUI_ML_TEST_DEVICE`, and the real models on every device this build has, or on `MOQUI_ML_TEST_DEVICE`'s alone when
it names a GPU.

`MOQUI_ML_TEST_DEVICE` (`cpu`, the default, `cuda`, `vulkan`, `metal`) chooses the device of the lib tests (`ec.ml`'s,
the fused blocks' and the weights': fixtures and inputs made there, references on candle's CPU); a check of candle's own
CPU path runs on the CPU alone.

The opt-in tests need `runtime/models/qwen3-asr-0.6b`, `runtime/models/qwen3-embedding-0.6b`,
`runtime/models/qwen3-reranker-0.6b` and `runtime/models/qwen3-tts-0.6b-customvoice`. The speech they hear is committed
in `testdata/audio` (a public domain reading and a voice of Qwen3-TTS; its `NOTICE` says where each is from).
The fixtures are made once, outside the tests, by the scripts in `testdata/gen` with the reference environment
(PyTorch, torchaudio, librosa, transformers, `qwen-asr`, `qwen-tts`); `--real` also writes the opt-in tests' summaries
from the real models. The environment (Python 3.12; `qwen-tts` pins another transformers than `qwen-asr`, so it goes
in without its dependencies):

```sh
uv venv --python 3.12 target/ml-ref/venv
uv pip install --python target/ml-ref/venv/bin/python torch torchaudio qwen-asr librosa soundfile \
    sentence-transformers tokenizers safetensors numpy accelerate einops onnxruntime sox gguf
uv pip install --python target/ml-ref/venv/bin/python --no-deps qwen-tts
```

```sh
target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/recordings.py [<mp3>] [fogg] [ryan] # testdata/audio
target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/ops.py
target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/audio.py [--real]
target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/tokenizer.py [--real]
target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/weights.py
target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/js_ops.py           # ec.ml against PyTorch
target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/js_chat_template.py # needs qwen3-embedding-0.6b
target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/qwen3_text.py [--real] # the Qwen3 text scripts
target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/qwen3_audio_libs.py  # needs the ASR and TTS models
target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/amphionlive.py  # its arguments are in its header; transformers 5.14 or later
target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/qwen3_asr.py   # qwen_asr's transcripts
target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/qwen3_tts.py         # needs the TTS model
target/ml-ref/venv/bin/python -I -B crates/moqui-ml/testdata/gen/chat_gguf.py [--real] # needs `gguf`; --real the 1.7B GGUF
```
