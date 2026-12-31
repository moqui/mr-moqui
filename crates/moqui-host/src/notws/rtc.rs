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

//! Call signaling on the notification socket (plans/archive/Comms-Framework.md §6.3). A client sends JSON frames with `rtc`:
//! `join` (with its offer), `offer`, `answer`, `candidate`, `publish`, `unpublish`, `subscribe`, `mute`, `hand`,
//! `reaction`, `leave` and `release` (the page is done with a call; its leg is left as it is), each with
//! `callSessionId` and `callLegId` and an optional `id` that the reply carries. Replies
//! and the media node's offers and events come back on the topic `rtc:<callSessionId>`: `joined`, `answer`, `offer`,
//! `ack`, `error` (`code`), `connected`, `mediaLost`, `participant`, `track`, `layer`, `quality`, the relayed `mute`,
//! `hand` and `reaction`, `ended`, the notices `recording` (W5, `rtc/recorder.rs`) and `captions` (W6), which a leg
//! that joins later gets right after its `joined`, and the captions' lines, `caption` (`rtc/captions.rs`).
//! A `hand` carries `handOrder`, its place in the order they went up, and comes back to the page that raised it with no
//! `from`; a leg that joins later gets each other leg's last `mute` and its raised hand (`rtc/driver.rs`, `Said`).
//!
//! The direct path (plans/archive/Comms-Messaging.md §8.3 item 15): a `join` with `direct` (no offer) binds the leg for a
//! one-to-one call whose media goes peer to peer (`bind#Connection` refuses it, `notDirect`, unless the call is on that
//! path), and only such a binding sends `peer` frames, which the call's media node passes to the other direct leg.
//! A leg's joins, its frames the media node negotiates for (offers, candidates, tracks, layers), and its user's joins and
//! leaves of any leg, each have a rate, answered `rateLimited` past it ([`within_rate`]).
//! While a socket carries a call it is pinged every 10 seconds instead of 30 (`notws.rs`).
//!
//! A `join` runs `CallServices.bind#Connection` as the socket's user on a request worker: the leg must be theirs and in
//! the call. That claims the leg's next connection generation, which every later frame of this socket carries, so the
//! media node refuses an older socket's frames. Frames of a leg this socket has not bound are refused here. The frames
//! go to the call's media node, on this server or another (`rtc-signal`, to that node only). While the socket is open
//! its bindings are kept alive (`heartbeat#Connections`, every 20 seconds); when it closes they are released
//! (`release#Connection`) and the leg leaves after the reconnect grace unless a new socket binds it.
//!
//! With cascading media nodes (W7) `bind#Connection` answers the leg's media node (this one, when it holds media) and
//! the call's; the frames go to the leg's, which links the room to the call's node. The `rtc-signal` messages between
//! two media nodes of a room, `relay` and `roomFrame`, go to the driver here.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::notify::{TopicMessage, RTC_SIGNAL};
use moqui_lib::object::{to_plain_string, Value};
use moqui_lib::sync::lock;
use serde_json::{json, Value as Json};

use super::{Push, Slot};
use crate::rtc::{Command, Route};

const BIND_SERVICE: &str = "org.moqui.call.CallServices.bind#Connection";
const LEAVE_SERVICE: &str = "org.moqui.call.CallServices.leave#Call";
const GUEST_BIND_SERVICE: &str = "org.moqui.call.CallServices.bind#GuestConnection";
const GUEST_LEAVE_SERVICE: &str = "org.moqui.call.CallServices.leave#AsGuest";
const GUEST_STATE_SERVICE: &str = "org.moqui.call.CallServices.get#GuestState";
/// A guest's socket must send its credential this soon (its page sends it as the socket opens).
const GUEST_AUTH_WAIT: Duration = Duration::from_secs(5);
/// A guest's credential is checked again this often; one that no longer works closes the socket.
const GUEST_CHECK: Duration = Duration::from_secs(30);
const HEARTBEAT_SERVICE: &str = "org.moqui.call.CallServices.heartbeat#Connections";
const RELEASE_SERVICE: &str = "org.moqui.call.CallServices.release#Connection";
const HEARTBEAT_EVERY: Duration = Duration::from_secs(20);
/// A frame larger than this is refused.
const MAX_FRAME: usize = 128 * 1024;
/// The bindings one socket keeps (one per call it is in or was in): past this the oldest is released for a new one.
const MAX_BINDINGS: usize = 4;
/// The joins a leg sends a minute, and at once: a page joins again at most every few seconds while its network fails.
const JOINS_A_MINUTE: u32 = 20;
/// The joins a user (or a guest) sends a minute over all their pages, whatever legs they name, and the leaves: each is
/// a service call, of a leg this server may know nothing of.
const USER_JOINS_A_MINUTE: u32 = 240;
const USER_LEAVES_A_MINUTE: u32 = 60;
/// The frames of [`is_media_frame`] a leg sends a minute, and at once: a join's candidates, and the layers of every
/// tile of a large call chosen again and again, are a few hundred.
const MEDIA_FRAMES_A_MINUTE: u32 = 600;
/// The sockets one guest's credential has open: past it the oldest is closed for the new one, which is the page's
/// after its connection was lost.
const MAX_GUEST_SOCKETS: usize = 4;

static SIGNAL: OnceLock<moqui_core::notify::Subscription> = OnceLock::new();

/// A leg this socket bound, with the generation it claimed, the node holding its media and the call's media node (W7:
/// another when the leg's is a leg node).
#[derive(Clone, Debug)]
struct Binding {
    call: String,
    leg: String,
    generation: u64,
    media_node: String,
    origin_node: String,
    /// Bound for the direct path (`join` with `direct`): the page's media goes to the other page, and this socket
    /// carries their `peer` frames, which no other binding may send.
    direct: bool,
    /// A member's page, which may follow and present a screen (`bind#Connection` `memberScreen`).
    member_screen: bool,
    /// The leg holds a follow stage, as of the newest stage frame this socket was sent ([`note_stage`]).
    follow_presenter: bool,
    stage_revision: u64,
}

/// Whether the socket is in a call now: it pings its client more often then ([`super::PING_IN_CALL`]), so a mobile
/// network's NAT keeps the call's signaling path.
pub(super) fn in_call(slot_id: u64) -> bool {
    lock(bindings()).get(&slot_id).is_some_and(|list| !list.is_empty())
}

/// [`in_call`] of any socket the user has on this server.
pub(super) fn user_in_call(user_id: &str) -> bool {
    let slots = super::slots_of(user_id);
    let bindings = lock(bindings());
    let mut lists = slots.iter().filter_map(|id| bindings.get(id));
    lists.any(|list| !list.is_empty())
}

/// Let the socket be in a call.
#[cfg(test)]
pub(super) fn put_in_call_for_test(slot_id: u64) {
    let binding = Binding {
        call: "call".into(),
        leg: "leg".into(),
        generation: 1,
        media_node: "node".into(),
        origin_node: "node".into(),
        direct: false,
        member_screen: false,
        follow_presenter: false,
        stage_revision: 0,
    };
    lock(bindings()).insert(slot_id, vec![binding]);
}

/// A frame that has the media node negotiate or choose again for its leg.
fn is_media_frame(op: &str) -> bool {
    matches!(op, "offer" | "answer" | "candidate" | "publish" | "subscribe")
}

/// Whether `user` (a socket's `user_id`: an account, or a guest's own call and leg) may send the frame `op` of a leg
/// now: a leg's joins, and its frames of [`is_media_frame`], each have a rate over all the sockets the user has, and so
/// have the user's joins and leaves of any leg. Each rate is counted by the user who sends. The other frames have theirs
/// at the media node.
fn within_rate(user: &str, call: &str, leg: &str, op: &str) -> bool {
    type Buckets = OnceLock<Mutex<HashMap<(String, String, String), super::Bucket>>>;
    static JOINS: Buckets = OnceLock::new();
    static USER_JOINS: Buckets = OnceLock::new();
    static LEAVES: Buckets = OnceLock::new();
    static MEDIA: Buckets = OnceLock::new();
    let within = |buckets: &Buckets, call: &str, leg: &str, a_minute: u32| {
        let key = (user.to_string(), call.to_string(), leg.to_string());
        super::take(buckets.get_or_init(Default::default), &key, a_minute)
    };
    match op {
        "join" => within(&USER_JOINS, "", "", USER_JOINS_A_MINUTE) && within(&JOINS, call, leg, JOINS_A_MINUTE),
        "leave" => within(&LEAVES, "", "", USER_LEAVES_A_MINUTE),
        op if is_media_frame(op) => within(&MEDIA, call, leg, MEDIA_FRAMES_A_MINUTE),
        _ => true,
    }
}

