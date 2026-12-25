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

//! The kept terminal sessions of this process (plans/archive/Terminal-Fancy.md §5.2), by id. A session is found only by
//! its own user, by the account's id: another user's id answers as one that does not exist. An apps session is kept `terminal`
//! `detach-seconds` (120) with no window, a command or host session `host-detach-hours` (72); a logout leaves them
//! (D2), the closing of their user's account ends them within a minute, and the server's stop ends them all. Sessions
//! are this process's own: on a cluster an id reaches only the member that holds it.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use moqui_core::context::ExecutionContextFactory;
use moqui_lib::sync::lock;
use moqui_tui::Window;
use tokio::sync::{watch, Notify};

use super::session::{self, Account, Kind, Program, Session, Spec};
use super::{terminal_number, Admission, Ended, Sessions, Start, Terminal, Who};

const DETACH_SECONDS: usize = 120;
const HOST_DETACH_HOURS: usize = 72;
const REPLAY_KB: usize = 2048;
/// The lines a session's screen as text keeps above what it shows (plans/archive/Terminal-Fancy2.md §4.2).
const SCREEN_SCROLLBACK: usize = 1000;
/// The pipe between an apps or command session's program and its pump, each way.
const PIPE: usize = 1 << 20;

/// How often the accounts of the sessions' users are looked at.
const ACCOUNT_CHECK: Duration = Duration::from_secs(60);

/// How long a terminal ticket lasts: a confirmation of who the user is that a device key's socket can carry (§12).
const TICKET_LIFE: Duration = Duration::from_secs(300);

pub(crate) struct Registry {
    live: Mutex<HashMap<String, Arc<Session>>>,
    /// The tickets given out, with their user's account id and when they were given.
    tickets: Mutex<HashMap<String, (String, std::time::Instant)>>,
    /// An apps session with no window this long is ended.
    pub detach: Duration,
    /// A command or host session with no window this long is ended.
    pub host_detach: Duration,
    /// The output a command or host session keeps for a window that comes back.
    pub replay: usize,
    /// The scrollback of a session's screen as text (`terminal@screen-scrollback`).
    #[cfg_attr(not(feature = "devtools"), allow(dead_code))]
    pub screen_scrollback: usize,
    /// [`Self::watch_accounts`] runs.
    watching: AtomicBool,
}

impl Registry {
    /// The factory's sessions, by the conf's `terminal` element when first asked for.
    pub fn of(factory: &ExecutionContextFactory) -> Arc<Self> {
        factory.extension(|factory| {
            let mut registry = Self::new(Duration::from_secs(
                terminal_number(factory, "detach-seconds", DETACH_SECONDS) as u64,
            ));
            registry.host_detach =
                Duration::from_secs(terminal_number(factory, "host-detach-hours", HOST_DETACH_HOURS) as u64 * 3600);
            registry.replay = terminal_number(factory, "replay-kb", REPLAY_KB) * 1024;
            registry.screen_scrollback = terminal_number(factory, "screen-scrollback", SCREEN_SCROLLBACK);
            registry
        })
    }

    pub fn new(detach: Duration) -> Self {
        Self {
            live: Mutex::new(HashMap::new()),
            tickets: Mutex::new(HashMap::new()),
            detach,
            host_detach: Duration::from_secs(HOST_DETACH_HOURS as u64 * 3600),
            replay: REPLAY_KB * 1024,
            screen_scrollback: SCREEN_SCROLLBACK,
            watching: AtomicBool::new(false),
        }
    }

    /// End each session whose user's account is closed (disabled for good, past its end date or gone), looked at each
    /// [`ACCOUNT_CHECK`] from the first session on: a window's own check lets its socket go and keeps the session, whose
    /// program would run on for nobody.
    fn watch_accounts(self: &Arc<Self>, factory: &Arc<ExecutionContextFactory>) {
        if self.watching.swap(true, Ordering::AcqRel) {
            return;
        }
        let (registry, factory) = (Arc::downgrade(self), Arc::downgrade(factory));
        crate::edge::handle().spawn(async move {
            loop {
                tokio::time::sleep(ACCOUNT_CHECK).await;
                let Some(registry) = registry.upgrade() else {
                    return;
                };
                registry.end_closed(&factory).await;
            }
        });
    }

