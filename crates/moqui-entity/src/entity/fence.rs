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

//! The read fence (plans/archive/LLM-A2A-Assist.md 4.6): a thread-scoped guard, like sim mode, under which nothing may change
//! data or reach outside. Every READ tool and every agent screen render runs fenced, so READ is a claim checked at
//! runtime: a mislabeled service fails instead of writing.
//!
//! [`cache::gate_write`](super::cache::gate_write), the single write path, refuses an entity write outside
//! [`ALLOWED_ENTITIES`] (the bookkeeping any request writes, and the run records the agent runtime writes while a tool
//! runs); raw SQL that is not a query is refused too ([`check_sql`]). The side effects sim mode stops are refused,
//! each where sim stops it ([`check_effect`]): an async service call and the tx-commit service rules (both run on
//! another thread, unfenced), every outbound HTTP call but a model provider's (remote REST, script HTTP, resource
//! HTTP, system sync and messages, link previews, mail sign-in and discovery), git fetches and imports, printing, mail
//! sending, polling and sync.
//!
//! The resource writes (a file, runtime or component location, a provider's, a database resource) and the publish of a
//! notification are refused too ([`Effect::Resource`], [`Effect::Notify`]), in `moqui_core::context::ResourceFacade` and
//! the notification message's send; so are an SFTP connection (system messages, backups, scripts), a mail server
//! connection, the embedded database's backup and a program a script runs ([`Effect::Process`]).
//!
//! A service that acts outside the database says so in its definition (`outside-effect`), and is refused whole before it
//! runs (`moqui_core::service::call`). `moqui-host`'s `fence_services` test reads every Rust service's definition, so one
//! that says nothing must be in its list of those with no such effect or with a check of their own.
//!
//! A refusal is an error whose message starts with [`FENCE_ERROR`], and it is kept on the fence
//! ([`FenceGuard::violations`]), so a caller learns of it even when the code under the fence caught the error. A fence
//! is entered with [`enter`] and lifted for a stretch with [`lift`] (an approved write inside a fenced render); both
//! nest. The fence is not part of the execution context: work handed to another thread is not fenced, which is why
//! the async calls are refused.
//!
//! The sim preview of an approval ([`enter_sim`], plans/archive/LLM-A2A-Assist.md 4.8) is a fence of its own kind: entity
//! writes go on, into the sim overlay, but every side effect is refused (an async call excepted, which sim mode skips),
//! and so are writes of the agent's own records, which a sim leaves on production. A lift does not lift it: the
//! approved transition a preview renders writes into the overlay and still reaches nothing outside.
//!
//! A remote tool an admin marked READ (an MCP client tool, plans/archive/LLM-A2A-Assist.md 13.12) is still an outbound effect:
//! it runs under the read fence with a permit for its own server's origin ([`enter_remote`], [`check_remote`]), so its
//! one call goes out while every write and every other effect is still refused. A permit is no lift: it lets through
//! nothing but a remote call to that origin, and a sim preview refuses that too.
//!
//! A thread kept in ([`keep_in`]: a tool call of an agent whose words may not leave this server) has every remote call
//! refused, under a permit and a lift too, and with no fence at all. A model provider's call is none of them.
//!
//! A firm fence ([`enter_firm`]: a request marked as an act of Assist's in the user's page) is one that no lift or permit
//! under it lets anything through, for what must write nothing whatever it calls: the lifts are there for an agent's own
//! run, which keeps its records, and such a request is no run. Work it hands to a context of its own on another thread
//! takes it along ([`firm_label`]).
//!
//! A change of a document people have open, which is in this server's memory and not yet a write, is an effect of its
//! own ([`Effect::Live`], [`check_live`]), refused where the document's room is changed.
//!
//! A screen's tool that changes one document (`agent-tool.document`) runs in a fence that lets that through for its own
//! document ([`enter_document`]), and the save of it where the code that saves it says so ([`own_save`]); every other
//! write and effect is refused, so what the user allowed for a document cannot send, delete or write elsewhere.

use std::cell::{Cell, RefCell};
use std::marker::PhantomData;

use moqui_lib::error::Error;

/// How a fence refusal's message starts.
pub const FENCE_ERROR: &str = "read fence:";

