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

//! Assist in calls (plans/archive/Machine-Learning.md §2.8, docs/ai/Assist.md "Assist in calls"): a director's spoken
//! request to their own assistant, run and answered aloud.
//!
//! - **Hearing.** While Assist listens in a call (`start#CallAssist`), the media node's captions join each leg's
//!   captions up to a pause and hand what the leg said to `hear#CallAssist` ([`hear_call_assist`]). It is a request
//!   when the leg's person directs Assist in the call ([`directs`]) and it begins with the name of that person's own
//!   assistant ([`crate::name::wake_name`], [`crate::name::addressed`]); anything else is ignored. The name alone is
//!   answered "Yes?", and that leg's next words within [`NAME_WAIT`] are the request. Only an answered leg of a person
//!   is heard (never an agent's leg), and as the edge link's user only a leg held on that edge node. The name alone is
//!   kept as a `CallAssistNamed` row (the leg and when its window ends by the database's clock, [`named_open`],
//!   [`named_take`]), so a node that takes the call's hearing over still has it.
//! - **One node hears a call** ([`route`]). The media node's captions call `hear#CallAssist` for a call one at a time
//!   and in order: on the media node itself, or on an edge node through its link to a member of the local cluster,
//!   which the edge node picks by the call (so one member, until the members change). The member that hears the call
//!   is kept on its captions (`CallCaptions.assistNodeId`, taken by the first hearing, cleared with Assist): one that
//!   another member of the cluster is given is sent there (the `call-assist` topic, [`receive`]), so the "Yes?" turns
//!   and the speaking order ([`Floor`], in that node's memory) are one node's; when that member is not live the one
//!   that heard it takes the call over.
//! - **Directors** (D39). With a live presenter in the call, the presenter's: the call's hosts and the directors a
//!   host named (`AgentPresenterDirector`). Without one: the call's hosts, and the members a host switched on in the
//!   people list (`CallParticipant.assistDirector`); a guest never, nor anyone not signed in, nor an agent.
//! - **Audience** (decided 2026-12-09). The answer is said to everyone in the call, guests, phone parties and link
//!   joiners too: the director chose to ask in front of them, as if they read the answer out themselves, and the
//!   captions' notice tells every leg that Assist listens. The chat post is another audience: in a room with members
//!   from outside the organization the answer is said but not posted (the run's conversation is the director's own,
//!   not tied to the room, so its answer and cards stay in their Assist).
//! - **The run** is the director's own Assist, as a chat mention is ([`crate::chat`]): the agent `assist` as the
//!   director, on the chat surface, in their conversation in the call's room, so their permissions, their quota, the
//!   Constitution and their tools' approvals hold, and an approval or a question is a card in the call's chat on their
//!   screen, never asked by voice. The answer is posted in the call's chat as the chat surface posts it.
//! - **Speaking.** The run's text is followed as it streams ([`crate::run::stream::replay_then_follow`]) and said on
//!   the call's Assist leg (`send#AgentLeg` `say`) a sentence or two at a time, plain (no Markdown), as it comes;
//!   the agent leg's worker hears only for barge-in (`hear` `barge`), and the captions show what it says. One run speaks
//!   on an agent leg at a time ([`Floor`]): a second director's answer waits until the first is said, or until the
//!   first waits on its director (an approval, a question). "Yes?" to the name alone goes through the same order
//!   ([`Floor::reply`]): said next when no answer is in the middle of being said, else skipped, never between an
//!   answer's sentences (the window opens all the same).
//! - **Talking** (`CallCaptions.assistLive`, which a host picks): the name opens a live conversation with the director's leg
//!   instead, and what they ask in it comes here with `askKind` ([`crate::call_live`]).

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::llm_hooks::RustServiceFn;
use moqui_core::rust_service;
use moqui_lib::error::Error;
use moqui_lib::object::{is_empty, to_plain_string, Value};
use moqui_lib::sync::{lock, wait_timeout};
use serde_json::{json, Value as Json};

use crate::prompt::Surface;
use crate::run::stream::{Flow, Reader};
use crate::run::{self, quietly};
use crate::{chat, name, text_of};

/// The service that sends the call's Assist leg a message.
const SEND_AGENT: &str = "org.moqui.call.CallAgentServices.send#AgentLeg";
/// How long after the name alone the same leg's next words are the request.
pub const NAME_WAIT: Duration = Duration::from_secs(10);
/// The longest a run's answer is followed for speaking: past it (an approval left waiting) the rest is in the chat only.
const SPEAK_FOR: Duration = Duration::from_secs(600);
/// A sentence is said when it ends; text with no end is said at a space once it is this long.
const LONGEST_UNENDED: usize = 300;

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    rust_service!(map, hear_call_assist)?;
    Ok(())
}

type Parameters = BTreeMap<String, Value>;
type Out = Result<BTreeMap<String, Value>, Error>;

fn param(parameters: &Parameters, key: &str) -> String {
    parameters
        .get(key)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn text(row: &EntityValue, field: &str) -> String {
    text_of(row, field).unwrap_or_default()
}

fn one(facade: &EntityFacade, entity: &str, field: &str, id: &str) -> Result<Option<EntityValue>, Error> {
    if id.is_empty() {
        return Ok(None);
    }
    facade.find(entity)?.eq(field, Value::string(id)).disable_authz().one()
}

/// What `hear#CallAssist` made of what a leg said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Heard {
    /// Not a request: why (`notListening`, `notDirector`, `notAddressed`, `notAllowed`).
    Ignored(&'static str),
    /// The director's name for their assistant alone: answered "Yes?".
    Name(Request),
    /// A request.
    Request(Request),
}

/// A director's request in a call.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Request {
    pub call: String,
    /// The director's leg.
    pub leg: String,
    pub user: String,
    /// The call's chat room.
    pub room: String,
    /// The call's Assist leg.
    pub agent_leg: String,
    /// What they asked, after the name.
    pub text: String,
    /// The name they called their assistant by.
    pub name: String,
    /// Assist talks in the call ([`crate::call_live`]).
    pub live: bool,
}

