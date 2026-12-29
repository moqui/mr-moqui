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

//! Co-editing on the notification socket: the Yjs sync messages of `m-coedit` (docs/ui/Qvt-Client.md, Collaborative
//! editing) for the rooms of `moqui_collab`. A client sends JSON frames with `collab` (`join`, `update`,
//! `awareness`, `leave`), and gets frames on the topic `collab:<doc>` (`joined`, `update`, `ack`, `awareness`, `peer`,
//! `saved`, `error`). A join runs on a request worker (the access check and the load); an update is applied in memory
//! at once, acknowledged, sent to the document's other editors on this server and published on the cluster topic
//! `collab-update` for those on the others. A socket that closes leaves its documents. Every second the rooms are
//! written, saved and closed as `moqui_collab::tick` decides, and a save is told to the editors; changes another server
//! stored that a room lacked (its relayed update lost) go to the room's editors as an `update` from `server`.
//!
//! The editors on the other servers of a cluster are known here too ([`Remote`]), so one who joins is told of all: a join
//! asks the others for theirs, and each server says again now and then whom it has. An editor who only came to follow what
//! others write (`follows` in the join) is one like the others from their first change on. A frame's `name` is the one
//! anyone may see; each socket is given the name its own user is told ([`names`]).
//!
//! An agent that works on a page (`moqui_collab::agents`) has no socket: its rows are read now and then, and it is told to
//! the editors as a peer with `agent`, what it is called, beside whom it works for ([`Agents`]).

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use base64::Engine;
use moqui_core::context::ExecutionContextFactory;
use moqui_core::notify::{TopicMessage, COLLAB_RECHECK, COLLAB_UPDATE};
use moqui_core::watch::names;
use moqui_lib::sync::lock;
use serde_json::{json, Value as Json};

use super::{Push, Slot};

static REMOTE: OnceLock<moqui_core::notify::Subscription> = OnceLock::new();
static RECHECK: OnceLock<moqui_core::notify::Subscription> = OnceLock::new();

/// An editor on this server: its socket, its client id, user and presence id.
#[derive(Clone)]
struct Member {
    slot: Weak<Slot>,
    slot_id: u64,
    client: String,
    user_id: String,
    name: String,
    awareness: Json,
    can_edit: bool,
    /// Came to see what the others write, and changed nothing yet.
    follows: bool,
    meeting: Option<moqui_collab::Meeting>,
}

impl Member {
    /// A meeting guest, who is told no user ids: other editors are named, not identified.
    fn guest(&self) -> bool {
        self.meeting
            .as_ref()
            .is_some_and(|meeting| meeting.credential.is_some())
    }

    /// What the others are told of this editor: its client, user, name, presence id and, in a meeting, the leg the
    /// grant checked, which a board follows (a presence's own `legId` is the page's word only).
    fn peer(&self) -> Json {
        json!({"client": self.client, "userId": self.user_id, "name": self.name, "awareness": self.awareness,
            "canEdit": self.can_edit, "follows": self.follows,
            "legId": self.meeting.as_ref().map(|meeting| meeting.leg_id.clone())})
    }

    fn actor_key(&self) -> String {
        self.meeting
            .as_ref()
            .map_or_else(|| self.user_id.clone(), moqui_collab::Meeting::key)
    }
}

fn members() -> &'static Mutex<HashMap<String, Vec<Member>>> {
    static MEMBERS: OnceLock<Mutex<HashMap<String, Vec<Member>>>> = OnceLock::new();
    MEMBERS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// An editor on another server, as that server said last.
struct Remote {
    origin: String,
    peer: Json,
    heard: Instant,
}

fn remote() -> &'static Mutex<HashMap<String, Vec<Remote>>> {
    static REMOTE: OnceLock<Mutex<HashMap<String, Vec<Remote>>>> = OnceLock::new();
    REMOTE.get_or_init(Mutex::default)
}

/// What another server said of its editors: the server, the document and the editors, none when it asks for ours.
type Said = (String, String, Vec<Json>);

/// What the other servers said and is not taken in yet, by the tick (it asks what the editors are called).
fn heard() -> &'static Mutex<Vec<Said>> {
    static HEARD: OnceLock<Mutex<Vec<Said>>> = OnceLock::new();
    HEARD.get_or_init(Mutex::default)
}

/// When one last joined a document here, and the other servers were asked whom they have in it, by the document.
fn asked() -> &'static Mutex<HashMap<String, Instant>> {
    static ASKED: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    ASKED.get_or_init(Mutex::default)
}

/// How long the answers are waited for: each server gives its own at its next tick, and this one takes it in at its own.
const ANSWERED_IN: Duration = Duration::from_secs(4);

/// The documents someone edits on another server, or may, as the others were asked only now.
fn edited_elsewhere() -> BTreeSet<String> {
    let edits = |one: &Remote| one.peer["canEdit"] == true && one.peer["follows"] != true;
    let mut edited: BTreeSet<String> = lock(remote())
        .iter()
        .filter(|(_, list)| list.iter().any(edits))
        .map(|(doc, _)| doc.clone())
        .collect();
    let mut asked = lock(asked());
    asked.retain(|_, at| at.elapsed() < ANSWERED_IN);
    edited.extend(asked.keys().cloned());
    edited
}

/// The agents at the documents open here, by the document, as their editors were told of them last.
type Agents = HashMap<String, Vec<Json>>;

fn agents() -> &'static Mutex<Agents> {
    static AGENTS: OnceLock<Mutex<Agents>> = OnceLock::new();
    AGENTS.get_or_init(Mutex::default)
}

/// How often the agents at the open documents are looked for: each server reads the rows itself.
const AGENTS_EVERY: Duration = Duration::from_secs(3);

fn agent_peer(one: &moqui_collab::agents::AgentHere) -> Json {
    json!({"client": format!("agent:{}", one.agent_key), "userId": one.user_id, "name": names::public(&one.user_id),
        "agent": one.agent, "section": one.section, "taken": one.taken, "awareness": null, "canEdit": true,
        // one that only said which section it works on writes nothing: who reads the page goes on reading it
        "follows": !one.edits, "legId": null})
}

/// Tell the editors here of the agents that came to their pages, went on to another section or are done. On a request
/// worker.
fn look_for_agents() {
    let open: Vec<String> = lock(members()).keys().cloned().collect();
    let found = match moqui_collab::agents::at(open.iter().map(String::as_str)) {
        Ok(found) => found,
        Err(err) => {
            return tracing::warn!(
                "co-editing: the agents at the open pages were not read: {}",
                err.message()
            )
        }
    };
    let now: Agents = found
        .into_iter()
        .map(|(doc, list)| {
            for viewer in users_of(&doc) {
                names::ask(&viewer, list.iter().map(|one| one.user_id.as_str()));
            }
            (doc, list.iter().map(agent_peer).collect())
        })
        .collect();
    let was = std::mem::replace(&mut *lock(agents()), now.clone());
    for frame in agent_news(&was, &now) {
        let doc = frame["topic"].as_str().unwrap_or_default();
        broadcast(doc.trim_start_matches("collab:"), None, &frame);
    }
}

/// The frames that tell what is another between two looks.
fn agent_news(was: &Agents, now: &Agents) -> Vec<Json> {
    let mut frames = Vec::new();
    for (doc, list) in now {
        let known = was.get(doc).map_or(&[][..], Vec::as_slice);
        for peer in list.iter().filter(|peer| !known.contains(peer)) {
            let mut frame = peer.clone();
            frame["topic"] = json!(topic(doc));
            frame["type"] = json!("peer");
            frame["joined"] = json!(true);
            frames.push(frame);
        }
    }
    for (doc, list) in was {
        let there = now.get(doc).map_or(&[][..], Vec::as_slice);
        let left = |peer: &&Json| !there.iter().any(|one| one["client"] == peer["client"]);
        frames.extend(list.iter().filter(left).map(|peer| gone_frame(doc, peer)));
    }
    frames
}

