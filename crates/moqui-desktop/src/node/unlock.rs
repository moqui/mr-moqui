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

//! The node's seal, opened by the app (`moqui_host::parent_seal`, plans/archive/Sealed-Secrets.md §3.3; the README's
//! "Node modes and lifecycle"). A production node's first start makes a passphrase seal with a passphrase the app
//! generates and keeps in the OS wallet (the macOS Keychain, the Windows Credential Manager, the Secret Service), and
//! the splash page shows its recovery shares once. Later starts answer from the wallet. The person is asked only when
//! the wallet cannot answer (none, locked, or its entry does not open the seal): for a passphrase they choose at the
//! first start, else for the passphrase or the recovery shares; a passphrase typed that opens the seal goes into the
//! wallet when there is one. Never a file: beside the runtime's `seal.json` it would guard nothing.
//!
//! Each start of the node has its own [`Prompts`]; stopping the node or quitting cancels them, which ends a boot that
//! waits on the person. A backup's or restore's `moqui` (sidecar `save-db` and `load-save`) is answered from the wallet,
//! or the passphrase typed at this run's start, never by a prompt that would take the window from the node.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use moqui_client::keys::KeyStore;
use moqui_host::parent_seal::{Answer, Ask};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

/// What the splash page shows while the node waits on the person.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Shown {
    /// A passphrase for the person to choose: no seal yet (or the dev seal to replace) and no wallet to keep a generated
    /// one, or (`renew`) a new one after the recovery shares opened the seal.
    Choose { error: String, renew: bool },
    /// The seal is there and the wallet did not open it: the passphrase or the recovery shares.
    Open { error: String },
    /// The new seal's recovery shares, to keep away from this computer; `again` when they replace a set never said to be
    /// saved.
    Recovery {
        shares: Vec<String>,
        threshold: u8,
        again: bool,
    },
}

impl Shown {
    /// What the splash page reads (`node_unlock_shown`).
    pub(crate) fn to_json(&self) -> Value {
        match self {
            Self::Choose { error, renew } => {
                json!({"kind": "choose", "error": error, "renew": renew, "minLength": MIN_LENGTH})
            }
            Self::Open { error } => json!({"kind": "open", "error": error}),
            Self::Recovery {
                shares,
                threshold,
                again,
            } => {
                json!({"kind": "recovery", "shares": shares, "threshold": threshold, "again": again})
            }
        }
    }
}

impl Drop for Shown {
    fn drop(&mut self) {
        if let Self::Recovery { shares, .. } = self {
            zeroize::Zeroize::zeroize(shares);
        }
    }
}

/// The file in the runtime's `db`, beside its seal, while the recovery shares of that seal are not said to be saved: a start
/// that finds it has the node make and show a new set. It holds nothing.
const UNSAVED_FILE: &str = "recovery-shares-unsaved";

/// The shortest passphrase the seal takes (`moqui_core::seal`'s passphrase method).
pub(crate) const MIN_LENGTH: usize = 12;

/// One start's prompts: what is shown, the person's answer, and whether the start was canceled.
#[derive(Default)]
pub(crate) struct Prompts {
    state: Mutex<PromptState>,
    changed: Condvar,
    canceled: AtomicBool,
    /// The passphrase typed at this start that opened the seal, when no wallet keeps it: a backup's `moqui` asks for it
    /// while the app runs. The node in process holds the seal's root key in this process anyway.
    opened_with: Mutex<Option<zeroize::Zeroizing<String>>>,
    /// The runtime's [`UNSAVED_FILE`], removed once the shares are saved.
    unsaved: Mutex<Option<PathBuf>>,
}

#[derive(Default)]
struct PromptState {
    shown: Option<Shown>,
    answer: Option<Answer>,
}

