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

use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use super::{
    deny_internal, fetch, fetched_from, guarded_options, network_scheme, operator_ssh, pin_ssh, pinned_ssh_command,
    remote_of, ssh_command_of, Credentials, FsStore, MirrorOptions, DENY_INTERNAL, PACK_SILENCE,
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

fn remote(url: &str) -> moqui_lib::remote_url::RemoteUrl {
    remote_of(url).unwrap().expect("a remote with a host")
}

#[test]
fn an_https_fetch_gets_the_public_only_client_and_an_ssh_one_a_pinned_command() {
    let (dir, mut repo) = repo("pins");
    let https = guarded_options(&repo, "https://git.example.com/r.git", true, None, PACK_SILENCE).unwrap();
    let options = https
        .expect("options for an https remote")
        .downcast::<gix::protocol::transport::client::blocking_io::http::Options>()
        .expect("http options");
    assert!(options.backend.is_some(), "the client is configured");
    assert!(
        guarded_options(&repo, "git@git.example.com:org/r.git", true, None, PACK_SILENCE)
            .unwrap()
            .is_none()
    );

    pin_ssh(&mut repo, &remote("ssh://git@93.184.216.34/org/r.git"), true).unwrap();
    let command = repo
        .config_snapshot()
        .string("core.sshCommand")
        .map(|value| value.to_string());
    assert_eq!(
        command.as_deref(),
        Some("ssh -o BatchMode=yes -o HostName=93.184.216.34 -o 'HostKeyAlias=93.184.216.34' -o CheckHostIP=no")
    );
    assert!(
        pin_ssh(&mut repo, &remote("git@127.0.0.1:org/r.git"), true).is_err(),
        "an internal address"
    );
    pin_ssh(&mut repo, &remote("https://git.example.com/r.git"), true).unwrap();
    assert!(pinned_ssh_command("ssh", "a b", 22, "93.184.216.34".parse().unwrap()).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A server that is silent for a while is waited for as long as was said, not as long as the HTTP client would by itself.
#[test]
fn a_silent_server_is_waited_for_as_long_as_was_said() {
    let (dir, repo) = repo("silence");
    let asked = |silence: Duration| {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/r.git", server.local_addr().unwrap());
        let late = std::thread::spawn(move || {
            answer(&server, |_| {
                std::thread::sleep(Duration::from_millis(600));
                "404 Not Found".to_string()
            })
        });
        let options = guarded_options(&repo, &url, false, None, silence).unwrap().unwrap();
        let failed = repo
            .remote_at(url.as_str())
            .unwrap()
            .connect(gix::remote::Direction::Fetch)
            .unwrap()
            .with_transport_options(options)
            .ref_map(gix::progress::Discard, gix::remote::ref_map::Options::default())
            .err()
            .map(|err| super::error_text(&err))
            .unwrap_or_default();
        let _ = late.join();
        failed
    };
    let (soon, late) = (asked(Duration::from_millis(150)), asked(Duration::from_secs(10)));
    assert!(soon.contains("timed out"), "{soon}");
    assert!(late.contains("404"), "{late}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Take one HTTP request of `server` and answer it with the status and headers `say` gives for its path. The request's
/// head comes back, empty when none came in a few seconds.
fn answer(server: &std::net::TcpListener, say: impl Fn(&str) -> String) -> String {
    use std::io::{BufRead as _, Write as _};
    server.set_nonblocking(true).unwrap();
    let accepted = (0..300).find_map(|_| {
        std::thread::sleep(std::time::Duration::from_millis(10));
        server.accept().ok()
    });
    let Some((mut stream, _)) = accepted else {
        return String::new();
    };
    stream.set_nonblocking(false).unwrap();
    let head: Vec<String> = std::io::BufReader::new(stream.try_clone().unwrap())
        .lines()
        .map_while(Result::ok)
        .take_while(|line| !line.is_empty())
        .collect();
    let path = head[0].split(' ').nth(1).unwrap_or_default();
    write!(
        stream,
        "HTTP/1.1 {}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        say(path)
    )
    .unwrap();
    head.join("\n")
}

/// A `url.<base>.insteadOf` of the git configuration, the machine's as the repository's, does not send a fetch away from
/// the address that was checked.
#[test]
fn a_fetch_goes_to_the_address_checked_whatever_the_git_configuration_rewrites() {
    let (dir, _) = repo("instead-of");
    let elsewhere = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    elsewhere.set_nonblocking(true).unwrap();
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/", server.local_addr().unwrap());
    let path = dir.join("config");
    let conf = std::fs::read_to_string(&path).unwrap();
    let rewrite = format!(
        "\n[url \"http://{}/\"]\n\tinsteadOf = {base}\n",
        elsewhere.local_addr().unwrap()
    );
    std::fs::write(&path, conf + &rewrite).unwrap();
    let rewritten = gix::open(&dir).unwrap();
    let rewritten = rewritten.remote_at(format!("{base}r.git").as_str()).unwrap();
    let sent_to = rewritten
        .url(gix::remote::Direction::Fetch)
        .unwrap()
        .to_bstring()
        .to_string();
    assert!(
        !sent_to.starts_with(&base),
        "the rule holds for a fetch that reads it: {sent_to}"
    );

    // the fetch, then the question whether it was sent elsewhere
    let asked = std::thread::spawn(move || [0, 1].map(|_| answer(&server, |_| "404 Not Found".to_string())));
    let refused = fetch(
        &dir,
        &format!("{base}r.git"),
        "main",
        &Credentials::default(),
        Some(&MirrorOptions::default()),
        None,
        &|| Ok(()),
    )
    .err()
    .map(|err| err.to_string())
    .unwrap_or_default();
    assert!(!refused.contains("redirects"), "{refused}");
    assert!(
        elsewhere.accept().is_err(),
        "the fetch went to the rewritten address: {refused}"
    );
    let [fetched, _] = asked.join().unwrap();
    assert!(fetched.starts_with("GET /r.git/info/refs"), "{fetched}: {refused}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The operator's `ssh` command, which holds a deploy key, is extended by the pin and not replaced: `core.sshCommand` (of
/// the repository here; the machine's is read the same way), a program that `GIT_SSH` names, which no shell splits. One
/// that takes no option of `ssh` is refused by name.
#[test]
fn the_pin_extends_the_operators_ssh_command() {
    let (dir, _) = repo("operator-ssh");
    let path = dir.join("config");
    let conf = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        format!("{conf}\n[core]\n\tsshCommand = ssh -i /etc/moqui/deploy_key -o IdentitiesOnly=yes\n"),
    )
    .unwrap();
    let mut opened = gix::open(&dir).unwrap();
    pin_ssh(&mut opened, &remote("ssh://git@93.184.216.34:2222/org/r.git"), true).unwrap();
    let command = opened.ssh_connect_options().unwrap().command.unwrap();
    let pinned = "ssh -i /etc/moqui/deploy_key -o IdentitiesOnly=yes -o HostName=93.184.216.34 \
                  -o 'HostKeyAlias=[93.184.216.34]:2222' -o CheckHostIP=no";
    assert_eq!(command.to_str(), Some(pinned));
    assert_eq!(
        operator_ssh(Some(&dir)).unwrap(),
        "ssh -i /etc/moqui/deploy_key -o IdentitiesOnly=yes"
    );

    let text = |text: &str| Some(text.to_string());
    assert_eq!(ssh_command_of(None, None, None).unwrap(), "ssh");
    assert_eq!(
        ssh_command_of(None, text("/opt/it's ours/ssh"), Some("ssh")).unwrap(),
        "'/opt/it'\\''s ours/ssh'"
    );
    assert_eq!(
        ssh_command_of(text("ssh -4"), text("/opt/ssh"), None).unwrap(),
        "ssh -4"
    );
    let refused = ssh_command_of(text("plink"), None, Some("plink"))
        .unwrap_err()
        .to_string();
    assert!(refused.contains("ssh.variant is plink"), "{refused}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A name that only the user's `ssh` configuration or a jump host knows: refused, with the reason, where the address must
/// be checked; elsewhere left to `ssh`.
#[test]
fn an_ssh_alias_is_refused_with_the_reason_where_its_address_is_checked() {
    let (dir, mut opened) = repo("ssh-alias");
    let alias = remote("git@deploy-alias.invalid:org/r.git");
    let command = |repo: &gix::Repository| repo.ssh_connect_options().unwrap().command;
    let before = command(&opened);
    pin_ssh(&mut opened, &alias, false).unwrap();
    assert_eq!(command(&opened), before, "left to ssh");
    moqui_core::web::TEST_PRODUCTION.with(|flag| flag.set(Some(true)));
    let on_production = pin_ssh(&mut opened, &alias, false);
    moqui_core::web::TEST_PRODUCTION.with(|flag| flag.set(None));
    for refused in [on_production, pin_ssh(&mut opened, &alias, true)] {
        let refused = refused.unwrap_err().to_string();
        for part in ["deploy-alias.invalid was not found", "~/.ssh/config", "jump host"] {
            assert!(refused.contains(part), "{refused}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// With a real `sshd` (skipped where the machine has none): the pinned command takes the host key that `known_hosts` has
/// for the name and port, at the address it is pinned to, and no other. The login itself is refused, which comes after.
#[cfg(unix)]
#[test]
fn a_pinned_command_checks_the_host_key_known_for_the_name_and_port() {
    use std::process::{Command, Stdio};
    let sshd = std::path::Path::new("/usr/sbin/sshd");
    if !sshd.is_file() {
        eprintln!("skipped: no /usr/sbin/sshd");
        return;
    }
    let dir = std::env::temp_dir().join(format!("moqui-git-sshd-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let key = dir.join("host_key");
    let made = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", "", "-f"])
        .arg(&key)
        .status()
        .unwrap();
    assert!(made.success());
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let conf = dir.join("sshd_config");
    std::fs::write(
        &conf,
        format!(
            "ListenAddress 127.0.0.1:{port}\nHostKey {}\nPidFile none\nPasswordAuthentication no\n\
             KbdInteractiveAuthentication no\nAuthorizedKeysFile none\n",
            key.display()
        ),
    )
    .unwrap();
    let mut server = Command::new(sshd)
        .args(["-D", "-e", "-f"])
        .arg(&conf)
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let up = (0..200).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(10));
        std::net::TcpStream::connect(("127.0.0.1", port)).is_ok()
    });
    let public = std::fs::read_to_string(key.with_extension("pub")).unwrap();
    let said = |known: &str| {
        let hosts = dir.join("known_hosts");
        std::fs::write(&hosts, format!("{known} {public}")).unwrap();
        let theirs = format!(
            "ssh -F /dev/null -o 'UserKnownHostsFile={}' -o GlobalKnownHostsFile=/dev/null -o StrictHostKeyChecking=yes \
             -o BatchMode=yes",
            hosts.display()
        );
        let command = pinned_ssh_command(&theirs, "Git.example.com", port, "127.0.0.1".parse().unwrap()).unwrap();
        let output = Command::new("sh")
            .args(["-c", &format!("{command} -p {port} git@git.example.com true")])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stderr).into_owned()
    };
    let (known, without_port) = (said(&format!("[git.example.com]:{port}")), said("git.example.com"));
    let _ = server.kill();
    let _ = server.wait();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(up, "sshd did not start");
    assert!(known.contains("Permission denied"), "{known}");
    assert!(without_port.contains("Host key verification failed"), "{without_port}");
}

/// With internal addresses allowed (`webhook-private-network`) and no list of hosts, a fetch still reaches no link-local
/// or cloud metadata address, over any protocol, and follows no redirect, to one or elsewhere. It does reach this machine.
#[test]
fn with_internal_addresses_allowed_a_fetch_reaches_no_link_local_one() {
    let dir = std::env::temp_dir().join(format!("moqui-git-link-local-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let fetched = |url: &str| {
        fetch(
            &dir,
            url,
            "main",
            &Credentials::default(),
            Some(&MirrorOptions::default()),
            None,
            &|| Ok(()),
        )
        .err()
        .map(|err| err.to_string())
        .unwrap_or_default()
    };
    for url in [
        "https://169.254.169.254/r.git",
        "http://[fe80::1]/r.git",
        "http://%31%36%39.254.169.254/r.git",
        "ssh://git@169.254.169.254/r.git",
        "git@169.254.169.254:r.git",
        "git://169.254.169.254/r.git",
    ] {
        let refused = fetched(url);
        assert!(refused.contains("link-local"), "{url}: {refused}");
    }
    let mut repo = FsStore::init(&dir, "main").unwrap().local();
    pin_ssh(&mut repo, &remote("ssh://git@127.0.0.1/r.git"), false).unwrap();
    let command = repo.config_snapshot().string("core.sshCommand");
    assert!(command.is_some_and(|command| command.to_string().contains("HostName=127.0.0.1")));
    assert_eq!(
        fetched_from(&remote("git://127.0.0.1/r.git")).unwrap(),
        "git://127.0.0.1/r.git"
    );

    // takes one connection and closes it: a fetch that follows the redirect fails there, and does not wait
    let elsewhere = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let to = elsewhere.local_addr().unwrap();
    let first = std::thread::spawn(move || elsewhere.accept().unwrap().1);
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/r.git", server.local_addr().unwrap());
    // the fetch, then the question where it was sent
    let asked = std::thread::spawn(move || {
        [0, 1].map(|_| {
            answer(&server, |path| {
                format!("302 Found\r\nLocation: http://user:pw@{to}/new{path}")
            })
        })
    });
    let refused = fetched(&url);
    for request in asked.join().unwrap() {
        assert!(request.starts_with("GET /r.git/info/refs"), "{request}: {refused}");
        assert!(!request.to_ascii_lowercase().contains("authorization"), "{request}");
    }
    assert!(
        refused.contains(&format!(
            "{url} redirects to http://{to}/new/r.git, and a fetch follows no redirect"
        )),
        "{refused}"
    );
    let own = std::net::TcpStream::connect(to)
        .and_then(|stream| stream.local_addr())
        .ok();
    assert_eq!(Some(first.join().unwrap()), own, "the redirect was followed: {refused}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// gitoxide reads the same host in the address written out as was read from the one that came in.
#[test]
fn gitoxide_reads_the_host_that_was_checked() {
    for url in [
        "https://a@b@listed.example/r.git",
        "https://user:p%40ss@listed.example:8443/r.git",
        "https://%6cisted.example/r.git",
        "https://ｌisted.example/r.git",
        "https://[2606:2800:220:1::1]:8443/r.git",
        "ssh://git@listed.example:2222/r.git",
        "ssh://git@[2606:2800:220:1::1]/r.git",
        "git@listed.example:org/r@v1.git",
    ] {
        let read = remote(url);
        let parsed = gix::url::parse(gix::bstr::BStr::new(read.as_str().as_bytes())).unwrap();
        let host = parsed.host().unwrap_or_default().trim_matches(['[', ']']);
        assert_eq!(
            (host, parsed.port_or_default()),
            (read.host(), Some(read.port())),
            "{url} as {}",
            read.as_str()
        );
    }
    assert!(remote_of("https://listed.example\\@other.example/r.git").is_err());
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
        assert!(network_scheme(remote_of(url).unwrap().as_ref()), "{url}");
    }
    for url in [
        "git://git.example.com/r.git",
        "file:///srv/r.git",
        "/srv/r.git",
        "../r.git",
    ] {
        assert!(!network_scheme(remote_of(url).unwrap().as_ref()), "{url}");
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
            Some(&MirrorOptions::default()),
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
        let err = fetch(&dir, url, branch, &credentials, None, None, &|| Ok(())).expect_err("the fetch fails");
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

/// A fetch goes on as long as it keeps within its limits, and one past them is told to stop, with the setting that says so.
#[test]
fn a_fetch_past_its_time_or_size_is_told_to_stop() {
    let dir = std::env::temp_dir().join(format!("moqui-git-fetch-limits-{}", std::process::id()));
    let packs = dir.join("objects").join("pack");
    std::fs::create_dir_all(&packs).unwrap();
    std::fs::write(packs.join("old.pack"), vec![0; 100]).unwrap();
    let limits = super::FetchLimits {
        time: None,
        bytes: Some(50),
    };
    let stopped = |interrupt: &AtomicBool| {
        let end = Instant::now() + Duration::from_secs(10);
        while !interrupt.load(std::sync::atomic::Ordering::SeqCst) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
        interrupt.load(std::sync::atomic::Ordering::SeqCst)
    };
    // the packs that were there do not count
    let (out, passed) = super::within_limits(&dir, None, limits, &crate::watched::Stop::default(), |interrupt| {
        std::fs::write(packs.join("new.pack"), vec![0; 50]).unwrap();
        interrupt.load(std::sync::atomic::Ordering::SeqCst)
    });
    assert!(!out && passed.is_none());
    let (out, passed) = super::within_limits(&dir, None, limits, &crate::watched::Stop::default(), |interrupt| {
        std::fs::write(packs.join("newer.pack"), vec![0; 51]).unwrap();
        stopped(interrupt)
    });
    assert!(out && passed.unwrap().contains("remote-fetch-max-bytes"));
    let (out, passed) = super::within_limits(
        &dir,
        Some(Instant::now()),
        limits,
        &crate::watched::Stop::default(),
        stopped,
    );
    assert!(out && passed.unwrap().contains("remote-fetch-max-seconds"));
    let _ = std::fs::remove_dir_all(&dir);
}
