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

//! What a model needs in memory: `moqui_ml_meta::store::need` (the weights' sizes from their files' headers), and
//! where a device holds them, which needs the device opened (plans/archive/ML-Helper.md §2.1).

pub use moqui_ml_meta::store::need::*;

use crate::device::DeviceKind;
use crate::tensor::Device;

/// Where `device` holds a model's weights: the CPU or a GPU.
pub fn held_on_device(device: &Device) -> HeldOn {
    HeldOn::of_cpu(device.is_cpu())
}

/// On the device `kind`; the CPU when the device does not open (as a session then runs).
pub fn held_on(kind: DeviceKind) -> HeldOn {
    crate::device::device(kind).map_or(HeldOn::Cpu, |device| held_on_device(&device))
}
