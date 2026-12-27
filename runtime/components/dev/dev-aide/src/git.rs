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

//! The git layer (plans/archive/design-dev-aide.md 4.2, D5): the developer's own `git` (the conf's `git-command`) on working
//! trees, with their config, hooks, signing and credentials. Never through a shell: arguments are argv, paths after `--`,
//! `-c core.quotepath=off -c color.ui=false`, `LC_ALL=C` for parsed output, `GIT_TERMINAL_PROMPT=0` so nothing prompts,
//! and `GIT_OPTIONAL_LOCKS=0` for reads so status polling never takes the index lock from the developer's terminal. One
//! write at a time per repository; reads in parallel; reads time out after 15 s and network commands after 300 s.

// hemp: dev-aide:outline/Changes dev-aide:outline/History
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use moqui_lib::error::Error;
use moqui_lib::sync::lock;
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Read,
    Write,
    /// A write that runs nothing the repository's config names, as a read runs nothing: a worktree's removal.
    QuietWrite,
    Network,
}

#[derive(Clone, Debug)]
pub struct Git {
    pub command: String,
    pub read_timeout: Duration,
    pub network_timeout: Duration,
    pub write_timeout: Duration,
}

/// A long command's progress (plans/archive/design-dev-aide.md 4.2): its `--progress` lines handed to `sink` as they come, at
/// most a few a second and the last always, and Cancel by `id` ([`cancel`]) while it runs.
pub struct Progress {
    pub id: String,
    pub sink: Box<dyn Fn(&str) + Send + Sync>,
}

fn running() -> &'static Mutex<HashMap<String, Arc<AtomicBool>>> {
    static RUNNING: OnceLock<Mutex<HashMap<String, Arc<AtomicBool>>>> = OnceLock::new();
    RUNNING.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Ask the command running as operation `id` to stop; whether one was running.
#[must_use]
pub fn cancel(id: &str) -> bool {
    let running = lock(running());
    running.get(id).is_some_and(|flag| {
        flag.store(true, Ordering::SeqCst);
        true
    })
}

/// Whether a write of `repo` is waiting for another to finish.
#[must_use]
pub fn write_queued(repo: &Path) -> bool {
    write_lock(repo).try_lock().is_err()
}

#[derive(Clone, Debug)]
pub struct Output {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl Output {
    #[must_use]
    pub fn success(&self) -> bool {
        self.code == Some(0)
    }

    /// The error of a command that did not succeed: git's own message.
    ///
    /// # Errors
    ///
    /// Returns an error with git's message when the command failed.
    pub fn checked(self, what: &str) -> Result<Self, Error> {
        if self.success() {
            Ok(self)
        } else {
            let message = Some(self.stderr.trim())
                .filter(|text| !text.is_empty())
                .unwrap_or_else(|| self.stdout.trim());
            Err(Error::new(format!("git {what}: {}", crate::vcs::hide_logins(message))))
        }
    }
}

fn write_lock(repo: &Path) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    let locks = LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut locks = lock(locks);
    Arc::clone(locks.entry(repo.to_path_buf()).or_default())
}

