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

//! `org.moqui.terminal.TerminalServices` (plans/archive/Terminal-Fancy.md §5.7): what the Terminal screen's transitions
//! call to list, open, rename and end the signed-in user's kept sessions. Each works on the caller's own sessions only,
//! whatever calls it; a refusal adds an error and answers a `reasonCode`. The socket (`/termws?session=`) attaches to a
//! session these opened.

use std::collections::BTreeMap;
use std::sync::Arc;

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_core::extension::RustServiceFn;
use moqui_lib::error::Error as LibError;
use moqui_lib::json::from_json;
use moqui_lib::object::{is_empty, to_plain_string, Value};
use serde_json::json;

use super::access::{self, Facts};
use super::registry::Registry;
use super::session::{Account, Kind};
use super::{terminal_number, DEFAULT_MAX, DEFAULT_MAX_PER_USER};

moqui_core::extension::submit! {
    moqui_core::extension::Extension {
        features: &["tui"],
        register_services,
        after_boot: warn_remote,
        before_shutdown: super::registry::before_shutdown,
        ..moqui_core::extension::Extension::EMPTY
    }
}

fn register_services(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    moqui_core::rust_service!(map, get_terminal_options)?;
    moqui_core::rust_service!(map, find_terminal_sessions)?;
    moqui_core::rust_service!(map, open_terminal_session)?;
    moqui_core::rust_service!(map, update_terminal_session)?;
    moqui_core::rust_service!(map, close_terminal_session)?;
    moqui_core::rust_service!(map, confirm_terminal_user)?;
    moqui_core::rust_service!(map, find_all_terminal_sessions)?;
    moqui_core::rust_service!(map, end_terminal_session_of)?;
    #[cfg(feature = "devtools")]
    super::drive::register(map)?;
    #[cfg(feature = "devtools")]
    super::share::register(map)?;
    #[cfg(all(feature = "devtools", unix))]
    super::recording::register(map)?;
    #[cfg(all(feature = "devtools", unix))]
    super::accounts::register(map)?;
    #[cfg(all(feature = "devtools", unix))]
    moqui_core::rust_service!(map, clear_terminal_session)?;
    #[cfg(all(feature = "devtools", unix))]
    moqui_core::rust_service!(map, restart_terminal_session)?;
    Ok(())
}

pub(super) type Out = Result<BTreeMap<String, Value>, LibError>;

/// A server whose command line or host sessions are reachable from other machines says so at start (§8.2).
fn warn_remote(factory: &ExecutionContextFactory) {
    if !factory.conf_flag("terminal", "remote", false) || !moqui_core::devtools::is_dev_instance() {
        return;
    }
    tracing::warn!(
        "terminal remote is on: a user with SSH_SHELL may open the moqui> command line, and one with TERMINAL_HOST a \
         shell as this server's operating system user, from other machines over HTTPS with a recent sign-in \
         (plans/archive/Terminal-Fancy.md §8.2)"
    );
}

/// The refusal that tells nothing about why: a kind this server does not offer here, for this user, from this place.
pub(crate) const NOT_AVAILABLE: &str = "notAvailable";

pub(super) fn factory() -> Result<Arc<ExecutionContextFactory>, LibError> {
    ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
        .ok_or_else(|| LibError::new("a terminal service needs an execution context"))
}

/// The account id of `username` now, read with authorization off. The terminal's rows name a user by this id, never by
/// the username, which an administrator may change and give to another account (plans/archive/Data-Model-Review.md, fault S1).
#[cfg_attr(not(feature = "devtools"), allow(dead_code))]
pub(crate) fn user_id_of(facade: &EntityFacade, username: &str) -> Option<String> {
    if username.is_empty() {
        return None;
    }
    facade
        .find("moqui.security.UserAccount")
        .ok()?
        .eq("username", Value::string(username))
        .disable_authz()
        .one()
        .ok()??
        .get("userId")
        .map(to_plain_string)
        .filter(|id| !id.is_empty())
}