/// What is said when an approval or a question waits on the director's screen.
pub(crate) const ON_SCREEN: &str = "I have put it on your screen for you to decide.";
/// What is said when a picture of the shared screen is asked for.
pub(crate) const LOOKING: &str = "I am looking at the shared screen.";

/// The entity of the "Yes?" windows: a leg that said the name alone, and when its window ends.
const NAMED: &str = "moqui.call.CallAssistNamed";
/// The call's captions: whether Assist listens, and the node that hears the call.
const CAPTIONS: &str = "moqui.call.CallCaptions";
/// What "Yes?" says.
const NAME_REPLY: &str = "Yes?";

/// The name alone was heard on `leg` of `call` at `now` (milliseconds, the database's clock): its window opens, until
/// [`NAME_WAIT`] later, kept as a row; the call's other windows already past are deleted. A delete that fails is logged
/// and the rest go on (a past window counts for nothing); only this leg's window not written is an error.
fn named_open(facade: &EntityFacade, call: &str, leg: &str, now: i64) -> Result<(), Error> {
    let rows = facade
        .find(NAMED)?
        .eq("callSessionId", Value::string(call))
        .disable_authz()
        .list()?;
    let until = now + i64::try_from(NAME_WAIT.as_millis()).unwrap_or(i64::MAX);
    for row in rows.values() {
        if text(row, "callLegId") == leg {
            // this leg's window again: moved on, not deleted and made again
            let mut row = row.clone();
            row.set("untilDate", run::stamp(until));
            return row.update(facade);
        }
        let ended = row
            .get("untilDate")
            .and_then(crate::millis_of)
            .is_none_or(|until| until <= now);
        if ended {
            if let Err(error) = facade.delete_value_counted(row) {
                tracing::warn!(
                    "Assist in call {call}: the past window of leg {} was not deleted: {error}",
                    text(row, "callLegId")
                );
            }
        }
    }
    let mut row = facade.make_value(NAMED)?;
    row.set("callSessionId", Value::string(call));
    row.set("callLegId", Value::string(leg));
    row.set("untilDate", run::stamp(until));
    row.create(facade)
}

/// Takes `leg`'s window (its row is deleted): whether it was open at `now` (milliseconds, the database's clock). Never
/// an error: a window that cannot be read or deleted is logged and counts as none, and so does one another hearing
/// deleted first (only the one whose delete removed the row has it).
fn named_take(facade: &EntityFacade, call: &str, leg: &str, now: i64) -> bool {
    let found = facade.find(NAMED).and_then(|find| {
        find.eq("callSessionId", Value::string(call))
            .eq("callLegId", Value::string(leg))
            .disable_authz()
            .one()
    });
    match found {
        Ok(Some(row)) => take_row(facade, &row, now),
        Ok(None) => false,
        Err(error) => {
            tracing::warn!("Assist in call {call}: the window of leg {leg} was not read, so there is none: {error}");
            false
        }
    }
}

/// Takes a window read before ([`named_take`]): open at `now` and deleted by this delete.
fn take_row(facade: &EntityFacade, row: &EntityValue, now: i64) -> bool {
    let open = row
        .get("untilDate")
        .and_then(crate::millis_of)
        .is_some_and(|until| until > now);
    match facade.delete_value_counted(row) {
        Ok(deleted) => open && deleted > 0,
        Err(error) => {
            tracing::warn!(
                "Assist in call {}: the window of leg {} was not deleted, so there is none: {error}",
                text(row, "callSessionId"),
                text(row, "callLegId")
            );
            false
        }
    }
}

/// Where what a leg of `call` said is heard ([`route`]): `None` here, else the member of this cluster that hears the
/// call. Here when this node is in no cluster, or Assist does not listen in the call.
///
/// # Errors
///
/// The rows cannot be read, or the edge link's user asks of a call whose media is not on its edge node.
fn hearing_node(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    call: &str,
    leg: &str,
) -> Result<Option<String>, Error> {
    let Some(own) = moqui_core::cluster::instance_id(factory) else {
        return Ok(None);
    };
    // the edge link's delegate may send nothing on of a call not on its edge node
    if is_edge_user()? {
        let leg_row = one(facade, "moqui.call.CallLeg", "callLegId", leg)?;
        let session = one(facade, "moqui.call.CallSession", "callSessionId", call)?;
        if let (Some(leg_row), Some(session)) = (leg_row, session) {
            edge_check(facade, &leg_row, &session)?;
        }
    }
    route(facade, call, &own, |node| {
        moqui_core::cluster::is_live_member(factory, facade, node).unwrap_or_else(|error| {
            tracing::warn!("Assist in call {call}: whether member {node} is live was not read: {error}");
            false
        })
    })
}

/// The member that hears `call` while Assist listens, as `own` (this member) finds it: `None` when it is this one, or
/// no one is yet (this one takes it), or the one named is not `live` (this one takes it over); else that member, to
/// send what was said to. Two members that take a call at once: the last one written keeps it, and the other sends on
/// from its next hearing.
///
/// # Errors
///
/// The call's captions cannot be read or written.
pub(crate) fn route(
    facade: &EntityFacade,
    call: &str,
    own: &str,
    live: impl Fn(&str) -> bool,
) -> Result<Option<String>, Error> {
    let Some(mut row) = one(facade, CAPTIONS, "callSessionId", call)? else {
        return Ok(None);
    };
    if text(&row, "assistOn") != "Y" {
        return Ok(None);
    }
    let node = text(&row, "assistNodeId");
    if node == own {
        return Ok(None);
    }
    if !node.is_empty() && live(&node) {
        return Ok(Some(node));
    }
    if !node.is_empty() {
        tracing::info!("Assist in call {call}: member {node}, which heard it, is not live, so {own} hears it now");
    }
    row.set("assistNodeId", Value::string(own));
    row.update(facade)?;
    Ok(None)
}

/// The message that sends what `leg` of `call` said to member `node`, the one that hears the call.
pub(crate) fn forward_body(node: &str, call: &str, leg: &str, said: &str, kind: &str) -> Json {
    json!({"target": node, "callSessionId": call, "callLegId": leg, "text": said, "askKind": kind})
}

