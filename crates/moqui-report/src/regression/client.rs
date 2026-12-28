//! Client regressions (docs/tools/Monitoring.md, Regressions and incidents: client metrics). Each pass of
//! `detect#Regressions` also compares every client version with records in the last `client-window-hours`: the
//! attempts (`moqui.attempt` spans) and client events (`otel_logs` with an `event_name`) of its service and version. A
//! client metric is kept per subject, the signature key a regression and its baseline are kept for:
//!
//! | Subject | Metrics |
//! |---|---|
//! | `service:task` | `completion` (ok attempts over attempts), `cost_p50` (the median time of ok attempts) |
//! | `service:app.crash` | `crash_rate` (`app.crash` and `device.anr` per active sender per day) |
//! | `service:moqui.user_action.frustration` | `frustration_rate` (frustration events per active sender per day) |
//! | `service:moqui.search/scope` | `zero_result_rate` (the share of `moqui.search` events with `results` 0) |
//!
//! The baseline is the version before while the version is under `client-watch-hours` old, read once over the window
//! before it was first seen and kept (a `MonitorBaseline` per subject), else the same version a day earlier. A client
//! version's release is its release marker, or, for an app that sends none, when its records were first seen. The
//! existing rules apply: fewer than a metric's `min-samples` on a side gives no verdict, a candidate whose records cover
//! a much smaller share of its hours than the baseline's is degraded, and a regression is resolved only by good data.
//! A regression at `incident-severity` opens or joins the service's client incident (`MonitorIncident.source` `client`).

use super::compare::{self, Locality, Metric, Quality, Severity, Thresholds, Verdict};
use super::{aggs, buckets, causes, count_of, field, millis, stamp, Error, ExecutionContext, Release, Settings};
use super::{fail, Pass, BASELINE, DAY, HOUR};
use moqui_core::entity::EntityFacade;
use moqui_core::search::{Query, SearchFacade, Target};
use moqui_lib::object::Value;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

/// The span of an attempt at a task, and the client events read.
const ATTEMPT: &str = moqui_core::telemetry::client::ATTEMPT;
pub const CRASH: &str = "app.crash";
pub const ANR: &str = "device.anr";
pub const FRUSTRATION: &str = "moqui.user_action.frustration";
pub const SEARCH: &str = "moqui.search";
/// The bucket bounds, in milliseconds, of an ok attempt's time that `cost_p50` compares.
pub const COST_BOUNDS: [f64; 24] = [
    100.0, 200.0, 300.0, 400.0, 500.0, 700.0, 1_000.0, 1_500.0, 2_000.0, 3_000.0, 4_000.0, 5_000.0, 7_000.0, 10_000.0,
    15_000.0, 20_000.0, 30_000.0, 45_000.0, 60_000.0, 90_000.0, 120_000.0, 180_000.0, 300_000.0, 600_000.0,
];

/// The client metrics' settings of telemetry/regressions.
#[derive(Clone, Debug, PartialEq)]
pub struct ClientSettings {
    /// The candidate window, and the window before a release the previous version is read over.
    pub window: i64,
    /// How long after its release a client version is compared with the version before.
    pub watch: i64,
    pub completion_min_samples: u64,
    /// The least fall of completion (0.05 is five points) that is a regression.
    pub completion_drop: f64,
    /// Active sender-days each side needs for a crash verdict, the crashing senders the candidate needs, and the
    /// least ratio of the rates.
    pub crash_min_samples: u64,
    pub crash_min_senders: u64,
    pub crash_ratio: f64,
    pub cost_min_samples: u64,
    pub cost_ratio: f64,
    pub frustration_min_samples: u64,
    pub frustration_min_senders: u64,
    pub frustration_ratio: f64,
    pub zero_result_min_samples: u64,
    pub zero_result_ratio: f64,
}

impl Default for ClientSettings {
    fn default() -> Self {
        Self {
            window: 24 * HOUR,
            watch: 168 * HOUR,
            completion_min_samples: 50,
            completion_drop: 0.05,
            crash_min_samples: 20,
            crash_min_senders: 3,
            crash_ratio: 2.0,
            cost_min_samples: 50,
            cost_ratio: 1.2,
            frustration_min_samples: 20,
            frustration_min_senders: 5,
            frustration_ratio: 2.0,
            zero_result_min_samples: 20,
            zero_result_ratio: 2.0,
        }
    }
}