fn rate_error(slot: &Slot, call: &str, leg: &str, id: &Json) {
    error(
        slot,
        call,
        leg,
        id,
        "rateLimited",
        "too many call frames: wait a moment",
    );
}

fn bindings() -> &'static Mutex<HashMap<u64, Vec<Binding>>> {
    static BINDINGS: OnceLock<Mutex<HashMap<u64, Vec<Binding>>>> = OnceLock::new();
    BINDINGS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn factory_ref() -> &'static Mutex<Weak<ExecutionContextFactory>> {
    static FACTORY: OnceLock<Mutex<Weak<ExecutionContextFactory>>> = OnceLock::new();
    FACTORY.get_or_init(|| Mutex::new(Weak::new()))
}

fn send(slot: &Slot, frame: Json) {
    let _ = slot.tx.try_send(Push {
        text: frame.to_string(),
        message_id: String::new(),
    });
}

fn error(slot: &Slot, call: &str, leg: &str, id: &Json, code: &str, message: &str) {
    send(
        slot,
        json!({"topic": format!("rtc:{call}"), "rtc": "error", "callSessionId": call, "callLegId": leg, "id": id,
            "code": code, "message": message}),
    );
}

/// A frame from a client: true when it was a call signaling frame (handled), false for anything else.
pub(super) fn handle(factory: &Arc<ExecutionContextFactory>, slot: &Arc<Slot>, text: &str) -> bool {
    if !text.trim_start().starts_with('{') || !text.contains("\"rtc\"") {
        return false;
    }
    let Ok(frame) = serde_json::from_str::<Json>(text) else {
        return false;
    };
    let Some(op) = frame.get("rtc").and_then(Json::as_str).map(str::to_string) else {
        return false;
    };
    let call = frame
        .get("callSessionId")
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_string();
    let leg = frame
        .get("callLegId")
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_string();
    let id = frame.get("id").cloned().unwrap_or(Json::Null);
    if call.is_empty() || leg.is_empty() || call.len() > 64 || leg.len() > 64 {
        error(
            slot,
            &call,
            &leg,
            &id,
            "badRequest",
            "a call frame names its callSessionId and callLegId",
        );
        return true;
    }
    if text.len() > MAX_FRAME {
        error(slot, &call, &leg, &id, "tooLarge", "the frame is too large");
        return true;
    }
    match op.as_str() {
        "join" | "leave" if !within_rate(&slot.user_id, &call, &leg, &op) => rate_error(slot, &call, &leg, &id),
        "join" => join(factory, slot, Who::User(slot.user_id.clone()), call, leg, id, frame),
        "leave" => leave(factory, slot, Who::User(slot.user_id.clone()), call, leg, id, frame),
        "release" => release_binding(factory, slot, &call, &leg),
        _ => {
            let Some(binding) = bound(slot.id, &call, &leg) else {
                error(
                    slot,
                    &call,
                    &leg,
                    &id,
                    "notJoined",
                    "join the call on this connection first",
                );
                return true;
            };
            if op == "peer" && !binding.direct {
                error(
                    slot,
                    &call,
                    &leg,
                    &id,
                    "notDirect",
                    "this call goes through the media server",
                );
                return true;
            }
            if !within_rate(&slot.user_id, &call, &leg, &op) {
                rate_error(slot, &call, &leg, &id);
                return true;
            }
            if op == "follow" && matches!(frame["action"].as_str(), Some("navigate" | "locate")) {
                presenter_frame(factory, slot, binding, id, frame);
            } else if op == "stage" {
                change_stage(factory, slot, Who::User(slot.user_id.clone()), binding, id, frame);
            } else {
                forward(factory, slot, &binding, &id, frame);
            }
        }
    }
    true
}

/// A refused follow frame: the page drops these quietly (WebrootCall.js), as a presenter's pointer moves on anyway.
fn follow_error(slot: &Slot, call: &str, leg: &str, id: &Json, code: &str, message: &str) {
    send(
        slot,
        json!({"topic": format!("rtc:{call}"), "rtc": "error", "callSessionId": call, "callLegId": leg, "id": id,
            "code": code, "message": message, "follow": true}),
    );
}

/// The screen a socket's follow presenter resolved last ([`presenter_frame`]): its path, the parameters the page
/// sent, and those kept (`None` while it is being resolved, so a `locate` never names the screen before).
struct Resolved {
    call: String,
    leg: String,
    path: String,
    given: String,
    params: Option<Json>,
}

fn resolved() -> &'static Mutex<HashMap<u64, Resolved>> {
    static RESOLVED: OnceLock<Mutex<HashMap<u64, Resolved>>> = OnceLock::new();
    RESOLVED.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Whether a socket's binding may send the screen it shows to its followers: a member's page holding a follow
/// stage, from the stage frames this socket was sent. A guest's page never may.
fn may_present(guest: bool, binding: &Binding) -> bool {
    !guest && binding.member_screen && binding.follow_presenter
}

/// The follow presenter's `navigate` (its screen) and `locate` (only its pointer, section or open dialog). Who may
/// send them is checked before any work; a screen is resolved once for its path and parameters, off the socket task,
/// and a `locate` reuses that resolution. Each gets its sequence as it comes: a later frame wins at the media node.
fn presenter_frame(factory: &Arc<ExecutionContextFactory>, slot: &Arc<Slot>, binding: Binding, id: Json, frame: Json) {
    let (call, leg) = (binding.call.clone(), binding.leg.clone());
    if !may_present(false, &binding) {
        return follow_error(
            slot,
            &call,
            &leg,
            &id,
            "notAllowed",
            "Only the presenter's page sends its screen",
        );
    }
    static NAV: OnceLock<Mutex<HashMap<u64, super::Bucket>>> = OnceLock::new();
    if !super::take(NAV.get_or_init(Default::default), &slot.id, 600) {
        return follow_error(
            slot,
            &call,
            &leg,
            &id,
            "followRate",
            "Screen updates are arriving too quickly",
        );
    }
    static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let sequence = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let locate = frame["action"] == "locate";
    let path = frame["path"].as_str().unwrap_or_default().to_string();
    let given = frame["params"].to_string();
    let known = lock(resolved())
        .get(&slot.id)
        .filter(|r| r.call == call && r.leg == leg && (locate || (r.path == path && r.given == given)))
        .and_then(|r| Some((r.path.clone(), r.params.clone()?)));
    let send_located = |path: &str, params: &Json| {
        let mut clean = crate::rtc::follow::located(path, params, &frame);
        clean["sequence"] = json!(sequence);
        clean["id"] = id.clone();
        forward(factory, slot, &binding, &id, clean);
    };
    if let Some((path, params)) = known {
        return send_located(&path, &params);
    }
    if locate {
        // no screen resolved yet, or one still resolving: the next pointer move or navigate says where
        return;
    }
    lock(resolved()).insert(
        slot.id,
        Resolved {
            call: call.clone(),
            leg: leg.clone(),
            path: path.clone(),
            given: given.clone(),
            params: None,
        },
    );
    let (factory, slot) = (Arc::clone(factory), Arc::clone(slot));
    tokio::spawn(async move {
        let (screen_factory, screen_path, asked) = (Arc::clone(&factory), path.clone(), frame["params"].clone());
        // resolving reads screen definitions only: as internal work, with no login
        let params = super::on_pool(&factory, move || {
            let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
            Ok(crate::rtc::follow::resolve(&screen_factory, &screen_path, &asked))
        })
        .await
        .ok()
        .flatten();
        {
            let mut cache = lock(resolved());
            let own = cache
                .get(&slot.id)
                .is_some_and(|r| r.call == call && r.leg == leg && r.path == path && r.given == given);
            match (&params, own) {
                (Some(kept), true) => {
                    if let Some(r) = cache.get_mut(&slot.id) {
                        r.params = Some(kept.clone());
                    }
                }
                (None, true) => {
                    cache.remove(&slot.id);
                }
                _ => {}
            }
        }
        match params {
            Some(params) => {
                let mut clean = crate::rtc::follow::located(&path, &params, &frame);
                clean["sequence"] = json!(sequence);
                clean["id"] = id.clone();
                forward(&factory, &slot, &binding, &id, clean);
            }
            None => follow_error(&slot, &call, &leg, &id, "invalidScreen", "Choose an application screen"),
        }
    });
}