impl Prompts {
    /// Show `shown` (`navigate` sends the window to the splash page) and wait for the person's answer, or a cancel.
    fn ask(&self, shown: Shown, navigate: &dyn Fn()) -> Answer {
        {
            let mut state = moqui_lib::sync::lock(&self.state);
            state.shown = Some(shown);
            state.answer = None;
        }
        navigate();
        let mut state = moqui_lib::sync::lock(&self.state);
        loop {
            if self.canceled.load(Ordering::SeqCst) {
                state.shown = None;
                return Answer::Cancel;
            }
            if let Some(answer) = state.answer.take() {
                state.shown = None;
                return answer;
            }
            state = moqui_lib::sync::wait_timeout(&self.changed, state, Duration::from_millis(500)).0;
        }
    }

    /// Note beside the seal that its recovery shares are not saved yet, before they are made.
    fn note_unsaved(&self) {
        let file = moqui_lib::sync::lock(&self.unsaved).clone();
        let Some(file) = file else { return };
        let written = file
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&file, ""));
        if let Err(err) = written {
            tracing::warn!(
                "{}: not written, so recovery shares that are not saved now are not shown again: {err}",
                file.display()
            );
        }
    }

    /// Whether the recovery shares of this runtime's seal were made and never said to be saved.
    fn shares_unsaved(&self) -> bool {
        moqui_lib::sync::lock(&self.unsaved)
            .as_ref()
            .is_some_and(|file| file.exists())
    }

    /// The person has the recovery shares: said so, or opened the seal with them.
    fn note_saved(&self) {
        let file = moqui_lib::sync::lock(&self.unsaved).clone();
        let Some(file) = file else { return };
        match std::fs::remove_file(&file) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => tracing::warn!(
                "{}: not removed, so the next start shows new recovery shares: {err}",
                file.display()
            ),
            _ => {}
        }
    }

    /// Show a new seal's recovery shares (`navigate` sends the window to the splash page) without holding the node up:
    /// its seal is open and its passphrase kept, so it goes on making its database while the person copies them.
    fn show_shares(&self, shares: Shown, navigate: &dyn Fn()) {
        moqui_lib::sync::lock(&self.state).shown = Some(shares);
        navigate();
    }

    /// Whether the recovery shares are still on the page: the window leaves it only once they are saved
    /// ([`Self::shares_saved`]).
    pub(crate) fn shows_shares(&self) -> bool {
        matches!(moqui_lib::sync::lock(&self.state).shown, Some(Shown::Recovery { .. }))
    }

    /// Wait until the person has saved the recovery shares; false when the start was canceled first.
    pub(crate) fn shares_saved(&self) -> bool {
        let mut state = moqui_lib::sync::lock(&self.state);
        loop {
            if self.canceled.load(Ordering::SeqCst) {
                return false;
            }
            if !matches!(state.shown, Some(Shown::Recovery { .. })) {
                return true;
            }
            state = moqui_lib::sync::wait_timeout(&self.changed, state, Duration::from_millis(500)).0;
        }
    }

    /// What the splash page is to show now, if the node waits on the person.
    pub(crate) fn shown(&self) -> Option<Shown> {
        moqui_lib::sync::lock(&self.state).shown.clone()
    }

    /// The person's answer to what is shown.
    ///
    /// # Errors
    ///
    /// Nothing is shown, or the answer is not one to it (a short passphrase, shares for a new seal).
    pub(crate) fn answer(&self, answer: Answer) -> Result<(), String> {
        let mut state = moqui_lib::sync::lock(&self.state);
        let fits = match (&state.shown, &answer) {
            (None, _) => return Err("the node is not waiting for an answer".to_string()),
            // only saving them takes them off the page
            (Some(Shown::Recovery { .. }), Answer::Cancel) => false,
            (Some(_), Answer::Cancel) => true,
            (Some(Shown::Choose { .. }), Answer::Passphrase(passphrase)) => passphrase.chars().count() >= MIN_LENGTH,
            (Some(Shown::Open { .. }), Answer::Passphrase(passphrase)) => !passphrase.is_empty(),
            (Some(Shown::Open { .. }), Answer::Shares(shares)) => shares.iter().any(|share| !share.trim().is_empty()),
            (Some(Shown::Recovery { .. }), Answer::Saved) => true,
            _ => false,
        };
        if !fits {
            return Err("that answer does not fit what the node asks".to_string());
        }
        if matches!(state.shown, Some(Shown::Recovery { .. })) {
            // nothing asks and waits for this one
            state.shown = None;
            self.note_saved();
        } else {
            state.answer = Some(answer);
        }
        self.changed.notify_all();
        Ok(())
    }

    pub(crate) fn cancel(&self) {
        self.canceled.store(true, Ordering::SeqCst);
        let _state = moqui_lib::sync::lock(&self.state);
        self.changed.notify_all();
    }
}

