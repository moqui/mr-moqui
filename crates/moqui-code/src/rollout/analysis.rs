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

//! Canary analysis (plan 16 §4.4). Green and blue are compared in the same window.
//!
//! - Any green S0 aborts at once, with no sample floor.
//! - A rate metric aborts when green is worse by its threshold and a one-sided two-proportion z-test gives p < 0.05.
//! - A ratio metric (p99 latency, token cost per run) aborts when green is worse by its threshold.
//! - A comparison below its sample floor holds the step. It never passes it.

/// The most metrics one analysis may use.
pub const MAX_METRICS: usize = 12;
/// The one-sided z critical value for p < 0.05.
pub const Z_CRIT: f64 = 1.644_853_626_951_472_2;
/// Completed requests per targeted route class per color (§4.3).
pub const ROUTE_FLOOR: u64 = 1_000;
/// Qualifying outcomes per color for the cost comparison (§4.3).
pub const COST_FLOOR: u64 = 30;

/// The metrics of the §4.4 table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Metric {
    Http5xx,
    ApiP99,
    RunSuccess,
    LandingRevert,
    RunnerCrash,
    TokenCost,
}

impl Metric {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Http5xx => "http.5xx",
            Self::ApiP99 => "api.p99",
            Self::RunSuccess => "run.success",
            Self::LandingRevert => "landing.revert",
            Self::RunnerCrash => "runner.crash",
            Self::TokenCost => "token.cost",
        }
    }
}

/// Events out of a total, for one color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rate {
    pub events: u64,
    pub total: u64,
}

impl Rate {
    #[must_use]
    pub const fn new(events: u64, total: u64) -> Self {
        Self { events, total }
    }

    #[allow(clippy::cast_precision_loss)]
    fn p(self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            self.events as f64 / self.total as f64
        }
    }
}

/// One observation pair.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Observation {
    /// Bad events (5xx, revert, crash) or good events (run success), by color.
    Rate { blue: Rate, green: Rate, floor: u64 },
    /// A value where more is worse, with the sample count of each color.
    Ratio {
        blue: f64,
        green: f64,
        blue_n: u64,
        green_n: u64,
        floor: u64,
    },
}

/// One row of the analysis: it becomes an `AgentRolloutCheck`.
#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    pub metric: Metric,
    pub blue: f64,
    pub green: f64,
    /// The smaller sample of the two colors.
    pub sample: u64,
    pub outcome: Outcome,
}

/// The outcome of one comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Pass,
    /// Too few observations in one color.
    Insufficient,
    Fail,
}

/// The step verdict.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Pass,
    /// A required comparison lacks support. The step waits until its deadline.
    Hold,
    /// Abort now. The text names the metric, or `s0`.
    Abort(&'static str),
}

/// The one-sided pooled z statistic for "green rate is above blue rate".
#[must_use]
#[allow(clippy::cast_precision_loss)]
pub fn z_above(blue: Rate, green: Rate) -> f64 {
    if blue.total == 0 || green.total == 0 {
        return 0.0;
    }
    let pooled = (blue.events + green.events) as f64 / (blue.total + green.total) as f64;
    let se = (pooled * (1.0 - pooled) * (1.0 / blue.total as f64 + 1.0 / green.total as f64)).sqrt();
    if se == 0.0 {
        return 0.0;
    }
    (green.p() - blue.p()) / se
}

/// Compare one metric.
#[must_use]
pub fn compare(metric: Metric, observation: Observation) -> Check {
    match observation {
        Observation::Rate { blue, green, floor } => {
            let sample = blue.total.min(green.total);
            // run success is good events: green is worse when its rate is below blue
            let (worse_by, z) = if metric == Metric::RunSuccess {
                (blue.p() - green.p(), z_above(green, blue))
            } else {
                (green.p() - blue.p(), z_above(blue, green))
            };
            let threshold_met = match metric {
                Metric::Http5xx => worse_by > 0.005,
                Metric::RunSuccess => worse_by > 0.03,
                Metric::LandingRevert => worse_by > 0.01,
                Metric::RunnerCrash => green.p() > 2.0 * blue.p() && green.events > 0,
                Metric::ApiP99 | Metric::TokenCost => false,
            };
            let outcome = if sample < floor {
                Outcome::Insufficient
            } else if threshold_met && z > Z_CRIT {
                Outcome::Fail
            } else {
                Outcome::Pass
            };
            Check {
                metric,
                blue: blue.p(),
                green: green.p(),
                sample,
                outcome,
            }
        }
        Observation::Ratio {
            blue,
            green,
            blue_n,
            green_n,
            floor,
        } => {
            let sample = blue_n.min(green_n);
            let limit = match metric {
                Metric::ApiP99 => 1.25,
                Metric::TokenCost => 1.15,
                _ => f64::INFINITY,
            };
            let outcome = if sample < floor {
                Outcome::Insufficient
            } else if green > blue * limit {
                Outcome::Fail
            } else {
                Outcome::Pass
            };
            Check {
                metric,
                blue,
                green,
                sample,
                outcome,
            }
        }
    }
}

/// Analyze one step. `green_s0` is the count of S0 events on green in the window.
///
/// # Errors
///
/// More than [`MAX_METRICS`] observations.
pub fn analyze(green_s0: u64, observations: &[(Metric, Observation)]) -> Result<(Verdict, Vec<Check>), String> {
    if observations.len() > MAX_METRICS {
        return Err(format!("{} metrics; the limit is {MAX_METRICS}", observations.len()));
    }
    let checks: Vec<Check> = observations.iter().map(|(m, o)| compare(*m, *o)).collect();
    let verdict = if green_s0 > 0 {
        Verdict::Abort("s0")
    } else if let Some(fail) = checks.iter().find(|c| c.outcome == Outcome::Fail) {
        Verdict::Abort(fail.metric.as_str())
    } else if checks.iter().any(|c| c.outcome == Outcome::Insufficient) {
        Verdict::Hold
    } else {
        Verdict::Pass
    };
    Ok((verdict, checks))
}
