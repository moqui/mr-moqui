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

use std::path::Path;

use super::*;
use crate::advisories::goal;

fn program(product: &'static str, version: &str) -> Program {
    Program {
        product,
        version: version.to_string(),
        from: "here".to_string(),
    }
}

/// An answer of `endoflife.date`, with the fields it is read for.
fn product(releases: Value) -> Value {
    json!({"schema_version": "1.2.0", "result": {"name": "x", "releases": releases}})
}

/// A pinned program is past its goal 30 days after a newer release of its line, or the end of the line; the newest of a line
/// that is kept up is not reported, whatever other lines there are (ASVS 15.2.1).
#[test]
fn a_program_behind_its_line_has_the_goal_of_a_high_advisory() {
    let postgres = product(json!([
        {"name": "19", "isEol": false, "eolFrom": "2031-11-19", "latest": {"name": "19.0", "date": "2026-11-16"}},
        {"name": "18", "isEol": false, "eolFrom": "2030-11-14", "latest": {"name": "18.7", "date": "2026-11-09"}},
        {"name": "13", "isEol": true, "eolFrom": "2025-11-13", "latest": {"name": "13.23", "date": "2025-11-13"}},
    ]));
    assert_eq!(outdated(&program("postgresql", "18.7.0"), &postgres).unwrap(), None);
    assert_eq!(outdated(&program("postgresql", "19.0"), &postgres).unwrap(), None);

    let behind = outdated(&program("postgresql", "18.6.0"), &postgres).unwrap().unwrap();
    for (today, failed) in [("2026-12-09", false), ("2026-12-10", true)] {
        let goal = goal("here", &behind, today.parse().unwrap(), false);
        assert_eq!(goal.failed, failed, "{}", goal.line);
        assert!(
            goal.line.starts_with("fixes postgresql 18.6.0 in here: 18.7 is out"),
            "{}",
            goal.line
        );
    }
    let ended = outdated(&program("postgresql", "13.23"), &postgres).unwrap().unwrap();
    assert_eq!(ended.date.as_deref(), Some("2025-11-13"));

    // 18.10 is newer than 18.9, and a line's name is a whole part: 1 is not the line of 18
    let lines = product(json!([
        {"name": "1", "isEol": true, "eolFrom": "2000-01-01", "latest": null},
        {"name": "18", "isEol": false, "eolFrom": null, "latest": {"name": "18.10", "date": "2026-12-01"}},
    ]));
    assert!(outdated(&program("postgresql", "18.9"), &lines).unwrap().is_some());
    assert_eq!(outdated(&program("postgresql", "18.10"), &lines).unwrap(), None);
    // a browser's line is its milestone, and has no newest release there
    let chrome = product(json!([
        {"name": "159", "isEol": false, "eolFrom": "2027-01-05", "latest": null},
        {"name": "156", "isEol": true, "eolFrom": "2026-11-03", "latest": null},
    ]));
    assert_eq!(outdated(&program("chrome", "159"), &chrome).unwrap(), None);
    let old = outdated(&program("chrome", "156.0.8078.96"), &chrome).unwrap().unwrap();
    assert_eq!(old.message, "line 156 gets no fixes any more");
    // what the list does not know is not passed
    assert!(outdated(&program("chrome", "200"), &chrome).is_err());
    assert!(outdated(&program("chrome", "159"), &json!({})).is_err());
}

