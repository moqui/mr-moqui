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

//! Waking an agent of another program for what it watches (docs/ai/MCP.md "Being woken"). Such an agent asks for the changes
//! ([`super::outside`]), which one that is not at work does not do: a Claude Code routine, or an agent behind a webhook. Where an
//! administrator set an address for its connection (`moqui.agent.AgentWakeEndpoint`, one for each), a watch that asked for it
//! (`wake`) has a change posted there: the watch's id and the position before the news, and nothing of the change.
//!
//! - **Through the push outbox** ([`crate::a2a::push`]): the address is checked, an internal one refused, no redirect
//!   followed, and a failure tried again later. One wake of a watch waits at a time.
//! - **Nothing is lost by a wake that fails.** The row's `wakeSeq`, the last change that was covered, moves only once a wake got
//!   through, or may have started a routine's session; [`retry`] finds what is still to be told, of a watch that ended
//!   meanwhile too ([`held_back_of_ended`]).
//! - **At work or not.** Whether a session of the connection is at work or waits is not known for sure, so the wake is sent
//!   all the same, and two sessions may work on one thing.
//! - **Asked again before each try** ([`still_wanted`]): the connection stands and may watch, the watch is on, the endpoint is
//!   on and has the address the wake was made for.
//! - **An end to it**: `wakes-per-hour` and `wakes-per-day` for each endpoint; three failures in a row, or one answer that says
//!   the address or the token is wrong, pause it until an administrator saves it again; and a watch that tells of the
//!   connection's own changes wakes nobody, as what the woken agent does would wake the next.
//!
//! An endpoint is locked before its deliveries, and those before the watch.

use std::collections::BTreeMap;
use std::sync::Arc;

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::llm_hooks::RustServiceFn;
use moqui_core::rust_service;
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::{is_empty, to_plain_string, Value, ValueMap};
use serde_json::json;

use super::keeper::ENDED_UNTOLD_DAYS;
use super::outside::{self, Connection, Position};
use super::{as_watcher, enabled, on_row, Asker, EndReason, Settings, WatchRow, WATCH};
use crate::a2a::push::{self, Owner, Wanted};
use crate::remote_member::Kind;
use crate::run::{in_tx, now_millis, quietly, stamp};
use crate::{flag_of, int_of, millis_of, text_of};

const ENDPOINT: &str = "moqui.agent.AgentWakeEndpoint";
const CONFIG: &str = "moqui.agent.AgentPushConfig";
const DELIVERY: &str = "moqui.agent.AgentPushDelivery";
/// Failures in a row after which an endpoint is paused.
const FAILURES: i64 = 3;
const HOUR: i64 = 3_600_000;
/// The longest address and token, as their fields hold them.
const URL_MAX: usize = 255;
const TOKEN_MAX: usize = 200;

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    rust_service!(map, find_wake_connections)?;
    rust_service!(map, find_wake_endpoint)?;
    rust_service!(map, store_wake_endpoint)?;
    rust_service!(map, delete_wake_endpoint)?;
    Ok(())
}

// ---- which watch wakes, and where ----

/// The connection to wake for the changes of `watch`, when it asked for that and may still have it. One that ran out or was
/// refused wakes once more, for its agent to hear of it; one that was stopped does not.
fn to_wake(watch: &WatchRow) -> Option<Connection> {
    let over = [EndReason::Stopped.as_str(), EndReason::Closed.as_str()];
    if !watch.wake || watch.own || watch.ended.as_deref().is_some_and(|reason| over.contains(&reason)) {
        return None;
    }
    match watch.asker() {
        Asker::Outside(connection) => Some(connection),
        Asker::Run(_) => None,
    }
}

fn is_paused(endpoint: &EntityValue) -> bool {
    endpoint.get("pausedDate").is_some_and(|date| !is_empty(date))
}

/// Whether no agent of another program is woken on this server, whatever its endpoint.
fn turned_off(facade: &EntityFacade) -> bool {
    let settings = Settings::now();
    !enabled(facade) || settings.wakes_per_hour == 0 || settings.wakes_per_day == 0
}