/// Entities written under the fence: the sequence banks, authorization failures and
/// tarpit locks, visits, visitors and sessions, and the login history a step job's login writes; and the run
/// bookkeeping the agent runtime writes while a tool runs (its events and the run's event sequence, the run's steps,
/// messages and tool calls, a provider call a tool makes, its usage and its quota reservation). Nothing else of
/// `moqui.agent` or `moqui.llm`:
/// approvals, policies, memory and endpoints are not a read tool's to write.
pub const ALLOWED_ENTITIES: &[&str] = &[
    "moqui.entity.SequenceValueItem",
    "moqui.security.ArtifactAuthzFailure",
    "moqui.security.ArtifactTarpitLock",
    "moqui.security.UserLoginHistory",
    "moqui.server.Visit",
    "moqui.server.Visitor",
    "moqui.server.HttpSession",
    "moqui.agent.AgentRun",
    "moqui.agent.AgentRunStep",
    "moqui.agent.AgentRunEvent",
    "moqui.agent.AgentMessage",
    "moqui.agent.AgentMessagePart",
    "moqui.agent.AgentToolCall",
    "moqui.llm.LlmCall",
    "moqui.llm.LlmUsageDaily",
    "moqui.llm.LlmQuotaReservation",
];

/// The scopes of `moqui.server.NamedLock` a transaction row lock may take under the fence
/// ([`check_lock`]): the quota lock of a provider call a tool makes (`LlmQuota`, one row per user and per API client).
/// The entity itself is not allowed, so a read tool under the fence takes no other lock, and writes no lock row
/// through the entity facade.
pub const ALLOWED_LOCK_SCOPES: &[&str] = &["LlmQuota"];

/// A side effect sim mode also stops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// An async service call or the tx-commit service rules: work another thread runs unfenced.
    AsyncCall,
    /// An outbound call: HTTP, a git fetch, mail sign-in and discovery.
    RemoteCall,
    Print,
    /// Sending, polling or syncing mail.
    Mail,
    /// SQL that is not a query.
    Sql,
    /// Writing, moving or deleting a resource: a file, runtime or component location, a provider's (git, content
    /// storage), a database resource.
    Resource,
    /// Publishing a notification (to sockets, the cluster, alerts).
    Notify,
    /// Running a program of the host, or changing what this server runs: its conf, a listener, a loaded component, a
    /// model in memory.
    Process,
    /// Changing a document people have open (a co-edited page, a sheet), in memory before anything is written.
    Live,
    /// Checking a password or a second factor's code: a wrong one is counted toward the account's lock, which a sim
    /// has no copy of. Refused in a sim alone; elsewhere a check counts whatever is fenced.
    Credential,
}

impl Effect {
    pub fn as_str(self) -> &'static str {
        match self {
            Effect::AsyncCall => "an async service call",
            Effect::RemoteCall => "a remote call",
            Effect::Print => "printing",
            Effect::Mail => "mail",
            Effect::Sql => "SQL that may write",
            Effect::Resource => "a resource write",
            Effect::Notify => "a notification",
            Effect::Process => "running a program or changing what the server runs",
            Effect::Credential => "checking a password or a code",
            Effect::Live => "a change of an open document",
        }
    }

    /// Its name as a service's `outside-effect` gives it.
    pub fn name(self) -> &'static str {
        match self {
            Effect::AsyncCall => "async-call",
            Effect::RemoteCall => "remote-call",
            Effect::Print => "print",
            Effect::Mail => "mail",
            Effect::Sql => "sql",
            Effect::Resource => "resource",
            Effect::Notify => "notify",
            Effect::Process => "process",
            Effect::Live => "live",
            Effect::Credential => "credential",
        }
    }

    /// The effect a service's `outside-effect` names.
    pub fn parse(name: &str) -> Option<Self> {
        [
            Effect::RemoteCall,
            Effect::Print,
            Effect::Mail,
            Effect::Sql,
            Effect::Resource,
            Effect::Process,
            Effect::Live,
        ]
        .into_iter()
        .find(|effect| effect.name() == name)
    }
}

/// What the fence refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Violation {
    /// An entity write: the entity's full name and the operation (create, update, delete, upsert).
    Write { entity: String, operation: String },
    /// A side effect, with what it was for (a service name, a server).
    Effect { effect: Effect, target: String },
}

