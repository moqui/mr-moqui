use super::*;

fn thresholds() -> Thresholds {
    Thresholds::default()
}

/// A day of a version: `senders` sender-days, every hour with records.
fn exposure(senders: u64) -> ClientStats {
    ClientStats {
        sender_days: senders,
        hours_covered: 24,
        hours_expected: 24,
        ..ClientStats::default()
    }
}

fn task(attempts: u64, completed: u64) -> ClientStats {
    let mut stats = exposure(100);
    stats.attempts = attempts;
    stats.completed = completed;
    stats.cost_buckets = vec![0; COST_BOUNDS.len() + 1];
    stats
}

#[test]
fn a_completion_drop_of_five_points_or_more_regresses() {
    let settings = ClientSettings::default();
    let verdict = compare(
        Metric::Completion,
        &task(400, 380),
        &task(400, 300),
        &settings,
        &thresholds(),
    );
    assert!(verdict.regressed, "{verdict:?}");
    assert_eq!(verdict.quality, Quality::Good);
    assert!((verdict.baseline_value - 0.95).abs() < 1e-9, "{verdict:?}");
    assert!((verdict.candidate_value - 0.75).abs() < 1e-9, "{verdict:?}");
    assert_eq!(verdict.severity, Some(Severity::Critical));
    // a fall under completion-drop is not one, however sure
    let small = compare(
        Metric::Completion,
        &task(20_000, 19_000),
        &task(20_000, 18_400),
        &settings,
        &thresholds(),
    );
    assert!(!small.regressed, "{small:?}");
}

#[test]
fn below_min_samples_there_is_no_verdict() {
    let settings = ClientSettings::default();
    let verdict = compare(
        Metric::Completion,
        &task(400, 380),
        &task(49, 10),
        &settings,
        &thresholds(),
    );
    assert!(!verdict.regressed);
    assert!(matches!(verdict.quality, Quality::Insufficient(_)), "{verdict:?}");
    let crashes = compare(
        Metric::CrashRate,
        &exposure(19),
        &exposure(500),
        &settings,
        &thresholds(),
    );
    assert!(matches!(crashes.quality, Quality::Insufficient(_)), "{crashes:?}");
}

#[test]
fn a_candidate_with_far_fewer_hours_of_records_is_degraded() {
    let mut candidate = task(400, 300);
    candidate.hours_covered = 6;
    let verdict = compare(
        Metric::Completion,
        &task(400, 380),
        &candidate,
        &ClientSettings::default(),
        &thresholds(),
    );
    assert!(verdict.regressed);
    assert_eq!(verdict.quality.as_str(), "degraded", "{verdict:?}");
}

fn crashes(senders: u64, events: u64, crashing: u64) -> ClientStats {
    let mut stats = exposure(senders);
    stats.events = events;
    stats.event_senders = crashing;
    stats
}

#[test]
fn crash_rate_regresses_at_twice_the_rate_from_enough_senders() {
    let settings = ClientSettings::default();
    let verdict = compare(
        Metric::CrashRate,
        &crashes(200, 4, 4),
        &crashes(200, 30, 12),
        &settings,
        &thresholds(),
    );
    assert!(verdict.regressed, "{verdict:?}");
    assert!((verdict.magnitude - 7.5).abs() < 1e-9, "{verdict:?}");
    // the same rise from two senders is not enough
    let few = compare(
        Metric::CrashRate,
        &crashes(200, 4, 4),
        &crashes(200, 30, 2),
        &settings,
        &thresholds(),
    );
    assert!(!few.regressed, "{few:?}");
    // a new crash on a clean baseline counts, against half a crash
    let new = compare(
        Metric::CrashRate,
        &crashes(200, 0, 0),
        &crashes(200, 12, 6),
        &settings,
        &thresholds(),
    );
    assert!(new.regressed, "{new:?}");
    // the same rate on both sides is not a regression
    let same = compare(
        Metric::CrashRate,
        &crashes(200, 10, 6),
        &crashes(400, 20, 12),
        &settings,
        &thresholds(),
    );
    assert!(!same.regressed, "{same:?}");
}

fn searches(count: u64, zero: u64) -> ClientStats {
    let mut stats = exposure(50);
    stats.searches = count;
    stats.zero_results = zero;
    stats
}

#[test]
fn zero_result_rate_regresses_at_twice_the_share() {
    let settings = ClientSettings::default();
    let verdict = compare(
        Metric::ZeroResultRate,
        &searches(200, 10),
        &searches(200, 60),
        &settings,
        &thresholds(),
    );
    assert!(verdict.regressed, "{verdict:?}");
    // a sure rise under the ratio is not one
    let small = compare(
        Metric::ZeroResultRate,
        &searches(20_000, 2_000),
        &searches(20_000, 3_000),
        &settings,
        &thresholds(),
    );
    assert!(!small.regressed, "{small:?}");
    assert!(
        matches!(
            compare(
                Metric::ZeroResultRate,
                &searches(19, 1),
                &searches(200, 150),
                &settings,
                &thresholds()
            )
            .quality,
            Quality::Insufficient(_)
        ),
        "below zero-result-min-samples"
    );
}

#[test]
fn cost_p50_regresses_when_ok_attempts_take_longer() {
    let settings = ClientSettings::default();
    let mut before = task(300, 300);
    let mut after = task(300, 300);
    // 300 ok attempts around 1-1.5 s, then around 2-3 s
    before.cost_buckets[7] = 300;
    after.cost_buckets[9] = 300;
    let verdict = compare(Metric::CostP50, &before, &after, &settings, &thresholds());
    assert!(verdict.regressed, "{verdict:?}");
    assert!(verdict.magnitude >= 1.2, "{verdict:?}");
    let steady = compare(Metric::CostP50, &before, &before.clone(), &settings, &thresholds());
    assert!(!steady.regressed, "{steady:?}");
}

#[test]
fn the_tests_agree_with_known_values() {
    // P(X >= 8) for X ~ Bin(10, 0.5) = 56/1024
    assert!((binomial_upper(10, 0.5, 8) - 56.0 / 1024.0).abs() < 1e-9);
    assert_eq!(binomial_upper(10, 0.5, 0), 1.0);
    // identical samples: no evidence the candidate is larger
    assert!(mann_whitney_greater(&[10, 10, 10], &[10, 10, 10]) > 0.4);
    assert!(mann_whitney_greater(&[30, 0, 0], &[0, 0, 30]) < 1e-6);
    assert!(mann_whitney_greater(&[0, 0, 30], &[30, 0, 0]) > 0.99);
}

#[test]
fn subjects_name_their_kind() {
    assert_eq!(kind_of("app", "app:FindRoute"), Some(Kind::Task));
    assert_eq!(kind_of("app", "app:app.crash"), Some(Kind::Crash));
    assert_eq!(
        kind_of("app", "app:moqui.user_action.frustration"),
        Some(Kind::Frustration)
    );
    assert_eq!(kind_of("app", &search_subject("app", "orders")), Some(Kind::Search));
    assert_eq!(kind_of("app", "other:FindRoute"), None);
    assert_eq!(kind_of("app", "app:"), None);
}
