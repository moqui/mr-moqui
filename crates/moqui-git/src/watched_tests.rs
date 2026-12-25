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

//! An ssh remote played by a script on this machine: `ssh`'s arguments end with the program and the path it runs there.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gix::protocol::transport::client::blocking_io::Transport;
use gix::protocol::transport::{Protocol, Service};

use super::{git_transport, SshTransport};
use crate::fs::{fetch, Credentials, FsStore};
use crate::store::GitStore;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("moqui-git-watched-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn ssh(command: &str, stop: &Arc<AtomicBool>) -> SshTransport {
    let url = gix::url::parse("ssh://git@127.0.0.1/org/r.git").unwrap();
    SshTransport::new(url, command.to_string(), Protocol::V2, stop)
}

/// What a handshake fails with when it is told to stop after a moment, and how long after that.
fn stopped(transport: &mut dyn Transport, stop: &Arc<AtomicBool>) -> (String, Duration) {
    let telling = Arc::clone(stop);
    let teller = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        telling.store(true, Ordering::SeqCst);
        Instant::now()
    });
    let failed = transport.handshake(Service::UploadPack, &[]).err().unwrap();
    let after = teller.join().unwrap().elapsed();
    (crate::fs::error_text(&failed), after)
}

#[test]
fn a_remote_that_sends_nothing_is_left_when_the_fetch_is_told_to_stop() {
    let dir = scratch("silent");
    let pid = dir.join("pid");
    let stop = Arc::default();
    // a program that says nothing, and ends by itself were it left
    let mut remote = ssh(&format!("sh -c 'echo $$ >{}; exec sleep 20'", pid.display()), &stop);
    let (said, after) = stopped(&mut remote, &stop);
    assert!(said.contains("told to stop"), "{said}");
    assert!(after < Duration::from_secs(5), "{after:?}");
    let pid: i32 = std::fs::read_to_string(&pid).unwrap().trim().parse().unwrap();
    drop(remote);
    let pid = rustix::process::Pid::from_raw(pid).unwrap();
    assert!(
        rustix::process::test_kill_process(pid).is_err(),
        "its program ended with it"
    );

    // a git:// server that takes the connection and says nothing
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("git://{}/r.git", listener.local_addr().unwrap());
    let stop = Arc::default();
    let mut remote = git_transport(&gix::url::parse(url.as_str()).unwrap(), Protocol::V2, &stop).unwrap();
    let (said, after) = stopped(&mut remote, &stop);
    assert!(said.contains("told to stop"), "{said}");
    assert!(after < Duration::from_secs(5), "{after:?}");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn why_ssh_ended_is_what_the_fetch_says() {
    let stop = Arc::default();
    let mut remote = ssh("sh -c 'echo git@host: Permission denied >&2; exit 255' x", &stop);
    let failed = remote.handshake(Service::UploadPack, &[]).err().unwrap();
    let said = crate::fs::error_text(&failed);
    assert!(said.contains("Permission denied"), "{said}");
}

fn git(dir: &Path, args: &[&str]) {
    let ran = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .status()
        .unwrap();
    assert!(ran.success(), "git {args:?}");
}

/// A whole fetch over the operator's `ssh` command, from a remote that starts slowly.
#[test]
fn a_slow_remote_is_fetched_over_ssh() {
    let dir = scratch("slow");
    let theirs = dir.join("theirs");
    std::fs::create_dir_all(&theirs).unwrap();
    git(&theirs, &["init", "-q", "-b", "main"]);
    std::fs::write(theirs.join("a.txt"), "a file").unwrap();
    git(&theirs, &["add", "a.txt"]);
    git(
        &theirs,
        &[
            "-c",
            "user.name=A",
            "-c",
            "user.email=a@example.com",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            "one",
        ],
    );
    let program = dir.join("ssh");
    std::fs::write(
        &program,
        "while [ $# -gt 2 ]; do shift; done\nsleep 1\neval \"$1 $2\"\n",
    )
    .unwrap();
    let ours = dir.join("ours.git");
    drop(FsStore::init(&ours, "main").unwrap());
    let conf = ours.join("config");
    let was = std::fs::read_to_string(&conf).unwrap();
    std::fs::write(
        &conf,
        format!(
            "{was}\n[core]\n\tsshCommand = sh {}\n[ssh]\n\tvariant = ssh\n",
            program.display()
        ),
    )
    .unwrap();
    let url = format!("ssh://git@127.0.0.1{}", theirs.display());
    let fetched = fetch(&ours, &url, "main", &Credentials::default(), false, None, &|| Ok(()));
    assert!(fetched.is_ok(), "{:?}", fetched.err());
    assert_eq!(
        FsStore::init(&ours, "main")
            .unwrap()
            .list_refs("refs/heads/")
            .unwrap()
            .len(),
        1
    );
    let _ = std::fs::remove_dir_all(dir);
}
