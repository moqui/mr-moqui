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

//! Targeted adaptive load shedding (plans/proposals/Load-Shedding.md): protects a node's CPU and worker/ingest
//! queues during traffic or payload spikes by turning away whoever grew the most in raw requests or bytes rather than
//! failing steady clients.
//!
//! Per node and in memory, with zero database I/O on the hot path:
//! - Samples CPU utilization (cgroup v2 quota-aware on Linux, `/proc/stat` fallback) and optional secondary saturation
//!   (request queue wait or telemetry queue occupancy), smoothed with an EWMA (default `alpha = 0.35`).
//! - Trips at `cpu_trip` (default `0.85`), holds the current shed set in the deadband between `cpu_release` (`0.65`)
//!   and `cpu_trip`, widens the shed set exponentially (`+1`, `+2`, `+4`, ...) every `step_seconds` (`7s`) while still
//!   tripped, and lets everyone back in once pressure drops below `cpu_release`.
//! - Targets actors by raw growth over the prior minute (by requests or bytes, normalized by current server traffic),
//!   all of a new actor's traffic counting as growth, falling back to the biggest senders when not enough grew. While
//!   an actor is in the shed set its prior-minute baseline stays frozen and shed attempts still count so a sustained
//!   multi-minute spike remains targeted until capacity scales or the spike subsides.
//! - Supports `off`, `shadow` (decides and counts without refusing), and `enforce` modes.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use moqui_lib::sync::lock;

/// Response header marking a 503 caused by adaptive load shedding rather than a hard quota or error.
pub(crate) const OVERLOAD_HEADER: &str = "x-moqui-overload";
/// Value of [`OVERLOAD_HEADER`] for targeted load shedding.
pub(crate) const OVERLOAD_VALUE: &str = "load-shed";

const WINDOW_DURATION: Duration = Duration::from_secs(60);
const MAX_STEP_INCREMENT: usize = 1024;
const MODE_OFF: u8 = 0;
const MODE_SHADOW: u8 = 1;
const MODE_ENFORCE: u8 = 2;

/// Operating mode of a [`LoadShedder`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ShedMode {
    #[default]
    Off,
    Shadow,
    Enforce,
}

impl ShedMode {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "" | "off" => Some(Self::Off),
            "shadow" => Some(Self::Shadow),
            "enforce" => Some(Self::Enforce),
            _ => None,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Shadow => "shadow",
            Self::Enforce => "enforce",
        }
    }

    fn as_u8(self) -> u8 {
        match self {
            Self::Off => MODE_OFF,
            Self::Shadow => MODE_SHADOW,
            Self::Enforce => MODE_ENFORCE,
        }
    }
}

/// Configuration for one [`LoadShedder`] instance (HTTP edge or OTLP receiver).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ShedConfig {
    pub(crate) mode: ShedMode,
    /// Smoothed CPU utilization (`0.0..=1.0`) that trips shedding. Default `0.85`.
    pub(crate) cpu_trip: f64,
    /// Smoothed CPU utilization (`0.0..=1.0`) below which shedding releases. Default `0.65`.
    pub(crate) cpu_release: f64,
    /// EWMA smoothing factor (`0.05..=1.0`). Default `0.35`.
    pub(crate) cpu_alpha: f64,
    /// Secondary saturation trip threshold (`<= 0.0` disables secondary trigger). For the HTTP edge this is queue wait
    /// in milliseconds (default `2000.0`); for the OTLP receiver it is queue occupancy ratio `0.0..=1.0` (default `0.80`).
    pub(crate) secondary_trip: f64,
    /// Secondary saturation release threshold (must be `< secondary_trip` when secondary trigger is enabled).
    pub(crate) secondary_release: f64,
    /// Seconds between exponential shed-set widening steps while pressure remains above trip. Default `7`.
    pub(crate) step_seconds: u64,
    /// `Retry-After` seconds sent on a shed 503 response. Default `5`.
    pub(crate) retry_after: u64,
    /// Upper bound on distinct tracked actors; past this, unseen actors fail open.
    pub(crate) max_tracked: usize,
}

