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

//! The two Rust parts of `org.moqui.chat.ChatServices` (no Java counterpart; the rest are scripts in
//! `framework/service/org/moqui/chat/ChatServices.xml`):
//!
//! - `push#Signal` sends a chat event or signal to users as a NotificationMessage that is not persisted and shows no
//!   alert, on a chat topic (`chatRoom:<id>`, `chatUser:<userId>` or `userStatus`), after the caller's transaction
//!   commits (a rollback sends nothing). The notification socket delivers it only to those users.
//! - `check#RecordVisible` asks the service the user's qapps theme names in `STRT_RECORD_VISIBLE_SERVICE` whether the
//!   current user may see a record, so a user who is not a member may read and join the room bound to it. The framework
//!   cannot read an app's records; IronStone BOSS points the theme value at Mantle's
//!   `mantle.party.CommunicationServices.get#RecordLinkInfo`, which takes `checkOnly` and answers `recordVisible`, and
//!   `recordTypeKnown` false for a type of record it has no rule for at all.
//!   `FileServices.check#RecordPaths` asks it too, for the record folders of a records drive. With `userId` (honored
//!   only with authorization disabled, as `get#RoomAccess` has it) it asks for another user: the hook of that user's
//!   theme runs as that user, with authorization on, in an execution context of its own on this thread (so in the
//!   caller's transaction), and the caller's user is untouched. `send#Message` asks so for a mentioned user who is not a
//!   member of a record room.
//!
//!   The hook is called in the caller's transaction (a record made earlier in it is seen), so with `checkOnly` it must
//!   answer without adding an error: an error in a service call marks the transaction rollback-only even when its
//!   errors are taken back (`call_tolerant`), and the caller's work would then roll back at its commit.
//! - `get#ExternalUsers` names the users of a list who hold the framework permission `EXTERNAL_USER`
//!   ([`crate::user::EXTERNAL_USER`]: a client contact and other outside users), whom the chat and drive services keep
//!   out of record rooms, record folders and others' presence.
//! - `get#GuardedUsers` names the users of a list around whom no agent, captions or transcript may be
//!   ([`crate::user::no_models_around`]).
//! - `get#ModelsRefused` of `org.moqui.llm.ModelGatewayServices` answers whether no model works for a user
//!   ([`crate::user::models_refused`]), for a script that asks a model by a way of its own.
//! - `find#OutsideRooms` names the rooms of a list that agents keep out of ([`rooms_without_agents`]): those people from
//!   outside the organization are in or get, and those a guarded account is in.
//! - `forget#UserNames` of `org.moqui.ui.WatchServices`, for a block written or lifted.
//!
//! An external user: `check#RecordVisible` answers false for them before any hook is asked (so no record room is read,
//! joined or mentioned into, and no records drive folder is reached, whatever the app says), and `push#Signal` drops
//! them from a record room's pushes. The presence of other users is kept from every outside account
//! ([`crate::user::is_outside_account`]: an external user, or one in no group besides `ALL_USERS`). A failure to read
//! whether a user is external, or outside, counts as that.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::{Arc, Mutex, Weak};

use indexmap::IndexMap;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::{is_empty, to_plain_string, Value};
use moqui_lib::sync::lock;

use crate::context::{ExecutionContext, ExecutionContextFactory};
use crate::entity::{Condition, EntityFacade};
use crate::screen::sri::{theme_resource_values, user_theme_id, DEFAULT_QUASAR_THEME, QUASAR_THEME_TYPE};
use crate::user::KeptFrom;

pub(in crate::service) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, push_signal)?;
    rust_service!(map, check_record_visible)?;
    rust_service!(map, get_external_users)?;
    rust_service!(map, get_guarded_users)?;
    rust_service!(map, get_models_refused)?;
    rust_service!(map, find_outside_rooms)?;
    rust_service!(map, get_refused_users_as)?;
    rust_service!(map, forget_user_names)?;
    Ok(())
}