impl Git {
    /// Whether the git command runs at all.
    #[must_use]
    pub fn available(&self) -> bool {
        Command::new(&self.command)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    /// Run `git args` in `repo`, with `env` added and `stdin` written to it.
    ///
    /// # Errors
    ///
    /// Returns an error when git cannot start or runs past its timeout (it is killed).
    pub fn run(
        &self,
        repo: &Path,
        mode: Mode,
        args: &[&str],
        env: &[(&str, String)],
        stdin: Option<&str>,
    ) -> Result<Output, Error> {
        self.run_with(repo, mode, args, env, stdin, None)
    }

    /// [`Git::run`] with its progress lines handed on and Cancel by the progress's id.
    ///
    /// # Errors
    ///
    /// Returns an error when git cannot start, runs past its timeout or is cancelled (it is killed).
    pub fn run_with(
        &self,
        repo: &Path,
        mode: Mode,
        args: &[&str],
        env: &[(&str, String)],
        stdin: Option<&str>,
        progress: Option<Progress>,
    ) -> Result<Output, Error> {
        self.run_inner(repo, mode, args, env, stdin, progress, None)
            .map(|(output, _)| output)
    }

    /// A read whose output is kept to its first `max_stdout` bytes, the rest not read: git stops when its pipe
    /// closes. Whether the output was cut (then the exit code is the broken pipe's, and the last line may be part of
    /// one).
    ///
    /// # Errors
    ///
    /// As [`Git::run`].
    pub fn read_capped(&self, repo: &Path, args: &[&str], max_stdout: usize) -> Result<(Output, bool), Error> {
        self.run_inner(repo, Mode::Read, args, &[], None, None, Some(max_stdout))
    }

    #[allow(clippy::too_many_arguments)]
    fn run_inner(
        &self,
        repo: &Path,
        mode: Mode,
        args: &[&str],
        env: &[(&str, String)],
        stdin: Option<&str>,
        progress: Option<Progress>,
        max_stdout: Option<usize>,
    ) -> Result<(Output, bool), Error> {
        // a command that changes a repository, or reaches a remote, is never run under a fence or in a sim (an agent's
        // read tool, a preview): it would be real, and nothing undoes it
        if mode != Mode::Read {
            let target = format!("git {}", args.first().copied().unwrap_or(""));
            let effect = if mode == Mode::Network {
                moqui_core::entity::fence::Effect::RemoteCall
            } else {
                moqui_core::entity::fence::Effect::Process
            };
            crate::workspace::unfenced(effect, &target)?;
        }
        let repo_lock = (mode != Mode::Read).then(|| write_lock(repo));
        let _held = repo_lock.as_deref().map(lock);
        let mut command = Command::new(&self.command);
        command.args(["-c", "core.quotepath=off", "-c", "color.ui=false"]);
        // a canonical root on Windows is verbatim (`\\?\C:\...`), which Git for Windows refuses as its directory
        let dir = moqui_lib::fs_link::plain_path(repo);
        // what the config is read with too, and once more below, over the defaults
        command.envs(env.iter().map(|(name, value)| (name, value)));
        if matches!(mode, Mode::Read | Mode::QuietWrite) {
            // a read runs nothing the repository's config names: no lazy fetch from a promisor remote (whose URL may
            // be ext::<command>), no fsmonitor, no hooks, no filter or diff program (moqui_lib::git_read)
            moqui_lib::git_read::harden(&mut command, dir.as_ref(), args)
                .map_err(|err| Error::new(format!("could not run {}: {err}", self.command)))?;
        } else {
            command.args(args).current_dir(dir);
        }
        command
            .env("LC_ALL", "C")
            .env("GIT_TERMINAL_PROMPT", "0")
            // a path the page names is that file, never a pattern (`a[1].xml`, `*`)
            .env("GIT_LITERAL_PATHSPECS", "1")
            .env("GIT_ASKPASS", "")
            .env("SSH_ASKPASS", "")
            .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if mode == Mode::Read {
            command.env("GIT_OPTIONAL_LOCKS", "0");
        }
        for (name, value) in env {
            command.env(name, value);
        }
        let mut child = command
            .spawn()
            .map_err(|err| Error::new(format!("could not run {}: {err}", self.command)))?;
        if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
            let text = text.to_string();
            std::thread::spawn(move || {
                let _ = pipe.write_all(text.as_bytes());
            });
        }
        // the output, at most `max` bytes of it (and whether there was more); the pipe closes as the thread ends
        let reader = |pipe: Option<Box<dyn Read + Send>>, max: Option<usize>| {
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                let mut capped = false;
                if let Some(pipe) = pipe {
                    match max {
                        Some(max) => {
                            let _ = pipe
                                .take(u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1))
                                .read_to_end(&mut bytes);
                            if bytes.len() > max {
                                bytes.truncate(max);
                                capped = true;
                            }
                        }
                        None => {
                            let mut pipe = pipe;
                            let _ = pipe.read_to_end(&mut bytes);
                        }
                    }
                }
                (String::from_utf8_lossy(&bytes).into_owned(), capped)
            })
        };
        let stdout = reader(
            child.stdout.take().map(|pipe| Box::new(pipe) as Box<dyn Read + Send>),
            max_stdout,
        );
        let cancelled = Arc::new(AtomicBool::new(false));
        let (stderr, id) = match progress {
            Some(progress) => {
                lock(running()).insert(progress.id.clone(), Arc::clone(&cancelled));
                let pipe = child.stderr.take();
                let id = progress.id.clone();
                (
                    std::thread::spawn(move || read_progress(pipe, &progress.sink)),
                    Some(id),
                )
            }
            None => {
                let pipe = child.stderr.take().map(|pipe| Box::new(pipe) as Box<dyn Read + Send>);
                let errors = reader(pipe, None);
                (
                    std::thread::spawn(move || errors.join().map(|(text, _)| text).unwrap_or_default()),
                    None,
                )
            }
        };
        let _registered = Registered(id);
        let timeout = match mode {
            Mode::Read => self.read_timeout,
            Mode::Write | Mode::QuietWrite => self.write_timeout,
            Mode::Network => self.network_timeout,
        };
        let deadline = Instant::now() + timeout;
        let status = loop {
            if let Some(status) = child.try_wait().map_err(|err| Error::new(format!("git: {err}")))? {
                break status;
            }
            if cancelled.load(Ordering::SeqCst) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Error::new(format!(
                    "git {} was cancelled",
                    args.iter().find(|arg| !arg.starts_with('-')).copied().unwrap_or("")
                )));
            }
            if Instant::now() > deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Error::new(format!(
                    "git {} ran past {} s and was stopped",
                    args.first().copied().unwrap_or(""),
                    timeout.as_secs()
                )));
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let (stdout, capped) = stdout.join().unwrap_or_default();
        Ok((
            Output {
                code: status.code(),
                stdout,
                stderr: stderr.join().unwrap_or_default(),
            },
            capped,
        ))
    }

    /// The status of `repo` by `args` (`--branch`, `--untracked-files=...`, `--` and paths), with what can be known of a file
    /// that a filter of the config changes, which a read does not run: one that is as git's checkout or stage left it, by
    /// the times and the size the index has of it, is not changed, and any other is [`StatusEntry::filtered`].
    ///
    /// # Errors
    ///
    /// Returns git's message when it fails.
    pub fn status(&self, repo: &Path, args: &[&str]) -> Result<Status, Error> {
        let mut status = parse_status(&self.read(repo, &[&["status", "--porcelain=v2", "-z"], args].concat())?);
        let changed: Vec<&str> = status
            .entries
            .iter()
            .filter(|entry| entry.worktree == 'M' && !entry.conflicted)
            .map(|entry| entry.path.as_str())
            .collect();
        let filtered = self.filtered(repo, &changed)?;
        if filtered.is_empty() {
            return Ok(status);
        }
        let left = self.as_git_left(repo, &filtered)?;
        for entry in &mut status.entries {
            if entry.worktree != 'M' || entry.conflicted {
                continue;
            }
            if left.contains(&entry.path) {
                entry.worktree = '.';
            } else {
                entry.filtered = filtered.contains(&entry.path);
            }
        }
        status
            .entries
            .retain(|entry| (entry.index, entry.worktree) != ('.', '.'));
        Ok(status)
    }

    /// Those of `paths` that a filter changes which a read does not run ([`moqui_lib::git_read::emptied_filters`]).
    ///
    /// # Errors
    ///
    /// Returns git's message when it fails.
    pub fn filtered(&self, repo: &Path, paths: &[&str]) -> Result<HashSet<String>, Error> {
        if paths.is_empty() {
            return Ok(HashSet::new());
        }
        let emptied = moqui_lib::git_read::emptied_filters(&self.command, &moqui_lib::fs_link::plain_path(repo))
            .map_err(|err| Error::new(format!("git config: {err}")))?;
        if emptied.is_empty() {
            return Ok(HashSet::new());
        }
        let args = ["check-attr", "-z", "--stdin", "filter"];
        let out = self
            .run(repo, Mode::Read, &args, &[], Some(&paths.join("\0")))?
            .checked("check-attr")?;
        // the path, the attribute and its value of each
        let parts: Vec<&str> = out.stdout.split('\0').collect();
        let (each, _) = parts.as_chunks::<3>();
        Ok(each
            .iter()
            .filter(|[_, _, filter]| emptied.iter().any(|name| name == filter))
            .map(|[path, _, _]| (*path).to_string())
            .collect())
    }

    /// Those of `paths` that nobody wrote since git did, by what the index has of each: its size, when it was written and when
    /// anything of it changed, which no program sets. None where the system does not say.
    fn as_git_left(&self, repo: &Path, paths: &HashSet<String>) -> Result<HashSet<String>, Error> {
        let mut left = HashSet::new();
        let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
        for some in paths.chunks(500) {
            let listed = self.read(repo, &[&["ls-files", "--debug", "-z", "--"], some].concat())?;
            let found = parse_index(&listed).into_iter().filter(|known| known.is(repo));
            left.extend(found.map(|known| known.path));
        }
        Ok(left)
    }

    /// Of `relatives` in the repository at `repo`, those whose `linguist-generated` attribute is set or true as the head
    /// of its main tree has its attributes committed: files their generator writes whole, never edited. A worktree's own
    /// `.gitattributes`, committed on its branch or not, and the main tree's uncommitted one count for nothing, so no agent
    /// marks a file of its own so. None when git does not say.
    #[must_use]
    pub fn generated(&self, repo: &Path, relatives: &[&str]) -> HashSet<String> {
        if relatives.is_empty() {
            return HashSet::new();
        }
        let list: String = relatives.iter().map(|path| format!("{path}\0")).collect();
        let args = [
            "check-attr",
            "-z",
            "--stdin",
            "--source=main-worktree/HEAD",
            "linguist-generated",
        ];
        match self.run(repo, Mode::Read, &args, &[], Some(&list)) {
            Ok(out) if out.success() => {
                let parts: Vec<&str> = out.stdout.split('\0').collect();
                parts
                    .chunks(3)
                    .filter(|part| part.len() == 3 && (part[2] == "set" || part[2] == "true"))
                    .map(|part| part[0].to_string())
                    .collect()
            }
            Ok(out) => {
                tracing::warn!("Dev AIDE: git check-attr in {}: {}", repo.display(), out.stderr.trim());
                HashSet::new()
            }
            Err(err) => {
                tracing::warn!("Dev AIDE: git check-attr in {}: {err}", repo.display());
                HashSet::new()
            }
        }
    }

    /// [`Self::generated`] of one path.
    #[must_use]
    pub fn is_generated(&self, repo: &Path, relative: &str) -> bool {
        self.generated(repo, &[relative]).contains(relative)
    }

    /// A read whose failure is an error.
    ///
    /// # Errors
    ///
    /// Returns git's message when it fails.
    pub fn read(&self, repo: &Path, args: &[&str]) -> Result<String, Error> {
        Ok(self
            .run(repo, Mode::Read, args, &[], None)?
            .checked(args.first().copied().unwrap_or(""))?
            .stdout)
    }
}