/// How often a server says whom it has, and how long one it says nothing more of is taken to be there.
const SAY_EVERY: Duration = Duration::from_secs(60);
const HEARD_FOR: Duration = Duration::from_secs(150);

fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}

fn send(slot: &Slot, message: &Json) {
    // a full queue closes the socket the next time a notification finds it full; a collab frame is dropped
    let _ = slot.tx.try_send(Push {
        text: message.to_string(),
        message_id: String::new(),
    });
}

fn topic(doc: &str) -> String {
    format!("collab:{doc}")
}

fn error(slot: &Slot, doc: &str, client: &str, code: u16, message: &str) {
    send(
        slot,
        &json!({"topic": topic(doc), "type": "error", "client": client, "code": code, "message": message}),
    );
}

/// `frame` as a meeting guest gets it: without the user ids of the editors it names.
fn for_guest(frame: &Json) -> Json {
    let mut frame = frame.clone();
    if let Some(object) = frame.as_object_mut() {
        object.remove("userId");
        if let Some(Json::Array(peers)) = object.get_mut("peers") {
            for peer in peers.iter_mut().filter_map(Json::as_object_mut) {
                peer.remove("userId");
            }
        }
    }
    frame
}

/// Send `message` to the document's editors on this server, but the client `except`.
fn broadcast(doc: &str, except: Option<&str>, message: &Json) {
    let targets: Vec<Member> = lock(members()).get(doc).cloned().unwrap_or_default();
    let mut guest_copy = None;
    for member in targets {
        if except == Some(member.client.as_str()) {
            continue;
        }
        if let Some(slot) = member.slot.upgrade() {
            if member.guest() && message.get("userId").is_some() {
                send(&slot, guest_copy.get_or_insert_with(|| for_guest(message)));
            } else {
                send(&slot, names::told(&member.user_id, message).as_ref().unwrap_or(message));
            }
        }
    }
}

/// Whether a document's frames go to the other servers: not a co-edited file's (`DevFile:`), whose room each server
/// would seed apart from the others' (`moqui_collab::text`, one server only).
fn crosses_cluster(doc: &str) -> bool {
    !moqui_collab::text::is_key(doc)
}

/// Publish to the other servers of the cluster; a single server has no peers and it is a local no-op.
fn publish_remote(factory: &ExecutionContextFactory, body: Json) {
    if !body.get("doc").and_then(Json::as_str).is_some_and(crosses_cluster) {
        return;
    }
    match remote_message(body) {
        Ok(message) => publish_message(factory, &message),
        Err(err) => tracing::warn!("co-editing: not published to the cluster: {}", err.message()),
    }
}

fn remote_message(body: Json) -> Result<TopicMessage, moqui_core::context::Error> {
    moqui_core::cluster::prepare_message(body)
}

fn publish_message(factory: &ExecutionContextFactory, message: &TopicMessage) {
    if !message
        .body
        .get("doc")
        .and_then(Json::as_str)
        .is_some_and(crosses_cluster)
    {
        return;
    }
    let Some(facade) = factory.entity() else { return };
    if let Err(err) = moqui_core::cluster::publish(&facade, COLLAB_UPDATE, message) {
        tracing::warn!("co-editing: not published to the cluster: {}", err.message());
    }
}

/// A frame from a client: true when it was a co-editing message (handled), false for anything else.
pub(super) async fn handle(
    factory: &Arc<ExecutionContextFactory>,
    slot: &Arc<Slot>,
    text: &str,
    guest: Option<&moqui_collab::Meeting>,
) -> bool {
    if !text.trim_start().starts_with('{') {
        return false;
    }
    let Ok(message) = serde_json::from_str::<Json>(text) else {
        return false;
    };
    let Some(kind) = message.get("collab").and_then(Json::as_str) else {
        return false;
    };
    let doc = message
        .get("doc")
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_string();
    let client = message
        .get("client")
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_string();
    if doc.is_empty() || client.is_empty() || doc.len() > 200 || client.len() > 100 {
        return true;
    }
    let scope = if kind == "join" {
        if let Some(guest) = guest {
            Some(guest.clone())
        } else if let Some(call) = message.get("callSessionId").and_then(Json::as_str) {
            let leg = message.get("callLegId").and_then(Json::as_str).unwrap_or_default();
            if !super::rtc::has_binding(slot.id, call, leg) {
                error(slot, &doc, &client, 403, "join the call first");
                return true;
            }
            Some(moqui_collab::Meeting {
                call_id: call.to_string(),
                leg_id: leg.to_string(),
                user_id: slot.user_id.clone(),
                credential: None,
            })
        } else {
            None
        }
    } else {
        member(&doc, &client, slot.id).and_then(|m| m.meeting)
    };
    if matches!(kind, "awareness" | "update") {
        // the room's grant, which the tick keeps current (moqui_collab::meeting_allows): no service call per frame
        if let Some(scope) = &scope {
            if !moqui_collab::meeting_allows(&doc, &scope.key(), kind == "update") {
                error(slot, &doc, &client, 403, "the call no longer grants this action");
                return true;
            }
        } else if guest.is_some() {
            error(slot, &doc, &client, 403, "join the meeting board first");
            return true;
        }
    }
    match kind {
        "join" => join(factory, slot, doc, client, &message, scope),
        // a large board takes a while to check, and another's save may hold the room: not on the sockets' own threads. The
        // socket's next frame waits for it, so its updates stay in order
        "update" => {
            let (factory, slot) = (Arc::clone(factory), Arc::clone(slot));
            let ran = tokio::task::spawn_blocking(move || update(&factory, &slot, &doc, &client, &message));
            if let Err(err) = ran.await {
                tracing::error!("co-editing: an update was not handled: {err}");
            }
        }
        "awareness" => awareness(factory, slot, &doc, &client, &message),
        "leave" => leave(factory, slot.id, &doc, Some(&client)),
        _ => error(slot, &doc, &client, 400, &format!("unknown collab message {kind}")),
    }
    true
}