impl ShedConfig {
    /// Defaults for the HTTP edge (`<web-protection><load-shedding>`).
    pub(crate) fn edge_default() -> Self {
        Self {
            mode: ShedMode::Off,
            cpu_trip: 0.85,
            cpu_release: 0.65,
            cpu_alpha: 0.35,
            secondary_trip: 2000.0,
            secondary_release: 500.0,
            step_seconds: 7,
            retry_after: 5,
            max_tracked: 100_000,
        }
    }

    /// Defaults for the OTLP telemetry receiver (`<telemetry><receiver shed-*>`).
    #[cfg(feature = "telemetry")]
    pub(crate) fn receiver_default() -> Self {
        Self {
            mode: ShedMode::Off,
            cpu_trip: 0.85,
            cpu_release: 0.65,
            cpu_alpha: 0.35,
            secondary_trip: 0.80,
            secondary_release: 0.50,
            step_seconds: 7,
            retry_after: 5,
            max_tracked: 4_096,
        }
    }

    /// Clamp thresholds so invariants (`release < trip`, positive step/retry/tracked) always hold.
    pub(crate) fn normalized(mut self) -> Self {
        self.cpu_trip = if self.cpu_trip.is_finite() {
            self.cpu_trip.clamp(0.10, 1.0)
        } else {
            0.85
        };
        self.cpu_release = if self.cpu_release.is_finite() {
            self.cpu_release.clamp(0.0, (self.cpu_trip - 0.05).max(0.0))
        } else {
            (self.cpu_trip - 0.20).max(0.0)
        };
        self.cpu_alpha = if self.cpu_alpha.is_finite() {
            self.cpu_alpha.clamp(0.05, 1.0)
        } else {
            0.35
        };
        if !self.secondary_trip.is_finite() || self.secondary_trip <= 0.0 {
            self.secondary_trip = 0.0;
            self.secondary_release = 0.0;
        } else if !self.secondary_release.is_finite() || self.secondary_release < 0.0 {
            self.secondary_release = 0.0;
        } else if self.secondary_release >= self.secondary_trip {
            self.secondary_release = self.secondary_trip * 0.5;
        }
        self.step_seconds = self.step_seconds.max(1);
        self.retry_after = self.retry_after.max(1);
        self.max_tracked = self.max_tracked.max(1);
        self
    }
}

/// Decision for one incoming request.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Decision {
    /// Request passes normally.
    Allow,
    /// `ShedMode::Shadow`: actor is in the shed set, counted and tagged on spans without refusing.
    ShadowShed { cpu_ewma: f64, secondary: f64 },
    /// `ShedMode::Enforce`: refuse with 503 + `Retry-After` + `X-Moqui-Overload: load-shed`.
    Shed {
        retry_after: u64,
        cpu_ewma: f64,
        secondary: f64,
    },
}

/// Snapshot of counters and gauges for `/metrics`, Prometheus, OTel gauges, and Web Protection status.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ShedSnapshot {
    pub(crate) mode: ShedMode,
    pub(crate) shed_requests: u64,
    pub(crate) shed_bytes: u64,
    pub(crate) shadow_shed_requests: u64,
    pub(crate) shadow_shed_bytes: u64,
    pub(crate) active_actors: u64,
    pub(crate) tracked_actors: u64,
    pub(crate) cpu_ewma: f64,
    pub(crate) secondary_ewma: f64,
}

#[derive(Clone, Copy, Debug, Default)]
struct Bucket {
    requests: u64,
    bytes: u64,
}

#[derive(Clone, Copy, Debug, Default)]
struct ActorTraffic {
    current: Bucket,
    previous: Bucket,
}

struct Inner<K> {
    config: ShedConfig,
    actors: HashMap<K, ActorTraffic>,
    shed_set: HashSet<K>,
    window_started: Instant,
    target_count: usize,
    step_size: usize,
    last_step: Option<Instant>,
    cpu_ewma: Option<f64>,
    secondary_ewma: Option<f64>,
    secondary_sum: f64,
    secondary_samples: u64,
}