/// Notes a stage frame on its way to a socket here (from the media node, or the answer to its own stage change):
/// whether the socket's leg is now the follow presenter, for [`may_present`]. An older revision changes nothing.
pub(crate) fn note_stage(slot_id: u64, frame: &Json) {
    if !matches!(frame["rtc"].as_str(), Some("stage" | "ack")) {
        return;
    }
    let (Some(stage), Some(revision)) = (frame.get("stage"), frame["revision"].as_u64()) else {
        return;
    };
    let call = frame["callSessionId"].as_str().unwrap_or_default();
    let Some(leg) = frame
        .get("to")
        .or_else(|| frame.get("callLegId"))
        .and_then(Json::as_str)
    else {
        return;
    };
    if let Some(list) = lock(bindings()).get_mut(&slot_id) {
        for b in list
            .iter_mut()
            .filter(|b| b.call == call && b.leg == leg && b.stage_revision <= revision)
        {
            b.stage_revision = revision;
            b.follow_presenter = presents(stage, leg);
        }
    }
}

/// Whether `stage` is a follow stage (or the Assist presenter's) that `leg` holds.
fn presents(stage: &Json, leg: &str) -> bool {
    crate::rtc::follows_frames(stage) && stage["callLegId"].as_str() == Some(leg)
}

fn bound(slot_id: u64, call: &str, leg: &str) -> Option<Binding> {
    lock(bindings())
        .get(&slot_id)?
        .iter()
        .find(|b| b.call == call && b.leg == leg)
        .cloned()
}

pub(super) fn has_binding(slot_id: u64, call: &str, leg: &str) -> bool {
    bound(slot_id, call, leg).is_some()
}

/// Who a socket binds a leg as: its signed-in user, or a guest by their credential.
#[derive(Clone)]
enum Who {
    User(String),
    Guest(String),
}

/// Runs `work` as `who`: logged in as the user, or as internal work for a guest (the guest services check the
/// credential), with service authorization off either way.
async fn as_who<T: Send + 'static>(
    factory: &Arc<ExecutionContextFactory>,
    who: &Who,
    work: impl FnOnce() -> Result<T, moqui_core::context::Error> + Send + 'static,
) -> Result<T, moqui_core::context::Error> {
    match who {
        Who::User(user_id) => as_user(factory, user_id.clone(), work).await,
        Who::Guest(_) => {
            super::on_pool(factory, move || {
                let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
                work()
            })
            .await
        }
    }
}

/// Runs `work` on a request worker logged in as the socket's user, with service authorization off: the call services
/// it runs check the user's part in the call.
async fn as_user<T: Send + 'static>(
    factory: &Arc<ExecutionContextFactory>,
    user_id: String,
    work: impl FnOnce() -> Result<T, moqui_core::context::Error> + Send + 'static,
) -> Result<T, moqui_core::context::Error> {
    super::on_pool(factory, move || {
        let username = {
            let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
            ExecutionContext::with_current(|ec| {
                ec.factory()
                    .entity()?
                    .find("moqui.security.UserAccount")
                    .ok()?
                    .eq("userId", Value::string(&user_id))
                    .one()
                    .ok()
                    .flatten()
                    .and_then(|row| row.get("username").map(to_plain_string))
            })
            .flatten()
        };
        let username = username.ok_or_else(|| moqui_core::context::Error::new("the socket's user is gone"))?;
        moqui_core::user::internal_login_user(&username)?;
        // the call services check the user's part in the call themselves, as for the Calls screens' transitions
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        work()
    })
    .await
}

/// Calls a service and takes its errors: the answer, or the reason code and message of its refusal.
fn call_service(name: &str, parameters: BTreeMap<String, Value>) -> Result<BTreeMap<String, Value>, (String, String)> {
    let called = moqui_core::service::sync(name, &parameters);
    let errors = ExecutionContext::with_current(|ec| {
        let errors = ec.message().errors().join("; ");
        ec.message().clear_errors();
        errors
    })
    .unwrap_or_default();
    match called {
        Ok(out) if errors.is_empty() => Ok(out),
        Ok(out) => {
            let code = out.get("reasonCode").map(to_plain_string).filter(|c| !c.is_empty());
            Err((code.unwrap_or_else(|| "refused".to_string()), errors))
        }
        Err(err) => Err(("failed".to_string(), err.message().to_string())),
    }
}

fn join(
    factory: &Arc<ExecutionContextFactory>,
    slot: &Arc<Slot>,
    who: Who,
    call: String,
    leg: String,
    id: Json,
    frame: Json,
) {
    let factory = Arc::clone(factory);
    let slot = Arc::clone(slot);
    tokio::spawn(async move {
        let own = crate::rtc::own_node(&factory);
        let mut parameters = BTreeMap::from([
            ("callSessionId".to_string(), Value::string(&call)),
            ("callLegId".to_string(), Value::string(&leg)),
            ("signalingNodeId".to_string(), Value::string(&own)),
        ]);
        // the direct path (plans/archive/Comms-Messaging.md §8.3 item 15): bind#Connection refuses it unless the call is on it
        let direct = matches!(who, Who::User(_)) && frame.get("direct").and_then(Json::as_bool) == Some(true);
        if direct {
            parameters.insert("direct".to_string(), Value::string("true"));
        }
        let service = match &who {
            Who::User(_) => BIND_SERVICE,
            Who::Guest(credential) => {
                parameters.insert("credential".to_string(), Value::string(credential));
                GUEST_BIND_SERVICE
            }
        };
        let bound = as_who(&factory, &who, move || Ok(call_service(service, parameters))).await;
        let out = match bound {
            Ok(Ok(out)) => out,
            Ok(Err((code, message))) => return error(&slot, &call, &leg, &id, &code, &message),
            Err(err) => return error(&slot, &call, &leg, &id, "unavailable", err.message()),
        };
        let generation = out
            .get("generation")
            .and_then(|v| to_plain_string(v).parse::<u64>().ok())
            .unwrap_or(0);
        let media_node = out.get("mediaNodeId").map(to_plain_string).unwrap_or_default();
        if generation == 0 || media_node.is_empty() {
            return error(&slot, &call, &leg, &id, "failed", "the call has no media server");
        }
        let origin_node = out
            .get("originNodeId")
            .map(to_plain_string)
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| media_node.clone());
        let bound_stage = stage_of(&out);
        let binding = Binding {
            call: call.clone(),
            leg: leg.clone(),
            generation,
            media_node,
            origin_node,
            direct,
            member_screen: !matches!(&who, Who::Guest(_)) && matches!(out.get("memberScreen"), Some(Value::Bool(true))),
            follow_presenter: bound_stage.as_ref().is_some_and(|s| presents(&s["stage"], &leg)),
            stage_revision: bound_stage.as_ref().and_then(|s| s["revision"].as_u64()).unwrap_or(0),
        };
        // a guest's frame never asks the driver for the direct path
        let mut frame = frame;
        // The bound session is the sole source of stage state. Never trust a join's copy.
        if let Some(obj) = frame.as_object_mut() {
            obj.remove("boundStage");
            obj.insert(
                "boundMemberScreen".into(),
                Json::Bool(matches!(out.get("memberScreen"), Some(Value::Bool(true)))),
            );
            obj.insert("boundGuest".into(), Json::Bool(matches!(&who, Who::Guest(_))));
            // a native screen share's leg (CltScreen) and its page leg: publish-only at the media node, its video the
            // screen, which its page leg is not sent
            // the Assist presenter's call tab (CltBrowser, publishOnly) is publish-only the same way, its own leg named
            // as the page leg it shares for, which is never sent anything (plans/archive/Assist-Presenter.md §2.4)
            let publish_only = matches!(out.get("publishOnly"), Some(Value::Bool(true)));
            match out
                .get("screenOfLegId")
                .map(to_plain_string)
                .filter(|page| !page.is_empty())
                .or_else(|| {
                    publish_only
                        .then(|| out.get("callLegId").map(to_plain_string))
                        .flatten()
                }) {
                Some(page) => obj.insert("boundScreenOf".into(), Json::String(page)),
                None => obj.remove("boundScreenOf"),
            };
            obj.insert(
                "boundHost".to_string(),
                Json::Bool(matches!(out.get("isHost"), Some(Value::Bool(true)))),
            );
            if let Some(stage) = bound_stage {
                obj.insert("boundStage".into(), stage);
            }
        }
        if !direct {
            if let Some(o) = frame.as_object_mut() {
                o.remove("direct");
            }
        }
        // the legs the page still has (a call on hold): never the one released for this binding
        let kept: Vec<String> = frame
            .get("keep")
            .and_then(Json::as_array)
            .map(|list| list.iter().filter_map(Json::as_str).map(str::to_string).collect())
            .unwrap_or_default();
        if let Some(o) = frame.as_object_mut() {
            o.remove("keep");
        }
        let evicted = keep(lock(bindings()).entry(slot.id).or_default(), binding.clone(), &kept);
        if let Some(old) = evicted {
            release(&factory, vec![old]);
        }
        forward(&factory, &slot, &binding, &id, frame);
    });
}

