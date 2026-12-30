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

//! F1 compute cost tests (plan 18 §8): `CO-POD`, `CO-IDLE`, `CO-POWER`, `CO-CLOSE`, the §3.5 example lines, the
//! §4.3 remainder rule, and one measured cgroup sample on rootless Podman.

use std::collections::BTreeMap;
use std::process::Command;
use std::str::FromStr;
use std::time::Duration;

use rust_decimal::Decimal;

use crate::cost_compute::{
    allocate_fixed, close_at_ms, fixed_hours, local_hourly, rates, read_cgroup, seconds_in_hour, share_out,
    split_interval, spread_idle, usage_between, CostError, IdleMode, NodeClass, PodSample, HOUR_MS,
};

fn d(text: &str) -> Decimal {
    Decimal::from_str(text).unwrap()
}

fn pod(run: &str, cpu: &str, mem: &str) -> PodSample {
    PodSample {
        run_id: run.into(),
        cpu_request: d(cpu),
        cpu_used: Decimal::ZERO,
        mem_request_gib: d(mem),
        mem_used_gib: Decimal::ZERO,
        gpus: Decimal::ZERO,
    }
}

/// The §3.5 node: $0.80/h, 16 vCPU, 64 GiB.
fn node() -> NodeClass {
    NodeClass::cpu_mem(d("16"), d("64"))
}

fn within(actual: Decimal, expected: Decimal, fraction: &str) -> bool {
    (actual - expected).abs() <= expected.abs() * d(fraction)
}

#[test]
fn co_pod_one_hour_at_a_fixed_request_matches_the_formula() {
    let rates = rates(&node(), d("0.80")).unwrap();
    assert_eq!(rates.cpu, d("0.025"));
    assert_eq!(rates.mem, d("0.00625"));
    let split = split_interval(&node(), &rates, Decimal::ONE, &[pod("r1", "4", "12")]);
    let formula = d("4") * d("0.025") + d("12") * d("0.00625");
    assert!(within(split.runs["r1"], formula, "0.01"), "{split:?}");
    assert_eq!(split.runs["r1"], d("0.175"));
    // the §3.5 run: 40 minutes
    let forty = split_interval(&node(), &rates, d("40") / d("60"), &[pod("r1", "4", "12")]);
    assert_eq!(forty.runs["r1"].round_dp(3), d("0.117"));
    // measured use over the request counts: the greater of the two
    let busy = PodSample {
        cpu_used: d("8"),
        ..pod("r1", "4", "12")
    };
    let split = split_interval(&node(), &rates, Decimal::ONE, &[busy]);
    assert_eq!(split.runs["r1"], d("0.275"));
}

#[test]
fn co_idle_conserves_the_node_bill() {
    let class = node();
    let rates = rates(&class, d("0.80")).unwrap();
    // half-empty: pods hold half of each resource
    let half = split_interval(
        &class,
        &rates,
        Decimal::ONE,
        &[pod("r1", "4", "16"), pod("r2", "4", "16")],
    );
    assert_eq!(half.idle, d("0.40"));
    assert_eq!(half.runs.values().copied().sum::<Decimal>() + half.idle, half.total);
    // overcommitted: weights over allocatable are normalized; idle is zero, never negative
    let over = split_interval(
        &class,
        &rates,
        Decimal::ONE,
        &[pod("r1", "12", "48"), pod("r2", "12", "48")],
    );
    assert!(over.idle >= Decimal::ZERO);
    assert_eq!(over.runs.values().copied().sum::<Decimal>() + over.idle, d("0.80"));
    assert_eq!(over.runs["r1"], d("0.40"));
    // idle-only: no pods, no division by zero
    let idle = split_interval(&class, &rates, Decimal::ONE, &[]);
    assert_eq!((idle.idle, idle.runs.len()), (d("0.80"), 0));
    // odd thirds round toward zero; the remainder stays in idle, so totals conserve exactly
    let thirds = split_interval(
        &class,
        &rates,
        Decimal::ONE,
        &[pod("a", "16", "64"), pod("b", "16", "64"), pod("c", "16", "64")],
    );
    assert!(thirds.idle >= Decimal::ZERO && thirds.idle < d("0.000000001"));
    assert_eq!(thirds.runs.values().copied().sum::<Decimal>() + thirds.idle, d("0.80"));
    // a run with two pods is counted once, summed
    let two = split_interval(
        &class,
        &rates,
        Decimal::ONE,
        &[pod("r1", "4", "16"), pod("r1", "4", "16")],
    );
    assert_eq!(two.runs.len(), 1);
    assert_eq!(two.runs["r1"], d("0.40"));
    // a zero-capacity resource with no weight gives no division by zero
    let gpu_class = NodeClass {
        gpus: d("1"),
        gpu_share: d("0.5"),
        ..class.clone()
    };
    let gpu_rates = rates_or_panic(&gpu_class, d("2"));
    assert_eq!(gpu_rates.gpu, d("1"));
    let split = split_interval(&gpu_class, &gpu_rates, Decimal::ONE, &[pod("r1", "8", "32")]);
    assert_eq!(split.runs["r1"], d("0.50"));
    assert_eq!(split.idle, d("1.50"));
    // spread mode gives idle by compute cost; overhead mode keeps it
    let compute: BTreeMap<String, Decimal> = [("r1".to_string(), d("0.3")), ("r2".to_string(), d("0.1"))].into();
    let (spread, overhead) = spread_idle(d("0.40"), &compute, IdleMode::Spread);
    assert_eq!((spread["r1"], spread["r2"], overhead), (d("0.30"), d("0.10"), d("0")));
    let (none, overhead) = spread_idle(d("0.40"), &compute, IdleMode::Overhead);
    assert!(none.is_empty() && overhead == d("0.40"));
    // spread with no run compute falls back to overhead
    let (none, overhead) = spread_idle(d("0.40"), &BTreeMap::new(), IdleMode::Spread);
    assert!(none.is_empty() && overhead == d("0.40"));
}