/// Targeted adaptive load shedder parameterized by actor key (`IpAddr` at the HTTP edge, `IngestKey` id at the OTLP
/// receiver).
pub(crate) struct LoadShedder<K: Eq + Hash + Clone> {
    name: &'static str,
    mode: AtomicU8,
    inner: Mutex<Inner<K>>,
    shed_requests: AtomicU64,
    shed_bytes: AtomicU64,
    shadow_shed_requests: AtomicU64,
    shadow_shed_bytes: AtomicU64,
    active_actors: AtomicU64,
    tracked_actors: AtomicU64,
    cpu_ewma_bits: AtomicU64,
    secondary_ewma_bits: AtomicU64,
}

impl<K: Eq + Hash + Clone> LoadShedder<K> {
    pub(crate) fn new(name: &'static str, config: ShedConfig) -> Self {
        Self::with_start(name, config, Instant::now())
    }

    pub(crate) fn with_start(name: &'static str, config: ShedConfig, now: Instant) -> Self {
        let config = config.normalized();
        let mode = config.mode.as_u8();
        Self {
            name,
            mode: AtomicU8::new(mode),
            inner: Mutex::new(Inner {
                config,
                actors: HashMap::new(),
                shed_set: HashSet::new(),
                window_started: now,
                target_count: 0,
                step_size: 1,
                last_step: None,
                cpu_ewma: None,
                secondary_ewma: None,
                secondary_sum: 0.0,
                secondary_samples: 0,
            }),
            shed_requests: AtomicU64::new(0),
            shed_bytes: AtomicU64::new(0),
            shadow_shed_requests: AtomicU64::new(0),
            shadow_shed_bytes: AtomicU64::new(0),
            active_actors: AtomicU64::new(0),
            tracked_actors: AtomicU64::new(0),
            cpu_ewma_bits: AtomicU64::new(0.0_f64.to_bits()),
            secondary_ewma_bits: AtomicU64::new(0.0_f64.to_bits()),
        }
    }

    /// Current operating mode (lock-free).
    pub(crate) fn mode(&self) -> ShedMode {
        match self.mode.load(Ordering::Acquire) {
            MODE_SHADOW => ShedMode::Shadow,
            MODE_ENFORCE => ShedMode::Enforce,
            _ => ShedMode::Off,
        }
    }

    /// Replace configuration in place (for live conf reload). Turning mode `Off` clears the active shed set.
    pub(crate) fn replace_config(&self, config: ShedConfig) {
        let config = config.normalized();
        let mode = config.mode;
        let mut inner = lock(&self.inner);
        inner.config = config;
        if mode == ShedMode::Off {
            inner.shed_set.clear();
            inner.target_count = 0;
            inner.step_size = 1;
            inner.last_step = None;
            self.active_actors.store(0, Ordering::Relaxed);
        }
        self.mode.store(mode.as_u8(), Ordering::Release);
    }

    /// Record a request of `bytes` for `actor` and return whether it should be shed.
    pub(crate) fn check(&self, actor: &K, bytes: u64) -> Decision {
        let mode = self.mode();
        if mode == ShedMode::Off {
            return Decision::Allow;
        }
        let mut inner = lock(&self.inner);
        if let Some(entry) = inner.actors.get_mut(actor) {
            entry.current.requests = entry.current.requests.saturating_add(1);
            entry.current.bytes = entry.current.bytes.saturating_add(bytes);
        } else if inner.actors.len() < inner.config.max_tracked {
            inner.actors.insert(
                actor.clone(),
                ActorTraffic {
                    current: Bucket { requests: 1, bytes },
                    previous: Bucket::default(),
                },
            );
            self.tracked_actors.store(inner.actors.len() as u64, Ordering::Relaxed);
        }
        if !inner.shed_set.contains(actor) {
            return Decision::Allow;
        }
        let cpu_ewma = inner.cpu_ewma.unwrap_or(0.0);
        let secondary = inner.secondary_ewma.unwrap_or(0.0);
        let retry_after = inner.config.retry_after;
        drop(inner);
        match mode {
            ShedMode::Enforce => {
                self.shed_requests.fetch_add(1, Ordering::Relaxed);
                self.shed_bytes.fetch_add(bytes, Ordering::Relaxed);
                Decision::Shed {
                    retry_after,
                    cpu_ewma,
                    secondary,
                }
            }
            ShedMode::Shadow => {
                self.shadow_shed_requests.fetch_add(1, Ordering::Relaxed);
                self.shadow_shed_bytes.fetch_add(bytes, Ordering::Relaxed);
                Decision::ShadowShed { cpu_ewma, secondary }
            }
            ShedMode::Off => Decision::Allow,
        }
    }