/// The app's state: the prompts of the node's current start.
#[derive(Default)]
pub(crate) struct Unlock {
    current: Mutex<Option<Arc<Prompts>>>,
}

impl Unlock {
    /// New prompts for a start of the node; the last start's are canceled.
    pub(crate) fn begin(&self) -> Arc<Prompts> {
        let prompts = Arc::new(Prompts::default());
        if let Some(old) = moqui_lib::sync::lock(&self.current).replace(Arc::clone(&prompts)) {
            old.cancel();
        }
        prompts
    }

    /// Cancel the current start's prompts: the node stops, or the app quits.
    pub(crate) fn cancel(&self) {
        if let Some(prompts) = moqui_lib::sync::lock(&self.current).as_ref() {
            prompts.cancel();
        }
    }

    /// The current start's prompts.
    pub(crate) fn current(&self) -> Option<Arc<Prompts>> {
        moqui_lib::sync::lock(&self.current).clone()
    }
}

/// The wallet entry of the node of `runtime`, one for each runtime.
pub(crate) fn account(runtime: &Path) -> String {
    format!("node-seal:{}", runtime.display())
}

/// How the last passphrase answered came: a typed one that opens the seal goes into the wallet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Source {
    None,
    Wallet,
    /// The passphrase typed at this run's start ([`Prompts::opened_with`]).
    Memory,
    Typed,
}

/// The app's answers to the node's asks for one start ([`moqui_host::parent_seal::Ask`]).
pub(crate) struct Answers {
    account: String,
    wallet: Option<Box<dyn KeyStore>>,
    prompts: Arc<Prompts>,
    /// Sends the window to the splash page's prompt; none for a backup's `moqui`, which never asks the person.
    navigate: Option<Box<dyn Fn() + Send + Sync>>,
    last: Mutex<(Source, Option<zeroize::Zeroizing<String>>)>,
    /// The recovery shares shown next replace a set never said to be saved.
    again: AtomicBool,
}

impl Answers {
    /// The answers for the node of `runtime`, with the OS wallet, showing prompts on the main window's splash page.
    pub(crate) fn new(app: &AppHandle, runtime: &Path, prompts: Arc<Prompts>) -> Self {
        let app = app.clone();
        *moqui_lib::sync::lock(&prompts.unsaved) = Some(runtime.join("db").join(UNSAVED_FILE));
        Self::with(
            account(runtime),
            crate::client::keystore::node_store(),
            prompts,
            Some(Box::new(move || {
                if let Some(window) = app.get_webview("main") {
                    let _ = window.navigate(crate::splash::unlock_url());
                    crate::browser::show_app_page(&app);
                    crate::show_main(&app);
                }
            })),
        )
    }

    /// The answers for a backup's or restore's `moqui` on the node of `runtime`: the wallet, or the passphrase typed at
    /// this run's start (`prompts`, the node's); never a prompt. Unix only: Windows has no socket to hand them over.
    #[cfg(any(unix, test))]
    pub(crate) fn for_tool(runtime: &Path, prompts: Option<Arc<Prompts>>) -> Self {
        Self::with(
            account(runtime),
            crate::client::keystore::node_store(),
            prompts.unwrap_or_default(),
            None,
        )
    }