/// The endpoint that wakes the agents of `connection`, as far as that lasts, or why none does, worded for them. What holds
/// for the moment only (a wake that waits, the limits) is no part of it.
///
/// # Errors
///
/// When the endpoint cannot be read.
pub(crate) fn endpoint_of(
    facade: &EntityFacade,
    connection: &Connection,
) -> Result<Result<EntityValue, &'static str>, Error> {
    if turned_off(facade) {
        return Ok(Err("Waking agents of other programs is turned off on this server."));
    }
    let endpoint = quietly(|| {
        facade
            .find(ENDPOINT)?
            .eq("callerId", Value::string(&connection.id))
            .eq("userId", Value::string(&connection.user_id))
            .disable_authz()
            .one()
    })?;
    Ok(match endpoint {
        Some(endpoint) if is_paused(&endpoint) => {
            Err("The wake endpoint of your connection is paused, as it could not be reached. An administrator turns it on again.")
        }
        Some(endpoint) if flag_of(&endpoint, "disabled") != Some(true) => Ok(endpoint),
        _ => Err("No wake endpoint is set for your connection. An administrator sets one."),
    })
}

fn row_of(facade: &EntityFacade, watch_id: &str) -> Result<Option<WatchRow>, Error> {
    let row = quietly(|| {
        facade
            .find(WATCH)?
            .eq("agentWatchId", Value::string(watch_id))
            .disable_authz()
            .one()
    })?;
    Ok(row.as_ref().map(WatchRow::of))
}

/// The endpoint as it is under its lock, in the transaction in place.
fn locked(facade: &EntityFacade, endpoint_id: &str) -> Result<Option<EntityValue>, Error> {
    facade
        .find(ENDPOINT)?
        .eq("wakeEndpointId", Value::string(endpoint_id))
        .for_update(true)
        .disable_authz()
        .one()
}

/// Whether a wake of `watch_id` has to wait: another of it does, or the endpoint had as many as it may have.
fn held_back(facade: &EntityFacade, endpoint_id: &str, watch_id: &str) -> Result<bool, Error> {
    let settings = Settings::now();
    let now = now_millis();
    let sent = facade
        .find(CONFIG)?
        .eq("wakeEndpointId", Value::string(endpoint_id))
        .condition(Condition::greater("createdDate", stamp(now - 24 * HOUR)))
        .select_field("createdDate")
        .disable_authz()
        .list()?;
    let since = |row: &&EntityValue| row.get("createdDate").and_then(millis_of).unwrap_or(now) > now - HOUR;
    let this_hour = sent.values().iter().filter(since).count();
    if sent.values().len() >= settings.wakes_per_day || this_hour >= settings.wakes_per_hour {
        return Ok(true);
    }
    let ids = config_ids(facade, "agentWatchId", watch_id)?;
    Ok(!ids.is_empty()
        && facade
            .find(DELIVERY)?
            .condition(Condition::is_in("pushConfigId", ids))
            .condition(Condition::is_null("deliveredDate"))
            .condition(Condition::is_null("failedDate"))
            .disable_authz()
            .count()?
            > 0)
}

/// The push configs whose `field` is `id`.
fn config_ids(facade: &EntityFacade, field: &str, id: &str) -> Result<Vec<Value>, Error> {
    let configs = facade
        .find(CONFIG)?
        .eq(field, Value::string(id))
        .select_field("pushConfigId")
        .disable_authz()
        .list()?;
    let ids = configs.values().iter().filter_map(|row| text_of(row, "pushConfigId"));
    Ok(ids.map(Value::string).collect())
}

// ---- waking ----

