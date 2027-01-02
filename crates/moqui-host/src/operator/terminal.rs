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

//! The seal at the operator's terminal (plans/archive/Sealed-Secrets.md §3.3): a `moqui` started with its standard input
//! and error on a terminal asks there for what the seal needs instead of stopping. `moqui load` and the other commands
//! that boot a runtime do it in their gate ([`install`], [`moqui_core::seal::terminal`]), and `save-db` and `load-save`
//! before they start ([`crate::dump_seal`]); a server waiting sealed does it
//! beside its operator socket, which still takes an operator's `unseal` ([`attend`]). The questions and what they do are
//! the desktop app's ([`crate::parent_seal::open`]): the production seal of a runtime with none or with the dev seal (a
//! passphrase, and the recovery shares shown once), the passphrase, or the recovery shares and then, in a server, a new
//! passphrase: a command may run beside the server that holds the seal, whose file it does not change ([`Asked`]).
//! Secrets are read with the echo off ([`super::client::secret_line`]), and the shares are shown on standard error.

use std::io::{BufRead as _, Write as _};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use moqui_core::context::Error;
use moqui_core::seal::{GateRequest, Keeper, MethodKind, Mode, Start, UnsealInput};
use zeroize::Zeroizing;

use super::client::{new_passphrase_once, secret_line, SecretReader};
use crate::parent_seal::{Answer, Ask, Parent};

/// Whether this process asks at its terminal ([`install`]).
static ATTENDED: AtomicBool = AtomicBool::new(false);

/// The process that asks for a seal.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asked {
    /// The server, which holds the seal from here on: one its recovery shares open gets a new passphrase.
    Server,
    /// A command that opens the seal for itself and ends. A new passphrase written under a running server would leave
    /// that one refusing its own seal, and opened again only by the old one.
    Command,
}

/// Set from the passphrase of a seal being made until its recovery shares are written down: a server's boot, which
/// goes on once the seal opens, waits for it ([`wait_shown`]), so its log does not scroll the shares away.
static SHOWING: AtomicBool = AtomicBool::new(false);