/// An operation's Cancel flag, dropped from the running ones when its command ends.
struct Registered(Option<String>);

impl Drop for Registered {
    fn drop(&mut self) {
        if let Some(id) = &self.0 {
            lock(running()).remove(id);
        }
    }
}

/// The stderr of a command with `--progress`: each line (git ends a progress line with a carriage return) to `sink`, at
/// most four a second and the last always, and the whole text kept as the answer's stderr.
fn read_progress(pipe: Option<std::process::ChildStderr>, sink: &(dyn Fn(&str) + Send + Sync)) -> String {
    let Some(mut pipe) = pipe else {
        return String::new();
    };
    let mut kept = Vec::new();
    let mut line = Vec::new();
    let mut last_sent = Instant::now() - Duration::from_secs(1);
    let mut pending = None::<String>;
    let mut buffer = [0u8; 4096];
    loop {
        let read = match pipe.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        for &byte in &buffer[..read] {
            kept.push(byte);
            if byte == b'\n' || byte == b'\r' {
                if !line.is_empty() {
                    pending = Some(String::from_utf8_lossy(&line).into_owned());
                    line.clear();
                }
            } else {
                line.push(byte);
            }
        }
        if let Some(text) = pending
            .as_ref()
            .filter(|_| last_sent.elapsed() >= Duration::from_millis(250))
        {
            sink(text);
            pending = None;
            last_sent = Instant::now();
        }
    }
    if !line.is_empty() {
        pending = Some(String::from_utf8_lossy(&line).into_owned());
    }
    if let Some(text) = pending {
        sink(&text);
    }
    // the progress lines are not part of the answer: keep the lines that end with a newline
    let text = String::from_utf8_lossy(&kept).into_owned();
    text.split('\n')
        .map(|line| line.rsplit('\r').next().unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n")
}

/// One changed path of `git status --porcelain=v2`.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StatusEntry {
    pub path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original: Option<String>,
    /// The index (staged) and work tree letters, `.` for unchanged; `?` both for untracked, `!` for ignored.
    pub index: char,
    pub worktree: char,
    pub conflicted: bool,
    /// A filter of the config changes it, which is not run to look at it, and it was touched: whether it differs from what is
    /// staged is not known ([`Git::status`]).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub filtered: bool,
}