    async fn end_closed(&self, factory: &Weak<ExecutionContextFactory>) {
        let users: BTreeSet<String> = lock(&self.live)
            .values()
            .map(|session| session.user_id.clone())
            .collect();
        if users.is_empty() {
            return;
        }
        let closed = crate::worker::on_pool(factory, move |_| {
            let is_closed = |user: &String| matches!(moqui_core::user::user_account_closed(user), Ok(true));
            Ok(users.into_iter().filter(is_closed).collect::<Vec<_>>())
        })
        .await;
        // a pool that is busy or a read that fails ends no session
        for user_id in closed.unwrap_or_default() {
            for session in self.list(&user_id) {
                tracing::info!(
                    "terminal session {} of {} ended: the account is closed",
                    session.id,
                    session.username
                );
                session.end("the account is closed");
            }
        }
    }

    pub(super) fn insert(&self, session: Arc<Session>) {
        lock(&self.live).insert(session.id.clone(), session);
    }

    /// Take `session` out of the list: only that session, not a newer one under its id (a thread terminal started
    /// again, plans/archive/Terminal-Fancy2.md §4.7).
    pub(super) fn remove(&self, session: &Arc<Session>) {
        let mut live = lock(&self.live);
        if live.get(&session.id).is_some_and(|listed| Arc::ptr_eq(listed, session)) {
            live.remove(&session.id);
        }
    }

    /// A ticket for the account `user_id`, whose user just confirmed who they are: what a request or a socket with no session of its
    /// own to keep a sign-in in (a device key's, in the Desktop and Mobile apps) shows for a recent sign-in.
    pub fn ticket(&self, user_id: &str) -> Result<String, String> {
        let ticket = new_id()?;
        let mut tickets = lock(&self.tickets);
        tickets.retain(|_, (_, given)| given.elapsed() < TICKET_LIFE);
        tickets.insert(ticket.clone(), (user_id.to_string(), std::time::Instant::now()));
        Ok(ticket)
    }

    /// Whether `ticket` is the account `user_id`'s, given within `millis`.
    pub fn ticket_holds(&self, ticket: &str, user_id: &str, millis: i64) -> bool {
        let life = Duration::from_millis(u64::try_from(millis).unwrap_or(0)).min(TICKET_LIFE);
        !ticket.is_empty()
            && lock(&self.tickets)
                .get(ticket)
                .is_some_and(|(owner, given)| owner == user_id && given.elapsed() < life)
    }

    /// The session `id` when it is the account `user_id`'s.
    pub fn find(&self, id: &str, user_id: &str) -> Option<Arc<Session>> {
        lock(&self.live)
            .get(id)
            .filter(|session| session.is_of(user_id))
            .cloned()
    }

    /// The session `id` when the account `user_id` owns it or holds a share of it (plans/archive/Terminal-Fancy2.md §4.4), with whether
    /// they may type in it: the owner may; a share holder when the share says so.
    pub fn find_for(&self, id: &str, user_id: &str) -> Option<(Arc<Session>, bool)> {
        let session = lock(&self.live).get(id).cloned()?;
        if session.is_of(user_id) {
            return Some((session, true));
        }
        let write = session.share_of(user_id)?;
        Some((session, write))
    }

    /// The sessions others shared with the account `user_id`, oldest first.
    pub fn shared_with(&self, user_id: &str) -> Vec<Arc<Session>> {
        let mut sessions: Vec<Arc<Session>> = lock(&self.live)
            .values()
            .filter(|session| !session.is_of(user_id) && session.share_of(user_id).is_some())
            .cloned()
            .collect();
        sessions.sort_by_key(|session| session.started);
        sessions
    }