/// The usernames of `user_ids` now, by id, read with authorization off: for a list to show who a row names.
#[cfg_attr(not(feature = "devtools"), allow(dead_code))]
pub(super) fn usernames_of(facade: &EntityFacade, user_ids: &[String]) -> BTreeMap<String, String> {
    let ids: Vec<Value> = user_ids.iter().filter(|id| !id.is_empty()).map(Value::string).collect();
    if ids.is_empty() {
        return BTreeMap::new();
    }
    let rows = facade.find("moqui.security.UserAccount").and_then(|find| {
        find.condition(moqui_core::entity::Condition::is_in("userId", ids))
            .disable_authz()
            .list()
    });
    match rows {
        Ok(rows) => rows
            .values()
            .iter()
            .map(|row| {
                let text = |key: &str| row.get(key).map(to_plain_string).unwrap_or_default();
                (text("userId"), text("username"))
            })
            .collect(),
        Err(err) => {
            tracing::error!(
                "terminal: the usernames of {} accounts were not read: {}",
                user_ids.len(),
                err.message()
            );
            BTreeMap::new()
        }
    }
}

/// The signed-in user's account, or a refusal: what a session is found and opened by. The terminal is not open to an
/// account from outside, whatever kind of session it asks for.
pub(super) fn account() -> Result<Account, Out> {
    let user = own_account()?;
    if moqui_core::user::is_outside_account(&user.id) {
        tracing::info!("terminal refused to {}: the account is one from outside", user.name);
        return Err(refuse(NOT_AVAILABLE, super::NOT_OPEN));
    }
    Ok(user)
}

/// The signed-in user's account, or a refusal, for one from outside too: it may still end what it had open.
fn own_account() -> Result<Account, Out> {
    let name = username()?;
    match moqui_core::user::current_user_id() {
        Ok(Some(id)) if !id.is_empty() => Ok(Account {
            id,
            name,
            scope: moqui_core::user::withhold::floor_scope(),
        }),
        _ => Err(refuse("notSignedIn", "Sign in to use the terminal")),
    }
}

/// The signed-in user's username, or a refusal.
pub(super) fn username() -> Result<String, Out> {
    match moqui_core::user::current_username() {
        Ok(Some(username)) if !username.is_empty() => Ok(username),
        _ => Err(refuse("notSignedIn", "Sign in to use the terminal")),
    }
}

/// An error for the caller and `reasonCode` in the answer.
pub(crate) fn refuse(reason_code: &str, message: &str) -> Out {
    let message = message.to_string();
    ExecutionContext::with_current(|ec| ec.message().add_error(message));
    Ok(BTreeMap::from([("reasonCode".to_string(), Value::string(reason_code))]))
}

/// The answer of a terminal the rules refuse; one that a recent sign-in would open says so in the header a page's request
/// asks by too (`X-Moqui-Reauth`), for the Dev AIDE's Rebuild and Run locally, which open one within their own service.
fn refused(refusal: access::Refusal) -> Out {
    if refusal == access::Refusal::ReauthRequired {
        moqui_core::service::ask_for_sign_in();
    }
    refuse(refusal.code(), refusal.message())
}

pub(super) fn text(parameters: &BTreeMap<String, Value>, key: &str) -> String {
    parameters
        .get(key)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .unwrap_or_default()
}

/// A size from the parameters, within 20 by 10 and 1000 by 500 (plans/archive/Terminal-Fancy2.md §4.7).
fn dimension(parameters: &BTreeMap<String, Value>, key: &str, least: u16, default: u16) -> u16 {
    let most = if key == "cols" { 1000.0 } else { 500.0 };
    // a page's JSON numbers may come as decimals
    text(parameters, key)
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
        .map_or(default, |value| {
            let whole = value.round().clamp(f64::from(least), most);
            u16::try_from(whole as i64).unwrap_or(default)
        })
}

