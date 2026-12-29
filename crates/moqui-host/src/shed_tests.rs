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

use std::time::{Duration, Instant};

use super::*;

fn config(mode: ShedMode) -> ShedConfig {
    ShedConfig {
        mode,
        cpu_trip: 0.85,
        cpu_release: 0.65,
        cpu_alpha: 1.0, // direct readings in deterministic tests unless testing smoothing
        secondary_trip: 2000.0,
        secondary_release: 500.0,
        step_seconds: 7,
        retry_after: 5,
        max_tracked: 100,
    }
}

#[test]
fn surging_tenant_is_shed_while_steady_large_tenant_passes() {
    let start = Instant::now();
    let shedder = LoadShedder::with_start("test", config(ShedMode::Enforce), start);

    // Minute 1: "yellow" is big and steady (1000 reqs); "surger" is quiet (5 reqs); "small" is quiet (10 reqs).
    for _ in 0..1000 {
        assert_eq!(shedder.check(&"yellow", 1024), Decision::Allow);
    }
    for _ in 0..5 {
        assert_eq!(shedder.check(&"surger", 1024), Decision::Allow);
    }
    for _ in 0..10 {
        assert_eq!(shedder.check(&"small", 1024), Decision::Allow);
    }

    // Rotate to minute 2 under normal CPU.
    let m2 = start + Duration::from_secs(61);
    shedder.tick(m2, Some(0.40), Some(0.0));

    // Minute 2: yellow stays steady at 1000; small stays steady at 10; surger spikes from 5 to 600.
    for _ in 0..1000 {
        assert_eq!(shedder.check(&"yellow", 1024), Decision::Allow);
    }
    for _ in 0..10 {
        assert_eq!(shedder.check(&"small", 1024), Decision::Allow);
    }
    for _ in 0..600 {
        assert_eq!(shedder.check(&"surger", 1024), Decision::Allow);
    }

    // CPU trips above 85%: surger (who grew +595) is shed, yellow (steady 1000) and small pass.
    shedder.tick(m2 + Duration::from_secs(1), Some(0.90), Some(0.0));
    assert!(matches!(
        shedder.check(&"surger", 1024),
        Decision::Shed { retry_after: 5, .. }
    ));
    assert_eq!(shedder.check(&"yellow", 1024), Decision::Allow);
    assert_eq!(shedder.check(&"small", 1024), Decision::Allow);
    assert_eq!(shedder.snapshot().shed_requests, 1);
    assert_eq!(shedder.snapshot().active_actors, 1);

    // Deadband (between 65% and 85%): keep shedding surger, add no one new.
    shedder.tick(m2 + Duration::from_secs(20), Some(0.75), Some(0.0));
    assert!(matches!(shedder.check(&"surger", 1024), Decision::Shed { .. }));
    assert_eq!(shedder.check(&"yellow", 1024), Decision::Allow);
    assert_eq!(shedder.snapshot().active_actors, 1);

    // Release below 65%: everyone is let back in immediately.
    shedder.tick(m2 + Duration::from_secs(21), Some(0.60), Some(0.0));
    assert_eq!(shedder.check(&"surger", 1024), Decision::Allow);
    assert_eq!(shedder.snapshot().active_actors, 0);
}

/// All of a new actor's traffic is growth: the one that brought most of the load is shed first, and actors known from
/// the minute before, one of them a little up, and a small new one pass.
#[test]
fn a_new_big_sender_is_shed_before_known_actors() {
    let start = Instant::now();
    let shedder = LoadShedder::with_start("test", config(ShedMode::Enforce), start);
    let send = |actor: &'static str, count: usize| {
        for _ in 0..count {
            shedder.check(&actor, 1_000);
        }
    };
    send("steady", 500);
    send("regular", 100);
    let m2 = start + Duration::from_secs(61);
    shedder.tick(m2, Some(0.40), Some(0.0));
    send("steady", 500);
    send("regular", 110);
    send("visitor", 5);
    send("newcomer", 900);
    shedder.tick(m2 + Duration::from_secs(1), Some(0.92), Some(0.0));
    assert!(matches!(shedder.check(&"newcomer", 1_000), Decision::Shed { .. }));
    for actor in ["steady", "regular", "visitor"] {
        assert_eq!(shedder.check(&actor, 1_000), Decision::Allow, "{actor}");
    }
}