/// A socket's new binding, in place of one of the same leg. A page releases the binding of a call it is done with
/// (`release`), but an older page, or one whose release was lost, leaves it: past [`MAX_BINDINGS`] the oldest goes for
/// the new one (returned, to release), never one of the legs the page names as still its own (`kept`: a call on hold),
/// rather than the page's next call being refused.
fn keep(list: &mut Vec<Binding>, binding: Binding, kept: &[String]) -> Option<Binding> {
    list.retain(|b| !(b.call == binding.call && b.leg == binding.leg));
    let evicted = if list.len() >= MAX_BINDINGS {
        let at = list.iter().position(|b| !kept.contains(&b.leg)).unwrap_or(0);
        Some(list.remove(at))
    } else {
        None
    };
    list.push(binding);
    evicted
}

/// A page is done with a call (it ended, its leg moved, the page joined another): its binding goes and its
/// connection is released, with no leave (the leg stays as the call services have it).
fn release_binding(factory: &Arc<ExecutionContextFactory>, slot: &Slot, call: &str, leg: &str) {
    let gone: Vec<Binding> = {
        let mut all = lock(bindings());
        let Some(list) = all.get_mut(&slot.id) else { return };
        let (gone, rest): (Vec<Binding>, Vec<Binding>) = list.drain(..).partition(|b| b.call == call && b.leg == leg);
        *list = rest;
        gone
    };
    release(factory, gone);
}

fn leave(
    factory: &Arc<ExecutionContextFactory>,
    slot: &Arc<Slot>,
    who: Who,
    call: String,
    leg: String,
    id: Json,
    frame: Json,
) {
    let factory = Arc::clone(factory);
    let slot = Arc::clone(slot);
    tokio::spawn(async move {
        if let Some(binding) = bound(slot.id, &call, &leg) {
            forward(&factory, &slot, &binding, &Json::Null, frame);
        }
        let (service, parameters) = match &who {
            Who::User(_) => (
                LEAVE_SERVICE,
                BTreeMap::from([
                    ("callSessionId".to_string(), Value::string(&call)),
                    ("callLegId".to_string(), Value::string(&leg)),
                ]),
            ),
            Who::Guest(credential) => (
                GUEST_LEAVE_SERVICE,
                BTreeMap::from([("credential".to_string(), Value::string(credential))]),
            ),
        };
        let left = as_who(&factory, &who, move || Ok(call_service(service, parameters))).await;
        if let Some(list) = lock(bindings()).get_mut(&slot.id) {
            list.retain(|b| !(b.call == call && b.leg == leg));
        }
        match left {
            Ok(Ok(_)) => send(
                &slot,
                json!({"topic": format!("rtc:{call}"), "rtc": "ack", "callSessionId": call, "callLegId": leg, "id": id}),
            ),
            Ok(Err((code, message))) => error(&slot, &call, &leg, &id, &code, &message),
            Err(err) => error(&slot, &call, &leg, &id, "unavailable", err.message()),
        }
    });
}

fn stage_of(out: &BTreeMap<String, Value>) -> Option<Json> {
    Some(json!({
        "rtc": "stage", "stage": moqui_lib::json::to_json(out.get("stage")?),
        "revision": to_plain_string(out.get("stageRevision")?).parse::<u64>().ok()?,
        "shareModeEnumId": out.get("shareModeEnumId").map(to_plain_string).unwrap_or_else(|| "CsmAnyone".into()),
    }))
}

/// Stage requests run on a request worker under the socket's identity. Only an
/// authenticated media-control message may change the stage at an SFU.
fn change_stage(
    factory: &Arc<ExecutionContextFactory>,
    slot: &Arc<Slot>,
    who: Who,
    binding: Binding,
    id: Json,
    frame: Json,
) {
    static BUCKETS: OnceLock<Mutex<HashMap<u64, super::Bucket>>> = OnceLock::new();
    if !super::take(BUCKETS.get_or_init(Default::default), &slot.id, 60) {
        return error(
            slot,
            &binding.call,
            &binding.leg,
            &id,
            "rateLimited",
            "Too many presentation requests",
        );
    }
    let (factory, slot) = (Arc::clone(factory), Arc::clone(slot));
    tokio::spawn(async move {
        let mut params = BTreeMap::from([
            ("callSessionId".to_string(), Value::string(&binding.call)),
            ("callLegId".to_string(), Value::string(&binding.leg)),
            ("generation".to_string(), Value::string(binding.generation.to_string())),
        ]);
        for field in ["action", "kind", "previousLegId", "targetLegId", "wikiPageId", "mode"] {
            if let Some(value) = frame
                .get(field)
                .and_then(Json::as_str)
                .filter(|value| value.len() <= 64)
            {
                params.insert(field.to_string(), Value::string(value));
            }
        }
        if let Some(embedded) = frame["embedded"].as_bool() {
            params.insert("embedded".to_string(), Value::Bool(embedded));
        }
        if let Who::Guest(credential) = &who {
            params.insert("credential".to_string(), Value::string(credential));
        }
        let result = as_who(&factory, &who, move || {
            Ok(call_service("org.moqui.call.StageServices.change#CallStage", params))
        })
        .await;
        match result {
            Ok(Ok(out)) => {
                let mut reply = stage_of(&out).unwrap_or_else(|| json!({}));
                reply["rtc"] = json!("ack");
                reply["id"] = id;
                reply["topic"] = json!(format!("rtc:{}", binding.call));
                reply["callSessionId"] = json!(binding.call);
                reply["callLegId"] = json!(binding.leg);
                note_stage(slot.id, &reply);
                send(&slot, reply);
            }
            Ok(Err((code, message))) => error(&slot, &binding.call, &binding.leg, &id, &code, &message),
            Err(err) => error(&slot, &binding.call, &binding.leg, &id, "unavailable", err.message()),
        }
    });
}