impl Violation {
    /// One line for a log or a tool result.
    pub fn describe(&self) -> String {
        match self {
            Violation::Write { entity, operation } => format!("{operation} of {entity}"),
            Violation::Effect { effect, target } if target.is_empty() => effect.as_str().to_string(),
            Violation::Effect { effect, target } => format!("{} ({target})", effect.as_str()),
        }
    }
}

/// The document a screen's tool changes: the parameter that names it (the id field's own name, `wikiPageId`,
/// `definitionId`, `roomId`) and its value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    pub field: String,
    pub id: String,
}

impl Document {
    pub fn new(field: impl Into<String>, id: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            id: id.into(),
        }
    }

    /// Whether one of `names`, the ways a document is named, names this one.
    fn is(&self, names: &[(&str, &str)]) -> bool {
        !self.id.is_empty() && names.iter().any(|(field, id)| *field == self.field && *id == self.id)
    }
}

/// What a frame of the fence stack is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// The read fence: no write, no side effect.
    Read,
    /// A read fence that nothing above it lifts.
    Firm,
    /// A lifted stretch of the read fence.
    Lifted,
    /// A sim preview: writes go to the overlay, no side effect; never lifted.
    Sim,
    /// Local workflow execution allows entity writes, but no external effects.
    Local,
    /// A permit for a remote call to one origin, over the fence below it: it decides nothing else.
    Remote,
    /// The fence of a tool that changes one document: as the read fence, but for live changes of that document.
    Document,
    /// The stretch of a [`Kind::Document`] fence that saves its document.
    Saving,
}

struct Frame {
    kind: Kind,
    label: Option<String>,
    violations: Vec<Violation>,
    /// The origin a [`Kind::Remote`] frame lets calls go to.
    origin: Option<String>,
    /// The document of a [`Kind::Document`] frame.
    document: Option<Document>,
}

thread_local! {
    static FENCE: RefCell<Vec<Frame>> = const { RefCell::new(Vec::new()) };
    static LIVE_CHANGES: Cell<u64> = const { Cell::new(0) };
    static KEPT_IN: Cell<u32> = const { Cell::new(0) };
}

/// Told by the code that changed an open document, or saved it in a transaction of its own, once it is done: no rollback
/// takes that back, so what runs around it can say so when it then fails ([`live_changes`]).
pub fn note_live_change() {
    LIVE_CHANGES.with(|changes| changes.set(changes.get().wrapping_add(1)));
}

/// How many such changes this thread has made: a caller compares it before and after.
pub fn live_changes() -> u64 {
    LIVE_CHANGES.with(Cell::get)
}

/// Holds the fence until dropped. Not `Send`: the fence belongs to the thread that entered it.
#[must_use = "the fence ends when the guard drops"]
pub struct FenceGuard {
    depth: usize,
    _thread: PhantomData<*const ()>,
}

impl FenceGuard {
    /// What this fence refused so far, oldest first.
    pub fn violations(&self) -> Vec<Violation> {
        FENCE.with(|stack| {
            stack
                .borrow()
                .get(self.depth - 1)
                .map(|frame| frame.violations.clone())
                .unwrap_or_default()
        })
    }
}

impl Drop for FenceGuard {
    fn drop(&mut self) {
        pop_to(self.depth);
    }
}

/// Holds a lifted stretch until dropped.
#[must_use = "the fence is back when the guard drops"]
pub struct LiftGuard {
    depth: usize,
    _thread: PhantomData<*const ()>,
}

impl Drop for LiftGuard {
    fn drop(&mut self) {
        pop_to(self.depth);
    }
}

fn push(kind: Kind, label: Option<String>) -> usize {
    push_frame(kind, label, None, None)
}

fn push_frame(kind: Kind, label: Option<String>, origin: Option<String>, document: Option<Document>) -> usize {
    FENCE.with(|stack| {
        let mut stack = stack.borrow_mut();
        stack.push(Frame {
            kind,
            label,
            violations: Vec::new(),
            origin,
            document,
        });
        stack.len()
    })
}