/// What the index has of a file as git left it.
#[derive(Debug, Default, PartialEq, Eq)]
struct Left {
    path: String,
    /// Seconds and nanoseconds: of any change of the file, and of its text.
    changed: (i64, i64),
    written: (i64, i64),
    size: u64,
}

impl Left {
    /// Whether the file in `repo` is the one that git left.
    fn is(&self, repo: &Path) -> bool {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            std::fs::symlink_metadata(repo.join(&self.path)).is_ok_and(|meta| {
                meta.is_file()
                    && self.changed == (meta.ctime(), meta.ctime_nsec())
                    && self.written == (meta.mtime(), meta.mtime_nsec())
                    // git writes 0 for one to look at again, and 32 bits of any
                    && (self.size == 0 || self.size == meta.size() & 0xffff_ffff)
            })
        }
        #[cfg(not(unix))]
        {
            let _ = repo;
            false
        }
    }
}

/// Parse `git ls-files --debug -z`: each path, then lines of what the index has of it (`  ctime: 17:5`). One whose lines are not
/// as they are known has times that fit no file.
fn parse_index(out: &str) -> Vec<Left> {
    let mut found: Vec<Left> = Vec::new();
    // what is before a NUL is the lines of the path before and then the next path
    for part in out.split('\0') {
        let mut rest = part;
        while let Some(line) = rest.strip_prefix("  ") {
            let (line, after) = line.split_once('\n').unwrap_or((line, ""));
            rest = after;
            let Some(last) = found.last_mut() else { break };
            let time = |text: &str| {
                let (seconds, nanos) = text.trim().split_once(':')?;
                Some((seconds.parse().ok()?, nanos.parse().ok()?))
            };
            match line.split_once(':') {
                Some(("ctime", text)) => last.changed = time(text).unwrap_or_default(),
                Some(("mtime", text)) => last.written = time(text).unwrap_or_default(),
                Some(("size", text)) => {
                    let size = text.split_whitespace().next().and_then(|size| size.parse().ok());
                    last.size = size.unwrap_or(u64::MAX);
                }
                _ => {}
            }
        }
        if !rest.is_empty() {
            found.push(Left {
                path: rest.to_string(),
                ..Left::default()
            });
        }
    }
    found
}