pub(super) fn answer(key: &str, value: &serde_json::Value) -> Out {
    Ok(BTreeMap::from([(key.to_string(), from_json(value))]))
}

/// A permission of the signed-in user; a check that fails is a no.
pub(super) fn permitted(permission: &str) -> bool {
    moqui_core::user::has_permission(permission).unwrap_or(false)
}

/// The host profiles the signed-in user may open: name, title, own (theirs, not the conf's) and agent.
#[cfg(all(feature = "devtools", unix))]
fn host_profiles(factory: &ExecutionContextFactory) -> Vec<serde_json::Value> {
    let own = moqui_core::user::get_preference(super::host::PROFILES_PREFERENCE)
        .ok()
        .flatten();
    super::host::available(&factory.conf_text(), own.as_deref())
        .iter()
        .map(
            |profile| json!({"name": profile.name, "title": profile.title, "own": profile.own, "agent": profile.agent}),
        )
        .collect()
}

#[cfg(not(all(feature = "devtools", unix)))]
fn host_profiles(_factory: &ExecutionContextFactory) -> Vec<serde_json::Value> {
    Vec::new()
}

#[cfg(all(feature = "devtools", unix))]
fn host_outlives(factory: &ExecutionContextFactory) -> bool {
    super::held::Holder::of(factory).in_use()
}

#[cfg(not(all(feature = "devtools", unix)))]
fn host_outlives(_factory: &ExecutionContextFactory) -> bool {
    false
}

/// `get#TerminalOptions`: the kinds this user may open from here, and the limits.
fn get_terminal_options(_parameters: &BTreeMap<String, Value>, _facade: &EntityFacade) -> Out {
    if let Err(refused) = account() {
        return refused;
    }
    let factory = factory()?;
    let registry = Registry::of(&factory);
    let facts = Facts::of_current_request().listing();
    let offered = access::offered(access::Switches::of(&factory), &facts, &permitted);
    let profiles = if offered.contains(&Kind::Host) {
        host_profiles(&factory)
    } else {
        Vec::new()
    };
    let kinds: Vec<&str> = offered.into_iter().map(Kind::as_str).collect();
    let options = json!({
        "kinds": kinds,
        "profiles": profiles,
        "maxSessions": terminal_number(&factory, "max-sessions", DEFAULT_MAX),
        "maxSessionsPerUser": terminal_number(&factory, "max-sessions-per-user", DEFAULT_MAX_PER_USER),
        "detachSeconds": registry.detach.as_secs(),
        // a host session outlives the server while the holder keeps it (§7.5)
        "hostSessionsOutliveServer": host_outlives(&factory),
        // recording what a session shows: offer, always or off (plans/archive/Terminal-Fancy2.md §4.5)
        "recording": recording_mode(&factory),
    });
    answer("options", &options)
}

#[cfg(all(feature = "devtools", unix))]
fn recording_mode(factory: &ExecutionContextFactory) -> &'static str {
    super::recording::mode(factory)
}
#[cfg(not(all(feature = "devtools", unix)))]
fn recording_mode(_factory: &ExecutionContextFactory) -> &'static str {
    "off"
}

/// The host sessions the holder kept from the server before, listed again on the first look after a start (§7.5).
#[cfg(all(feature = "devtools", unix))]
pub(crate) fn adopt_held(factory: &Arc<ExecutionContextFactory>) {
    let holder = super::held::Holder::of(factory);
    if holder.adopted() {
        return;
    }
    let weak = Arc::downgrade(factory);
    if let Err(err) = crate::edge::block_on(async move { holder.adopt(weak).await }) {
        tracing::error!("the terminal holder's sessions were not taken back: {}", err.message());
    }
}

#[cfg(not(all(feature = "devtools", unix)))]
pub(crate) fn adopt_held(_factory: &Arc<ExecutionContextFactory>) {}

