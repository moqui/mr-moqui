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

//! The script heap's cap, read once from `MOQUI_SCRIPT_HEAP_CAP_MIB`, and the heap peak of one piece of work on a
//! thread, such as a ServiceJob run (docs/dev/JS-Service-Scripts.md, Engine limits).

use std::cell::Cell;

/// The setting that overrides the cap, in MiB.
pub(crate) const CAP_SETTING: &str = "MOQUI_SCRIPT_HEAP_CAP_MIB";
/// The cap with no setting.
const DEFAULT_CAP_MIB: usize = 64;
/// The highest cap the setting may give: 64 GiB.
const MAX_CAP_MIB: usize = 64 * 1024;

/// The cap in MiB that `text` gives: None for no setting (empty text), an error for text that is not a whole number
/// from 1 to [`MAX_CAP_MIB`].
pub(crate) fn parse_cap_mib(text: &str) -> Result<Option<usize>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    match text.parse::<usize>() {
        Ok(mib) if (1..=MAX_CAP_MIB).contains(&mib) => Ok(Some(mib)),
        _ => Err(format!(
            "{CAP_SETTING} is {text:?}, not a whole number of MiB from 1 to {MAX_CAP_MIB}"
        )),
    }
}

/// The cap in bytes that the setting's `text` gives, with a warning for a bad value, which keeps the default.
pub(crate) fn cap_bytes_from(text: &str) -> usize {
    let mib = match parse_cap_mib(text) {
        Ok(mib) => mib.unwrap_or(DEFAULT_CAP_MIB),
        Err(err) => {
            tracing::warn!("{err}; the script heap cap stays {DEFAULT_CAP_MIB} MiB");
            DEFAULT_CAP_MIB
        }
    };
    mib * 1024 * 1024
}

/// Each script runtime's heap cap in bytes: [`CAP_SETTING`] (a property or the environment) as read at the first
/// runtime's start, else 64 MiB.
pub(crate) fn cap_bytes() -> usize {
    static CAP: std::sync::LazyLock<usize> =
        std::sync::LazyLock::new(|| cap_bytes_from(&moqui_lib::env::get_prop_or_env(CAP_SETTING)));
    *CAP
}

thread_local! {
    /// The highest reserved heap bytes sampled on this thread since its open [`HeapPeak`] began, if one is open.
    static RUN_PEAK: Cell<Option<usize>> = const { Cell::new(None) };
}

/// Count a sample of `bytes` reserved by a runtime of this thread in the open [`HeapPeak`].
pub(super) fn note_run_peak(bytes: usize) {
    RUN_PEAK.with(|peak| {
        if let Some(held) = peak.get() {
            peak.set(Some(held.max(bytes)));
        }
    });
}

/// The highest reserved heap bytes of this thread's script runtime from [`HeapPeak::begin`] to [`HeapPeak::finish`]:
/// what one piece of work on the thread used, whatever the thread did before. The thread's lifetime peaks
/// (`MOQUI_SCRIPT_STATS_FILE` of `moqui test`) are not changed. A peak begun inside another counts in the outer one
/// too.
#[must_use = "the peak is read with finish"]
pub struct HeapPeak {
    outer: Option<usize>,
    done: bool,
}

impl HeapPeak {
    /// Begin counting at 0.
    pub fn begin() -> Self {
        Self {
            outer: RUN_PEAK.with(|peak| peak.replace(Some(0))),
            done: false,
        }
    }

    /// The peak, with a sample of the runtime taken now so a short run is counted. None when no script runtime ran on
    /// the thread.
    pub fn finish(mut self) -> Option<usize> {
        super::engine::sample_current_heap();
        self.done = true;
        let peak = self.restore();
        peak.filter(|bytes| *bytes > 0)
    }

    fn restore(&self) -> Option<usize> {
        let peak = RUN_PEAK.with(|cell| cell.replace(self.outer)).unwrap_or(0);
        if self.outer.is_some() {
            note_run_peak(peak);
        }
        Some(peak)
    }
}

impl Drop for HeapPeak {
    fn drop(&mut self) {
        if !self.done {
            self.restore();
        }
    }
}

#[cfg(test)]
#[path = "heap_tests.rs"]
mod tests;
