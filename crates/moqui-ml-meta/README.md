# moqui-ml-meta

What the built-in machine learning engine knows of its models and the machine, without the engine itself
([ML-Helper](../../plans/archive/ML-Helper.md) §2.1, H-3): no candle and no Burn, so the server can read them when the
engine runs in a helper process. [moqui-ml](../moqui-ml/README.md) depends on it and re-exports each module at its old
path (`moqui_ml::catalog`, `moqui_ml::store`, `moqui_ml::hardware`, `moqui_ml::device::DeviceKind`).

- `src/catalog`: a component's `ml/catalog.json`, its models and their files at pinned revisions, a weight file's dtype
  rules, and the families a binding may name (`family`, `devices`, and `keeps_up_on`, the device classes a variant
  keeps up on; plans/archive/ML-Helper.md H-6, H7).
- `src/store`: the models under `ml@models-location` in `hf download`'s layout, listed, verified, fetched through the
  host's `Fetch` (resumed, hash-checked) and removed; `download.rs`, the `Fetch` the server and the standalone helper's
  `pull` share over the host's HTTP `Transport` (redirects, ranges, the stall); `location.rs`, what may be a model's own
  files location; a model added by hand and its confirmed script; `need.rs`, a
  model's memory need from its safetensors headers (where a device holds the weights, `HeldOn`, is moqui-ml's to say,
  as it opens the device; on a GPU, `LoadOn`, at the dtype each file loads at there).
- `src/hardware`: the CPU, SIMD features, memory, GPUs (nvidia-smi, `/sys/class/drm`, Apple silicon) and the hints, for
  a build described by a `BuiltWith`; moqui-ml's `hardware::detect` passes its own build and, in a metal build, the
  Metal device.
- `src/device.rs`: the device names `ml@device` and a model's row give (`DeviceKind`) and a build's flags (`BuiltWith`).

The catalog, store and engine settings are described in [Built-In-Models](../../docs/ai/Built-In-Models.md).

## Test

```sh
cargo test -p moqui-ml-meta
cargo test -p moqui-ml-meta -- --ignored the_hf_layout   # a model downloaded with `hf` against its catalog entry
cargo tree -p moqui-ml-meta | grep -E 'candle|burn|gemm' # nothing: scripts/check-packages.sh checks it
```