    /// The sessions of the account `user_id`, oldest first.
    pub fn list(&self, user_id: &str) -> Vec<Arc<Session>> {
        let mut sessions: Vec<Arc<Session>> = lock(&self.live)
            .values()
            .filter(|session| session.is_of(user_id))
            .cloned()
            .collect();
        sessions.sort_by_key(|session| session.started);
        sessions
    }

    /// Every session, oldest first: an administrator's list (P9).
    pub fn all(&self) -> Vec<Arc<Session>> {
        let mut sessions: Vec<Arc<Session>> = lock(&self.live).values().cloned().collect();
        sessions.sort_by_key(|session| session.started);
        sessions
    }

    /// The session `id`, whoever's: for an administrator only.
    pub fn find_any(&self, id: &str) -> Option<Arc<Session>> {
        lock(&self.live).get(id).cloned()
    }

    /// The server is stopping: every session ends, but one the holder runs, which is let go to it (§7.5).
    pub fn end_all(&self) {
        let sessions: Vec<Arc<Session>> = lock(&self.live).values().cloned().collect();
        for session in sessions {
            if session.held {
                session.release();
            } else {
                session.end("the server is stopping");
            }
        }
    }

    /// Open an apps session of `user` at `cols` by `rows`: its place in the `terminal` limits, then the client
    /// running as the user with no window yet. The refusal is the limit's reason.
    pub fn open_apps(
        self: &Arc<Self>,
        factory: &Arc<ExecutionContextFactory>,
        user: &Account,
        title: &str,
        cols: u16,
        rows: u16,
    ) -> Result<Arc<Session>, String> {
        let sessions = Sessions::of(factory);
        let username = user.name.as_str();
        let slot = sessions.take(username)?;
        let id = new_id()?;
        let (size, size_in) = watch::channel((cols, rows));
        let redraw = Arc::new(Notify::new());
        let (window, window_in) = watch::channel(Window::default());
        // set again by each page that attaches to it
        let origin = super::Origin::default();
        let start = Start {
            factory: Arc::downgrade(factory),
            sessions,
            who: Who::User(user.clone()),
            terminal: browser_terminal(),
            size: size_in,
            label: format!("browser terminal {id} of {username}"),
            client_ip: String::new(),
            via_edge: false,
            // the client holds the place it was opened with, and gives it back when it ends
            admission: Admission::Held(slot),
            redraw: Some(Arc::clone(&redraw)),
            window: Some(window_in),
            listener: origin.clone(),
        };
        let program = apps_program(start, size, redraw, window);
        let spec = Spec {
            id,
            user: user.clone(),
            kind: Kind::Apps,
            profile: String::new(),
            title: if title.is_empty() {
                "Apps".to_string()
            } else {
                title.to_string()
            },
            cwd: String::new(),
            cols,
            rows,
            detached_for: self.detach,
            replay: 0,
            slot: None,
            on_end: None,
            held: false,
            agent: false,
            attend: None,
            origin,
            adopted: false,
            count_from: 0,
            prelude: Vec::new(),
        };
        self.watch_accounts(factory);
        Ok(session::spawn(self, spec, program))
    }
}

/// The browser's terminal: what the apps and the command line are told about it.
fn browser_terminal() -> Terminal {
    Terminal {
        term: "xterm-256color".to_string(),
        env: BTreeMap::from([
            ("COLORTERM".to_string(), "truecolor".to_string()),
            ("LANG".to_string(), "C.UTF-8".to_string()),
        ]),
    }
}

/// What a command line session is opened with.
#[cfg(feature = "devtools")]
pub(crate) struct CommandSpec {
    pub id: String,
    pub user: Account,
    pub title: String,
    pub cols: u16,
    pub rows: u16,
    pub on_end: Option<Box<dyn FnOnce(u32, String) + Send>>,
    /// Where it was opened from, which `sh` at it is checked by.
    pub facts: super::access::Facts,
}

