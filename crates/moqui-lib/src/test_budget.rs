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

//! The regression suite's time rule for a Rust test (AGENTS.md "Budgets", docs/Build-Test.md "The regression budget"):
//! 15 seconds, else `#[ignore]` or an opt-in test. A test that holds itself to it ends with [`assert_within`]. The 15
//! seconds are the reference machine's, stretched two ways, each at least 1:
//!
//! - **The machine's speed** ([`speed_factor`]): how much slower this machine did the baseline's work than the
//!   reference machine did (moqui-host's `baseline` test, which `./moq test-baseline` runs alone and `./moq
//!   test-framework` and `test-all` run first; `MOQUI_TEST_SPEED` pins it, for a CI runner). The spec runner's limits
//!   take it too.
//! - **The load now** ([`load_factor`]): in `cargo test --workspace` a test of 6 seconds alone took 17, so past the
//!   stretched budget the machine's load past its CPUs (the 1-minute load average per CPU) stretches it again.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A Rust regression test's time.
pub const BUDGET: Duration = Duration::from_secs(15);

/// The environment variable that pins the machine's speed factor (a number, at least 1), for a CI runner.
pub const SPEED_ENV: &str = "MOQUI_TEST_SPEED";
/// The environment variable naming the speed file `./moq` writes and its test runs read.
pub const SPEED_FILE_ENV: &str = "MOQUI_TEST_SPEED_FILE";

/// Panic when the test that began at `started` took longer than [`BUDGET`] stretched by [`speed_factor`] and
/// [`load_factor`], with the time and the stretches in the message. Within 15 seconds it reads nothing.
#[track_caller]
pub fn assert_within(started: Instant) {
    let elapsed = started.elapsed();
    if elapsed < BUDGET {
        return;
    }
    let speed = speed_factor();
    let load = load_factor();
    assert!(
        elapsed.as_secs_f64() < BUDGET.as_secs_f64() * speed * load,
        "{elapsed:?}: over the {}-second budget{}{}",
        BUDGET.as_secs(),
        if speed > 1.0 {
            format!(", stretched {speed:.2} times for this machine's speed")
        } else {
            String::new()
        },
        if load > 1.0 {
            format!(", {load:.1} times for its load")
        } else {
            String::new()
        }
    );
}

/// How much slower this machine is than the reference machine at the baseline's work, at least 1: `MOQUI_TEST_SPEED`
/// when it is set, else the speed file's ([`speed_file`]) as the last baseline wrote it, else 1.
pub fn speed_factor() -> f64 {
    if let Some(pinned) = std::env::var(SPEED_ENV)
        .ok()
        .and_then(|text| text.trim().parse::<f64>().ok())
    {
        return at_least_one(pinned);
    }
    speed_file()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|json| json["speed"].as_f64())
        .map_or(1.0, at_least_one)
}

/// The speed file: `MOQUI_TEST_SPEED_FILE`, else `target/test-speed.json` of the checkout the working directory is in
/// (the nearest directory above it with `moq` and `Cargo.lock`).
pub fn speed_file() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os(SPEED_FILE_ENV).filter(|path| !path.is_empty()) {
        return Some(PathBuf::from(path));
    }
    let here = std::env::current_dir().ok()?;
    here.ancestors()
        .find(|dir| dir.join("moq").is_file() && dir.join("Cargo.lock").is_file())
        .map(|root| root.join("target").join("test-speed.json"))
}

/// Write the speed file at `path` from the baseline's `measured` times and the reference machine's (`reference`, in
/// milliseconds by name): the speed is the median of each part's ratio, at least 1. Returns the speed.
///
/// # Errors
///
/// When the file cannot be written.
pub fn write_speed(
    path: &Path,
    measured: &[(&str, Duration)],
    reference: &serde_json::Map<String, serde_json::Value>,
) -> std::io::Result<f64> {
    let mut ratios: Vec<f64> = measured
        .iter()
        .filter_map(|(name, time)| {
            let reference = reference.get(*name)?.as_f64().filter(|ms| *ms > 0.0)?;
            Some(time.as_secs_f64() * 1000.0 / reference)
        })
        .collect();
    ratios.sort_by(f64::total_cmp);
    let speed = at_least_one(ratios.get(ratios.len() / 2).copied().unwrap_or(1.0));
    let measured: serde_json::Map<String, serde_json::Value> = measured
        .iter()
        .map(|(name, time)| ((*name).to_string(), serde_json::json!(time.as_millis())))
        .collect();
    let json = serde_json::json!({"speed": speed, "measured": measured, "reference": reference});
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, serde_json::to_string_pretty(&json).unwrap_or_default())?;
    Ok(speed)
}

fn at_least_one(factor: f64) -> f64 {
    if factor.is_finite() {
        factor.max(1.0)
    } else {
        1.0
    }
}

/// How far the machine is loaded past its CPUs now: the 1-minute load average divided by the CPUs, at least 1; 1 where
/// the load cannot be read (`/proc/loadavg` on Linux, `sysctl vm.loadavg` on macOS).
pub fn load_factor() -> f64 {
    let cpus = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let cpus = f64::from(u32::try_from(cpus).unwrap_or(u32::MAX));
    load_average().map_or(1.0, |load| (load / cpus).max(1.0))
}

fn load_average() -> Option<f64> {
    if let Ok(text) = std::fs::read_to_string("/proc/loadavg") {
        return parse_load(&text);
    }
    if cfg!(target_os = "macos") {
        let out = std::process::Command::new("/usr/sbin/sysctl")
            .args(["-n", "vm.loadavg"])
            .output()
            .ok()?;
        return parse_load(&String::from_utf8_lossy(&out.stdout));
    }
    None
}

/// The 1-minute load average of `/proc/loadavg` (`0.52 0.58 0.59 1/467 12345`) or of macOS's `vm.loadavg`
/// (`{ 8.48 10.73 9.32 }`).
fn parse_load(text: &str) -> Option<f64> {
    text.split_whitespace()
        .find(|field| *field != "{")
        .and_then(|field| field.parse::<f64>().ok())
        .filter(|load| load.is_finite() && *load >= 0.0)
}

#[cfg(test)]
#[path = "test_budget_tests.rs"]
mod tests;
