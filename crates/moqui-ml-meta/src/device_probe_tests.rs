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

use std::cell::Cell;
use std::path::PathBuf;

use super::*;

/// A directory of its own under the system's temporary one, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("moqui-ml-probe-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn key(gpu: &str) -> ProbeKey {
    ProbeKey {
        gpu: gpu.to_string(),
        vendor_id: 0x1002,
        device_id: 0x13c0,
        driver: "radv, Vulkan 1.4.328".to_string(),
        cpu: "AMD Ryzen 9 9900X 12-Core Processor".to_string(),
        threads: 12,
        revision: "8b5ebc1d4".to_string(),
        probe: PROBE_VERSION,
    }
}

const MS: fn(u64) -> Duration = Duration::from_millis;

#[test]
fn the_gpu_wins_only_when_clearly_faster_than_the_cpu() {
    assert!(gpu_wins(MS(50), MS(100)));
    assert!(!gpu_wins(MS(100), MS(50)), "slower loses");
    assert!(!gpu_wins(MS(100), MS(100)), "a tie loses");
    assert!(!gpu_wins(MS(95), MS(100)), "within a tenth of the CPU loses");
}

/// The first time measures and records; the next reads the record and measures nothing.
#[test]
fn a_probe_is_measured_once_and_then_remembered() {
    let dir = Scratch::new("once");
    let measured = Cell::new(0);
    let measure = || {
        measured.set(measured.get() + 1);
        Ok((MS(300), MS(40)))
    };
    let first = verdict(&dir.0, &key("AMD Radeon Graphics (RADV RAPHAEL_MENDOCINO)"), measure);
    assert!(!first.gpu_wins, "{first:?}");
    assert_eq!(measured.get(), 1);
    assert!(dir.0.join(PROBE_RECORD).is_file());
    let again = verdict(&dir.0, &key("AMD Radeon Graphics (RADV RAPHAEL_MENDOCINO)"), || {
        measured.set(measured.get() + 1);
        Ok((MS(1), MS(1000)))
    });
    assert_eq!(again, first, "the record's answer, not a new measure");
    assert_eq!(measured.get(), 1);
}

/// Another driver (or CPU, thread count, build revision) is measured again, and its probe takes the old one's place.
#[test]
fn a_changed_key_is_measured_again_and_replaces_the_old_probe() {
    let dir = Scratch::new("changed");
    let gpu = "Intel(R) Graphics";
    assert!(!verdict(&dir.0, &key(gpu), || Ok((MS(200), MS(100)))).gpu_wins);
    let mut newer = key(gpu);
    newer.driver = "radv 26.1".to_string();
    assert!(verdict(&dir.0, &newer, || Ok((MS(20), MS(100)))).gpu_wins);
    let record: Record = serde_json::from_slice(&std::fs::read(dir.0.join(PROBE_RECORD)).unwrap()).unwrap();
    assert_eq!(record.probes.len(), 1, "{record:?}");
    assert_eq!(record.probes[0].key, newer);
    // another GPU is kept beside it
    verdict(&dir.0, &key("another GPU"), || Ok((MS(20), MS(100))));
    let record: Record = serde_json::from_slice(&std::fs::read(dir.0.join(PROBE_RECORD)).unwrap()).unwrap();
    assert_eq!(record.probes.len(), 2, "{record:?}");
}

/// A GPU that does not run the benchmark loses, and so does one whose probe never finished (the process ended during
/// it): neither is measured again. A record that does not read is replaced.
#[test]
fn a_failed_or_unfinished_probe_loses_and_a_bad_record_is_replaced() {
    let dir = Scratch::new("failed");
    let failed = verdict(&dir.0, &key("gpu"), || Err("no kernel".to_string()));
    assert!(!failed.gpu_wins && failed.gpu_ms.is_none(), "{failed:?}");
    assert!(
        !verdict(&dir.0, &key("gpu"), || Ok((MS(10), MS(100)))).gpu_wins,
        "not measured again"
    );
    // the process ended during the measure: the record says lost when it starts again
    let crashed = verdict(&dir.0, &key("crashing gpu"), || {
        let record: Record = serde_json::from_slice(&std::fs::read(dir.0.join(PROBE_RECORD)).unwrap()).unwrap();
        assert!(record
            .probes
            .iter()
            .any(|probe| probe.key.gpu == "crashing gpu" && !probe.gpu_wins));
        Ok((MS(10), MS(100)))
    });
    assert!(crashed.gpu_wins, "finished: it is kept as measured");
    std::fs::write(dir.0.join(PROBE_RECORD), b"not json").unwrap();
    assert!(verdict(&dir.0, &key("gpu"), || Ok((MS(10), MS(100)))).gpu_wins);
    let record: Record = serde_json::from_slice(&std::fs::read(dir.0.join(PROBE_RECORD)).unwrap()).unwrap();
    assert_eq!(record.probes.len(), 1);
}

/// A probe lost without times (failed, or its process killed) is measured again by a build of another revision, and
/// the server's reading takes only a probe of the helper's revision and this probe version.
#[test]
fn a_lost_probe_is_retried_by_a_new_build_and_read_by_revision() {
    let dir = Scratch::new("revision");
    let gpu = "Intel(R) Graphics";
    let lost = verdict(&dir.0, &key(gpu), || Err("killed".to_string()));
    assert!(!lost.gpu_wins && lost.gpu_ms.is_none());
    assert_eq!(recorded_win(&dir.0, gpu, "8b5ebc1d4"), Some(false));
    let mut rebuilt = key(gpu);
    rebuilt.revision = "6cba92a10".to_string();
    let measured = std::cell::Cell::new(false);
    let again = verdict(&dir.0, &rebuilt, || {
        measured.set(true);
        Ok((MS(10), MS(100)))
    });
    assert!(measured.get() && again.gpu_wins, "{again:?}");
    assert_eq!(recorded_win(&dir.0, gpu, "6cba92a10"), Some(true));
    assert_eq!(
        recorded_win(&dir.0, gpu, "8b5ebc1d4"),
        None,
        "the older build's probe was replaced"
    );
    assert_eq!(recorded_win(&dir.0, "another GPU", "6cba92a10"), None);
    // written whole: no partial file is left beside it
    let left: Vec<_> = std::fs::read_dir(&dir.0)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(left, [std::ffi::OsString::from(PROBE_RECORD)]);
}
