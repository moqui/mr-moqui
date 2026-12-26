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

//! The security advisories of the Rust crates against the project's patching goals (`moqui-release advisories`,
//! `./moq advisories`): what `cargo deny check advisories` finds for the workspace and the apps, each vulnerability with
//! its severity and the day that is its goal. The goals are what a volunteer project aims for, not commitments. The
//! check fails, to remind the maintainers, on one past its goal, and with `--release` on everything found, since the goal
//! of what has no day of its own is the next release. CI runs it every night in a job of its own, not on a push (ci.xml).
//!
//! The crates of git forks, which cargo deny does not see, and the programs the packages carry (Postgres, OpenSearch, the
//! browser engines, the GPL helper's FFmpeg) are [`programs`]'s. `./moq audit-js` has the JavaScript libraries. pgvector and
//! the GPL helper's codecs are in no check.

use std::path::PathBuf;

use jiff::civil::Date;
use jiff::ToSpan as _;

use crate::licenses::{self, Diagnostic};
use crate::programs;

/// The goals: days from an advisory's publication to its fix.
const CRITICAL_DAYS: i64 = 14;
const HIGH_DAYS: i64 = 30;

/// What `advisories` is asked for.
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub root: PathBuf,
    /// The apps outside the workspace, and the GPL helper: each directory and target.
    pub apps: Vec<(String, String)>,
    /// A release is being made: everything found fails.
    pub release: bool,
    /// The build scripts that pin an FFmpeg, from the root.
    pub pins: Vec<String>,
}

/// How soon the goal is to fix a finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Critical,
    High,
    /// A vulnerability whose advisory gives no severity, as about half of RustSec's: a high one's goal, and somebody
    /// has to read it.
    Unscored,
    /// A lower score, or a finding that is no vulnerability (unmaintained, unsound, yanked): the next release.
    Other,
}

impl Severity {
    /// The severity of what cargo deny found.
    pub fn of(found: &Diagnostic) -> Self {
        if found.code != "vulnerability" {
            return Self::Other;
        }
        match found.cvss.as_deref().and_then(cvss3_score) {
            None => Self::stated(found),
            Some(score) if score >= 9.0 => Self::Critical,
            Some(score) if score >= 7.0 => Self::High,
            Some(_) => Self::Other,
        }
    }

    /// What an advisory with no CVSS 3 score says of itself: a CVSS 4 vector of the worst kind, or the words "critical
    /// severity", "low severity" and the like in its text. Anything else says nothing.
    fn stated(found: &Diagnostic) -> Self {
        let worst = ["AV:N", "AC:L", "AT:N", "PR:N", "UI:N", "VC:H", "VI:H", "VA:H"];
        if found.cvss.as_deref().is_some_and(|vector| {
            vector.starts_with("CVSS:4.") && worst.iter().all(|m| vector.split('/').any(|p| p == *m))
        }) {
            return Self::Critical;
        }
        let text = found.description.to_lowercase().replace('-', " ");
        let says =
            |level: &str| text.contains(&format!("{level} severity")) || text.contains(&format!("severity: {level}"));
        if says("critical") {
            Self::Critical
        } else if says("high") {
            Self::High
        } else if ["medium", "moderate", "low"].into_iter().any(says) {
            Self::Other
        } else {
            Self::Unscored
        }
    }

    fn days(self) -> Option<i64> {
        match self {
            Self::Critical => Some(CRITICAL_DAYS),
            Self::High | Self::Unscored => Some(HIGH_DAYS),
            Self::Other => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Critical => "critical",
            Self::High => "high",
            Self::Unscored => "no score, look at it",
            Self::Other => "by the next release",
        }
    }
}

/// A finding against its goal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Goal {
    pub line: String,
    pub failed: bool,
}

/// `found`, seen in `place`, on `today`. A vulnerability whose advisory has no readable date is past its goal: nothing says
/// it is not.
pub fn goal(place: &str, found: &Diagnostic, today: Date, release: bool) -> Goal {
    let severity = Severity::of(found);
    let mut line = format!(
        "{} {} in {place}: {} ({})",
        found.advisory.as_deref().unwrap_or(match found.code.as_str() {
            "vulnerability" => "fixes",
            code => code,
        }),
        found.subject,
        found.message,
        severity.label()
    );
    let mut failed = release;
    if let Some(days) = severity.days() {
        let day = found
            .date
            .as_deref()
            .and_then(|d| d.parse::<Date>().ok())
            .and_then(|d| d.checked_add(days.days()).ok());
        match day {
            Some(day) if today <= day => line.push_str(&format!(", goal {day}")),
            Some(day) => {
                line.push_str(&format!(", PAST ITS GOAL of {day}"));
                failed = true;
            }
            None => {
                line.push_str(", PAST ITS GOAL: the advisory has no date");
                failed = true;
            }
        }
    }
    Goal { line, failed }
}

