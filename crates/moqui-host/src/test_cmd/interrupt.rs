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

//! The embedded Postgres of a scratch runtime stopped however a run ends.
//!
//! `pg_ctl` starts the postmaster in a session of its own, so it outlives the test process: a run stopped by SIGINT,
//! SIGTERM or SIGHUP, or by Ctrl-C on Windows, skips the fixture's drop and leaves the postmaster running on a
//! `mt-<pid>-<hex>` scratch directory. Once a scratch runtime is tracked, those signals stop its postmasters and
//! remove it (a kept one stays), then end the process. A run that is killed outright is cleaned up by the next one:
//! [`remove_stale`] stops the postmasters of the scratch runtimes whose process is gone.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use moqui_lib::sync::lock;

/// A tracked scratch runtime, the install whose `pg_ctl` stops its postmasters, and whether `--keep` keeps it.
struct Tracked {
    dir: PathBuf,
    install: PathBuf,
    keep: bool,
}

static TRACKED: Mutex<Vec<Tracked>> = Mutex::new(Vec::new());

/// Set once the `--serve` server is up: it stops on the signals itself, and removes the scratch runtime after.
static SERVING: AtomicBool = AtomicBool::new(false);

/// Stop the postmasters of `dir` and remove it, unless kept, when the process gets SIGINT, SIGTERM or SIGHUP.
pub(super) fn track(dir: &Path, install: PathBuf, keep: bool) {
    watch_signals();
    lock(&TRACKED).push(Tracked {
        dir: dir.to_path_buf(),
        install,
        keep,
    });
}

/// `dir` is removed, or about to be: a signal no longer touches it.
pub(super) fn untrack(dir: &Path) {
    lock(&TRACKED).retain(|tracked| tracked.dir != dir);
}

/// The `--serve` server handles the signals from here on.
pub(super) fn server_started() {
    SERVING.store(true, Ordering::Relaxed);
}

/// The data directories of a scratch runtime that a postmaster may run on: the entity cluster and each sim overlay.
fn data_dirs(dir: &Path) -> Vec<PathBuf> {
    let cluster = dir.join("db/embedded");
    let mut dirs = vec![cluster.join("data")];
    if let Ok(entries) = std::fs::read_dir(&cluster) {
        dirs.extend(
            entries
                .flatten()
                .filter(|entry| entry.file_name().to_str().is_some_and(|name| name.starts_with("sim-")))
                .map(|entry| entry.path().join("data")),
        );
    }
    dirs
}

/// Stop each postmaster of a scratch runtime: at once when the runtime goes, cleanly when it is kept.
fn stop_postmasters(dir: &Path, install: &Path, keep: bool) {
    let mode = if keep { "fast" } else { "immediate" };
    for data_dir in data_dirs(dir) {
        crate::db::embedded::stop_postmaster(&data_dir, install, mode);
    }
}

/// The pid in a scratch runtime's name, `mt-<pid>-<hex>`.
fn owner_pid(name: &str) -> Option<u32> {
    let (pid, suffix) = name.strip_prefix("mt-")?.split_once('-')?;
    if suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    pid.parse().ok()
}

/// Stop the postmasters of the scratch runtimes under this scratch parent whose process is gone, and remove those runtimes unless
/// kept with `--keep`. A runtime of a live process, or of another user, is left as it is.
pub(super) fn remove_stale(parent: &Path, install: &Path) {
    let Ok(entries) = std::fs::read_dir(parent) else {
        return;
    };
    let own = std::process::id();
    for entry in entries.flatten() {
        let Some(pid) = entry.file_name().to_str().and_then(owner_pid) else {
            continue;
        };
        let dir = entry.path();
        if pid == own
            || crate::db::embedded::process_live(pid)
            || !entry.file_type().is_ok_and(|kind| kind.is_dir())
            || !owned(&dir)
        {
            continue;
        }
        let keep = dir.join(KEEP_MARK).exists();
        stop_postmasters(&dir, install, keep);
        if keep {
            continue;
        }
        tracing::info!(
            "Removing the scratch runtime {} of process {pid}, which is gone",
            dir.display()
        );
        remove_scratch(&dir);
    }
}

/// The file in a scratch runtime kept with `--keep`, which [`remove_stale`] leaves in place.
pub(super) const KEEP_MARK: &str = ".moqui-test-keep";

/// What the branch of a worktree that a spec makes of the checkout's own repository begins with, before the process id and a `-`
/// (`runtime/components/dev/dev-aide/test/agent/WorkerEvals.js`): nothing else makes one so.
const SCRATCH_BRANCH: &str = "agent/scratch-";