/// Wait while the terminal shows a new seal's recovery shares ([`SHOWING`]).
pub(crate) fn wait_shown() {
    while SHOWING.load(Ordering::SeqCst) {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

/// Ask at the terminal in this process's boots when standard input and error are terminals: the gate of a boot with no
/// hook of its own, and [`attend`] beside a server's socket.
pub(crate) fn install() {
    let stdin = std::io::stdin();
    if !(rustix::termios::isatty(&stdin) && rustix::termios::isatty(std::io::stderr())) {
        return;
    }
    ATTENDED.store(true, Ordering::SeqCst);
    moqui_core::seal::terminal::install(Some(Arc::new(gate)));
}

/// Ask nowhere: a server going to the background, whose terminal is not its own.
pub(crate) fn uninstall() {
    ATTENDED.store(false, Ordering::SeqCst);
    moqui_core::seal::terminal::install(None);
}

/// The gate of a boot at a terminal: as unattended, and when that leaves a seal there unopened (the dev seal of a
/// production instance, a passphrase or shares, an operator's seal, a failed automatic method), ask.
fn gate(request: &GateRequest<'_>) -> Result<(), Error> {
    let keeper = request.keeper()?;
    let refused = match keeper.start(Mode::Unattended) {
        Ok(Start::Unsealed) => return Ok(()),
        Ok(Start::Waiting(reason)) => Error::new(reason),
        Err(err) => err,
    };
    if keeper.seal_file().is_none() || keeper.is_unsealed() {
        return Err(refused);
    }
    eprintln!("Sealed: {refused}");
    open(&keeper, Asked::Command).map_err(|err| Error::new(format!("{refused} (not opened at the terminal: {err})")))
}

/// Beside a server's operator socket while it waits sealed: ask at the terminal on a thread of its own until the seal
/// opens, here or by the socket. Nothing when this process does not ask at its terminal.
pub(crate) fn attend(keeper: &Arc<Keeper>) {
    if !ATTENDED.load(Ordering::SeqCst) {
        return;
    }
    let keeper = Arc::clone(keeper);
    let started = std::thread::Builder::new()
        .name("moqui-seal-terminal".to_string())
        .spawn(move || {
            let opened = open(&keeper, Asked::Server);
            SHOWING.store(false, Ordering::SeqCst);
            match opened {
                Err(_) if keeper.is_unsealed() => {}
                Err(err) => eprintln!(
                    "The terminal no longer asks ({err}); `moqui operator unseal` beside the server still opens the \
                     seal"
                ),
                Ok(()) => {}
            }
        });
    if let Err(err) = started {
        tracing::error!("Could not ask at the terminal for the seal: {err}");
    }
}

/// Ask at the terminal, for `asked`, until the seal of `keeper` is open, or the operator gives up (an empty answer).
fn open(keeper: &Arc<Keeper>, asked: Asked) -> Result<(), Error> {
    let status = keeper.status();
    let automatic = MethodKind::parse(&status.method).is_ok_and(MethodKind::automatic);
    if automatic && status.method != MethodKind::Dev.name() && keeper.operator_sealed() {
        eprintln!(
            "An operator closed this seal ({}) with `moqui operator seal`.",
            keeper.path().display()
        );
        if confirm(&format!("Open it with its {} method now? [y/N] ", status.method), false)? {
            match keeper.unseal(UnsealInput::Automatic) {
                Ok(_) if keeper.is_unsealed() => {
                    eprintln!("Unsealed.");
                    return Ok(());
                }
                Ok(_) => {}
                Err(err) => eprintln!("The {} method did not open it: {err}", status.method),
            }
        }
    }
    let asker = Arc::clone(keeper);
    let parent: Parent = Arc::new(move |ask: &Ask| answer(&asker, ask, asked, &mut secret_line));
    crate::parent_seal::open(keeper, &parent)
}

/// The terminal's answer to `ask` about the seal of `keeper`, its secrets read by `read`.
fn answer(keeper: &Keeper, ask: &Ask, asked: Asked, read: &mut SecretReader<'_>) -> Result<Answer, Error> {
    match ask {
        Ask::Open { create, dev, error } => {
            SHOWING.store(false, Ordering::SeqCst);
            if !error.is_empty() {
                eprintln!("{error}");
            }
            wait_before_retry(keeper);
            if keeper.is_unsealed() {
                // opened by the operator socket meanwhile
                return Ok(Answer::Cancel);
            }
            if *create {
                return make_seal(keeper, *dev, error.is_empty(), read);
            }
            open_answer(keeper, read)
        }
        Ask::Rekey { .. } if asked == Asked::Command => {
            eprintln!(
                "The recovery shares opened the seal for this command only, and it keeps its passphrase. A new one: \
                 `moqui operator rekey --method passphrase --recovery`, or the server's next start, opened by \
                 the shares at its terminal."
            );
            Ok(Answer::Cancel)
        }
        Ask::Rekey { error } => {
            if !error.is_empty() {
                eprintln!("{error}");
            }
            eprintln!("The recovery shares opened the seal. Choose a new passphrase for it (Enter keeps the old one).");
            let passphrase = new_passphrase(read)
                .inspect_err(|err| eprintln!("The seal is open and keeps its old passphrase: {err}"))?;
            Ok(passphrase.map_or(Answer::Cancel, |passphrase| Answer::Passphrase(passphrase.to_string())))
        }
        Ask::Recovery { shares, threshold } => {
            eprintln!(
                "Recovery shares of the new seal ({threshold} of {} open it; shown once: give each to a different \
                 holder, and keep none on this server):",
                shares.len()
            );
            for share in shares {
                eprintln!("  {share}");
            }
            eprint!("Press Enter once they are written down: ");
            let _ = std::io::stderr().flush();
            let mut line = String::new();
            std::io::stdin()
                .lock()
                .read_line(&mut line)
                .map_err(|err| Error::new("could not read the terminal").with_source(err))?;
            SHOWING.store(false, Ordering::SeqCst);
            Ok(Answer::Saved)
        }
        // the terminal goes on only once they are written down, above
        Ask::SharesSaved => Ok(Answer::Saved),
        Ask::Opened => {
            SHOWING.store(false, Ordering::SeqCst);
            eprintln!("Unsealed.");
            Ok(Answer::Saved)
        }
    }
}

/// Make the production seal: of a runtime with none, or (`dev`) over its dev seal. `first` says why before the first try.
fn make_seal(keeper: &Keeper, dev: bool, first: bool, read: &mut SecretReader<'_>) -> Result<Answer, Error> {
    let path = keeper.path().display();
    if first {
        if dev {
            eprintln!(
                "This production runtime's seal ({path}) is the dev seal, whose file holds its root key, so it is not \
                 opened here. Its production seal is a new root key under a passphrase you choose, with recovery \
                 shares shown once; the secrets the dev seal kept move to it."
            );
        } else {
            eprintln!(
                "This production runtime has no seal yet ({path}). Its seal is a root key under a passphrase you \
                 choose, with recovery shares shown once."
            );
        }
        if !confirm("Make it now? [Y/n] ", true)? {
            return Ok(Answer::Cancel);
        }
    }
    let Some(passphrase) = new_passphrase(read)? else {
        return Ok(Answer::Cancel);
    };
    // the seal opens as it is made, before its shares are shown: a server's boot waits for them
    SHOWING.store(true, Ordering::SeqCst);
    Ok(Answer::Passphrase(passphrase.to_string()))
}

/// The passphrase of a passphrase seal, or its recovery shares (`r`); the recovery shares of any other.
fn open_answer(keeper: &Keeper, read: &mut SecretReader<'_>) -> Result<Answer, Error> {
    let status = keeper.status();
    let path = keeper.path().display();
    if status.method == MethodKind::Passphrase.name() && status.entering.is_none() {
        let Some(entered) = read(&format!(
            "Passphrase of the seal {path} (r for the recovery shares, Enter to stop): "
        ))?
        else {
            return Ok(Answer::Cancel);
        };
        if entered.as_str() != "r" {
            return Ok(Answer::Passphrase(entered.to_string()));
        }
    } else if status.entering.is_none() {
        eprintln!(
            "This seal ({path}, method {}) opens here by its recovery shares{}.",
            status.method,
            if status.method == MethodKind::Shamir.name() {
                "; its holders' shares are entered with `moqui operator unseal` beside the running server"
            } else {
                ""
            }
        );
    }
    let Some((threshold, _)) = status.recovery else {
        return Err(Error::new(format!(
            "the seal {path} has no recovery shares to open it with"
        )));
    };
    let wanted = usize::from(threshold).saturating_sub(status.entered).max(1);
    let mut shares = Vec::new();
    for number in 1..=wanted {
        let Some(share) = read(&format!(
            "Recovery share {} of {threshold} (Enter to stop): ",
            status.entered + number
        ))?
        else {
            break;
        };
        shares.push(share.to_string());
    }
    if shares.is_empty() {
        return Ok(Answer::Cancel);
    }
    Ok(Answer::Shares(shares))
}

/// After a wrong passphrase or share the keeper takes no attempt for a while: wait it out here, saying so.
fn wait_before_retry(keeper: &Keeper) {
    let mut said = false;
    loop {
        let wait = keeper.status().retry_after_ms;
        if wait == 0 {
            return;
        }
        if !said {
            eprintln!(
                "Waiting {:.1} s before the next attempt.",
                std::time::Duration::from_millis(wait).as_secs_f64()
            );
            said = true;
        }
        // the status rounds the wait down to the millisecond: a little past it, so the next attempt is taken
        crate::echo::wait_quietly(std::time::Duration::from_millis(wait + 20));
    }
}

/// A new passphrase, entered twice, asked again until one is taken; `None` when the operator enters nothing. A line that
/// `read` cannot read ends it with that error.
fn new_passphrase(read: &mut SecretReader<'_>) -> Result<Option<Zeroizing<String>>, Error> {
    loop {
        match new_passphrase_once(read)? {
            None => return Ok(None),
            Some(Ok(passphrase)) => return Ok(Some(passphrase)),
            Some(Err(why)) => eprintln!("{why}"),
        }
    }
}

/// A yes or no at the terminal, `default` for an empty line.
fn confirm(prompt: &str, default: bool) -> Result<bool, Error> {
    eprint!("{prompt}");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut line)
        .map_err(|err| Error::new("could not read the terminal").with_source(err))?;
    Ok(match line.trim().to_ascii_lowercase().as_str() {
        "" => default,
        answer => answer.starts_with('y'),
    })
}

#[cfg(test)]
#[path = "terminal_tests.rs"]
mod tests;