/// `find#TerminalSessions`: the user's sessions, oldest first.
fn find_terminal_sessions(_parameters: &BTreeMap<String, Value>, _facade: &EntityFacade) -> Out {
    let user = match account() {
        Ok(user) => user,
        Err(refused) => return refused,
    };
    let factory = factory()?;
    adopt_held(&factory);
    let registry = Registry::of(&factory);
    let mut sessions: Vec<serde_json::Value> = registry
        .list(&user.id)
        .iter()
        .map(|session| session.to_json())
        .collect();
    // and those others shared with this user, with their owner and whether this user may type (§4.4)
    sessions.extend(registry.shared_with(&user.id).iter().map(|session| {
        let mut listed = session.to_json();
        listed["shared"] = serde_json::Value::Bool(true);
        listed["write"] = serde_json::Value::Bool(session.share_of(&user.id) == Some(true));
        listed["shares"] = serde_json::Value::Array(Vec::new());
        listed
    }));
    answer("sessions", &serde_json::Value::Array(sessions))
}

/// `open#TerminalSession`: a new session of `kind` at `cols` by `rows`; answers `sessionId` and the session.
fn open_terminal_session(parameters: &BTreeMap<String, Value>, _facade: &EntityFacade) -> Out {
    let Some(kind) = Kind::parse(&text(parameters, "kind")) else {
        return refuse(NOT_AVAILABLE, "That terminal is not available here");
    };
    if let Some(why) = opening_refusal(kind, &text(parameters, "input"))? {
        return refuse(NOT_AVAILABLE, why);
    }
    let user = match account() {
        Ok(user) => user,
        Err(refused) => return refused,
    };
    let factory = factory()?;
    let registry = Registry::of(&factory);
    let cols = dimension(parameters, "cols", 20, 80);
    let rows = dimension(parameters, "rows", 10, 24);
    let title = text(parameters, "title");
    let facts = Facts::of_current_request();
    let ticket = text(parameters, "ticket");
    let recent =
        |millis: i64| moqui_core::user::recent_auth(millis) || registry.ticket_holds(&ticket, &user.id, millis);
    if let Err(refusal) = access::check(access::Switches::of(&factory), kind, &facts, &permitted, &recent)
        .and_then(|()| access::check_opened(kind, &facts, &recent))
    {
        tracing::info!(
            "terminal {} session refused for {}: {refusal:?}",
            kind.as_str(),
            user.name
        );
        return refused(refusal);
    }
    let opened = match kind {
        Kind::Apps => registry.open_apps(&factory, &user, &title, cols, rows),
        #[cfg(feature = "devtools")]
        Kind::Command => open_command(&factory, &registry, &user, &title, cols, rows, &facts),
        #[cfg(all(feature = "devtools", unix))]
        Kind::Host => {
            let opening = HostOpening {
                profile: &text(parameters, "profileName"),
                directory: &text(parameters, "directory"),
                resume: text(parameters, "resume") == "true",
                title: &title,
                size: (cols, rows),
            };
            match open_host(&factory, &registry, &user, &opening, &facts) {
                Ok(session) => Ok(session),
                Err(HostRefusal::NoProfile) => return refuse(NOT_AVAILABLE, "No such terminal profile"),
                Err(HostRefusal::NoOsAccount) => {
                    return refuse(
                        "noOsAccount",
                        "No operating system account is set up for you on this server",
                    )
                }
                Err(HostRefusal::Refused(reason)) => Err(reason),
            }
        }
        // a thread terminal of an agent conversation (§4.7): an open of a live one answers it
        #[cfg(all(feature = "devtools", unix))]
        Kind::Thread => {
            let ask = match super::thread::ThreadAsk::of(parameters, cols, rows) {
                Ok(ask) => ask,
                Err(why) => return refuse("badThread", &why),
            };
            match super::thread::find_open(&registry, &user.id, &ask) {
                Some(open) => Ok(open),
                None => match super::thread::open(&factory, &registry, &user, &ask, &facts, None, Vec::new()) {
                    Ok(session) => Ok(session),
                    Err((code, why)) if code != "limit" => return refuse(code, &why),
                    Err((_, why)) => Err(why),
                },
            }
        }
        #[allow(unreachable_patterns)]
        _ => return refuse(NOT_AVAILABLE, "That terminal is not available here"),
    };
    match opened {
        Ok(session) => {
            // what a host session's program reads first, as typed (the Dev AIDE's Run locally: `sh <script>`)
            let input = text(parameters, "input");
            if kind == Kind::Host && !input.is_empty() && !session.type_in(input.into_bytes()) {
                tracing::warn!("terminal session {}: its input was not taken", session.id);
            }
            // a command or host session's opening is logged with its audit row
            if kind == Kind::Apps {
                tracing::info!("terminal session {} (apps) opened for {}", session.id, user.name);
            }
            let mut out = BTreeMap::from([("sessionId".to_string(), Value::string(&session.id))]);
            out.insert("session".to_string(), from_json(&session.to_json()));
            Ok(out)
        }
        Err(reason) => refuse("limit", &reason),
    }
}

