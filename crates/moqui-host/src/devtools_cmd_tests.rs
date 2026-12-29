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

//! `moqui check --agreement`'s server and token rule (F19).

use super::{agreement_server, AgreementServer};

#[test]
fn entity_lint_rejects_incomplete_or_mixed_modes_before_boot() {
    for args in [
        vec!["--baseline"],
        vec!["--snapshot", "--compare"],
        vec!["--write-baseline", "findings.json", "--compare", "release.json"],
        vec!["--other", "file"],
        vec!["--snapshot", "apps.json", "--base"],
        vec!["--compare", "apps.json", "--base", "framework.json"],
        vec!["--snapshot", "apps.json", "--base", "--compare"],
    ] {
        let args = args.into_iter().map(String::from).collect::<Vec<_>>();
        let err = super::dispatch_entity_lint(&args).expect_err("invalid mode");
        assert!(err.to_string().contains("--entities"), "{err}");
    }
}

#[test]
fn the_token_goes_only_to_a_configured_server_the_remote_is_on() {
    let team = Some("https://team.example.com");
    let on =
        |configured: Option<&str>, remote: &str| agreement_server(configured, remote).map(|target| target.send_token);
    assert_eq!(on(team, "https://team.example.com/git/acme.git"), Ok(true));
    assert_eq!(on(team, "ssh://ann@team.example.com:2222/acme.git"), Ok(true));
    assert_eq!(on(team, "ann@team.example.com:acme.git"), Ok(true));
    // a remote elsewhere: the configured server is asked with no token
    assert_eq!(on(team, "https://evil.example.com/git/acme.git"), Ok(false));
    assert_eq!(on(team, "https://team.example.com:8443/git/acme.git"), Ok(false));
    // a server read from the remote alone: no token
    assert_eq!(
        agreement_server(None, "https://u:pw@team.example.com/git/acme.git"),
        Ok(AgreementServer {
            base: "https://team.example.com".into(),
            send_token: false
        })
    );
    assert!(agreement_server(None, "git@team.example.com:acme.git").is_err());
    // plain http only to a loopback IP literal, by the parsed host
    assert_eq!(
        on(Some("http://127.0.0.1:8080"), "http://127.0.0.1:8080/git/a.git"),
        Ok(true)
    );
    assert_eq!(on(Some("http://[::1]:8080"), "http://[::1]:8080/git/a.git"), Ok(true));
    for bad in [
        "http://127.0.0.1.evil.example",
        "http://127.0.0.1@evil.example",
        "http://localhost:8080",
        "http://team.example.com",
    ] {
        assert!(
            agreement_server(Some(bad), "https://team.example.com/git/a.git").is_err(),
            "{bad}"
        );
    }
    assert!(agreement_server(None, "http://127.0.0.1.evil.example/git/a.git").is_err());
}

/// `moqui surface` writes its files only when told to, and never beside a check or a grading.
#[test]
fn surface_writes_only_when_told_to() {
    use super::parse_surface_args;
    let args = |list: &[&str]| list.iter().map(|arg| (*arg).to_string()).collect::<Vec<_>>();
    for compares in [
        &["example"][..],
        &["example", "--check"],
        &["example", "--out", "other"],
        &["example", "--grade", "base"],
    ] {
        assert!(!parse_surface_args(&args(compares)).unwrap().write, "{compares:?}");
    }
    assert!(parse_surface_args(&args(&["example", "--write"])).unwrap().write);
    for refused in [
        &["example", "--write", "--check"][..],
        &["example", "--write", "--grade", "base"],
        &["example", "--check", "--grade", "base"],
        &["--write"],
    ] {
        assert!(parse_surface_args(&args(refused)).is_err(), "{refused:?}");
    }
}

/// `moqui refs --hemp` takes `--toward` and `--limit`, and refuses the flags of one step with it (and its own without it).
#[test]
fn refs_hemp_takes_its_own_flags() {
    use super::{parse_refs, Toward, DEFAULT_LIMIT};
    let args = |list: &[&str]| list.iter().map(|arg| (*arg).to_string()).collect::<Vec<_>>();
    let parsed = parse_refs(&args(&[
        "example:story/S#a1bc",
        "--hemp",
        "--toward",
        "req",
        "--limit=20",
        "--json",
    ]))
    .unwrap();
    assert!(parsed.hemp && parsed.json);
    assert_eq!(parsed.name, "example:story/S#a1bc");
    assert_eq!(parsed.toward, Some(Toward::Requirements));
    assert_eq!(parsed.limit, 20);
    let plain = parse_refs(&args(&["OrderHeader", "--type", "hemp-"])).unwrap();
    assert!(!plain.hemp);
    assert_eq!((plain.limit, plain.ref_type.as_str()), (DEFAULT_LIMIT, "hemp-"));
    for refused in [
        &["x", "--hemp", "--type", "hemp-designs"][..],
        &["x", "--hemp", "--out"],
        &["x", "--hemp", "--toward", "sideways"],
        &["x", "--hemp", "--limit", "0"],
        &["x", "--toward", "implementation"],
        &["x", "--type", "hemp_"],
        &["x", "--hemp", "--server", "https://localhost:8443", "--limit", "2001"],
    ] {
        assert!(parse_refs(&args(refused)).is_err(), "{refused:?}");
    }
}