/// Drop the frame at `depth` and any left above it. A frame already gone (a cleared thread) is not an error.
fn pop_to(depth: usize) {
    FENCE.with(|stack| {
        let mut stack = stack.borrow_mut();
        if stack.len() >= depth {
            stack.truncate(depth - 1);
        }
    });
}

/// Fence this thread until the guard drops. `label` names what runs fenced (a tool, a render) in the refusals.
pub fn enter(label: impl Into<String>) -> FenceGuard {
    FenceGuard {
        depth: push(Kind::Read, Some(label.into())),
        _thread: PhantomData,
    }
}

/// Fence this thread until the guard drops, as [`enter`] does, but with no lift, no remote permit and none of the agent
/// runtime's records let through.
pub fn enter_firm(label: impl Into<String>) -> FenceGuard {
    FenceGuard {
        depth: push(Kind::Firm, Some(label.into())),
        _thread: PhantomData,
    }
}

/// The label of the firm fence of this thread, for a thread that goes on with its work to enter.
pub fn firm_label() -> Option<String> {
    FENCE.with(|stack| {
        let stack = stack.borrow();
        let firm = stack.iter().find(|frame| frame.kind == Kind::Firm)?;
        Some(firm.label.clone().unwrap_or_default())
    })
}

/// Whether a firm fence of this thread refused something.
pub fn firm_refused() -> bool {
    FENCE.with(|stack| {
        let stack = stack.borrow();
        let refused = |frame: &Frame| frame.kind == Kind::Firm && !frame.violations.is_empty();
        stack.iter().any(refused)
    })
}

/// Fence this thread for a sim preview until the guard drops: entity writes go on (into the sim overlay the caller
/// entered), the agent's own records and every side effect but an async call (which sim skips) are refused, and no
/// [`lift`] lifts it.
pub fn enter_sim(label: impl Into<String>) -> FenceGuard {
    FenceGuard {
        depth: push(Kind::Sim, Some(label.into())),
        _thread: PhantomData,
    }
}

/// Restrict an action to local writes. Read and simulation restrictions still apply.
pub fn enter_local(label: impl Into<String>) -> FenceGuard {
    FenceGuard {
        depth: push(Kind::Local, Some(label.into())),
        _thread: PhantomData,
    }
}

/// An inner read or lift cannot authorize an external effect inside a local action.
pub fn local_active() -> bool {
    FENCE.with(|stack| stack.borrow().iter().any(|frame| frame.kind == Kind::Local))
}

/// Lift the read fence until the guard drops: an approved write inside a fenced render. A sim preview stays fenced.
pub fn lift() -> LiftGuard {
    LiftGuard {
        depth: push(Kind::Lifted, None),
        _thread: PhantomData,
    }
}

/// Permit a remote call to `origin` (`scheme://host:port`) until the guard drops: under the read fence a READ remote
/// tool's call goes out ([`check_remote`]); everything else stays as the fence below has it, and a sim refuses it too.
pub fn enter_remote(label: impl Into<String>, origin: &str) -> LiftGuard {
    LiftGuard {
        depth: push_frame(
            Kind::Remote,
            Some(label.into()),
            Some(origin.to_ascii_lowercase()),
            None,
        ),
        _thread: PhantomData,
    }
}

/// Refuse every remote call of this thread until the guard drops, whatever is fenced, lifted or permitted
/// ([`Effect::RemoteCall`]).
pub fn keep_in() -> KeptIn {
    KEPT_IN.with(|kept| kept.set(kept.get() + 1));
    KeptIn { _thread: PhantomData }
}

/// Holds [`keep_in`] until dropped.
#[must_use = "remote calls go out again when the guard drops"]
pub struct KeptIn {
    _thread: PhantomData<*const ()>,
}

impl Drop for KeptIn {
    fn drop(&mut self) {
        KEPT_IN.with(|kept| kept.set(kept.get().saturating_sub(1)));
    }
}

fn kept_in() -> bool {
    KEPT_IN.with(Cell::get) > 0
}