/// Queue a wake for the changes of `watch_id` that none was sent for, where it asked for that and nothing is against it. The push
/// thread sends it. Out: whether one was queued.
///
/// # Errors
///
/// When it cannot be read or queued; it is tried again.
fn wake(factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade, watch_id: &str) -> Result<bool, Error> {
    let Some(watch) = row_of(facade, watch_id)?.filter(|watch| watch.change_seq > watch.wake_seq) else {
        return Ok(false);
    };
    let Some(connection) = to_wake(&watch) else {
        return Ok(false);
    };
    let Ok(endpoint) = endpoint_of(facade, &connection)? else {
        return Ok(false);
    };
    let endpoint_id = text_of(&endpoint, "wakeEndpointId").unwrap_or_default();
    if quietly(|| held_back(facade, &endpoint_id, watch_id))? {
        return Ok(false);
    }
    // the keeper ends the watch of one that may not
    if as_watcher(factory, facade, &watch.asker(), |_| ())?.is_none() {
        return Ok(false);
    }
    let mut paused = None;
    let queued = quietly(|| {
        in_tx(facade, || {
            let Some(mut endpoint) = locked(facade, &endpoint_id)? else {
                return Ok(false);
            };
            if is_paused(&endpoint) || flag_of(&endpoint, "disabled") == Some(true) {
                return Ok(false);
            }
            if held_back(facade, &endpoint_id, watch_id)? {
                return Ok(false);
            }
            // as it is now: a wake that got through meanwhile covered it
            let Some(watch) = on_row(facade, watch_id, |_, present| Ok(present))? else {
                return Ok(false);
            };
            if watch.change_seq <= watch.wake_seq || to_wake(&watch).is_none() {
                return Ok(false);
            }
            let url = text_of(&endpoint, "url").unwrap_or_default();
            let kind = text_of(&endpoint, "kindEnumId").and_then(|kind| Kind::parse(&kind));
            // neither gets better by itself
            let ready = match (kind, push::check_url(factory, &url), endpoint.secret_text("token")) {
                (Some(kind), Ok(()), Ok(token)) => Ok((kind, token)),
                (None, ..) => Err("it has no kind".to_string()),
                (_, Err(error), _) => Err(error.message),
                (_, _, Err(_)) => Err("its token cannot be read: enter it again".to_string()),
            };
            let (kind, token) = match ready {
                Ok(ready) => ready,
                Err(why) => {
                    paused = pause(&mut endpoint, &why, None);
                    endpoint.update(facade)?;
                    return Ok(false);
                }
            };
            let position = Position::at(watch_id, watch.wake_seq).to_string();
            let payload = match kind {
                Kind::Webhook => json!({"watch": watch_id, "position": position}),
                Kind::Routine => json!({"text": format!("Moqui watch {watch_id} changed. Position: {position}")}),
            };
            let owner = Owner::Watch {
                watch_id: watch_id.to_string(),
                endpoint_id: endpoint_id.clone(),
            };
            push::enqueue(
                factory,
                facade,
                &kind.outgoing(&url, token.as_deref(), &payload, &owner),
            )?;
            Ok(true)
        })
    })?;
    if let Some(paused) = paused {
        say_paused(factory, &paused);
    }
    Ok(queued)
}

/// [`wake`], a failure logged.
pub(super) fn wake_logged(factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade, watch_id: &str) {
    if let Err(error) = wake(factory, facade, watch_id) {
        tracing::error!("the agent of watch {watch_id} was not woken for a change, so it is tried again: {error}");
    }
}

/// Wake for what is still to be told: a limit or a pause held it back, or a wake failed. Those that ended too, which the
/// keeper holds no more, the one that changed first before the others.
pub(super) fn retry(factory: &Arc<ExecutionContextFactory>, facade: &EntityFacade) {
    let rows = quietly(|| {
        facade
            .find(WATCH)?
            .eq("wake", Value::string("Y"))
            .condition(Condition::is_not_null("callerId"))
            .order_by("changeDate", false)
            .order_by("agentWatchId", false)
            .disable_authz()
            .list()
    });
    let rows = match rows {
        Ok(rows) => rows,
        Err(error) => {
            tracing::error!("the watches that wake agents outside could not be read: {error}");
            return;
        }
    };
    let waiting = rows.values().iter().map(WatchRow::of);
    for watch in waiting.filter(|watch| watch.change_seq > watch.wake_seq) {
        wake_logged(factory, facade, &watch.watch_id);
    }
}

/// The watches that ended between `oldest` and `before` and whose agents are still to be woken for what came: their
/// connection has an endpoint, which a pause, a limit or an administrator holds back.
///
/// # Errors
///
/// When the watches or the endpoints cannot be read.
pub(super) fn held_back_of_ended(facade: &EntityFacade, oldest: i64, before: i64) -> Result<Vec<Value>, Error> {
    let rows = facade
        .find(WATCH)?
        .eq("wake", Value::string("Y"))
        .condition(Condition::is_not_null("callerId"))
        .condition(Condition::greater_equal("endedDate", stamp(oldest)))
        .condition(Condition::less("endedDate", stamp(before)))
        .disable_authz()
        .list()?;
    let watches = rows.values().iter().map(WatchRow::of);
    let untold: Vec<WatchRow> = watches
        .filter(|watch| watch.change_seq > watch.wake_seq && to_wake(watch).is_some())
        .collect();
    if untold.is_empty() {
        return Ok(Vec::new());
    }
    let endpoints = facade.find(ENDPOINT)?.select_field("callerId").disable_authz().list()?;
    let callers: Vec<String> = endpoints
        .values()
        .iter()
        .filter_map(|row| text_of(row, "callerId"))
        .collect();
    let held = untold
        .iter()
        .filter(|watch| watch.caller.as_ref().is_some_and(|caller| callers.contains(caller)));
    Ok(held.map(|watch| Value::string(&watch.watch_id)).collect())
}