fn join(
    factory: &Arc<ExecutionContextFactory>,
    slot: &Arc<Slot>,
    doc: String,
    client: String,
    message: &Json,
    meeting: Option<moqui_collab::Meeting>,
) {
    let vector = match b64().decode(message.get("sv").and_then(Json::as_str).unwrap_or_default()) {
        Ok(vector) => vector,
        Err(_) => return error(slot, &doc, &client, 400, "sv is not base64"),
    };
    // a co-edited file's room is one server's (moqui_collab::text): not in a cluster, whose other servers' editors of
    // the file would be in rooms of their own
    if moqui_collab::text::is_key(&doc) && moqui_core::cluster::has_live_peers(factory) {
        return error(
            slot,
            &doc,
            &client,
            409,
            "files are co-edited on a single server; this one has cluster peers",
        );
    }
    let awareness = message.get("awareness").cloned().unwrap_or(Json::Null);
    let follows = message.get("follows").and_then(Json::as_bool) == Some(true);
    // a socket's presence is bounded: its joins a minute, its clients on one page, an awareness's size (SEC-TLS-113)
    let caps = super::PresenceCaps::of(factory);
    if awareness.to_string().len() > caps.awareness_bytes {
        return error(slot, &doc, &client, 413, "the awareness is too large");
    }
    let others = lock(members()).get(&doc).map_or(0, |list| {
        list.iter()
            .filter(|member| member.slot_id == slot.id && member.client != client)
            .count()
    });
    // the place is held before the join goes off, so joins in flight together count against the cap
    let Some(reserved) = super::reserve(slot.id, &doc, others, caps.room_clients) else {
        return error(
            slot,
            &doc,
            &client,
            429,
            "this connection has as many clients on the page as it may",
        );
    };
    if !super::join_allowed(slot.id, &slot.user_id, &caps) {
        return error(slot, &doc, &client, 429, "too many joins; wait a minute");
    }
    let factory = Arc::clone(factory);
    let slot = Arc::clone(slot);
    if crosses_cluster(&doc) && moqui_core::cluster::has_live_peers(&factory) {
        lock(asked()).insert(doc.clone(), Instant::now());
    }
    tokio::spawn(async move {
        let _reserved = reserved;
        let user_id = slot.user_id.clone();
        let job_doc = doc.clone();
        let scope = meeting.clone();
        let joined = super::on_pool(&factory, move || {
            let joined = moqui_collab::join_scoped(&job_doc, &user_id, &vector, scope);
            if joined.is_ok() {
                ask_names(&job_doc, &user_id);
            }
            Ok(joined)
        })
        .await;
        let joined = match joined {
            Ok(Ok(joined)) => joined,
            Ok(Err(refusal)) => return error(&slot, &doc, &client, refusal.code, &refusal.message),
            Err(err) => return error(&slot, &doc, &client, 503, err.message()),
        };
        let member = Member {
            slot: Arc::downgrade(&slot),
            slot_id: slot.id,
            client: client.clone(),
            user_id: slot.user_id.clone(),
            name: joined.user_name.clone(),
            awareness: awareness.clone(),
            can_edit: joined.can_edit,
            follows,
            meeting,
        };
        let guest = member.guest();
        let mut peer = member.peer();
        let Some(peers) = admit(&factory, &slot, &doc, member) else {
            return;
        };
        let mut answer = json!({"topic": topic(&doc), "type": "joined", "client": client, "canEdit": joined.can_edit,
            "update": b64().encode(&joined.update), "sv": b64().encode(&joined.state_vector), "peers": peers});
        // a co-edited file's room: its seed (new each time it is seeded) and the hash of the file it was seeded from
        if let Some(seed) = &joined.seed {
            answer["seed"] = json!(seed);
        }
        if let Some(hash) = &joined.base_hash {
            answer["hash"] = json!(hash);
        }
        let told = if guest {
            Some(for_guest(&answer))
        } else {
            names::told(&slot.user_id, &answer)
        };
        send(&slot, &told.unwrap_or(answer));
        // written between the state it was answered and its place among those who get the updates: without it, an editor
        // keeps every later one back
        let (late_doc, vector) = (doc.clone(), joined.state_vector);
        let late = super::on_pool(&factory, move || Ok(moqui_collab::written_since(&late_doc, &vector)));
        match late.await {
            Ok(Some(update)) => send(&slot, &server_update(&doc, &update)),
            Ok(None) => {}
            // it joins again
            Err(err) => error(&slot, &doc, &client, 503, err.message()),
        }
        peer["topic"] = json!(topic(&doc));
        peer["type"] = json!("peer");
        peer["joined"] = json!(true);
        broadcast(&doc, Some(&client), &peer);
        publish_remote(&factory, json!({"doc": doc, "peers": [peer], "ask": true}));
    });
}

/// An update of `doc` that is the server's to tell, not one of a client's own.
fn server_update(doc: &str, update: &[u8]) -> Json {
    json!({"topic": topic(doc), "type": "update", "client": "server", "update": b64().encode(update)})
}

/// Ask what `user_id` is told those in `doc` are called, and they of `user_id`.
fn ask_names(doc: &str, user_id: &str) {
    let here = users_of(doc);
    let mut there: Vec<String> = lock(remote())
        .get(doc)
        .map(|list| list.iter().map(|one| user_of(&one.peer)).collect())
        .unwrap_or_default();
    // and those whom the agents there work for, who need not be there
    there.extend(lock(agents()).get(doc).into_iter().flatten().map(user_of));
    names::ask(user_id, here.iter().chain(&there).map(String::as_str));
    for viewer in &here {
        names::ask(viewer, [user_id]);
    }
}

fn users_of(doc: &str) -> BTreeSet<String> {
    let all = lock(members());
    let list = all.get(doc).map_or(&[][..], Vec::as_slice);
    list.iter().map(|member| member.user_id.clone()).collect()
}

fn user_of(peer: &Json) -> String {
    peer["userId"].as_str().unwrap_or_default().to_string()
}

/// Put `member` among the members of `doc`, and answer the others there; none when the socket closed while the join
/// was worked. Its close found no member to take away then, so the member leaves at once, or the room would count it
/// for good and never close (SEC-TLS-111).
fn admit(factory: &ExecutionContextFactory, slot: &Slot, doc: &str, member: Member) -> Option<Vec<Json>> {
    let client = member.client.clone();
    let peers = {
        let mut all = lock(members());
        let list = all.entry(doc.to_string()).or_default();
        // a join again (after a reconnect) replaces the client's place; the room counted it again, so it leaves once
        let had = list
            .iter()
            .position(|known| known.client == client && known.slot_id == slot.id);
        if let Some(index) = had {
            let replaced = list.remove(index);
            count_out(doc, &replaced);
        }
        let mut peers: Vec<Json> = list.iter().map(Member::peer).collect();
        if let Some(elsewhere) = lock(remote()).get(doc) {
            peers.extend(elsewhere.iter().map(|one| one.peer.clone()));
        }
        peers.extend(lock(agents()).get(doc).into_iter().flatten().cloned());
        if member.follows {
            moqui_collab::follows(doc, true);
        }
        list.push(member);
        peers
    };
    if slot.tx.is_closed() {
        leave(factory, slot.id, doc, Some(&client));
        return None;
    }
    Some(peers)
}

fn member(doc: &str, client: &str, slot_id: u64) -> Option<Member> {
    lock(members())
        .get(doc)?
        .iter()
        .find(|m| m.client == client && m.slot_id == slot_id)
        .cloned()
}

/// Credentials and room membership may change after a frame was queued, so a board frame leaves the socket only while
/// one of the socket's memberships of the document still allows it: the one the frame names by `client` when it is
/// the socket's, else any. A meeting membership is answered from the room's grant in memory
/// (`moqui_collab::meeting_allows`, kept current by the tick and `collab-recheck`); a wiki one is the user's, rechecked
/// by the tick, and never a guest's.
pub(super) fn may_deliver(slot: &Slot, text: &str, guest: bool) -> bool {
    if !text.contains("collab:") {
        return true;
    }
    let Ok(frame) = serde_json::from_str::<Json>(text) else {
        return true;
    };
    let Some(doc) = frame
        .get("topic")
        .and_then(Json::as_str)
        .and_then(|topic| topic.strip_prefix("collab:"))
    else {
        return true;
    };
    if frame["type"] == "error" {
        return true;
    }
    let mine: Vec<Member> = lock(members())
        .get(doc)
        .map(|list| list.iter().filter(|m| m.slot_id == slot.id).cloned().collect())
        .unwrap_or_default();
    deliverable(&mine, frame.get("client").and_then(Json::as_str), guest, |scope| {
        moqui_collab::meeting_allows(doc, &scope.key(), false)
    })
}

/// Whether a frame for the socket's memberships `mine` of a document may go out: judged by the membership whose client
/// the frame names, when the socket has it, else by any of them.
fn deliverable(
    mine: &[Member],
    client: Option<&str>,
    guest: bool,
    allows: impl Fn(&moqui_collab::Meeting) -> bool,
) -> bool {
    let allowed = |member: &Member| match &member.meeting {
        Some(scope) => allows(scope),
        None => !guest,
    };
    match mine.iter().find(|member| client == Some(member.client.as_str())) {
        Some(named) => allowed(named),
        None => mine.iter().any(allowed),
    }
}

/// Refused updates in a row past which a socket's clients leave the page.
const REFUSED_IN_A_ROW: u32 = 5;

/// Updates a minute that the document's rules may refuse before the socket's clients leave the page: after each the server
/// makes its copy of a board anew.
const REFUSED_A_MINUTE: u32 = 20;

