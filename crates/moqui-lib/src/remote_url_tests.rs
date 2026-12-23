//! The forms of an address that two parsers read differently, each refused or read as the host the real `git` then goes
//! to.

use super::*;
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

fn git(args: &[&str]) -> Command {
    let mut command = Command::new("git");
    command
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "false")
        .env("NO_PROXY", "*")
        .stdin(std::process::Stdio::null());
    command
}

/// Of each web address that is taken, `git` given the text written out asks the host and port that were read, and
/// nobody else. `LISTED` and `OTHER` are two servers of this machine: a text that names both must not go to the one
/// that was not read.
#[test]
fn git_goes_to_the_web_host_that_was_read_or_the_address_is_refused() {
    const LISTED: usize = 0;
    const OTHER: usize = 1;
    let servers = [0, 1].map(|_| std::net::TcpListener::bind("127.0.0.1:0").unwrap());
    let ports = [0, 1].map(|at: usize| servers[at].local_addr().unwrap().port());
    let asked = [AtomicUsize::new(0), AtomicUsize::new(0)];
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        for (server, asked) in servers.iter().zip(&asked) {
            server.set_nonblocking(true).unwrap();
            // counts who comes and closes on them: git then fails, and does not wait
            scope.spawn(|| {
                while !done.load(Ordering::Acquire) {
                    if server.accept().is_ok() {
                        asked.fetch_add(1, Ordering::AcqRel);
                    } else {
                        std::thread::sleep(std::time::Duration::from_millis(2));
                    }
                }
            });
        }
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            for (form, wanted) in [
                ("http://LISTED/r.git", Some(LISTED)),
                ("  http://LISTED/r.git\n", Some(LISTED)),
                ("HTTP://user:pw@LISTED/r.git", Some(LISTED)),
                // a backslash, which one parser takes for a slash and another for a part of the user
                ("http://LISTED\\@OTHER/r.git", None),
                ("http://LISTED/\\@OTHER/r.git", None),
                // `@` in the user part
                ("http://a@b@LISTED/r.git", Some(LISTED)),
                ("http://LISTED@OTHER/r.git", Some(OTHER)),
                ("http://LISTED%2f@OTHER/r.git", Some(OTHER)),
                ("http://LISTED%40OTHER/r.git", None),
                // a character that one parser drops
                ("http://127.0\t.0.1:PORT/r.git", None),
                ("http://LISTED\n@OTHER/r.git", None),
                ("http://LISTED\r\n/r.git", None),
                ("http://LISTED @OTHER/r.git", None),
                ("http://LISTED\0@OTHER/r.git", None),
                // a slash missing, or one too many
                ("http:/LISTED/r.git", None),
                ("http:LISTED/r.git", None),
                ("http:///LISTED/r.git", None),
                ("http:/\\LISTED/r.git", None),
                // a helper named before the address
                ("http::http://LISTED/r.git", None),
                ("ext::sh -c touch", None),
                ("ext::sh", None),
                // an IPv6 zone
                ("http://[::1%25lo0]:PORT/r.git", None),
                ("http://[::1%lo0]:PORT/r.git", None),
                // a host encoded, in full-width characters, or an address written as a number
                ("http://%31%32%37.0.0.1:PORT/r.git", Some(LISTED)),
                ("http://１２７.0.0.1:PORT/r.git", Some(LISTED)),
                ("http://127。0。0。1:PORT/r.git", Some(LISTED)),
                ("http://0x7f.1:PORT/r.git", Some(LISTED)),
                ("http://2130706433:PORT/r.git", Some(LISTED)),
                ("http://127.0.0.1／@OTHER/r.git", Some(OTHER)),
                ("http://LISTED＠OTHER/r.git", None),
                ("http://127.0.0.1＃@OTHER/r.git", Some(OTHER)),
                // a fragment or a query before the `@`
                ("http://LISTED#@OTHER/r.git", None),
                ("http://LISTED?@OTHER/r.git", None),
            ] {
                let text = form
                    .replace("LISTED", &format!("127.0.0.1:{}", ports[LISTED]))
                    .replace("OTHER", &format!("127.0.0.1:{}", ports[OTHER]))
                    .replace("PORT", &ports[LISTED].to_string());
                let read = RemoteUrl::parse(&text);
                let Some(wanted) = wanted else {
                    assert!(read.is_err(), "{form:?} was read as {read:?}");
                    continue;
                };
                let read = read.unwrap_or_else(|why| panic!("{form:?}: {why}"));
                assert_eq!(
                    (read.scheme(), read.host(), read.port()),
                    (RemoteScheme::Http, "127.0.0.1", ports[wanted]),
                    "{form:?}"
                );
                let before = [0, 1].map(|at: usize| asked[at].load(Ordering::Acquire));
                let output = git(&["ls-remote", "--", read.as_str()]).output().unwrap();
                assert!(!output.status.success());
                let came = [0, 1].map(|at: usize| asked[at].load(Ordering::Acquire) - before[at]);
                assert!(
                    came[wanted] > 0 && came[1 - wanted] == 0,
                    "{form:?} as {}: {came:?} {}",
                    read.as_str(),
                    String::from_utf8_lossy(&output.stderr)
                );
            }
        }));
        done.store(true, Ordering::Release);
        if let Err(panic) = outcome {
            std::panic::resume_unwind(panic);
        }
    });
}