#[cfg(feature = "devtools")]
impl Registry {
    /// Open a `moqui>` command line of the spec's user (plans/archive/Terminal-Fancy.md §6): its place in the `terminal`
    /// limits, then the prompt's loop on a pipe. The caller checked who may and from where (`super::access`).
    pub fn open_command(
        self: &Arc<Self>,
        factory: &Arc<ExecutionContextFactory>,
        spec: CommandSpec,
    ) -> Result<Arc<Session>, String> {
        let sessions = Sessions::of(factory);
        let slot = sessions.take(&spec.user.name)?;
        let (size, size_in) = watch::channel((spec.cols, spec.rows));
        let redraw = Arc::new(Notify::new());
        let (window, window_in) = watch::channel(Window::default());
        // `apps` at this prompt runs in the place the command line holds, and says the listener the page attached to it
        // came over
        let origin = super::Origin::default();
        let apps = Start {
            factory: Arc::downgrade(factory),
            sessions,
            who: Who::User(spec.user.clone()),
            terminal: browser_terminal(),
            size: size_in,
            label: format!("browser command line {} of {}: apps", spec.id, spec.user.name),
            client_ip: String::new(),
            via_edge: false,
            admission: Admission::Counted,
            redraw: Some(Arc::clone(&redraw)),
            window: Some(window_in),
            listener: origin.clone(),
        };
        let user = crate::command::PromptUser::of(&spec.user);
        #[cfg(unix)]
        let host = Some(crate::command::host::HostAccess {
            factory: Arc::downgrade(factory),
            user: user.clone(),
            size: size.subscribe(),
            facts: spec.facts.clone(),
            session_id: spec.id.clone(),
            signed_in: None,
        });
        #[cfg(not(unix))]
        let host = crate::command::HostCommand;
        let (ours, theirs) = tokio::io::duplex(PIPE);
        let (output, input) = tokio::io::split(ours);
        let weak = Arc::downgrade(factory);
        let from = spec.facts.client_ip.clone();
        let running = crate::edge::handle()
            .spawn(async move { crate::command::interactive(theirs, &weak, &user, &from, true, Ok(apps), host).await });
        let program = Program {
            output: Box::pin(output),
            input: Box::pin(input),
            resize: Box::new(move |cols, rows| {
                size.send_replace((cols, rows));
            }),
            // the ring replays the prompt; `apps` running at it draws itself again
            redraw: Some(Box::new(move || redraw.notify_one())),
            window: Some(Box::new(move |now| {
                window.send_replace(now);
            })),
            hang_up: None,
            kill: None,
            ended: Box::pin(async move {
                Ended {
                    status: running.await.unwrap_or(1),
                    note: None,
                }
            }),
        };
        let spec = Spec {
            id: spec.id,
            user: spec.user,
            kind: Kind::Command,
            profile: String::new(),
            title: if spec.title.is_empty() {
                "moqui>".to_string()
            } else {
                spec.title
            },
            cwd: String::new(),
            cols: spec.cols,
            rows: spec.rows,
            detached_for: self.host_detach,
            replay: self.replay,
            slot: Some(slot),
            on_end: spec.on_end,
            held: false,
            agent: false,
            attend: Some(super::notice::hook(factory)),
            origin,
            adopted: false,
            count_from: 0,
            prelude: Vec::new(),
        };
        self.watch_accounts(factory);
        Ok(session::spawn(self, spec, program))
    }
}