/// Whether one more update of the socket may be refused by the document's rules this minute.
fn may_be_refused(slot_id: u64) -> bool {
    static REFUSALS: OnceLock<Mutex<HashMap<u64, super::Bucket>>> = OnceLock::new();
    super::take(REFUSALS.get_or_init(Default::default), &slot_id, REFUSED_A_MINUTE)
}

/// Whether the socket may send one more update (`update`) or awareness frame this minute: a token bucket per socket
/// (`PresenceCaps`, SEC-TLS-113).
fn within_rate(caps: &super::PresenceCaps, slot_id: u64, update: bool) -> bool {
    static UPDATES: OnceLock<Mutex<HashMap<u64, super::Bucket>>> = OnceLock::new();
    static AWARENESS: OnceLock<Mutex<HashMap<u64, super::Bucket>>> = OnceLock::new();
    if update {
        super::take(UPDATES.get_or_init(Default::default), &slot_id, caps.updates_per_minute)
    } else {
        super::take(
            AWARENESS.get_or_init(Default::default),
            &slot_id,
            caps.awareness_per_minute,
        )
    }
}

/// The socket's updates refused in a row, by document; one accepted puts it back to none.
fn refused_in_a_row() -> &'static Mutex<HashMap<(u64, String), u32>> {
    static REFUSED: OnceLock<Mutex<HashMap<(u64, String), u32>>> = OnceLock::new();
    REFUSED.get_or_init(Default::default)
}

/// An update over the socket's rate: refused (429), and at the fifth in a row its clients leave the page, told why.
fn refuse_rate(factory: &ExecutionContextFactory, slot: &Slot, doc: &str, client: &str) {
    let count = {
        let mut refused = lock(refused_in_a_row());
        let count = refused.entry((slot.id, doc.to_string())).or_insert(0);
        *count += 1;
        *count
    };
    if count < REFUSED_IN_A_ROW {
        return error(slot, doc, client, 429, "too many updates; slow down");
    }
    lock(refused_in_a_row()).remove(&(slot.id, doc.to_string()));
    error(slot, doc, client, 429, "too many updates; join the page again");
    leave(factory, slot.id, doc, None);
}

/// An update that the document refused: told why, and past [`REFUSED_A_MINUTE`] by its rules the one frame says to join
/// again, as a client goes by the first it gets, and the socket's clients leave.
fn refused(factory: &ExecutionContextFactory, slot: &Slot, doc: &str, client: &str, refusal: &moqui_collab::Refusal) {
    if !matches!(refusal.code, 400 | 413 | 422) || may_be_refused(slot.id) {
        return error(slot, doc, client, refusal.code, &refusal.message);
    }
    let why = "too many updates were refused; join the page again";
    error(slot, doc, client, 429, why);
    leave(factory, slot.id, doc, None);
}

fn update(factory: &ExecutionContextFactory, slot: &Slot, doc: &str, client: &str, message: &Json) {
    let Some(member) = member(doc, client, slot.id) else {
        return error(slot, doc, client, 409, "join the document first");
    };
    if !within_rate(&super::PresenceCaps::of(factory), slot.id, true) {
        return refuse_rate(factory, slot, doc, client);
    }
    let encoded = message.get("update").and_then(Json::as_str).unwrap_or_default();
    let frame_of = |update: &str| json!({"topic": topic(doc), "type": "update", "client": client, "update": update});
    // one that is too large to go to the other servers is refused before any of it is applied
    if let Err(err) = remote_message(json!({"doc": doc, "frame": frame_of(encoded)})) {
        return error(slot, doc, client, 413, err.message());
    }
    let Ok(update) = b64().decode(encoded) else {
        return error(slot, doc, client, 400, "update is not base64");
    };
    let taken = match moqui_collab::apply(doc, &member.actor_key(), &update) {
        Ok(taken) => taken,
        Err(refusal) => return refused(factory, slot, doc, client, &refusal),
    };
    lock(refused_in_a_row()).remove(&(slot.id, doc.to_string()));
    if let Some(id) = message.get("id") {
        send(
            slot,
            &json!({"topic": topic(doc), "type": "ack", "client": client, "id": id}),
        );
    }
    // the update as the room took it, not the sender's bytes: every page then holds what the server's document does
    if taken.is_empty() {
        // as when a page comes back and sends what it has: no change of anyone's
        return;
    }
    if let Some(facade) = factory.entity() {
        moqui_core::watch::document_changed(&facade, doc, &member.actor_key());
    }
    let frame = frame_of(&b64().encode(&taken));
    broadcast(doc, Some(client), &frame);
    publish_remote(factory, json!({"doc": doc, "frame": frame}));
    if member.follows {
        moqui_collab::follows(doc, false);
        change(factory, slot.id, doc, client, |member| member.follows = false);
    }
}

/// Change what the others know of an editor here, and tell them.
fn change(factory: &ExecutionContextFactory, slot_id: u64, doc: &str, client: &str, change: impl FnOnce(&mut Member)) {
    let peer = {
        let mut all = lock(members());
        let list = all.get_mut(doc).map_or(&mut [][..], Vec::as_mut_slice);
        let found = list
            .iter_mut()
            .find(|one| one.slot_id == slot_id && one.client == client);
        let Some(member) = found else { return };
        change(member);
        member.peer()
    };
    let mut frame = peer.clone();
    frame["topic"] = json!(topic(doc));
    frame["type"] = json!("peer");
    frame["joined"] = json!(true);
    broadcast(doc, Some(client), &frame);
    publish_remote(factory, json!({"doc": doc, "peers": [peer]}));
}

fn awareness(factory: &ExecutionContextFactory, slot: &Slot, doc: &str, client: &str, message: &Json) {
    if member(doc, client, slot.id).is_none() {
        return;
    }
    let caps = super::PresenceCaps::of(factory);
    // a cursor's moves past the socket's rate are dropped: the next one carries where it is
    if !within_rate(&caps, slot.id, false) {
        return;
    }
    // an awareness goes to every editor: held to its size (SEC-TLS-113)
    if message
        .get("update")
        .is_some_and(|update| update.to_string().len() > caps.awareness_bytes)
    {
        return error(slot, doc, client, 413, "the awareness is too large");
    }
    let frame = json!({"topic": topic(doc), "type": "awareness", "client": client,
        "update": message.get("update").cloned().unwrap_or(Json::Null)});
    broadcast(doc, Some(client), &frame);
    publish_remote(factory, json!({"doc": doc, "frame": frame}));
}

/// A client leaves a document: `client`, or every client of the socket.
fn leave(factory: &ExecutionContextFactory, slot_id: u64, doc: &str, client: Option<&str>) {
    let left: Vec<Member> = {
        let mut all = lock(members());
        let Some(list) = all.get_mut(doc) else { return };
        let (gone, kept): (Vec<Member>, Vec<Member>) = list
            .drain(..)
            .partition(|member| member.slot_id == slot_id && client.is_none_or(|client| member.client == client));
        *list = kept;
        if list.is_empty() {
            all.remove(doc);
        }
        gone
    };
    for member in left {
        count_out(doc, &member);
        let frame = gone_frame(doc, &member.peer());
        broadcast(doc, None, &frame);
        publish_remote(factory, json!({"doc": doc, "frame": frame}));
    }
}

/// The room counts `member` no more.
fn count_out(doc: &str, member: &Member) {
    if member.follows {
        moqui_collab::follows(doc, false);
    }
    // the room of a co-edited file is asked for the leave itself, which waits for an update in it: not on a socket's thread
    let (doc, actor) = (doc.to_string(), member.actor_key());
    if moqui_collab::text::is_key(&doc) && tokio::runtime::Handle::try_current().is_ok() {
        tokio::task::spawn_blocking(move || moqui_collab::leave_as(&doc, Some(&actor)));
    } else {
        moqui_collab::leave_as(&doc, Some(&actor));
    }
}