impl ClientSettings {
    /// From telemetry/regressions, each setting by `number` (its value, or the default given).
    pub fn read(number: &dyn Fn(&str, f64) -> f64) -> Self {
        let defaults = Self::default();
        let count = |name: &str, default: u64| number(name, default as f64) as u64;
        let hours = |name: &str, default: i64| ((number(name, (default / HOUR) as f64) * HOUR as f64) as i64).max(HOUR);
        Self {
            window: hours("client-window-hours", defaults.window),
            watch: hours("client-watch-hours", defaults.watch),
            completion_min_samples: count("completion-min-samples", defaults.completion_min_samples),
            completion_drop: number("completion-drop", defaults.completion_drop),
            crash_min_samples: count("crash-min-samples", defaults.crash_min_samples),
            crash_min_senders: count("crash-min-senders", defaults.crash_min_senders),
            crash_ratio: number("crash-ratio", defaults.crash_ratio),
            cost_min_samples: count("cost-min-samples", defaults.cost_min_samples),
            cost_ratio: number("cost-ratio", defaults.cost_ratio),
            frustration_min_samples: count("frustration-min-samples", defaults.frustration_min_samples),
            frustration_min_senders: count("frustration-min-senders", defaults.frustration_min_senders),
            frustration_ratio: number("frustration-ratio", defaults.frustration_ratio),
            zero_result_min_samples: count("zero-result-min-samples", defaults.zero_result_min_samples),
            zero_result_ratio: number("zero-result-ratio", defaults.zero_result_ratio),
        }
    }
}

/// What a window of one client version measured for one subject, with the version's exposure and coverage.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClientStats {
    /// The version's active senders summed over the window's days, and the hours with any of its records.
    pub sender_days: u64,
    pub hours_covered: u64,
    pub hours_expected: u64,
    /// A task's attempts, the ok ones, and the ok ones' times over [`COST_BOUNDS`].
    pub attempts: u64,
    pub completed: u64,
    pub cost_buckets: Vec<u64>,
    /// The subject's crash or frustration events, and the senders that sent them.
    pub events: u64,
    pub event_senders: u64,
    /// A search scope's searches, and those with no result.
    pub searches: u64,
    pub zero_results: u64,
}

impl ClientStats {
    fn coverage(&self) -> f64 {
        if self.hours_expected == 0 {
            return 0.0;
        }
        self.hours_covered as f64 / self.hours_expected as f64
    }

    /// The version-wide exposure and coverage alone, for a subject with no records of its own.
    fn exposure(&self) -> Self {
        Self {
            sender_days: self.sender_days,
            hours_covered: self.hours_covered,
            hours_expected: self.hours_expected,
            ..Self::default()
        }
    }
}

/// What a subject is a signature of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Task,
    Crash,
    Frustration,
    Search,
}

impl Kind {
    pub fn metrics(self) -> &'static [Metric] {
        match self {
            Self::Task => &[Metric::Completion, Metric::CostP50],
            Self::Crash => &[Metric::CrashRate],
            Self::Frustration => &[Metric::FrustrationRate],
            Self::Search => &[Metric::ZeroResultRate],
        }
    }
}

pub fn task_subject(service: &str, task: &str) -> String {
    format!("{service}:{task}")
}

pub fn search_subject(service: &str, scope: &str) -> String {
    format!("{service}:{SEARCH}/{scope}")
}

/// The kind of a subject of `service`, `None` for one of another service.
pub fn kind_of(service: &str, subject: &str) -> Option<Kind> {
    let rest = subject.strip_prefix(service)?.strip_prefix(':')?;
    Some(if rest == CRASH {
        Kind::Crash
    } else if rest == FRUSTRATION {
        Kind::Frustration
    } else if rest.starts_with(&format!("{SEARCH}/")) {
        Kind::Search
    } else if rest.is_empty() {
        return None;
    } else {
        Kind::Task
    })
}

/// Compare one client metric of a subject's candidate against its baseline.
pub fn compare(
    metric: Metric,
    baseline: &ClientStats,
    candidate: &ClientStats,
    settings: &ClientSettings,
    thresholds: &Thresholds,
) -> Verdict {
    let (samples_b, samples_c, min) = match metric {
        Metric::Completion => (baseline.attempts, candidate.attempts, settings.completion_min_samples),
        Metric::CostP50 => (baseline.completed, candidate.completed, settings.cost_min_samples),
        Metric::CrashRate => (baseline.sender_days, candidate.sender_days, settings.crash_min_samples),
        Metric::FrustrationRate => (
            baseline.sender_days,
            candidate.sender_days,
            settings.frustration_min_samples,
        ),
        Metric::ZeroResultRate => (baseline.searches, candidate.searches, settings.zero_result_min_samples),
        _ => return Verdict::insufficient(metric, 0, 0, "a server metric is compared from request stats".into()),
    };
    if samples_b < min || samples_c < min {
        return Verdict::insufficient(
            metric,
            samples_b,
            samples_c,
            format!("{samples_b} baseline and {samples_c} candidate samples; {min} each are needed"),
        );
    }
    let quality = quality(baseline, candidate, thresholds.min_coverage);
    match metric {
        Metric::Completion => completion(baseline, candidate, quality, settings, thresholds),
        Metric::CostP50 => cost(baseline, candidate, quality, settings, thresholds),
        Metric::CrashRate => events_rate(
            metric,
            (baseline.events, baseline.sender_days),
            (candidate.events, candidate.sender_days),
            candidate.event_senders >= settings.crash_min_senders,
            settings.crash_ratio,
            quality,
            thresholds,
        ),
        Metric::FrustrationRate => events_rate(
            metric,
            (baseline.events, baseline.sender_days),
            (candidate.events, candidate.sender_days),
            candidate.event_senders >= settings.frustration_min_senders,
            settings.frustration_ratio,
            quality,
            thresholds,
        ),
        _ => zero_results(baseline, candidate, quality, settings, thresholds),
    }
}