/// What a host session is opened with.
#[cfg(all(feature = "devtools", unix))]
pub(crate) struct HostSpec {
    pub id: String,
    pub user: Account,
    pub profile: super::host::Profile,
    pub launch: super::host::Launch,
    pub title: String,
    pub on_end: Option<Box<dyn FnOnce(u32, String) + Send>>,
    /// Host, or Thread (plans/archive/Terminal-Fancy2.md §4.7).
    pub kind: Kind,
    /// Kept from its first byte: a thread terminal's history (§4.5's history mode).
    pub record: Option<super::record::Keep>,
    /// What it shows before its program's output: a thread terminal started again shows its history first.
    pub prelude: Vec<u8>,
    /// A thread terminal's conversation and the rest.
    pub thread: Option<super::session::ThreadMeta>,
}

#[cfg(all(feature = "devtools", unix))]
impl Registry {
    /// Open a program on the server's operating system for the spec's user (§7): its place in the host limits, then the
    /// program on a pty. The caller checked who may and from where.
    pub fn open_host(
        self: &Arc<Self>,
        factory: &Arc<ExecutionContextFactory>,
        spec: HostSpec,
    ) -> Result<Arc<Session>, String> {
        let slot = super::host::HostSessions::of(factory).take(&spec.user.name)?;
        // in the holder, so it outlives the server (§7.5); in the server when no holder starts
        let holder = super::held::Holder::of(factory);
        let in_holder = holder.in_use() && {
            let holder = Arc::clone(&holder);
            match crate::edge::block_on(async move { holder.ensure().await }) {
                Ok(Ok(())) => true,
                Ok(Err(err)) => {
                    tracing::error!("no terminal holder, so host sessions end with the server: {err}");
                    holder_give_up(factory);
                    false
                }
                Err(err) => {
                    tracing::error!(
                        "no terminal holder, so host sessions end with the server: {}",
                        err.message()
                    );
                    holder_give_up(factory);
                    false
                }
            }
        };
        let program = if in_holder {
            let meta = serde_json::json!({
                "userId": spec.user.id, "username": spec.user.name, "profile": spec.profile.name, "kind": spec.kind.as_str(),
                "title": if spec.title.is_empty() { spec.profile.title.clone() } else { spec.title.clone() },
                "cwd": spec.launch.directory.to_string_lossy(), "cols": spec.launch.cols, "rows": spec.launch.rows,
                "agent": spec.profile.agent, "thread": spec.thread.as_ref().map(super::session::ThreadMeta::to_json),
            });
            let (holder, id, launch, replay) = (Arc::clone(&holder), spec.id.clone(), spec.launch.clone(), self.replay);
            let record = spec.record.clone();
            match crate::edge::block_on(async move { holder.open(&id, &launch, replay, meta, record.as_ref()).await }) {
                Ok(Ok(program)) => program,
                Ok(Err(err)) => return Err(err.to_string()),
                Err(err) => return Err(err.message().to_string()),
            }
        } else {
            spec.launch
                .start()
                .map_err(|err| format!("{} did not start: {err}", spec.launch.command_line()))?
        };
        let (record, thread) = (spec.record, spec.thread);
        let spec = Spec {
            id: spec.id,
            user: spec.user,
            kind: spec.kind,
            title: if spec.title.is_empty() {
                spec.profile.title.clone()
            } else {
                spec.title
            },
            profile: spec.profile.name,
            cwd: spec.launch.directory.to_string_lossy().into_owned(),
            cols: spec.launch.cols,
            rows: spec.launch.rows,
            detached_for: self.host_detach,
            replay: self.replay,
            slot: Some(slot),
            on_end: spec.on_end,
            held: in_holder,
            agent: spec.profile.agent,
            attend: Some(super::notice::hook(factory)),
            origin: super::Origin::default(),
            adopted: false,
            count_from: 0,
            prelude: spec.prelude,
        };
        self.watch_accounts(factory);
        let session = session::spawn(self, spec, program);
        if let Some(thread) = thread {
            session.set_thread(thread);
        }
        // a session in process is recorded by its pump; a held one's holder started it with the program
        if let (Some(keep), false) = (record, in_holder) {
            let recording = Arc::clone(&session);
            if let Err(err) = crate::edge::block_on(async move { recording.record(Some(keep)).await })
                .map_err(|err| err.message().to_string())
                .and_then(|started| started)
            {
                tracing::error!("terminal session {}: its history is not kept: {err}", session.id);
            }
        }
        Ok(session)
    }

