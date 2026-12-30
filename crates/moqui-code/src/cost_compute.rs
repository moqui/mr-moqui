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

//! Compute, idle and fixed cost (plan 18 §3.3, §3.4, §4.3, §6). Pure arithmetic on [`Decimal`]; the entity rows and
//! the node agent samples feed it.
//!
//! | Step | Rule |
//! |---|---|
//! | Node rate | Cloud: the hourly price. Local: `hardware / (months × 730) + watts × kWh price × PUE / 1000` ([`local_hourly`]). Power counts once, in this rate. |
//! | Resource split | GPUs take their list share first. The rest splits by `cpuShare` (default 0.5) to CPU and the remainder to memory ([`rates`]). |
//! | Interval | Each pod weight is the greater of request and use. A pod gets `weight / max(allocatable, Σ weights)` of each resource's interval cost, rounded toward zero to [`SCALE`] places ([`split_interval`]). |
//! | Idle | The node interval cost less every pod cost. It is never negative, and pods plus idle equal the node cost exactly. |
//! | Spread | `spread` mode gives idle to the runs by compute cost; `overhead` mode, or no run compute, keeps it as overhead ([`spread_idle`]). |
//! | Fixed | A fixed cost of a scope and hour goes to runs by active seconds. With no active run it is overhead ([`allocate_fixed`]). |
//! | Remainders | Shares round toward zero; the remainder goes to the smallest run ID. Allocation plus overhead equals the source. |
//! | Close | One hour after the run ends ([`close_at_ms`]), with the fixed costs of each hour the run touched ([`fixed_hours`]). |

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use rust_decimal::{Decimal, RoundingStrategy};

/// Decimal places kept for allocated amounts. Remainders below this go to one run, so totals still conserve.
pub const SCALE: u32 = 10;

/// Hours in a month for depreciation (plan 18 §3.3).
pub const HOURS_PER_MONTH: u32 = 730;

/// One hour in milliseconds.
pub const HOUR_MS: i64 = 3_600_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CostError {
    /// A node class with no CPU or memory, or shares outside 0..=1.
    BadClass(String),
}

impl std::fmt::Display for CostError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadClass(why) => write!(f, "node class: {why}"),
        }
    }
}

impl std::error::Error for CostError {}

/// The allocatable capacity of a node class (`AgentNodeClass`) and its cost split.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeClass {
    pub vcpu: Decimal,
    pub mem_gib: Decimal,
    pub gpus: Decimal,
    /// The GPUs' list share of the hourly price; zero with no GPU.
    pub gpu_share: Decimal,
    /// The CPU share of the rest (`agent.cost.cpuShare`, default 0.5).
    pub cpu_share: Decimal,
}

impl NodeClass {
    /// A class with no GPU and the default 50% CPU share.
    #[must_use]
    pub fn cpu_mem(vcpu: Decimal, mem_gib: Decimal) -> Self {
        Self {
            vcpu,
            mem_gib,
            gpus: Decimal::ZERO,
            gpu_share: Decimal::ZERO,
            cpu_share: Decimal::new(5, 1),
        }
    }
}

/// The hourly cost of each resource of a node: the whole resource, not one unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResourceHourly {
    pub cpu: Decimal,
    pub mem: Decimal,
    pub gpu: Decimal,
}

impl ResourceHourly {
    #[must_use]
    pub fn total(&self) -> Decimal {
        self.cpu + self.mem + self.gpu
    }
}

/// Unit rates for display: per vCPU-hour, GiB-hour and GPU-hour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rates {
    pub node_hourly: Decimal,
    pub resources: ResourceHourly,
    pub cpu: Decimal,
    pub mem: Decimal,
    pub gpu: Decimal,
}

/// The hourly cost of a local node: depreciation plus power at the tariff and PUE.
#[must_use]
pub fn local_hourly(hardware: Decimal, months: u32, watts: Decimal, kwh_price: Decimal, pue: Decimal) -> Decimal {
    let depreciation = if months == 0 {
        Decimal::ZERO
    } else {
        hardware / Decimal::from(months * HOURS_PER_MONTH)
    };
    depreciation + watts * kwh_price * pue / Decimal::from(1000)
}