/// Whether a wake of `watch_id` that waits in the outbox may still go to `url`, and then how it is sent and the last change
/// it is of: what is asked before each try.
///
/// # Errors
///
/// When that cannot be read: it is left for its next try.
pub(crate) fn still_wanted(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    watch_id: &str,
    endpoint_id: &str,
    url: &str,
) -> Result<Option<Wanted>, Error> {
    // one that was on its way as the endpoint was changed may have covered it since
    let Some(watch) = row_of(facade, watch_id)?.filter(|watch| watch.change_seq > watch.wake_seq) else {
        return Ok(None);
    };
    let Some(connection) = to_wake(&watch) else {
        return Ok(None);
    };
    let Ok(endpoint) = endpoint_of(facade, &connection)? else {
        return Ok(None);
    };
    let same = |field: &str, value: &str| text_of(&endpoint, field).as_deref() == Some(value);
    if !same("wakeEndpointId", endpoint_id) || !same("url", url) {
        return Ok(None);
    }
    let kind = text_of(&endpoint, "kindEnumId").and_then(|kind| Kind::parse(&kind));
    if as_watcher(factory, facade, &watch.asker(), |_| ())?.is_none() {
        return Ok(None);
    }
    Ok(kind.map(|kind| Wanted {
        kind,
        change_seq: watch.change_seq,
    }))
}

// ---- what came of it ----

/// Whether an answer says that the address or the token is wrong, so that another try is of no use.
pub(crate) fn refuses(status: Option<u16>) -> bool {
    matches!(status, Some(401 | 403 | 404 | 410))
}

/// What came of a try to send a wake.
pub(crate) enum Came<'a> {
    Delivered,
    /// It is tried again.
    Again {
        text: &'a str,
    },
    Failed {
        text: &'a str,
        status: Option<u16>,
        may_have_started: bool,
    },
}

/// An endpoint that was paused, for its user to be told of.
pub(crate) struct Paused {
    user_id: String,
    endpoint_id: String,
    failures: i64,
    status: Option<u16>,
}

/// Pause `endpoint`, whose row is locked and not written here; none when it was.
fn pause(endpoint: &mut EntityValue, why: &str, status: Option<u16>) -> Option<Paused> {
    if is_paused(endpoint) {
        return None;
    }
    endpoint.set("pausedDate", stamp(now_millis()));
    endpoint.set("lastError", Value::string(why));
    Some(Paused {
        user_id: text_of(endpoint, "userId").unwrap_or_default(),
        endpoint_id: text_of(endpoint, "wakeEndpointId").unwrap_or_default(),
        failures: int_of(endpoint, "failureCount").unwrap_or(0),
        status,
    })
}

/// Keep what came of the wake `delivery_id` of a watch at an endpoint, in the transaction that ends it: `change_seq` is the last
/// change it was of. Out: the endpoint, when it was paused with this.
///
/// # Errors
///
/// When the rows cannot be read or written.
pub(crate) fn came_of(
    facade: &EntityFacade,
    (watch_id, endpoint_id): (&str, &str),
    delivery_id: &str,
    change_seq: i64,
    came: Came<'_>,
) -> Result<Option<Paused>, Error> {
    let endpoint = locked(facade, endpoint_id)?;
    let covered = match came {
        Came::Delivered => true,
        Came::Again { .. } => false,
        Came::Failed { may_have_started, .. } => may_have_started,
    };
    if covered {
        on_row(facade, watch_id, |row, present| {
            if present.wake_seq < change_seq {
                row.set("wakeSeq", Value::I64(change_seq));
                row.update(facade)?;
            }
            Ok(())
        })?;
    }
    let Some(mut endpoint) = endpoint else {
        return Ok(None);
    };
    // one that an administrator's change failed while it was on its way says nothing of the endpoint as it is now
    let delivery = facade
        .find(DELIVERY)?
        .eq("agentPushDeliveryId", Value::string(delivery_id))
        .disable_authz()
        .one()?;
    if delivery.is_none_or(|row| row.get("failedDate").is_some_and(|date| !is_empty(date))) {
        return Ok(None);
    }
    let mut paused = None;
    match came {
        Came::Delivered => {
            endpoint.set("failureCount", Value::I64(0));
            endpoint.set("lastError", Value::Null);
            endpoint.set("lastWakeDate", stamp(now_millis()));
        }
        Came::Again { text } => endpoint.set("lastError", Value::string(text)),
        Came::Failed { text, status, .. } => {
            let failures = int_of(&endpoint, "failureCount").unwrap_or(0) + 1;
            endpoint.set("failureCount", Value::I64(failures));
            endpoint.set("lastError", Value::string(text));
            if refuses(status) || failures >= FAILURES {
                paused = pause(&mut endpoint, text, status);
            }
        }
    }
    endpoint.update(facade)?;
    Ok(paused)
}