/// Fence this thread for a tool that changes `document` and nothing else, until the guard drops: the read fence, but a
/// live change of that document goes on ([`check_live`]) and so does the save of it ([`own_save`]). Inside another
/// fence it lets nothing more through: it is that fence again.
pub fn enter_document(label: impl Into<String>, document: Document) -> FenceGuard {
    let kind = match in_force() {
        None => Kind::Document,
        Some((_, Kind::Sim)) => Kind::Sim,
        Some(_) => Kind::Read,
    };
    FenceGuard {
        depth: push_frame(kind, Some(label.into()), None, Some(document)),
        _thread: PhantomData,
    }
}

/// Taken by the code that saves a document, for as long as it saves it. In the fence of a tool that changes the
/// document of one of `names` (its id fields and their values) the save's writes go on, with what a save sets off here:
/// resource writes, notices and the services' own async calls. Mail, calls to other servers, printing, SQL and programs
/// are still refused, and so are the agent's own records. With no such fence, or another document's, None: nothing
/// changes.
pub fn own_save(names: &[(&str, &str)]) -> Option<LiftGuard> {
    if local_active() {
        return None;
    }
    let (at, _) = in_force().filter(|(_, kind)| matches!(kind, Kind::Document | Kind::Saving))?;
    is_own(at, names).then(|| LiftGuard {
        depth: push(Kind::Saving, None),
        _thread: PhantomData,
    })
}

/// Whether the document of the fence at `at` is the one `names` name.
fn is_own(at: usize, names: &[(&str, &str)]) -> bool {
    FENCE.with(|stack| {
        let stack = stack.borrow();
        let document = stack.get(at).and_then(|frame| frame.document.as_ref());
        document.is_some_and(|document| document.is(names))
    })
}

/// The frame that decides now: a firm fence anywhere, else the read fence or a document's on top (a remote permit above
/// it aside), else a sim preview, else a local action, with its index. A save of a document's own is decided by its stretch,
/// with the index of the document's fence, which keeps what it refuses.
fn in_force() -> Option<(usize, Kind)> {
    FENCE.with(|stack| {
        let stack = stack.borrow();
        if let Some(firm) = stack.iter().position(|frame| frame.kind == Kind::Firm) {
            return Some((firm, Kind::Firm));
        }
        let last = stack
            .iter()
            .rposition(|frame| !matches!(frame.kind, Kind::Remote | Kind::Local));
        if let Some(last) = last {
            match stack[last].kind {
                kind @ (Kind::Read | Kind::Document) => return Some((last, kind)),
                Kind::Saving => {
                    let fence = stack.iter().rposition(|frame| frame.kind == Kind::Document)?;
                    return Some((fence, Kind::Saving));
                }
                _ => {}
            }
        }
        stack
            .iter()
            .rposition(|frame| frame.kind == Kind::Sim)
            .map(|at| (at, Kind::Sim))
            .or_else(|| {
                stack
                    .iter()
                    .rposition(|frame| frame.kind == Kind::Local)
                    .map(|at| (at, Kind::Local))
            })
    })
}

/// Whether this thread is fenced now: the read fence, or a sim preview.
pub fn active() -> bool {
    in_force().is_some()
}

/// The label of the fence in force.
pub fn label() -> Option<String> {
    let (at, _) = in_force()?;
    FENCE.with(|stack| stack.borrow().get(at).and_then(|frame| frame.label.clone()))
}

/// Forget every fence of this thread: the pools call it when a unit of work is over, so a guard that was leaked does
/// not fence the thread's later work.
pub fn clear() {
    FENCE.with(|stack| stack.borrow_mut().clear());
    KEPT_IN.with(|kept| kept.set(0));
}

/// Whether an entity (its full name) is written under the fence.
pub fn allows_entity(full_name: &str) -> bool {
    ALLOWED_ENTITIES.contains(&full_name)
}

/// Whether a `NamedLock` row lock of `scope` is taken under the read fence.
pub fn allows_lock_scope(scope: &str) -> bool {
    ALLOWED_LOCK_SCOPES.contains(&scope)
}