/// Split `node_hourly` into resource costs and unit rates.
///
/// # Errors
///
/// [`CostError::BadClass`] for a class with no CPU or memory, GPUs with no share, or a share outside `0..=1`.
pub fn rates(class: &NodeClass, node_hourly: Decimal) -> Result<Rates, CostError> {
    let unit = Decimal::ONE;
    if class.vcpu <= Decimal::ZERO || class.mem_gib <= Decimal::ZERO {
        return Err(CostError::BadClass("no allocatable CPU or memory".into()));
    }
    let share_ok = |s: Decimal| s >= Decimal::ZERO && s <= unit;
    if !share_ok(class.gpu_share) || !share_ok(class.cpu_share) {
        return Err(CostError::BadClass("a share is outside 0..=1".into()));
    }
    if (class.gpus > Decimal::ZERO) != (class.gpu_share > Decimal::ZERO) {
        return Err(CostError::BadClass(
            "GPUs and the GPU share must both be set or both be zero".into(),
        ));
    }
    let gpu = node_hourly * class.gpu_share;
    let rest = node_hourly - gpu;
    let cpu = rest * class.cpu_share;
    let resources = ResourceHourly {
        cpu,
        mem: rest - cpu,
        gpu,
    };
    Ok(Rates {
        node_hourly,
        resources,
        cpu: cpu / class.vcpu,
        mem: resources.mem / class.mem_gib,
        gpu: if class.gpus > Decimal::ZERO {
            gpu / class.gpus
        } else {
            Decimal::ZERO
        },
    })
}

/// One pod in one interval: requests and measured use, per run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PodSample {
    pub run_id: String,
    pub cpu_request: Decimal,
    pub cpu_used: Decimal,
    pub mem_request_gib: Decimal,
    pub mem_used_gib: Decimal,
    pub gpus: Decimal,
}

/// The cost of one node interval split over its pods.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Split {
    /// The node cost of the interval.
    pub total: Decimal,
    /// Cost per run (a run with several pods is summed).
    pub runs: BTreeMap<String, Decimal>,
    pub idle: Decimal,
}

fn down(value: Decimal) -> Decimal {
    value.round_dp_with_strategy(SCALE, RoundingStrategy::ToZero)
}

/// The cost of `hours` of a node split over `pods` (plan 18 §3.4 steps 1–4).
#[must_use]
pub fn split_interval(class: &NodeClass, rates: &Rates, hours: Decimal, pods: &[PodSample]) -> Split {
    let resource = |hourly: Decimal, allocatable: Decimal, weight: &dyn Fn(&PodSample) -> Decimal| -> Vec<Decimal> {
        let cost = hourly * hours;
        let sum: Decimal = pods.iter().map(weight).sum();
        let denominator = allocatable.max(sum);
        pods.iter()
            .map(|pod| {
                if denominator <= Decimal::ZERO {
                    Decimal::ZERO
                } else {
                    down(cost * weight(pod) / denominator)
                }
            })
            .collect()
    };
    let cpu = resource(rates.resources.cpu, class.vcpu, &|p| p.cpu_request.max(p.cpu_used));
    let mem = resource(rates.resources.mem, class.mem_gib, &|p| {
        p.mem_request_gib.max(p.mem_used_gib)
    });
    let gpu = resource(rates.resources.gpu, class.gpus, &|p| p.gpus);
    let total = rates.resources.total() * hours;
    let mut runs: BTreeMap<String, Decimal> = BTreeMap::new();
    for (i, pod) in pods.iter().enumerate() {
        *runs.entry(pod.run_id.clone()).or_default() += cpu[i] + mem[i] + gpu[i];
    }
    let allocated: Decimal = runs.values().copied().sum();
    Split {
        total,
        runs,
        idle: total - allocated,
    }
}

/// Share `total` by `weights`. Each share rounds toward zero to [`SCALE`]; the remainder goes to the smallest key.
/// With no positive weight, everything is overhead. Returns `(shares, overhead)`.
#[must_use]
pub fn share_out(total: Decimal, weights: &BTreeMap<String, Decimal>) -> (BTreeMap<String, Decimal>, Decimal) {
    let sum: Decimal = weights.values().filter(|w| **w > Decimal::ZERO).copied().sum();
    if sum <= Decimal::ZERO {
        return (BTreeMap::new(), total);
    }
    let mut shares: BTreeMap<String, Decimal> = weights
        .iter()
        .filter(|(_, w)| **w > Decimal::ZERO)
        .map(|(id, w)| (id.clone(), down(total * *w / sum)))
        .collect();
    let given: Decimal = shares.values().copied().sum();
    if let Some(first) = shares.values_mut().next() {
        *first += total - given;
    }
    (shares, Decimal::ZERO)
}

