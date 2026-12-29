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

//! A page's ask for its account's sign-in (`moquiDesktop.requireSignIn`, `client_require_sign_in`): a server page whose
//! session ended, or that needs a fresh sign-in, has the app show the shell's sign-in for the account the page was
//! opened for, at the server the app has for it. The page gives a reason from a list and the path to come back to,
//! nothing else: no address, no name, no words the sign-in shows. The sign-in names the server that asks
//! ([`Asked::to_json`]) and hands nothing back to the page.
//!
//! One ask is open at a time, and after it ends (the person signed in, or closed it) the same account's pages wait
//! [`PAUSE`] before another shows, so a page cannot keep the person at the sign-in. An ask ends with a sign-in, the
//! sign-in closed (`client_sign_in_closed`), another account made current, a sign-out by the person, or the shell of an
//! account shown, as it is for a link or a call of that account ([`ClientState::keep_open`]). A key the server no longer
//! takes does not end it: the sign-in goes on, for the account signed out.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use moqui_client::account::Account;
use serde_json::{json, Value};
use tauri::{AppHandle, Url, Webview};

use crate::{state, ClientState, APP_ORIGIN};

/// How long after an account's ask ended none of its pages has another shown.
pub(crate) const PAUSE: Duration = Duration::from_secs(30);

/// The longest path to come back to, in bytes.
const PATH_MAX: usize = 4096;

/// The reasons a page may give, which the sign-in has words for; any other is the first.
const REASONS: [&str; 3] = ["unauthorized", "session_expired", "account_required"];

/// An ask whose sign-in shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Asked {
    /// The account of the page that asked.
    pub(crate) account: String,
    /// The page (its webview's label), and whether it was the shell's own.
    pub(crate) page: String,
    pub(crate) by_shell: bool,
    /// The path on its server to come back to.
    pub(crate) path: Option<String>,
    pub(crate) reason: &'static str,
}

impl Asked {
    /// What the shell's sign-in is told: the account, the host (and port) of its server and the reason.
    fn to_json(&self, account: &Account) -> Value {
        json!({ "account": self.account, "server": server_host(account), "reason": self.reason })
    }
}

/// The ask that is open, and when each account's last one ended.
#[derive(Debug, Default)]
pub(crate) struct SignInAsk {
    open: Option<Asked>,
    ended: HashMap<String, Instant>,
}

/// What became of an ask, as the page is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    /// The sign-in shows.
    SignIn,
    /// It shows already, for an ask before this one.
    Waiting,
    /// Not now, nothing was shown: one ended a moment ago, or the person is at something else.
    Later,
}

impl Answer {
    fn to_json(self) -> Value {
        let status = match self {
            Self::SignIn => "signin",
            Self::Waiting => "waiting",
            Self::Later => "later",
        };
        json!({ "status": status })
    }
}

impl SignInAsk {
    /// Open `asked` at `now`, unless one is open or the account's last ended less than [`PAUSE`] ago.
    pub(crate) fn begin(&mut self, asked: Asked, now: Instant) -> Answer {
        if self.open.is_some() {
            return Answer::Waiting;
        }
        let paused = self
            .ended
            .get(&asked.account)
            .is_some_and(|at| now.saturating_duration_since(*at) < PAUSE);
        if paused {
            return Answer::Later;
        }
        self.open = Some(asked);
        Answer::SignIn
    }

    /// The ask that is open ends at `now`.
    pub(crate) fn end(&mut self, now: Instant) -> Option<Asked> {
        let asked = self.open.take()?;
        self.ended.insert(asked.account.clone(), now);
        Some(asked)
    }

    pub(crate) fn open(&self) -> Option<&Asked> {
        self.open.as_ref()
    }
}

impl ClientState {
    /// The ask for a sign-in that is open ends now.
    pub(crate) fn end_sign_in_ask(&self) -> Option<Asked> {
        moqui_lib::sync::lock(&self.sign_in_ask).end(Instant::now())
    }

    /// [`Self::end_sign_in_ask`] where the account is shown in the sign-in's place: a single sign-on it started, still in
    /// the browser, is given up with it, so its hand-back signs nobody in later.
    pub(crate) fn give_up_sign_in_ask(&self) -> Option<Asked> {
        let asked = self.end_sign_in_ask()?;
        *moqui_lib::sync::lock(&self.sso) = None;
        Some(asked)
    }

    /// The ask for a sign-in that is open, for the shell; null for none.
    pub(crate) fn sign_in_asked(&self) -> Value {
        let asked = moqui_lib::sync::lock(&self.sign_in_ask).open().cloned();
        asked
            .and_then(|asked| {
                let (account, _) = self.core.account(&asked.account)?;
                Some(asked.to_json(&account))
            })
            .unwrap_or(Value::Null)
    }
}

