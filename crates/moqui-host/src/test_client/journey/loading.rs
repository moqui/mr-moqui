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

//! A journey's loading (`<name>.loading.txt`): for each step at each viewport the requests it started, by kind, and
//! the bytes they transferred. Counts and bytes do not depend on the machine's speed, so they are hard limits: one
//! more request than recorded fails, as do bytes over the recorded value and 10 %. Times do depend on it, so they are
//! compared with a baseline of the default branch's runs ([`compare_times`]).

use std::collections::BTreeMap;

use serde_json::{json, Value};

/// How far the bytes of a step may grow over the recorded value.
const BYTES_SHARE: f64 = 0.10;

/// A time fails when its median is over the baseline's by more than this share, 3 times its spread, and
/// [`TIME_FLOOR_MS`].
const TIME_SHARE: f64 = 0.20;
const TIME_SPREADS: f64 = 3.0;
const TIME_FLOOR_MS: f64 = 100.0;

/// A time that moved by more than this share, faster or slower, is listed in the report.
const MOVED_SHARE: f64 = 0.10;

/// The loading of one step at one viewport.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Step {
    pub number: usize,
    pub viewport: String,
    pub kinds: BTreeMap<String, u64>,
    pub bytes: u64,
}

impl Step {
    fn total(&self) -> u64 {
        self.kinds.values().sum()
    }
}

/// The text of the loading steps, each `## step N <viewport>`, its `requests` line and its `bytes` line.
pub(crate) fn format(steps: &[Step]) -> String {
    let mut out = String::new();
    for (index, step) in steps.iter().enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(&format!("## step {} {}\n", step.number, step.viewport));
        let kinds: Vec<String> = step
            .kinds
            .iter()
            .map(|(kind, count)| format!("{kind}={count}"))
            .collect();
        out.push_str(&format!("requests total={} {}\n", step.total(), kinds.join(" ")).replace("  ", " "));
        out.push_str(&format!("bytes {}\n", step.bytes));
    }
    out.replace(" \n", "\n")
}

/// The steps of a loading file's text.
pub(crate) fn parse(text: &str) -> Vec<Step> {
    let mut steps: Vec<Step> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("## step ") {
            let (number, viewport) = rest.split_once(' ').unwrap_or((rest, ""));
            steps.push(Step {
                number: number.parse().unwrap_or(0),
                viewport: viewport.trim().to_string(),
                ..Step::default()
            });
            continue;
        }
        let Some(step) = steps.last_mut() else { continue };
        if let Some(rest) = line.strip_prefix("requests ") {
            for part in rest.split_whitespace() {
                if let Some((kind, count)) = part.split_once('=') {
                    if kind != "total" {
                        step.kinds.insert(kind.to_string(), count.parse().unwrap_or(0));
                    }
                }
            }
        } else if let Some(bytes) = line.strip_prefix("bytes ") {
            step.bytes = bytes.trim().parse().unwrap_or(0);
        }
    }
    steps
}

/// The steps of `file` with those of `viewport` replaced by `new`.
pub(crate) fn merge(file: Vec<Step>, viewport: &str, new: &[Step]) -> Vec<Step> {
    let mut out: Vec<Step> = file.into_iter().filter(|step| step.viewport != viewport).collect();
    out.extend(new.iter().cloned());
    out.sort_by(|a, b| {
        a.number
            .cmp(&b.number)
            .then_with(|| (a.viewport != "desktop").cmp(&(b.viewport != "desktop")))
    });
    out
}