/// Prints what cargo deny finds, and whether it is past its goal.
///
/// # Errors
///
/// A finding is past its goal, or with `release` there is one; or cargo deny does not run, for the workspace or an
/// app: what was not checked is not passed.
pub fn run(opts: &Options) -> Result<(), String> {
    let today = jiff::ZonedDateTime::now().date();
    let mut places = vec![("the workspace".to_string(), None, None)];
    for (dir, target) in &opts.apps {
        places.push((
            format!("{dir} ({target})"),
            Some(opts.root.join(dir).join("Cargo.toml")),
            Some(target.as_str()),
        ));
    }
    let (mut past, mut seen, mut not_run) = (0, 0, Vec::new());
    for (place, manifest, target) in &places {
        match licenses::cargo_deny(&opts.root, manifest.as_deref(), *target, &["advisories"]) {
            Err(e) => not_run.push(format!("{place}: {e}")),
            Ok(result) => {
                // a note is an advisory deny.toml ignores, with its reason there
                for found in result.errors().chain(result.warnings()) {
                    let goal = goal(place, found, today, opts.release);
                    println!("{}", goal.line);
                    seen += 1;
                    past += usize::from(goal.failed);
                }
            }
        }
    }
    let apps: Vec<String> = opts.apps.iter().map(|(dir, _)| dir.clone()).collect();
    let (found, not_asked) = programs::check(&opts.root, &apps, &opts.pins, today);
    for (place, found) in &found {
        let goal = goal(place, found, today, opts.release);
        println!("{}", goal.line);
        seen += 1;
        past += usize::from(goal.failed);
    }
    not_run.extend(not_asked);
    if opts.release {
        println!("{seen} advisories found on {today}");
    } else {
        println!("{seen} advisories found, {past} past the patching goal, on {today}");
    }
    if !not_run.is_empty() {
        return Err(format!("Not checked:\n{}", not_run.join("\n")));
    }
    match past {
        0 => Ok(()),
        _ if opts.release => Err("The patching goal for the advisories above is this release.".to_string()),
        _ => Err("Advisories are past their patching goal: see PAST ITS GOAL above.".to_string()),
    }
}

/// The base score of a CVSS 3.0 or 3.1 vector (CVSS v3.1 specification, section 7.1), or None for another vector.
fn cvss3_score(vector: &str) -> Option<f64> {
    if !vector.starts_with("CVSS:3.") {
        return None;
    }
    let metric = |name: &str| {
        vector
            .split('/')
            .find_map(|part| part.strip_prefix(name)?.strip_prefix(':'))
    };
    let changed = match metric("S")? {
        "C" => true,
        "U" => false,
        _ => return None,
    };
    let vector_weight = match metric("AV")? {
        "N" => 0.85,
        "A" => 0.62,
        "L" => 0.55,
        "P" => 0.2,
        _ => return None,
    };
    let complexity = match metric("AC")? {
        "L" => 0.77,
        "H" => 0.44,
        _ => return None,
    };
    let privileges = match (metric("PR")?, changed) {
        ("N", _) => 0.85,
        ("L", false) => 0.62,
        ("L", true) => 0.68,
        ("H", false) => 0.27,
        ("H", true) => 0.5,
        _ => return None,
    };
    let interaction = match metric("UI")? {
        "N" => 0.85,
        "R" => 0.62,
        _ => return None,
    };
    let harm = |name: &str| match metric(name)? {
        "H" => Some(0.56),
        "L" => Some(0.22),
        "N" => Some(0.0),
        _ => None,
    };
    let lost: f64 = 1.0 - (1.0 - harm("C")?) * (1.0 - harm("I")?) * (1.0 - harm("A")?);
    let impact = if changed {
        7.52 * (lost - 0.029) - 3.25 * (lost - 0.02).powi(15)
    } else {
        6.42 * lost
    };
    if impact <= 0.0 {
        return Some(0.0);
    }
    let exploitability = 8.22 * vector_weight * complexity * privileges * interaction;
    let score: f64 = if changed { 1.08 } else { 1.0 } * (impact + exploitability);
    // up to one decimal, by way of a whole number so 4.02 is not 4.1 for a float's error (appendix A)
    let whole = (score.min(10.0) * 100_000.0).round();
    Some((whole / 10_000.0).ceil() / 10.0)
}

#[cfg(test)]
#[path = "advisories_tests.rs"]
mod tests;
