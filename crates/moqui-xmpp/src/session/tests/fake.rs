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

//! An in-memory backend for the session tests: two users with app passwords, rooms with timelines, and the pushes a
//! send makes, through the registry as the host's notification bus would. It answers the services by name with the
//! shapes `XmppServices` and `ChatServices` give; the integration test (`it xmpp::`) runs the real ones.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, OnceLock, Weak};

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde_json::{json, Value as Json};

use crate::backend::{services, text, Backend, BoxFuture, CallError, Caller};
use crate::{scram, Server};

pub const JOHN_PASSWORD: &str = "abcd-efgh-jkmn-pqrs-tuvw";
pub const JANE_PASSWORD: &str = "wxyz-2345-6789-abcd-efgh";

/// A PEP node the fake answers as past the user's bytes in all.
pub const FULL_NODE: &str = "urn:xmpp:test:full";
/// A PEP node the fake answers as the services refuse one (get#PepNodeRefused: `refused`) that the session's own list
/// does not name, as when the two lists disagree.
pub const SERVICE_REFUSED_NODE: &str = "urn:xmpp:test:refused";
/// A JID the fake answers as one block or push registration past the user's cap.
pub const FULL_JID: &str = "full.example.org";

pub struct Room {
    pub id: String,
    pub direct: bool,
    pub public: bool,
    pub encrypted: bool,
    pub disappearing: bool,
    pub bridged: bool,
    pub topic: String,
    pub members: Vec<String>,
    pub events: Vec<Json>,
}

/// A node's access model and its items (id, payload).
pub type PepNode = (String, Vec<(String, String)>);

#[derive(Default)]
pub struct State {
    pub rooms: Vec<Room>,
    /// Each FAST token: id, user, token, last count, app password, mechanism.
    pub fast: Vec<(String, String, String, i64, String, String)>,
    /// The app passwords revoked (`AP-<userId>`).
    pub revoked: Vec<String>,
    pub pep: HashMap<(String, String), PepNode>,
    pub calls: Vec<String>,
    /// The peer each call came for, in the order of `calls`.
    pub call_clients: Vec<IpAddr>,
    /// The sign-ins the session verified itself (SCRAM, FAST): username, peer, app password.
    pub sign_ins: Vec<(String, IpAddr, Option<String>)>,
    /// Peers an account's `ipAllowed` does not take: their sign-ins are refused.
    pub refused_from: Vec<IpAddr>,
    pub statuses: HashMap<String, String>,
    pub push: Vec<(String, Json)>,
    /// The user's location share that takes the XMPP app's location (`takeXmppLocation`) for its XMPP contacts, which
    /// `report#XmppPosition` reports (plans/archive/Location-Sharing.md §3.6), else none, which the service answers
    /// `NO_XMPP_SHARE`.
    pub location_share: Option<LocationShare>,
    /// What `report#XmppPosition` answers in place of taking the report (a 429, a 400), when set.
    pub location_answer: Option<Json>,
    /// The parameters of each `report#XmppPosition`.
    pub location_reports: Vec<Json>,
    /// What `get#XmppLastPositions` answers each user (by userId): the last stored position of each share they are an
    /// XMPP contact of, as its push has it.
    pub location_last: HashMap<String, Vec<Json>>,
    /// The users `get#XmppLastPositions` was called for, in order.
    pub location_last_asked: Vec<String>,
    /// The JIDs each user blocked (`get#BlockedJids`), by userId.
    pub blocks: HashMap<String, Vec<String>>,
    /// Federation: each conversation's remote JID, by room id.
    pub remote_rooms: HashMap<String, String>,
    /// The roster's outside JIDs: user, JID, subscription, asked.
    pub remote_roster: Vec<(String, String, String, bool)>,
    /// The subscription presences users sent (`note#RosterSubscription`): user, JID, type.
    pub subscriptions: Vec<(String, String, String)>,
}

/// A location share as `report#XmppPosition` stands in for it: its XMPP contacts' users, and whether it is approximate.
#[derive(Clone)]
pub struct LocationShare {
    pub audience: Vec<String>,
    pub approximate: bool,
}

pub struct Fake {
    pub server: OnceLock<Weak<Server>>,
    pub state: Mutex<State>,
}