fn rates_or_panic(class: &NodeClass, hourly: Decimal) -> crate::cost_compute::Rates {
    rates(class, hourly).unwrap()
}

#[test]
fn bad_node_classes_are_refused() {
    let zero = NodeClass::cpu_mem(Decimal::ZERO, d("64"));
    assert!(matches!(rates(&zero, d("1")), Err(CostError::BadClass(_))));
    let share = NodeClass {
        cpu_share: d("1.5"),
        ..node()
    };
    assert!(rates(&share, d("1")).is_err());
    let gpu_no_share = NodeClass { gpus: d("1"), ..node() };
    assert!(rates(&gpu_no_share, d("1")).is_err());
}

#[test]
fn co_power_counts_power_once_in_the_local_rate() {
    // 300 W for 1 h at $0.20/kWh and PUE 1: $0.06, with no hardware cost
    let hourly = local_hourly(Decimal::ZERO, 36, d("300"), d("0.20"), Decimal::ONE);
    assert_eq!(hourly, d("0.06"));
    let class = NodeClass::cpu_mem(d("8"), d("32"));
    let rates = rates(&class, hourly).unwrap();
    let split = split_interval(&class, &rates, Decimal::ONE, &[pod("r1", "2", "8")]);
    // allocation plus idle overhead is the $0.06 once
    assert_eq!(split.total, d("0.06"));
    assert_eq!(split.runs["r1"] + split.idle, d("0.06"));
    assert_eq!(split.runs["r1"], d("0.015"));
    // hardware depreciates over months × 730 hours; PUE scales power only
    let with_hw = local_hourly(d("2190"), 36, d("300"), d("0.20"), d("1.4"));
    assert_eq!(with_hw, d("2190") / d("26280") + d("0.084"));
    assert_eq!(local_hourly(d("100"), 0, d("0"), d("0.2"), d("1")), Decimal::ZERO);
}

#[test]
fn co_close_closes_an_hour_after_the_end_with_the_touched_hours() {
    let ten = 10 * HOUR_MS;
    let end = ten + 20 * 60_000;
    assert_eq!(close_at_ms(end), 11 * HOUR_MS + 20 * 60_000);
    assert_eq!(fixed_hours(ten, end), vec![ten]);
    assert_eq!(fixed_hours(ten - 60_000, end), vec![9 * HOUR_MS, ten]);
    assert_eq!(fixed_hours(ten, ten + HOUR_MS), vec![ten]);
    assert_eq!(fixed_hours(ten, ten), vec![ten]);
    assert_eq!(seconds_in_hour(ten - 60_000, end, ten), 1200);
    assert_eq!(seconds_in_hour(ten - 60_000, end, 9 * HOUR_MS), 60);
    assert_eq!(seconds_in_hour(ten, end, 11 * HOUR_MS), 0);
}

