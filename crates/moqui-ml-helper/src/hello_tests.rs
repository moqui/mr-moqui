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

//! What the helper sets in its own environment.

use super::set_own_env;

/// CUDA's `cuda:N` is nvidia-smi's GPU N (the PCI bus's order), as the server's detection numbers them.
#[test]
fn the_helper_numbers_cudas_gpus_in_the_pci_buss_order() {
    set_own_env();
    assert_eq!(std::env::var("CUDA_DEVICE_ORDER").as_deref(), Ok("PCI_BUS_ID"));
}
