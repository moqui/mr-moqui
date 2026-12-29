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

use super::*;
use crate::licenses::diagnostics_of;

/// A line of `cargo deny --format json check advisories`: the diagnostic with the advisory's own fields, as cargo-deny
/// 0.22 writes them (src/diag/grapher.rs, src/advisories/model.rs `Metadata::to_json`).
fn finding(code: &str, date: &str, cvss: Option<&str>) -> Diagnostic {
    described(code, date, cvss, "A flaw.")
}

/// [`finding`] whose advisory says `description`.
fn described(code: &str, date: &str, cvss: Option<&str>, description: &str) -> Diagnostic {
    let line = serde_json::json!({"type": "diagnostic", "fields": {
        "code": code, "severity": "error", "message": "a title",
        "labels": [{"span": "demo 1.2.3 registry+https://github.com/rust-lang/crates.io-index"}],
        "advisory": {"id": "RUSTSEC-2026-0001", "package": "demo", "title": "a title",
            "description": description, "date": date, "cvss": cvss,
            "informational": null, "withdrawn": null},
    }});
    diagnostics_of(&line.to_string()).remove(0)
}

const CRITICAL: &str = "CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H";
const HIGH: &str = "CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:N/I:N/A:H";
const MEDIUM: &str = "CVSS:3.1/AV:N/AC:L/PR:N/UI:R/S:C/C:L/I:L/A:N";

#[test]
fn a_cvss_3_vector_has_its_base_score() {
    for (vector, score) in [
        (CRITICAL, 9.8),
        ("CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:C/C:H/I:H/A:H", 10.0),
        (HIGH, 7.5),
        ("CVSS:3.0/AV:L/AC:L/PR:L/UI:N/S:U/C:H/I:H/A:H", 7.8),
        (MEDIUM, 6.1),
        ("CVSS:3.1/AV:N/AC:H/PR:N/UI:N/S:U/C:H/I:N/A:N", 5.9),
        ("CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:N/I:N/A:N", 0.0),
    ] {
        assert_eq!(cvss3_score(vector), Some(score), "{vector}");
    }
    assert_eq!(
        cvss3_score("CVSS:4.0/AV:N/AC:L/AT:N/PR:N/UI:N/VC:H/VI:H/VA:H/SC:N/SI:N/SA:N"),
        None
    );
    assert_eq!(cvss3_score("CVSS:3.1/AV:N"), None);
}

/// An advisory is past its goal the day after it and not on it: 14 days for a critical one, 30 for a high one and for
/// one with no score. One with no date is past it (ASVS 15.2.1).
#[test]
fn an_advisory_past_its_patching_goal_fails_the_check() {
    let published = "2026-12-01";
    for (cvss, last_day) in [
        (Some(CRITICAL), "2026-12-15"),
        (Some(HIGH), "2026-12-31"),
        (None, "2026-12-31"),
    ] {
        let found = finding("vulnerability", published, cvss);
        let last: Date = last_day.parse().unwrap();
        let on_time = goal("the workspace", &found, last, false);
        assert!(!on_time.failed, "{}", on_time.line);
        assert!(on_time.line.ends_with(&format!("goal {last_day}")), "{}", on_time.line);
        let past = goal("the workspace", &found, last.tomorrow().unwrap(), false);
        assert!(past.failed && past.line.contains("PAST ITS GOAL"), "{}", past.line);
    }
    assert!(
        goal(
            "x",
            &finding("vulnerability", "", Some(CRITICAL)),
            "2026-12-02".parse().unwrap(),
            false
        )
        .failed
    );
}

/// About half of the advisories have no CVSS 3 score. Such a one is listed as one to look at, with a high one's goal,
/// unless the advisory says how severe it is: in a CVSS 4 vector of the worst kind, or in words.
#[test]
fn an_advisory_with_no_score_is_high_unless_it_says_otherwise() {
    let v4 = |harm: &str| format!("CVSS:4.0/AV:N/AC:L/AT:N/PR:N/UI:N/VC:{harm}/VI:{harm}/VA:{harm}/SC:N/SI:N/SA:N");
    for (cvss, description, severity) in [
        (None, "A crafted input overflows a buffer.", Severity::Unscored),
        (
            None,
            "The practical severity of this depends on the caller.",
            Severity::Unscored,
        ),
        (Some(v4("L")), "A flaw.", Severity::Unscored),
        (Some(v4("H")), "A flaw.", Severity::Critical),
        (None, "This is a critical severity security bug.", Severity::Critical),
        (None, "Severity: High", Severity::High),
        (
            None,
            "It is considered low-severity as it needs a local user.",
            Severity::Other,
        ),
        // a score that is there decides
        (Some(HIGH.to_string()), "a low severity flaw", Severity::High),
    ] {
        let found = described("vulnerability", "2026-12-01", cvss.as_deref(), description);
        assert_eq!(Severity::of(&found), severity, "{cvss:?} {description}");
    }
    let unread = goal(
        "the workspace",
        &finding("vulnerability", "2026-12-01", None),
        "2026-12-02".parse().unwrap(),
        false,
    );
    assert!(
        unread.line.contains("(no score, look at it), goal 2026-12-31"),
        "{}",
        unread.line
    );
}

/// A lower score, or a crate that is unmaintained or yanked, has no day of its own: it fails a release's check only.
#[test]
fn the_goal_for_everything_else_is_the_next_release() {
    let today: Date = "2027-12-01".parse().unwrap();
    for found in [
        finding("vulnerability", "2026-12-01", Some(MEDIUM)),
        finding("unmaintained", "2026-12-01", None),
        finding("yanked", "2026-12-01", None),
    ] {
        let nightly = goal("the workspace", &found, today, false);
        assert!(!nightly.failed, "{}", nightly.line);
        assert!(nightly.line.contains("by the next release"), "{}", nightly.line);
        assert!(goal("the workspace", &found, today, true).failed);
    }
}