/// Take the git worktrees in the scratch runtime `dir` (`worktrees/`, which Dev AIDE makes there) out of the repositories they
/// are of: with the directory alone gone, git would keep each, and its branch. Then delete the branches of the checkout's
/// repository whose names say that the process of this runtime made them, one killed before its worktree was there too.
fn drop_worktrees(dir: &Path) {
    let git = |at: &Path, args: &[&str]| {
        let mut command = std::process::Command::new("git");
        command
            .args(["-c", "core.hooksPath=/dev/null", "-C"])
            .arg(at)
            .args(args);
        let out = command.stdin(std::process::Stdio::null()).output().ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    for entry in std::fs::read_dir(dir.join("worktrees")).into_iter().flatten().flatten() {
        let worktree = entry.path();
        // a worktree's own `.git` is a file; a repository of a spec's is left to the removal of the runtime
        if !worktree.join(".git").is_file() {
            continue;
        }
        let Some(common) = git(&worktree, &["rev-parse", "--path-format=absolute", "--git-common-dir"]) else {
            continue;
        };
        let location = worktree.display().to_string();
        let remove = ["worktree", "remove", "--force", "--force", &location];
        if git(Path::new(&common), &remove).is_none() {
            tracing::warn!("could not remove the worktree {location} from {common}");
        }
    }
    let name = dir.file_name().and_then(|name| name.to_str());
    let (Some(pid), Some(parent)) = (name.and_then(owner_pid), dir.parent()) else {
        return;
    };
    let made = format!("refs/heads/{SCRATCH_BRANCH}{pid}-*");
    let made = git(parent, &["for-each-ref", "--format=%(refname:short)", &made]).unwrap_or_default();
    for branch in made.lines() {
        if git(parent, &["branch", "-D", branch]).is_none() {
            tracing::warn!("could not delete the branch {branch} that a killed test run made");
        }
    }
}

/// Remove `dir`. A directory link inside it (a symlink, or a junction on Windows) is taken off first, so the
/// directory it names stays. What is left, the copied conf and the database, then goes. A directory that is already
/// gone is not an error. A link that is still there on Windows is left in place: removing the tree would follow it.
///
/// On Windows a postmaster that has just been stopped still holds its files for a moment (`ERROR_SHARING_VIOLATION`,
/// os error 32, or access denied, os error 5). The removal waits those out.
pub(super) fn remove_scratch(dir: &Path) {
    drop_worktrees(dir);
    #[cfg(unix)]
    for data in data_dirs(dir) {
        crate::db::embedded::remove_scratch_socket(&data);
    }
    if !detach_links(dir) {
        tracing::warn!(
            "could not remove the scratch runtime {}: a link inside it is still there",
            dir.display()
        );
        return;
    }
    if let Err(err) = remove_tree(dir) {
        tracing::warn!("could not remove the scratch runtime {}: {err}", dir.display());
    }
}

/// Remove `dir`. Already gone is success: another run's sweep may have removed it first. On Windows a sharing or
/// access error is retried for a few seconds.
fn remove_tree(dir: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        let started = std::time::Instant::now();
        loop {
            match std::fs::remove_dir_all(dir) {
                Ok(()) => return Ok(()),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(err) if file_locked(&err) && started.elapsed() < std::time::Duration::from_secs(5) => {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                Err(err) => return Err(err),
            }
        }
    }
    #[cfg(not(windows))]
    match std::fs::remove_dir_all(dir) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// `ERROR_SHARING_VIOLATION` (32) or `ERROR_ACCESS_DENIED` (5): a file in the tree is still open.
#[cfg(windows)]
fn file_locked(err: &std::io::Error) -> bool {
    matches!(err.raw_os_error(), Some(32 | 5))
}

/// `true` when every directory link under `dir` is gone. A real directory is left for [`std::fs::remove_dir_all`].
/// The names are what a scratch runtime links: a component set as one directory, each add-on component on its own,
/// the install and Chromium. The add-on directory itself is real, so its children are the links.
fn detach_links(dir: &Path) -> bool {
    let mut clear = true;
    for name in [
        "components/base",
        "components/dev",
        "components/test",
        "install",
        "chromium",
    ] {
        clear &= detach_dir(&dir.join(name));
    }
    // the old set directories, so a scratch runtime from before `components/` is still safe to remove
    for name in ["base-component", "dev-component"] {
        clear &= detach_dir(&dir.join(name));
    }
    for name in ["components/addon", "component"] {
        if let Ok(entries) = std::fs::read_dir(dir.join(name)) {
            for entry in entries.flatten() {
                clear &= detach_dir(&entry.path());
            }
        }
    }
    for name in ["MoquiConf.xml", "components/components.xml"] {
        let path = dir.join(name);
        let _ = std::fs::remove_file(&path);
        // a file link that did not go must not be followed either
        if is_link(&path) {
            clear = false;
        }
    }
    clear
}

/// Remove a directory link at `path`. A path that is not there counts as done. On Windows a link that
/// [`std::fs::remove_dir`] leaves behind stops the removal of the tree; elsewhere the tree removal does not follow a
/// link, so a link left here is still safe.
fn detach_dir(path: &Path) -> bool {
    if std::fs::symlink_metadata(path).is_err() {
        return true;
    }
    if std::fs::remove_dir(path).is_ok() {
        return true;
    }
    #[cfg(windows)]
    {
        !is_link(path)
    }
    #[cfg(not(windows))]
    {
        true
    }
}

fn is_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

#[cfg(unix)]
fn owned(dir: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    // SAFETY: `geteuid` has no preconditions and does not fail.
    let uid = unsafe { libc::geteuid() };
    std::fs::symlink_metadata(dir).is_ok_and(|meta| meta.uid() == uid)
}

/// The owner of `dir` is this process. On Windows that is the token owner, the SID a new object of this process
/// receives. A directory under `C:\` inherits Authenticated Users' Modify, so a write probe would accept another
/// user's leftover scratch runtime and the sweep would remove it. A missing path, a refused read, or a PowerShell
/// that did not start counts as not owned, and the directory stays. The owner is read through .NET rather than
/// `Get-Acl`: Windows PowerShell started from PowerShell 7 inherits its `PSModulePath` and cannot load the module
/// `Get-Acl` is in, so that variable is not passed on either.
#[cfg(windows)]
fn owned(dir: &Path) -> bool {
    std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            concat!(
                "$ErrorActionPreference = 'Stop'; ",
                "$mine = [Security.Principal.WindowsIdentity]::GetCurrent().Owner.Value; ",
                "$owner = [IO.Directory]::GetAccessControl($env:MOQUI_OWNED_DIR, ",
                "[Security.AccessControl.AccessControlSections]::Owner)",
                ".GetOwner([Security.Principal.SecurityIdentifier]).Value; ",
                "if ($owner -eq $mine) { exit 0 } else { exit 1 }"
            ),
        ])
        .env("MOQUI_OWNED_DIR", dir)
        .env_remove("PSModulePath")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[cfg(not(any(unix, windows)))]
fn owned(_dir: &Path) -> bool {
    false
}

/// What a run on the runtime's own database puts back there first, and that runtime.
struct BeforeExit {
    work: fn(),
    runtime: PathBuf,
}

static BEFORE_EXIT: Mutex<Option<BeforeExit>> = Mutex::new(None);

/// Run `work` when the process gets one of the signals, before it stops the database of `runtime`, if it started it,
/// and ends.
#[cfg_attr(not(feature = "llm"), allow(dead_code))]
pub(super) fn before_exit(work: fn(), runtime: &Path) {
    watch_signals();
    *lock(&BEFORE_EXIT) = Some(BeforeExit {
        work,
        runtime: runtime.to_path_buf(),
    });
}

/// How long the work before the end may take.
const BEFORE_EXIT_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Clean up what is tracked, then end the process with the status of the signal.
pub(super) fn interrupted(status: i32) -> ! {
    if let Some(BeforeExit { work, runtime }) = lock(&BEFORE_EXIT).take() {
        eprintln!("Interrupted, putting back what the run changed in the database");
        let (done, ended) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            work();
            let _ = done.send(());
        });
        if ended.recv_timeout(BEFORE_EXIT_LIMIT).is_err() {
            eprintln!(
                "It was not all put back in time: see the LlmFeatureBinding and LlmModel rows, the reasoning level of the \
                 agents, the LlmQuota row AGENT_EVAL_NO_LIMIT and the open agent runs"
            );
        }
        let install = crate::db::embedded::shared_install_dir(&runtime, &runtime.join("db/embedded"));
        for data_dir in data_dirs(&runtime) {
            crate::db::embedded::stop_own_postmaster(&data_dir, &install);
        }
    }
    let tracked = std::mem::take(&mut *lock(&TRACKED));
    for Tracked { dir, install, keep } in tracked {
        eprintln!("Interrupted, stopping the test database in {}", dir.display());
        stop_postmasters(&dir, &install, keep);
        if !keep {
            remove_scratch(&dir);
        }
    }
    std::process::exit(status);
}