impl StatusEntry {
    /// The one letter the tree shows: U for a conflict, ? untracked, ! ignored, else the work tree's change or the
    /// index's (M, A, D, R).
    #[must_use]
    pub fn letter(&self) -> char {
        if self.conflicted {
            return 'U';
        }
        let pick = if self.worktree != '.' {
            self.worktree
        } else {
            self.index
        };
        match pick {
            'T' => 'M',
            'C' => 'A',
            other => other,
        }
    }

    #[must_use]
    pub fn staged(&self) -> bool {
        !self.conflicted && self.index != '.' && self.index != '?' && self.index != '!'
    }

    #[must_use]
    pub fn unstaged(&self) -> bool {
        !self.conflicted && self.worktree != '.' && self.worktree != '?' && self.worktree != '!'
    }
}

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub oid: Option<String>,
    /// The branch, or None when detached.
    pub branch: Option<String>,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub entries: Vec<StatusEntry>,
}

/// Parse `git status --porcelain=v2 -z --branch` output.
#[must_use]
pub fn parse_status(out: &str) -> Status {
    let mut status = Status::default();
    let mut records = out.split('\0');
    while let Some(record) = records.next() {
        if record.is_empty() {
            continue;
        }
        if let Some(header) = record.strip_prefix("# ") {
            let (key, value) = header.split_once(' ').unwrap_or((header, ""));
            match key {
                "branch.oid" if value != "(initial)" => status.oid = Some(value.to_string()),
                "branch.head" if value != "(detached)" => status.branch = Some(value.to_string()),
                "branch.upstream" => status.upstream = Some(value.to_string()),
                "branch.ab" => {
                    for part in value.split_whitespace() {
                        if let Some(ahead) = part.strip_prefix('+') {
                            status.ahead = ahead.parse().unwrap_or(0);
                        } else if let Some(behind) = part.strip_prefix('-') {
                            status.behind = behind.parse().unwrap_or(0);
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        let kind = record.as_bytes()[0];
        match kind {
            b'1' | b'2' | b'u' => {
                // 1 XY sub mH mI mW hH hI path / 2 XY sub mH mI mW hH hI Xscore path NUL orig / u XY sub m1 m2 m3 mW h1 h2 h3 path
                let fields = match kind {
                    b'1' => 8,
                    b'2' => 9,
                    _ => 10,
                };
                let parts: Vec<&str> = record.splitn(fields + 1, ' ').collect();
                let Some(path) = parts.get(fields) else {
                    continue;
                };
                let xy: Vec<char> = parts.get(1).map_or_else(Vec::new, |xy| xy.chars().collect());
                let original = if kind == b'2' {
                    records.next().map(str::to_string)
                } else {
                    None
                };
                status.entries.push(StatusEntry {
                    path: (*path).to_string(),
                    original,
                    index: xy.first().copied().unwrap_or('.'),
                    worktree: xy.get(1).copied().unwrap_or('.'),
                    conflicted: kind == b'u',
                    filtered: false,
                });
            }
            b'?' | b'!' => {
                let mark = char::from(kind);
                status.entries.push(StatusEntry {
                    path: record.get(2..).unwrap_or_default().to_string(),
                    original: None,
                    index: mark,
                    worktree: mark,
                    conflicted: false,
                    filtered: false,
                });
            }
            _ => {}
        }
    }
    status
}

/// One commit of a log.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Commit {
    pub id: String,
    pub short_id: String,
    pub author_name: String,
    pub author_email: String,
    pub date: String,
    pub subject: String,
}

/// The `--format` that [`parse_log`] reads: fields split by US, commits by RS.
pub const LOG_FORMAT: &str = "--format=%H%x1f%h%x1f%an%x1f%ae%x1f%aI%x1f%s%x1e";

#[must_use]
pub fn parse_log(out: &str) -> Vec<Commit> {
    out.split('\u{1e}')
        .map(|record| record.trim_start_matches(['\n', '\r']))
        .filter(|record| !record.is_empty())
        .filter_map(|record| {
            let fields: Vec<&str> = record.split('\u{1f}').collect();
            (fields.len() >= 6).then(|| Commit {
                id: fields[0].to_string(),
                short_id: fields[1].to_string(),
                author_name: fields[2].to_string(),
                author_email: fields[3].to_string(),
                date: fields[4].to_string(),
                subject: fields[5].to_string(),
            })
        })
        .collect()
}

/// A local branch with its upstream, from `for-each-ref` with [`BRANCH_FORMAT`].
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Branch {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    pub current: bool,
}

pub const BRANCH_FORMAT: &str = "--format=%(refname:short)%1f%(upstream:short)%1f%(HEAD)";

#[must_use]
pub fn parse_branches(out: &str) -> Vec<Branch> {
    out.lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split('\u{1f}').collect();
            (fields.len() >= 3 && !fields[0].is_empty()).then(|| Branch {
                name: fields[0].to_string(),
                upstream: Some(fields[1].to_string()).filter(|upstream| !upstream.is_empty()),
                current: fields[2] == "*",
            })
        })
        .collect()
}

/// `git remote -v` as each remote's name and fetch URL.
#[must_use]
pub fn parse_remotes(out: &str) -> Vec<(String, String)> {
    let mut remotes: Vec<(String, String)> = Vec::new();
    for line in out.lines() {
        let mut parts = line.split_whitespace();
        let (Some(name), Some(url), kind) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        if kind != Some("(push)") && !remotes.iter().any(|(have, _)| have == name) {
            remotes.push((name.to_string(), url.to_string()));
        }
    }
    remotes
}

/// Whether a task's key may name it in a commit: one short line (at most 100 bytes, no control character), so a key
/// from a server or a request never adds lines of its own (a forged `Signed-off-by:`) to the message.
#[must_use]
pub fn task_key_valid(key: &str) -> bool {
    !key.trim().is_empty() && key.len() <= 100 && !key.chars().any(char::is_control)
}

/// The trailer line of a task: `Task: PROJ-12` for a work item's key; `Fixes #12` for an issue of the repository by its
/// number (plans/archive/design-dev-aide.md 21.6), which closes it when the commit reaches the default branch; a line that is a
/// closing keyword already (`Fixes PROJ-12`, `Closes #3`, `Resolves ...`) as it is.
#[must_use]
pub fn trailer_line(task: &str) -> String {
    let task = task.trim();
    let number = task
        .strip_prefix('#')
        .filter(|number| !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()));
    if number.is_some() {
        return format!("Fixes {task}");
    }
    let keyword = ["Fixes ", "Closes ", "Resolves "]
        .iter()
        .any(|keyword| task.starts_with(keyword) && task.len() > keyword.len());
    if keyword {
        task.to_string()
    } else {
        format!("Task: {task}")
    }
}

/// A commit message with a task's trailer ([`trailer_line`]) after a blank line, unless the message has it already.
#[must_use]
pub fn with_trailer(message: &str, task: Option<&str>) -> String {
    with_trailers(message, task, &[])
}

/// The key of the trailer that names an activity a commit delivers (plans/archive/Dev-HEMP.md H21, §3.5):
/// `Activity: my-site:story/FulfilOrder#a7k2`, one a line.
pub const ACTIVITY_KEY: &str = "Activity: ";

/// Whether `reference` may be an `Activity:` trailer: one short line ([`task_key_valid`]) that is an activity's
/// reference with its component (`my-site:story/FulfilOrder#a7k2`, H27), so a value from a request never adds a line.
#[must_use]
pub fn activity_reference_valid(reference: &str) -> bool {
    task_key_valid(reference)
        && !reference.chars().any(char::is_whitespace)
        && moqui_devkit::hemp::Reference::parse(reference)
            .is_some_and(|parsed| parsed.component.is_some() && parsed.dir() == Some("story") && parsed.id.is_some())
}

/// Whether `line` is a trailer of git's form, `Key: value`: the key letters, digits and `-`.
fn trailer_form(line: &str) -> bool {
    line.split_once(": ").is_some_and(|(key, value)| {
        !key.is_empty()
            && !value.trim().is_empty()
            && key.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    })
}

/// A commit message with a task's trailer ([`trailer_line`]) and an `Activity:` trailer for each of `activities`, each
/// line once: a task line the message has already, or an activity its body names ([`activity_lines`]), is not written
/// again. The `Key: value` lines go in one last
/// paragraph, joining one the message ends with when every line of it has that form; a closing keyword (`Fixes #12`)
/// has a paragraph of its own before it, since git's trailer parsing reads no paragraph that has a line not of that
/// form (plans/archive/Dev-HEMP.md §12).
#[must_use]
pub fn with_trailers(message: &str, task: Option<&str>, activities: &[String]) -> String {
    let message = message.trim_end();
    let have = |line: &str| message.lines().any(|written| written.trim() == line);
    let mut keyword: Option<String> = None;
    let mut trailers: Vec<String> = Vec::new();
    if let Some(task) = task.map(str::trim).filter(|task| !task.is_empty()) {
        let line = trailer_line(task);
        if !have(&line) {
            if trailer_form(&line) {
                trailers.push(line);
            } else {
                keyword = Some(line);
            }
        }
    }
    // an activity the body names already, as activity_lines reads it (an indented line is none)
    let named = activity_lines(message);
    for activity in activities.iter().map(|activity| activity.trim()) {
        let line = format!("{ACTIVITY_KEY}{activity}");
        if !activity.is_empty() && !named.iter().any(|have| have == activity) && !trailers.contains(&line) {
            trailers.push(line);
        }
    }
    let mut out = message.to_string();
    if let Some(keyword) = keyword {
        out.push_str("\n\n");
        out.push_str(&keyword);
    }
    if !trailers.is_empty() {
        // the last paragraph, when it is not the subject's and every line of it is `Key: value`, takes them
        let last = out.rsplit_once("\n\n").map(|(_, last)| last);
        let joins = last.is_some_and(|last| last.lines().all(|line| trailer_form(line.trim_end())));
        out.push_str(if joins { "\n" } else { "\n\n" });
        out.push_str(&trailers.join("\n"));
    }
    out.push('\n');
    out
}

/// The activities a commit message names: each line of its body (the subject left out) that is `Activity: ` and a
/// value, whole, from its first character, so an indented line is no trailer, and the value whole, so `#a7k` is not
/// `#a7k2`. Not git's trailer parsing, which reads nothing of a paragraph with a line such as `Fixes #12`, and not
/// `git log --grep`, which matches a part of a line (plans/archive/Dev-HEMP.md §3.5).
#[must_use]
pub fn activity_lines(message: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    for line in message.lines().skip(1) {
        let Some(value) = line.strip_prefix(ACTIVITY_KEY).map(str::trim_end) else {
            continue;
        };
        if !value.is_empty() && !value.starts_with(char::is_whitespace) && !found.iter().any(|have| have == value) {
            found.push(value.to_string());
        }
    }
    found
}

/// A run of lines that one commit last changed, from `git blame --porcelain`.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct BlameRange {
    /// The first and last line, from 1.
    pub from: u32,
    pub to: u32,
    pub commit: String,
    pub author: String,
    /// Seconds since the epoch.
    pub time: i64,
    pub summary: String,
}