fn users() -> [(&'static str, &'static str, &'static str); 2] {
    [("U1", "john.doe", JOHN_PASSWORD), ("U2", "jane", JANE_PASSWORD)]
}

const SALT: &[u8] = b"fixed-test-salt!";

impl Fake {
    pub fn new() -> Arc<Fake> {
        let state = State {
            rooms: vec![
                Room {
                    id: "r1".to_string(),
                    direct: false,
                    public: false,
                    encrypted: false,
                    disappearing: false,
                    bridged: false,
                    topic: "Plans".to_string(),
                    members: vec!["U1".to_string(), "U2".to_string()],
                    events: Vec::new(),
                },
                Room {
                    id: "SECRET".to_string(),
                    direct: false,
                    public: false,
                    encrypted: true,
                    disappearing: false,
                    bridged: false,
                    topic: String::new(),
                    members: vec!["U1".to_string(), "U2".to_string()],
                    events: Vec::new(),
                },
                Room {
                    id: "TIMED".to_string(),
                    direct: false,
                    public: false,
                    encrypted: false,
                    disappearing: true,
                    bridged: false,
                    topic: String::new(),
                    members: vec!["U1".to_string(), "U2".to_string()],
                    events: Vec::new(),
                },
                Room {
                    id: "bridged".to_string(),
                    direct: false,
                    public: false,
                    encrypted: false,
                    disappearing: false,
                    bridged: true,
                    topic: String::new(),
                    members: vec!["U1".to_string(), "U2".to_string()],
                    events: Vec::new(),
                },
            ],
            ..State::default()
        };
        Arc::new(Fake {
            server: OnceLock::new(),
            state: Mutex::new(state),
        })
    }

    fn user_id_of(username: &str) -> Option<&'static str> {
        users()
            .into_iter()
            .find(|(_, name, _)| name.eq_ignore_ascii_case(username))
            .map(|(id, _, _)| id)
    }

    fn username_of(user_id: &str) -> Option<&'static str> {
        users()
            .into_iter()
            .find(|(id, _, _)| *id == user_id)
            .map(|(_, name, _)| name)
    }

    fn push(&self, room: &Room, message: Json) {
        let body = json!({"topic": format!("chatRoom:{}", room.id), "userIds": room.members, "message": message});
        if let Some(server) = self.server.get().and_then(Weak::upgrade) {
            server.registry.deliver_notice(&body);
        }
    }

    fn append(
        &self,
        state: &mut State,
        room_id: &str,
        sender: &str,
        kind: &str,
        fields: Json,
    ) -> Result<Json, CallError> {
        let room = state
            .rooms
            .iter_mut()
            .find(|room| room.id == room_id)
            .ok_or_else(|| CallError("no room".to_string()))?;
        if !room.members.iter().any(|member| member == sender) {
            return Err(CallError("not a member".to_string()));
        }
        let seq = room.events.len() as i64 + 1;
        let mut event = json!({"chatRoomId": room_id, "eventSeq": seq, "type": kind, "senderUserId": sender,
            "sentDate": 1_700_000_000_000_i64 + seq * 1000, "content": {}});
        if let (Some(event), Some(fields)) = (event.as_object_mut(), fields.as_object()) {
            for (key, value) in fields {
                event.insert(key.clone(), value.clone());
            }
        }
        room.events.push(event.clone());
        let pushed = json!({"kind": "event", "chatRoomId": room_id, "eventSeq": seq, "event": event});
        let snapshot = Room {
            id: room.id.clone(),
            direct: room.direct,
            public: room.public,
            encrypted: room.encrypted,
            disappearing: room.disappearing,
            bridged: room.bridged,
            topic: String::new(),
            members: room.members.clone(),
            events: Vec::new(),
        };
        self.push(&snapshot, pushed);
        Ok(json!({"eventSeq": seq}))
    }

    /// A message from a conversation's remote JID, as ingest#Event stores it (an external actor: no senderUserId).
    pub fn message_from_remote(&self, room_id: &str, body: &str) {
        let mut state = self.state.lock().unwrap();
        let Some(room) = state.rooms.iter_mut().find(|room| room.id == room_id) else {
            return;
        };
        let seq = room.events.len() as i64 + 1;
        let event = json!({"chatRoomId": room_id, "eventSeq": seq, "type": "message", "senderUserId": "", "senderActorId": "XA1",
            "body": format!("<p>{body}</p>"), "bodyText": body, "sentDate": 1_700_000_000_000_i64 + seq * 1000, "content": {}});
        room.events.push(event.clone());
        let snapshot = Room {
            id: room.id.clone(),
            direct: room.direct,
            public: room.public,
            encrypted: room.encrypted,
            disappearing: room.disappearing,
            bridged: room.bridged,
            topic: String::new(),
            members: room.members.clone(),
            events: Vec::new(),
        };
        drop(state);
        self.push(
            &snapshot,
            json!({"kind": "event", "chatRoomId": room_id, "eventSeq": seq, "event": event}),
        );
    }

    fn answer(&self, caller: &Caller, service: &str, p: &Json) -> Result<Json, CallError> {
        let me = match caller {
            Caller::User(username) => Fake::user_id_of(username).unwrap_or("").to_string(),
            Caller::Internal => String::new(),
        };
        let mut state = moqui_lib::sync::lock(&self.state);
        state.calls.push(service.to_string());
        let refuse = |text: &str| Err(CallError(text.to_string()));
        match service {
            services::ACCOUNT => {
                let username = text(p, "username");
                match Fake::user_id_of(&username) {
                    Some(id) => Ok(json!({"userId": id, "username": Fake::username_of(id), "canLogin": true})),
                    None => Ok(json!({})),
                }
            }
            services::SCRAM => {
                let username = text(p, "username");
                let Some((_, _, password)) = users()
                    .into_iter()
                    .find(|(_, name, _)| name.eq_ignore_ascii_case(&username))
                else {
                    return Ok(json!({}));
                };
                // as created: the password as shown, and without its dashes
                let shown = scram::derive(password, SALT, 4096);
                let key = scram::derive(&password.replace('-', ""), SALT, 4096);
                let id = format!("AP-{}", Fake::user_id_of(&username).unwrap_or_default());
                if state.revoked.contains(&id) {
                    return Ok(json!({}));
                }
                Ok(json!({"salt": STANDARD.encode(SALT), "iterations": 4096,
                    "storedKeyList": [STANDARD.encode(&shown.stored_key), STANDARD.encode(&key.stored_key)],
                    "serverKeyList": [STANDARD.encode(&shown.server_key), STANDARD.encode(&key.server_key)],
                    "appPasswordIdList": [id.clone(), id]}))
            }
            services::CHECK_PLAIN => {
                let (username, password) = (text(p, "username"), text(p, "password"));
                match users()
                    .into_iter()
                    .find(|(_, name, pw)| name.eq_ignore_ascii_case(&username) && *pw == password)
                {
                    Some((id, name, _)) => {
                        Ok(json!({"userId": id, "username": name, "appPasswordId": format!("AP-{id}")}))
                    }
                    None => refuse("not an app password"),
                }
            }
            services::ISSUE_FAST_TOKEN => {
                let id = format!("F{}", state.fast.len() + 1);
                let credential = text(p, "appPasswordId");
                if credential.is_empty() {
                    return refuse("appPasswordId is required");
                }
                state.fast.push((
                    id,
                    text(p, "userId"),
                    text(p, "token"),
                    -1,
                    credential,
                    text(p, "mechanism"),
                ));
                Ok(json!({"expiry": "2030-01-01T00:00:00Z"}))
            }
            services::FAST_TOKEN => {
                let Some(user) = Fake::user_id_of(&text(p, "username")) else {
                    return Ok(json!({"tokenList": []}));
                };
                let list: Vec<Json> = state
                    .fast
                    .iter()
                    .filter(|(_, owner, _, _, credential, _)| owner == user && !state.revoked.contains(credential))
                    .map(|(id, _, token, _, credential, mechanism)| {
                        json!({"fastTokenId": id, "token": token, "appPasswordId": credential, "mechanism": mechanism})
                    })
                    .collect();
                Ok(json!({"tokenList": list}))
            }
            services::USE_FAST_TOKEN => {
                let id = text(p, "fastTokenId");
                let count = p.get("count").and_then(Json::as_i64);
                let bound = p.get("bound").and_then(Json::as_bool).unwrap_or(false);
                let Some(token) = state.fast.iter_mut().find(|(token_id, ..)| *token_id == id) else {
                    return refuse("no token");
                };
                if !bound {
                    match count {
                        Some(count) if count > token.3 => token.3 = count,
                        _ => return refuse("a replayed count"),
                    }
                }
                Ok(json!({}))
            }
            services::CHECK_CREDENTIAL => {
                let credential = text(p, "appPasswordId");
                let valid = !credential.is_empty() && !state.revoked.contains(&credential);
                Ok(json!({"valid": valid}))
            }
            services::INVALIDATE_FAST_TOKEN => {
                let id = text(p, "fastTokenId");
                state.fast.retain(|(token_id, ..)| *token_id != id);
                Ok(json!({}))
            }
            services::USERS => {
                let mut list = Vec::new();
                for (id, name, _) in users() {
                    let by_id = p
                        .get("userIdList")
                        .and_then(Json::as_array)
                        .is_some_and(|ids| ids.iter().any(|v| v == id));
                    let by_name = p.get("usernameList").and_then(Json::as_array).is_some_and(|names| {
                        names
                            .iter()
                            .any(|v| v.as_str().is_some_and(|v| v.eq_ignore_ascii_case(name)))
                    });
                    if by_id || by_name {
                        list.push(json!({"userId": id, "username": name}));
                    }
                }
                Ok(json!({"userList": list}))
            }
            services::ROSTER => {
                let others: Vec<String> = state
                    .rooms
                    .iter()
                    .filter(|room| room.direct && room.members.contains(&me))
                    .flat_map(|room| room.members.clone())
                    .filter(|member| *member != me)
                    .collect();
                let remote: Vec<Json> = state
                    .remote_roster
                    .iter()
                    .filter(|(user, ..)| *user == me)
                    .map(|(_, jid, subscription, ask)| json!({"jid": jid, "subscription": subscription, "askOut": ask}))
                    .collect();
                Ok(json!({"userIdList": others, "remoteList": remote}))
            }
            services::REMOTE_ROOM => {
                let jid = text(p, "remoteJid").split('/').next().unwrap_or("").to_lowercase();
                if jid.ends_with("@moqui.local") {
                    return refuse("A JID of this server is not a remote one");
                }
                let found = state
                    .remote_rooms
                    .iter()
                    .find(|(id, remote)| {
                        **remote == jid
                            && state
                                .rooms
                                .iter()
                                .any(|room| room.id == **id && room.members.contains(&me))
                    })
                    .map(|(id, _)| id.clone());
                if let Some(id) = found {
                    return Ok(json!({"chatRoomId": id}));
                }
                let id = format!("X{}", state.rooms.len() + 1);
                state.rooms.push(Room {
                    id: id.clone(),
                    direct: false,
                    public: false,
                    encrypted: false,
                    disappearing: false,
                    bridged: true,
                    topic: String::new(),
                    members: vec![me.clone()],
                    events: Vec::new(),
                });
                state.remote_rooms.insert(id.clone(), jid);
                Ok(json!({"chatRoomId": id}))
            }
            services::STORE_ROSTER_ITEM => {
                let jid = text(p, "jid").to_lowercase();
                if !state
                    .remote_roster
                    .iter()
                    .any(|(user, listed, ..)| *user == me && *listed == jid)
                {
                    state.remote_roster.push((me.clone(), jid, "none".to_string(), false));
                }
                Ok(json!({}))
            }
            services::REMOVE_ROSTER_ITEM => {
                let jid = text(p, "jid").to_lowercase();
                state
                    .remote_roster
                    .retain(|(user, listed, ..)| !(*user == me && *listed == jid));
                Ok(json!({}))
            }
            services::ROSTER_SUBSCRIPTION => {
                let (jid, kind) = (text(p, "jid").to_lowercase(), text(p, "type"));
                state.subscriptions.push((me.clone(), jid.clone(), kind.clone()));
                if kind == "subscribe"
                    && !state
                        .remote_roster
                        .iter()
                        .any(|(user, listed, ..)| *user == me && *listed == jid)
                {
                    state.remote_roster.push((me.clone(), jid, "none".to_string(), true));
                }
                Ok(json!({}))
            }
            services::DIRECT_ROOM => {
                let other = text(p, "userId");
                let found = state
                    .rooms
                    .iter()
                    .find(|room| room.direct && room.members.contains(&me) && room.members.contains(&other));
                if let Some(room) = found {
                    return Ok(json!({"chatRoomId": room.id}));
                }
                let id = format!("D{}", state.rooms.len() + 1);
                state.rooms.push(Room {
                    id: id.clone(),
                    direct: true,
                    public: false,
                    encrypted: false,
                    disappearing: false,
                    bridged: false,
                    topic: String::new(),
                    members: vec![me.clone(), other],
                    events: Vec::new(),
                });
                Ok(json!({"chatRoomId": id}))
            }
            services::ROOM => {
                let id = text(p, "chatRoomId");
                let Some(room) = state
                    .rooms
                    .iter()
                    .find(|room| room.id == id && (room.public || room.members.contains(&me)))
                else {
                    return refuse("not found");
                };
                let members: Vec<Json> = room
                    .members
                    .iter()
                    .map(|member| json!({"userId": member, "username": Fake::username_of(member), "roleEnumId": "CmrMember"}))
                    .collect();
                Ok(
                    json!({"room": {"chatRoomId": room.id, "roomTypeEnumId": if room.direct { "CrtDirect" } else { "CrtPrivate" },
                    "roomName": room.id, "topic": room.topic, "encrypted": room.encrypted, "disappearing": room.disappearing,
                    "visibilityEnumId": if room.public { "CrvUsers" } else { "CrvMembers" }},
                    "bridged": room.bridged, "memberList": members,
                    "remoteJid": state.remote_rooms.get(&room.id).cloned().unwrap_or_default()}),
                )
            }
            services::FIND_ROOMS => {
                let list: Vec<Json> = state
                    .rooms
                    .iter()
                    .filter(|room| !room.direct && room.members.contains(&me))
                    .map(|room| json!({"chatRoomId": room.id, "displayName": room.id, "encrypted": room.encrypted}))
                    .collect();
                Ok(json!({"roomList": list}))
            }
            services::SEND => {
                let room = text(p, "chatRoomId");
                let body = text(p, "body");
                let body_text = crate::session::chat::html_to_text(&body);
                let mut fields = json!({"body": body, "bodyText": body_text, "clientRef": text(p, "clientRef")});
                if let Some(reply) = p.get("replyToEventSeq") {
                    fields["replyToEventSeq"] = reply.clone();
                }
                self.append(&mut state, &room, &me, "message", fields)
            }
            services::STORE_ENCRYPTED => {
                let room = text(p, "chatRoomId");
                let fields = json!({"clientRef": text(p, "clientRef"),
                    "content": {"xmppEncrypted": {"xml": text(p, "xml"), "namespace": text(p, "namespace")}}});
                self.append(&mut state, &room, &me, "message", fields)
            }
            services::EDIT => {
                let room = text(p, "chatRoomId");
                let fields = json!({"editsEventSeq": p["eventSeq"], "content": {"body": text(p, "body")}});
                self.append(&mut state, &room, &me, "edit", fields)
            }
            services::REACT => {
                let room = text(p, "chatRoomId");
                let fields = json!({"relatesToEventSeq": p["eventSeq"], "content": {"key": text(p, "key")}});
                self.append(&mut state, &room, &me, "reaction", fields)
            }
            services::FIND_EVENT => {
                let room_id = text(p, "chatRoomId");
                let Some(room) = state.rooms.iter().find(|room| room.id == room_id) else {
                    return refuse("no room");
                };
                let client_ref = text(p, "clientRef");
                let seq = p.get("eventSeq").and_then(Json::as_i64);
                let event = room.events.iter().find(|event| {
                    (seq.is_some() && event["eventSeq"].as_i64() == seq)
                        || (!client_ref.is_empty() && text(event, "clientRef") == client_ref)
                });
                let Some(event) = event else {
                    return refuse("no event");
                };
                let target = event["eventSeq"].as_i64();
                let reactor = text(p, "reactorUserId");
                let reactions_of = |user: &str| -> Vec<String> {
                    room.events
                        .iter()
                        .filter(|e| {
                            text(e, "type") == "reaction"
                                && e["relatesToEventSeq"].as_i64() == target
                                && text(e, "senderUserId") == user
                        })
                        .map(|e| text(&e["content"], "key"))
                        .collect()
                };
                Ok(
                    json!({"eventSeq": target, "clientRef": text(event, "clientRef"), "senderUserId": text(event, "senderUserId"),
                    "myReactions": reactions_of(&me), "reactorReactions": reactions_of(&reactor)}),
                )
            }
            services::ARCHIVE => {
                let room_id = text(p, "chatRoomId");
                if room_id.is_empty() {
                    // the user's own archive: the direct rooms (none have messages in these tests' archive cases)
                    return Ok(json!({"eventList": [], "complete": true, "count": 0}));
                }
                let Some(room) = state
                    .rooms
                    .iter()
                    .find(|room| room.id == room_id && room.members.contains(&me))
                else {
                    return refuse("not found");
                };
                let mut events: Vec<Json> = room
                    .events
                    .iter()
                    .filter(|e| text(e, "type") == "message")
                    .cloned()
                    .collect();
                if let Some(after) = p.get("afterSeq").and_then(Json::as_i64) {
                    events.retain(|e| e["eventSeq"].as_i64().unwrap_or(0) > after);
                }
                if let Some(before) = p.get("beforeSeq").and_then(Json::as_i64) {
                    events.retain(|e| e["eventSeq"].as_i64().unwrap_or(0) < before);
                }
                let limit = p.get("limit").and_then(Json::as_i64).unwrap_or(50) as usize;
                let total = events.len();
                let latest = p.get("latest").and_then(Json::as_bool).unwrap_or(false);
                let page: Vec<Json> = if latest {
                    events[total.saturating_sub(limit)..].to_vec()
                } else {
                    events.into_iter().take(limit).collect()
                };
                let complete = page.len() == total;
                Ok(json!({"eventList": page, "complete": complete, "count": total}))
            }
            // a cap the services hold (SEC-COM-20), for the names a test gives to be past it
            services::PEP_PUBLISH if text(p, "node") == FULL_NODE => Ok(json!({"resourceConstraint": true})),
            services::PEP_PUBLISH | services::PEP_ITEMS if text(p, "node") == SERVICE_REFUSED_NODE => {
                Ok(json!({"refused": true}))
            }
            services::BLOCK if p["jidList"].to_string().contains(FULL_JID) => Ok(json!({"resourceConstraint": true})),
            services::PUSH_ENABLE if text(p, "pushJid") == FULL_JID => Ok(json!({"resourceConstraint": true})),
            services::PEP_PUBLISH => {
                let node = text(p, "node");
                let access = text(&p["options"], "access_model");
                let key = (me.clone(), node);
                let entry = state.pep.entry(key).or_insert_with(|| {
                    (
                        if access.is_empty() {
                            "presence".to_string()
                        } else {
                            access.clone()
                        },
                        Vec::new(),
                    )
                });
                if !access.is_empty() && entry.0 != access {
                    return Ok(json!({"preconditionFailed": true}));
                }
                let item_id = text(p, "itemId");
                entry.1.retain(|(id, _)| *id != item_id);
                entry.1.push((item_id, text(p, "payloadXml")));
                let notify: Vec<&str> = if entry.0 == "whitelist" {
                    vec![]
                } else {
                    vec!["U1", "U2"]
                };
                Ok(json!({"notifyUserIdList": notify}))
            }
            services::PEP_ITEMS => {
                let owner = p.get("ownerUserId").and_then(Json::as_str).unwrap_or(&me).to_string();
                let Some((access, items)) = state.pep.get(&(owner.clone(), text(p, "node"))) else {
                    return Ok(json!({"exists": false}));
                };
                if access == "whitelist" && owner != me {
                    return Ok(json!({"exists": true, "denied": true}));
                }
                let list: Vec<Json> = items
                    .iter()
                    .map(|(id, xml)| json!({"itemId": id, "payloadXml": xml}))
                    .collect();
                Ok(json!({"exists": true, "itemList": list, "accessModel": access, "maxItems": "1"}))
            }
            services::UPLOAD_SLOT => Ok(json!({"token": "tok123", "urlName": text(p, "fileName")})),
            services::ICE_SERVERS => Ok(
                json!({"serviceList": [{"type": "turn", "transport": "udp", "host": "turn.moqui.local",
                "port": 3478, "username": "1:user:U1", "password": "pw", "expires": "2030-01-01T00:00:00Z"}]}),
            ),
            services::PUSH_ENABLE => {
                state.push.push((
                    me,
                    json!({"pushJid": text(p, "pushJid"), "node": text(p, "node"), "options": p["options"]}),
                ));
                Ok(json!({}))
            }
            services::PUSH_TARGETS => {
                let user = text(p, "userId");
                let list: Vec<Json> = state
                    .push
                    .iter()
                    .filter(|(owner, _)| *owner == user)
                    .map(|(_, target)| target.clone())
                    .collect();
                Ok(json!({"targetList": list}))
            }
            // the service takes the report through report#Position and pushes what the share's audience may see to its
            // XMPP contacts' users alone: here an approximate share's "cell" is the fix to two places, a stand-in for
            // the services' grid
            services::LOCATION_REPORT => {
                state.location_reports.push(p.clone());
                if let Some(answer) = state.location_answer.clone() {
                    return Ok(answer);
                }
                let Some(share) = state.location_share.clone() else {
                    return Ok(json!({"statusCode": 403, "reasonCode": "NO_XMPP_SHARE"}));
                };
                let number = |field: &str| text(p, field).parse::<f64>().ok();
                let (mut latitude, mut longitude, mut accuracy) =
                    (number("latitude"), number("longitude"), number("accuracy"));
                if share.approximate {
                    let cell = |value: Option<f64>| value.map(|value| (value * 100.0).round() / 100.0);
                    (latitude, longitude, accuracy) = (cell(latitude), cell(longitude), Some(1000.0));
                }
                let body = json!({"topic": format!("{}S1", crate::registry::LOCATION_TOPIC), "userIds": share.audience,
                    "message": {"shareId": "S1", "ownerUserId": me, "event": "position", "latitude": latitude,
                        "longitude": longitude, "accuracy": accuracy, "observedDate": p.get("observedMillis"),
                        "thruDate": 1_900_000_000_000_i64}});
                if let Some(server) = self.server.get().and_then(Weak::upgrade) {
                    server.registry.deliver_notice(&body);
                }
                Ok(json!({"statusCode": 200}))
            }
            services::LOCATION_LAST => {
                state.location_last_asked.push(me.clone());
                Ok(json!({"positionList": state.location_last.get(&me).cloned().unwrap_or_default()}))
            }
            services::BLOCKS => Ok(json!({"jidList": state.blocks.get(&me).cloned().unwrap_or_default()})),
            services::STATUSES => Ok(json!({"statusMap": {}})),
            services::SET_STATUS => {
                state.statuses.insert(me, text(p, "status"));
                Ok(json!({}))
            }
            _ => Ok(json!({})),
        }
    }
}

impl Backend for Fake {
    fn call(
        &self,
        caller: Caller,
        client: IpAddr,
        service: &str,
        parameters: Json,
    ) -> BoxFuture<'_, Result<Json, CallError>> {
        moqui_lib::sync::lock(&self.state).call_clients.push(client);
        let result = self.answer(&caller, service, &parameters);
        Box::pin(async move { result })
    }

    fn sign_in(
        &self,
        username: &str,
        client: IpAddr,
        credential: Option<&str>,
    ) -> BoxFuture<'_, Result<(), CallError>> {
        let mut state = moqui_lib::sync::lock(&self.state);
        let result = if state.refused_from.contains(&client) {
            Err(CallError(format!("client IP {client} is not in allowed list")))
        } else {
            state
                .sign_ins
                .push((username.to_string(), client, credential.map(str::to_string)));
            Ok(())
        };
        Box::pin(async move { result })
    }
}