/// Tell the user, in their agent inbox, that their agent is not woken any more. The address and what went wrong there are
/// the administrator's to see.
pub(crate) fn say_paused(factory: &ExecutionContextFactory, paused: &Paused) {
    tracing::warn!(
        "wake endpoint {} is paused after {} failures",
        paused.endpoint_id,
        paused.failures
    );
    let locale = factory
        .entity()
        .and_then(|facade| crate::constitution::snapshot::user_locale(&facade, &paused.user_id));
    let say = |text: &str, with: &[(&str, &str)]| worded(text, locale.as_deref(), with);
    let failed = match paused.status {
        Some(status) => say(
            "Nothing is sent any more to the address where your agent of another program is woken, as that failed (it answered \
             ${status}).",
            &[("status", &status.to_string())],
        ),
        None => say(
            "Nothing is sent any more to the address where your agent of another program is woken, as that failed.",
            &[],
        ),
    };
    let detail = [
        failed,
        say(
            "An administrator turns it on again (System, LLM and Agents, Triggers, Wake Endpoints).",
            &[],
        ),
        say(
            "What the agent watches is watched on until that runs out, and the agent is woken for what came meanwhile once it is on \
             again, within ${days} days.",
            &[("days", &ENDED_UNTOLD_DAYS.to_string())],
        ),
    ]
    .join(" ");
    let message = json!({"kind": "wake", "wakeEndpointId": paused.endpoint_id, "detail": detail});
    // a user without the agent screens reads this alone
    let title = say(
        "Your agent is not woken for changes any more, as the address it is woken at failed. An administrator can turn that on again.",
        &[],
    );
    quietly(|| crate::trigger::inbox(factory, std::slice::from_ref(&paused.user_id), &title, &message));
}

/// `text` in `locale`, else in the user's own, with its `${name}`s filled in.
fn worded(text: &str, locale: Option<&str>, with: &[(&str, &str)]) -> String {
    let said = match locale {
        Some(locale) => moqui_core::l10n::localize_in(text, locale),
        None => moqui_core::l10n::localize(text),
    };
    let mut said = said.unwrap_or_else(|_| text.to_string());
    for (name, value) in with {
        said = said.replace(&format!("${{{name}}}"), value);
    }
    said
}

// ---- the services of an administrator ----

type Parameters = BTreeMap<String, Value>;
type Out = Result<BTreeMap<String, Value>, Error>;

fn param(parameters: &Parameters, key: &str) -> Option<String> {
    let value = parameters.get(key).filter(|value| !is_empty(value))?;
    Some(to_plain_string(value).trim().to_string()).filter(|text| !text.is_empty())
}

/// Refuse in the administrator's language.
fn refuse(text: &str) -> Out {
    refuse_with(text, &[])
}

fn refuse_with(text: &str, with: &[(&str, &str)]) -> Out {
    let text = worded(text, None, with);
    ExecutionContext::with_current(|ctx| ctx.message().add_error(text));
    Ok(BTreeMap::new())
}

/// Whether the caller administers agents; the refusal is said.
fn administers() -> bool {
    let may = moqui_core::user::has_permission("AgentAdmin").unwrap_or(false);
    if !may {
        let _ = refuse("this needs the AgentAdmin permission");
    }
    may
}

/// A connection as an administrator chooses it: by a name of its own, as its id may hold the hash of a key.
fn name_of(connection_id: &str) -> String {
    moqui_lib::sigv4::sha256_hex(connection_id.as_bytes())[..16].to_string()
}

/// A connection of a user that has not ended.
struct Linked {
    id: String,
    /// `grant`, `key` or `password`.
    by: &'static str,
    /// What the user or the client called it.
    label: String,
    from: Option<Value>,
}

