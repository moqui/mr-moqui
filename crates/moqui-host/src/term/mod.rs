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

//! The terminal client in a session of this server (plans/archive/Screen-TUI-Impl.md 4.2, 4.4): `apps` over SSH and the
//! browser terminal on `/termws`. The client's session loop (`moqui_tui::run_session`) runs on a thread of its own,
//! since it and the in-process link block; a task here carries the stream's bytes and window changes to it and its
//! frames back. Every request runs as the user through the request pool, so a session gives nothing beyond the screens
//! the user may already see.
//!
//! A session starts either as a user the transport already logged in (an SSH key or password, the browser's session
//! cookie) or with no user, and then the client's login dialog logs in (an SSH connection with no key). Such a session
//! closes after [`LOGIN_WAIT`] without a login, or after [`MAX_LOGIN_FAILURES`] refused ones. At most
//! `terminal` `max-sessions` run at once in this process, `terminal` `max-sessions-per-user` of them for one user; a session with
//! no user yet counts toward the first only. Files are not downloaded.
//!
//! The terminal is for the people of the organization: an account from outside ([`moqui_core::user::is_outside_account`])
//! is refused by every client of it. [`serve`] asks as a session starts and at each [`crate::recheck`], whoever starts it,
//! the dialog as somebody logs in; the socket, `open#TerminalSession` and `agent-apps` refuse before that.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::user::canonical::canonical_username;
use moqui_lib::sync::lock;
use moqui_tui::Theme;
use tokio::sync::watch;

pub(crate) mod access;
#[cfg(all(feature = "devtools", unix))]
mod accounts;
mod apps;
mod attention;
#[cfg(feature = "devtools")]
pub(crate) mod audit;
#[cfg(feature = "devtools")]
pub(crate) mod drive;
mod events;
#[cfg(all(feature = "devtools", unix))]
pub(crate) mod exec;
#[cfg(all(feature = "devtools", unix))]
pub(crate) mod held;
#[cfg(all(feature = "devtools", unix))]
pub(crate) mod hold;
#[cfg(all(feature = "devtools", unix))]
pub(crate) mod host;
#[cfg(feature = "devtools")]
mod keys;
#[cfg(feature = "devtools")]
mod marks;
#[cfg(feature = "devtools")]
mod notice;
#[cfg(feature = "devtools")]
mod output;
#[cfg(all(feature = "devtools", unix))]
pub(crate) mod record;
#[cfg(all(feature = "devtools", unix))]
mod recording;
pub(crate) mod registry;
mod ring;
#[cfg(feature = "devtools")]
mod run;
#[cfg(all(feature = "devtools", unix))]
pub(crate) mod runas;
#[cfg(feature = "devtools")]
pub(crate) mod screen;
mod services;
pub(crate) mod session;
#[cfg(feature = "devtools")]
mod share;
#[cfg(all(feature = "devtools", feature = "axum", unix))]
pub(crate) mod socket;
#[cfg(all(feature = "devtools", unix))]
pub(crate) mod thread;
#[cfg(feature = "devtools")]
pub(crate) mod token;
mod track;
#[cfg(feature = "devtools")]
pub(crate) mod waiting;

pub(crate) use apps::serve;

const DEFAULT_MAX: usize = 16;
const DEFAULT_MAX_PER_USER: usize = 4;
/// A session ends after this long without input, with a note. The client's minute clock writes to the stream, which
/// would keep a transport's own inactivity timer from ever firing.
pub(crate) const IDLE: Duration = Duration::from_secs(600);
/// How long a session with no user has to log in through the dialog.
pub(crate) const LOGIN_WAIT: Duration = Duration::from_secs(120);
/// Refused logins in the dialog before the session closes. The account's own lockout counts them too.
pub(crate) const MAX_LOGIN_FAILURES: usize = 5;

/// What the client said about its terminal: `TERM`, and the variables that say how it draws (`COLORTERM`,
/// `NO_COLOR`, `COLORFGBG`, the locale).
#[derive(Clone, Debug, Default)]
pub(crate) struct Terminal {
    pub term: String,
    pub env: BTreeMap<String, String>,
}

/// The variables an SSH `env` request may set for a session.
#[cfg(feature = "ssh")]
pub(crate) fn is_terminal_variable(name: &str) -> bool {
    matches!(
        name,
        "COLORTERM" | "NO_COLOR" | "COLORFGBG" | "LANG" | "LC_ALL" | "LC_CTYPE"
    )
}

impl Terminal {
    /// The theme for this terminal. A locale that is set and is not UTF-8 draws in ASCII.
    fn theme(&self) -> Theme {
        let env = |name: &str| match name {
            "TERM" => Some(self.term.clone()),
            other => self.env.get(other).cloned(),
        };
        let locale = ["LC_ALL", "LC_CTYPE", "LANG"]
            .into_iter()
            .find_map(|name| self.env.get(name).filter(|value| !value.is_empty()));
        let ascii = locale.is_some_and(|locale| {
            let locale = locale.to_ascii_lowercase();
            !(locale.contains("utf-8") || locale.contains("utf8"))
        });
        Theme::detect(&env, ascii, false)
    }
}