/// Sends what `leg` of `call` said to member `node` (the `call-assist` topic): whether it went.
fn forward(facade: &EntityFacade, node: &str, call: &str, leg: &str, said: &str, kind: &str) -> bool {
    let sent = moqui_core::cluster::prepare_message(forward_body(node, call, leg, said, kind))
        .and_then(|message| moqui_core::cluster::send_to(facade, node, moqui_core::notify::CALL_ASSIST, &message));
    match sent {
        Ok(()) => true,
        Err(error) => {
            tracing::warn!("Assist in call {call}: what leg {leg} said was not sent to member {node}, so it is heard here: {error}");
            false
        }
    }
}

/// Listens on the `call-assist` topic for what legs said of the calls this member hears ([`receive`]), as long as the
/// factory lives; the host's start of the agent runtime calls it.
pub(crate) fn listen(factory: &Arc<ExecutionContextFactory>) {
    struct Listening {
        _subscription: Option<moqui_core::notify::Subscription>,
    }
    let weak = Arc::downgrade(factory);
    let listener: moqui_core::notify::Listener = Arc::new(move |message| {
        let Some(factory) = weak.upgrade() else { return };
        if moqui_core::cluster::for_this_member(&factory, message) {
            receive(&factory, &message.body);
        }
    });
    match moqui_core::notify::subscribe(moqui_core::notify::CALL_ASSIST, listener) {
        Ok(subscription) => {
            factory.extension(move |_| Listening {
                _subscription: Some(subscription),
            });
        }
        Err(error) => tracing::warn!("Assist in calls: what other members send on to hear is not heard: {error}"),
    }
}

/// What another member sent on ([`forward_body`]): heard here as `hear#CallAssist` hears it (a forwarded hearing, not
/// sent on again), in the order it came, on the thread that took it. Failure tolerant: logged.
pub(crate) fn receive(factory: &Arc<ExecutionContextFactory>, body: &Json) {
    let field = |name: &str| body[name].as_str().unwrap_or_default().to_string();
    let (call, leg) = (field("callSessionId"), field("callLegId"));
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let Some(facade) = factory.entity() else { return };
    let parameters = BTreeMap::from([
        ("callSessionId".to_string(), Value::string(&call)),
        ("callLegId".to_string(), Value::string(&leg)),
        ("text".to_string(), Value::string(field("text"))),
        ("askKind".to_string(), Value::string(field("askKind"))),
        ("forwarded".to_string(), Value::Bool(true)),
    ]);
    let mark = context.message().error_mark();
    let heard = hear_call_assist(&parameters, &facade);
    let errors = context.message().take_errors_since(mark);
    match heard {
        Err(error) => {
            tracing::warn!("Assist in call {call}: what leg {leg} said, sent on to be heard here, was not: {error}")
        }
        Ok(_) if !errors.is_empty() => tracing::warn!(
            "Assist in call {call}: what leg {leg} said, sent on to be heard here, was not: {}",
            errors.join("; ")
        ),
        Ok(_) => {}
    }
}

/// Whether the current user is the edge link's delegate.
fn is_edge_user() -> Result<bool, Error> {
    Ok(moqui_core::user::current_username()?.as_deref() == Some(moqui_core::edge::delegate::EDGE_USERNAME))
}

/// The edge link's delegate hears only a leg held on its edge node: the leg's own media node, else the call's (as
/// store#CallTranscript); what an edge node may still say of such a leg is in Attack-Surface-Cluster-Edge.md.
fn edge_check(facade: &EntityFacade, leg_row: &EntityValue, session: &EntityValue) -> Result<(), Error> {
    let node = Some(text(leg_row, "mediaNodeId"))
        .filter(|node| !node.is_empty())
        .unwrap_or_else(|| text(session, "mediaNodeId"));
    let linked = one(facade, "moqui.call.CallMediaNode", "instanceId", &node)?
        .is_some_and(|row| text(&row, "edgeLinked") == "Y");
    if linked {
        Ok(())
    } else {
        Err(Error::new("The edge node hears only calls whose media is on it"))
    }
}

/// `hear#CallAssist`: what a leg of a call said, its captions joined up to a pause (the media node's captions, while
/// Assist listens). A director's request to their own assistant by its name starts their Assist's run, which is said
/// on the call's Assist leg and posted in its chat. Where Assist talks in the call it opens a live conversation with them
/// instead, and `askKind` (`task`, `interrupt` or `cancel`) is what the leg asked in it, with no name. Out: `heard`
/// (`request`, `name`, `talk`, `stop` or `ignored`), `reasonCode` when ignored, and the run's `runId`.
pub(crate) fn hear_call_assist(parameters: &Parameters, facade: &EntityFacade) -> Out {
    let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) else {
        return Ok(BTreeMap::new());
    };
    let call = param(parameters, "callSessionId");
    let leg = param(parameters, "callLegId");
    let said = param(parameters, "text");
    let kind = param(parameters, "askKind");
    // one node hears the call (the module's notes): what another member hears is sent there, unless it was sent here
    let forwarded = param(parameters, "forwarded") == "true";
    if !forwarded {
        if let Some(node) = quietly(|| hearing_node(&factory, facade, &call, &leg))? {
            if forward(facade, &node, &call, &leg, &said, &kind) {
                return Ok(BTreeMap::from([("heard".to_string(), Value::string("forwarded"))]));
            }
        }
    }
    // the window's time by the database's clock, so a node whose clock is off reads it as the one that wrote it
    let now = moqui_core::cluster::db_now(facade);
    let heard = if kind.is_empty() {
        quietly(|| decide(facade, &call, &leg, &said, now))?
    } else {
        quietly(|| decide_ask(facade, &call, &leg, &said))?
    };
    let out = |heard: &str, reason: Option<&str>, run: Option<&str>| {
        let mut out = BTreeMap::from([("heard".to_string(), Value::string(heard))]);
        if let Some(reason) = reason {
            out.insert("reasonCode".to_string(), Value::string(reason));
        }
        if let Some(run) = run {
            out.insert("runId".to_string(), Value::string(run));
        }
        out
    };
    match heard {
        Heard::Ignored(reason) => {
            if kind.is_empty() && reason == "notAddressed" {
                if let Ok(request) = quietly(|| director(facade, &call, &leg))? {
                    if request.live && crate::call_live::stop_heard(&factory, &request, &said)? {
                        return Ok(out("stop", None, None));
                    }
                }
            } else if !kind.is_empty() {
                if let Some(captions) = quietly(|| one(facade, CAPTIONS, "callSessionId", &call))? {
                    crate::call_live::refuse(&text(&captions, "assistLegId"), &leg, reason);
                }
            }
            Ok(out("ignored", Some(reason), None))
        }
        Heard::Request(request) if !kind.is_empty() => {
            let run_id = crate::call_live::ask(&factory, facade, &request, &kind)?;
            Ok(out("request", None, run_id.as_deref()))
        }
        // one who may not use the agents is told so as without it, in the chat
        Heard::Name(request) | Heard::Request(request) if request.live && may_ask(&request.user) => {
            crate::call_live::open(facade, &request);
            Ok(out("talk", None, None))
        }
        Heard::Name(request) => {
            reply(&factory, &request.agent_leg, &format!("{}-name", run::now_millis()));
            Ok(out("name", None, None))
        }
        Heard::Request(request) => match start(&factory, facade, &request)? {
            Some(run_id) => Ok(out("request", None, Some(&run_id))),
            None => Ok(out("ignored", Some("notAllowed"), None)),
        },
    }
}