/// CEF is behind from the first newer stable build of its line, and its line has ended when Chromium makes no release of it
/// on either channel, whatever the milestones after it.
#[test]
fn a_cef_build_is_judged_by_its_own_line() {
    let build = |version: &str, channel: &str, day: &str| {
        json!({"cef_version": format!("{version}+gabc+chromium-1.0"), "channel": channel,
            "files": [{"last_modified": format!("{day}T05:00:00.000Z"), "type": "minimal"}]})
    };
    let index = json!({
        "macosarm64": {"versions": [
            build("160.1.0", "beta", "2026-12-17"),
            build("158.0.7", "stable", "2026-12-03"),
            build("156.0.35", "stable", "2026-12-14"),
            build("156.0.9", "stable", "2026-10-20"),
            build("156.0.34", "stable", "2026-12-05"),
        ]},
        "linux64": {"versions": [build("156.0.35", "stable", "2026-12-14")]},
    });
    let release = |milestone: u64, day: &str| {
        let at: Timestamp = format!("{day}T00:00:00Z").parse().unwrap();
        json!({"milestone": milestone, "version": "x", "time": at.as_millisecond()})
    };
    let releases = [
        release(160, "2026-12-16"),
        release(156, "2026-12-17"),
        release(158, "2026-11-24"),
        release(156, "2026-11-20"),
    ];
    let judged = |version: &str, today: &str| {
        cef_outdated(&program("cef", version), &index, &releases, today.parse().unwrap()).unwrap()
    };
    assert_eq!(judged("156.0.35", "2026-12-25"), None);
    assert_eq!(judged("156.0.35", "2027-01-14"), None);
    let ended = judged("156.0.35", "2027-01-15").unwrap();
    assert_eq!(ended.message, "line 156 gets no fixes any more");
    assert_eq!(ended.date.as_deref(), Some("2026-12-17"));
    // the newest build of a line that is not kept
    assert!(judged("158.0.7", "2026-12-25").is_some());
    // 34 is newer than 9, and the goal counts from it, not from 35
    let old = judged("156.0.9", "2026-12-25").unwrap();
    assert_eq!(
        (old.message.as_str(), old.date.as_deref()),
        ("156.0.35 is out", Some("2026-12-05"))
    );
    // what the lists do not know is not passed
    let today = "2026-12-25".parse().unwrap();
    assert!(cef_outdated(&program("cef", "156.0.36"), &index, &releases, today).is_err());
    assert!(cef_outdated(&program("cef", "160.1.0"), &index, &releases, today).is_err());
    assert!(cef_outdated(&program("cef", "156.0.35"), &index, &[], today).is_err());
}

/// Every program of this repository is found where it is pinned, and a crate from git in its lock.
#[test]
fn the_pinned_programs_and_the_git_crates_are_found() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let found = pinned(&root, &[]).unwrap();
    for (product, from) in [
        ("postgresql", ".cargo/config.toml"),
        ("opensearch", ".cargo/config.toml"),
        ("cef", CEF_PINS),
        ("chrome", CHROMIUM_PINS),
    ] {
        let program = found.iter().find(|p| p.product == product && p.from == from);
        let version = &program.unwrap_or_else(|| panic!("no {product} of {from}")).version;
        assert!(version.starts_with(|c: char| c.is_ascii_digit()), "{product} {version}");
    }
    let lock = std::fs::read_to_string(root.join("Cargo.lock")).unwrap();
    let crates = from_git(&[lock]);
    assert!(crates.iter().any(|(name, _)| name == "quickjs-oxide"), "{crates:?}");
    assert!(!crates.iter().any(|(name, _)| name == "regex"), "{crates:?}");
}

/// OSV's answer for a crate: the advisory with its day and vector, a withdrawn one left out, and one that is no
/// vulnerability by its kind.
#[test]
fn an_advisory_of_a_forked_crate_is_read() {
    let answer = json!({"vulns": [
        {"id": "RUSTSEC-2026-0001", "summary": "A flaw", "details": "Text", "published": "2026-12-01T12:00:00Z",
            "severity": [{"type": "CVSS_V3", "score": "CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H"}],
            "affected": [{"database_specific": {"informational": null}}]},
        {"id": "RUSTSEC-2026-0002", "summary": "Gone", "published": "2026-12-01T12:00:00Z", "withdrawn": "2026-12-02T00:00:00Z"},
        {"id": "RUSTSEC-2026-0003", "summary": "Left", "published": "2025-01-01T12:00:00Z",
            "affected": [{"database_specific": {"informational": "unmaintained"}}]},
    ]});
    let found = advisories_of("mysql", "28.0.0", &answer);
    assert_eq!(found.len(), 2);
    let today = "2026-12-16".parse().unwrap();
    let critical = goal("the locks", &found[0], today, false);
    assert!(critical.failed, "{}", critical.line);
    assert!(
        critical.line.contains("RUSTSEC-2026-0001 mysql 28.0.0 (a git fork)"),
        "{}",
        critical.line
    );
    assert!(!goal("the locks", &found[1], today, false).failed);
    assert_eq!(advisories_of("mysql", "28.0.0", &json!({})), []);
}

#[test]
fn a_pin_of_another_form_is_an_error() {
    assert!(snapshots("# a comment\n159 Mac 1739842 chrome-mac.zip\n").is_err());
    assert_eq!(
        snapshots("159 Mac 1739842 chrome-mac.zip c5f7\n").unwrap()[0].revision,
        "1739842"
    );
}