impl Linked {
    fn fields(&self) -> ValueMap {
        ValueMap::from_iter([
            ("connection".to_string(), Value::string(name_of(&self.id))),
            ("connectedBy".to_string(), Value::string(self.by)),
            ("connectionLabel".to_string(), Value::string(&self.label)),
            ("connectedDate".to_string(), self.from.clone().unwrap_or(Value::Null)),
        ])
    }
}

/// How `user_id` is connected, as far as a watch can belong to it ([`outside::origin`]): the live OAuth grants, the account's
/// login keys that have not ended and the app passwords for AI, the newest first of each.
fn connections_of(facade: &EntityFacade, user_id: &str) -> Result<Vec<Linked>, Error> {
    let now = now_millis();
    let mut found = Vec::new();
    for (grant_id, label, from) in crate::mcp::oauth::live_grants(facade, user_id)? {
        found.push(Linked {
            id: outside::id_of_grant(&grant_id),
            by: "grant",
            label,
            from,
        });
    }
    let keys = facade
        .find("moqui.security.UserLoginKey")?
        .eq("userId", Value::string(user_id))
        .eq("scope", Value::string("account"))
        .order_by("fromDate", true)
        .disable_authz()
        .list()?;
    for row in keys.values() {
        let ended = row.get("thruDate").and_then(millis_of).is_some_and(|end| end <= now);
        let said = text_of(row, "description");
        let renewed = said
            .as_deref()
            .is_some_and(|text| text.starts_with(moqui_core::user::RENEWED_MARK));
        if ended || renewed {
            continue;
        }
        let hash = text_of(row, "loginKey").unwrap_or_default();
        found.push(Linked {
            id: outside::id_of(&crate::gateway::Credential::LoginKey(hash)),
            by: "key",
            label: text_of(row, "deviceName").or(said).unwrap_or_default(),
            from: row.get("fromDate").cloned(),
        });
    }
    let passwords = facade
        .find("moqui.security.UserAppPassword")?
        .eq("userId", Value::string(user_id))
        .eq("scope", Value::string("ai"))
        .condition(Condition::is_null("revokedDate"))
        .order_by("createdDate", true)
        .disable_authz()
        .list()?;
    for row in passwords.values() {
        let id = text_of(row, "appPasswordId").unwrap_or_default();
        found.push(Linked {
            id: outside::id_of(&crate::gateway::Credential::AppPassword(id)),
            by: "password",
            label: text_of(row, "name").unwrap_or_default(),
            from: row.get("createdDate").cloned(),
        });
    }
    Ok(found)
}

/// Whether the agents of a connection may watch now. In a context of its own, as an account may be bound to addresses and the
/// administrator's is none of its.
fn may_watch(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    user_id: &str,
    connection_id: &str,
) -> Result<bool, Error> {
    let context = factory.new_context();
    let _entered = context.enter();
    let asker = Asker::Outside(Connection {
        user_id: user_id.to_string(),
        id: connection_id.to_string(),
        scope: None,
    });
    Ok(as_watcher(factory, facade, &asker, |_| ())?.is_some())
}

/// `find#WakeConnections` (AgentAdmin): how the user is connected to the MCP server, for an endpoint to be set. A connection
/// that has one is left out.
fn find_wake_connections(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !administers() {
        return Ok(BTreeMap::new());
    }
    let user_id = param(parameters, "userId").unwrap_or_default();
    let rows = quietly(|| -> Result<Vec<Value>, Error> {
        let taken = facade
            .find(ENDPOINT)?
            .eq("userId", Value::string(&user_id))
            .select_field("callerId")
            .disable_authz()
            .list()?;
        let taken: Vec<String> = taken
            .values()
            .iter()
            .filter_map(|row| text_of(row, "callerId"))
            .collect();
        let free = connections_of(facade, &user_id)?.into_iter();
        let free = free.filter(|linked| !taken.contains(&linked.id));
        Ok(free.map(|linked| Value::Map(linked.fields())).collect())
    })?;
    Ok(BTreeMap::from([("connectionList".to_string(), Value::List(rows))]))
}

