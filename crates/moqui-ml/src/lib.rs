/*
 * This software is in the public domain under CC0 1.0 Universal plus a
 * Grant of Patent License.
 *
 * To the extent possible under law, the author(s) have dedicated all
 * copyright and related and neighboring rights to this software to the
 * public domain worldwide. This software is distributed without any
 * warranty.
 *
 * You should have received a copy of the CC0 Public Domain Dedication
 * along with this software (see the LICENSE.md file). If not, see
 * <http://creativecommons.org/publicdomain/zero/1.0/>.
 */

//! The machine learning engine's native core (plans/archive/Machine-Learning.md §2.1, §2.1.1, phase M5): a tensor
//! engine and the small set of native operations around it that model scripts, written against `ec.ml`, call.
//!
//! - [`tensor`]: the one tensor type every module uses, over candle's, with candle's names and semantics.
//! - [`device`]: the devices as this binary was built (the CPU, Metal, CUDA, Vulkan), and `auto`.
//! - [`weights`]: safetensors (single or sharded) and GGUF into a [`weights::StateDict`], through a process-wide cache
//!   so every session shares one copy; quantized GGUF weights stay quantized for matrix multiplies.
//! - [`tokenizer`]: Hugging Face tokenizers from `tokenizer.json`, from `vocab.json` and `merges.txt`, or from a GGUF.
//! - [`grammar`]: output held to a JSON schema, as a mask on a decoding step's logits (a tool call's arguments).
//! - [`ops`]: the fused blocks: scaled dot product attention, RoPE, the norms, softmax, sampling and a key/value cache.
//! - [`audio`]: the FFT, STFT and its inverse, mel filter banks and spectrograms, Whisper's log-mel features.
//! - [`session`]: model scripts run in sessions, a thread and a script runtime each, behind messages, and the
//!   [`session::Engine`] around them: thread and queue bounds with a fair share per caller, the compute pool, memory
//!   admission, load at first use and idle unload (§2.1.3, §2.1.4).
//! - [`catalog`]: a component's `ml/catalog.json`, the models its scripts run and their files at pinned revisions; and
//!   [`store`]: the models kept under `ml@models-location`, verified, fetched through the host's HTTP client, removed,
//!   or added by hand with a confirmed script (§2.3).
//! - [`hardware`]: the CPU, its SIMD features, memory and GPUs, and what this binary was built with (§2.4).
//! - The catalog, the store and hardware detection are `moqui-ml-meta`'s, which has no candle
//!   (plans/archive/ML-Helper.md §2.1), re-exported here at their old paths; what needs a device opened (where weights
//!   are held on it, the Metal GPU) is added here.
//! - [`wire`]: the engine's types to and from the helper protocol's (`moqui-ml-proto`).
//! - [`speech`]: small speech models for a weak CPU, whole in Rust on their authors' runtimes (feature `small-speech`).
//! - [`js`]: the `ec.ml` bindings on quickjs-oxide (§2.1.2): PyTorch's names for model scripts, `js::install`.
//!
//! Every function takes and gives [`tensor::Tensor`]s with PyTorch's layouts and meaning (§2.1.2), and fails with an
//! [`Error`] that names the operation, its operands' shapes and dtypes, and why. No framework dependency: the
//! server's engine helper (moqui-ml-helper, plans/archive/ML-Helper.md H1), the desktop app and the Android app link
//! it; the
//! `ec.ml` bindings ([`js`]) sit on top.

pub mod audio;
pub use moqui_ml_meta::catalog;
pub mod device;
pub mod error;
pub mod grammar;
pub mod hardware;
pub mod js;
pub mod ops;
pub mod session;
pub mod speech;
pub mod store;
pub mod tensor;
pub mod tokenizer;
pub mod weights;
pub mod wire;

#[cfg(test)]
mod testdata;

/// candle itself, for the timings of candle's own paths (tests/candle_bench.rs, decoder_bench.rs);
/// the crate's API is [`tensor`]'s.
pub use candle_core;
pub use error::{Error, Result};