/// Sends a bound leg's frame to its media node, here or by `rtc-signal`.
fn forward(factory: &Arc<ExecutionContextFactory>, slot: &Slot, binding: &Binding, id: &Json, frame: Json) {
    let own = crate::rtc::own_node(factory);
    if binding.media_node == own {
        let command = Command::Frame {
            route: Route {
                node: own,
                socket_id: slot.id,
            },
            room: binding.call.clone(),
            leg: binding.leg.clone(),
            generation: binding.generation,
            origin: binding.origin_node.clone(),
            frame,
        };
        if let Err(code) = crate::rtc::command(command) {
            error(
                slot,
                &binding.call,
                &binding.leg,
                id,
                code,
                "the call's media server is not available",
            );
        }
        return;
    }
    let Some(facade) = factory.entity() else { return };
    let message = TopicMessage {
        origin_id: moqui_core::notify::origin_id().to_string(),
        message_id: moqui_core::entity::uuid_v4().unwrap_or_default(),
        body: json!({"target": binding.media_node, "kind": "frame", "origin": own, "socketId": slot.id,
            "callSessionId": binding.call, "callLegId": binding.leg, "generation": binding.generation,
            "originNode": binding.origin_node, "frame": frame}),
    };
    let (node, call, leg, id) = (
        binding.media_node.clone(),
        binding.call.clone(),
        binding.leg.clone(),
        id.clone(),
    );
    let slot_id = slot.id;
    // the member's address may be read from the database: not on the socket's task
    tokio::task::spawn_blocking(move || {
        if let Err(err) = moqui_core::cluster::send_to(&facade, &node, RTC_SIGNAL, &message) {
            let code = if err.message() == "overloaded" {
                "overloaded"
            } else {
                "unavailable"
            };
            let frame = json!({"topic": format!("rtc:{call}"), "rtc": "error", "callSessionId": call, "callLegId": leg,
                "id": id, "code": code, "message": "the call's media server is not available"});
            super::push_to_socket(slot_id, frame.to_string());
        }
    });
}

/// The socket closed: its bindings are released, and the legs leave after the reconnect grace.
pub(super) fn socket_closed(factory: &Arc<ExecutionContextFactory>, slot_id: u64) {
    lock(resolved()).remove(&slot_id);
    let Some(list) = lock(bindings()).remove(&slot_id) else {
        return;
    };
    release(factory, list);
}

/// Releases bindings this socket no longer holds (`release#Connection`): their legs leave after the reconnect grace
/// unless a socket binds them again; a leg already closed stays as it is.
fn release(factory: &Arc<ExecutionContextFactory>, list: Vec<Binding>) {
    if list.is_empty() {
        return;
    }
    let factory = Arc::clone(factory);
    tokio::spawn(async move {
        let released = super::on_pool(&factory, move || {
            let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
            for b in list {
                let parameters = BTreeMap::from([
                    ("callLegId".to_string(), Value::string(&b.leg)),
                    (
                        "generation".to_string(),
                        Value::I64(i64::try_from(b.generation).unwrap_or(0)),
                    ),
                ]);
                if let Err((_, message)) = call_service(RELEASE_SERVICE, parameters) {
                    tracing::warn!("call leg {} connection not released: {message}", b.leg);
                }
            }
            Ok(())
        })
        .await;
        if let Err(err) = released {
            tracing::warn!("call connections not released: {}", err.message());
        }
    });
}

/// A reply of the edge node `edge`'s media driver for a socket here (plans/archive/Edge-Node.md §5.4, E7), from the link. A
/// compromised edge node must not reach any socket of this server, so it is delivered only to a socket that bound a
/// leg of that call whose media is on `edge`: the frame names the call (`callSessionId`, topic `rtc:<call>`) and the
/// leg (`to`, else `callLegId`), and the message targets this node.
#[cfg_attr(not(feature = "edge"), allow(dead_code))]
pub(crate) fn deliver_edge_reply(edge: &str, message: &TopicMessage) -> Result<(), String> {
    let Some(factory) = lock(factory_ref()).upgrade() else {
        return Err("the server is stopping".to_string());
    };
    if edge.is_empty() || !moqui_core::cluster::for_this_member(&factory, message) {
        return Err("a reply for another node".to_string());
    }
    let body = &message.body;
    let (Some(socket), Some(frame)) = (body.get("socketId").and_then(Json::as_u64), body.get("frame")) else {
        return Err("a reply without its socket or frame".to_string());
    };
    let text = |k: &str| frame.get(k).and_then(Json::as_str).unwrap_or_default().to_string();
    let call = text("callSessionId");
    let leg = frame
        .get("to")
        .and_then(Json::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| text("callLegId"));
    if call.is_empty() || leg.is_empty() || text("topic") != format!("rtc:{call}") {
        return Err("a reply that names no call and leg".to_string());
    }
    let bound = lock(bindings()).get(&socket).is_some_and(|list| {
        list.iter()
            .any(|b| b.call == call && b.leg == leg && b.media_node == edge)
    });
    if !bound {
        return Err(format!(
            "no socket here bound leg {leg} of call {call} with its media on the edge node"
        ));
    }
    note_stage(socket, frame);
    super::push_to_socket(socket, frame.to_string());
    Ok(())
}