/// `forget#UserNames`: what the two users are told of each other is asked anew ([`crate::watch::names::forget`]), once the
/// caller's transaction commits, and at once for what it reads meanwhile.
fn forget_user_names(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let (Some(one), Some(other)) = (text(parameters, "userId"), text(parameters, "otherUserId")) else {
        return Ok(BTreeMap::new());
    };
    let forget = move || crate::watch::names::forget(&one, &other);
    match facade.default_transactions() {
        Ok(tx) if tx.in_transaction() => {
            forget();
            if let Err(err) = tx.on_commit(forget) {
                tracing::warn!("Could not wait for the commit to forget what two users are told of each other: {err}");
            }
        }
        _ => forget(),
    }
    Ok(BTreeMap::new())
}

/// The topics a chat push may go out on: a room's events and signals, a user's room list, and presence.
const ROOM_TOPIC: &str = "chatRoom:";
const USER_TOPIC: &str = "chatUser:";
/// In place of a topic: each user of the push on their own, `chatUser:<userId>`.
const EACH_USER: &str = "chatUser";
const STATUS_TOPIC: &str = "userStatus";
/// The bridge the people of other XMPP servers are on (`XmppFederation.js`).
const XMPP_FEDERATION: &str = "XMPP_FEDERATION";
/// The theme value that names the record visibility service.
const RECORD_VISIBLE: &str = "STRT_RECORD_VISIBLE_SERVICE";