/// The most of a host session's first input (`input`): a command line, not a program.
pub(crate) const MAX_INPUT: usize = 4096;

/// Why `open#TerminalSession` takes no `input`: over [`MAX_INPUT`] bytes, or a NUL in it.
pub(crate) fn input_refusal(input: &str) -> Option<&'static str> {
    if input.len() > MAX_INPUT {
        Some("A terminal's first input is a command line of at most 4096 bytes")
    } else if input.contains('\0') {
        Some("A terminal's first input has no NUL")
    } else {
        None
    }
}

/// What refuses an opening before anything else is asked: a command line or a program on the host runs for real, so
/// never under an agent's fence or in a sim (the fence's error); an `input` that is not a short command line.
fn opening_refusal(kind: Kind, input: &str) -> Result<Option<&'static str>, LibError> {
    if kind != Kind::Apps {
        moqui_core::entity::fence::check_effect(
            moqui_core::entity::fence::Effect::Process,
            &format!("open#TerminalSession {}", kind.as_str()),
        )
        .map_err(|err| LibError::new(err.to_string()))?;
    }
    Ok(input_refusal(input))
}

/// A command line, with its audit row.
#[cfg(feature = "devtools")]
fn open_command(
    factory: &Arc<ExecutionContextFactory>,
    registry: &Arc<Registry>,
    user: &Account,
    title: &str,
    cols: u16,
    rows: u16,
    facts: &Facts,
) -> Result<Arc<super::session::Session>, String> {
    let id = super::registry::new_id()?;
    let spec = super::registry::CommandSpec {
        id: id.clone(),
        user: user.clone(),
        title: title.to_string(),
        cols,
        rows,
        on_end: Some(super::audit::on_end(Arc::downgrade(factory), id.clone())),
        facts: facts.clone(),
    };
    let session = registry.open_command(factory, spec)?;
    super::audit::record_open(&super::audit::Opened {
        id: &id,
        username: &user.name,
        kind: Kind::Command,
        profile: "",
        command_line: "",
        directory: "",
        facts,
    });
    Ok(session)
}

#[cfg(all(feature = "devtools", unix))]
struct HostOpening<'a> {
    profile: &'a str,
    directory: &'a str,
    resume: bool,
    title: &'a str,
    size: (u16, u16),
}

#[cfg(all(feature = "devtools", unix))]
enum HostRefusal {
    NoProfile,
    /// `terminal@run-as` is `person` and the user has no OS account mapped.
    NoOsAccount,
    Refused(String),
}