/// A message on `rtc-signal` for this node: a frame for the media here, a reply for a socket here, or a control
/// message of the call services. The room of a call whose message came over an edge link is keyed by that node
/// (`moqui_core::edge::media::room_key`); this node's own and its cluster's keep the call id.
fn deliver_signal(message: &TopicMessage) {
    let Some(factory) = lock(factory_ref()).upgrade() else {
        return;
    };
    if !moqui_core::cluster::for_this_member(&factory, message) {
        return;
    }
    let body = &message.body;
    let text = |k: &str| body.get(k).and_then(Json::as_str).unwrap_or_default().to_string();
    // a paired node's call (its message came over its link, E12) has a room of its own: the call ids are another
    // database's
    let room = moqui_core::edge::media::room_key(moqui_core::edge::signal::link_node(body), &text("callSessionId"));
    match body.get("kind").and_then(Json::as_str) {
        Some("reply") => {
            if let (Some(socket), Some(frame)) = (body.get("socketId").and_then(Json::as_u64), body.get("frame")) {
                note_stage(socket, frame);
                super::push_to_socket(socket, frame.to_string());
            }
        }
        Some("frame") => {
            let route = Route {
                node: text("origin"),
                socket_id: body.get("socketId").and_then(Json::as_u64).unwrap_or(0),
            };
            let command = Command::Frame {
                route,
                room: room.clone(),
                leg: text("callLegId"),
                generation: body.get("generation").and_then(Json::as_u64).unwrap_or(0),
                origin: text("originNode"),
                frame: body.get("frame").cloned().unwrap_or(Json::Null),
            };
            if let Err(code) = crate::rtc::command(command) {
                tracing::debug!("call frame for {} not taken: {code}", text("callSessionId"));
            }
        }
        // W7: the SFU of another media node of the room, about their relay link
        Some("relay") => {
            let message = body
                .get("message")
                .cloned()
                .map(serde_json::from_value::<moqui_rtc::RelayMessage>);
            let Some(Ok(message)) = message else {
                tracing::debug!("call relay message for {} not read", text("callSessionId"));
                return;
            };
            let command = Command::Relay {
                room: room.clone(),
                from: text("from"),
                message: Box::new(message),
            };
            if let Err(code) = crate::rtc::command(command) {
                tracing::debug!("call relay message for {} not taken: {code}", text("callSessionId"));
            }
        }
        Some("roomFrame") => {
            let notice = body
                .get("notice")
                .and_then(Json::as_str)
                .and_then(crate::rtc::NoticeKind::parse)
                .map(|kind| (kind, body.get("keep").and_then(Json::as_bool).unwrap_or(false)));
            let command = Command::RoomFrame {
                room: room.clone(),
                from: text("from"),
                except: body.get("except").and_then(Json::as_str).map(str::to_string),
                frame: body.get("frame").cloned().unwrap_or(Json::Null),
                notice,
            };
            if let Err(code) = crate::rtc::command(command) {
                tracing::debug!("call room frame for {} not taken: {code}", text("callSessionId"));
            }
        }
        Some("control") => {
            let command = match body.get("action").and_then(Json::as_str) {
                Some("stage") => Command::Stage {
                    room: room.clone(),
                    frame: json!({"rtc":"stage", "stage":body["stage"], "revision":body["revision"], "shareModeEnumId":body["shareModeEnumId"]}),
                },
                Some("closeLeg") => Command::CloseLeg {
                    room: room.clone(),
                    leg: text("callLegId"),
                },
                Some("closeRoom") => Command::CloseRoom { room: room.clone() },
                Some("link") => Command::Link {
                    room: room.clone(),
                    origin: text("originNodeId"),
                },
                // captions run beside the driver, not in it (rtc/captions.rs)
                Some("startCaptions") => {
                    let options = crate::rtc::captions::StartOptions {
                        user_id: Some(text("userId")).filter(|id| !id.is_empty()),
                        provider_label: text("provider"),
                        local: body.get("local").and_then(Json::as_bool).unwrap_or(false),
                        assist: body.get("assist").and_then(Json::as_bool).unwrap_or(false),
                        assist_live: body.get("assistLive").and_then(Json::as_bool).unwrap_or(false),
                        watch: (body["assistWatch"] == true).then(|| {
                            let legs = body["watchLegs"].as_array().into_iter().flatten();
                            legs.filter_map(Json::as_str).map(str::to_string).collect()
                        }),
                        keep: body.get("keep").and_then(Json::as_bool).unwrap_or(false),
                        transcript: body
                            .get("transcript")
                            .filter(|transcript| transcript.is_object())
                            .cloned(),
                    };
                    crate::rtc::captions::start(&factory, &room, options);
                    return;
                }
                Some("stopCaptions") => {
                    crate::rtc::captions::stop(&room);
                    return;
                }
                // a voice agent's leg runs beside the driver too (rtc/agent.rs)
                Some("startAgent") => {
                    let list = |name: &str| {
                        body.get(name).and_then(Json::as_array).map(|items| {
                            items
                                .iter()
                                .filter_map(Json::as_str)
                                .map(str::to_string)
                                .collect::<Vec<_>>()
                        })
                    };
                    let options = crate::rtc::agent::StartOptions {
                        call: text("callSessionId"),
                        leg: text("callLegId"),
                        event_service: Some(text("eventService")).filter(|name| !name.is_empty()),
                        session: body
                            .get("session")
                            .and_then(Json::as_object)
                            .cloned()
                            .unwrap_or_default(),
                        events: list("events"),
                        room_events: list("roomEvents"),
                        user: Some(text("userId")).filter(|id| !id.is_empty()),
                    };
                    if !options.leg.is_empty() {
                        crate::rtc::agent::start(&factory, &room, options);
                    }
                    return;
                }
                Some("agentMessage") => {
                    if let Some(message) = body.get("message").filter(|m| m.is_object()) {
                        if let Err(code) = crate::rtc::agent::send(&room, &text("callLegId"), message) {
                            tracing::debug!("call agent message for {} not sent: {code}", text("callLegId"));
                        }
                    }
                    return;
                }
                Some("stopAgent") => {
                    crate::rtc::agent::stop(&room, &text("callLegId"));
                    return;
                }
                Some("recording") => {
                    crate::rtc::recorder::control(&factory, body);
                    return;
                }
                // Assist asks the page of the leg whose screen is shared for a picture, or every leg is told that it looked
                // (CallAssistLook.js; docs/ai/Assist.md, A shared screen)
                Some("assistLook") => {
                    let frame = body.get("frame").cloned().unwrap_or(Json::Null);
                    if frame["action"] == "looks" {
                        // the looks so far, kept for the legs that join later
                        Command::RoomNotice {
                            room: room.clone(),
                            kind: crate::rtc::NoticeKind::AssistLooks,
                            frame,
                            keep: true,
                        }
                    } else {
                        Command::ToRoom {
                            room: room.clone(),
                            frame,
                        }
                    }
                }
                // the Assist presenter's notice to every leg, kept for later ones until it ends, and whether guests get
                // its video (plans/archive/Assist-Presenter.md §2.10)
                Some("presenterNotice") => {
                    let guests = Command::PresenterGuests {
                        room: room.clone(),
                        guests: body.get("guestsView").and_then(Json::as_bool).unwrap_or(false),
                    };
                    if let Err(code) = crate::rtc::command(guests) {
                        tracing::debug!("the presenter's guests for {room} not set: {code}");
                    }
                    let frame = body.get("frame").cloned().unwrap_or(Json::Null);
                    let keep = frame["state"] != "ended";
                    Command::RoomNotice {
                        room: room.clone(),
                        kind: crate::rtc::NoticeKind::Presenter,
                        frame,
                        keep,
                    }
                }
                _ => return,
            };
            if let Err(code) = crate::rtc::command(command) {
                tracing::debug!("call control for {} not taken: {code}", text("callSessionId"));
            }
        }
        _ => {}
    }
}

/// Subscribes to `rtc-signal` and starts the heartbeat of this server's bound legs.
pub(crate) fn install(factory: &Arc<ExecutionContextFactory>, mut shutdown: tokio::sync::watch::Receiver<bool>) {
    *lock(factory_ref()) = Arc::downgrade(factory);
    if SIGNAL.get().is_none() {
        match moqui_core::notify::subscribe(RTC_SIGNAL, Arc::new(deliver_signal)) {
            Ok(subscription) => {
                let _ = SIGNAL.set(subscription);
            }
            Err(err) => tracing::error!("calls: the rtc-signal topic was not subscribed: {}", err.message()),
        }
    }
    let factory = Arc::clone(factory);
    tokio::spawn(async move {
        let mut every = tokio::time::interval(HEARTBEAT_EVERY);
        loop {
            tokio::select! {
                _ = every.tick() => {}
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
            }
            let list: Vec<Value> = lock(bindings())
                .values()
                .flatten()
                .map(|b| moqui_lib::json::from_json(&json!({"callLegId": b.leg, "generation": b.generation})))
                .collect();
            if list.is_empty() {
                continue;
            }
            let beat = super::on_pool(&factory, move || {
                let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
                call_service(
                    HEARTBEAT_SERVICE,
                    BTreeMap::from([("connectionList".to_string(), Value::List(list))]),
                )
                .map(|_| ())
                .map_err(|(_, message)| moqui_core::context::Error::new(message))
            })
            .await;
            if let Err(err) = beat {
                tracing::warn!("call connections not kept alive: {}", err.message());
            }
        }
    });
}

// ---------- the guest socket (W3) ----------

/// The call and leg a guest's socket may signal for, and its credential.
struct GuestScope {
    call: String,
    leg: String,
    credential: String,
}

/// `GET /callws`: the socket of a guest's page (the /call/<token> page), with no session. Its first frame is
/// `{rtc: 'guestAuth', credential}`, within 5 seconds; the credential (from `join#AsGuest`) is checked with
/// `get#GuestState` and names one call and leg. After that the socket takes only `rtc` frames of that call and leg:
/// no topics, no co-editing, nothing else. The credential is checked again every 30 seconds; when it no longer works
/// (revoked, expired, the guest denied or removed) the page is told the call ended and the socket closes. At most
/// [`MAX_GUEST_WAITING`] sockets on a node wait for their credential, [`GUEST_WAITING_PER_SOURCE`] of them from one
/// client address (SEC-COM-04); another is answered 503. A socket refused for its first frame (none, not a credential,
/// or one that does not work) counts as a failed sign-in of its client for web protection.
/// Adds `/callws` to the routes.
pub(crate) fn guest_route(app: axum::Router<Arc<crate::http::HttpState>>) -> axum::Router<Arc<crate::http::HttpState>> {
    app.route("/callws", axum::routing::get(guest_upgrade).connect(guest_upgrade))
}