/// Whether `user` may use the agents.
fn may_ask(user: &str) -> bool {
    moqui_core::user::user_has_permission(user, "AgentUse").unwrap_or(false)
}

/// What `leg` asked in a live conversation: a request, while Assist talks in the call and the leg is still a director's.
fn decide_ask(facade: &EntityFacade, call: &str, leg: &str, asked: &str) -> Result<Heard, Error> {
    Ok(match director(facade, call, leg)? {
        Err(reason) => Heard::Ignored(reason),
        Ok(request) if !request.live || asked.is_empty() => Heard::Ignored("notListening"),
        Ok(mut request) => {
            request.text = asked.to_string();
            Heard::Request(request)
        }
    })
}

/// Whether what `leg` of `call` said at `now` (milliseconds since the epoch) is a request, and whose.
///
/// # Errors
///
/// The rows cannot be read, or the edge link's user asks of a call whose media is not on its edge node.
pub(crate) fn decide(facade: &EntityFacade, call: &str, leg: &str, said: &str, now: i64) -> Result<Heard, Error> {
    let request = match director(facade, call, leg)? {
        Err(reason) => return Ok(Heard::Ignored(reason)),
        Ok(request) => request,
    };
    let asking = |text: &str| Request {
        text: text.trim().to_string(),
        ..request.clone()
    };
    match name::addressed(said, &request.name) {
        Some("") => {
            named_open(facade, call, leg, now)?;
            Ok(Heard::Name(asking("")))
        }
        Some(asked) => {
            named_take(facade, call, leg, now);
            Ok(Heard::Request(asking(asked)))
        }
        // the name alone a moment ago (heard here, or by the node that heard the call before): these words are what
        // they asked
        None if named_take(facade, call, leg, now) && !said.trim().is_empty() => Ok(Heard::Request(asking(said))),
        None => Ok(Heard::Ignored("notAddressed")),
    }
}

/// A request with no text yet by the person of `leg`, when they direct Assist in `call` now; else why it is none.
///
/// # Errors
///
/// As [`decide`].
fn director(facade: &EntityFacade, call: &str, leg: &str) -> Result<Result<Request, &'static str>, Error> {
    let Some(leg_row) = one(facade, "moqui.call.CallLeg", "callLegId", leg)? else {
        return Ok(Err("notListening"));
    };
    let Some(session) = one(facade, "moqui.call.CallSession", "callSessionId", call)? else {
        return Ok(Err("notListening"));
    };
    if text(&leg_row, "callSessionId") != call || text(&session, "statusId") == "CssEnded" {
        return Ok(Err("notListening"));
    }
    // only a leg in the call now, and never an agent's (its words are its own says)
    if text(&leg_row, "statusId") != "ClsAnswered" {
        return Ok(Err("notListening"));
    }
    if text(&leg_row, "legTypeEnumId") == "CltAgent" {
        return Ok(Err("notDirector"));
    }
    // the edge link's delegate user only for a leg held on its edge node ([`edge_check`])
    if is_edge_user()? {
        edge_check(facade, &leg_row, &session)?;
    }
    let captions = one(facade, CAPTIONS, "callSessionId", call)?;
    let agent_leg = captions
        .as_ref()
        .filter(|row| text(row, "captionsOn") == "Y" && text(row, "assistOn") == "Y")
        .map(|row| text(row, "assistLegId"))
        .unwrap_or_default();
    let room = text(&session, "chatRoomId");
    if agent_leg.is_empty() || room.is_empty() {
        return Ok(Err("notListening"));
    }
    let Some(participant) = one(
        facade,
        "moqui.call.CallParticipant",
        "callParticipantId",
        &text(&leg_row, "callParticipantId"),
    )?
    else {
        return Ok(Err("notDirector"));
    };
    let user = text(&participant, "userId");
    if !directs(facade, &session, &participant)? {
        return Ok(Err("notDirector"));
    }
    Ok(Ok(Request {
        call: call.to_string(),
        leg: leg.to_string(),
        name: name::wake_name(&user),
        user,
        room,
        agent_leg,
        text: String::new(),
        live: captions.is_some_and(|row| text(&row, "assistLive") == "Y"),
    }))
}

