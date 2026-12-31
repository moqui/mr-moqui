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

fn v(text: &str) -> Version {
    Version::parse(text).unwrap()
}

fn answer(lines: &[&str]) -> Vec<u8> {
    let mut body = Vec::new();
    for line in lines {
        pkt_line(&mut body, format!("{line}\n").as_bytes());
    }
    body.extend_from_slice(b"0000");
    body
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("moqui-release-check-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn the_request_is_ls_refs_of_the_version_tags() {
    assert_eq!(
        ls_refs_request(),
        b"0014command=ls-refs\n0001001bref-prefix refs/tags/v\n0000".to_vec()
    );
}

#[test]
fn an_answer_gives_its_ref_names() {
    let body = answer(&[
        "f584b613cac8c7ed3ab2b9a11733d4e290295d3b refs/tags/v0.1.0",
        "3a2db7fdc3345d806c58b5c5d457d6716ef4bd8d refs/tags/v0.2.0 peeled:fb84e59f418ac204cd14f3299fafe83ee1478b75",
    ]);
    assert_eq!(
        parse_ls_refs(&body).unwrap(),
        vec!["refs/tags/v0.1.0".to_string(), "refs/tags/v0.2.0".to_string()]
    );
    assert_eq!(
        parse_ls_refs(b"0000").unwrap(),
        Vec::<String>::new(),
        "a repository with no release"
    );
}

#[test]
fn an_answer_of_another_kind_is_refused() {
    assert!(parse_ls_refs(b"").is_err(), "empty");
    assert!(parse_ls_refs(b"<html>").is_err(), "not pkt-lines");
    assert!(parse_ls_refs(b"0010abc").is_err(), "cut short");
    assert!(
        parse_ls_refs(b"003ef584b613cac8c7ed3ab2b9a11733d4e290295d3b refs/tags/v0.1.0\n").is_err(),
        "no flush"
    );
    let refused = parse_ls_refs(&answer(&["ERR unknown command"])).unwrap_err();
    assert!(refused.contains("unknown command"), "{refused}");
}

#[test]
fn the_latest_is_the_greatest_release_tag() {
    let names: Vec<String> = [
        "v0.1.0",
        "v0.10.0",
        "v0.2.0",
        "v1.0.0-beta.1",
        "vnext",
        "v2",
        "release-9.0.0",
    ]
    .iter()
    .map(|tag| format!("refs/tags/{tag}"))
    .collect();
    assert_eq!(
        latest_version(&names, &v("0.1.0")),
        Some(v("0.10.0")),
        "numbers, not text; no prerelease"
    );
    assert_eq!(
        latest_version(&names, &v("1.0.0-alpha.1")),
        Some(v("1.0.0-beta.1")),
        "a prerelease for a prerelease"
    );
    assert_eq!(latest_version(&[], &v("0.1.0")), None);
}

#[test]
fn newer_compares_versions() {
    assert!(newer(&v("0.1.0"), &v("0.2.0")));
    assert!(newer(&v("0.9.0"), &v("0.10.0")));
    assert!(!newer(&v("0.2.0"), &v("0.2.0")));
    assert!(!newer(&v("0.3.0"), &v("0.2.0")), "a build ahead of the release");
    assert!(newer(&v("1.0.0-beta.1"), &v("1.0.0")));
    // a build of the git head is after its version's candidates
    assert!(!newer(&v("0.1.0-head"), &v("0.1.0-rc3")));
    assert!(newer(&v("0.1.0-head"), &v("0.1.0")));
    assert!(newer(&v("0.1.0-head"), &v("0.2.0-rc1")));
    assert!(newer(&v("0.1.0-rc3"), &v("0.1.0-rc4")));
}

#[test]
fn the_check_is_due_daily_while_on() {
    let state = State::default();
    assert!(state.enabled, "on by default (D7)");
    assert!(state.due(DAY_MS), "never asked");
    let asked = State {
        last_check_ms: 1_000,
        ..State::default()
    };
    assert!(!asked.due(1_000 + DAY_MS - 1));
    assert!(asked.due(1_000 + DAY_MS), "a day later, or a start after a day away");
    let off = State {
        enabled: false,
        ..State::default()
    };
    assert!(!off.due(10 * DAY_MS), "turned off");
}

#[test]
fn a_newer_release_is_told_once() {
    let mut state = State::default();
    let current = v("0.1.0");
    let first = record(&mut state, Some(v("0.2.0")), &current, 5, false);
    assert!(first.newer && first.notify);
    assert_eq!((state.last_check_ms, state.latest.as_deref()), (5, Some("0.2.0")));
    let again = record(&mut state, Some(v("0.2.0")), &current, 6, false);
    assert!(again.newer && !again.notify, "told once");
    assert!(
        record(&mut state, Some(v("0.2.0")), &current, 7, true).notify,
        "a check by hand always answers"
    );
    assert!(
        record(&mut state, Some(v("0.3.0")), &current, 8, false).notify,
        "a later release is told"
    );
    let same = record(&mut state, Some(v("0.1.0")), &current, 9, true);
    assert!(!same.newer && !same.notify, "up to date");
    let none = record(&mut state, None, &current, 10, false);
    assert!(
        none.latest.is_none() && !none.notify && state.latest.is_none(),
        "no release yet"
    );
}

#[test]
fn the_state_reads_back_and_defaults_when_missing() {
    let dir = scratch("state");
    assert_eq!(State::load(&dir), State::default());
    let state = State {
        enabled: false,
        last_check_ms: 42,
        latest: Some("0.2.0".to_string()),
        notified: Some("0.2.0".to_string()),
    };
    state.save(&dir).unwrap();
    assert_eq!(State::load(&dir), state);
    std::fs::write(dir.join(STATE_FILE), b"{\"lastCheckMs\": 7}").unwrap();
    assert_eq!(State::load(&dir).last_check_ms, 7);
    assert!(State::load(&dir).enabled, "a field missing is its default");
    std::fs::write(dir.join(STATE_FILE), b"not json").unwrap();
    assert_eq!(State::load(&dir), State::default());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_release_page_is_beside_the_repository() {
    assert_eq!(
        release_page(DEFAULT_REPOSITORY, &v("0.2.0")),
        "https://github.com/moqui/mr-moqui/releases/tag/v0.2.0"
    );
    assert_eq!(
        release_page("https://git.example.com/a/b/", &v("1.0.0")),
        "https://git.example.com/a/b/releases/tag/v1.0.0"
    );
}

#[test]
fn a_plain_http_repository_is_refused() {
    let refused = latest_release("http://127.0.0.1:9/a.git", &v("0.1.0")).unwrap_err();
    assert!(refused.to_string().contains("release repository"), "{refused}");
}

/// Live: the tags of a public repository on github.com, over protocol v2 (`cargo test -p moqui-client --lib
/// release_check -- --ignored`).
#[test]
#[ignore = "asks github.com"]
fn github_answers_ls_refs() {
    let latest = latest_release("https://github.com/moqui/moqui-framework.git", &v("0.1.0")).unwrap();
    assert!(
        latest.is_some_and(|latest| latest >= v("3.0.0")),
        "moqui-framework has v3 and later tags"
    );
    let dir = scratch("live");
    let report = check(&dir, DEFAULT_REPOSITORY, &v("0.1.0"), DAY_MS, false).unwrap();
    assert!(!report.newer || report.notify, "{report:?}");
    let _ = std::fs::remove_dir_all(&dir);
}