/// Listen for SIGINT, SIGTERM and SIGHUP on a thread of its own, once. The handlers are registered before this returns,
/// so no signal after it ends the process the default way.
#[cfg(unix)]
fn watch_signals() {
    static WATCHING: std::sync::Once = std::sync::Once::new();
    WATCHING.call_once(|| {
        use tokio::signal::unix::{signal, SignalKind};
        let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(runtime) => runtime,
            Err(err) => {
                tracing::warn!("Not watching for signals, an interrupted run may leave its database running: {err}");
                return;
            }
        };
        let signals = {
            let _entered = runtime.enter();
            (
                signal(SignalKind::interrupt()),
                signal(SignalKind::terminate()),
                signal(SignalKind::hangup()),
            )
        };
        let (Ok(mut interrupt), Ok(mut terminate), Ok(mut hangup)) = signals else {
            tracing::warn!("Not watching for signals, an interrupted run may leave its database running");
            return;
        };
        let started = std::thread::Builder::new()
            .name("moqui-test-signals".to_string())
            .spawn(move || {
                runtime.block_on(async {
                    loop {
                        let status = tokio::select! {
                            _ = interrupt.recv() => 130,
                            _ = terminate.recv() => 143,
                            _ = hangup.recv() => 129,
                        };
                        if !SERVING.load(Ordering::Relaxed) {
                            interrupted(status);
                        }
                    }
                });
            });
        if let Err(err) = started {
            tracing::warn!("Not watching for signals, an interrupted run may leave its database running: {err}");
        }
    });
}

