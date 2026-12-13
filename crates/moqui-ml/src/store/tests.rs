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

use super::need::{held_on, held_on_device, HeldOn};
use crate::device::{DeviceKind, Engine};
use crate::tensor::Device;

/// Only candle's CPU quantizes; Burn's CPU (or a build without Burn, which then runs on the CPU) holds f32.
#[test]
fn which_cpu_holds_the_weights() {
    assert_eq!(held_on(Engine::Candle, DeviceKind::Cpu), HeldOn::CandleCpu);
    assert_eq!(held_on(Engine::Burn, DeviceKind::Cpu), HeldOn::Cpu);
    assert_eq!(held_on_device(&Device::Cpu), HeldOn::CandleCpu);
    assert!(held_on(Engine::Candle, DeviceKind::Cpu).quantizes());
    // a GPU this build has not is not opened: candle's CPU then holds them, as a session runs there
    if !crate::device::built_with().cuda {
        assert_eq!(held_on(Engine::Candle, DeviceKind::Cuda(0)), HeldOn::CandleCpu);
    }
}
