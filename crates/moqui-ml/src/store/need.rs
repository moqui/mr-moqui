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

use crate::device::{DeviceKind, Engine};
use crate::tensor::Device;

/// Where `device` holds a model's weights: candle's CPU, another engine's CPU (Burn's Flex), or a GPU.
pub fn held_on_device(device: &Device) -> HeldOn {
    match device {
        Device::Cpu => HeldOn::CandleCpu,
        d if d.is_cpu() => HeldOn::Cpu,
        _ => HeldOn::Gpu,
    }
}

/// On `engine`'s device `kind`; that engine's CPU when the device does not open (as a session then runs).
pub fn held_on(engine: Engine, kind: DeviceKind) -> HeldOn {
    match crate::device::device(engine, kind) {
        Ok(device) => held_on_device(&device),
        Err(_) if engine == Engine::Candle => HeldOn::CandleCpu,
        Err(_) => HeldOn::Cpu,
    }
}