/// Refuse a transaction row lock of `NamedLock` `scope` when fenced: under the read fence unless the scope is allowed
/// ([`ALLOWED_LOCK_SCOPES`]); under a preview when the sim leaves the scope on production
/// ([`super::cache::SIM_PRODUCTION_LOCK_SCOPES`]), as it refuses a write of the agent's own records.
///
/// # Errors
///
/// Returns the refusal, which is also kept on the fence.
pub fn check_lock(scope: &str) -> Result<(), Error> {
    let allowed = match in_force() {
        None => true,
        Some((_, Kind::Read | Kind::Document)) => allows_lock_scope(scope),
        Some((_, Kind::Saving)) => true,
        Some((_, Kind::Firm)) => false,
        Some((_, _)) => !super::cache::SIM_PRODUCTION_LOCK_SCOPES.contains(&scope),
    };
    if allowed {
        return Ok(());
    }
    refuse(Violation::Write {
        entity: "moqui.server.NamedLock".to_string(),
        operation: format!("lock {scope}"),
    })
}

/// Whether `error` is a fence refusal.
pub fn is_fence_error(error: &Error) -> bool {
    error.message().contains(FENCE_ERROR)
}

/// Refuse a write of `full_name` when fenced and the entity is not allowed.
///
/// # Errors
///
/// Returns the refusal, which is also kept on the fence.
pub fn check_write(full_name: &str, operation: &str) -> Result<(), Error> {
    let allowed = match in_force() {
        None => true,
        Some((_, Kind::Local)) => true,
        Some((_, Kind::Read | Kind::Document)) => allows_entity(full_name),
        Some((_, Kind::Saving)) => {
            allows_entity(full_name) || !(full_name.starts_with("moqui.agent.") || full_name.starts_with("moqui.llm."))
        }
        Some((_, Kind::Firm)) => {
            allows_entity(full_name) && !full_name.starts_with("moqui.agent.") && !full_name.starts_with("moqui.llm.")
        }
        // the overlay takes the write, but the agent's records and the sequence banks stay on production in a sim: a
        // preview leaves them (a bank refill is not an entity write, so it is not refused here)
        Some((_, _)) => {
            !(full_name.starts_with("moqui.agent.")
                || full_name.starts_with("moqui.llm.")
                || full_name == "moqui.entity.SequenceValueItem")
        }
    };
    if allowed {
        return Ok(());
    }
    refuse(Violation::Write {
        entity: full_name.to_string(),
        operation: operation.to_string(),
    })
}

/// Refuse a side effect when fenced. `target` says what it was for: a service name, a printer, a mail server.
///
/// # Errors
///
/// Returns the refusal, which is also kept on the fence.
pub fn check_effect(effect: Effect, target: &str) -> Result<(), Error> {
    match in_force() {
        _ if effect == Effect::RemoteCall && kept_in() => {}
        None => return Ok(()),
        // sim mode skips an async call and the tx-commit rules itself
        Some((_, Kind::Sim)) if effect == Effect::AsyncCall && !local_active() => return Ok(()),
        Some((_, Kind::Saving))
            if !local_active()
                && matches!(
                    effect,
                    Effect::Live | Effect::Resource | Effect::Notify | Effect::AsyncCall
                ) =>
        {
            return Ok(())
        }
        Some(_) => {}
    }
    refuse(Violation::Effect {
        effect,
        target: target.to_string(),
    })
}

/// Refuse a change of an open document when fenced, unless the fence is of a tool that changes this one
/// ([`enter_document`]). `names` are the ways the document is named, each an id field and its value
/// (`("wikiPageId", "100000")`), the plainest first.
///
/// # Errors
///
/// Returns the refusal, which is also kept on the fence.
pub fn check_live(names: &[(&str, &str)]) -> Result<(), Error> {
    if !local_active() && matches!(in_force(), Some((at, Kind::Document)) if is_own(at, names)) {
        return Ok(());
    }
    let target = names.first().map(|(field, id)| format!("{field} {id}"));
    check_effect(Effect::Live, target.as_deref().unwrap_or_default())
}

