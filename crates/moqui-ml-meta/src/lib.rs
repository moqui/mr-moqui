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

//! What the built-in machine learning engine knows of its models and the machine, without the engine itself
//! (plans/archive/ML-Helper.md §2.1, H-3): the server reads these when the engine runs in a helper process, and
//! `moqui-ml` re-exports them at their old paths (`moqui_ml::catalog`, `moqui_ml::store`, `moqui_ml::hardware`, and
//! `moqui_ml::device`'s [`device::DeviceKind`] and [`device::BuiltWith`]). No candle: what needs a device
//! opened (where a model's weights are held on it, the Metal GPU's working set) stays in `moqui-ml`.
//!
//! - [`catalog`]: a component's `ml/catalog.json`, the models its scripts run and their files at pinned revisions
//!   (plans/archive/Machine-Learning.md §2.3).
//! - [`store`]: the models kept under `ml@models-location`, verified, fetched through the host's HTTP client, removed,
//!   or added by hand with a confirmed script; and [`store::need`], a model's memory need from its weight files'
//!   headers (§2.1.4).
//! - [`hardware`]: the CPU, its SIMD features, memory and GPUs, and the hints for what a build of another kind would
//!   use (§2.4).
//! - [`device`]: the device names `ml@device` and a row give ([`device::DeviceKind`]) and what a binary was built
//!   with ([`device::BuiltWith`]).
//! - [`device_probe`]: the record of an integrated GPU's probe against the CPU (plans/archive/Candle-Vulkan.md VK4), which the
//!   engine writes and the server reads.
//! - [`kernels`]: where the GPU backends keep what they compile, that record with it.

pub mod catalog;
pub mod device;
pub mod device_probe;
pub mod hardware;
pub mod kernels;
pub mod store;