    /// [`Self::new`] with its parts: the tests' wallet and window.
    pub(crate) fn with(
        account: String,
        wallet: Option<Box<dyn KeyStore>>,
        prompts: Arc<Prompts>,
        navigate: Option<Box<dyn Fn() + Send + Sync>>,
    ) -> Self {
        Self {
            account,
            wallet,
            prompts,
            navigate,
            last: Mutex::new((Source::None, None)),
            again: AtomicBool::new(false),
        }
    }

    /// This start's prompts.
    pub(crate) fn prompts(&self) -> Arc<Prompts> {
        Arc::clone(&self.prompts)
    }

    /// The answer to `ask`.
    pub(crate) fn answer(&self, ask: &Ask) -> Answer {
        match ask {
            // a seal is about to be made, and its shares with it; a quit from here on leaves them not saved
            Ask::Open { create: true, .. } => self.prompts.note_unsaved(),
            // the recovery shares opened the seal
            Ask::Rekey { .. } => self.prompts.note_saved(),
            _ => {}
        }
        match ask {
            Ask::Open {
                create: true,
                dev,
                error,
            } if error.is_empty() => {
                // a dev seal to replace while the wallet keeps this node's production passphrase: its file may have been
                // swapped, so the person decides
                if *dev
                    && self
                        .wallet
                        .as_ref()
                        .and_then(|wallet| wallet.get(&self.account))
                        .is_some()
                {
                    return self.typed(Shown::Choose {
                        renew: false,
                        error: "This node's seal is a development seal, though this computer's OS wallet keeps a \
                                production passphrase for it: its seal file may have been replaced. Choose a passphrase \
                                to make a new production seal from it, or Cancel and put back the seal file."
                            .to_string(),
                    });
                }
                if let Some(passphrase) = self.generated() {
                    return self.passphrase(Source::Wallet, passphrase);
                }
                self.typed(Shown::Choose {
                    renew: false,
                    error: "The OS wallet cannot keep this node's passphrase, so choose one. The app asks for it at \
                            each start while there is no wallet."
                        .to_string(),
                })
            }
            Ask::Open {
                create: true, error, ..
            } => self.typed(Shown::Choose {
                renew: false,
                error: error.clone(),
            }),
            // its recovery shares opened the seal (the passphrase was lost): a new one, as at a first start
            Ask::Rekey { error } if error.is_empty() => {
                if let Some(passphrase) = self.generated() {
                    return self.passphrase(Source::Wallet, passphrase);
                }
                self.typed(Shown::Choose {
                    renew: true,
                    error:
                        "The recovery shares opened this node. Choose a new passphrase for it; the OS wallet cannot \
                            keep one, so the app asks for it at each start."
                            .to_string(),
                })
            }
            Ask::Rekey { error } => self.typed(Shown::Choose {
                renew: true,
                error: error.clone(),
            }),
            Ask::Open {
                create: false, error, ..
            } if error.is_empty() => {
                if let Some(passphrase) = self.wallet.as_ref().and_then(|wallet| wallet.get(&self.account)) {
                    return self.passphrase(Source::Wallet, zeroize::Zeroizing::new(passphrase));
                }
                if let Some(passphrase) = moqui_lib::sync::lock(&self.prompts.opened_with).clone() {
                    return self.passphrase(Source::Memory, passphrase);
                }
                self.typed(Shown::Open {
                    error: "The OS wallet does not hold this node's passphrase.".to_string(),
                })
            }
            Ask::Open {
                create: false, error, ..
            } => {
                let error = match moqui_lib::sync::lock(&self.last).0 {
                    Source::Wallet => format!("The passphrase in the OS wallet did not open this node: {error}"),
                    _ => error.clone(),
                };
                self.typed(Shown::Open { error })
            }
            Ask::Recovery { shares, threshold } => match &self.navigate {
                Some(navigate) => {
                    let shown = Shown::Recovery {
                        shares: shares.clone(),
                        threshold: *threshold,
                        again: self.again.swap(false, Ordering::SeqCst),
                    };
                    self.prompts.show_shares(shown, &**navigate);
                    Answer::Saved
                }
                None => Answer::Cancel,
            },
            // a backup's `moqui`, which shows nothing, leaves them to the node's next start
            Ask::SharesSaved if self.navigate.is_some() && self.prompts.shares_unsaved() => {
                tracing::warn!("The recovery shares of this node's seal were never said to be saved: making new ones");
                self.again.store(true, Ordering::SeqCst);
                Answer::NewShares
            }
            Ask::SharesSaved => Answer::Saved,
            Ask::Opened => {
                self.keep_typed();
                Answer::Saved
            }
        }
    }