/// What an account from outside is told where the terminal would start.
pub(crate) const NOT_OPEN: &str = "the terminal is not open to this account";

/// Whether the terminal is refused to the account `user_id`: one from outside, and one that cannot be asked about now.
pub(crate) async fn refused_to(factory: &Weak<ExecutionContextFactory>, user_id: &str) -> bool {
    let user_id = user_id.to_string();
    crate::worker::on_pool(factory, move |_| Ok(moqui_core::user::is_outside_account(&user_id)))
        .await
        .unwrap_or_else(|err| {
            tracing::warn!(
                "a terminal was refused: its account could not be asked about: {}",
                err.message()
            );
            true
        })
}

/// Whether the account `user_id`, whose terminal is open, is one from outside by now. A busy pool or a failed read
/// changes nothing.
pub(crate) async fn now_outside(factory: &Weak<ExecutionContextFactory>, user_id: &str) -> bool {
    let user_id = user_id.to_string();
    let outside = crate::worker::on_pool(factory, move |_| moqui_core::user::outside_account(&user_id)).await;
    matches!(outside, Ok(true))
}

/// The conf's `terminal` attribute `name` as a positive number, else `default`.
fn terminal_number(factory: &ExecutionContextFactory, name: &str, default: usize) -> usize {
    Some(factory.conf_number("terminal", name, default))
        .filter(|value| *value > 0)
        .unwrap_or(default)
}

/// The live terminal sessions of this process, over every transport, against `terminal` `max-sessions` and
/// `terminal` `max-sessions-per-user`, by canonical username. A session with no user yet is counted under the empty name,
/// toward the first only.
pub(crate) struct Sessions {
    max: usize,
    max_per_user: usize,
    /// The conf attributes the limits come from, for a refusal's reason.
    names: (&'static str, &'static str),
    live: Mutex<HashMap<String, usize>>,
}

impl Sessions {
    /// The factory's sessions, by the conf's `terminal` element when first asked for.
    pub fn of(factory: &ExecutionContextFactory) -> Arc<Self> {
        factory.extension(|factory| {
            Self::new(
                terminal_number(factory, "max-sessions", DEFAULT_MAX),
                terminal_number(factory, "max-sessions-per-user", DEFAULT_MAX_PER_USER),
            )
        })
    }

    pub fn new(max: usize, max_per_user: usize) -> Self {
        Self {
            max,
            max_per_user,
            names: ("max-sessions", "max-sessions-per-user"),
            live: Mutex::new(HashMap::new()),
        }
    }

    /// The limits of host sessions, named for their own attributes.
    #[cfg(all(feature = "devtools", unix))]
    pub fn for_hosts(max: usize, max_per_user: usize) -> Self {
        Self {
            names: ("host-max-sessions", "host-max-sessions-per-user"),
            ..Self::new(max, max_per_user)
        }
    }

    /// A place for one more session of `username` (empty for no user yet), or why there is none. Drop gives it back.
    pub fn take(self: &Arc<Self>, username: &str) -> Result<SessionSlot, String> {
        let username = canonical_username(username);
        let mut live = lock(&self.live);
        if live.values().sum::<usize>() >= self.max {
            return Err(format!(
                "{} terminal sessions are open (terminal {})",
                self.max, self.names.0
            ));
        }
        self.full_for(&live, &username)?;
        *live.entry(username.clone()).or_default() += 1;
        Ok(SessionSlot {
            sessions: Arc::clone(self),
            username,
        })
    }

    fn full_for(&self, live: &HashMap<String, usize>, username: &str) -> Result<(), String> {
        if !username.is_empty() && live.get(username).copied().unwrap_or(0) >= self.max_per_user {
            return Err(format!(
                "you have {} terminal sessions open (terminal {})",
                self.max_per_user, self.names.1
            ));
        }
        Ok(())
    }
}

/// One session's place in [`Sessions`].
pub(crate) struct SessionSlot {
    sessions: Arc<Sessions>,
    /// The canonical username it counts for.
    username: String,
}

impl SessionSlot {
    /// Count this session as `username`'s from now on, or why not; unchanged when refused.
    pub fn assign(&mut self, username: &str) -> Result<(), String> {
        let username = canonical_username(username);
        if self.username == username {
            return Ok(());
        }
        let mut live = lock(&self.sessions.live);
        self.sessions.full_for(&live, &username)?;
        release(&mut live, &self.username);
        *live.entry(username.clone()).or_default() += 1;
        self.username = username;
        Ok(())
    }
}

fn release(live: &mut HashMap<String, usize>, username: &str) {
    if let Some(count) = live.get_mut(username) {
        *count = count.saturating_sub(1);
        if *count == 0 {
            live.remove(username);
        }
    }
}

impl Drop for SessionSlot {
    fn drop(&mut self) {
        let mut live = lock(&self.sessions.live);
        release(&mut live, &self.username);
    }
}