/// The state of the endpoint `row`, of a connection that is there no more when `linked` is false.
fn state_of(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    row: &EntityValue,
    linked: bool,
) -> Result<&'static str, Error> {
    let of = |field: &str| text_of(row, field).unwrap_or_default();
    Ok(if !linked {
        "ended"
    } else if flag_of(row, "disabled") == Some(true) {
        "disabled"
    } else if !may_watch(factory, facade, &of("userId"), &of("callerId"))? {
        "refused"
    } else if is_paused(row) {
        "paused"
    } else if turned_off(facade) {
        "off"
    } else {
        "on"
    })
}

/// `find#AgentWakeEndpoint` (AgentAdmin): the endpoints with the state of each, without the token or what the connection signs in
/// with. One whose connection cannot be read is `unknown`, and can be changed or deleted as the others.
fn find_wake_endpoint(_parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !administers() {
        return Ok(BTreeMap::new());
    }
    let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) else {
        return Ok(BTreeMap::new());
    };
    let rows = quietly(|| {
        facade
            .find(ENDPOINT)?
            .order_by("userId", false)
            .order_by("wakeEndpointId", false)
            .disable_authz()
            .list()
    })?;
    // none for a user whose connections could not be read
    let mut known: BTreeMap<String, Option<Vec<Linked>>> = BTreeMap::new();
    let mut found = Vec::new();
    for row in rows.values() {
        let user_id = text_of(row, "userId").unwrap_or_default();
        let caller = text_of(row, "callerId").unwrap_or_default();
        let endpoint_id = text_of(row, "wakeEndpointId").unwrap_or_default();
        let unread = |error: &Error| {
            tracing::error!("the connection of wake endpoint {endpoint_id} could not be read: {error}");
        };
        if !known.contains_key(&user_id) {
            let all = quietly(|| connections_of(facade, &user_id));
            known.insert(user_id.clone(), all.inspect_err(unread).ok());
        }
        let all = known.get(&user_id).and_then(Option::as_ref);
        let linked = all.and_then(|all| all.iter().find(|linked| linked.id == caller));
        let state = match all {
            None => "unknown",
            Some(_) => quietly(|| state_of(&factory, facade, row, linked.is_some()))
                .inspect_err(unread)
                .unwrap_or("unknown"),
        };
        let mut fields = linked.map(Linked::fields).unwrap_or_default();
        for name in [
            "wakeEndpointId",
            "userId",
            "kindEnumId",
            "url",
            "disabled",
            "pausedDate",
            "failureCount",
            "lastError",
            "lastWakeDate",
        ] {
            fields.insert(name.to_string(), row.get(name).cloned().unwrap_or(Value::Null));
        }
        // one that cannot be read is set, and to be entered again
        let token = row.secret_text("token").map_or(true, |token| token.is_some());
        fields.insert("tokenSet".to_string(), Value::Bool(token));
        fields.insert("state".to_string(), Value::string(state));
        found.push(Value::Map(fields));
    }
    Ok(BTreeMap::from([("endpointList".to_string(), Value::List(found))]))
}