/// The host (and port) of `account`'s server, from the address the person entered, never a name the server gives.
fn server_host(account: &Account) -> String {
    Url::parse(&account.server)
        .ok()
        .and_then(|url| {
            let host = url.host_str()?.to_string();
            Some(url.port().map_or_else(|| host.clone(), |port| format!("{host}:{port}")))
        })
        .unwrap_or_else(|| account.server.clone())
}

/// The path a page asks to come back to: one on its own server, none when it names none.
pub(crate) fn return_path(path: Option<&str>) -> Result<Option<String>, String> {
    let Some(path) = path.map(str::trim).filter(|path| !path.is_empty()) else {
        return Ok(None);
    };
    let plain = path.starts_with('/')
        && !path.starts_with("//")
        && path.len() <= PATH_MAX
        && !path.chars().any(|c| c.is_control() || c == '\\');
    let here = plain
        && Url::parse(&format!("{APP_ORIGIN}{path}"))
            .is_ok_and(|url| url.origin().ascii_serialization() == APP_ORIGIN && !url.path().starts_with("//"));
    if here {
        Ok(Some(path.to_string()))
    } else {
        Err("Not a path on this server to come back to".to_string())
    }
}

/// Show the sign-in for the calling page's account, at its server (`moquiDesktop.requireSignIn`): `{status}`, `signin`
/// (it shows), `waiting` (it shows already) or `later` (nothing was shown). `reason` is one of [`REASONS`];
/// `return_path` the path the person comes back to once they signed in or closed the sign-in. A server page calls it;
/// the shell's page only with its load's `nonce`, as its other commands.
///
/// # Errors
///
/// Returns why nothing can be shown: a path that is not one on the server, or a page with no account here that is the
/// current one.
#[tauri::command(async)]
pub fn client_require_sign_in(
    app: AppHandle,
    webview: Webview,
    nonce: Option<String>,
    reason: Option<String>,
    return_path: Option<String>,
) -> Result<Value, String> {
    let state = state(&app)?;
    if state.host.is_shell(webview.label()) && !state.shell.is_shell_page(&webview, nonce.as_deref()) {
        return Err("Only the app's shell may do that".to_string());
    }
    let answer = require_in(&state, webview.label(), reason.as_deref(), return_path.as_deref())?;
    Ok(answer.to_json())
}

/// [`client_require_sign_in`] of `page`, on the client's state.
pub(crate) fn require_in(
    state: &ClientState,
    page: &str,
    reason: Option<&str>,
    path: Option<&str>,
) -> Result<Answer, String> {
    let path = return_path(path)?;
    // before the page's account: the page a phone's sign-in replaced has none any more, and may ask once more
    if moqui_lib::sync::lock(&state.sign_in_ask).open().is_some() {
        return Ok(Answer::Waiting);
    }
    let account = state
        .host
        .page_account(page)
        .filter(|id| {
            moqui_lib::sync::lock(state.core.accounts())
                .current()
                .is_some_and(|current| current.id == *id)
        })
        .ok_or("This page has no account to sign in to")?;
    if !state.shell.may_show_sign_in(page) {
        return Ok(Answer::Later);
    }
    let asked = Asked {
        account,
        page: page.to_string(),
        by_shell: state.host.is_shell(page),
        path,
        reason: REASONS
            .into_iter()
            .find(|known| reason.map(str::trim) == Some(*known))
            .unwrap_or(REASONS[0]),
    };
    tracing::info!("A page of {} asks for its sign-in ({})", asked.account, asked.reason);
    let answer = moqui_lib::sync::lock(&state.sign_in_ask).begin(asked, Instant::now());
    if answer != Answer::SignIn {
        return Ok(answer);
    }
    // a link or a call kept for the shell of the account goes first: looked at once the ask is open, as `keep_open` ends
    // an open one once it has kept its link
    if state.open_waits() {
        state.end_sign_in_ask();
        return Ok(Answer::Later);
    }
    state.load_shell(None);
    Ok(answer)
}

/// The person closed the sign-in a page asked for: the page again, the account as it was. The shell's.
#[tauri::command(async)]
pub fn client_sign_in_closed(app: AppHandle, webview: Webview, nonce: Option<String>) -> Result<(), String> {
    let state = crate::commands::shell_state(&app, &webview, nonce.as_deref())?;
    closed_in(&state);
    Ok(())
}

/// [`client_sign_in_closed`] on the client's state.
pub(crate) fn closed_in(state: &ClientState) {
    let page = state.give_up_sign_in_ask().and_then(|asked| {
        let path = asked.path?;
        if asked.by_shell {
            state.keep_open(path);
            return None;
        }
        Some((asked.page, path))
    });
    match page {
        Some((page, path)) => state.shell.back_to_page(&page, &path),
        None => state.load_shell(None),
    }
}

#[cfg(test)]
#[path = "sign_in_ask_tests.rs"]
mod tests;