#[test]
fn oversized_payload_flood_is_targeted_even_at_low_request_count() {
    let start = Instant::now();
    let shedder = LoadShedder::with_start("test", config(ShedMode::Enforce), start);

    // Minute 1 baseline.
    for _ in 0..500 {
        shedder.check(&"steady", 1_000);
    }
    for _ in 0..5 {
        shedder.check(&"heavy", 1_000);
    }

    let m2 = start + Duration::from_secs(61);
    shedder.tick(m2, Some(0.40), Some(0.0));

    // Minute 2: steady grows slightly in requests (+20), heavy sends only 15 requests of 4 MiB each.
    for _ in 0..520 {
        shedder.check(&"steady", 1_000);
    }
    for _ in 0..15 {
        shedder.check(&"heavy", 4 * 1024 * 1024);
    }

    shedder.tick(m2 + Duration::from_secs(1), Some(0.92), Some(0.0));
    assert!(matches!(
        shedder.check(&"heavy", 4 * 1024 * 1024),
        Decision::Shed { .. }
    ));
    assert_eq!(shedder.check(&"steady", 1_000), Decision::Allow);
}

#[test]
fn cold_start_falls_back_to_biggest_and_widens_exponentially() {
    let start = Instant::now();
    let shedder = LoadShedder::with_start("test", config(ShedMode::Enforce), start);

    // No previous minute yet: 6 actors with distinct sizes.
    for (name, count) in [("a", 600), ("b", 500), ("c", 400), ("d", 300), ("e", 200), ("f", 100)] {
        for _ in 0..count {
            shedder.check(&name, 100);
        }
    }

    // Initial trip: sheds top 1 ("a").
    shedder.tick(start + Duration::from_secs(1), Some(0.90), Some(0.0));
    assert_eq!(shedder.snapshot().active_actors, 1);
    assert!(matches!(shedder.check(&"a", 100), Decision::Shed { .. }));
    assert_eq!(shedder.check(&"b", 100), Decision::Allow);

    // Before step_seconds (7s): does not widen yet.
    shedder.tick(start + Duration::from_secs(5), Some(0.90), Some(0.0));
    assert_eq!(shedder.snapshot().active_actors, 1);

    // At +7s: widens +1 -> total 2 ("a", "b").
    shedder.tick(start + Duration::from_secs(8), Some(0.90), Some(0.0));
    assert_eq!(shedder.snapshot().active_actors, 2);
    assert!(matches!(shedder.check(&"b", 100), Decision::Shed { .. }));
    assert_eq!(shedder.check(&"c", 100), Decision::Allow);

    // At +14s: widens +2 -> total 4 ("a", "b", "c", "d").
    shedder.tick(start + Duration::from_secs(15), Some(0.90), Some(0.0));
    assert_eq!(shedder.snapshot().active_actors, 4);
    assert!(matches!(shedder.check(&"d", 100), Decision::Shed { .. }));
    assert_eq!(shedder.check(&"e", 100), Decision::Allow);

    // At +21s: widens +4 -> total 8 (capped at all 6 present actors).
    shedder.tick(start + Duration::from_secs(22), Some(0.90), Some(0.0));
    assert_eq!(shedder.snapshot().active_actors, 6);
}