/// A program on the server's operating system, with its audit row.
#[cfg(all(feature = "devtools", unix))]
fn open_host(
    factory: &Arc<ExecutionContextFactory>,
    registry: &Arc<Registry>,
    user: &Account,
    opening: &HostOpening<'_>,
    facts: &Facts,
) -> Result<Arc<super::session::Session>, HostRefusal> {
    let name = if opening.profile.is_empty() {
        super::host::SHELL_PROFILE
    } else {
        opening.profile
    };
    let own = moqui_core::user::get_preference(super::host::PROFILES_PREFERENCE)
        .ok()
        .flatten();
    let Some(profile) = super::host::available(&factory.conf_text(), own.as_deref())
        .into_iter()
        .find(|profile| profile.name == name)
    else {
        return Err(HostRefusal::NoProfile);
    };
    // as the user's own OS account, when the conf says so and they have one (plans/archive/Terminal-Fancy2.md §4.6)
    let run_as = super::host::run_as_for(factory, &user.name).map_err(|_| HostRefusal::NoOsAccount)?;
    let id = super::registry::new_id().map_err(HostRefusal::Refused)?;
    let directory = Some(opening.directory).filter(|directory| !directory.is_empty());
    let launch = super::host::Launch::of(
        factory,
        &profile,
        &id,
        &user.name,
        directory,
        opening.resume,
        opening.size,
        run_as,
    );
    let command_line = launch.command_line();
    let directory = launch.directory.to_string_lossy().into_owned();
    let spec = super::registry::HostSpec {
        id: id.clone(),
        user: user.clone(),
        title: opening.title.to_string(),
        profile: profile.clone(),
        launch,
        on_end: Some(super::audit::on_end(Arc::downgrade(factory), id.clone())),
        kind: Kind::Host,
        record: None,
        prelude: Vec::new(),
        thread: None,
    };
    let session = registry.open_host(factory, spec).map_err(HostRefusal::Refused)?;
    super::recording::at_open(factory, &session, profile.record);
    super::audit::record_open(&super::audit::Opened {
        id: &id,
        username: &user.name,
        kind: Kind::Host,
        profile: &profile.name,
        command_line: &command_line,
        directory: &directory,
        facts,
    });
    Ok(session)
}

/// `confirm#TerminalUser`: the signed-in user's password, and the code of their second factor, checked in this request
/// (`reauthenticate#User`'s rules); then a ticket that the opening of a command or host session and its socket take for
/// a recent sign-in. For a client whose requests keep no session (a device key's, §12). `codeNeeded` when the code is
/// still to come.
fn confirm_terminal_user(parameters: &BTreeMap<String, Value>, _facade: &EntityFacade) -> Out {
    let user = match account() {
        Ok(user) => user,
        Err(refused) => return refused,
    };
    let factory = factory()?;
    match moqui_core::user::reauthenticate(&text(parameters, "password"), text(parameters, "code").trim()) {
        Ok(moqui_core::user::CodeLogin::LoggedIn) => match Registry::of(&factory).ticket(&user.id) {
            Ok(ticket) => Ok(BTreeMap::from([("ticket".to_string(), Value::string(ticket))])),
            Err(reason) => refuse("failed", &reason),
        },
        Ok(moqui_core::user::CodeLogin::CodeNeeded { text, .. }) => Ok(BTreeMap::from([
            ("codeNeeded".to_string(), Value::Bool(true)),
            ("codeText".to_string(), Value::string(text)),
        ])),
        Err(err) => refuse("notConfirmed", err.message()),
    }
}

/// The System app, whose authorization the administrator's services ask (its Terminal sessions screen inherits it).
const ADMIN_SCREEN: &str = "component://tools/screen/System.xml";

/// May the caller act on every user's sessions: authorization for `action` on the System app, asked whatever calls
/// the service.
fn may_administer(action: &str) -> bool {
    match moqui_core::user::authorize_own("AT_XML_SCREEN", ADMIN_SCREEN, action) {
        Ok(()) => true,
        Err(err) => {
            tracing::info!(error = %err, "Refused a terminal administration service");
            false
        }
    }
}