/// Who a session runs as.
#[derive(Clone, Debug)]
pub(crate) enum Who {
    /// The account the transport logged in: every call is that account's, whoever has its username later.
    User(session::Account),
    /// No user yet: the client's dialog logs in, starting with `name` (the SSH login name). `done` is the transport's
    /// part in that login ([`DialogLogin`]). Only SSH starts one.
    #[cfg_attr(not(feature = "ssh"), allow(dead_code))]
    Login {
        name: Option<String>,
        done: Option<Arc<dyn DialogLogin>>,
    },
}

/// The transport's part in a dialog login: the user's share of its sessions taken before the password is checked
/// (refused, the login is), given back when the login fails, and the connection's place among the sessions with no
/// user given back when it succeeds.
pub(crate) trait DialogLogin: Send + Sync + std::fmt::Debug {
    /// Take `username`'s share; the reason the login is refused.
    ///
    /// # Errors
    ///
    /// Why the user may not log in here now (the user's sessions are all open).
    fn take(&self, username: &str) -> Result<(), String>;
    /// The login failed: give back what [`Self::take`] took.
    fn give_back(&self);
    /// `account` logged in, by the password as `standing` has it.
    fn done(&self, account: &session::Account, standing: moqui_core::user::PasswordStanding);
    /// A sign-in or a code request with a password is about to be checked: the reason it may not be now (web
    /// protection's rate limit or ban of the client's address).
    ///
    /// # Errors
    ///
    /// Why the attempt is refused before its password is checked.
    fn attempt(&self) -> Result<(), String> {
        Ok(())
    }
    /// The credentials were not valid: it counts toward web protection's ban of the client's address.
    fn refused(&self) {}
}

/// How an apps session takes its place in the `terminal` limits.
pub(crate) enum Admission {
    /// It takes one when it starts.
    Take,
    /// A kept session took it when it was opened, so a refusal was the opening's answer.
    Held(SessionSlot),
    /// The session it runs in holds the place: `apps` at a kept command line.
    Counted,
}

/// What a session needs from its transport.
pub(crate) struct Start {
    pub factory: Weak<ExecutionContextFactory>,
    pub sessions: Arc<Sessions>,
    pub who: Who,
    pub terminal: Terminal,
    /// The window's columns and rows: the first size, then each change.
    pub size: watch::Receiver<(u16, u16)>,
    /// For the log: what and from where, such as `SSH apps from 127.0.0.1:50122`.
    pub label: String,
    /// The client's address, which a login in the dialog checks `ipAllowed` against; with none, an account held to one is
    /// refused.
    pub client_ip: String,
    /// The client came through an edge node's tunnel, which named that address: never this machine.
    pub via_edge: bool,
    /// The session's place in [`Sessions`].
    pub admission: Admission,
    /// Notified when a client attaches again to a kept session: the session writes its whole screen again.
    pub redraw: Option<Arc<tokio::sync::Notify>>,
    /// Whether the user can see a kept session; none for one that ends with its window.
    pub window: Option<watch::Receiver<moqui_tui::Window>>,
    /// The listener the session's calls came over, which they say ([`Origin`]).
    pub listener: Origin,
}

/// The listener a terminal session's calls came over, which they say (plans/archive/Runtime-Config.md §3.6): `SSH` over the
/// SSH server, a browser terminal's upgrade request's; a kept session's is that of the page attached to it now, set
/// again at each attach. Shared by the session and its link, which reads it at each call.
#[derive(Clone, Debug, Default)]
pub(crate) struct Origin(Arc<Mutex<Option<&'static str>>>);

impl Origin {
    pub(crate) fn of(listener: Option<&'static str>) -> Self {
        Self(Arc::new(Mutex::new(listener)))
    }

    /// The listener the page attached now came over.
    pub(crate) fn set(&self, listener: Option<&'static str>) {
        *lock(&self.0) = listener;
    }

    pub(crate) fn get(&self) -> Option<&'static str> {
        *lock(&self.0)
    }
}

impl Start {
    /// The same start again with its own window watch: `apps` typed a second time at the prompt.
    #[cfg(any(feature = "ssh", feature = "devtools"))]
    pub fn again(&self) -> Self {
        Self {
            factory: Weak::clone(&self.factory),
            sessions: Arc::clone(&self.sessions),
            who: self.who.clone(),
            terminal: self.terminal.clone(),
            size: self.size.clone(),
            label: self.label.clone(),
            client_ip: self.client_ip.clone(),
            via_edge: self.via_edge,
            admission: match self.admission {
                Admission::Counted => Admission::Counted,
                Admission::Take | Admission::Held(_) => Admission::Take,
            },
            redraw: self.redraw.clone(),
            window: self.window.clone(),
            listener: self.listener.clone(),
        }
    }
}

/// How a session ended: the exit status, and a line for the user (a refusal, a timeout), which the transport shows.
pub(crate) struct Ended {
    /// The channel's exit status over SSH; the browser socket has none.
    #[cfg_attr(not(feature = "ssh"), allow(dead_code))]
    pub status: u32,
    pub note: Option<String>,
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