/// Listen for Ctrl-C, once. The handler is registered before this returns.
#[cfg(windows)]
fn watch_signals() {
    static WATCHING: std::sync::Once = std::sync::Once::new();
    WATCHING.call_once(|| {
        let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(runtime) => runtime,
            Err(err) => {
                tracing::warn!("Not watching for signals, an interrupted run may leave its database running: {err}");
                return;
            }
        };
        let ctrl = {
            let _entered = runtime.enter();
            match tokio::signal::windows::ctrl_c() {
                Ok(ctrl) => ctrl,
                Err(err) => {
                    tracing::warn!(
                        "Not watching for signals, an interrupted run may leave its database running: {err}"
                    );
                    return;
                }
            }
        };
        let started = std::thread::Builder::new()
            .name("moqui-test-signals".to_string())
            .spawn(move || {
                runtime.block_on(async {
                    let mut ctrl = ctrl;
                    loop {
                        if ctrl.recv().await.is_none() {
                            break;
                        }
                        if !SERVING.load(Ordering::Relaxed) {
                            interrupted(130);
                        }
                    }
                });
            });
        if let Err(err) = started {
            tracing::warn!("Not watching for signals, an interrupted run may leave its database running: {err}");
        }
    });
}

#[cfg(not(any(unix, windows)))]
fn watch_signals() {}

#[cfg(test)]
mod tests {
    use super::owner_pid;