    /// A new passphrase, kept in the wallet before the seal is made with it; none with no wallet, or one that will
    /// not keep it.
    fn generated(&self) -> Option<zeroize::Zeroizing<String>> {
        let wallet = self.wallet.as_ref()?;
        let passphrase = moqui_core::seal::secrets::random_secret()
            .map_err(|err| tracing::error!("No passphrase for the node's seal: {err}"))
            .ok()?;
        match wallet.set(&self.account, &passphrase) {
            Ok(()) => Some(passphrase),
            Err(err) => {
                tracing::warn!("The OS wallet did not keep the node's passphrase: {err}");
                None
            }
        }
    }

    fn passphrase(&self, source: Source, passphrase: zeroize::Zeroizing<String>) -> Answer {
        let answer = Answer::Passphrase(passphrase.to_string());
        *moqui_lib::sync::lock(&self.last) = (source, Some(passphrase));
        answer
    }

    /// Ask the person; a backup's `moqui` has none to ask, and is canceled.
    fn person(&self, shown: Shown) -> Answer {
        match &self.navigate {
            Some(navigate) => self.prompts.ask(shown, &**navigate),
            None => {
                tracing::warn!(
                    "The node's seal needs its passphrase, which neither the OS wallet nor this run holds: open the node \
                     first"
                );
                Answer::Cancel
            }
        }
    }

    /// Ask the person, and remember a passphrase they type.
    fn typed(&self, shown: Shown) -> Answer {
        let answer = self.person(shown);
        let typed = match &answer {
            Answer::Passphrase(passphrase) => Some(zeroize::Zeroizing::new(passphrase.clone())),
            _ => None,
        };
        *moqui_lib::sync::lock(&self.last) = (Source::Typed, typed);
        answer
    }

    /// The seal opened: a typed passphrase that opened it goes into the wallet, if there is one that keeps it, else into
    /// this run's memory for the backups' `moqui`.
    fn keep_typed(&self) {
        let (source, passphrase) = std::mem::replace(&mut *moqui_lib::sync::lock(&self.last), (Source::None, None));
        let (Source::Typed, Some(passphrase)) = (source, passphrase) else {
            return;
        };
        let kept = match self
            .wallet
            .as_ref()
            .map(|wallet| wallet.set(&self.account, &passphrase))
        {
            Some(Ok(())) => {
                tracing::info!("The node's passphrase is kept in the OS wallet");
                true
            }
            Some(Err(err)) => {
                tracing::warn!("The OS wallet did not keep the node's passphrase: {err}");
                false
            }
            None => false,
        };
        if !kept {
            *moqui_lib::sync::lock(&self.prompts.opened_with) = Some(passphrase);
        }
    }
}

/// Whether the sidecar `moqui` takes its seal's answers from the app (`moqui_host::parent_seal::FLAG`): the app's own
/// binary, not one `MOQUI_DESKTOP_MOQUI` names, which may be another build and starts as a plain server.
#[cfg(unix)]
pub(crate) fn sidecar_answers() -> bool {
    std::env::var_os("MOQUI_DESKTOP_MOQUI").is_none_or(|path| path.is_empty())
}

#[cfg(test)]
#[path = "unlock_tests.rs"]
mod tests;