/// Whether the person of `participant` directs Assist in the call of `session` (D39): signed in, admitted, no guest and
/// no agent (Assist's own participant among them); then with a live presenter a host or a director a host named, else
/// a host or a member a host switched on.
///
/// # Errors
///
/// The rows cannot be read.
pub(crate) fn directs(facade: &EntityFacade, session: &EntityValue, participant: &EntityValue) -> Result<bool, Error> {
    let user = text(participant, "userId");
    let role = text(participant, "roleEnumId");
    if user.is_empty()
        || text(participant, "admissionStatusId") != "CasAdmitted"
        || text(participant, "identityKindEnumId") == "CikGuest"
        || role == "CprGuest"
    {
        return Ok(false);
    }
    let agent_legs = facade
        .find("moqui.call.CallLeg")?
        .eq(
            "callParticipantId",
            Value::string(text(participant, "callParticipantId")),
        )
        .eq("legTypeEnumId", Value::string("CltAgent"))
        .disable_authz()
        .count()?;
    if agent_legs > 0 || chat::is_agent_user(facade, &user)? {
        return Ok(false);
    }
    if role == "CprHost" {
        return Ok(true);
    }
    let presenters = facade
        .find("moqui.agent.AgentPresenterSession")?
        .eq("callSessionId", Value::string(text(session, "callSessionId")))
        .condition(moqui_db::sql::Condition::not_equals(
            "statusId",
            Value::string("AgpnEnded"),
        ))
        .disable_authz()
        .list()?;
    if presenters.values().is_empty() {
        return Ok(role == "CprMember" && text(participant, "assistDirector") == "Y");
    }
    let now = moqui_core::user::stamp_value(moqui_core::user::now_millis());
    for presenter in presenters.values() {
        let named = facade
            .find("moqui.agent.AgentPresenterDirector")?
            .eq(
                "presenterSessionId",
                Value::string(text(presenter, "presenterSessionId")),
            )
            .eq("userId", Value::string(&user))
            .condition(EntityFacade::grant_in_effect(now.clone()))
            .disable_authz()
            .count()?;
        if named > 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The volatile context of a request's run: it is answered aloud in a call.
fn context_of(request: &Request, speaker: &str) -> String {
    format!(
        "{speaker} asked you this aloud in a call, calling you {}. Your answer is spoken to everyone in the call and \
         posted in its chat: answer in a few short plain sentences, with no lists, tables, links or formatting.",
        crate::prompt::one_line(&request.name, 40)
    )
}

/// Starts the director's Assist run for `request` and has its answer said on the Assist leg: the run's id, or `None`
/// when the director may not use the agents (said so in the room). In a room with members from outside the run's
/// conversation is not tied to the room, so its answer is said but not posted there.
///
/// # Errors
///
/// The run cannot start: the agent is disabled or does not serve chat, the rows cannot be written.
pub(crate) fn start(
    factory: &Arc<ExecutionContextFactory>,
    facade: &EntityFacade,
    request: &Request,
) -> Result<Option<String>, Error> {
    let agent_user = quietly(|| one(facade, "moqui.agent.AgentDefinition", "agentId", name::AGENT_ID))?
        .map(|row| text(&row, "chatUserId"))
        .unwrap_or_default();
    let speaker = quietly(|| chat::display_name(facade, &request.user));
    // the run is the director's: they must be allowed to use the agents
    if !may_ask(&request.user) {
        if !agent_user.is_empty() {
            chat::post_line(
                &request.room,
                &agent_user,
                None,
                &format!("{speaker} may not use the agents here (the AgentUse permission), so I did not act."),
            );
        }
        return Ok(None);
    }
    // the call hears the answer, whoever is in it (the module's notes, Audience); the room's chat does not when it has
    // members from outside, whom the post would reach on their network though they are not in the call
    let posted = quietly(|| chat::kept_from(facade, &request.room))?.is_none();
    let conversation_id = if posted {
        quietly(|| chat::conversation_of(facade, &request.room, None, &request.user, name::AGENT_ID))?
    } else {
        None
    };
    let look = crate::call_look::offer(facade, &request.call, &request.user);
    let mut context = context_of(request, &speaker);
    if let Some(line) = look.line {
        context = format!("{context} {line}");
    }
    let client_id = format!("call:{}:{}:{}", request.call, request.leg, run::now_millis());
    let start = run::StartRequest {
        user_id: request.user.clone(),
        agent_id: name::AGENT_ID.to_string(),
        conversation_id: conversation_id.clone(),
        surface: Surface::Chat,
        text: request.text.clone(),
        tail: Some(context),
        extra_caps: look.caps,
        client_request_id: Some(client_id.clone()),
        client_message_id: Some(client_id),
        defer_submit: true,
        ..run::StartRequest::default()
    };
    let started = run::start_run(factory, &start)?;
    if posted && conversation_id.is_none() && !started.existing && !started.queued {
        chat::tie_conversation(facade, &started, &request.room, None, &request.text);
    }
    // a message given to a run already going is answered there: only what comes after it is said
    let after = if started.queued {
        quietly(|| last_seq(facade, &started.run_id)).unwrap_or(0)
    } else {
        0
    };
    if request.live {
        crate::call_live::follow(factory, &started.run_id, after, request);
    } else {
        speak_run(factory, &started.run_id, after, &request.agent_leg);
    }
    run::submit_started(factory, &started)?;
    Ok(Some(started.run_id))
}

/// The last stored event of a run.
fn last_seq(facade: &EntityFacade, run_id: &str) -> Result<i64, Error> {
    Ok(facade
        .find("moqui.agent.AgentRunEvent")?
        .eq("agentRunId", Value::string(run_id))
        .order_by("eventSeq", false)
        .limit(1)
        .disable_authz()
        .list()?
        .values()
        .first()
        .and_then(|row| crate::int_of(row, "eventSeq"))
        .unwrap_or(0))
}

/// The runs whose answer is being said, by agent leg and run, so a request given to a run already said is not said
/// twice.
fn speaking() -> &'static Mutex<HashSet<(String, String)>> {
    static SPEAKING: OnceLock<Mutex<HashSet<(String, String)>>> = OnceLock::new();
    SPEAKING.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Follows run `run_id` from event `after` on a thread of its own and says its text on `agent_leg` as it streams, in
/// its turn on the leg ([`Floor`]).
fn speak_run(factory: &Arc<ExecutionContextFactory>, run_id: &str, after: i64, agent_leg: &str) {
    let speaker = (agent_leg.to_string(), run_id.to_string());
    if !lock(speaking()).insert(speaker.clone()) {
        return;
    }
    floor_enter(factory, agent_leg, run_id);
    let factory = Arc::clone(factory);
    let run_id = run_id.to_string();
    let spawned = std::thread::Builder::new()
        .name("moqui-call-assist-voice".to_string())
        .spawn(moqui_core::context::framework_thread({
            let run_id = run_id.clone();
            let agent_leg = agent_leg.to_string();
            let speaker = speaker.clone();
            move || {
                let context = factory.new_context();
                let _entered = context.enter();
                let _authz = context.disable_authz();
                // its turn ends however the following does
                let _turn = TurnEnd {
                    agent_leg: agent_leg.clone(),
                    run_id: run_id.clone(),
                };
                let mut reader = VoiceReader {
                    voice: Voice::new(&run_id),
                    factory: Arc::clone(&factory),
                    run_id: run_id.clone(),
                    agent_leg,
                    until: Instant::now() + SPEAK_FOR,
                };
                if let Err(error) = run::stream::replay_then_follow(&factory, &run_id, after, &mut reader) {
                    tracing::error!("Assist in a call: the answer of run {run_id} could not be followed: {error}");
                }
                lock(speaking()).remove(&speaker);
            }
        }));
    if let Err(error) = spawned {
        tracing::error!("Assist in a call: the answer of run {run_id} is not said, the thread did not start: {error}");
        lock(speaking()).remove(&speaker);
        floor_leave(agent_leg, &run_id);
    }
}

/// One agent leg's speaking order: the runs whose answers it says, first come first. Only the first run's lines are
/// said; the others' wait. The first gives way when it is done, or, while it waits on its director (an approval, a
/// question) with nothing left to say, to the runs behind it (it goes to the back). A reply to the name alone
/// ([`Floor::reply`]) goes first, unless an answer is in the middle of being said.
#[derive(Debug, Default)]
pub(crate) struct Floor {
    turns: VecDeque<Turn>,
}

#[derive(Debug)]
struct Turn {
    run_id: String,
    lines: VecDeque<(String, String)>,
    done: bool,
    waiting: bool,
    /// A line of it has been said.
    begun: bool,
}

impl Floor {
    fn turn(&mut self, run_id: &str) -> Option<&mut Turn> {
        self.turns.iter_mut().find(|turn| turn.run_id == run_id)
    }

    /// Run `run_id` takes its place at the back.
    pub(crate) fn enter(&mut self, run_id: &str) {
        if self.turn(run_id).is_none() {
            self.turns.push_back(Turn {
                run_id: run_id.to_string(),
                lines: VecDeque::new(),
                done: false,
                waiting: false,
                begun: false,
            });
        }
    }

    /// Whether an answer is in the middle of being said: a run has said a line and has more to say (lines waiting, or
    /// not done), and is not waiting on its director with nothing left to say.
    pub(crate) fn speaking(&self) -> bool {
        self.turns
            .iter()
            .any(|turn| turn.begun && (!turn.lines.is_empty() || !(turn.done || turn.waiting)))
    }

    /// The reply `(id, text)` to the name alone: said next, before any run that has not begun, when no answer is in the
    /// middle of being said ([`Floor::speaking`]); else skipped (false), so it never comes between an answer's
    /// sentences. The one who said the name hears the answer go on, and their next words are the request all the same.
    pub(crate) fn reply(&mut self, id: String, text: String) -> bool {
        if self.speaking() {
            return false;
        }
        self.turns.push_front(Turn {
            run_id: id.clone(),
            lines: VecDeque::from([(id, text)]),
            done: true,
            waiting: false,
            begun: false,
        });
        true
    }

    /// A line of run `run_id` to say, `(id, text)`; it no longer waits on its director.
    pub(crate) fn line(&mut self, run_id: &str, id: String, text: String) {
        if let Some(turn) = self.turn(run_id) {
            turn.lines.push_back((id, text));
            turn.waiting = false;
        }
    }

    /// Run `run_id` waits on its director: once its lines are said, the runs behind it go first.
    pub(crate) fn wait(&mut self, run_id: &str) {
        if let Some(turn) = self.turn(run_id) {
            turn.waiting = true;
        }
    }

    /// Run `run_id` has nothing more to say: once its lines are said, its turn is over.
    pub(crate) fn leave(&mut self, run_id: &str) {
        if let Some(turn) = self.turn(run_id) {
            turn.done = true;
        }
    }

    /// The next line to say, `(id, text)`: the first run's, else nothing yet.
    pub(crate) fn next(&mut self) -> Option<(String, String)> {
        for _ in 0..=self.turns.len() {
            let front = self.turns.front_mut()?;
            if let Some(line) = front.lines.pop_front() {
                front.begun = true;
                return Some(line);
            }
            if front.done {
                self.turns.pop_front();
            } else if front.waiting && self.turns.len() > 1 {
                self.turns.rotate_left(1);
            } else {
                return None;
            }
        }
        None
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.turns.is_empty()
    }
}

/// Each agent leg's [`Floor`], and the signal its sayer waits on.
fn floors() -> &'static (Mutex<HashMap<String, Floor>>, Condvar) {
    static FLOORS: OnceLock<(Mutex<HashMap<String, Floor>>, Condvar)> = OnceLock::new();
    FLOORS.get_or_init(|| (Mutex::new(HashMap::new()), Condvar::new()))
}

/// A change to `agent_leg`'s floor, its sayer woken.
fn on_floor(agent_leg: &str, change: impl FnOnce(&mut Floor)) {
    let (table, signal) = floors();
    if let Some(floor) = lock(table).get_mut(agent_leg) {
        change(floor);
    }
    signal.notify_all();
}

/// Run `run_id` takes its turn on `agent_leg`; the leg's sayer starts with the first turn.
fn floor_enter(factory: &Arc<ExecutionContextFactory>, agent_leg: &str, run_id: &str) {
    floor_change(factory, agent_leg, |floor| floor.enter(run_id));
}

/// Says `text` on `agent_leg` in its turn, for what no answer says: what was asked in the chat of a call that people are in
/// by phone.
pub(crate) fn announce(factory: &Arc<ExecutionContextFactory>, agent_leg: &str, id: &str, text: &str) {
    floor_change(factory, agent_leg, |floor| {
        floor.enter(id);
        floor.line(id, id.to_string(), text.to_string());
        floor.leave(id);
    });
}

/// "Yes?" on `agent_leg` in its turn ([`Floor::reply`]): whether it will be said (false: an answer is being said).
fn reply(factory: &Arc<ExecutionContextFactory>, agent_leg: &str, id: &str) -> bool {
    let replied = floor_change(factory, agent_leg, |floor| {
        floor.reply(id.to_string(), NAME_REPLY.to_string())
    });
    if !replied {
        tracing::debug!("Assist in a call: the name alone on leg {agent_leg} is not answered, an answer is being said");
    }
    replied
}

/// A change to `agent_leg`'s floor, made with one when it has none; the leg's sayer starts with its first turn, and is
/// woken.
fn floor_change<T>(factory: &Arc<ExecutionContextFactory>, agent_leg: &str, change: impl FnOnce(&mut Floor) -> T) -> T {
    let (table, signal) = floors();
    let mut table = lock(table);
    if let Some(floor) = table.get_mut(agent_leg) {
        let out = change(floor);
        drop(table);
        signal.notify_all();
        return out;
    }
    let mut floor = Floor::default();
    let out = change(&mut floor);
    if floor.is_empty() {
        return out;
    }
    table.insert(agent_leg.to_string(), floor);
    drop(table);
    start_sayer(factory, agent_leg);
    out
}

/// The sayer thread of `agent_leg`, whose floor was just made.
fn start_sayer(factory: &Arc<ExecutionContextFactory>, agent_leg: &str) {
    let factory = Arc::clone(factory);
    let leg = agent_leg.to_string();
    let spawned = std::thread::Builder::new()
        .name("moqui-call-assist-say".to_string())
        .spawn(moqui_core::context::framework_thread(move || say_floor(&factory, &leg)));
    if let Err(error) = spawned {
        tracing::error!("Assist in a call: nothing is said on leg {agent_leg}, its thread did not start: {error}");
        lock(&floors().0).remove(agent_leg);
    }
}

fn floor_leave(agent_leg: &str, run_id: &str) {
    on_floor(agent_leg, |floor| floor.leave(run_id));
}

/// Ends a run's turn when its following ends, however it does.
struct TurnEnd {
    agent_leg: String,
    run_id: String,
}

impl Drop for TurnEnd {
    fn drop(&mut self) {
        floor_leave(&self.agent_leg, &self.run_id);
    }
}

/// The sayer of `agent_leg`: says its floor's lines in turn until no run is left (or the server stops).
fn say_floor(factory: &Arc<ExecutionContextFactory>, agent_leg: &str) {
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let (table, signal) = floors();
    loop {
        let (id, line) = {
            let mut guard = lock(table);
            loop {
                let Some(floor) = guard.get_mut(agent_leg) else { return };
                if let Some(line) = floor.next() {
                    break line;
                }
                if floor.is_empty() || factory.is_shutting_down() {
                    guard.remove(agent_leg);
                    return;
                }
                guard = wait_timeout(signal, guard, Duration::from_secs(1)).0;
            }
        };
        say(agent_leg, &id, &line);
    }
}

/// Says `text` on the call's Assist leg (`send#AgentLeg` `say`); failure tolerant: logged.
fn say(agent_leg: &str, id: &str, text: &str) {
    send_leg(agent_leg, &json!({"type": "say", "id": id, "text": text}));
}

/// Sends the worker of the call's Assist leg a message (`send#AgentLeg`); failure tolerant: logged.
pub(crate) fn send_leg(agent_leg: &str, message: &Json) {
    #[cfg(test)]
    if sent_in_test(agent_leg, message) {
        return;
    }
    let parameters = BTreeMap::from([
        ("callLegId".to_string(), Value::string(agent_leg)),
        ("message".to_string(), moqui_lib::json::from_json(message)),
    ]);
    let mark = ExecutionContext::with_current(|ec| ec.message().error_mark());
    let sent = moqui_core::service::sync(SEND_AGENT, &parameters);
    let errors = mark
        .and_then(|mark| ExecutionContext::with_current(|ec| ec.message().take_errors_since(mark)))
        .unwrap_or_default();
    match sent {
        Err(error) => tracing::warn!("Assist in a call: a message to leg {agent_leg} was not sent: {error}"),
        Ok(_) if !errors.is_empty() => {
            tracing::warn!(
                "Assist in a call: a message to leg {agent_leg} was refused: {}",
                errors.join("; ")
            );
        }
        Ok(_) => {}
    }
}

/// What the tests' runs said: `(agent leg, say id, text)`.
#[cfg(test)]
pub(crate) static TEST_SAID: Mutex<Vec<(String, String, String)>> = Mutex::new(Vec::new());

/// The other messages of the tests: `(agent leg, message)`.
#[cfg(test)]
pub(crate) static TEST_SENT: Mutex<Vec<(String, Json)>> = Mutex::new(Vec::new());

/// A test's message is kept in [`TEST_SAID`] or [`TEST_SENT`], not sent (no media node runs).
#[cfg(test)]
fn sent_in_test(agent_leg: &str, message: &Json) -> bool {
    let field = |name: &str| message[name].as_str().unwrap_or_default().to_string();
    if message["type"] == "say" {
        lock(&TEST_SAID).push((agent_leg.to_string(), field("id"), field("text")));
    } else {
        lock(&TEST_SENT).push((agent_leg.to_string(), message.clone()));
    }
    true
}

/// A run's streamed text cut into what is said: each message part's text once (a live delta and the stored chunk of
/// the same text are told apart by their offsets), whole sentences as they end, the rest when the part is done; a
/// step that starts again drops what it had not said.
#[derive(Debug, Default)]
pub struct Voice {
    run_id: String,
    /// The characters of each `(message, part)` taken so far.
    taken: HashMap<(String, u64), usize>,
    pending: String,
    said: usize,
}

impl Voice {
    #[must_use]
    pub fn new(run_id: &str) -> Self {
        Voice {
            run_id: run_id.to_string(),
            ..Voice::default()
        }
    }

    /// One event of the run: the says it makes now, `(id, text)`.
    pub fn event(&mut self, event_type: &str, payload: &Json) -> Vec<(String, String)> {
        match event_type {
            "text.delta" | "text.chunk" => {
                let message = payload["messageId"].as_str().unwrap_or_default().to_string();
                let part = payload["part"].as_u64().unwrap_or(0);
                let offset = payload["offset"].as_u64().map_or(0, |offset| offset as usize);
                let chunk = payload["text"].as_str().unwrap_or_default();
                let taken = self.taken.entry((message, part)).or_insert(0);
                let length = chunk.chars().count();
                if offset + length <= *taken {
                    return Vec::new();
                }
                let skip = taken.saturating_sub(offset);
                self.pending.extend(chunk.chars().skip(skip));
                *taken = offset + length;
                self.sentences(false)
            }
            "part.done" => self.sentences(true),
            "step.restart" => {
                let message = payload["messageId"].as_str().unwrap_or_default();
                self.taken.retain(|(id, _), _| id != message);
                self.pending.clear();
                Vec::new()
            }
            "approval.requested" | "question.asked" => {
                let mut says = self.sentences(true);
                says.extend(self.line(ON_SCREEN));
                says
            }
            // heard by everyone in the call, a phone too, whose screen shows nothing
            crate::call_look::REQUEST => {
                let mut says = self.sentences(true);
                says.extend(self.line(LOOKING));
                says
            }
            "run.done" => self.sentences(true),
            _ => Vec::new(),
        }
    }

    /// The whole sentences pending (with `all`, everything pending), as says.
    fn sentences(&mut self, all: bool) -> Vec<(String, String)> {
        let end = if all {
            self.pending.len()
        } else {
            let ended = sentence_end(&self.pending);
            match ended {
                Some(end) => end,
                None if self.pending.chars().count() > LONGEST_UNENDED => {
                    self.pending.rfind(char::is_whitespace).unwrap_or(self.pending.len())
                }
                None => return Vec::new(),
            }
        };
        let head: String = self.pending.drain(..end).collect();
        self.line(&head)
    }

    /// `text` made plain to say, as one say when anything is left.
    fn line(&mut self, text: &str) -> Vec<(String, String)> {
        let plain = spoken(text);
        if plain.is_empty() {
            return Vec::new();
        }
        self.said += 1;
        vec![(format!("{}-{}", self.run_id, self.said), plain)]
    }
}

/// The byte index after the last sentence end in `text`: a `.`, `!`, `?` or `:` before white space, or a line break.
pub(crate) fn sentence_end(text: &str) -> Option<usize> {
    let mut end = None;
    let mut chars = text.char_indices().peekable();
    while let Some((at, ch)) = chars.next() {
        let next_space = chars.peek().is_some_and(|(_, next)| next.is_whitespace());
        if ch == '\n' || (matches!(ch, '.' | '!' | '?' | ':' | '。' | '！' | '？') && next_space) {
            end = Some(at + ch.len_utf8());
        }
    }
    end
}

/// `text` as it is said: Markdown's marks taken off (emphasis, code, headings, list marks, a link's address, a table's
/// bars), lines joined, spaces collapsed.
#[must_use]
pub fn spoken(text: &str) -> String {
    let mut lines = Vec::new();
    for line in text.lines() {
        let mut line = line.trim();
        line = line.trim_start_matches('#').trim_start();
        line = line.trim_start_matches('>').trim_start();
        for mark in ["- ", "* ", "+ "] {
            if let Some(rest) = line.strip_prefix(mark) {
                line = rest;
            }
        }
        let numbered = line
            .split_once(". ")
            .filter(|(number, _)| !number.is_empty() && number.chars().all(|ch| ch.is_ascii_digit()));
        if let Some((_, rest)) = numbered {
            line = rest;
        }
        if line.chars().all(|ch| matches!(ch, '|' | '-' | ':' | ' ')) {
            continue;
        }
        lines.push(unlinked(line));
    }
    let joined = lines.join(" ");
    let cleaned: String = joined
        .chars()
        .filter(|ch| !matches!(ch, '*' | '`'))
        .map(|ch| if matches!(ch, '_' | '|') { ' ' } else { ch })
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `[text](address)` as its text, and a bare address as "a link".
fn unlinked(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(open) = rest.find('[') {
        let Some(close) = rest[open..].find("](").map(|at| open + at) else {
            break;
        };
        let Some(end) = rest[close..].find(')').map(|at| close + at) else {
            break;
        };
        out.push_str(&rest[..open]);
        out.push_str(&rest[open + 1..close]);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out.split(' ')
        .map(|word| {
            if word.starts_with("http://") || word.starts_with("https://") {
                "a link"
            } else {
                word
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The reader that says a run's text on the Assist leg until the run is done or [`SPEAK_FOR`] passes. A pause for an
/// approval does not end it: the run goes on once the director decides on their screen.
struct VoiceReader {
    voice: Voice,
    factory: Arc<ExecutionContextFactory>,
    run_id: String,
    agent_leg: String,
    until: Instant,
}

impl Reader for VoiceReader {
    fn event(
        &mut self,
        _facade: &EntityFacade,
        seq: Option<i64>,
        event_type: &str,
        payload: &Json,
    ) -> Result<Flow, Error> {
        let lines = self.voice.event(event_type, payload);
        let waits = matches!(event_type, "approval.requested" | "question.asked");
        if !lines.is_empty() || waits {
            on_floor(&self.agent_leg, |floor| {
                for (id, line) in lines {
                    floor.line(&self.run_id, id, line);
                }
                if waits {
                    floor.wait(&self.run_id);
                }
            });
        }
        Ok(if seq.is_some() && event_type == "run.done" {
            Flow::End
        } else {
            Flow::Next
        })
    }

    fn stopped(&mut self) -> bool {
        Instant::now() >= self.until || self.factory.is_shutting_down()
    }

    fn settled(&mut self, facade: &EntityFacade, run_id: &str) -> Result<bool, Error> {
        Ok(run::load_run(facade, run_id)?.is_none_or(|run| run.state.is_terminal()))
    }
}

#[cfg(test)]
#[path = "call_assist_tests.rs"]
pub(crate) mod tests;