/// How idle cost is placed (`agent.cost.idleMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleMode {
    Spread,
    Overhead,
}

/// Place the idle cost of a cell and hour (plan 18 §3.4 steps 5–6). Returns `(per run, overhead)`.
#[must_use]
pub fn spread_idle(
    idle: Decimal,
    compute: &BTreeMap<String, Decimal>,
    mode: IdleMode,
) -> (BTreeMap<String, Decimal>, Decimal) {
    match mode {
        IdleMode::Overhead => (BTreeMap::new(), idle),
        IdleMode::Spread => share_out(idle, compute),
    }
}

/// Allocate a fixed cost of a scope and hour by active run seconds (plan 18 §4.3). Returns `(per run, overhead)`.
#[must_use]
pub fn allocate_fixed(total: Decimal, active_seconds: &BTreeMap<String, u64>) -> (BTreeMap<String, Decimal>, Decimal) {
    let weights = active_seconds
        .iter()
        .map(|(id, s)| (id.clone(), Decimal::from(*s)))
        .collect();
    share_out(total, &weights)
}

/// When a run's amounts close: one hour after it ends (plan 18 §6).
#[must_use]
pub const fn close_at_ms(end_ms: i64) -> i64 {
    end_ms + HOUR_MS
}

/// The start of each clock hour that `[start_ms, end_ms)` touches. A run of no length touches its start hour.
#[must_use]
pub fn fixed_hours(start_ms: i64, end_ms: i64) -> Vec<i64> {
    let first = start_ms.div_euclid(HOUR_MS) * HOUR_MS;
    let mut hours = vec![first];
    let mut next = first + HOUR_MS;
    while next < end_ms {
        hours.push(next);
        next += HOUR_MS;
    }
    hours
}

/// Active seconds of a run inside the hour that starts at `hour_ms`.
#[must_use]
pub fn seconds_in_hour(start_ms: i64, end_ms: i64, hour_ms: i64) -> u64 {
    let from = start_ms.max(hour_ms);
    let to = end_ms.min(hour_ms + HOUR_MS);
    u64::try_from((to - from).max(0) / 1000).unwrap_or(0)
}

/// One reading of a cgroup v2 directory (the node agent samples every 15 s).
#[derive(Debug, Clone, Copy)]
pub struct CgroupSample {
    pub at: Instant,
    pub cpu_usage_usec: u64,
    pub memory_bytes: u64,
}

/// Read `cpu.stat` `usage_usec` and `memory.current` of a cgroup directory.
#[must_use]
pub fn read_cgroup(dir: &Path) -> Option<CgroupSample> {
    let at = Instant::now();
    let stat = std::fs::read_to_string(dir.join("cpu.stat")).ok()?;
    let cpu_usage_usec = stat
        .lines()
        .find_map(|l| l.strip_prefix("usage_usec "))
        .and_then(|n| n.trim().parse().ok())?;
    let memory_bytes = std::fs::read_to_string(dir.join("memory.current"))
        .ok()?
        .trim()
        .parse()
        .ok()?;
    Some(CgroupSample {
        at,
        cpu_usage_usec,
        memory_bytes,
    })
}

/// The measured use between two samples: average cores, and the later memory in GiB.
#[must_use]
pub fn usage_between(first: &CgroupSample, last: &CgroupSample) -> (Decimal, Decimal) {
    let wall = last.at.saturating_duration_since(first.at).as_micros();
    let used = last.cpu_usage_usec.saturating_sub(first.cpu_usage_usec);
    let cores = if wall == 0 {
        Decimal::ZERO
    } else {
        Decimal::from(used) / Decimal::from(u64::try_from(wall).unwrap_or(u64::MAX))
    };
    let gib = Decimal::from(last.memory_bytes) / Decimal::from(1u64 << 30);
    (cores, gib)
}