/// Of each ssh address that is taken, `git` runs `ssh` for the host that was read, which one that only prints its
/// arguments shows.
#[cfg(unix)]
#[test]
fn git_runs_ssh_for_the_host_that_was_read_or_the_address_is_refused() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = std::env::temp_dir().join(format!("moqui-remote-url-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ssh = dir.join("ssh");
    std::fs::write(&ssh, "#!/bin/sh\nprintf '<%s>' \"$@\" >&2\nexit 1\n").unwrap();
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
    for (form, wanted) in [
        ("ssh://git@listed.example/r.git", Some(("listed.example", 22))),
        ("SSH://listed.example:2222/r.git", Some(("listed.example", 2222))),
        ("ssh://git@[::1]:2222/r.git", Some(("::1", 2222))),
        ("git@listed.example:org/r.git", Some(("listed.example", 22))),
        ("listed.example:org/r@v1.git", Some(("listed.example", 22))),
        ("git@[::1]:org/r.git", Some(("::1", 22))),
        ("ssh://listed.example\\@other.example/r.git", None),
        ("git@listed.example\\@other.example:r.git", None),
        ("git@listed.example@other.example:r.git", None),
        ("ssh://a@listed.example@other.example/r.git", None),
        // git decodes the whole address before it looks for the user
        ("ssh://listed.example%40other.example/r.git", None),
        ("ssh://git%40listed.example@other.example/r.git", None),
        ("ssh://git@%6cisted.example/r.git", None),
        ("ssh://listed.example?@other.example/r.git", None),
        ("ssh://listed.example#@other.example/r.git", None),
        ("ssh://listed\t.example/r.git", None),
        ("git@listed.example\n:r.git", None),
        ("ssh:/listed.example/r.git", None),
        ("https:/git@listed.example/r.git", None),
        ("ssh:///listed.example/r.git", None),
        ("ssh://git@[fe80::1%25lo0]/r.git", None),
        ("git@[fe80::1%lo0]:r.git", None),
        ("ssh://git@ｌisted.example/r.git", None),
        ("git@listed．example:r.git", None),
        ("ssh://git:pw@listed.example/r.git", None),
        // an option of ssh in place of a host or a user
        ("ssh://-oProxyCommand=x/r.git", None),
        ("-oProxyCommand=x:r.git", None),
        ("ssh://-l@listed.example/r.git", None),
        ("git@listed.example;x:r.git", None),
    ] {
        let read = RemoteUrl::parse(form);
        let Some((host, port)) = wanted else {
            assert!(read.is_err(), "{form:?} was read as {read:?}");
            continue;
        };
        let read = read.unwrap_or_else(|why| panic!("{form:?}: {why}"));
        assert_eq!(
            (read.scheme(), read.host(), read.port()),
            (RemoteScheme::Ssh, host, port),
            "{form:?}"
        );
        let output = git(&["ls-remote", "--", read.as_str()])
            .env("GIT_SSH", &ssh)
            .env("GIT_SSH_VARIANT", "ssh")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&output.stderr).into_owned();
        let args: Vec<&str> = said
            .split('>')
            .filter_map(|part| part.rsplit_once('<').map(|(_, arg)| arg))
            .collect();
        let login = args.iter().rev().nth(1).copied().unwrap_or_default();
        assert_eq!(login.rsplit('@').next(), Some(host), "{form:?}: {said}");
        assert_eq!(
            args.windows(2).any(|pair| pair == ["-p", &port.to_string()]),
            port != 22,
            "{form:?}: {said}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Each refusal of a form a user may well write says what is wrong with it.
#[test]
fn a_refusal_says_what_to_write() {
    for (form, part) in [
        ("git@example.com@git.example.com:org/r.git", "more than one @"),
        (
            "ssh://me@example.com@git.example.com/org/r.git",
            "user name has a character",
        ),
        (
            "git@git.example.com:org/my repo.git",
            "white space in it: write a space",
        ),
        ("https://git.example.com/org/my repo.git", "%20"),
        ("https://listed.example\\@other.example/r.git", "a backslash"),
    ] {
        let refused = RemoteUrl::parse(form).unwrap_err();
        assert!(refused.contains(part), "{form}: {refused}");
    }
    let encoded = RemoteUrl::parse("ssh://git@git.example.com/org/my%20repo.git").unwrap();
    assert_eq!(encoded.as_str(), "ssh://git@git.example.com/org/my%20repo.git");
}

/// Where a redirect leads, as the address to give for the repository: never with a credential.
#[test]
fn a_redirect_is_read_as_the_repositorys_new_address() {
    let read = RemoteUrl::parse("https://me:pw@git.example.com/old.git/").unwrap();
    assert_eq!(
        read.info_refs().as_deref(),
        Some("https://git.example.com/old.git/info/refs?service=git-upload-pack")
    );
    for (location, wanted) in [
        (
            "/new.git/info/refs?service=git-upload-pack",
            "https://git.example.com/new.git",
        ),
        (
            "https://you:pw@other.example:8443/r.git/info/refs?service=git-upload-pack",
            "https://other.example:8443/r.git",
        ),
        ("/users/sign_in?token=x#y", "https://git.example.com/users/sign_in"),
    ] {
        assert_eq!(read.redirected(location).as_deref(), Some(wanted));
    }
    let ssh = RemoteUrl::parse("ssh://git@git.example.com/r.git").unwrap();
    assert_eq!(ssh.info_refs(), None);
}

/// git's own protocol has nothing else to be pinned by: its address is written with the one that was checked.
#[test]
fn an_address_takes_the_place_of_the_host() {
    let read = RemoteUrl::parse("git://git.example.com/org/r.git").unwrap();
    assert_eq!((read.scheme(), read.port()), (RemoteScheme::Git, 9418));
    assert_eq!(
        read.at_address("93.184.216.34".parse().unwrap()).as_deref(),
        Some("git://93.184.216.34/org/r.git")
    );
    assert_eq!(
        read.at_address("2606:2800:220:1::1".parse().unwrap()).as_deref(),
        Some("git://[2606:2800:220:1::1]/org/r.git")
    );
}