    /// Fast pre-auth / pre-permit check for an actor already known to be in the active shed set. Returns `Some` only
    /// when `Enforce` mode would refuse this actor immediately (recording the attempted request and bytes so the
    /// offender stays counted while shed); returns `None` otherwise so normal authentication proceeds.
    #[cfg(feature = "telemetry")]
    pub(crate) fn pre_check_shed(&self, actor: &K, bytes: u64) -> Option<Decision> {
        if self.mode() != ShedMode::Enforce || self.active_actors.load(Ordering::Relaxed) == 0 {
            return None;
        }
        let mut inner = lock(&self.inner);
        if !inner.shed_set.contains(actor) {
            return None;
        }
        if let Some(entry) = inner.actors.get_mut(actor) {
            entry.current.requests = entry.current.requests.saturating_add(1);
            entry.current.bytes = entry.current.bytes.saturating_add(bytes);
        }
        let retry_after = inner.config.retry_after;
        let cpu_ewma = inner.cpu_ewma.unwrap_or(0.0);
        let secondary = inner.secondary_ewma.unwrap_or(0.0);
        drop(inner);
        self.shed_requests.fetch_add(1, Ordering::Relaxed);
        self.shed_bytes.fetch_add(bytes, Ordering::Relaxed);
        Some(Decision::Shed {
            retry_after,
            cpu_ewma,
            secondary,
        })
    }

    /// Add additional observed payload bytes (such as decompressed OTLP body bytes) for an already-counted request.
    #[cfg(feature = "telemetry")]
    pub(crate) fn record_bytes(&self, actor: &K, extra_bytes: u64) {
        if extra_bytes == 0 || self.mode() == ShedMode::Off {
            return;
        }
        let mut inner = lock(&self.inner);
        if let Some(entry) = inner.actors.get_mut(actor) {
            entry.current.bytes = entry.current.bytes.saturating_add(extra_bytes);
        }
    }

    /// Record a secondary pressure sample (e.g., request queue wait in milliseconds) to fold into the next tick.
    pub(crate) fn observe_secondary(&self, value: f64) {
        if !value.is_finite() || value < 0.0 || self.mode() == ShedMode::Off {
            return;
        }
        let mut inner = lock(&self.inner);
        inner.secondary_sum += value;
        inner.secondary_samples = inner.secondary_samples.saturating_add(1);
    }