fn gone_frame(doc: &str, peer: &Json) -> Json {
    json!({"topic": topic(doc), "type": "peer", "client": peer["client"], "userId": peer["userId"], "name": peer["name"],
        "awareness": peer["awareness"], "legId": peer["legId"], "joined": false})
}

/// The socket closed: its clients leave every document.
pub(super) fn socket_closed(factory: &ExecutionContextFactory, slot_id: u64) {
    lock(refused_in_a_row()).retain(|(slot, _), _| *slot != slot_id);
    let docs: Vec<String> = lock(members())
        .iter()
        .filter(|(_, list)| list.iter().any(|member| member.slot_id == slot_id))
        .map(|(doc, _)| doc.clone())
        .collect();
    for doc in docs {
        leave(factory, slot_id, &doc, None);
    }
}

/// Another server's frame: its update into this server's room, and the frame to this server's editors.
fn deliver_remote(message: &TopicMessage) {
    if message.origin_id == moqui_core::notify::origin_id() {
        return;
    }
    let Some(doc) = message.body.get("doc").and_then(Json::as_str) else {
        return;
    };
    // a co-edited file's room is this server's alone: another's frames of one are not applied or passed on
    if !crosses_cluster(doc) {
        return;
    }
    if let Some(peers) = message.body.get("peers").and_then(Json::as_array) {
        let mut heard = lock(heard());
        heard.push((message.origin_id.clone(), doc.to_string(), peers.clone()));
        if message.body["ask"] == true {
            heard.push((message.origin_id.clone(), doc.to_string(), Vec::new()));
        }
        return;
    }
    if let Some(update) = message
        .body
        .get("frame")
        .filter(|frame| frame.get("type").and_then(Json::as_str) == Some("update"))
        .and_then(|frame| frame.get("update"))
        .and_then(Json::as_str)
        .and_then(|text| b64().decode(text).ok())
    {
        // to this server's editors as its room took it; they wait for one it refuses as the room does, which has it from
        // the stored row at a later tick
        let taken = moqui_collab::apply_remote(doc, &update);
        if !taken.is_empty() {
            let mut frame = message.body["frame"].clone();
            frame["update"] = json!(b64().encode(&taken));
            broadcast(doc, None, &frame);
        }
        return;
    }
    if let Some(frame) = message.body.get("frame") {
        if frame["type"] == "peer" && frame["joined"] == false {
            let gone = |peer: &Json| peer["client"] == frame["client"];
            lock(heard()).iter_mut().for_each(|(_, of, peers)| {
                if of == doc {
                    peers.retain(|peer| !gone(peer));
                }
            });
            if let Some(list) = lock(remote()).get_mut(doc) {
                list.retain(|one| !gone(&one.peer));
            }
        }
        broadcast(doc, None, frame);
    }
}

/// Take in what the other servers said of their editors, answer those that asked, and take out those not heard of any
/// more. Each second, on a request worker.
fn take_heard(factory: &ExecutionContextFactory, say: bool) {
    let news = std::mem::take(&mut *lock(heard()));
    let mut asked: BTreeSet<String> = BTreeSet::new();
    let open: BTreeSet<String> = moqui_collab::open_documents().into_iter().collect();
    for (origin, doc, peers) in news {
        let here = users_of(&doc);
        // one the last has left here is open until its tick, which goes by who edits it elsewhere
        if here.is_empty() && !open.contains(&doc) {
            lock(remote()).remove(&doc);
            continue;
        }
        if peers.is_empty() {
            asked.insert(doc);
            continue;
        }
        for peer in peers {
            let user_id = user_of(&peer);
            for viewer in &here {
                names::ask(viewer, [user_id.as_str()]);
            }
            let known = {
                let mut all = lock(remote());
                let list = all.entry(doc.clone()).or_default();
                let known = list.iter().position(|one| one.peer["client"] == peer["client"]);
                let same = known.is_some_and(|at| list[at].peer == peer);
                if let Some(at) = known {
                    list.remove(at);
                }
                list.push(Remote {
                    origin: origin.clone(),
                    peer: peer.clone(),
                    heard: Instant::now(),
                });
                same
            };
            if !known {
                let mut frame = peer;
                frame["topic"] = json!(topic(&doc));
                frame["type"] = json!("peer");
                frame["joined"] = json!(true);
                broadcast(&doc, None, &frame);
            }
        }
    }
    let ours: Vec<(String, Vec<Json>)> = lock(members())
        .iter()
        .filter(|(doc, _)| say || asked.contains(*doc))
        .map(|(doc, list)| (doc.clone(), list.iter().map(Member::peer).collect()))
        .collect();
    for (doc, peers) in ours {
        publish_remote(factory, json!({"doc": doc, "peers": peers}));
    }
    let mut gone = Vec::new();
    lock(remote()).retain(|doc, list| {
        list.retain(|one| {
            let there = one.heard.elapsed() < HEARD_FOR;
            if !there {
                tracing::debug!(
                    "co-editing: an editor of {doc} on {} was not heard of again",
                    one.origin
                );
                gone.push(gone_frame(doc, &one.peer));
            }
            there
        });
        !list.is_empty()
    });
    for frame in gone {
        let topic = frame["topic"].as_str().unwrap_or_default();
        broadcast(topic.trim_start_matches("collab:"), None, &frame);
    }
}

/// What a tick of the rooms did, to their editors: a save to those on every server; the changes another server stored
/// that a room here lacked (an update relayed to this server and lost, plans/archive/High-Level-Review.md HL-018) to this
/// server's editors only, as every server reads the rows itself.
pub(crate) fn deliver_events(factory: &ExecutionContextFactory, events: Vec<moqui_collab::Event>) {
    for event in events {
        match event {
            moqui_collab::Event::Saved {
                document_key,
                version_name,
                user_id,
                user_name,
            } => {
                let frame = json!({"topic": topic(&document_key), "type": "saved", "versionName": version_name,
                    "userId": user_id, "name": user_name});
                broadcast(&document_key, None, &frame);
                publish_remote(factory, json!({"doc": document_key, "frame": frame}));
            }
            moqui_collab::Event::Update { document_key, update } => {
                broadcast(&document_key, None, &server_update(&document_key, &update));
            }
            // the user may no longer view the page: each client of theirs leaves it, told why (SEC-TLS-112)
            moqui_collab::Event::Revoked { document_key, user_id } => {
                let slots: Vec<(u64, String, std::sync::Weak<Slot>)> = lock(members())
                    .get(&document_key)
                    .map(|list| {
                        list.iter()
                            .filter(|member| member.actor_key() == user_id)
                            .map(|member| (member.slot_id, member.client.clone(), member.slot.clone()))
                            .collect()
                    })
                    .unwrap_or_default();
                let why = if moqui_collab::text::is_key(&document_key) {
                    "you may no longer edit this file"
                } else {
                    "you may no longer view this page"
                };
                for (slot_id, client, slot) in slots {
                    if let Some(slot) = slot.upgrade() {
                        error(&slot, &document_key, &client, 403, why);
                    }
                    leave(factory, slot_id, &document_key, Some(&client));
                }
            }
            // the right to change the page changed and the view stays: each client of the user is told (SEC-TLS-112)
            moqui_collab::Event::CanEdit {
                document_key,
                user_id,
                can_edit,
            } => {
                let slots: Vec<(String, std::sync::Weak<Slot>)> = lock(members())
                    .get(&document_key)
                    .map(|list| {
                        list.iter()
                            .filter(|member| member.actor_key() == user_id)
                            .map(|member| (member.client.clone(), member.slot.clone()))
                            .collect()
                    })
                    .unwrap_or_default();
                for (client, slot) in slots {
                    if let Some(slot) = slot.upgrade() {
                        send(
                            &slot,
                            &json!({"topic": topic(&document_key), "type": "access", "client": client,
                                "canEdit": can_edit}),
                        );
                        change(factory, slot.id, &document_key, &client, |member| {
                            member.can_edit = can_edit
                        });
                    }
                }
            }
        }
    }
}

