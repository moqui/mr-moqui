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

//! The probe of an integrated GPU against the CPU (plans/Candle-Vulkan.md §5, VK4): `ml@device` `auto` takes an
//! integrated GPU only where it is the best device there is (no CUDA, Metal or discrete Vulkan GPU) and it won a short
//! benchmark against the CPU, measured the first time `auto` meets it and kept in a small record in the kernel cache
//! (the models location's `.kernels`, beside candle's Vulkan pipeline cache): the result is of this machine's GPU,
//! driver and CPU and of this engine's kernels, as the pipeline cache is, and the helper, which owns the devices, can
//! write there once confined. A record of another GPU, driver, CPU, thread count or engine version is measured again.

use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// The record's file in the kernel cache.
pub const PROBE_RECORD: &str = "device-probe.json";

/// The share of the CPU's time the GPU must take at most to win: within a tenth of the CPU it gains nothing, and an
/// integrated GPU shares the CPU's memory bandwidth.
const WIN_MARGIN: f64 = 0.9;

/// What a probe is of: an integrated GPU (its name, vendor and driver), against this machine's CPU on this many compute
/// threads, by this engine's build.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeKey {
    pub gpu: String,
    pub vendor_id: u32,
    pub driver: String,
    pub cpu: String,
    pub threads: usize,
    /// The engine's version (moqui-ml's), whose kernels the probe ran.
    pub engine: String,
}

/// A probe's result: the benchmark's time on each device, and whether the GPU won. Without times it did not finish:
/// the GPU failed the benchmark, or the process ended during it (a driver's fault), and it lost.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Probe {
    #[serde(flatten)]
    pub key: ProbeKey,
    pub gpu_ms: Option<f64>,
    pub cpu_ms: Option<f64>,
    pub gpu_wins: bool,
}

/// The record file: each probe made on this machine.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Record {
    probes: Vec<Probe>,
}

impl Record {
    /// `dir`'s record; an empty one where there is none, or where it does not read (said in the log).
    fn read(file: &Path) -> Record {
        match std::fs::read(file) {
            Ok(bytes) => serde_json::from_slice::<Record>(&bytes).unwrap_or_else(|error| {
                tracing::warn!("{} does not read ({error}); it is replaced", file.display());
                Record::default()
            }),
            Err(_) => Record::default(),
        }
    }

    /// Keeps `probe` in place of the one of its GPU (another driver, engine or CPU) and writes the record; a failure
    /// is logged, and the probe runs again at the next start.
    fn keep(&mut self, dir: &Path, probe: &Probe) {
        self.probes
            .retain(|kept| !(kept.key.gpu == probe.key.gpu && kept.key.vendor_id == probe.key.vendor_id));
        self.probes.push(probe.clone());
        let file = dir.join(PROBE_RECORD);
        let written = std::fs::create_dir_all(dir)
            .and_then(|()| serde_json::to_vec_pretty(self).map_err(std::io::Error::other))
            .and_then(|bytes| std::fs::write(&file, bytes));
        if let Err(error) = written {
            tracing::warn!("the probe's record {} was not written: {error}", file.display());
        }
    }
}

/// Whether a GPU that took `gpu` for the benchmark the CPU took `cpu` for wins ([`WIN_MARGIN`]).
pub fn gpu_wins(gpu: Duration, cpu: Duration) -> bool {
    gpu.as_secs_f64() < cpu.as_secs_f64() * WIN_MARGIN
}

/// The probe of `key`: the one `dir`'s record keeps, else `measure`d now (the GPU's time, then the CPU's) and kept in
/// the record. Before it measures, the record keeps the probe as lost, so a GPU whose driver ends the process during
/// it is not tried again at each restart; a GPU that fails the benchmark loses too.
pub fn verdict(dir: &Path, key: &ProbeKey, measure: impl FnOnce() -> Result<(Duration, Duration), String>) -> Probe {
    let mut record = Record::read(&dir.join(PROBE_RECORD));
    if let Some(probe) = record.probes.iter().find(|probe| probe.key == *key) {
        return probe.clone();
    }
    let mut probe = Probe {
        key: key.clone(),
        gpu_ms: None,
        cpu_ms: None,
        gpu_wins: false,
    };
    record.keep(dir, &probe);
    match measure() {
        Ok((gpu, cpu)) => {
            probe.gpu_ms = Some(gpu.as_secs_f64() * 1000.0);
            probe.cpu_ms = Some(cpu.as_secs_f64() * 1000.0);
            probe.gpu_wins = gpu_wins(gpu, cpu);
            record.keep(dir, &probe);
        }
        Err(error) => tracing::warn!(
            "ml@device auto: the integrated GPU {} did not run its probe ({error}); the CPU is used",
            key.gpu
        ),
    }
    probe
}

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

#[cfg(test)]
#[path = "device_probe_tests.rs"]
mod tests;