pub(crate) async fn guest_upgrade(
    ws: axum::extract::ws::WebSocketUpgrade,
    headers: axum::http::HeaderMap,
    site: super::RequestSite,
    crate::http::Closing(closing): crate::http::Closing,
    axum::extract::State(state): axum::extract::State<Arc<crate::http::HttpState>>,
) -> axum::response::Response {
    if !super::origin_allowed(&state.factory, &headers, &site, "call") {
        return crate::http::plain(403, "origin not allowed");
    }
    // a socket with no credential yet holds one of a few places until its first frame is checked (HL-027), a share of
    // them per client (SEC-COM-04)
    let client = site.client();
    let source = client.unwrap_or(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED));
    let Ok(waiting) = guest_waiting().take(source) else {
        return state.guard.unavailable("too many call sockets are waiting to sign in");
    };
    let factory = Arc::clone(&state.factory);
    let guard = Arc::clone(&state.guard);
    let failed = move || {
        if let Some(client) = client {
            guard.record(client, crate::guard::Event::AuthFailure);
        }
    };
    let board_limit = moqui_core::context::conf_env::setting_on(&state.factory, "board@max-update-bytes")
        .parse::<usize>()
        .unwrap_or(1 << 20);
    let frame_limit = MAX_FRAME.max(board_limit.saturating_mul(4) / 3 + 4096);
    // the socket closes with the listener it came over, or with the process when it came over none
    ws.max_message_size(frame_limit)
        .max_frame_size(frame_limit)
        .on_upgrade(move |socket| run_guest(socket, factory, closing, waiting, failed))
}

/// The guest sockets on this node that may wait for their credential at once, and those of one client address.
const MAX_GUEST_WAITING: usize = 64;
const GUEST_WAITING_PER_SOURCE: usize = 4;

/// The places of guest sockets on this node whose credential is not checked yet.
fn guest_waiting() -> &'static moqui_lib::source_guard::SourceSlots {
    static WAITING: OnceLock<moqui_lib::source_guard::SourceSlots> = OnceLock::new();
    WAITING.get_or_init(|| moqui_lib::source_guard::SourceSlots::new(MAX_GUEST_WAITING, GUEST_WAITING_PER_SOURCE))
}

/// The guest's state by credential: (admission, callSessionId, callLegId), or None when the check could not run.
async fn guest_state(factory: &Arc<ExecutionContextFactory>, credential: &str) -> Option<(String, String, String)> {
    let parameters = BTreeMap::from([("credential".to_string(), Value::string(credential))]);
    let out = as_who(factory, &Who::Guest(credential.to_string()), move || {
        Ok(call_service(GUEST_STATE_SERVICE, parameters))
    })
    .await;
    let out = match out {
        Ok(Ok(out)) => out,
        _ => return None,
    };
    let text = |k: &str| out.get(k).map(to_plain_string).unwrap_or_default();
    Some((text("admission"), text("callSessionId"), text("callLegId")))
}

async fn run_guest(
    mut socket: axum::extract::ws::WebSocket,
    factory: Arc<ExecutionContextFactory>,
    mut shutdown: tokio::sync::watch::Receiver<bool>,
    waiting: moqui_lib::source_guard::SourceSlot,
    failed: impl FnOnce(),
) {
    use axum::extract::ws::Message;
    let first = tokio::time::timeout(GUEST_AUTH_WAIT, socket.recv()).await;
    let credential = match first {
        Ok(Some(Ok(Message::Text(text)))) if text.len() <= 4096 => serde_json::from_str::<Json>(&text)
            .ok()
            .filter(|f| f.get("rtc").and_then(Json::as_str) == Some("guestAuth"))
            .and_then(|f| f.get("credential").and_then(Json::as_str).map(str::to_string))
            .filter(|c| !c.is_empty() && c.len() <= 100),
        _ => None,
    };
    let Some(credential) = credential else {
        failed();
        return refuse_guest(socket, "badRequest").await;
    };
    let Some((admission, call, leg)) = guest_state(&factory, &credential).await else {
        return refuse_guest(socket, "unavailable").await;
    };
    if !matches!(admission.as_str(), "admitted" | "waiting") || call.is_empty() || leg.is_empty() {
        failed();
        return refuse_guest(socket, "notFound").await;
    }
    drop(waiting);
    let (tx, mut rx) = tokio::sync::mpsc::channel(super::SOCKET_QUEUE);
    let id = super::NEXT_SOCKET.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    // a guest is no user: its id matches no notification's recipients, and it has no topics
    let slot = Arc::new(Slot {
        id,
        user_id: format!("guest:{call}:{leg}"),
        session_id: "guest".to_string(),
        topics: Mutex::default(),
        tx,
        overflow: tokio::sync::Notify::new(),
        latest: super::room::Latest::default(),
        voice: super::room::OfSlot::default(),
    });
    super::register(&slot);
    for old in past_guest_sockets(&slot.user_id) {
        old.overflow.notify_one();
    }
    let scope = GuestScope {
        call: call.clone(),
        leg: leg.clone(),
        credential: credential.clone(),
    };
    let meeting = moqui_collab::Meeting {
        call_id: call.clone(),
        leg_id: leg.clone(),
        credential: Some(credential.clone()),
        user_id: String::new(),
    };
    let authed = json!({"topic": format!("rtc:{call}"), "rtc": "guestAuthed", "callSessionId": call, "callLegId": leg,
        "admission": admission});
    let mut open = super::send_within(&mut socket, Message::Text(authed.to_string().into())).await;
    let mut check = tokio::time::interval(GUEST_CHECK);
    check.tick().await;
    let mut ping = tokio::time::interval(super::PING_EVERY);
    ping.tick().await;
    while open {
        tokio::select! {
            biased;
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
            }
            () = slot.overflow.notified() => break,
            _ = check.tick() => {
                let still = guest_state(&factory, &scope.credential).await;
                if !matches!(still, Some((ref a, _, _)) if a == "admitted" || a == "waiting") {
                    let ended = json!({"topic": format!("rtc:{}", scope.call), "rtc": "ended", "callSessionId": scope.call,
                        "callLegId": scope.leg, "reason": "removed"});
                    let _ = super::send_within(&mut socket, Message::Text(ended.to_string().into())).await;
                    break;
                }
            }
            incoming = socket.recv() => match incoming {
                Some(Ok(Message::Text(text))) => {
                    if !super::collab::handle(&factory, &slot, &text, Some(&meeting)).await {
                        guest_frame(&factory, &slot, &scope, &text);
                    }
                }
                Some(Ok(Message::Ping(payload))) => open = super::send_within(&mut socket, Message::Pong(payload)).await,
                Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
            push = rx.recv() => {
                let Some(push) = push else { break };
                if super::collab::may_deliver(&slot, &push.text, true) {
                    open = super::send_within(&mut socket, Message::Text(push.text.into())).await;
                }
            }
            _ = ping.tick() => open = super::send_within(&mut socket, Message::Ping(Vec::new().into())).await,
        }
    }
    super::collab::socket_closed(&factory, id);
    super::unregister(id);
    socket_closed(&factory, id);
}

/// The oldest sockets of a guest past [`MAX_GUEST_SOCKETS`].
fn past_guest_sockets(user_id: &str) -> Vec<Arc<Slot>> {
    let sockets = lock(super::sockets());
    let Some(ids) = sockets.by_user.get(user_id) else {
        return Vec::new();
    };
    let past = ids.len().saturating_sub(MAX_GUEST_SOCKETS);
    ids[..past]
        .iter()
        .filter_map(|id| sockets.by_id.get(id).cloned())
        .collect()
}

/// Tells a guest's page its link does not work, and closes the socket.
async fn refuse_guest(mut socket: axum::extract::ws::WebSocket, code: &str) {
    use axum::extract::ws::{CloseFrame, Message};
    let frame = json!({"rtc": "error", "code": code, "message": "this link no longer works"});
    let _ = super::send_within(&mut socket, Message::Text(frame.to_string().into())).await;
    let _ = super::send_within(
        &mut socket,
        Message::Close(Some(CloseFrame {
            code: 1008,
            reason: "refused".into(),
        })),
    )
    .await;
}

