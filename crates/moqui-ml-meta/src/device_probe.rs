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

//! The record of a GPU's probe against the CPU (plans/archive/Candle-Vulkan.md §5, VK4): `ml@device` `auto` takes a GPU that is
//! not a discrete one (an integrated, virtual or other Vulkan GPU) only where it is the best device there is and it won
//! a short benchmark against the CPU. The engine (`moqui_ml::device`) measures it the first time `auto` meets such a GPU
//! and keeps it here, in the kernel cache (the models location's `.kernels`, beside candle's Vulkan pipeline cache):
//! the result is of this machine's GPU, driver and CPU and of the build's kernels, as the pipeline cache is, and the
//! helper, which owns the devices, can write there once confined. The server reads it too (`moqui models`), with no
//! engine. A probe of another GPU, driver, CPU, thread count, build revision or [`PROBE_VERSION`] is measured again;
//! deleting the file measures every GPU again at the engine's next start.

use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// The record's file in the kernel cache.
pub const PROBE_RECORD: &str = "device-probe.json";

/// The benchmark's version: a change of what it measures or how it decides measures every GPU again.
pub const PROBE_VERSION: u32 = 1;

/// The share of the CPU's time the GPU must take at most to win: within a tenth of the CPU it gains nothing, and an
/// integrated GPU shares the CPU's memory bandwidth.
const WIN_MARGIN: f64 = 0.9;

/// What a probe is of: a GPU (its name, vendor, device and driver), against this machine's CPU on this many compute
/// threads, by a build (its source revision, whose kernels the probe ran) and a version of the benchmark.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeKey {
    pub gpu: String,
    pub vendor_id: u32,
    pub device_id: u32,
    /// The driver as the GPU's runtime says it: its name and the Vulkan version it reports, and its own version where
    /// the runtime gives one.
    pub driver: String,
    pub cpu: String,
    pub threads: usize,
    /// The source revision of the build that ran it (`MOQUI_BUILD_REVISION`, as the helper's hello says it).
    pub revision: String,
    /// [`PROBE_VERSION`].
    pub probe: u32,
}

/// A probe's result: the benchmark's time on each device, and whether the GPU won. Without times it did not finish:
/// the GPU failed the benchmark, or the process ended during it (a driver's fault), and it lost; it is measured again
/// by a build of another revision.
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
    /// `file`'s record; an empty one where there is none, or where it does not read (said in the log).
    fn read(file: &Path) -> Record {
        match std::fs::read(file) {
            Ok(bytes) => serde_json::from_slice::<Record>(&bytes).unwrap_or_else(|error| {
                tracing::warn!("{} does not read ({error}); it is replaced", file.display());
                Record::default()
            }),
            Err(_) => Record::default(),
        }
    }

    /// Keeps `probe` in place of the one of its GPU (another driver, build or CPU) and writes the record whole: to a
    /// file beside it, then renamed over it, so a reader never sees half of one. A failure is logged, and the probe
    /// runs again at the next start.
    fn keep(&mut self, dir: &Path, probe: &Probe) {
        self.probes
            .retain(|kept| !(kept.key.gpu == probe.key.gpu && kept.key.vendor_id == probe.key.vendor_id));
        self.probes.push(probe.clone());
        let file = dir.join(PROBE_RECORD);
        let partial = dir.join(format!("{PROBE_RECORD}.{}.tmp", std::process::id()));
        let written = std::fs::create_dir_all(dir)
            .and_then(|()| serde_json::to_vec_pretty(self).map_err(std::io::Error::other))
            .and_then(|bytes| std::fs::write(&partial, bytes))
            .and_then(|()| std::fs::rename(&partial, &file));
        if let Err(error) = written {
            let _ = std::fs::remove_file(&partial);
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
/// it is not tried again at each restart (only by a build of another revision); a GPU that fails the benchmark loses
/// too.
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
            "ml@device auto: the GPU {} did not run its probe ({error}); the CPU is used",
            key.gpu
        ),
    }
    probe
}

/// Whether the GPU named `gpu` won its probe in `dir`'s record, by a build of `revision` and this [`PROBE_VERSION`]:
/// what a reader with no engine (the server's `moqui models`) takes `auto` to do. `None` when no such probe is kept.
pub fn recorded_win(dir: &Path, gpu: &str, revision: &str) -> Option<bool> {
    Record::read(&dir.join(PROBE_RECORD))
        .probes
        .iter()
        .find(|probe| probe.key.gpu == gpu && probe.key.revision == revision && probe.key.probe == PROBE_VERSION)
        .map(|probe| probe.gpu_wins)
}

#[cfg(test)]
#[path = "device_probe_tests.rs"]
mod tests;