/// Subscribe to the other servers' frames, and start the tick that writes, saves and closes the rooms.
pub(crate) fn install(factory: &Arc<ExecutionContextFactory>, mut shutdown: tokio::sync::watch::Receiver<bool>) {
    if REMOTE.get().is_none() {
        match moqui_core::notify::subscribe(COLLAB_UPDATE, Arc::new(deliver_remote)) {
            Ok(subscription) => {
                let _ = REMOTE.set(subscription);
            }
            Err(err) => tracing::error!("co-editing: the cluster topic was not subscribed: {}", err.message()),
        }
    }
    if RECHECK.get().is_none() {
        // a call or a room's space changed on some server: its grants here are asked again at the next tick
        let recheck = |message: &TopicMessage| {
            if let Some(call) = message.body.get("callSessionId").and_then(Json::as_str) {
                moqui_collab::recheck_meeting(call);
            }
            if let Some(space) = message.body.get("wikiSpaceId").and_then(Json::as_str) {
                moqui_collab::recheck_space(space);
            }
        };
        match moqui_core::notify::subscribe(COLLAB_RECHECK, Arc::new(recheck)) {
            Ok(subscription) => {
                let _ = RECHECK.set(subscription);
            }
            Err(err) => tracing::error!("co-editing: the recheck topic was not subscribed: {}", err.message()),
        }
    }
    let factory = Arc::clone(factory);
    tokio::spawn(async move {
        let mut every = tokio::time::interval(Duration::from_secs(1));
        let mut said = Instant::now();
        let mut looked: Option<Instant> = None;
        loop {
            tokio::select! {
                _ = every.tick() => {}
                changed = shutdown.changed() => {
                    if changed.is_err() || *shutdown.borrow() {
                        break;
                    }
                }
            }
            if moqui_collab::open_documents().is_empty() {
                // nobody here edits anything
                lock(heard()).clear();
                lock(remote()).clear();
                lock(agents()).clear();
                continue;
            }
            let say = said.elapsed() >= SAY_EVERY;
            if say {
                said = Instant::now();
            }
            let look = looked.is_none_or(|at| at.elapsed() >= AGENTS_EVERY);
            if look {
                looked = Some(Instant::now());
            }
            let job_factory = Arc::clone(&factory);
            match super::on_pool(&factory, move || {
                take_heard(&job_factory, say);
                if look {
                    look_for_agents();
                }
                moqui_collab::tick_beside(&edited_elsewhere());
                Ok(moqui_collab::take_events())
            })
            .await
            {
                Ok(events) => deliver_events(&factory, events),
                Err(err) => tracing::warn!("co-editing: the rooms were not written: {}", err.message()),
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_editors_of_a_page_are_told_of_agents_that_come_go_on_and_leave() {
        let one = |section: &str, edits: bool| moqui_collab::agents::AgentHere {
            document_key: "WikiPage:1".into(),
            agent_key: "k".into(),
            user_id: String::new(),
            agent: "Dev".into(),
            section: section.into(),
            taken: true,
            edits,
            until: 0,
        };
        let at = |section: &str| Agents::from([("WikiPage:1".to_string(), vec![agent_peer(&one(section, true))])]);
        let none = Agents::new();
        let told = |was: &Agents, now: &Agents| {
            let frames = agent_news(was, now);
            let said = |frame: &Json| (frame["joined"] == true, frame["section"].as_str().map(str::to_string));
            assert!(frames
                .iter()
                .all(|frame| frame["client"] == "agent:k" && frame["topic"] == "collab:WikiPage:1"));
            frames.iter().map(said).collect::<Vec<_>>()
        };
        assert_eq!(told(&none, &at("Tasks")), [(true, Some("Tasks".to_string()))]);
        assert_eq!(told(&at("Tasks"), &at("Tasks")), []);
        assert_eq!(told(&at("Tasks"), &at("Notes")), [(true, Some("Notes".to_string()))]);
        assert_eq!(told(&at("Notes"), &none), [(false, None)]);
        assert_eq!(agent_peer(&one("Notes", true))["follows"], false);
        assert_eq!(agent_peer(&one("Notes", false))["follows"], true, "it writes nothing");
    }

    #[test]
    fn an_editor_on_another_server_is_known_here_and_named_as_each_may_see_them() {
        let context = ExecutionContextFactory::test_context();
        let factory = Arc::clone(context.factory());
        let slot = |user: &str| {
            let (tx, rx) = tokio::sync::mpsc::channel(8);
            let slot = Arc::new(Slot {
                id: super::super::NEXT_SOCKET.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
                user_id: user.into(),
                session_id: "session".into(),
                topics: Mutex::new(Default::default()),
                tx,
                overflow: tokio::sync::Notify::new(),
                latest: crate::notws::room::Latest::default(),
                voice: crate::notws::room::OfSlot::default(),
            });
            (slot, rx)
        };
        let member = |slot: &Arc<Slot>, client: &str| Member {
            slot: Arc::downgrade(slot),
            slot_id: slot.id,
            client: client.into(),
            user_id: slot.user_id.clone(),
            name: slot.user_id.clone(),
            awareness: Json::Null,
            can_edit: true,
            follows: true,
            meeting: None,
        };
        let doc = "elsewhere-regression";
        let (ann, mut to_ann) = slot("names-ann");
        let (eve, mut to_eve) = slot("names-eve");
        names::put_for_test("names-ann", "names-bob", "Bob Hill");
        names::put_for_test("names-eve", "names-bob", "");
        assert!(admit(&factory, &ann, doc, member(&ann, "a")).unwrap().is_empty());
        let bob = json!({"client": "b", "userId": "names-bob", "name": "names-bob", "awareness": 7, "canEdit": true,
            "follows": false, "legId": null});
        let hear = |body: Json| {
            deliver_remote(&TopicMessage {
                origin_id: "another-server".into(),
                message_id: "m".into(),
                body,
            });
            take_heard(&factory, false);
        };
        hear(json!({"doc": doc, "peers": [bob], "ask": true}));
        let next = |rx: &mut tokio::sync::mpsc::Receiver<Push>| {
            serde_json::from_str::<Json>(&rx.try_recv().unwrap().text).unwrap()
        };
        let came = next(&mut to_ann);
        assert_eq!((&came["type"], &came["joined"]), (&json!("peer"), &json!(true)));
        assert_eq!(came["name"], "Bob Hill");
        assert!(edited_elsewhere().contains(doc), "no version is made here yet");
        // said again each minute: the same is no news
        hear(json!({"doc": doc, "peers": [bob]}));
        assert!(to_ann.try_recv().is_err());

        let peers = admit(&factory, &eve, doc, member(&eve, "e")).unwrap();
        let clients: Vec<_> = peers.iter().map(|peer| peer["client"].as_str().unwrap()).collect();
        assert_eq!(clients, ["a", "b"], "those here and those elsewhere");
        let answer = json!({"type": "joined", "peers": peers});
        let told = names::told("names-eve", &answer).unwrap();
        assert_eq!(told["peers"][1]["name"], "", "one not named to them");

        // one who only followed is told of as an editor from the first change
        change(&factory, eve.id, doc, "e", |member| member.follows = false);
        assert_eq!(next(&mut to_ann)["follows"], false);
        assert!(to_eve.try_recv().is_err());

        hear(json!({"doc": doc, "frame": gone_frame(doc, &bob)}));
        assert_eq!(next(&mut to_eve)["joined"], false);
        assert!(!lock(remote()).get(doc).is_some_and(|list| !list.is_empty()));
        assert!(!edited_elsewhere().contains(doc));
        let mut looks_on = bob;
        looks_on["follows"] = json!(true);
        hear(json!({"doc": doc, "peers": [looks_on]}));
        assert!(!edited_elsewhere().contains(doc), "one who only follows");
        // asked only now, whom the others have is not known
        lock(asked()).insert(doc.into(), Instant::now());
        assert!(edited_elsewhere().contains(doc));
        lock(asked()).remove(doc);
        lock(remote()).remove(doc);
        lock(members()).remove(doc);
    }

    #[test]
    fn an_oversized_update_is_refused_before_apply_ack_or_broadcast() {
        let context = ExecutionContextFactory::test_context();
        let factory = Arc::clone(context.factory());
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        let slot = Arc::new(Slot {
            id: super::super::NEXT_SOCKET.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            user_id: "editor".into(),
            session_id: "session".into(),
            topics: Mutex::new(Default::default()),
            tx,
            overflow: tokio::sync::Notify::new(),
            latest: crate::notws::room::Latest::default(),
            voice: crate::notws::room::OfSlot::default(),
        });
        let doc = "oversized-regression";
        lock(members()).insert(
            doc.into(),
            vec![Member {
                slot: Arc::downgrade(&slot),
                slot_id: slot.id,
                client: "client".into(),
                user_id: "editor".into(),
                name: "Editor".into(),
                awareness: Json::Null,
                can_edit: true,
                follows: false,
                meeting: None,
            }],
        );
        update(
            &factory,
            &slot,
            doc,
            "client",
            &json!({"id":"ack", "update":"A".repeat(moqui_core::cluster::MAX_CLUSTER_BODY)}),
        );
        lock(members()).remove(doc);
        let response: Json = serde_json::from_str(&rx.try_recv().unwrap().text).unwrap();
        assert_eq!(response["type"], "error");
        assert_eq!(response["code"], 413);
        assert!(rx.try_recv().is_err(), "no acknowledgement or update was broadcast");
        let small = remote_message(json!({"doc":"document", "frame":{"type":"update", "update":"AAAA"}})).unwrap();
        assert!(small.body.get("update").is_none(), "the update is carried once");
        assert_eq!(small.body["frame"]["update"], "AAAA");
    }

    /// Each update that the document refuses is answered with why; the one past those of a minute is answered with one frame,
    /// that the page is to be joined again, and the socket's clients have left.
    #[test]
    fn the_update_refused_past_a_minutes_count_gets_one_frame_that_says_to_join_again() {
        let context = ExecutionContextFactory::test_context();
        let (tx, mut rx) = tokio::sync::mpsc::channel(64);
        let slot = Arc::new(Slot {
            id: super::super::NEXT_SOCKET.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            user_id: "editor".into(),
            session_id: "session".into(),
            topics: Mutex::new(Default::default()),
            tx,
            overflow: tokio::sync::Notify::new(),
            latest: crate::notws::room::Latest::default(),
            voice: crate::notws::room::OfSlot::default(),
        });
        let doc = "refused-often-regression";
        let member = Member {
            slot: Arc::downgrade(&slot),
            slot_id: slot.id,
            client: "client".into(),
            user_id: "editor".into(),
            name: "Editor".into(),
            awareness: Json::Null,
            can_edit: true,
            follows: false,
            meeting: None,
        };
        lock(members()).insert(doc.into(), vec![member]);
        let refusal = moqui_collab::Refusal {
            code: 413,
            message: "too large".into(),
        };
        let mut codes = Vec::new();
        for _ in 0..=REFUSED_A_MINUTE {
            refused(context.factory(), &slot, doc, "client", &refusal);
            while let Ok(push) = rx.try_recv() {
                codes.push(serde_json::from_str::<Json>(&push.text).unwrap()["code"].clone());
            }
        }
        let mut expected = vec![json!(413); REFUSED_A_MINUTE as usize];
        expected.push(json!(429));
        assert_eq!(codes, expected);
        assert!(!lock(members()).contains_key(doc));
    }

    /// A co-edited file's room is one server's: another server's frame of one is neither applied nor passed on, and
    /// its frames are not published (each server would seed the file's room apart).
    #[test]
    fn a_co_edited_files_frames_stay_on_their_server() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        let slot = Arc::new(Slot {
            id: super::super::NEXT_SOCKET.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            user_id: "editor".into(),
            session_id: "session".into(),
            topics: Mutex::new(Default::default()),
            tx,
            overflow: tokio::sync::Notify::new(),
            latest: crate::notws::room::Latest::default(),
            voice: crate::notws::room::OfSlot::default(),
        });
        let member = || Member {
            slot: Arc::downgrade(&slot),
            slot_id: slot.id,
            client: "client".into(),
            user_id: "editor".into(),
            name: "Editor".into(),
            awareness: Json::Null,
            can_edit: true,
            follows: false,
            meeting: None,
        };
        let file = "DevFile:site:service/Things.xml";
        let page = "WikiPage:cluster-frame-regression";
        lock(members()).insert(file.into(), vec![member()]);
        lock(members()).insert(page.into(), vec![member()]);
        let remote = |doc: &str| TopicMessage {
            origin_id: "another-server".into(),
            message_id: "m1".into(),
            body: json!({"doc": doc, "frame": {"topic": topic(doc), "type": "awareness", "client": "other", "update": "AA"}}),
        };
        deliver_remote(&remote(file));
        assert!(
            rx.try_recv().is_err(),
            "a file's frame from another server is not passed on"
        );
        deliver_remote(&remote(page));
        assert!(rx.try_recv().is_ok(), "a wiki page's is");
        lock(members()).remove(file);
        lock(members()).remove(page);
        assert!(!crosses_cluster(file) && crosses_cluster(page));
    }

    /// SEC-TLS-113: a socket keeps at most four clients on one page, and an awareness over 4 KiB goes to no one; both
    /// are refused before the room or the other editors see them.
    #[test]
    fn a_sockets_clients_on_a_page_and_its_awareness_are_bounded() {
        let context = ExecutionContextFactory::test_context();
        let factory = Arc::clone(context.factory());
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        let slot = Arc::new(Slot {
            id: super::super::NEXT_SOCKET.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            user_id: "editor".into(),
            session_id: "session".into(),
            topics: Mutex::new(Default::default()),
            tx,
            overflow: tokio::sync::Notify::new(),
            latest: crate::notws::room::Latest::default(),
            voice: crate::notws::room::OfSlot::default(),
        });
        let doc = "presence-bounds";
        let member = |client: &str| Member {
            slot: Arc::downgrade(&slot),
            slot_id: slot.id,
            client: client.into(),
            user_id: "editor".into(),
            name: "Editor".into(),
            awareness: Json::Null,
            can_edit: true,
            follows: false,
            meeting: None,
        };
        lock(members()).insert(doc.into(), ["a", "b", "c", "d"].map(member).into());
        join(&factory, &slot, doc.into(), "e".into(), &json!({"sv": ""}), None);
        let refused: Json = serde_json::from_str(&rx.try_recv().unwrap().text).unwrap();
        assert_eq!(refused["code"], 429);
        awareness(
            &factory,
            &slot,
            doc,
            "a",
            &json!({"update": {"cursor": "x".repeat(5000)}}),
        );
        lock(members()).remove(doc);
        let refused: Json = serde_json::from_str(&rx.try_recv().unwrap().text).unwrap();
        assert_eq!(refused["code"], 413);
        assert!(rx.try_recv().is_err(), "nothing else was sent");
    }

    /// SEC-TLS-112: a lost edit right is told to the user's clients, and a revoked user's clients are told and leave.
    #[test]
    fn a_revoked_users_clients_are_told_and_leave() {
        let context = ExecutionContextFactory::test_context();
        let factory = Arc::clone(context.factory());
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        let slot = Arc::new(Slot {
            id: super::super::NEXT_SOCKET.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            user_id: "lost".into(),
            session_id: "session".into(),
            topics: Mutex::new(Default::default()),
            tx,
            overflow: tokio::sync::Notify::new(),
            latest: crate::notws::room::Latest::default(),
            voice: crate::notws::room::OfSlot::default(),
        });
        let doc = "revoked-in-host";
        lock(members()).insert(
            doc.into(),
            vec![Member {
                slot: Arc::downgrade(&slot),
                slot_id: slot.id,
                client: "l".into(),
                user_id: "lost".into(),
                name: "Lost".into(),
                awareness: Json::Null,
                can_edit: true,
                follows: false,
                meeting: None,
            }],
        );
        deliver_events(
            &factory,
            vec![moqui_collab::Event::CanEdit {
                document_key: doc.into(),
                user_id: "lost".into(),
                can_edit: false,
            }],
        );
        let told: Json = serde_json::from_str(&rx.try_recv().unwrap().text).unwrap();
        assert_eq!(told["type"], "access");
        assert_eq!(told["canEdit"], false);
        deliver_events(
            &factory,
            vec![moqui_collab::Event::Revoked {
                document_key: doc.into(),
                user_id: "lost".into(),
            }],
        );
        let refused: Json = serde_json::from_str(&rx.try_recv().unwrap().text).unwrap();
        assert_eq!(refused["code"], 403);
        assert!(lock(members()).get(doc).is_none(), "the revoked user's clients left");
    }

    /// SEC-TLS-111: a join worked after its socket closed leaves no member, so the page's room can close.
    #[test]
    fn a_member_admitted_after_its_socket_closed_leaves_at_once() {
        let context = ExecutionContextFactory::test_context();
        let factory = Arc::clone(context.factory());
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        drop(rx);
        let slot = Arc::new(Slot {
            id: super::super::NEXT_SOCKET.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            user_id: "closer".into(),
            session_id: "session".into(),
            topics: Mutex::new(Default::default()),
            tx,
            overflow: tokio::sync::Notify::new(),
            latest: crate::notws::room::Latest::default(),
            voice: crate::notws::room::OfSlot::default(),
        });
        let doc = "closed-before-joined";
        let member = Member {
            slot: Arc::downgrade(&slot),
            slot_id: slot.id,
            client: "c".into(),
            user_id: "closer".into(),
            name: "Closer".into(),
            awareness: Json::Null,
            can_edit: true,
            follows: false,
            meeting: None,
        };
        assert!(admit(&factory, &slot, doc, member).is_none());
        assert!(
            lock(members()).get(doc).is_none(),
            "no member is left of a closed socket"
        );
    }

    /// SEC-TLS-111: the socket's end closes its receiver before it lets the members go, so a join that admits its member
    /// after that (while the socket task still holds the receiver) finds the socket closed and leaves.
    #[test]
    fn a_join_admitted_while_its_socket_ends_finds_it_closed() {
        let context = ExecutionContextFactory::test_context();
        let factory = Arc::clone(context.factory());
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        let slot = Arc::new(Slot {
            id: super::super::NEXT_SOCKET.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            user_id: "ender".into(),
            session_id: "session".into(),
            topics: Mutex::new(Default::default()),
            tx,
            overflow: tokio::sync::Notify::new(),
            latest: crate::notws::room::Latest::default(),
            voice: crate::notws::room::OfSlot::default(),
        });
        super::super::end_socket(&factory, slot.id, &mut rx);
        let doc = "joined-while-ending";
        let member = Member {
            slot: Arc::downgrade(&slot),
            slot_id: slot.id,
            client: "c".into(),
            user_id: "ender".into(),
            name: "Ender".into(),
            awareness: Json::Null,
            can_edit: true,
            follows: false,
            meeting: None,
        };
        assert!(admit(&factory, &slot, doc, member).is_none());
        assert!(
            lock(members()).get(doc).is_none(),
            "the receiver still held, no member is kept"
        );
        drop(rx);
    }

    /// SEC-TLS-113: a socket's updates and awareness frames a minute are each held to their rate, and at the fifth
    /// refused update in a row its clients leave the page.
    #[test]
    fn a_socket_over_its_update_rate_is_refused_then_leaves_the_page() {
        let context = ExecutionContextFactory::test_context();
        let factory = Arc::clone(context.factory());
        let (tx, mut rx) = tokio::sync::mpsc::channel(16);
        let slot = Arc::new(Slot {
            id: super::super::NEXT_SOCKET.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            user_id: "flooder".into(),
            session_id: "session".into(),
            topics: Mutex::new(Default::default()),
            tx,
            overflow: tokio::sync::Notify::new(),
            latest: crate::notws::room::Latest::default(),
            voice: crate::notws::room::OfSlot::default(),
        });
        let mut caps = super::super::PresenceCaps::of(&factory);
        caps.updates_per_minute = 2;
        caps.awareness_per_minute = 1;
        assert!(within_rate(&caps, slot.id, true) && within_rate(&caps, slot.id, true));
        assert!(!within_rate(&caps, slot.id, true), "the third update in the minute");
        assert!(within_rate(&caps, slot.id, false), "awareness has its own bucket");
        assert!(!within_rate(&caps, slot.id, false));

        let doc = "flooded";
        lock(members()).insert(
            doc.into(),
            vec![Member {
                slot: Arc::downgrade(&slot),
                slot_id: slot.id,
                client: "f".into(),
                user_id: "flooder".into(),
                name: "Flooder".into(),
                awareness: Json::Null,
                can_edit: true,
                follows: false,
                meeting: None,
            }],
        );
        for _ in 1..REFUSED_IN_A_ROW {
            refuse_rate(&factory, &slot, doc, "f");
        }
        assert!(lock(members()).get(doc).is_some(), "still on the page before the fifth");
        refuse_rate(&factory, &slot, doc, "f");
        assert!(
            lock(members()).get(doc).is_none(),
            "the fifth in a row takes it off the page"
        );
        let mut codes = Vec::new();
        while let Ok(push) = rx.try_recv() {
            codes.push(serde_json::from_str::<Json>(&push.text).unwrap()["code"].clone());
        }
        assert_eq!(codes, vec![json!(429); REFUSED_IN_A_ROW as usize]);
    }

    /// A socket with two memberships of one board: a frame naming one of its clients is judged by that membership, a
    /// frame naming another socket's client goes out while any of them allows it, and a guest socket's wiki membership
    /// allows nothing.
    #[test]
    fn a_frame_is_judged_by_the_membership_it_names_else_by_any() {
        let meeting = |leg: &str| moqui_collab::Meeting {
            call_id: "call".into(),
            leg_id: leg.into(),
            user_id: "member".into(),
            credential: None,
        };
        let member = |client: &str, scope: Option<moqui_collab::Meeting>| Member {
            slot: Weak::new(),
            slot_id: 1,
            client: client.into(),
            user_id: "member".into(),
            name: "Member".into(),
            awareness: Json::Null,
            can_edit: true,
            follows: false,
            meeting: scope,
        };
        let mine = [
            member("old", Some(meeting("left"))),
            member("new", Some(meeting("kept"))),
        ];
        let allows = |scope: &moqui_collab::Meeting| scope.leg_id == "kept";
        assert!(
            !deliverable(&mine, Some("old"), false, allows),
            "the named membership left"
        );
        assert!(deliverable(&mine, Some("new"), false, allows));
        assert!(
            deliverable(&mine, Some("elsewhere"), false, allows),
            "another membership allows it"
        );
        assert!(deliverable(&mine, None, false, allows));
        assert!(
            !deliverable(&mine[..1], Some("elsewhere"), false, allows),
            "no membership allows it"
        );
        assert!(!deliverable(&[], None, false, allows), "no membership");
        let wiki = [member("wiki", None)];
        assert!(deliverable(&wiki, None, false, allows));
        assert!(
            !deliverable(&wiki, None, true, allows),
            "a guest socket has no wiki membership"
        );
    }
}
