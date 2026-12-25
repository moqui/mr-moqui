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

//! Whether the media helper's program has its `media` subcommand, asked once before the pool is started: a
//! moqui-gpl-helper built without FFmpeg (`./moq build` with no meson, say) has only `meshtastic`, ends at once on
//! `media`, and a pool of it would start it again with backoff for as long as the server runs, a warning each time.
//!
//! - **The question** is `<program> media --help`: a helper with the subcommand prints its help and answers 0, one
//!   without it says `Unrecognized argument: media` and answers 1. Only that answer counts as missing; any other (the
//!   program not found, another failure, no answer within [`ASK_WAIT`]) is left to the pool, which says why itself.
//! - **Asked again** when the program's file changes (its path, size or time), so a helper built again with its
//!   subcommand, or put in place of the other, is found without a restart.

use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

/// How long the program has to answer `media --help`.
const ASK_WAIT: Duration = Duration::from_secs(5);
/// How many times a program busy being written is tried again, 20 ms apart.
const BUSY_TRIES: u32 = 25;
/// What a moqui-gpl-helper without the subcommand says of it.
const UNRECOGNIZED: &str = "Unrecognized argument: media";

/// The program's file as last asked, and what it answered.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Asked {
    file: PathBuf,
    len: u64,
    modified: Option<SystemTime>,
    missing: Option<String>,
}

fn asked() -> MutexGuard<'static, Option<Asked>> {
    static ASKED: Mutex<Option<Asked>> = Mutex::new(None);
    ASKED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Why `program` cannot run media jobs, when it is known to have no `media` subcommand; `None` when it has it or
/// could not be asked.
pub(crate) fn missing(program: &str) -> Option<String> {
    let file = resolve(program)?;
    let meta = std::fs::metadata(&file).ok()?;
    let (len, modified) = (meta.len(), meta.modified().ok());
    let mut last = asked();
    if let Some(last) = last
        .as_ref()
        .filter(|last| last.file == file && last.len == len && last.modified == modified)
    {
        return last.missing.clone();
    }
    let missing = ask(&file);
    if let Some(why) = &missing {
        tracing::warn!("Media helpers: not started: {why}");
    }
    *last = Some(Asked {
        file,
        len,
        modified,
        missing: missing.clone(),
    });
    missing
}

/// The file `program` names: a path as it is, a bare name looked up on the `PATH` as the spawn would.
fn resolve(program: &str) -> Option<PathBuf> {
    let path = Path::new(program);
    if path.components().count() > 1 || path.is_absolute() {
        return path.is_file().then(|| path.to_path_buf());
    }
    let dirs = std::env::var_os("PATH")?;
    // on Windows the spawn finds `name.exe` for a bare `name`
    let mut names = vec![
        program.to_string(),
        format!("{program}{}", std::env::consts::EXE_SUFFIX),
    ];
    names.dedup();
    std::env::split_paths(&dirs)
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|file| file.is_file())
}

/// `file media --help`: why it has no `media` subcommand, or `None` when it has it or the answer says nothing of it.
fn ask(file: &Path) -> Option<String> {
    let mut child = spawn(file)?;
    let until = Instant::now() + ASK_WAIT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    };
    if status.success() {
        return None;
    }
    let mut said = String::new();
    for pipe in [
        child.stdout.take().map(|out| Box::new(out) as Box<dyn Read>),
        child.stderr.take().map(|err| Box::new(err) as Box<dyn Read>),
    ]
    .into_iter()
    .flatten()
    {
        let _ = pipe.take(64 * 1024).read_to_string(&mut said);
    }
    said.contains(UNRECOGNIZED).then(|| {
        format!(
            "{} has no media subcommand: it was built without FFmpeg (docs/Build-Test.md, The GPL helper, for what \
             FFmpeg's build needs; then ./moq build)",
            file.display()
        )
    })
}

/// `file media --help` started, or `None` when it cannot be. A program just written (`./moq build` putting a new helper
/// in place, a test writing its script) can be busy for a moment while another thread's fork still holds it open for
/// writing, so a busy one is tried again for a short while.
fn spawn(file: &Path) -> Option<Child> {
    let mut tries = 0;
    loop {
        let mut command = Command::new(file);
        // as the helper itself is started: with the server's path, home and locale, and none of its settings
        moqui_lib::env::limit_child_env(&mut command, &["LC_*", "RUST_LOG"]);
        let started = command
            .args(["media", "--help"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        match started {
            Ok(child) => return Some(child),
            Err(err) if err.kind() == ErrorKind::ExecutableFileBusy && tries < BUSY_TRIES => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => return None,
        }
    }
}

// Every test runs a shell script as the helper, so the module is unix only.
#[cfg(all(test, unix))]
#[path = "subcommand_tests.rs"]
mod tests;