/// `store#AgentWakeEndpoint` (AgentAdmin): set where the agents of a connection are woken, or change that. A new one is of
/// `userId` and `connection` ([`find_wake_connections`]), which stay as they are; a field left out keeps its value. The address is
/// checked as a push URL is; the token is set only when given, never returned, and cleared by another address that comes without
/// one (`tokenCleared`). Saving ends a pause. What waited for the endpoint as it was is failed, and sent again as it is now.
fn store_wake_endpoint(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !administers() {
        return Ok(BTreeMap::new());
    }
    let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) else {
        return Ok(BTreeMap::new());
    };
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let given = |name: &str| param(parameters, name);
    let existing = match given("wakeEndpointId") {
        None => None,
        Some(id) => match locked(facade, &id)? {
            None => return refuse_with("there is no wake endpoint ${id}", &[("id", &id)]),
            row => row,
        },
    };
    let (user_id, caller) = match &existing {
        Some(row) => {
            let of = |field: &str| text_of(row, field).unwrap_or_default();
            let (user_id, caller) = (of("userId"), of("callerId"));
            let other = |name: &str, kept: &str| given(name).is_some_and(|given| given != kept);
            if other("userId", &user_id) || other("connection", &name_of(&caller)) {
                return refuse("the connection of a wake endpoint does not change: delete it and set another");
            }
            (user_id, caller)
        }
        None => {
            let (Some(user_id), Some(connection)) = (given("userId"), given("connection")) else {
                return refuse("userId and connection are required");
            };
            let mut all = connections_of(facade, &user_id)?.into_iter();
            let Some(linked) = all.find(|linked| name_of(&linked.id) == connection) else {
                return refuse("the user has no such connection, or it has ended");
            };
            let taken = facade
                .find(ENDPOINT)?
                .eq("callerId", Value::string(&linked.id))
                .count()?;
            if taken > 0 {
                return refuse("the connection has a wake endpoint: change that one");
            }
            (user_id, linked.id)
        }
    };
    let mut row = match &existing {
        Some(row) => row.clone(),
        None => {
            let mut row = facade.make_value(ENDPOINT)?;
            row.set_sequenced_id_primary(facade)?;
            row.set("userId", Value::string(&user_id));
            row.set("callerId", Value::string(&caller));
            row
        }
    };
    for field in ["kindEnumId", "url", "disabled"] {
        if parameters.contains_key(field) {
            row.set(field, given(field).map_or(Value::Null, Value::string));
        }
    }
    if text_of(&row, "kindEnumId").as_deref().and_then(Kind::parse).is_none() {
        return refuse("kindEnumId is ArekWebhook or ArekRoutine");
    }
    let Some(url) = text_of(&row, "url") else {
        return refuse("url is required");
    };
    if url.len() > URL_MAX {
        return refuse_with("url is longer than ${max} characters", &[("max", &URL_MAX.to_string())]);
    }
    if let Err(error) = push::check_url(&factory, &url) {
        return refuse_with("url: ${why}", &[("why", &worded(&error.message, None, &[]))]);
    }
    let disabled = text_of(&row, "disabled").unwrap_or_else(|| "N".to_string());
    if disabled != "Y" && disabled != "N" {
        return refuse("disabled is Y or N");
    }
    row.set("disabled", Value::string(&disabled));
    let token = given("token");
    if token
        .as_ref()
        .is_some_and(|token| token.len() > TOKEN_MAX || !token.bytes().all(|byte| byte.is_ascii_graphic()))
    {
        return refuse_with(
            "the token is at most ${max} letters, digits and signs, with no space",
            &[("max", &TOKEN_MAX.to_string())],
        );
    }
    if disabled == "N" && !may_watch(&factory, facade, &user_id, &caller)? {
        return refuse(
            "the agents of this connection may not watch now: it has ended, its user lacks AgentUse or McpServerUse or is a remote \
             chat member, or watching is turned off for the MCP agent",
        );
    }
    let stored = |field: &str| existing.as_ref().and_then(|row| text_of(row, field));
    let moved = existing.is_some() && stored("url").as_deref() != Some(url.as_str());
    let mut cleared = false;
    match &token {
        Some(token) => row.set("token", Value::string(token)),
        None if moved && stored("token").is_some() => {
            row.set("token", Value::Null);
            cleared = true;
        }
        None => {}
    }
    row.set("pausedDate", Value::Null);
    row.set("failureCount", Value::I64(0));
    row.set("lastError", Value::Null);
    let endpoint_id = text_of(&row, "wakeEndpointId").unwrap_or_default();
    if existing.is_none() {
        row.create(facade)?;
    } else {
        // a wake holds the address and the token it was made with
        let other = ["kindEnumId", "url", "disabled"]
            .iter()
            .any(|field| stored(field) != text_of(&row, field));
        row.update(facade)?;
        if other || cleared || (token.is_some() && stored("token") != token) {
            push::fail_waiting(
                facade,
                config_ids(facade, "wakeEndpointId", &endpoint_id)?,
                "the wake endpoint was changed",
            )?;
        }
    }
    Ok(BTreeMap::from([
        ("wakeEndpointId".to_string(), Value::string(endpoint_id)),
        ("tokenCleared".to_string(), Value::Bool(cleared)),
    ]))
}

/// `delete#AgentWakeEndpoint` (AgentAdmin): the agents of its connection are not woken any more, and what waits is not sent.
fn delete_wake_endpoint(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !administers() {
        return Ok(BTreeMap::new());
    }
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let endpoint_id = param(parameters, "wakeEndpointId").unwrap_or_default();
    let Some(row) = locked(facade, &endpoint_id)? else {
        return refuse_with("there is no wake endpoint ${id}", &[("id", &endpoint_id)]);
    };
    let waiting = config_ids(facade, "wakeEndpointId", &endpoint_id)?;
    push::fail_waiting(facade, waiting, "the wake endpoint was deleted")?;
    row.delete(facade)?;
    Ok(BTreeMap::new())
}