    /// Advance the shedder by one sample tick (`~1s`): update CPU and secondary EWMAs, rotate minute buckets every 60s,
    /// and apply the hysteresis + exponential step-widening state machine.
    pub(crate) fn tick(&self, now: Instant, cpu_sample: Option<f64>, secondary_override: Option<f64>) {
        let mut inner = lock(&self.inner);
        let alpha = inner.config.cpu_alpha;
        if let Some(sample) = cpu_sample.filter(|value| value.is_finite()) {
            let clamped = sample.clamp(0.0, 1.0);
            let next = match inner.cpu_ewma {
                Some(prev) => alpha * clamped + (1.0 - alpha) * prev,
                None => clamped,
            };
            inner.cpu_ewma = Some(next);
            self.cpu_ewma_bits.store(next.to_bits(), Ordering::Relaxed);
        }

        let secondary_sample = match secondary_override {
            Some(value) if value.is_finite() => {
                inner.secondary_sum = 0.0;
                inner.secondary_samples = 0;
                Some(value.max(0.0))
            }
            _ if inner.secondary_samples > 0 => {
                let avg = inner.secondary_sum / inner.secondary_samples as f64;
                inner.secondary_sum = 0.0;
                inner.secondary_samples = 0;
                Some(avg)
            }
            // No new samples in this tick: decay secondary pressure toward 0 so shedding can release cleanly.
            _ => inner.secondary_ewma.map(|_| 0.0),
        };
        if let Some(sample) = secondary_sample {
            let next = match inner.secondary_ewma {
                Some(prev) => alpha * sample + (1.0 - alpha) * prev,
                None => sample,
            };
            inner.secondary_ewma = Some(next);
            self.secondary_ewma_bits.store(next.to_bits(), Ordering::Relaxed);
        }

        if inner.config.mode == ShedMode::Off {
            return;
        }

        if now.saturating_duration_since(inner.window_started) >= WINDOW_DURATION {
            rotate_buckets(&mut inner, now);
            self.tracked_actors.store(inner.actors.len() as u64, Ordering::Relaxed);
        }

        let cpu = inner.cpu_ewma.unwrap_or(0.0);
        let secondary = inner.secondary_ewma.unwrap_or(0.0);
        let secondary_on = inner.config.secondary_trip > 0.0;
        let tripped = cpu >= inner.config.cpu_trip || (secondary_on && secondary >= inner.config.secondary_trip);
        let released = cpu < inner.config.cpu_release && (!secondary_on || secondary < inner.config.secondary_release);

        if released {
            if !inner.shed_set.is_empty() {
                tracing::info!(
                    shedder = self.name,
                    mode = inner.config.mode.as_str(),
                    cpu_ewma = format_args!("{:.2}", cpu),
                    secondary_ewma = format_args!("{:.2}", secondary),
                    released = inner.shed_set.len(),
                    "load shedding released"
                );
            }
            inner.shed_set.clear();
            inner.target_count = 0;
            inner.step_size = 1;
            inner.last_step = None;
            self.active_actors.store(0, Ordering::Relaxed);
            return;
        }

        if tripped {
            let step = Duration::from_secs(inner.config.step_seconds);
            if inner.target_count == 0 {
                inner.target_count = 1;
                inner.step_size = 1;
                inner.last_step = Some(now);
                inner.shed_set = select_targets(&inner.actors, inner.target_count);
                tracing::warn!(
                    shedder = self.name,
                    mode = inner.config.mode.as_str(),
                    cpu_ewma = format_args!("{:.2}", cpu),
                    secondary_ewma = format_args!("{:.2}", secondary),
                    actors = inner.shed_set.len(),
                    "load shedding tripped"
                );
            } else if inner
                .last_step
                .is_none_or(|last| now.saturating_duration_since(last) >= step)
            {
                inner.target_count = inner.target_count.saturating_add(inner.step_size);
                inner.step_size = inner.step_size.saturating_mul(2).min(MAX_STEP_INCREMENT);
                inner.last_step = Some(now);
                inner.shed_set = select_targets(&inner.actors, inner.target_count);
                tracing::warn!(
                    shedder = self.name,
                    mode = inner.config.mode.as_str(),
                    cpu_ewma = format_args!("{:.2}", cpu),
                    secondary_ewma = format_args!("{:.2}", secondary),
                    target = inner.target_count,
                    actors = inner.shed_set.len(),
                    "load shedding widened"
                );
            } else if inner.shed_set.len() < inner.target_count {
                // New traffic arrived after tripping while idle: fill up to current target_count.
                inner.shed_set = select_targets(&inner.actors, inner.target_count);
            }
            self.active_actors.store(inner.shed_set.len() as u64, Ordering::Relaxed);
        }
        // Deadband (`release <= pressure < trip`): hold the current shed set without adding anyone new.
    }