/// A client sends when it is used, so its records do not fill every hour: a candidate is degraded when its records
/// cover less than `min_coverage` of the share of hours the baseline's cover, which a version that stopped sending
/// (or lost what it sent) shows.
fn quality(baseline: &ClientStats, candidate: &ClientStats, min_coverage: f64) -> Quality {
    if candidate.coverage() < min_coverage * baseline.coverage() {
        Quality::Degraded(format!(
            "the candidate has client records in {} of {} hours, the baseline in {} of {}",
            candidate.hours_covered, candidate.hours_expected, baseline.hours_covered, baseline.hours_expected
        ))
    } else {
        Quality::Good
    }
}

/// Completion falls when the share of attempts that are not ok rises: the two-proportion test of the server rates,
/// read back as completion.
fn completion(
    baseline: &ClientStats,
    candidate: &ClientStats,
    quality: Quality,
    settings: &ClientSettings,
    thresholds: &Thresholds,
) -> Verdict {
    let failures = |stats: &ClientStats| stats.attempts.saturating_sub(stats.completed);
    let mut verdict = compare::rate(
        Metric::Completion,
        (failures(baseline), baseline.attempts),
        (failures(candidate), candidate.attempts),
        quality,
        &Thresholds {
            rate_delta: settings.completion_drop,
            ..thresholds.clone()
        },
    );
    let flip = |(low, high): (f64, f64)| (1.0 - high, 1.0 - low);
    verdict.baseline_value = 1.0 - verdict.baseline_value;
    verdict.candidate_value = 1.0 - verdict.candidate_value;
    verdict.baseline_interval = flip(verdict.baseline_interval);
    verdict.candidate_interval = flip(verdict.candidate_interval);
    verdict.magnitude = verdict.candidate_value / verdict.baseline_value.max(0.5 / baseline.attempts as f64);
    verdict
}

/// The zero-result share: the two-proportion test, at `zero-result-ratio` times the baseline's share or more.
fn zero_results(
    baseline: &ClientStats,
    candidate: &ClientStats,
    quality: Quality,
    settings: &ClientSettings,
    thresholds: &Thresholds,
) -> Verdict {
    let mut verdict = compare::rate(
        Metric::ZeroResultRate,
        (baseline.zero_results, baseline.searches),
        (candidate.zero_results, candidate.searches),
        quality,
        &Thresholds {
            rate_delta: 0.0,
            ..thresholds.clone()
        },
    );
    if verdict.magnitude < settings.zero_result_ratio {
        verdict.regressed = false;
        verdict.severity = None;
    }
    verdict
}

/// Events per active sender-day: the conditional binomial test of two Poisson rates (given the events of both sides,
/// how many fall on the candidate's exposure), at `ratio` times the baseline's rate or more, from enough senders.
#[allow(clippy::too_many_arguments)]
fn events_rate(
    metric: Metric,
    (events_b, exposure_b): (u64, u64),
    (events_c, exposure_c): (u64, u64),
    enough_senders: bool,
    ratio: f64,
    quality: Quality,
    thresholds: &Thresholds,
) -> Verdict {
    let (e_b, e_c) = (exposure_b as f64, exposure_c as f64);
    let (rate_b, rate_c) = (events_b as f64 / e_b, events_c as f64 / e_c);
    // A baseline of no events is half an event, so the ratio stays finite and grows with the candidate's rate.
    let magnitude = rate_c / rate_b.max(0.5 / e_b);
    let p_value = binomial_upper(events_b + events_c, e_c / (e_b + e_c), events_c);
    let regressed = p_value < thresholds.alpha && magnitude >= ratio && enough_senders;
    let interval = |events: u64, exposure: f64| {
        let half = 1.959_963_984_540_054 * (events as f64).sqrt() / exposure;
        (
            (events as f64 / exposure - half).max(0.0),
            events as f64 / exposure + half,
        )
    };
    Verdict {
        metric,
        baseline_value: rate_b,
        candidate_value: rate_c,
        baseline_interval: interval(events_b, e_b),
        candidate_interval: interval(events_c, e_c),
        magnitude,
        confidence: 1.0 - p_value,
        baseline_samples: exposure_b,
        candidate_samples: exposure_c,
        quality,
        regressed,
        severity: regressed.then_some(if magnitude >= thresholds.critical_ratio {
            Severity::Critical
        } else {
            Severity::Major
        }),
    }
}