/// The failures of `new` against the recorded `limit`: a kind with more requests than recorded, more requests in all,
/// or bytes over the recorded value and 10 %.
pub(crate) fn check(limit: &Step, new: &Step) -> Vec<String> {
    let mut out = Vec::new();
    for (kind, count) in &new.kinds {
        let allowed = limit.kinds.get(kind).copied().unwrap_or(0);
        if *count > allowed {
            out.push(format!(
                "step {}: {count} {kind} requests, over the limit of {allowed}",
                new.number
            ));
        }
    }
    if new.total() > limit.total() {
        out.push(format!(
            "step {}: {} requests, over the limit of {}",
            new.number,
            new.total(),
            limit.total()
        ));
    }
    let most = (limit.bytes as f64 * (1.0 + BYTES_SHARE)).floor() as u64;
    if new.bytes > most {
        out.push(format!(
            "step {}: {} bytes, over the limit of {} (+10 %, {most})",
            new.number, new.bytes, limit.bytes
        ));
    }
    out
}

/// The times of one step of one run, in milliseconds, and its long tasks.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Times {
    /// From the action to settled.
    pub settle_ms: f64,
    /// Main-thread tasks over 50 ms.
    pub long_tasks: f64,
    /// The sum of the step's `Server-Timing` durations.
    pub server_ms: f64,
}

impl Times {
    pub(crate) fn measures(&self) -> [(&'static str, f64); 3] {
        [
            ("settleMs", self.settle_ms),
            ("longTasks", self.long_tasks),
            ("serverMs", self.server_ms),
        ]
    }
}

/// The median and spread (largest less smallest) of `values`.
pub(crate) fn median_spread(values: &[f64]) -> (f64, f64) {
    if values.is_empty() {
        return (0.0, 0.0);
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let middle = sorted.len() / 2;
    let median = if sorted.len().is_multiple_of(2) {
        (sorted[middle - 1] + sorted[middle]) / 2.0
    } else {
        sorted[middle]
    };
    (median, sorted[sorted.len() - 1] - sorted[0])
}

/// A baseline (`loading-baseline.json`) of the runs of each step: `{ "<journey> <viewport> <step>": { measure: {
/// median, spread } } }`.
pub(crate) fn baseline(runs: &BTreeMap<String, Vec<Times>>) -> Value {
    let mut out = serde_json::Map::new();
    for (key, times) in runs {
        let mut measures = serde_json::Map::new();
        for index in 0..3 {
            let values: Vec<f64> = times.iter().map(|t| t.measures()[index].1).collect();
            let (median, spread) = median_spread(&values);
            measures.insert(
                Times::default().measures()[index].0.to_string(),
                json!({ "median": median, "spread": spread }),
            );
        }
        out.insert(key.clone(), Value::Object(measures));
    }
    Value::Object(out)
}

/// The times of `runs` against `base`: the failures (a median over the baseline's median by more than 20 %, 3 times
/// its spread and 100 ms, which is a significant change: the user may approve it) and the moves (any measure that
/// moved by more than 10 %, faster or slower), each a line.
pub(crate) fn compare_times(base: &Value, runs: &BTreeMap<String, Vec<Times>>) -> (Vec<String>, Vec<String>) {
    let (mut failures, mut moved) = (Vec::new(), Vec::new());
    for (key, times) in runs {
        for index in 0..3 {
            let name = Times::default().measures()[index].0;
            let Some(was) = base[key][name]["median"].as_f64() else {
                continue;
            };
            let spread = base[key][name]["spread"].as_f64().unwrap_or(0.0);
            let values: Vec<f64> = times.iter().map(|t| t.measures()[index].1).collect();
            let (median, _) = median_spread(&values);
            let over = median - was;
            let floor = if name == "longTasks" { 0.0 } else { TIME_FLOOR_MS };
            if over > TIME_SHARE * was && over > TIME_SPREADS * spread && over > floor {
                failures.push(format!(
                    "{key} {name}: {median:.0}, over the baseline's {was:.0} (spread {spread:.0}): needs approval"
                ));
            }
            if was > 0.0 && (over.abs() / was) > MOVED_SHARE {
                moved.push(format!("{key} {name}: {was:.0} to {median:.0}"));
            }
        }
    }
    (failures, moved)
}
