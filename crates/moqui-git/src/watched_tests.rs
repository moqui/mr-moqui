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
use std::time::{Duration, Instant};

use gix::protocol::transport::client::blocking_io::Transport;
use gix::protocol::transport::client::{MessageKind, WriteMode};
use gix::protocol::transport::{Protocol, Service};

use super::{git_transport, SshTransport, Stop};
use crate::fs::{fetch, Credentials, FsStore};
use crate::store::GitStore;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("moqui-git-watched-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn ssh(command: &str, stop: &Stop) -> SshTransport {
    let url = gix::url::parse("ssh://git@127.0.0.1/org/r.git").unwrap();
    SshTransport::new(url, command.to_string(), Protocol::V2, stop)
}

/// Tell the fetch to stop in a moment; when it was.
fn stopping(stop: &Stop) -> std::thread::JoinHandle<Instant> {
    let telling = stop.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        telling.now();
        Instant::now()
    })
}

/// What a handshake fails with when it is told to stop after a moment, and how long after that.
fn stopped(transport: &mut dyn Transport, stop: &Stop) -> (String, Duration) {
    let teller = stopping(stop);
    let failed = transport.handshake(Service::UploadPack, &[]).err().unwrap();
    let after = teller.join().unwrap().elapsed();
    (crate::fs::error_text(&failed), after)
}

/// Whether the process whose id the file `pid` has ends within a few seconds: its parent may have to be waited for.
fn ends(pid: &Path) -> bool {
    let pid: i32 = std::fs::read_to_string(pid).unwrap().trim().parse().unwrap();
    let pid = rustix::process::Pid::from_raw(pid).unwrap();
    let since = Instant::now();
    while rustix::process::test_kill_process(pid).is_ok() {
        if since.elapsed() > Duration::from_secs(5) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

#[test]
fn a_remote_that_sends_nothing_is_left_when_the_fetch_is_told_to_stop() {
    let dir = scratch("silent");
    let pid = dir.join("pid");
    let stop = Stop::default();
    // a wrapper around a program that says nothing, and ends by itself were it left
    let mut remote = ssh(&format!("sh -c 'sleep 20 & echo $! >{}; wait'", pid.display()), &stop);
    let (said, after) = stopped(&mut remote, &stop);
    assert!(said.contains("told to stop"), "{said}");
    assert!(after < Duration::from_secs(5), "{after:?}");
    assert!(ends(&pid), "what the wrapper started ended with it");

    // a git:// server that takes the connection and says nothing
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("git://{}/r.git", listener.local_addr().unwrap());
    let stop = Stop::default();
    let mut remote = git_transport(&gix::url::parse(url.as_str()).unwrap(), Protocol::V2, &stop).unwrap();
    let (said, after) = stopped(&mut remote, &stop);
    assert!(said.contains("told to stop"), "{said}");
    assert!(after < Duration::from_secs(5), "{after:?}");
    let _ = std::fs::remove_dir_all(dir);
}

/// Send `remote`, whose handshake is answered, more than its connection holds, until that fails; how long after the
/// fetch was told to stop.
fn sent_until_stopped(remote: &mut dyn Transport, stop: &Stop) -> Duration {
    drop(
        remote
            .handshake(Service::UploadPack, &[])
            .map_err(|err| crate::fs::error_text(&err))
            .unwrap(),
    );
    let teller = stopping(stop);
    let mut request = remote.request(WriteMode::Binary, MessageKind::Flush, false).unwrap();
    let wants = vec![b'w'; 60_000];
    let failed = (0..2_000).find_map(|_| std::io::Write::write_all(&mut request, &wants).err());
    let after = teller.join().unwrap().elapsed();
    assert!(failed.is_some(), "the remote took all of it");
    after
}

#[test]
fn a_remote_that_reads_nothing_is_left_when_the_fetch_is_told_to_stop() {
    // its capabilities, and then it neither reads nor sends
    let answer = "000eversion 2\n0000";
    let stop = Stop::default();
    let mut remote = ssh("sh -c 'printf \"000eversion 2\\n0000\"; exec sleep 20'", &stop);
    let after = sent_until_stopped(&mut remote, &stop);
    assert!(after < Duration::from_secs(5), "{after:?}");

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("git://{}/r.git", listener.local_addr().unwrap());
    let (done, wait) = std::sync::mpsc::channel::<()>();
    let server = std::thread::spawn(move || {
        let (mut taken, _) = listener.accept().unwrap();
        std::io::Write::write_all(&mut taken, answer.as_bytes()).unwrap();
        let _ = wait.recv();
    });
    let stop = Stop::default();
    let mut remote = git_transport(&gix::url::parse(url.as_str()).unwrap(), Protocol::V2, &stop).unwrap();
    let after = sent_until_stopped(remote.as_mut(), &stop);
    assert!(after < Duration::from_secs(5), "{after:?}");
    drop(done);
    server.join().unwrap();
}

#[test]
fn why_ssh_ended_is_what_the_fetch_says() {
    let stop = Stop::default();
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