/// The median time of ok attempts: a rise of `cost-ratio` or more, with a one-sided Mann-Whitney test over the
/// buckets.
fn cost(
    baseline: &ClientStats,
    candidate: &ClientStats,
    quality: Quality,
    settings: &ClientSettings,
    thresholds: &Thresholds,
) -> Verdict {
    let metric = Metric::CostP50;
    let insufficient = |note: &str| Verdict::insufficient(metric, baseline.completed, candidate.completed, note.into());
    if baseline.cost_buckets.len() != COST_BOUNDS.len() + 1 || candidate.cost_buckets.len() != COST_BOUNDS.len() + 1 {
        return insufficient("the attempt time buckets are missing");
    }
    let (Some(b), Some(c)) = (
        compare::quantile(&COST_BOUNDS, &baseline.cost_buckets, 0.5),
        compare::quantile(&COST_BOUNDS, &candidate.cost_buckets, 0.5),
    ) else {
        return insufficient("the attempt time buckets are empty");
    };
    let p_value = mann_whitney_greater(&baseline.cost_buckets, &candidate.cost_buckets);
    let magnitude = if b.value > 0.0 { c.value / b.value } else { 1.0 };
    let regressed = magnitude >= settings.cost_ratio && p_value < thresholds.alpha;
    Verdict {
        metric,
        baseline_value: b.value,
        candidate_value: c.value,
        baseline_interval: (b.lower, b.upper),
        candidate_interval: (c.lower, c.upper),
        magnitude,
        confidence: 1.0 - p_value,
        baseline_samples: baseline.completed,
        candidate_samples: candidate.completed,
        quality,
        regressed,
        severity: regressed.then_some(if magnitude >= thresholds.critical_ratio {
            Severity::Critical
        } else {
            Severity::Major
        }),
    }
}

/// The one-sided p-value that the candidate's values are larger than the baseline's, by the Mann-Whitney U test over
/// counts in the same ordered buckets (values in one bucket are ties), with the tie correction and a continuity
/// correction. 1 when there is nothing to test.
pub fn mann_whitney_greater(baseline: &[u64], candidate: &[u64]) -> f64 {
    let (n_b, n_c) = (
        baseline.iter().sum::<u64>() as f64,
        candidate.iter().sum::<u64>() as f64,
    );
    if n_b == 0.0 || n_c == 0.0 {
        return 1.0;
    }
    let n = n_b + n_c;
    let mut below = 0.0;
    let mut u = 0.0;
    let mut ties = 0.0;
    for (b, c) in baseline.iter().zip(candidate) {
        let (b, c) = (*b as f64, *c as f64);
        u += c * (below + 0.5 * b);
        below += b;
        let t = b + c;
        ties += t * t * t - t;
    }
    let variance = n_b * n_c / 12.0 * ((n + 1.0) - ties / (n * (n - 1.0)));
    if variance <= 0.0 {
        return 1.0;
    }
    let z = (u - n_b * n_c / 2.0 - 0.5) / variance.sqrt();
    1.0 - compare::normal_cdf(z)
}

/// P(X >= k) for X binomial over `n` trials of probability `p`.
pub fn binomial_upper(n: u64, p: f64, k: u64) -> f64 {
    if k == 0 {
        return 1.0;
    }
    if k > n || p <= 0.0 {
        return 0.0;
    }
    if p >= 1.0 {
        return 1.0;
    }
    let ln_choose = |i: u64| {
        compare::ln_gamma(n as f64 + 1.0) - compare::ln_gamma(i as f64 + 1.0) - compare::ln_gamma((n - i) as f64 + 1.0)
    };
    let (ln_p, ln_q) = (p.ln(), (1.0 - p).ln());
    (k..=n)
        .map(|i| (ln_choose(i) + i as f64 * ln_p + (n - i) as f64 * ln_q).exp())
        .sum::<f64>()
        .clamp(0.0, 1.0)
}