    /// Snapshot of counters and gauges (lock-free).
    pub(crate) fn snapshot(&self) -> ShedSnapshot {
        ShedSnapshot {
            mode: self.mode(),
            shed_requests: self.shed_requests.load(Ordering::Relaxed),
            shed_bytes: self.shed_bytes.load(Ordering::Relaxed),
            shadow_shed_requests: self.shadow_shed_requests.load(Ordering::Relaxed),
            shadow_shed_bytes: self.shadow_shed_bytes.load(Ordering::Relaxed),
            active_actors: self.active_actors.load(Ordering::Relaxed),
            tracked_actors: self.tracked_actors.load(Ordering::Relaxed),
            cpu_ewma: f64::from_bits(self.cpu_ewma_bits.load(Ordering::Relaxed)),
            secondary_ewma: f64::from_bits(self.secondary_ewma_bits.load(Ordering::Relaxed)),
        }
    }
}

/// Rotate the 60-second actor buckets. Actors currently in the shed set keep their prior-minute baseline frozen so a
/// sustained multi-minute surge does not drop out of the growth ranking on minute 2.
fn rotate_buckets<K: Eq + Hash>(inner: &mut Inner<K>, now: Instant) {
    inner.window_started = now;
    let shed = &inner.shed_set;
    inner.actors.retain(|key, traffic| {
        if !shed.contains(key) {
            traffic.previous = traffic.current;
        }
        traffic.current = Bucket::default();
        shed.contains(key) || traffic.previous.requests > 0 || traffic.previous.bytes > 0
    });
}

/// Pick up to `target_count` actors to shed:
/// 1. Actors whose raw requests or bytes grew over their previous minute, ranked by the larger of their share of total
///    current requests and total current bytes (`max(req_growth / total_reqs, byte_growth / total_bytes)`). All of the
///    traffic of an actor with none in the previous minute is growth, so a new one ranks by its size among those that
///    grew (on a cold start, every actor does).
/// 2. Fallback to the biggest current senders by the same combined impact when fewer than `target_count` grew.
fn select_targets<K: Eq + Hash + Clone>(actors: &HashMap<K, ActorTraffic>, target_count: usize) -> HashSet<K> {
    if target_count == 0 || actors.is_empty() {
        return HashSet::new();
    }
    // the bytes are as each request declared them
    let total = |of: fn(&Bucket) -> u64| {
        let counts = actors.values().map(|traffic| of(&traffic.current));
        counts.fold(0, u64::saturating_add)
    };
    let (total_reqs, total_bytes) = (total(|bucket| bucket.requests), total(|bucket| bucket.bytes));
    let req_denom = total_reqs.max(1) as f64;
    let byte_denom = total_bytes.max(1) as f64;

    let mut growers: Vec<(&K, f64, u64, u64)> = Vec::new();
    let mut steady: Vec<(&K, f64, u64, u64)> = Vec::new();
    for (key, traffic) in actors {
        if traffic.current.requests == 0 && traffic.current.bytes == 0 {
            continue;
        }
        let req_growth = traffic.current.requests.saturating_sub(traffic.previous.requests);
        let byte_growth = traffic.current.bytes.saturating_sub(traffic.previous.bytes);
        if req_growth > 0 || byte_growth > 0 {
            let req_impact = req_growth as f64 / req_denom;
            let byte_impact = if total_bytes > 0 {
                byte_growth as f64 / byte_denom
            } else {
                0.0
            };
            growers.push((key, req_impact.max(byte_impact), req_growth, byte_growth));
        } else {
            let req_share = traffic.current.requests as f64 / req_denom;
            let byte_share = if total_bytes > 0 {
                traffic.current.bytes as f64 / byte_denom
            } else {
                0.0
            };
            steady.push((
                key,
                req_share.max(byte_share),
                traffic.current.requests,
                traffic.current.bytes,
            ));
        }
    }
    let rank = |left: &(&K, f64, u64, u64), right: &(&K, f64, u64, u64)| {
        right
            .1
            .total_cmp(&left.1)
            .then_with(|| right.3.cmp(&left.3))
            .then_with(|| right.2.cmp(&left.2))
    };
    growers.sort_by(rank);
    steady.sort_by(rank);

    let mut selected = HashSet::with_capacity(target_count.min(actors.len()));
    for (key, _, _, _) in growers.into_iter().chain(steady) {
        if selected.len() >= target_count {
            break;
        }
        selected.insert(key.clone());
    }
    selected
}