#[test]
fn sustained_multi_minute_surge_keeps_baseline_frozen_while_shed() {
    let start = Instant::now();
    let shedder = LoadShedder::with_start("test", config(ShedMode::Enforce), start);

    // Minute 1 baseline.
    for _ in 0..500 {
        shedder.check(&"steady", 100);
    }
    for _ in 0..5 {
        shedder.check(&"surger", 100);
    }
    let m2 = start + Duration::from_secs(61);
    shedder.tick(m2, Some(0.40), Some(0.0));

    // Minute 2 surge trips shedding on "surger".
    for _ in 0..500 {
        shedder.check(&"steady", 100);
    }
    for _ in 0..400 {
        shedder.check(&"surger", 100);
    }
    shedder.tick(m2 + Duration::from_secs(1), Some(0.90), Some(0.0));
    assert!(matches!(shedder.check(&"surger", 100), Decision::Shed { .. }));

    // Minute 3 rotation while still shedding: surger's baseline stays frozen at 5 while steady's moves to 500.
    let m3 = m2 + Duration::from_secs(61);
    shedder.tick(m3, Some(0.80), Some(0.0));
    assert!(matches!(shedder.check(&"surger", 100), Decision::Shed { .. }));
    assert_eq!(shedder.check(&"steady", 100), Decision::Allow);

    // CPU cools below release, then surger bursts again in minute 3: re-trip still targets surger rather than steady.
    shedder.tick(m3 + Duration::from_secs(1), Some(0.55), Some(0.0));
    assert_eq!(shedder.check(&"surger", 100), Decision::Allow);
    for _ in 0..500 {
        shedder.check(&"steady", 100);
    }
    for _ in 0..400 {
        shedder.check(&"surger", 100);
    }
    shedder.tick(m3 + Duration::from_secs(2), Some(0.90), Some(0.0));
    assert!(matches!(shedder.check(&"surger", 100), Decision::Shed { .. }));
    assert_eq!(shedder.check(&"steady", 100), Decision::Allow);
}

#[test]
fn shadow_mode_counts_without_refusing_and_secondary_pressure_trips() {
    let start = Instant::now();
    let mut cfg = config(ShedMode::Shadow);
    cfg.cpu_alpha = 0.35;
    let shedder = LoadShedder::with_start("test", cfg, start);

    for _ in 0..50 {
        shedder.check(&"busy", 100);
    }

    // Queue wait secondary pressure trips even when CPU is low (e.g., DB-bound request pool).
    shedder.observe_secondary(3000.0);
    shedder.tick(start + Duration::from_secs(1), Some(0.30), None);
    assert!(matches!(
        shedder.check(&"busy", 100),
        Decision::ShadowShed { secondary, .. } if secondary >= 2000.0
    ));
    let snap = shedder.snapshot();
    assert_eq!(snap.shed_requests, 0);
    assert_eq!(snap.shadow_shed_requests, 1);
    assert_eq!(snap.shadow_shed_bytes, 100);
    assert_eq!(snap.active_actors, 1);

    // Switching mode to Off via live reload clears active shed set immediately.
    shedder.replace_config(config(ShedMode::Off));
    assert_eq!(shedder.check(&"busy", 100), Decision::Allow);
    assert_eq!(shedder.snapshot().active_actors, 0);
}

#[test]
fn ewma_smoothing_filters_brief_single_second_cpu_spike() {
    let start = Instant::now();
    let mut cfg = config(ShedMode::Enforce);
    cfg.cpu_alpha = 0.35;
    let shedder = LoadShedder::with_start("test", cfg, start);
    shedder.check(&"a", 100);

    // Warm steady baseline at 50%.
    shedder.tick(start + Duration::from_secs(1), Some(0.50), Some(0.0));
    // A single 1-second 100% spike moves EWMA to 0.35*1.0 + 0.65*0.5 = 0.675 (< 0.85): does not trip.
    shedder.tick(start + Duration::from_secs(2), Some(1.0), Some(0.0));
    assert_eq!(shedder.snapshot().active_actors, 0);

    // Sustained 100% CPU over several seconds crosses 0.85 and trips.
    for sec in 3..=6 {
        shedder.tick(start + Duration::from_secs(sec), Some(1.0), Some(0.0));
    }
    assert!(shedder.snapshot().cpu_ewma >= 0.85);
    assert_eq!(shedder.snapshot().active_actors, 1);
}

#[test]
fn parses_linux_cgroup_and_proc_stat_cpu_formats() {
    let cgroup_stat = "usage_usec 12345678\nuser_usec 10000000\nsystem_usec 2345678\n";
    assert_eq!(parse_cgroup_usage_usec(cgroup_stat), Some(12_345_678));
    assert_eq!(parse_cgroup_cpu_max("200000 100000\n"), Some(2.0));
    assert_eq!(parse_cgroup_cpu_max("max 100000\n"), None);

    let proc_stat = "cpu  1000 200 300 4000 500 0 0 0 0 0\ncpu0 500 100 150 2000 250 0 0 0 0 0\n";
    assert_eq!(parse_proc_stat_cpu(proc_stat), Some((1500, 6000)));
}