#[test]
fn fixed_costs_go_by_active_seconds_and_conserve() {
    // §3.5: $3.29/h cell base, 0.667 run-hours of 300 run-hours in the hour
    let mut seconds: BTreeMap<String, u64> = BTreeMap::new();
    seconds.insert("r1".into(), 2400);
    seconds.insert("rest".into(), 300 * 3600 - 2400);
    let (shares, overhead) = allocate_fixed(d("3.29"), &seconds);
    assert_eq!(overhead, Decimal::ZERO);
    assert_eq!(shares["r1"].round_dp(3), d("0.007"));
    assert_eq!(shares.values().copied().sum::<Decimal>(), d("3.29"));
    // thirds: the remainder goes to the smallest run ID
    let three: BTreeMap<String, u64> = [("b".into(), 1), ("a".into(), 1), ("c".into(), 1)].into();
    let (shares, _) = allocate_fixed(d("1"), &three);
    assert_eq!(shares["b"], d("0.3333333333"));
    assert_eq!(shares["a"], d("0.3333333334"));
    assert_eq!(shares.values().copied().sum::<Decimal>(), d("1"));
    // no active run: all overhead
    let (shares, overhead) = allocate_fixed(d("5"), &BTreeMap::new());
    assert!(shares.is_empty() && overhead == d("5"));
    let zero: BTreeMap<String, Decimal> = [("a".into(), Decimal::ZERO)].into();
    assert_eq!(share_out(d("2"), &zero).1, d("2"));
}

#[test]
fn section_3_5_example_totals() {
    let tokens = d("0.4") * d("4") + d("1.6") * d("0.20") + d("0.06") * d("20");
    let rates = rates(&node(), d("0.80")).unwrap();
    let hours = d("40") / d("60");
    let pod = split_interval(&node(), &rates, hours, &[pod("r1", "4", "12")]).runs["r1"];
    let storage = d("20") * hours * d("0.00014");
    let base = d("3.29") * hours / d("300");
    let idle = d("0.010");
    let total = tokens + pod + storage + base + idle;
    assert_eq!(tokens, d("3.120"));
    assert_eq!(total.round_dp(3), d("3.256"));
    assert_eq!((tokens / total * d("100")).round(), d("96"));
}

/// A container capped at 0.5 CPU that spins: the cgroup sample reads about 0.5 cores. Skipped with no Podman.
#[test]
fn cgroup_sample_measures_a_capped_container() {
    let image = std::env::var("MOQUI_PODMAN_IMAGE").unwrap_or_else(|_| "localhost/moqui-session:poc".into());
    let podman = |args: &[&str]| {
        Command::new("podman")
            .args(args)
            .env("TMPDIR", "/tmp")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    if podman(&["image", "exists", &image]).is_none() {
        eprintln!("skipped: no podman or no image {image}");
        return;
    }
    let name = format!("mq-cost-sample-{}", std::process::id());
    let started = podman(&[
        "run",
        "--detach",
        "--name",
        &name,
        "--network=none",
        "--cpus=0.5",
        "--memory=64m",
        &image,
        "sh",
        "-c",
        "while :; do :; done",
    ]);
    assert!(started.is_some(), "the sample container did not start");
    let cgroup = podman(&["inspect", "--format", "{{.State.CgroupPath}}", &name]).unwrap();
    let dir = std::path::Path::new("/sys/fs/cgroup").join(cgroup.trim_start_matches('/'));
    let first = read_cgroup(&dir).unwrap();
    // a measurement window, not a wait for a condition
    std::thread::sleep(Duration::from_secs(3));
    let last = read_cgroup(&dir).unwrap();
    let _ = podman(&["rm", "--force", "--time", "0", &name]);
    let (cores, gib) = usage_between(&first, &last);
    eprintln!("measured {cores} cores, {gib} GiB");
    assert!(cores > d("0.35") && cores < d("0.65"), "{cores}");
    assert!(gib > Decimal::ZERO && gib < d("0.0625"));
    // priced on the §3.5 node for the window
    let class = node();
    let rates = rates(&class, d("0.80")).unwrap();
    let sample = PodSample {
        run_id: "r1".into(),
        cpu_request: Decimal::ZERO,
        cpu_used: cores,
        mem_request_gib: d("0.0625"),
        mem_used_gib: gib,
        gpus: Decimal::ZERO,
    };
    let split = split_interval(&class, &rates, d("3") / d("3600"), &[sample]);
    assert!(split.runs["r1"] > Decimal::ZERO);
    assert_eq!(split.runs["r1"] + split.idle, split.total);
}