/// Parse `git blame --porcelain` into ranges of consecutive lines of one commit. The commit's author, time and
/// summary come with its first group only, so they are kept by commit.
#[must_use]
pub fn parse_blame(out: &str) -> Vec<BlameRange> {
    let mut info: HashMap<String, (String, i64, String)> = HashMap::new();
    let mut ranges: Vec<BlameRange> = Vec::new();
    let mut current: Option<(String, u32)> = None;
    for line in out.lines() {
        if line.starts_with('\t') {
            let Some((commit, final_line)) = current.take() else {
                continue;
            };
            let (author, time, summary) = info.get(&commit).cloned().unwrap_or_default();
            match ranges.last_mut() {
                Some(last) if last.commit == commit && last.to + 1 == final_line => last.to = final_line,
                _ => ranges.push(BlameRange {
                    from: final_line,
                    to: final_line,
                    commit,
                    author,
                    time,
                    summary,
                }),
            }
            continue;
        }
        let mut words = line.split(' ');
        let first = words.next().unwrap_or("");
        if first.len() == 40 && first.chars().all(|ch| ch.is_ascii_hexdigit()) {
            let final_line = words.nth(1).and_then(|number| number.parse().ok()).unwrap_or(0);
            info.entry(first.to_string()).or_default();
            current = Some((first.to_string(), final_line));
            continue;
        }
        let Some((commit, _)) = &current else {
            continue;
        };
        let rest = line.split_once(' ').map_or("", |(_, rest)| rest);
        let entry = info.entry(commit.clone()).or_default();
        match first {
            "author" => entry.0 = rest.to_string(),
            "author-time" => entry.1 = rest.parse().unwrap_or(0),
            "summary" => entry.2 = rest.to_string(),
            _ => {}
        }
    }
    ranges
}

#[cfg(test)]
#[path = "git_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "git_cli_tests.rs"]
mod cli_tests;
