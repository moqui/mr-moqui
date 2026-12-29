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

//! Memory hygiene (plans/archive/Sealed-Secrets.md §3.5, S5): the process leaves no core dump and, on Linux, cannot be read by
//! another process of its user (`PR_SET_DUMPABLE=0`); the root key's page is locked out of swap on Linux; and after a
//! `seal` the work that was running is given a time to end, past which the process ends with a failure status, so the
//! decrypted values that work still holds go with it and the unit's `Restart=on-failure` starts the server again,
//! sealed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Weak;
use std::time::{Duration, Instant};

use moqui_lib::node::MNode;

use crate::context::conf_env::{conf_attribute, Override, Source};

/// The exit status of a process that ended because work still ran past `seal@drain-seconds` after a seal: a failure,
/// so systemd's `Restart=on-failure` starts it again, sealed by the marker the seal left (EX_TEMPFAIL).
pub const EXIT_SEALED_BUSY: i32 = 75;

/// `seal@drain-seconds` when it is not set.
pub const DRAIN_DEFAULT: Duration = Duration::from_secs(30);

/// In the environment of a command that an agent runs in a container of its own (the dev-aide's `container`), where a server
/// keeps no one's keys: it stays open to its user's other processes, since the dev-aide measures by its open files what the
/// run wrote ([`harden_process`]).
pub const AGENT_RUN: &str = "MOQUI_AGENT_RUN";

/// No core dump (every Unix), and on Linux not dumpable, so neither a crash nor another process of the server's user
/// (`ptrace`, `/proc/<pid>/mem`) reads its keys. A failure is logged, or printed by a command that has no log yet, and
/// the process goes on. In an agent's run ([`AGENT_RUN`])
/// no core dump alone, with a warning, until the conf says that it is a production server ([`close_production`]).
pub fn harden_process() {
    AT_OPEN.store(false, Ordering::SeqCst);
    #[cfg(unix)]
    {
        use rustix::process::{getrlimit, setrlimit, Resource, Rlimit};
        let held = getrlimit(Resource::Core);
        if let Err(err) = setrlimit(
            Resource::Core,
            Rlimit {
                current: Some(0),
                maximum: held.maximum,
            },
        ) {
            warn(&format!("Could not turn core dumps off (RLIMIT_CORE=0): {err}"));
        }
    }
    if std::env::var_os(AGENT_RUN).is_some() {
        LEFT_OPEN.store(true, Ordering::SeqCst);
        warn(&format!(
            "{AGENT_RUN} is set: other processes of this user can read this one's memory"
        ));
        return;
    }
    close();
}

/// A warning in the log, or on standard error where this process has none (yet).
fn warn(text: &str) {
    if tracing::dispatcher::has_been_set() {
        tracing::warn!("{text}");
    } else {
        eprintln!("Warning: {text}");
    }
}

/// Whether this process is hardened as it comes to a seal ([`harden_at_open`]).
static AT_OPEN: AtomicBool = AtomicBool::new(false);

/// Have this process hardened ([`harden_process`]) when it first comes to a seal, before one is read or an operator is
/// asked for a passphrase or a share: the entry of a `moqui` command, which is hardened only when it opens a runtime. A
/// process that hosts a server in its own code, as a test does, does not call it.
pub fn harden_at_open() {
    AT_OPEN.store(true, Ordering::SeqCst);
}

/// Before a seal is read: harden the process that asked for it with [`harden_at_open`]; not a test run's, whose seals
/// are its scratch runtimes' own.
pub(crate) fn before_seal(production: bool) {
    if !super::test_run() && AT_OPEN.swap(false, Ordering::SeqCst) {
        harden_process();
    }
    close_production(production);
}

/// [`harden_process`] left the process open for [`AGENT_RUN`].
static LEFT_OPEN: AtomicBool = AtomicBool::new(false);

/// So before any key is here: a process that [`AGENT_RUN`] left open is closed when it is a
/// `production` server's, by its conf files as the seal takes them, and the variable is an error.
fn close_production(production: bool) {
    if production && LEFT_OPEN.swap(false, Ordering::SeqCst) {
        tracing::error!(
            "{AGENT_RUN} is set on a production server: it is ignored, and the process is closed to others"
        );
        close();
    }
}