/// The records of a client version in a window, in one telemetry index: its attempts in `otel_spans`, its events in
/// `otel_logs`.
fn records(index: &str, service: &str, version: Option<&str>, from: i64, thru: i64) -> Query {
    let (time, kind) = if index == moqui_core::search::telemetry::SPANS {
        ("start", Query::eq("name", Value::string(ATTEMPT)))
    } else {
        ("timestamp", Query::exists("event_name"))
    };
    let mut all = vec![kind, Query::range(time, Some(Value::I64(from)), Some(Value::I64(thru)))];
    if !service.is_empty() {
        all.push(Query::eq("service.name", Value::string(service)));
    }
    if let Some(version) = version {
        all.push(Query::eq("service.version", Value::string(version)));
    }
    Query::all(all)
}

/// A sender is a record's `user.id`, else its `moqui.deletion.id`, else its `service.instance.id`: the distinct count of
/// each, over the records without the one before. So a person is one sender in every browser and after a new token.
fn sender_aggs() -> serde_json::Value {
    json!({
        "user": {"filter": {"exists": {"field": "user.id"}},
                 "aggs": {"n": {"count_distinct": {"field": "user.id"}}}},
        "token": {"filter": {"bool": {"must": [{"exists": {"field": "moqui.deletion.id"}}],
                                      "must_not": [{"exists": {"field": "user.id"}}]}},
                  "aggs": {"n": {"count_distinct": {"field": "moqui.deletion.id"}}}},
        "instance": {"filter": {"bool": {"must": [{"exists": {"field": "service.instance.id"}}],
                                         "must_not": [{"exists": {"field": "moqui.deletion.id"}},
                                                      {"exists": {"field": "user.id"}}]}},
                     "aggs": {"n": {"count_distinct": {"field": "service.instance.id"}}}}
    })
}

fn senders(bucket: &moqui_lib::object::ValueMap) -> u64 {
    ["user", "token", "instance"]
        .iter()
        .map(|name| match bucket.get(*name) {
            Some(Value::Map(filter)) => count_of(filter.get("n")),
            _ => 0,
        })
        .sum()
}

fn key_of(bucket: &moqui_lib::object::ValueMap) -> String {
    bucket
        .get("key")
        .map(moqui_lib::object::to_plain_string)
        .unwrap_or_default()
}

fn doc_count(bucket: &moqui_lib::object::ValueMap) -> u64 {
    count_of(bucket.get("doc_count"))
}