/// `find#AllTerminalSessions`: every user's sessions on this server, as find#TerminalSessions lists one's own, with
/// their user. Never what they show.
fn find_all_terminal_sessions(_parameters: &BTreeMap<String, Value>, _facade: &EntityFacade) -> Out {
    if !may_administer("view") {
        return refuse(NOT_AVAILABLE, "Not allowed");
    }
    let factory = factory()?;
    #[cfg(all(feature = "devtools", unix))]
    {
        let holder = super::held::Holder::of(&factory);
        let weak = Arc::downgrade(&factory);
        let _ = crate::edge::block_on(async move { holder.adopt(weak).await });
    }
    let sessions: Vec<serde_json::Value> = Registry::of(&factory)
        .all()
        .iter()
        .map(|session| {
            let mut row = session.to_json();
            row["username"] = serde_json::Value::String(session.username.clone());
            row["held"] = serde_json::Value::Bool(session.held);
            row
        })
        .collect();
    answer("sessions", &serde_json::Value::Array(sessions))
}

/// `end#TerminalSessionOf`: end any user's session, with `reason`; for another user's an audit row (who ended it,
/// whose it was, the reason) as the administration's other actions on an account write one.
fn end_terminal_session_of(parameters: &BTreeMap<String, Value>, _facade: &EntityFacade) -> Out {
    if !may_administer("update") {
        return refuse(NOT_AVAILABLE, "Not allowed");
    }
    let me = match account() {
        Ok(me) => me,
        Err(refused) => return refused,
    };
    let factory = factory()?;
    let id = text(parameters, "sessionId");
    let Some(session) = Registry::of(&factory).find_any(&id) else {
        return refuse("notFound", "No such terminal session");
    };
    let reason = text(parameters, "reason");
    session.end(if reason.is_empty() {
        "ended by an administrator"
    } else {
        "ended by an administrator: see the audit log"
    });
    tracing::info!("terminal session {id} of {} ended by {}", session.username, me.name);
    if !session.is_of(&me.id) {
        let mut audit = BTreeMap::from([
            (
                "changedEntityName".to_string(),
                Value::string("moqui.terminal.TerminalSession"),
            ),
            ("changedFieldName".to_string(), Value::string("endedBy")),
            ("pkPrimaryValue".to_string(), Value::string(&id)),
            ("pkSecondaryValue".to_string(), Value::string(&session.user_id)),
            ("newValueText".to_string(), Value::string("Ended by an administrator")),
            ("changedDate".to_string(), moqui_core::user::now_value()),
        ]);
        if let Ok(Some(user_id)) = moqui_core::user::current_user_id() {
            audit.insert("changedByUserId".to_string(), Value::string(&user_id));
        }
        if let Ok(Some(visit_id)) = moqui_core::user::visit_id() {
            audit.insert("changedInVisitId".to_string(), Value::string(&visit_id));
        }
        if !reason.is_empty() {
            audit.insert("changeReason".to_string(), Value::string(&reason));
        }
        // may_administer checked the operation. Only this server-built audit row needs an internal write.
        let options = moqui_core::service::call::CallOptions {
            disable_authz: true,
            ..Default::default()
        };
        if let Err(err) = moqui_core::service::call::sync_with("create#moqui.entity.EntityAuditLog", &audit, &options) {
            tracing::error!(
                "terminal session {id}: the audit row of its end was not written: {}",
                err.message()
            );
        }
    }
    Ok(BTreeMap::new())
}

