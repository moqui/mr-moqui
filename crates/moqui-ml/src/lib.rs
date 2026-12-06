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

//! The machine learning engine's native core (plans/Machine-Learning.md §2.1, §2.1.1, phase M5): candle and the small
//! set of native operations around it that model scripts, written against `ec.ml`, call.
//!
//! - [`device`]: the CPU, Metal and CUDA as this binary was built, and `auto`.
//! - [`weights`]: safetensors (single or sharded) and GGUF into a [`weights::StateDict`], through a process-wide cache
//!   so every session shares one copy; quantized GGUF weights stay quantized for matrix multiplies.
//! - [`tokenizer`]: Hugging Face tokenizers from `tokenizer.json`, from `vocab.json` and `merges.txt`, or from a GGUF.
//! - [`ops`]: the fused blocks: scaled dot product attention, RoPE, the norms, softmax, sampling and a key/value cache.
//! - [`audio`]: the FFT, STFT and its inverse, mel filter banks and spectrograms, Whisper's log-mel features.
//! - [`js`]: the `ec.ml` bindings on quickjs-oxide (§2.1.2): PyTorch's names for model scripts, `js::install`.
//!
//! Every function takes and gives `candle_core::Tensor`s with PyTorch's layouts and meaning (§2.1.2), and fails with
//! an [`Error`] that names the operation, its operands' shapes and dtypes, and why. No framework dependency: the
//! server, the desktop app and the Android app link it; the `ec.ml` bindings ([`js`]) sit on top.

pub mod audio;
pub mod device;
pub mod error;
pub mod js;
pub mod ops;
pub mod tokenizer;
pub mod weights;

#[cfg(test)]
mod testdata;

pub use candle_core;
pub use error::{Error, Result};
