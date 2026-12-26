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

//! The probe of a GPU that is not a discrete one against the CPU (plans/archive/Candle-Vulkan.md §5, VK4): its record is
//! moqui-ml-meta's ([`moqui_ml_meta::device_probe`], re-exported here), which the server reads too; the benchmark, which
//! needs candle, is here.

#[cfg(feature = "vulkan")]
use std::time::Duration;

pub use moqui_ml_meta::device_probe::*;

/// How long the benchmark takes on `device`: a prompt's product (256 rows by a 2,048-square weight) and eight decode
/// steps' (one row each), f32, after a first run that builds the GPU's pipelines; the best of three rounds. Well under
/// a second on either device.
#[cfg(feature = "vulkan")]
pub(crate) fn benchmark(device: &candle_core::Device) -> candle_core::Result<Duration> {
    use candle_core::{DType, Tensor};
    const WIDTH: usize = 2048;
    let weight = Tensor::ones((WIDTH, WIDTH), DType::F32, device)?.affine(1.0 / WIDTH as f64, 0.0)?;
    let prompt = Tensor::ones((256, WIDTH), DType::F32, device)?;
    let step = Tensor::ones((1, WIDTH), DType::F32, device)?;
    let round = || -> candle_core::Result<Duration> {
        let started = std::time::Instant::now();
        let product = prompt.matmul(&weight)?;
        let steps = (0..8)
            .map(|_| step.matmul(&weight))
            .collect::<candle_core::Result<Vec<_>>>()?;
        device.synchronize()?;
        drop((product, steps));
        Ok(started.elapsed())
    };
    round()?;
    let mut best = Duration::MAX;
    for _ in 0..3 {
        best = best.min(round()?);
    }
    Ok(best)
}