/// `update#TerminalSession`: the session's title, the user's own name for it (empty gives it back to the program).
fn update_terminal_session(parameters: &BTreeMap<String, Value>, _facade: &EntityFacade) -> Out {
    let user = match account() {
        Ok(user) => user,
        Err(refused) => return refused,
    };
    let factory = factory()?;
    let Some(session) = Registry::of(&factory).find(&text(parameters, "sessionId"), &user.id) else {
        return refuse("notFound", "No such terminal session");
    };
    if parameters.contains_key("title") {
        session.rename(text(parameters, "title").trim());
    }
    let notify = text(parameters, "notify");
    if !notify.is_empty() {
        session.set_notify(&notify);
    }
    // its recording started or stopped (plans/archive/Terminal-Fancy2.md §4.5)
    #[cfg(all(feature = "devtools", unix))]
    match text(parameters, "record").as_str() {
        "Y" | "true" => {
            if let Err(why) = super::recording::start(&factory, &session, false) {
                return refuse("notRecorded", &why);
            }
        }
        "N" | "false" => {
            if let Err(why) = super::recording::stop(&factory, &session) {
                return refuse("notStopped", &why);
            }
        }
        _ => {}
    }
    answer("session", &session.to_json())
}

/// `close#TerminalSession`: end one of the user's own sessions, an account from outside its own too.
fn close_terminal_session(parameters: &BTreeMap<String, Value>, _facade: &EntityFacade) -> Out {
    let user = match own_account() {
        Ok(user) => user,
        Err(refused) => return refused,
    };
    let factory = factory()?;
    let Some(session) = Registry::of(&factory).find(&text(parameters, "sessionId"), &user.id) else {
        return refuse("notFound", "No such terminal session");
    };
    session.end("the session was ended");
    // a thread terminal closed is not started again, and its history goes (§4.7)
    #[cfg(all(feature = "devtools", unix))]
    if session.kind == Kind::Thread {
        super::thread::forget(&factory, &session);
    }
    Ok(BTreeMap::new())
}

/// `clear#TerminalSession`: empty one of the user's own thread terminals' kept output and history (§4.7); its windows
/// clear theirs.
#[cfg(all(feature = "devtools", unix))]
fn clear_terminal_session(parameters: &BTreeMap<String, Value>, _facade: &EntityFacade) -> Out {
    let user = match account() {
        Ok(user) => user,
        Err(refused) => return refused,
    };
    let factory = factory()?;
    let Some(session) = Registry::of(&factory)
        .find(&text(parameters, "sessionId"), &user.id)
        .filter(|session| session.kind == Kind::Thread)
    else {
        return refuse("notFound", "No such thread terminal");
    };
    if let Err(why) = super::thread::clear(&factory, &session) {
        return refuse("notCleared", &why);
    }
    answer("session", &session.to_json())
}

/// `restart#TerminalSession`: start one of the user's own thread terminals again after its program ended, under the
/// same id, its history first (§4.7); a running one is answered as it is.
#[cfg(all(feature = "devtools", unix))]
fn restart_terminal_session(parameters: &BTreeMap<String, Value>, _facade: &EntityFacade) -> Out {
    let user = match account() {
        Ok(user) => user,
        Err(refused) => return refused,
    };
    let factory = factory()?;
    let registry = Registry::of(&factory);
    let facts = Facts::of_current_request();
    let ticket = text(parameters, "ticket");
    let recent =
        |millis: i64| moqui_core::user::recent_auth(millis) || registry.ticket_holds(&ticket, &user.id, millis);
    if let Err(refusal) = access::check(
        access::Switches::of(&factory),
        Kind::Thread,
        &facts,
        &permitted,
        &recent,
    )
    .and_then(|()| access::check_opened(Kind::Thread, &facts, &recent))
    {
        return refused(refusal);
    }
    match super::thread::restart(&factory, &registry, &user, &text(parameters, "sessionId"), &facts) {
        Ok(session) => {
            let mut out = BTreeMap::from([("sessionId".to_string(), Value::string(&session.id))]);
            out.insert("session".to_string(), from_json(&session.to_json()));
            Ok(out)
        }
        Err((code, why)) => refuse(code, &why),
    }
}

#[cfg(test)]
#[path = "services_tests.rs"]
mod tests;