/// The stats of each subject of a client version over a window. The crash and frustration subjects are there whenever
/// the version has senders, so a version with none of those events is a baseline of zero.
pub(crate) fn client_stats(
    search: &SearchFacade,
    service: &str,
    version: &str,
    from: i64,
    thru: i64,
) -> Result<BTreeMap<String, ClientStats>, Error> {
    use moqui_core::search::telemetry::{LOGS, SPANS};
    // Exposure: the senders of each day and the hours with records, in each index; a sender-day counts once, as the
    // larger of its index's counts.
    let mut days: BTreeMap<String, u64> = BTreeMap::new();
    let mut hours: BTreeSet<String> = BTreeSet::new();
    for (index, time) in [(SPANS, "start"), (LOGS, "timestamp")] {
        let result = search.aggregate(
            &Target::Index(index.into()),
            &records(index, service, Some(version), from, thru),
            &aggs(json!({
                "day": {"date_histogram": {"field": time, "fixed_interval": "1d", "min_doc_count": 1},
                        "aggs": sender_aggs()},
                "hour": {"date_histogram": {"field": time, "fixed_interval": "1h", "min_doc_count": 1}}
            }))?,
        )?;
        for day in buckets(result.get("day")) {
            let count = days.entry(key_of(&day)).or_default();
            *count = (*count).max(senders(&day));
        }
        hours.extend(
            buckets(result.get("hour"))
                .iter()
                .filter(|hour| doc_count(hour) > 0)
                .map(key_of),
        );
    }
    let exposure = ClientStats {
        sender_days: days.values().sum(),
        hours_covered: hours.len() as u64,
        // the clock hours the window touches, as the hour buckets are
        hours_expected: ((thru + HOUR - 1).div_euclid(HOUR) - from.div_euclid(HOUR)).max(1) as u64,
        ..ClientStats::default()
    };
    let mut out = BTreeMap::new();
    if exposure.sender_days == 0 && exposure.hours_covered == 0 {
        return Ok(out);
    }
    // Attempts: by task, the ok ones and their times.
    let ranges: serde_json::Map<String, serde_json::Value> = (0..=COST_BOUNDS.len())
        .map(|index| {
            let lower = index.checked_sub(1).map(|lower| COST_BOUNDS[lower] * 1e6);
            let upper = COST_BOUNDS.get(index).map(|upper| upper * 1e6);
            let mut range = serde_json::Map::new();
            if let Some(lower) = lower {
                range.insert("gt".into(), json!(lower as i64));
            }
            if let Some(upper) = upper {
                range.insert("lte".into(), json!(upper as i64));
            }
            (index.to_string(), json!({"range": {"duration_nano": range}}))
        })
        .collect();
    let result = search.aggregate(
        &Target::Index(SPANS.into()),
        &records(SPANS, service, Some(version), from, thru),
        &aggs(json!({"task": {"terms": {"field": "moqui.attempt.task", "size": 500},
            "aggs": {"ok": {"filter": {"term": {"moqui.attempt.outcome": "ok"}},
                "aggs": {"cost": {"filters": {"filters": ranges}}}}}}}))?,
    )?;
    for task in buckets(result.get("task")) {
        let name = key_of(&task);
        if name.is_empty() {
            continue;
        }
        let mut stats = exposure.clone();
        stats.attempts = doc_count(&task);
        stats.cost_buckets = vec![0; COST_BOUNDS.len() + 1];
        if let Some(Value::Map(ok)) = task.get("ok") {
            stats.completed = doc_count(ok);
            for bucket in buckets(ok.get("cost")) {
                if let Some(slot) = key_of(&bucket)
                    .parse::<usize>()
                    .ok()
                    .and_then(|index| stats.cost_buckets.get_mut(index))
                {
                    *slot = doc_count(&bucket);
                }
            }
        }
        out.insert(task_subject(service, &name), stats);
    }
    // Events: crashes, frustration, and searches by scope.
    let result = search.aggregate(
        &Target::Index(LOGS.into()),
        &records(LOGS, service, Some(version), from, thru),
        &aggs(json!({
            "crash": {"filter": {"terms": {"event_name": [CRASH, ANR]}}, "aggs": sender_aggs()},
            "frustration": {"filter": {"term": {"event_name": FRUSTRATION}}, "aggs": sender_aggs()},
            "search": {"filter": {"term": {"event_name": SEARCH}},
                "aggs": {"scope": {"terms": {"field": "moqui.search.scope", "size": 200},
                    "aggs": {"zero": {"filter": {"term": {"moqui.search.results": "0"}}}}}}}
        }))?,
    )?;
    for (name, subject) in [
        ("crash", format!("{service}:{CRASH}")),
        ("frustration", format!("{service}:{FRUSTRATION}")),
    ] {
        let mut stats = exposure.clone();
        if let Some(Value::Map(events)) = result.get(name) {
            stats.events = doc_count(events);
            stats.event_senders = senders(events);
        }
        out.insert(subject, stats);
    }
    if let Some(Value::Map(searches)) = result.get("search") {
        for scope in buckets(searches.get("scope")) {
            let name = key_of(&scope);
            if name.is_empty() {
                continue;
            }
            let mut stats = exposure.clone();
            stats.searches = doc_count(&scope);
            if let Some(Value::Map(zero)) = scope.get("zero") {
                stats.zero_results = doc_count(zero);
            }
            out.insert(search_subject(service, &name), stats);
        }
    }
    Ok(out)
}

/// The services and versions with client records in a window: attempts, or events.
fn active_versions(search: &SearchFacade, from: i64, thru: i64) -> Result<Vec<(String, String)>, Error> {
    use moqui_core::search::telemetry::{LOGS, SPANS};
    let mut out = BTreeSet::new();
    for index in [SPANS, LOGS] {
        let result = search.aggregate(
            &Target::Index(index.into()),
            &records(index, "", None, from, thru),
            &aggs(json!({"service": {"terms": {"field": "service.name", "size": 100},
                "aggs": {"version": {"terms": {"field": "service.version", "size": 20}}}}}))?,
        )?;
        for service in buckets(result.get("service")) {
            let name = key_of(&service);
            for version in buckets(service.get("version")) {
                let version = key_of(&version);
                if !name.is_empty() && !version.is_empty() {
                    out.insert((name.clone(), version));
                }
            }
        }
    }
    Ok(out.into_iter().collect())
}