/// Samples host or cgroup v2 CPU utilization in `0.0..=1.0` without external dependencies. Linux only: elsewhere it
/// reads nothing, and only the secondary signal (queue wait or occupancy) trips a shedder.
#[derive(Default)]
pub(crate) struct CpuSampler {
    #[cfg(target_os = "linux")]
    last_cgroup: Option<(Instant, u64)>,
    #[cfg(target_os = "linux")]
    last_proc: Option<(u64, u64)>,
}

impl CpuSampler {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Forget the last reading, so the next [`Self::sample`] primes again (after a time with no shedder on).
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    /// Take one utilization reading (`0.0..=1.0`), returning `None` on the priming call or off Linux.
    pub(crate) fn sample(&mut self) -> Option<f64> {
        #[cfg(target_os = "linux")]
        {
            if let Some(usage) = self.sample_cgroup_v2() {
                return Some(usage);
            }
            self.sample_proc_stat()
        }
        #[cfg(not(target_os = "linux"))]
        {
            None
        }
    }

    #[cfg(target_os = "linux")]
    fn sample_cgroup_v2(&mut self) -> Option<f64> {
        let stat = std::fs::read_to_string("/sys/fs/cgroup/cpu.stat").ok()?;
        let usage_usec = parse_cgroup_usage_usec(&stat)?;
        let cores = std::fs::read_to_string("/sys/fs/cgroup/cpu.max")
            .ok()
            .and_then(|text| parse_cgroup_cpu_max(&text))
            .unwrap_or_else(|| std::thread::available_parallelism().map_or(1.0, |n| n.get() as f64));
        let now = Instant::now();
        let previous = self.last_cgroup.replace((now, usage_usec))?;
        let elapsed_usec = now.saturating_duration_since(previous.0).as_micros() as f64;
        if elapsed_usec <= 0.0 || cores <= 0.0 {
            return None;
        }
        let delta_usec = usage_usec.saturating_sub(previous.1) as f64;
        Some((delta_usec / (elapsed_usec * cores)).clamp(0.0, 1.0))
    }

    #[cfg(target_os = "linux")]
    fn sample_proc_stat(&mut self) -> Option<f64> {
        let stat = std::fs::read_to_string("/proc/stat").ok()?;
        let (active, total) = parse_proc_stat_cpu(&stat)?;
        let previous = self.last_proc.replace((active, total))?;
        let total_delta = total.saturating_sub(previous.1);
        if total_delta == 0 {
            return None;
        }
        let active_delta = active.saturating_sub(previous.0);
        Some((active_delta as f64 / total_delta as f64).clamp(0.0, 1.0))
    }
}

/// Parse `usage_usec <n>` from Linux cgroup v2 `cpu.stat`.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn parse_cgroup_usage_usec(text: &str) -> Option<u64> {
    text.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        (parts.next()? == "usage_usec").then(|| parts.next()?.parse().ok())?
    })
}

/// Parse `<quota> <period>` from Linux cgroup v2 `cpu.max` into effective core count (`None` for `max`).
#[cfg(any(target_os = "linux", test))]
pub(crate) fn parse_cgroup_cpu_max(text: &str) -> Option<f64> {
    let mut parts = text.split_whitespace();
    let quota: f64 = parts.next()?.parse().ok()?;
    let period: f64 = parts.next()?.parse().ok()?;
    (quota > 0.0 && period > 0.0).then_some(quota / period)
}

/// Parse the aggregate `cpu ` line of Linux `/proc/stat` into `(active_jiffies, total_jiffies)`.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn parse_proc_stat_cpu(text: &str) -> Option<(u64, u64)> {
    let line = text.lines().find(|line| line.starts_with("cpu "))?;
    let fields: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .filter_map(|field| field.parse().ok())
        .collect();
    if fields.len() < 4 {
        return None;
    }
    let idle = fields[3].saturating_add(fields.get(4).copied().unwrap_or(0));
    let total: u64 = fields.iter().copied().fold(0u64, u64::saturating_add);
    Some((total.saturating_sub(idle), total))
}

#[cfg(test)]
#[path = "shed_tests.rs"]
mod tests;
