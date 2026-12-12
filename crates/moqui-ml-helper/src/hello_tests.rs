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

//! What the helper sets in its own environment, and the engine its hello says its GPU runs on.

use super::{gpu_engine, set_own_env};
use moqui_ml::device::BuiltWith;
use moqui_ml_proto::types::TensorEngine;

/// CUDA's `cuda:N` is nvidia-smi's GPU N (the PCI bus's order), as the server's detection numbers them.
#[test]
fn the_helper_numbers_cudas_gpus_in_the_pci_buss_order() {
    set_own_env();
    assert_eq!(std::env::var("CUDA_DEVICE_ORDER").as_deref(), Ok("PCI_BUS_ID"));
}

/// Burn's in a build whose only GPU backends are Burn's (the Vulkan helper); candle's where candle has a GPU of its
/// own, its Vulkan included.
#[test]
fn the_hello_names_burn_for_the_gpu_only_where_candle_has_none() {
    let built = |names: &[&str]| BuiltWith::from_names(names);
    assert_eq!(gpu_engine(&built(&["cpu", "burn", "burn-vulkan"])), TensorEngine::Burn);
    assert_eq!(gpu_engine(&built(&["cpu", "vulkan"])), TensorEngine::Candle);
    assert_eq!(
        gpu_engine(&built(&["cpu", "vulkan", "burn", "burn-vulkan"])),
        TensorEngine::Candle
    );
    assert_eq!(gpu_engine(&built(&["cpu"])), TensorEngine::Candle);
}