/// Refuse a remote call to `origin` (`scheme://host:port`) when fenced, unless a permit for that origin
/// ([`enter_remote`]) is above the read fence; a sim preview refuses it always. `target` says what it was for.
///
/// # Errors
///
/// Returns the refusal, which is also kept on the fence.
pub fn check_remote(origin: &str, target: &str) -> Result<(), Error> {
    let Some((at, kind)) = in_force() else {
        return check_effect(Effect::RemoteCall, target);
    };
    let origin = origin.to_ascii_lowercase();
    // a render inside a sim preview is a read fence over the sim: the permit never lifts the sim
    let permitted = kind == Kind::Read
        && !kept_in()
        && FENCE.with(|stack| {
            let stack = stack.borrow();
            !stack.iter().any(|frame| matches!(frame.kind, Kind::Sim | Kind::Local))
                && stack
                    .iter()
                    .skip(at + 1)
                    .any(|frame| frame.kind == Kind::Remote && frame.origin.as_deref() == Some(origin.as_str()))
        });
    if permitted {
        return Ok(());
    }
    refuse(Violation::Effect {
        effect: Effect::RemoteCall,
        target: target.to_string(),
    })
}

/// [`check_effect`] for code that skips the effect rather than failing, as it does in sim mode: true when fenced, the
/// refusal kept on the fence and logged.
pub fn refuses(effect: Effect, target: &str) -> bool {
    check_effect(effect, target).is_err()
}

/// Words that make a query-shaped statement write: a data-modifying `WITH`, `SELECT … INTO`, `FOR UPDATE`, and the
/// functions with effects. Other writes (DDL, `SET`, `COPY`, `VACUUM`, `DO`) start with their own word, and a second
/// statement after a `;` is refused.
const WRITE_WORDS: &[&str] = &[
    "insert",
    "update",
    "delete",
    "merge",
    "upsert",
    "into",
    "call",
    "exec",
    "execute",
    "nextval",
    "setval",
    "pg_advisory_lock",
    "pg_advisory_xact_lock",
    "pg_terminate_backend",
    "pg_cancel_backend",
    "lo_import",
    "lo_export",
    "dblink",
    "dblink_exec",
];

/// Refuse raw SQL when fenced unless it is a plain query: it starts with `select`, `with`, `values`, `table`, `show`
/// or `explain` and has none of [`WRITE_WORDS`] (so `WITH d AS (DELETE …)`, `SELECT … INTO` and `nextval` are refused
/// too). A query that a word misjudges is refused, never a write let through.
///
/// # Errors
///
/// Returns the refusal, which is also kept on the fence.
pub fn check_sql(sql: &str) -> Result<(), Error> {
    if !active() {
        return Ok(());
    }
    if only_reads(sql) {
        return Ok(());
    }
    check_effect(Effect::Sql, &shown_sql(sql))
}

/// Whether `sql` is a plain query, as [`check_sql`] tells one.
pub(super) fn only_reads(sql: &str) -> bool {
    let lower = sql.to_ascii_lowercase();
    let mut words = lower
        .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
        .filter(|word| !word.is_empty());
    let first = words.next().unwrap_or("");
    matches!(first, "select" | "with" | "values" | "table" | "show" | "explain")
        && !words.any(|word| WRITE_WORDS.contains(&word))
        && !lower.contains(';')
}

/// The start of `sql` on one line, for a refusal.
pub(super) fn shown_sql(sql: &str) -> String {
    let words: Vec<_> = sql.split_whitespace().collect();
    words.join(" ").chars().take(60).collect()
}

fn refuse(violation: Violation) -> Result<(), Error> {
    let described = violation.describe();
    let Some((at, kind)) = in_force() else {
        let message = format!("{FENCE_ERROR} {described} is not allowed here, where nothing may go to another system");
        tracing::warn!("{message}");
        return Err(Error::new(message));
    };
    let label = FENCE.with(|stack| {
        let mut stack = stack.borrow_mut();
        let frame = stack.get_mut(at)?;
        frame.violations.push(violation);
        frame.label.clone()
    });
    let label = label.unwrap_or_default();
    let message = match kind {
        Kind::Local => format!("{FENCE_ERROR} {described} is not allowed in local workflow {label}"),
        Kind::Sim => format!("{FENCE_ERROR} {described} is not run in {label}, which writes only to the sim"),
        Kind::Document | Kind::Saving => {
            format!("{FENCE_ERROR} {described} is not allowed in {label}, which may change only its own document")
        }
        _ => format!("{FENCE_ERROR} {described} is not allowed in {label}, which may only read"),
    };
    tracing::warn!("{message}");
    Err(Error::new(message))
}

#[cfg(test)]
#[path = "fence_tests.rs"]
mod tests;