fn close() {
    #[cfg(target_os = "linux")]
    {
        if let Err(err) = rustix::process::set_dumpable_behavior(rustix::process::DumpableBehavior::NotDumpable) {
            warn(&format!(
                "Could not make the process not dumpable (PR_SET_DUMPABLE=0): {err}"
            ));
        }
    }
}

/// Lock the pages of `bytes` in memory, out of swap (Linux; elsewhere nothing). A failure (`RLIMIT_MEMLOCK`) is logged
/// once and the key stays usable: the unit's `LimitMEMLOCK` gives room for it.
pub(crate) fn lock_pages(bytes: &[u8]) {
    #[cfg(target_os = "linux")]
    {
        static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        // SAFETY: mlock only changes how the kernel pages the range; `bytes` is a live borrow for the whole call, and
        // a range that ends locked after the buffer is freed only keeps those pages resident.
        let locked = unsafe { rustix::mm::mlock(bytes.as_ptr().cast_mut().cast(), bytes.len()) };
        if let Err(err) = locked {
            if !WARNED.swap(true, std::sync::atomic::Ordering::SeqCst) {
                tracing::warn!("Could not lock the root key's page out of swap (mlock): {err}");
            }
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = bytes;
}

/// `seal@drain-seconds` of a merged conf: how long the work that was running at a seal has to end. From the conf files
/// only, as the other seal settings that pace it: one an environment name or `runtime/.env` set (which the server's
/// own user can write, to keep a sealed process running with what it decrypted) is ignored, with an error logged.
#[must_use]
pub fn drain_limit(conf: &MNode, overrides: &[Override]) -> Duration {
    const SELECTOR: &str = "seal@drain-seconds";
    let set_outside = overrides.iter().any(|applied| {
        applied.applied()
            && applied.selector.as_deref() == Some(SELECTOR)
            && matches!(applied.source, Source::Environment | Source::DotEnv)
    });
    if set_outside {
        tracing::error!(
            "{SELECTOR} is set by an environment name or runtime/.env, which the server's own user can write: it is \
             ignored and its default used; set it in a conf file (plans/archive/Sealed-Secrets.md §3.5)"
        );
        return DRAIN_DEFAULT;
    }
    let text = conf_attribute(conf, SELECTOR);
    match text.trim() {
        "" => DRAIN_DEFAULT,
        given => given.parse().map(Duration::from_secs).unwrap_or_else(|_| {
            tracing::error!("{SELECTOR} is {given:?}, not a whole number: {DRAIN_DEFAULT:?} is used");
            DRAIN_DEFAULT
        }),
    }
}

/// What a server does once its listeners and work have stopped after a seal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfterSeal {
    /// Every piece of work ended: the process stays, sealed, and waits for `unseal`.
    StaySealed,
    /// Work still holds the server's state at the limit, with the decrypted values it read: the process ends with
    /// [`EXIT_SEALED_BUSY`]. The number is how many holders were left.
    Exit(usize),
}

/// The decision of [`drain`]: stay sealed only when nothing holds the server's state.
#[must_use]
pub fn after_seal(holders_left: usize) -> AfterSeal {
    if holders_left == 0 {
        AfterSeal::StaySealed
    } else {
        AfterSeal::Exit(holders_left)
    }
}

/// Wait up to `limit` for every holder of `state` (the stopped server's factory, which each request, job and
/// background task that ran holds) to let it go, looking every `step`, then decide ([`after_seal`]).
pub fn drain<T: ?Sized>(state: &Weak<T>, limit: Duration, step: Duration) -> AfterSeal {
    let deadline = Instant::now() + limit;
    loop {
        let held = state.strong_count();
        if held == 0 || Instant::now() >= deadline {
            return after_seal(held);
        }
        std::thread::sleep(step.min(deadline.saturating_duration_since(Instant::now())));
    }
}

#[cfg(test)]
#[path = "memory_tests.rs"]
mod tests;