/// A client's versions by when their records were first seen in the last week, oldest first: the releases of an app
/// that sends no release marker.
fn first_seen(search: &SearchFacade, service: &str, now: i64) -> Result<Vec<Release>, Error> {
    use moqui_core::search::telemetry::{LOGS, SPANS};
    let mut first: BTreeMap<String, i64> = BTreeMap::new();
    for (index, time) in [(SPANS, "start"), (LOGS, "timestamp")] {
        let result = search.aggregate(
            &Target::Index(index.into()),
            &records(index, service, None, now - 7 * DAY, now),
            &aggs(json!({"version": {"terms": {"field": "service.version", "size": 50},
                "aggs": {"first": {"min": {"field": time}}}}}))?,
        )?;
        for version in buckets(result.get("version")) {
            let name = key_of(&version);
            let Some(at) = millis(version.get("first")) else {
                continue;
            };
            if name.is_empty() {
                continue;
            }
            let slot = first.entry(name).or_insert(at);
            *slot = (*slot).min(at);
        }
    }
    let mut out: Vec<Release> = first
        .into_iter()
        .map(|(version, time)| Release {
            version,
            revision: String::new(),
            time,
            instances: Vec::new(),
            uncertain: true,
            schema: None,
        })
        .collect();
    out.sort_by_key(|release| release.time);
    Ok(out)
}

/// The stats of each subject of a client version.
type Subjects = BTreeMap<String, ClientStats>;

/// What a client version is compared with: each subject's stats.
struct ClientBaseline {
    kind: &'static str,
    version: String,
    stats: BTreeMap<String, ClientStats>,
    ids: BTreeMap<String, String>,
    release: Option<Release>,
    candidate_from: i64,
}

impl ClientBaseline {
    /// A subject's stats; one with no records of its own has the version's exposure alone.
    fn of(&self, subject: &str) -> ClientStats {
        self.stats.get(subject).cloned().unwrap_or_else(|| {
            self.stats
                .values()
                .next()
                .map(ClientStats::exposure)
                .unwrap_or_default()
        })
    }
}

fn baseline(
    ec: &ExecutionContext,
    entity: &EntityFacade,
    search: &SearchFacade,
    settings: &Settings,
    service: &str,
    version: &str,
    now: i64,
) -> Result<ClientBaseline, Error> {
    let window = settings.client.window;
    let mut releases = super::releases(search, service)?;
    if releases.iter().all(|release| release.version != version) {
        releases = first_seen(search, service, now)?;
    }
    let position = releases.iter().position(|release| release.version == version);
    if let Some(index) = position.filter(|index| *index > 0) {
        let release = &releases[index];
        if now - release.time <= settings.client.watch {
            let previous = &releases[index - 1];
            let (stats, ids) = stored_baseline(ec, entity, search, settings, service, &previous.version, release.time)?;
            return Ok(ClientBaseline {
                kind: "version",
                version: previous.version.clone(),
                stats,
                ids,
                release: Some(release.clone()),
                candidate_from: release.time.max(now - window),
            });
        }
    }
    let offset = settings.offset.max(window);
    Ok(ClientBaseline {
        kind: "historical",
        version: version.to_string(),
        stats: client_stats(search, service, version, now - offset - window, now - offset)?,
        ids: BTreeMap::new(),
        release: None,
        candidate_from: now - window,
    })
}

/// The previous version's subjects over the window before a release, read once and kept, a row a subject.
fn stored_baseline(
    ec: &ExecutionContext,
    entity: &EntityFacade,
    search: &SearchFacade,
    settings: &Settings,
    service: &str,
    version: &str,
    release_time: i64,
) -> Result<(Subjects, BTreeMap<String, String>), Error> {
    let _authz = ec.disable_authz();
    let rows = entity
        .find(BASELINE)?
        .eq("serviceName", Value::string(service))
        .eq("version", Value::string(version))
        .eq("baselineKind", Value::string("version"))
        .eq("thruDate", stamp(release_time))
        .list()?;
    let mut stats = BTreeMap::new();
    let mut ids = BTreeMap::new();
    for row in rows.values() {
        let subject = field(row, "subject");
        if subject.is_empty() {
            continue;
        }
        stats.insert(
            subject.clone(),
            serde_json::from_str(&field(row, "statsJson")).unwrap_or_default(),
        );
        ids.insert(subject, field(row, "monitorBaselineId"));
    }
    if !stats.is_empty() {
        return Ok((stats, ids));
    }
    let from = release_time - settings.client.window;
    let stats = client_stats(search, service, version, from, release_time)?;
    for (subject, subject_stats) in &stats {
        let mut row = entity.make_value(BASELINE)?;
        row.set_sequenced_id_primary(entity)?;
        row.set("serviceName", Value::string(service));
        row.set("version", Value::string(version));
        row.set("subject", Value::string(subject));
        row.set("baselineKind", Value::string("version"));
        row.set("fromDate", stamp(from));
        row.set("thruDate", stamp(release_time));
        let samples = subject_stats
            .attempts
            .max(subject_stats.searches)
            .max(subject_stats.sender_days);
        row.set("sampleCount", Value::I64(samples as i64));
        row.set(
            "statsJson",
            Value::String(serde_json::to_string(subject_stats).map_err(fail)?),
        );
        row.set("computedDate", stamp(super::now(ec)));
        row.create(entity)?;
        ids.insert(subject.clone(), field(&row, "monitorBaselineId"));
    }
    Ok((stats, ids))
}