fn text(parameters: &BTreeMap<String, Value>, key: &str) -> Option<String> {
    parameters
        .get(key)
        .filter(|value| !is_empty(value))
        .map(to_plain_string)
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

fn add_error(message: &str) {
    ExecutionContext::with_current(|ec| ec.message().add_error(message));
}

/// Whether `topic` is one a chat push may use: `chatRoom:<id>`, `chatUser:<userId>` or `userStatus`.
pub(crate) fn chat_topic(topic: &str) -> bool {
    let named = |prefix: &str| {
        topic
            .strip_prefix(prefix)
            .is_some_and(|rest| !rest.is_empty() && !rest.contains(char::is_whitespace))
    };
    topic == STATUS_TOPIC || named(ROOM_TOPIC) || named(USER_TOPIC)
}

/// `push#Signal`: send `message` to the users of `userIdList` on `topic` (`chatUser`: each on their own topic), not
/// persisted and with no alert. In a transaction the send waits for the commit, so a rolled back event is never pushed;
/// it returns at once. It is refused where nothing may be sent (the read fence, a tool of one document), here and not at
/// the commit; a sim, whose commit is none, pushes nothing, as it queues no async call.
pub(super) fn push_signal(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let Some(topic) = text(parameters, "topic").filter(|topic| topic == EACH_USER || chat_topic(topic)) else {
        add_error("A chat push goes on a chatRoom:, chatUser: or userStatus topic");
        return Ok(BTreeMap::new());
    };
    let users = super::shell::user_ids(parameters.get("userIdList"));
    if users.is_empty() || facade.sim_active() {
        return Ok(BTreeMap::new());
    }
    crate::entity::fence::check_effect(crate::entity::fence::Effect::Notify, &topic)?;
    let message = match parameters.get("message") {
        Some(Value::Map(map)) => map.clone(),
        _ => IndexMap::default(),
    };
    let users = without_external(facade, &topic, &message, users);
    if users.is_empty() {
        return Ok(BTreeMap::new());
    }
    let factory = ExecutionContext::with_current(|ec| Arc::downgrade(ec.factory()));
    let send = move || {
        if topic != EACH_USER {
            return send_push(factory.as_ref(), &topic, &users, message);
        }
        for user in &users {
            let own = format!("{USER_TOPIC}{user}");
            send_push(factory.as_ref(), &own, std::slice::from_ref(user), message.clone());
        }
    };
    match facade.default_transactions() {
        Ok(tx) if tx.in_transaction() => {
            // the closure is kept until the commit; a failure to register sends now
            let pending = Arc::new(Mutex::new(Some(send)));
            let held = Arc::clone(&pending);
            let registered = tx.on_commit(move || {
                if let Some(send) = lock(&held).take() {
                    send();
                }
            });
            if let Err(err) = registered {
                tracing::error!("Could not wait for the commit to push a chat signal, pushing now: {err}");
                if let Some(send) = lock(&pending).take() {
                    send();
                }
            }
        }
        _ => send(),
    }
    Ok(BTreeMap::new())
}

/// The recipients of a push less those from outside who may not have it: on `userStatus` an outside account
/// ([`crate::user::is_outside_account`]) hears only of itself (no other user's presence), and on `chatRoom:<id>` of a room
/// bound to a record (or that cannot be read) no external user ([`crate::user::is_external_user`]) hears anything. The services keep them out of such rooms;
/// this holds for a member row made before, or by a path that did not ask.
fn without_external(
    facade: &EntityFacade,
    topic: &str,
    message: &moqui_lib::object::ValueMap,
    users: Vec<String>,
) -> Vec<String> {
    if topic == STATUS_TOPIC {
        let about = message.get("userId").map(to_plain_string).unwrap_or_default();
        return users
            .into_iter()
            .filter(|user| *user == about || !crate::user::is_outside_account(user))
            .collect();
    }
    let Some(room_id) = topic.strip_prefix(ROOM_TOPIC) else {
        return users;
    };
    if !users.iter().any(|user| crate::user::is_external_user(user)) {
        return users;
    }
    let record_room = {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        match facade
            .find("moqui.chat.ChatRoom")
            .and_then(|find| find.eq("chatRoomId", Value::string(room_id)).one())
        {
            Ok(Some(room)) => record_room(&room),
            Ok(None) => true,
            Err(err) => {
                tracing::error!(
                    "Could not read chat room {room_id} for its push, leaving its external users out: {err}"
                );
                true
            }
        }
    };
    if !record_room {
        return users;
    }
    users
        .into_iter()
        .filter(|user| !crate::user::is_external_user(user))
        .collect()
}

/// Whether a chat room is bound to a record: a record room by type or visibility, or one with a record.
fn record_room(room: &crate::entity::EntityValue) -> bool {
    let field = |name: &str| room.get(name).map(to_plain_string).unwrap_or_default();
    field("roomTypeEnumId") == "CrtRecord"
        || field("visibilityEnumId") == "CrvRecord"
        || !field("recordEntityName").is_empty()
}

/// `get#ExternalUsers`: the users of `userIdList` (the current user when empty) who hold `EXTERNAL_USER`, as
/// `externalUserIdList`, and `anyExternal`. A user whose rows cannot be read is counted external.
fn get_external_users(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let mut users = super::shell::user_ids(parameters.get("userIdList"));
    if users.is_empty() {
        users.extend(
            crate::user::current_user_id()
                .ok()
                .flatten()
                .filter(|id| !id.is_empty()),
        );
    }
    let external: Vec<Value> = users
        .iter()
        .filter(|user| crate::user::is_external_user(user))
        .map(Value::string)
        .collect();
    Ok(BTreeMap::from([
        ("anyExternal".to_string(), Value::Bool(!external.is_empty())),
        ("externalUserIdList".to_string(), Value::List(external)),
    ]))
}

/// `get#GuardedUsers`: the users of `userIdList` whose words may reach no model through others either
/// ([`crate::user::no_models_around`]), as `guardedUserIdList`, and `anyGuarded`. A user whose rows cannot be read is one.
fn get_guarded_users(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let guarded: Vec<Value> = super::shell::user_ids(parameters.get("userIdList"))
        .iter()
        .filter(|user| crate::user::no_models_around(user))
        .map(Value::string)
        .collect();
    Ok(BTreeMap::from([
        ("anyGuarded".to_string(), Value::Bool(!guarded.is_empty())),
        ("guardedUserIdList".to_string(), Value::List(guarded)),
    ]))
}

/// `get#ModelsRefused`: whether the models are refused to `userId`, else to the current user, for a text
/// ([`crate::user::models_refused`]). Nobody signed in is a job or the system, and is not refused.
fn get_models_refused(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let user = match parameters.get("userId").map(to_plain_string) {
        Some(user) if !user.is_empty() => user,
        _ => crate::user::current_user_id()?.unwrap_or_default(),
    };
    let refused = !user.is_empty() && crate::user::models_refused(&user, crate::user::ModelUse::Text);
    Ok(BTreeMap::from([("refused".to_string(), Value::Bool(refused))]))
}

/// `find#OutsideRooms`: the rooms of `chatRoomIdList` agents keep out of ([`rooms_without_agents`]): those with a guarded
/// account as `guardedRoomIdList`, the others, with outside people, as `outsideRoomIdList`.
fn find_outside_rooms(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let rooms = super::shell::user_ids(parameters.get("chatRoomIdList"));
    let kept = rooms_without_agents(facade, &rooms)?;
    let of = |why: KeptFrom| {
        let rooms = kept.iter().filter(|(_, kept)| **kept == why);
        Value::List(rooms.map(|(room, _)| Value::string(room)).collect())
    };
    Ok(BTreeMap::from([
        ("outsideRoomIdList".to_string(), of(KeptFrom::Outside)),
        ("guardedRoomIdList".to_string(), of(KeptFrom::Guarded)),
    ]))
}

/// The name the user of a conversation with someone on another XMPP server gave that contact, for a text that goes to
/// this user: the person's own row, which every user's texts read, has none (`get#ActorNames` with the room). None for an
/// actor of any other room, for which only the room's link is read, and when the name is not found: the caller has the
/// row's name or address.
pub fn contact_name(facade: &EntityFacade, room_id: &str, actor_id: &str) -> Option<String> {
    let linked = facade
        .find("moqui.chat.ChatRoomBridge")
        .and_then(|find| {
            find.eq("chatRoomId", Value::string(room_id))
                .eq("chatBridgeId", Value::string(XMPP_FEDERATION))
                .condition(Condition::is_null("thruDate"))
                .disable_authz()
                .list()
        })
        .inspect_err(|err| tracing::warn!("the link of room {room_id} was not read for a contact's name: {err}"))
        .ok()?;
    // user/jid: a conversation with one person; a room open to other servers has its own address alone
    let conversation = linked.iter().any(|row| {
        row.get("externalRoomId")
            .map(to_plain_string)
            .is_some_and(|key| key.contains('/'))
    });
    if !conversation {
        return None;
    }
    let options = super::call::CallOptions {
        disable_authz: true,
        ..Default::default()
    };
    let parameters = BTreeMap::from([
        ("chatRoomId".to_string(), Value::string(room_id)),
        (
            "chatActorIdList".to_string(),
            Value::List(vec![Value::string(actor_id)]),
        ),
    ]);
    // in a transaction of its own, its errors taken back: a text goes out with the row's name rather than not at all
    let named = super::optional::call("org.moqui.chat.ChatServices.get#ActorNames", parameters, &options);
    if let Some(failure) = &named.failure {
        tracing::warn!(
            "the contact's name in room {room_id} was not read: {}",
            failure.reason.as_deref().unwrap_or(failure.kind.name())
        );
    }
    let actors = match named.out?.remove("actorMap")? {
        Value::Map(actors) => actors,
        _ => return None,
    };
    let Some(Value::Map(actor)) = actors.get(actor_id) else {
        return None;
    };
    actor
        .get("name")
        .map(to_plain_string)
        .filter(|name| !name.trim().is_empty())
}

/// The rooms of `room_ids` that agents keep out of, and why: the one rule for all who ask (`find#AgentHiddenRooms`, the
/// chat agents and a call's assistant). Agents keep out of a room that people from outside the organization are in or get:
///
/// - a current member is from outside: an outside user ([`crate::user::is_external_user`]) or an outside actor (a member
///   with no user);
/// - or the room is linked now to a room, group or conversation of another network (a `ChatRoomBridge` with no
///   `thruDate`), from the link on and whichever way it goes: who is there is known here only once they write, and they
///   get what is said before that. The link of one member (`memberChatActorId`: a text member, or a radio that follows
///   the room, which may be a user's own) says nothing more than their membership does, and neither does a federated
///   room's own address (the bridge `XMPP_FEDERATION`), as the people of other servers are members from joining.
///
/// And of a room where a current member is a guarded account ([`crate::user::agents_kept_from`]), whose words would go to a
/// model. That is the reason of a room with both, as it is the stricter one: with outside people alone a call's presenter
/// still takes requests there.
///
/// # Errors
///
/// The rows cannot be read.
pub fn rooms_without_agents(
    facade: &EntityFacade,
    room_ids: &[String],
) -> Result<BTreeMap<String, KeptFrom>, LibError> {
    if room_ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let field = |row: &crate::entity::EntityValue, name: &str| row.get(name).map(to_plain_string).unwrap_or_default();
    let of_rooms = |entity: &str, current: Option<&str>| {
        let mut find = facade.find(entity)?.condition(Condition::is_in(
            "chatRoomId",
            room_ids.iter().map(Value::string).collect(),
        ));
        if let Some(ended) = current {
            find = find.condition(Condition::is_null(ended));
        }
        find.disable_authz().list()
    };
    let mut kept = BTreeMap::new();
    let mut federated = BTreeSet::new();
    for link in of_rooms("moqui.chat.ChatRoomBridge", Some("thruDate"))?.iter() {
        if !field(link, "memberChatActorId").is_empty() {
            continue;
        }
        let room_id = field(link, "chatRoomId");
        if field(link, "chatBridgeId") == XMPP_FEDERATION {
            federated.insert(room_id);
        } else {
            kept.insert(room_id, KeptFrom::Outside);
        }
    }
    if !federated.is_empty() {
        for room in of_rooms("moqui.chat.ChatRoom", None)?.iter() {
            let room_id = field(room, "chatRoomId");
            // a conversation with one person of another server, and not a room of ours open to other servers
            if federated.contains(&room_id) && field(room, "roomTypeEnumId") == "CrtExternal" {
                kept.insert(room_id, KeptFrom::Outside);
            }
        }
    }
    let mut known: BTreeMap<String, Option<KeptFrom>> = BTreeMap::new();
    for member in of_rooms("moqui.chat.ChatRoomMember", Some("leftDate"))?.iter() {
        let room_id = field(member, "chatRoomId");
        if kept.get(&room_id) == Some(&KeptFrom::Guarded) {
            continue;
        }
        let user_id = field(member, "userId");
        let why = if user_id.is_empty() {
            Some(KeptFrom::Outside)
        } else {
            *known
                .entry(user_id)
                .or_insert_with_key(|user_id| crate::user::agents_kept_from(user_id))
        };
        if let Some(why) = why {
            kept.insert(room_id, why);
        }
    }
    Ok(kept)
}

/// `ChatInviteServices.get#RefusedUsersAs` (plans/archive/Comms-Messaging.md §18.3 phase 17): `get#RefusedUsers` of `userIdList`
/// asked as `userId` (an invite link's maker), with authorization on, so a joiner the maker could not add (an app's
/// chat-target provider, an external maker's reach, `blocks`) is refused as `add#Member` refuses them. Every user is
/// refused when `userId` has no account or the question fails: a refusal is never lost to an error.
fn get_refused_users_as(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let asked: Vec<Value> = super::shell::user_ids(parameters.get("userIdList"))
        .into_iter()
        .map(Value::string)
        .collect();
    let everyone = |asked: &[Value]| {
        Ok(BTreeMap::from([(
            "refusedUserIdList".to_string(),
            Value::List(asked.to_vec()),
        )]))
    };
    let user = parameters
        .get("userId")
        .map(to_plain_string)
        .filter(|user| !user.is_empty());
    let Some(user) = user else {
        return everyone(&asked);
    };
    if asked.is_empty() {
        return Ok(BTreeMap::from([(
            "refusedUserIdList".to_string(),
            Value::List(Vec::new()),
        )]));
    }
    let call = BTreeMap::from([
        ("userIdList".to_string(), Value::List(asked.clone())),
        (
            "blocks".to_string(),
            parameters.get("blocks").cloned().unwrap_or(Value::Bool(false)),
        ),
        // the maker holds no grant of the internal service; its providers are asked with authorization on all the same
        // (call#Providers requires it), as the maker
        ("answerWithAuthzOff".to_string(), Value::Bool(true)),
    ]);
    let answer = crate::user::as_user(&user, || {
        let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
        crate::service::sync("org.moqui.chat.ChatServices.get#RefusedUsers", &call)
    });
    match answer {
        Some(Ok(out)) => Ok(BTreeMap::from([(
            "refusedUserIdList".to_string(),
            out.get("refusedUserIdList").cloned().unwrap_or(Value::List(Vec::new())),
        )])),
        Some(Err(err)) => {
            tracing::warn!("The users {user} may reach were not known, every one is refused: {err}");
            everyone(&asked)
        }
        None => everyone(&asked),
    }
}

/// Send one push. Outside an execution context (a commit callback should have one) a context of the factory is made.
/// A failure is logged: a push is a hint to the client, which reads the timeline again when it reconnects.
fn send_push(
    factory: Option<&Weak<ExecutionContextFactory>>,
    topic: &str,
    users: &[String],
    message: moqui_lib::object::ValueMap,
) {
    let send = |message: moqui_lib::object::ValueMap| {
        crate::notify::NotificationMessage::new()
            .topic(topic)
            .user_ids(users.iter().cloned())
            .direct_only(true)
            .message_map(message)
            .persist(false)
            .show_alert(false)
            .send()
    };
    let outcome = if ExecutionContext::with_current(|_| ()).is_some() {
        send(message)
    } else if let Some(factory) = factory.and_then(Weak::upgrade) {
        let ctx = factory.new_context();
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        send(message)
    } else {
        return;
    };
    if let Err(err) = outcome {
        tracing::error!("Could not push the chat signal on {topic}: {err}");
    }
}

/// The record visibility services that failed or are missing, each logged once while the server runs.
#[derive(Default)]
struct Logged(Mutex<HashSet<String>>);

fn first_time(key: &str) -> bool {
    ExecutionContext::with_current(|ec| {
        let logged = ec.factory().extension(|_| Logged::default());
        let first = lock(&logged.0).insert(key.to_string());
        first
    })
    .unwrap_or(true)
}

/// `check#RecordVisible`: whether the current user may see the record (`recordEntityName`, `recordId`), as the
/// service the user's qapps theme names in `STRT_RECORD_VISIBLE_SERVICE` answers it, called as the user (the caller's
/// authorization and entity filters apply) with `checkOnly` true. Out: `recordVisible`, and `hookService`, the service
/// asked (null when the theme names none: then no record is visible this way, which is logged once). A service that
/// fails or answers no `recordVisible` gives false and is logged once by name. It never adds an error, so it does not
/// mark the caller's transaction for rollback.
///
/// `recordFile`, a name in the record's folder of a records drive, is passed to the service, which then answers for that
/// file or folder. `recordTypeKnown` is false only where the service says so beside a `recordVisible` that is not true: it has
/// no rule for records of this type, which tells that from a refusal. `fileRule` is the service's own: it has a rule for the record's files and is to be asked for each.
///
/// `userId`, another user, is asked for only with authorization disabled (else false, logged): the hook of that user's
/// theme runs as that user with authorization on ([`crate::user::as_user`]); a user who is not found sees nothing. An external user
/// (`EXTERNAL_USER`), current or asked for, sees no record: false, with no hook asked.
fn check_record_visible(
    parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let answer = |visible: bool, service: Option<&str>| {
        BTreeMap::from([
            ("recordVisible".to_string(), Value::Bool(visible)),
            ("recordTypeKnown".to_string(), Value::Null),
            ("fileRule".to_string(), Value::Bool(false)),
            ("hookService".to_string(), service.map_or(Value::Null, Value::string)),
        ])
    };
    let (Some(entity_name), Some(record_id)) = (text(parameters, "recordEntityName"), text(parameters, "recordId"))
    else {
        return Ok(answer(false, None));
    };
    let current = crate::user::current_user_id()
        .ok()
        .flatten()
        .filter(|id| !id.is_empty());
    let other = text(parameters, "userId").filter(|id| current.as_deref() != Some(id.as_str()));
    if let Some(other) = &other {
        if !ExecutionContext::with_current(ExecutionContext::authz_disabled).unwrap_or(false) {
            tracing::warn!("check#RecordVisible for user {other} refused: another user is asked for only with authorization disabled");
            return Ok(answer(false, None));
        }
    }
    let user_id = other.clone().or(current);
    // an external user (EXTERNAL_USER) reaches no record this way, whatever the app's hook would say
    if user_id.as_deref().is_some_and(crate::user::is_external_user) {
        return Ok(answer(false, None));
    }
    let theme = user_theme_id(user_id.as_deref(), QUASAR_THEME_TYPE, DEFAULT_QUASAR_THEME);
    let service = match theme_resource_values(&theme, RECORD_VISIBLE) {
        Ok(values) => values.into_iter().next(),
        Err(err) => {
            tracing::error!("Could not read {RECORD_VISIBLE} of theme {theme}: {err}");
            None
        }
    };
    let Some(service) = service else {
        if first_time(&format!("none:{theme}")) {
            tracing::info!(
                "Theme {theme} names no {RECORD_VISIBLE}: a chat room bound to a record is reached only by its members, \
                 and a records drive's record folders only by its managers"
            );
        }
        return Ok(answer(false, None));
    };
    let mut call = BTreeMap::from([
        ("recordEntityName".to_string(), Value::string(&entity_name)),
        ("recordId".to_string(), Value::string(&record_id)),
        ("checkOnly".to_string(), Value::Bool(true)),
    ]);
    if let Some(file) = text(parameters, "recordFile") {
        call.insert("recordFile".to_string(), Value::string(&file));
    }
    let asked = match &other {
        Some(other) => match crate::user::as_user(other, || super::shell::call_tolerant(&service, &call)) {
            Some(asked) => asked,
            None => return Ok(answer(false, Some(&service))),
        },
        None => super::shell::call_tolerant(&service, &call),
    };
    let flag = |value: &Value| matches!(to_plain_string(value).as_str(), "true" | "Y");
    let mut file_rule = false;
    let mut type_known = Value::Null;
    let visible = match asked {
        Ok(out) => {
            if let Some(known) = out.get("recordTypeKnown").filter(|known| !is_empty(known)) {
                type_known = Value::Bool(flag(known));
            }
            file_rule = out.get("fileRule").is_some_and(flag);
            match out.get("recordVisible") {
                Some(value) if !is_empty(value) => flag(value),
                _ => {
                    if first_time(&service) {
                        tracing::error!("The record visibility service {service} answered no recordVisible");
                    }
                    false
                }
            }
        }
        Err(err) => {
            if first_time(&service) {
                tracing::error!("The record visibility service {service} failed: {err}");
            }
            false
        }
    };
    let mut out = answer(visible, Some(&service));
    out.insert("fileRule".to_string(), Value::Bool(file_rule));
    out.insert("recordTypeKnown".to_string(), type_known);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::chat_topic;

    #[test]
    fn a_chat_push_takes_only_the_chat_topics() {
        for topic in ["chatRoom:100", "chatUser:john.doe", "userStatus"] {
            assert!(chat_topic(topic), "{topic}");
        }
        for topic in [
            "chatRoom:",
            "chatUser:",
            "shellCounts",
            "ChatMention",
            "chatRoom:a b",
            "notifications",
            "",
        ] {
            assert!(!chat_topic(topic), "{topic}");
        }
    }
}