    #[cfg(unix)]
    #[test]
    fn stale_cleanup_is_limited_to_real_directories_in_the_selected_parent() {
        let root = moqui_lib::private_fs::new_dir_in(&std::env::temp_dir(), "moqui-test-sweep").unwrap();
        let parent = root.join("runtime/tmp");
        let stale = parent.join("mt-2147483647-1");
        let kept = parent.join("mt-2147483647-2");
        let active = parent.join(format!("mt-{}-3", std::process::id()));
        let sibling = root.join("other/tmp/mt-2147483647-4");
        for dir in [&stale, &kept, &active, &sibling] {
            std::fs::create_dir_all(dir).unwrap();
        }
        std::fs::write(kept.join(super::KEEP_MARK), "").unwrap();
        let link = parent.join("mt-2147483647-5");
        std::os::unix::fs::symlink(&sibling, &link).unwrap();
        super::remove_stale(&parent, &root.join("install"));
        assert!(!stale.exists());
        assert!(kept.is_dir() && active.is_dir() && sibling.is_dir() && link.is_symlink());
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The next run takes what a killed one left out of the checkout's repository too: the worktree, and the branch that its name
    /// says the killed process made. Another branch, which a person may work on, stays.
    #[cfg(unix)]
    #[test]
    fn a_stale_runtimes_worktrees_go_from_their_repository() {
        let root = moqui_lib::private_fs::new_dir_in(&std::env::temp_dir(), "moqui-test-sweep").unwrap();
        let repository = root.join("repository");
        let parent = repository.join("runtime/tmp");
        let stale = parent.join("mt-2147483647-1");
        std::fs::create_dir_all(&repository).unwrap();
        std::fs::create_dir_all(stale.join("worktrees")).unwrap();
        let git = |args: &[&str]| {
            let set = [
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@example.com",
                "-c",
                "commit.gpgsign=false",
            ];
            let mut command = std::process::Command::new("git");
            let out = command
                .arg("-C")
                .arg(&repository)
                .args(set)
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "{args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).to_string()
        };
        git(&["init", "-q", "-b", "master"]);
        git(&["commit", "-q", "--allow-empty", "-m", "Start"]);
        for (name, branch) in [("one", "agent/scratch-2147483647-5"), ("two", "agent/100001")] {
            let at = stale.join("worktrees").join(name).display().to_string();
            git(&["worktree", "add", "-q", "-b", branch, &at]);
            std::fs::write(stale.join("worktrees").join(name).join("new.txt"), "x").unwrap();
        }
        // killed before its worktree was there, and one of a process that may be at work
        git(&["branch", "agent/scratch-2147483647-6"]);
        git(&["branch", "agent/scratch-21474836-6"]);
        super::remove_stale(&parent, &root.join("install"));
        assert!(!stale.exists());
        assert_eq!(git(&["worktree", "list"]).lines().count(), 1);
        let left = git(&["branch", "--format=%(refname:short)"]);
        assert_eq!(left, "agent/100001\nagent/scratch-21474836-6\nmaster\n");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_owner_pid_is_read_from_the_scratch_runtime_name() {
        assert_eq!(owner_pid("mt-1234-1a2b3c"), Some(1234));
        assert_eq!(owner_pid("mt-1234-"), None);
        assert_eq!(owner_pid("mt-1234-xyz"), None);
        assert_eq!(owner_pid("mt-abc-1a2b"), None);
        assert_eq!(owner_pid("moqui-1234-1a2b"), None);
    }

    /// A file held open with no share is os error 32. The holder lets go, and the directory goes with it.
    #[cfg(windows)]
    #[test]
    fn a_locked_scratch_directory_is_removed_once_the_holder_exits() {
        let dir = std::env::temp_dir().join(format!("mt-lock-{}-1", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("held");
        std::fs::write(&file, b"x").unwrap();
        let mut holder = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                concat!(
                    "$f = [System.IO.File]::Open($env:MOQUI_HELD_FILE, [System.IO.FileMode]::Open, ",
                    "[System.IO.FileAccess]::Read, [System.IO.FileShare]::None); ",
                    "Start-Sleep -Milliseconds 1200; $f.Dispose()"
                ),
            ])
            .env("MOQUI_HELD_FILE", &file)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !file_is_locked(&file) {
            assert!(
                holder.try_wait().unwrap().is_none(),
                "the holder exited before locking the file"
            );
            assert!(std::time::Instant::now() < deadline, "the file was not locked");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        super::remove_scratch(&dir);
        let _ = holder.kill();
        let _ = holder.wait();
        assert!(!dir.exists(), "the scratch directory was left");
    }

    /// The owner SID of a directory this process just created is this process's token owner, and the check writes no
    /// probe file.
    #[cfg(windows)]
    #[test]
    fn a_directory_this_process_created_is_owned() {
        let dir = std::env::temp_dir().join(format!("mt-owned-{}-1", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(super::owned(&dir), "a directory this process created was not owned");
        let probe = dir.join(format!(".moqui-test-owned-{}", std::process::id()));
        assert!(!probe.exists(), "the ownership check left a probe file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `C:\Windows` is TrustedInstaller's, and a path that is not there has no owner.
    #[cfg(windows)]
    #[test]
    fn a_directory_this_process_did_not_create_is_not_owned() {
        assert!(!super::owned(std::path::Path::new(r"C:\Windows")));
        let missing = std::env::temp_dir().join(format!("mt-owned-missing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&missing);
        assert!(!super::owned(&missing));
    }

    #[cfg(windows)]
    fn file_is_locked(path: &std::path::Path) -> bool {
        match std::fs::OpenOptions::new().read(true).write(true).open(path) {
            Ok(opened) => {
                drop(opened);
                false
            }
            Err(err) => matches!(err.raw_os_error(), Some(32 | 5)),
        }
    }
}