/// Compare every client version with records in the last client window, each on its own: one that cannot be compared
/// is logged and the pass goes on. Answers the services compared, whose client incidents are then settled.
pub(super) fn detect(
    ec: &ExecutionContext,
    entity: &EntityFacade,
    search: &SearchFacade,
    settings: &Settings,
    now: i64,
    pass: &mut Pass,
) -> BTreeSet<String> {
    // most servers collect none: nothing of a client is searched for, and nothing it sent before is compared
    if moqui_core::telemetry::client::ceiling(ec.factory()) == moqui_core::telemetry::client::Level::Off {
        return BTreeSet::new();
    }
    let versions = match active_versions(search, now - settings.client.window, now) {
        Ok(versions) => versions,
        Err(error) => {
            tracing::error!(%error, "could not list the client versions for regressions");
            pass.failed.push(format!("client versions: {error}"));
            return BTreeSet::new();
        }
    };
    for (service, version) in &versions {
        match compare_version(ec, entity, search, settings, service, version, now, pass) {
            Ok(()) => pass.compared += 1,
            Err(error) => {
                tracing::error!(service, version, %error, "could not compare a client version for regressions");
                pass.failed.push(format!("client {service} {version}: {error}"));
            }
        }
    }
    versions.into_iter().map(|(service, _)| service).collect()
}

#[allow(clippy::too_many_arguments)]
fn compare_version(
    ec: &ExecutionContext,
    entity: &EntityFacade,
    search: &SearchFacade,
    settings: &Settings,
    service: &str,
    version: &str,
    now: i64,
    pass: &mut Pass,
) -> Result<(), Error> {
    let baseline = baseline(ec, entity, search, settings, service, version, now)?;
    let candidate = client_stats(search, service, version, baseline.candidate_from, now)?;
    let subjects: BTreeSet<&String> = baseline.stats.keys().chain(candidate.keys()).collect();
    let empty = candidate.values().next().map(ClientStats::exposure).unwrap_or_default();
    for subject in subjects {
        let Some(kind) = kind_of(service, subject) else {
            continue;
        };
        let before = baseline.of(subject);
        let after = candidate.get(subject).cloned().unwrap_or_else(|| empty.clone());
        for metric in kind.metrics() {
            let verdict = compare(*metric, &before, &after, &settings.client, &settings.thresholds);
            let open = super::open_regression(ec, entity, service, *metric, version, Some(subject))?;
            if !verdict.regressed {
                if let Some(open) = open {
                    if super::resolve(ec, entity, open, &verdict, now)? {
                        pass.resolved += 1;
                    }
                }
                continue;
            }
            let fresh = open.is_none();
            let row = super::save_regression(
                ec,
                entity,
                open,
                super::Subject {
                    service,
                    version,
                    subject: Some(subject),
                    baseline_id: baseline.ids.get(subject).cloned(),
                    baseline_version: &baseline.version,
                },
                &verdict,
                (Locality::Unknown, &[], &[]),
                baseline.candidate_from,
                now,
            )?;
            if fresh {
                pass.regressions += 1;
            }
            if verdict
                .severity
                .is_some_and(|severity| severity >= settings.incident_severity)
                && field(&row, "monitorIncidentId").is_empty()
            {
                let scope = causes::Scope {
                    service: service.to_string(),
                    candidate_version: version.to_string(),
                    baseline_version: (baseline.kind == "version").then(|| baseline.version.clone()),
                    onset: baseline.candidate_from,
                    locality: Locality::Unknown,
                    affected: Vec::new(),
                    healthy: Vec::new(),
                    errors: after.events.max(after.attempts.saturating_sub(after.completed)),
                    old_version_regressed: None,
                };
                let mut candidates = Vec::new();
                if let Some(release) = &baseline.release {
                    candidates.push(causes::Candidate::Release {
                        version: release.version.clone(),
                        revision: release.revision.clone(),
                        time: release.time,
                    });
                }
                candidates.extend(super::new_error_groups(
                    search,
                    service,
                    scope.onset - settings.client.window,
                )?);
                let ranked = causes::rank(&scope, &candidates, settings.client.window);
                if super::super::incident::open_for_regression(
                    ec, entity, search, &row, &verdict, &scope, &ranked, now,
                )? {
                    pass.incidents += 1;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "client_tests.rs"]
mod tests;