    /// List again a host session the holder kept from the server before (§7.5), for its user.
    pub fn adopt_host(self: &Arc<Self>, factory: &Arc<ExecutionContextFactory>, adopted: Adopted) {
        // its place in the limits, when there is one: it is running either way
        let slot = super::host::HostSessions::of(factory).take(&adopted.user.name).ok();
        let spec = Spec {
            on_end: Some(super::audit::on_end(Arc::downgrade(factory), adopted.id.clone())),
            id: adopted.id,
            user: adopted.user,
            kind: adopted.kind,
            profile: adopted.profile,
            title: adopted.title,
            cwd: adopted.cwd,
            cols: adopted.cols,
            rows: adopted.rows,
            detached_for: self.host_detach,
            replay: self.replay,
            slot,
            held: true,
            agent: adopted.agent,
            attend: Some(super::notice::hook(factory)),
            origin: super::Origin::default(),
            adopted: true,
            count_from: adopted.count_from,
            prelude: Vec::new(),
        };
        let thread = adopted.thread;
        self.watch_accounts(factory);
        let session = session::spawn(self, spec, adopted.program);
        if let Some(thread) = thread {
            session.set_thread(thread);
        }
        // its shares and its recording outlive the restart in their rows (D15, §4.5)
        super::share::reload(Arc::downgrade(factory), Arc::clone(&session));
        super::recording::reload(Arc::downgrade(factory), session);
    }

    pub fn contains(&self, id: &str) -> bool {
        lock(&self.live).contains_key(id)
    }
}

#[cfg(all(feature = "devtools", unix))]
fn holder_give_up(factory: &ExecutionContextFactory) {
    super::held::Holder::of(factory).give_up();
}

/// A host session taken back from the holder.
#[cfg(all(feature = "devtools", unix))]
pub(crate) struct Adopted {
    pub id: String,
    pub user: Account,
    pub profile: String,
    pub title: String,
    pub cwd: String,
    pub cols: u16,
    pub rows: u16,
    pub agent: bool,
    pub program: Program,
    /// The holder's count where the program's replay starts, less the modes' preamble (D17).
    pub count_from: u64,
    /// Host or Thread, as the holder's meta says.
    pub kind: Kind,
    pub thread: Option<super::session::ThreadMeta>,
}

/// A new session id: 22 URL-safe characters, 132 random bits.
pub(crate) fn new_id() -> Result<String, String> {
    moqui_core::user::random_string(22).map_err(|err| err.message().to_string())
}

/// The apps client on a pipe, as a session's program. Its input closing ends it, as a socket closing does.
fn apps_program(
    mut start: Start,
    size: watch::Sender<(u16, u16)>,
    redraw: Arc<Notify>,
    window: watch::Sender<Window>,
) -> Program {
    let (ours, mut theirs) = tokio::io::duplex(PIPE);
    let (output, input) = tokio::io::split(ours);
    let running = crate::edge::handle().spawn(async move { super::serve(&mut theirs, &mut start).await });
    Program {
        output: Box::pin(output),
        input: Box::pin(input),
        resize: Box::new(move |cols, rows| {
            size.send_replace((cols, rows));
        }),
        redraw: Some(Box::new(move || redraw.notify_one())),
        window: Some(Box::new(move |now| {
            window.send_replace(now);
        })),
        hang_up: None,
        kill: None,
        ended: Box::pin(async move {
            running.await.unwrap_or(Ended {
                status: 1,
                note: Some("the session stopped".to_string()),
            })
        }),
    }
}

/// The server's stop, through the extension: every kept session ends.
pub(crate) fn before_shutdown(factory: &ExecutionContextFactory) {
    Registry::of(factory).end_all();
}