/// A guest's frame: only `rtc` frames of its own call and leg.
fn guest_frame(factory: &Arc<ExecutionContextFactory>, slot: &Arc<Slot>, scope: &GuestScope, text: &str) {
    if text.len() > MAX_FRAME {
        return;
    }
    let Ok(frame) = serde_json::from_str::<Json>(text) else {
        return;
    };
    let Some(op) = frame.get("rtc").and_then(Json::as_str).map(str::to_string) else {
        return;
    };
    let id = frame.get("id").cloned().unwrap_or(Json::Null);
    let call = frame.get("callSessionId").and_then(Json::as_str).unwrap_or_default();
    let leg = frame.get("callLegId").and_then(Json::as_str).unwrap_or_default();
    if call != scope.call || leg != scope.leg {
        error(
            slot,
            &scope.call,
            &scope.leg,
            &id,
            "notAllowed",
            "a guest signals only for their own call",
        );
        return;
    }
    if !within_rate(&slot.user_id, &scope.call, &scope.leg, &op) {
        return rate_error(slot, &scope.call, &scope.leg, &id);
    }
    let who = Who::Guest(scope.credential.clone());
    match op.as_str() {
        "join" => join(factory, slot, who, scope.call.clone(), scope.leg.clone(), id, frame),
        "leave" => leave(factory, slot, who, scope.call.clone(), scope.leg.clone(), id, frame),
        _ => match bound(slot.id, &scope.call, &scope.leg) {
            Some(binding) if op == "stage" => change_stage(factory, slot, who, binding, id, frame),
            // a guest's page sees the presenter's screen as video: it never follows nor presents one
            Some(binding) if op == "follow" && !may_present(true, &binding) => follow_error(
                slot,
                &scope.call,
                &scope.leg,
                &id,
                "notAllowed",
                "A guest's page does not follow screens",
            ),
            Some(binding) => forward(factory, slot, &binding, &id, frame),
            None => error(
                slot,
                &scope.call,
                &scope.leg,
                &id,
                "notJoined",
                "join the call on this connection first",
            ),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::{keep, Binding, MAX_BINDINGS};

    /// A page that joins with its candidates and tracks, chooses layers and joins again is within a leg's rates; past
    /// them its frames wait, and another leg's do not.
    #[test]
    fn a_legs_joins_and_media_frames_have_a_rate_of_their_own() {
        let take_as = |user: &str, leg: &str, op: &str, times: usize| {
            (0..times).filter(|_| super::within_rate(user, "rate", leg, op)).count()
        };
        let take = |leg: &str, op: &str, times: usize| take_as("rate-ann", leg, op, times);
        for _ in 0..3 {
            assert_eq!(take("a", "join", 1), 1);
            assert_eq!(take("a", "candidate", 40), 40);
            assert_eq!(take("a", "publish", 3), 3);
            assert_eq!(take("a", "subscribe", 100), 100);
        }
        assert!(take("a", "join", 40) <= super::JOINS_A_MINUTE as usize);
        assert_eq!(take("b", "join", 5), 5);
        // each user's joins of a leg are their own count, and so are their leaves
        assert_eq!(take_as("rate-bob", "a", "join", 1), 1);
        assert_eq!(take("a", "leave", 5), 5);
        assert!(take("a", "leave", 100) <= super::USER_LEAVES_A_MINUTE as usize);
        assert_eq!(take_as("rate-bob", "b", "leave", 1), 1);
    }

    /// A guest's newest sockets stay: their page's, after its connection was lost and came back.
    #[test]
    fn a_guests_newest_sockets_stay_open() {
        let user = "guest:sockets:leg";
        let (tx, _rx) = tokio::sync::mpsc::channel(1);
        let ids: Vec<u64> = (0..=super::MAX_GUEST_SOCKETS)
            .map(|_| {
                let id = super::super::NEXT_SOCKET.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                super::super::register(&std::sync::Arc::new(super::Slot {
                    id,
                    user_id: user.to_string(),
                    session_id: "guest".to_string(),
                    topics: Default::default(),
                    tx: tx.clone(),
                    overflow: tokio::sync::Notify::new(),
                    latest: crate::notws::room::Latest::default(),
                    voice: crate::notws::room::OfSlot::default(),
                }));
                id
            })
            .collect();
        let past: Vec<u64> = super::past_guest_sockets(user).iter().map(|slot| slot.id).collect();
        assert_eq!(past, ids[..1]);
        super::super::unregister(ids[0]);
        assert!(super::past_guest_sockets(user).is_empty());
        for id in ids {
            super::super::unregister(id);
        }
    }

    fn binding(call: &str, leg: &str, generation: u64) -> Binding {
        Binding {
            call: call.to_string(),
            leg: leg.to_string(),
            generation,
            media_node: "n1".to_string(),
            origin_node: "n1".to_string(),
            direct: false,
            member_screen: false,
            follow_presenter: false,
            stage_revision: 0,
        }
    }

    /// A page that took call after call (each ended with no leave from it) is never refused its next: the oldest
    /// binding goes; binding a leg again replaces its own.
    #[test]
    fn a_socket_keeps_its_newest_bindings() {
        let mut list = Vec::new();
        for n in 0..MAX_BINDINGS {
            assert!(keep(&mut list, binding(&format!("c{n}"), &format!("l{n}"), 1), &[]).is_none());
        }
        assert!(
            keep(&mut list, binding("c1", "l1", 2), &[]).is_none(),
            "the same leg again"
        );
        assert_eq!(list.len(), MAX_BINDINGS);
        // the page's call on hold (c0, the oldest) stays: the oldest other goes
        let evicted = keep(&mut list, binding("c9", "l9", 1), &["l0".to_string()]).expect("the oldest other goes");
        assert_eq!((evicted.call.as_str(), evicted.leg.as_str()), ("c2", "l2"));
        assert_eq!(list.len(), MAX_BINDINGS);
        assert!(list.iter().any(|b| b.call == "c0"), "the held call's binding is kept");
        assert!(list.iter().any(|b| b.call == "c1" && b.generation == 2));
        assert_eq!(list.last().map(|b| b.call.as_str()), Some("c9"));
        let next = keep(&mut list, binding("c8", "l8", 1), &[]).expect("with nothing kept, the oldest");
        assert_eq!(next.call, "c0");
    }

    /// Only the member page whose leg holds the follow stage sends its screen, learnt from the stage frames the
    /// socket is sent (an older revision changes nothing); a guest's page never does.
    #[test]
    fn only_the_follow_presenters_member_page_sends_its_screen() {
        use serde_json::json;
        const SLOT: u64 = u64::MAX - 7;
        let mut mine = binding("fc", "me", 1);
        mine.member_screen = true;
        super::lock(super::bindings()).insert(SLOT, vec![mine]);
        let now = || super::bound(SLOT, "fc", "me").unwrap();
        let stage = |revision: u64, leg: &str| {
            json!({"rtc":"stage","callSessionId":"fc","to":"me","revision":revision,
                "stage":{"kind":"follow","callLegId":leg}})
        };
        assert!(!super::may_present(false, &now()), "no stage yet");
        super::note_stage(SLOT, &stage(3, "me"));
        assert!(super::may_present(false, &now()));
        assert!(!super::may_present(true, &now()), "never a guest's page");
        super::note_stage(SLOT, &stage(2, "other"));
        assert!(super::may_present(false, &now()), "an older stage frame is ignored");
        super::note_stage(SLOT, &stage(4, "other"));
        assert!(!super::may_present(false, &now()), "another leg presents now");
        super::note_stage(
            SLOT,
            &json!({"rtc":"ack","callSessionId":"fc","callLegId":"me","revision":5,
                "stage":{"kind":"follow","callLegId":"me"}}),
        );
        assert!(super::may_present(false, &now()), "the answer to its own take");
        let mut other = now();
        other.member_screen = false;
        assert!(!super::may_present(false, &other), "not a member's page");
        super::lock(super::bindings()).remove(&SLOT);
    }
}
