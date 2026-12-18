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

//! A fetch that denies internal addresses (SEC-TLS-08): its https client resolves through `PublicOnly`, and its ssh
//! command is pinned to the address checked, the host's name kept for its host key.

use super::{
    deny_internal, fetch, network_scheme, pin_ssh, pinned_ssh_command, public_only_options, Credentials, FsStore,
    DENY_INTERNAL,
};

fn repo(name: &str) -> (std::path::PathBuf, gix::Repository) {
    let dir = std::env::temp_dir().join(format!("moqui-git-fs-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store = FsStore::init(&dir, "main").unwrap();
    let repo = store.local();
    (dir, repo)
}

#[test]
fn the_guard_holds_for_its_life_on_its_thread() {
    let denied = || DENY_INTERNAL.with(std::cell::Cell::get);
    assert!(!denied());
    {
        let _outer = deny_internal();
        {
            let _inner = deny_internal();
            assert!(denied());
        }
        assert!(denied(), "the outer guard still holds");
        assert!(
            !std::thread::spawn(denied).join().unwrap(),
            "another thread's fetches are its own"
        );
    }
    assert!(!denied());
}

#[test]
fn an_https_fetch_gets_the_public_only_client_and_an_ssh_one_a_pinned_command() {
    let (dir, mut repo) = repo("pins");
    let https = public_only_options(&repo, "https://git.example.com/r.git").unwrap();
    let options = https
        .expect("options for an https remote")
        .downcast::<gix::protocol::transport::client::blocking_io::http::Options>()
        .expect("http options");
    assert!(options.backend.is_some(), "the client is configured");
    assert!(public_only_options(&repo, "git@git.example.com:org/r.git")
        .unwrap()
        .is_none());

    pin_ssh(&mut repo, "ssh://git@93.184.216.34/org/r.git").unwrap();
    let command = repo
        .config_snapshot()
        .string("core.sshCommand")
        .map(|value| value.to_string());
    assert_eq!(
        command.as_deref(),
        Some("ssh -o HostName=93.184.216.34 -o HostKeyAlias=93.184.216.34 -o CheckHostIP=no")
    );
    assert!(
        pin_ssh(&mut repo, "git@127.0.0.1:org/r.git").is_err(),
        "an internal address"
    );
    pin_ssh(&mut repo, "https://git.example.com/r.git").unwrap();
    assert!(pinned_ssh_command("a b", "93.184.216.34".parse().unwrap()).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

/// SEC-BOS-90: while internal addresses are denied only an https, http or ssh address is fetched; `git://`, `file://`
/// and a local path are refused before anything is read, as their host or path is not held to public addresses.
#[test]
fn under_the_guard_only_a_network_address_is_fetched() {
    for url in [
        "https://git.example.com/r.git",
        "http://git.example.com/r.git",
        "ssh://git@git.example.com/r.git",
        "git@git.example.com:org/r.git",
    ] {
        assert!(network_scheme(url), "{url}");
    }
    for url in [
        "git://git.example.com/r.git",
        "file:///srv/r.git",
        "/srv/r.git",
        "../r.git",
    ] {
        assert!(!network_scheme(url), "{url}");
    }
    let dir = std::env::temp_dir().join(format!("moqui-git-fs-guard-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    {
        let _deny = deny_internal();
        let refused = fetch(
            &dir,
            "file:///srv/r.git",
            "main",
            &Credentials::default(),
            true,
            None,
            &|| Ok(()),
        )
        .err()
        .map(|err| err.to_string())
        .unwrap_or_default();
        assert!(refused.contains("is not fetched"), "{refused}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// SEC-FIL-101: a mirror's stored token is offered at fetch time only over https or ssh, so a mirror stored with a
/// plain address before the rule sends none in clear.
#[test]
fn a_mirrors_token_is_offered_only_over_https_or_ssh() {
    use super::token_offered_to;
    for url in [
        "https://git.example.com/a.git",
        "SSH://git@host/a.git",
        "git@git.example.com:team/a.git",
    ] {
        assert!(token_offered_to(url), "{url}");
    }
    for url in [
        "http://git.example.com/a.git",
        "git://git.example.com/a.git",
        "file:///srv/a.git",
        "/srv/a.git",
    ] {
        assert!(!token_offered_to(url), "{url}");
    }
}

/// SEC-GIT-87: gitoxide's text of a failed fetch has no password of a URL in it, nor the token, when it is stored or
/// answered; a URL with no user is left as it is.
#[test]
fn a_fetch_errors_text_has_no_password() {
    let text = "Credentials provided for \"https://deploy:hunter2secret@git.example.com/own.git\" were not accepted; \
                token TOKEN_77X at https://git.example.com/x and Basic ZGVwbG95Omh1bnRlcjI=";
    let redacted = super::redact_error(text, Some("TOKEN_77X"));
    assert!(
        !redacted.contains("hunter2secret") && !redacted.contains("deploy:"),
        "{redacted}"
    );
    assert!(
        !redacted.contains("TOKEN_77X") && !redacted.contains("ZGVwbG95"),
        "{redacted}"
    );
    assert!(redacted.contains("https://***@git.example.com/own.git"), "{redacted}");
    assert!(redacted.contains("https://git.example.com/x"), "{redacted}");
}

/// A fetch's error has a kind a deploy records it by: a branch or repository the remote does not have is `NotFound`,
/// a credential it asks for or refuses `Unauthorized`, and a connection that fails a fault.
#[test]
fn a_fetch_error_says_not_found_or_unauthorized() {
    use moqui_core::context::ErrorKind;
    let kind_of = |url: &str, branch: &str, token: Option<&str>| {
        let dir = std::env::temp_dir().join(format!(
            "moqui-git-fs-kind-{}-{}",
            std::process::id(),
            url.len() + branch.len()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let credentials = Credentials {
            username: None,
            token: token.map(str::to_string),
        };
        let err = fetch(&dir, url, branch, &credentials, false, None, &|| Ok(()))
            .err()
            .expect("the fetch fails");
        let _ = std::fs::remove_dir_all(&dir);
        (err.kind(), err.to_string())
    };
    // a repository with no such branch
    let (source, _) = repo("kind-source");
    let url = source.display().to_string();
    let (kind, text) = kind_of(&url, "main", None);
    assert_eq!(kind, ErrorKind::NotFound, "{text}");
    let _ = std::fs::remove_dir_all(&source);
    // an HTTP remote that answers 404, 401 with no token and with one, and 500
    for (status, token, expected) in [
        ("404 Not Found", None, ErrorKind::NotFound),
        ("401 Unauthorized", None, ErrorKind::Unauthorized),
        ("401 Unauthorized", Some("t0ken"), ErrorKind::Unauthorized),
        ("403 Forbidden", None, ErrorKind::Unauthorized),
        ("500 Internal Server Error", None, ErrorKind::General),
    ] {
        let port = answering(status);
        let (kind, text) = kind_of(&format!("http://127.0.0.1:{port}/r.git"), "main", token);
        assert_eq!(kind, expected, "{status} {token:?}: {text}");
        assert!(!text.contains("t0ken"), "{text}");
    }
}

/// gix's own words for each kind, as it writes them (gix-protocol's handshake, gix-transport's HTTP, gix's fetch, an
/// SSH program's), are read as that kind; other words are a fault.
#[test]
fn gix_texts_are_read_as_their_kinds() {
    use moqui_core::context::ErrorKind;
    for (text, expected) in [
        (
            "Credentials provided for \"https://u:tok@h/r\" were not accepted by the remote",
            ErrorKind::Unauthorized,
        ),
        (
            "No credentials were returned at all as if the credential helper isn't functioning unknowingly",
            ErrorKind::Unauthorized,
        ),
        ("Received HTTP status 401", ErrorKind::Unauthorized),
        ("Received HTTP status 403", ErrorKind::Unauthorized),
        (
            "byron@github.com: Permission denied (publickey).",
            ErrorKind::Unauthorized,
        ),
        ("Received HTTP status 404", ErrorKind::NotFound),
        (
            "None of the refspec(s) +refs/heads/main matched any of the 3 refs on the remote",
            ErrorKind::NotFound,
        ),
        (
            "fatal: repository 'x' does not appear to be a git repository",
            ErrorKind::NotFound,
        ),
        ("Received HTTP status 500", ErrorKind::General),
        ("Connection refused (os error 111)", ErrorKind::General),
    ] {
        assert_eq!(super::fetch_text_kind(text), expected, "{text}");
    }
}

/// A rejected credential's text keeps none of the URL's user, password or token.
#[test]
fn a_rejected_credentials_text_keeps_no_secret() {
    use moqui_core::context::ErrorKind;
    let text = "Credentials provided for \"https://u:tok@h/r\" were not accepted by the remote";
    let shown = super::redact_error(text, Some("tok"));
    assert!(!shown.contains("tok") && !shown.contains("u:"), "{shown}");
    assert!(shown.contains("https://***@h/r"), "{shown}");
    assert_eq!(
        super::fetch_text_kind(&shown),
        ErrorKind::Unauthorized,
        "still read as refused: {shown}"
    );
}

/// gix's class of an error comes before its text: `Unauthenticated` is `Unauthorized`, a `NotFound` gix gave is
/// `NotFound`, and a `NotFound` read from an I/O error's kind, as a local file's, is not.
#[test]
fn gix_classes_come_before_the_text() {
    use moqui_core::context::ErrorKind;
    let refused = gix::error::unauthenticated("the remote wants a credential");
    assert_eq!(super::fetch_error_kind(&refused), ErrorKind::Unauthorized);
    let missing = gix::error::not_found("no such repository");
    assert_eq!(super::fetch_error_kind(&missing), ErrorKind::NotFound);
    let local = std::io::Error::new(std::io::ErrorKind::NotFound, "a helper program");
    assert_eq!(super::fetch_error_kind(&local), ErrorKind::General);
}

/// A port whose server answers every request with `status` and nothing else.
fn answering(status: &'static str) -> u16 {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().take(8) {
            let Ok(mut stream) = stream else { continue };
            let mut buffer = [0u8; 4096];
            let _ = stream.read(&mut buffer);
            let reply = format!(
                "HTTP/1.1 {status}\r\nWWW-Authenticate: Basic realm=\"git\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    port
}
