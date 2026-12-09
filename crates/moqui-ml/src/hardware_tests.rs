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

use super::*;

/// This binary's report: what it was built with, and Apple's GPU used only in a metal build. The readings themselves
/// are moqui-ml-meta's tests.
#[test]
fn detection_reports_this_binary() {
    let hardware = detect();
    assert_eq!(hardware.built_with.first().map(String::as_str), Some("cpu"));
    assert_eq!(
        hardware.built_with,
        device::built_with().names(),
        "{:?}",
        hardware.built_with
    );
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        let gpu = hardware
            .gpus
            .iter()
            .find(|g| g.vendor == GpuVendor::Apple)
            .expect("Apple's GPU");
        assert_eq!(gpu.used, cfg!(feature = "metal"), "{gpu:?}");
        assert!(gpu.name.starts_with("Apple"), "{gpu:?}");
    }
}
