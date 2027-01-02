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

//! The iMessage adapter (plans/archive/Comms-Messaging2.md §5) against a fake BlueBubbles Server on loopback (its REST API:
//! `server/info`, `message/text`, `message/attachment`, `message/:guid`, `message/query`, `attachment/:guid/download`,
//! `react`, `edit`, `unsend`, `typing`, `read` and `webhook`), on an in-memory facade. The rounds are driven one at a
//! time ([`Session::round`]) on a test's clock, with no thread. Not a Mac: docs/interfaces/iMessage.md lists the facts
//! not confirmed.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_core::service::chat_bridge::{
    register_adapter, BridgeInfo, ChatBridgeAdapter as _, Encryption, WebhookRequest, WebhookVerification,
};
use moqui_lib::object::{to_plain_string, Value};
use moqui_lib::sync::lock;
use serde_json::{json, Value as Json};

use super::sync::{slot_of, Round, Session, Slot, Timing, WebhookSettings};
use super::{BlueBubblesAdapter, Config};

const BRIDGE: &str = "BB1";
const BOB: &str = "+15550002";
const CAROL: &str = "carol@example.com";
const DM_GUID: &str = "iMessage;-;+15550002";
const GROUP_GUID: &str = "iMessage;+;chat100";
const DM: &str = "dm:+15550002";
const GROUP: &str = "g:chat100";
const MINUTE: i64 = 60_000;

/// The Mac's password: shaped like one, so built here and never one literal.
fn password() -> String {
    format!("{}{}", "bbTestPass", "0123456789")
}

fn secret() -> String {
    format!("{}{}", "hookSecret", "abcdef")
}

// ---- the fake BlueBubbles ----

#[derive(Clone, Debug)]
struct Seen {
    method: String,
    path: String,
    query: String,
    body: Vec<u8>,
}

impl Seen {
    fn json(&self) -> Json {
        serde_json::from_slice(&self.body).unwrap_or(Json::Null)
    }
}

struct State {
    password: String,
    seen: Vec<Seen>,
    /// Answers given once to the next request whose method and path start as named: a status and its body.
    script: VecDeque<(String, u16, String)>,
    info: Json,
    /// The Mac's messages, in the order they were made.
    messages: Vec<Json>,
    chats: HashMap<String, Json>,
    files: HashMap<String, (String, Vec<u8>)>,
    webhooks: Vec<(u64, String)>,
    next: u64,
    /// The guids the next sends answer, before made-up ones.
    next_guids: VecDeque<String>,
    /// The request being answered is done, and its answer lost.
    dropping: bool,
}

struct Fake {
    base: String,
    state: Arc<Mutex<State>>,
}

fn now() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

impl Fake {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let mut chats = HashMap::new();
        chats.insert(
            DM_GUID.to_string(),
            json!({"guid": DM_GUID, "style": 45, "chatIdentifier": BOB, "displayName": "",
                "participants": [{"address": BOB, "service": "iMessage"}]}),
        );
        chats.insert(
            GROUP_GUID.to_string(),
            json!({"guid": GROUP_GUID, "style": 43, "chatIdentifier": "chat100", "displayName": "Family",
                "participants": [{"address": BOB, "service": "iMessage"}, {"address": CAROL, "service": "iMessage"}]}),
        );
        chats.insert(
            "SMS;-;+15550009".to_string(),
            json!({"guid": "SMS;-;+15550009", "style": 45, "chatIdentifier": "+15550009", "participants": []}),
        );
        let state = Arc::new(Mutex::new(State {
            password: password(),
            seen: Vec::new(),
            script: VecDeque::new(),
            info: json!({"server_version": "1.9.12", "os_version": "15.5", "private_api": true, "helper_connected": true,
                "detected_imessage": "alice@icloud.com", "proxy_service": "Cloudflare"}),
            messages: Vec::new(),
            chats,
            files: HashMap::new(),
            webhooks: Vec::new(),
            next: 0,
            next_guids: VecDeque::new(),
            dropping: false,
        }));
        let served = Arc::clone(&state);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let state = Arc::clone(&served);
                std::thread::spawn(move || serve(stream, &state));
            }
        });
        Self { base, state }
    }

    fn script(&self, prefix: &str, status: u16, body: &str) {
        self.state
            .lock()
            .unwrap()
            .script
            .push_back((prefix.to_string(), status, body.to_string()));
    }

    fn seen(&self, method: &str, prefix: &str) -> Vec<Seen> {
        self.state
            .lock()
            .unwrap()
            .seen
            .iter()
            .filter(|seen| seen.method == method && seen.path.starts_with(prefix))
            .cloned()
            .collect()
    }

    fn info(&self, change: impl FnOnce(&mut Json)) {
        change(&mut self.state.lock().unwrap().info);
    }

    /// A message on the Mac; its guid.
    fn put(&self, message: Json) -> String {
        let guid = message["guid"].as_str().unwrap().to_string();
        self.state.lock().unwrap().messages.push(message);
        guid
    }

    /// A message of `from` in chat `chat` at `at`.
    fn incoming(&self, guid: &str, chat: &str, from: &str, text: &str, at: i64) -> Json {
        let chat = self.state.lock().unwrap().chats[chat].clone();
        json!({"guid": guid, "text": text, "isFromMe": false, "dateCreated": at, "itemType": 0,
            "handle": {"address": from, "service": "iMessage"}, "chats": [chat], "attachments": [],
            "associatedMessageType": null, "associatedMessageGuid": null})
    }

    /// One of the owner's, made on the Mac (an iPhone's, or one this server sent).
    fn mine(&self, guid: &str, chat: &str, text: &str, at: i64) -> Json {
        let mut message = self.incoming(guid, chat, "", text, at);
        message["isFromMe"] = json!(true);
        message["handle"] = Json::Null;
        message
    }

    /// Change message `guid` on the Mac.
    fn change(&self, guid: &str, change: impl FnOnce(&mut Json)) {
        let mut state = self.state.lock().unwrap();
        let message = state
            .messages
            .iter_mut()
            .find(|message| message["guid"] == guid)
            .unwrap();
        change(message);
    }

    fn message(&self, guid: &str) -> Json {
        self.state
            .lock()
            .unwrap()
            .messages
            .iter()
            .find(|message| message["guid"] == guid)
            .cloned()
            .unwrap()
    }

    fn file(&self, guid: &str, content_type: &str, bytes: &[u8]) {
        self.state
            .lock()
            .unwrap()
            .files
            .insert(guid.to_string(), (content_type.to_string(), bytes.to_vec()));
    }

    fn webhooks(&self) -> Vec<String> {
        self.state
            .lock()
            .unwrap()
            .webhooks
            .iter()
            .map(|(_, url)| url.clone())
            .collect()
    }
}

fn envelope(status: u16, data: &Json) -> (u16, String, Vec<u8>) {
    (
        status,
        "application/json".to_string(),
        json!({"status": status, "message": "Success", "data": data})
            .to_string()
            .into_bytes(),
    )
}

fn refusal(status: u16, message: &str) -> (u16, String, Vec<u8>) {
    (
        status,
        "application/json".to_string(),
        json!({"status": status, "message": message, "error": {"type": "Error", "message": message}})
            .to_string()
            .into_bytes(),
    )
}

/// A multipart body's fields and its file: (fields, file name, content type, bytes).
fn multipart(seen: &Seen, boundary: &str) -> (HashMap<String, String>, String, String, Vec<u8>) {
    let marker = format!("--{boundary}");
    let body = &seen.body;
    let mut fields = HashMap::new();
    let (mut name, mut kind, mut bytes) = (String::new(), String::new(), Vec::new());
    let mut at = 0;
    let find = |from: usize, what: &[u8]| {
        body[from..]
            .windows(what.len())
            .position(|w| w == what)
            .map(|p| p + from)
    };
    while let Some(start) = find(at, marker.as_bytes()) {
        let head_start = start + marker.len() + 2;
        let Some(head_end) = find(head_start, b"\r\n\r\n") else {
            break;
        };
        let head = String::from_utf8_lossy(&body[head_start..head_end]).to_string();
        let Some(end) = find(head_end + 4, format!("\r\n{marker}").as_bytes()) else {
            break;
        };
        let value = &body[head_end + 4..end];
        let field = head
            .split("name=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .unwrap_or_default();
        if let Some(file) = head.split("filename=\"").nth(1).and_then(|rest| rest.split('"').next()) {
            name = file.to_string();
            kind = head
                .lines()
                .find_map(|line| line.strip_prefix("Content-Type: "))
                .unwrap_or_default()
                .to_string();
            bytes = value.to_vec();
        } else {
            fields.insert(field.to_string(), String::from_utf8_lossy(value).to_string());
        }
        at = end + 2;
    }
    (fields, name, kind, bytes)
}

/// The fake's answer to one request.
fn answer(state: &Mutex<State>, seen: &Seen, content_type: &str) -> Option<(u16, String, Vec<u8>)> {
    let mut state = state.lock().unwrap();
    state.seen.push(seen.clone());
    let key = format!("{} {}", seen.method, seen.path);
    if let Some(at) = state
        .script
        .iter()
        .position(|(prefix, _, _)| key.starts_with(prefix.as_str()))
    {
        let (_, status, body) = state.script.remove(at).unwrap();
        if status == 0 && body == "keep" {
            // done as usual, then no answer: the answer lost
            state.dropping = true;
        } else if status == 0 {
            // no answer at all
            return None;
        } else {
            return Some((status, "application/json".to_string(), body.into_bytes()));
        }
    }
    let param = |name: &str| {
        moqui_core::web::form_pairs(&seen.query)
            .into_iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value)
    };
    if param("password").as_deref() != Some(state.password.as_str()) {
        return Some(refusal(401, "You are not authorized to access this resource"));
    }
    let Some(path) = seen.path.strip_prefix("/api/v1") else {
        return Some(refusal(404, "not found"));
    };
    let decoded = moqui_core::web::percent_decode_path(path);
    let parts: Vec<&str> = decoded.trim_start_matches('/').split('/').collect();
    let private = state.info["private_api"] == true && state.info["helper_connected"] == true;
    let make = |state: &mut State, mut message: Json| {
        state.next += 1;
        let guid = state
            .next_guids
            .pop_front()
            .unwrap_or_else(|| format!("SENT-{}", state.next));
        message["guid"] = json!(guid);
        message["isFromMe"] = json!(true);
        message["dateCreated"] = json!(now());
        message["itemType"] = json!(0);
        state.messages.push(message.clone());
        message
    };
    let body = seen.json();
    match (seen.method.as_str(), parts.as_slice()) {
        ("GET", ["server", "info"]) => Some(envelope(200, &state.info.clone())),
        ("POST", ["message", "text"]) => {
            if body["method"] == "private-api" && !private {
                return Some(refusal(500, "iMessage Private API Helper is not connected!"));
            }
            let chat = state.chats.get(body["chatGuid"].as_str().unwrap_or_default()).cloned();
            let message = make(
                &mut state,
                json!({"text": body["message"], "chats": [chat], "tempGuid": body["tempGuid"],
                    "threadOriginatorGuid": body["selectedMessageGuid"]}),
            );
            Some(envelope(200, &message))
        }
        ("POST", ["message", "attachment"]) => {
            let boundary = content_type.split("boundary=").nth(1).unwrap_or_default().to_string();
            let (fields, name, kind, bytes) = multipart(seen, &boundary);
            state.next += 1;
            let file = format!("ATT-{}", state.next);
            state.files.insert(file.clone(), (kind.clone(), bytes));
            let chat = state
                .chats
                .get(fields.get("chatGuid").map(String::as_str).unwrap_or_default())
                .cloned();
            let message = make(
                &mut state,
                json!({"text": "\u{FFFC}", "chats": [chat], "tempGuid": fields.get("tempGuid"),
                    "attachments": [{"guid": file, "mimeType": kind, "transferName": name}]}),
            );
            Some(envelope(200, &message))
        }
        ("POST", ["message", "query"]) => {
            let after = body["after"].as_i64().unwrap_or(0);
            let offset = usize::try_from(body["offset"].as_u64().unwrap_or(0)).unwrap_or(0);
            let limit = usize::try_from(body["limit"].as_u64().unwrap_or(1000)).unwrap_or(1000);
            let mut list: Vec<Json> = state
                .messages
                .iter()
                .filter(|message| message["dateCreated"].as_i64().unwrap_or(0) >= after)
                .cloned()
                .collect();
            list.sort_by_key(|message| message["dateCreated"].as_i64().unwrap_or(0));
            let page: Vec<Json> = list.into_iter().skip(offset).take(limit).collect();
            Some(envelope(200, &Json::Array(page)))
        }
        ("POST", ["message", "react"]) => {
            if !private {
                return Some(refusal(500, "iMessage Private API is not enabled!"));
            }
            let chat = state.chats.get(body["chatGuid"].as_str().unwrap_or_default()).cloned();
            // the Mac's own tapback, which comes back as one of ours
            let target = body["selectedMessageGuid"].as_str().unwrap_or_default().to_string();
            make(
                &mut state,
                json!({"text": "", "chats": [chat], "associatedMessageType": body["reaction"],
                    "associatedMessageGuid": format!("p:0/{target}")}),
            );
            let message = state
                .messages
                .iter()
                .find(|message| message["guid"] == target.as_str())
                .cloned();
            Some(envelope(200, &message.unwrap_or(Json::Null)))
        }
        ("POST", ["message", guid, action @ ("edit" | "unsend")]) => {
            if !private {
                return Some(refusal(500, "iMessage Private API is not enabled!"));
            }
            let at = now();
            let Some(message) = state.messages.iter_mut().find(|message| message["guid"] == *guid) else {
                return Some(refusal(404, "Message does not exist!"));
            };
            if *action == "edit" {
                message["text"] = body["editedMessage"].clone();
                message["dateEdited"] = json!(at);
            } else {
                message["dateRetracted"] = json!(at);
            }
            let message = message.clone();
            Some(envelope(200, &message))
        }
        ("GET", ["message", guid]) => match state.messages.iter().find(|message| message["guid"] == *guid) {
            Some(message) => Some(envelope(200, &message.clone())),
            None => Some(refusal(404, "Message does not exist!")),
        },
        ("GET", ["attachment", guid, "download"]) => match state.files.get(*guid) {
            Some((kind, bytes)) => Some((200, kind.clone(), bytes.clone())),
            None => Some(refusal(404, "Attachment does not exist!")),
        },
        ("POST" | "DELETE", ["chat", _, "typing"]) => {
            if !private {
                return Some(refusal(500, "iMessage Private API is not enabled!"));
            }
            Some(envelope(200, &Json::Null))
        }
        ("POST", ["chat", _, "read"]) => Some(envelope(200, &Json::Null)),
        ("GET", ["webhook"]) => {
            let list: Vec<Json> = state
                .webhooks
                .iter()
                .map(|(id, url)| json!({"id": id, "url": url, "events": ["*"]}))
                .collect();
            Some(envelope(200, &Json::Array(list)))
        }
        ("POST", ["webhook"]) => {
            let url = body["url"].as_str().unwrap_or_default().to_string();
            if !state.webhooks.iter().any(|(_, known)| *known == url) {
                state.next += 1;
                let id = state.next;
                state.webhooks.push((id, url.clone()));
            }
            Some(envelope(200, &json!({"url": url})))
        }
        ("DELETE", ["webhook", id]) => {
            state.webhooks.retain(|(known, _)| known.to_string() != *id);
            Some(envelope(200, &Json::Null))
        }
        _ => Some(refusal(404, "not found")),
    }
}

fn serve(mut stream: TcpStream, state: &Mutex<State>) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 8192];
    let head_end = loop {
        let Ok(read) = stream.read(&mut chunk) else { return };
        if read == 0 {
            return;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(at) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
            break at + 4;
        }
    };
    let head = String::from_utf8_lossy(&buffer[..head_end]).to_string();
    let mut lines = head.split("\r\n");
    let request_line = lines.next().unwrap_or_default().to_string();
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_string()))
        .collect();
    let header = |name: &str| {
        headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
            .unwrap_or_default()
    };
    let length: usize = header("content-length").parse().unwrap_or(0);
    while buffer.len() < head_end + length {
        let Ok(read) = stream.read(&mut chunk) else { return };
        if read == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
    let mut parts = request_line.split(' ');
    let method = parts.next().unwrap_or_default().to_string();
    let target = parts.next().unwrap_or_default().to_string();
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    let seen = Seen {
        method,
        path: path.to_string(),
        query: query.to_string(),
        body: buffer[head_end..].to_vec(),
    };
    let answered = answer(state, &seen, &header("content-type"));
    if std::mem::take(&mut state.lock().unwrap().dropping) {
        let _ = stream.shutdown(std::net::Shutdown::Both);
        return;
    }
    match answered {
        Some((status, content_type, body)) => {
            let head = format!(
                "HTTP/1.1 {status} X\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
            let _ = stream.flush();
        }
        None => {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }
}

// ---- the bed ----

struct Bed {
    ctx: ExecutionContext,
    facade: EntityFacade,
    fake: Fake,
    adapter: BlueBubblesAdapter,
    session: std::cell::RefCell<Session>,
}

fn text(value: &str) -> Value {
    Value::string(value)
}

fn row(facade: &EntityFacade, entity: &str, fields: &[(&str, Value)]) {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut row = facade.make_value(entity).unwrap();
    for (field, value) in fields {
        row.set(*field, value.clone());
    }
    row.create(facade).unwrap();
}

fn call(name: &str, parameters: &[(&str, Value)]) -> BTreeMap<String, Value> {
    let parameters: BTreeMap<String, Value> = parameters
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect();
    moqui_core::service::call::sync(name, &parameters).unwrap_or_else(|err| panic!("{name}: {err}"))
}

fn errors() -> String {
    ExecutionContext::with_current(|ec| {
        let text = ec.message().errors().join("\n");
        ec.message().clear_errors();
        text
    })
    .unwrap_or_default()
}

fn ok(name: &str, parameters: &[(&str, Value)]) -> BTreeMap<String, Value> {
    let out = call(name, parameters);
    let errors = errors();
    assert!(errors.is_empty(), "{name}: {errors}");
    out
}

fn out_text(out: &BTreeMap<String, Value>, key: &str) -> String {
    out.get(key).map(to_plain_string).unwrap_or_default()
}

fn login(user_id: &str) {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    moqui_core::user::internal_login_user(user_id).unwrap();
}

fn config(base: &str) -> Json {
    json!({"serverUrl": base, "password": password(), "ownerUserId": "alice", "webhookSecret": secret(),
        "allowInternalAddresses": true, "sync": false})
}

/// The webhook settings of a server with webhooks on and a public address.
fn public_webhooks() -> Option<WebhookSettings> {
    Some(WebhookSettings {
        enabled: true,
        public_url: Some("https://chat.example.test".to_string()),
    })
}

/// alice's Apple ID (alice@icloud.com: a direct chat with Bob, the group Family with Bob and Carol) as bridge BB1 on a
/// fake BlueBubbles; bob is another local user.
fn bed() -> Bed {
    let ctx = ExecutionContextFactory::test_context_in(
        "",
        moqui_core::service::ServicePools::inline(),
        moqui_core::context::framework_dir(),
    );
    // the replay cache MoquiDefaultConf.xml declares (moqui.security.hmac.replay), which a test context has not
    ctx.factory()
        .cache()
        .get_or_create("moqui.security.hmac.replay")
        .unwrap();
    let facade = moqui_core::testing::open();
    // the files (dbresource://) are kept in tables the in-memory facade has
    facade.assume_db_tables();
    ctx.factory().set_entity(facade.clone());
    let fake = Fake::start();
    let adapter = BlueBubblesAdapter::default();
    register_adapter(ctx.factory(), Arc::new(adapter.clone()));
    {
        let _entered = ctx.enter();
        for (id, name) in [("alice", "Alice Adams"), ("bob", "Bob Brown")] {
            row(
                &facade,
                "moqui.security.UserAccount",
                &[
                    ("userId", text(id)),
                    ("username", text(id)),
                    ("userFullName", text(name)),
                ],
            );
        }
        row(
            &facade,
            "moqui.chat.ChatBridge",
            &[
                ("chatBridgeId", text(BRIDGE)),
                ("typeEnumId", text("CbtIMessage")),
                ("adapterName", text("bluebubbles")),
                ("name", text("iMessage of Alice")),
                ("ownerUserId", text("alice")),
                ("statusId", text("CbsNotConnected")),
                ("configJson", text(&config(&fake.base).to_string())),
                ("createdDate", Value::I64(now())),
            ],
        );
    }
    Bed {
        ctx,
        facade,
        fake,
        adapter,
        session: std::cell::RefCell::new(Session::with_webhooks(Some(WebhookSettings {
            enabled: false,
            public_url: None,
        }))),
    }
}

impl Bed {
    fn info(&self) -> BridgeInfo {
        self.slot().info
    }

    fn slot(&self) -> Slot {
        let _authz = self.ctx.disable_authz();
        slot_of(&self.facade, BRIDGE).unwrap().unwrap()
    }

    /// One round, `offset` milliseconds from now.
    fn round_at(&self, offset: i64) -> Round {
        let slot = self.slot();
        let _authz = self.ctx.disable_authz();
        self.session
            .borrow_mut()
            .round(self.adapter.inner(), &self.facade, &slot, now() + offset)
    }

    fn round(&self) -> Round {
        self.round_at(0)
    }

    fn configure(&self, change: impl FnOnce(&mut Json)) {
        let mut config = self.slot().info.config;
        change(&mut config);
        let _authz = self.ctx.disable_authz();
        let mut row = self
            .facade
            .find("moqui.chat.ChatBridge")
            .unwrap()
            .eq("chatBridgeId", text(BRIDGE))
            .one()
            .unwrap()
            .unwrap();
        row.set("configJson", text(&config.to_string()));
        row.update(&self.facade).unwrap();
    }

    fn bridge_field(&self, field: &str) -> String {
        self.one("moqui.chat.ChatBridge", &[("chatBridgeId", text(BRIDGE))])
            .unwrap()
            .get(field)
            .cloned()
            .unwrap_or_default()
    }

    /// A webhook of `kind` naming `guid`, with `secret`, and the read of what it names. Its body has the message's
    /// dates, as the Mac's has.
    fn webhook(&self, kind: &str, guid: &str, secret: &str) -> (u16, String) {
        let mut data = json!({"guid": guid, "text": "a body that is never read"});
        for message in &self.fake.state.lock().unwrap().messages {
            if message["guid"] == guid {
                for date in ["dateEdited", "dateRetracted", "dateDelivered", "dateRead"] {
                    data[date] = message[date].clone();
                }
            }
        }
        let request = WebhookRequest {
            method: "POST".to_string(),
            url: format!("/channels/{BRIDGE}/webhook?secret={}", super::api::encode(secret)),
            headers: vec![("content-type".to_string(), "application/json".to_string())],
            body: json!({"type": kind, "data": data}).to_string().into_bytes(),
            client_ip: "127.0.0.1".to_string(),
            now_millis: now(),
        };
        let answer = self.adapter.webhook(&self.info(), &request);
        for _ in 0..1000 {
            if lock(&self.adapter.inner().named).is_idle() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        (answer.status, String::from_utf8_lossy(&answer.body).to_string())
    }

    fn one(&self, entity: &str, fields: &[(&str, Value)]) -> Option<BTreeMap<String, String>> {
        let _authz = self.ctx.disable_authz();
        let mut find = self.facade.find(entity).unwrap();
        for (name, value) in fields {
            find = find.eq(name, value.clone());
        }
        find.list().unwrap().values().first().map(|row| {
            row.fields()
                .iter()
                .map(|(name, value)| (name.to_string(), to_plain_string(value)))
                .collect()
        })
    }

    fn count(&self, entity: &str, fields: &[(&str, Value)]) -> i64 {
        let _authz = self.ctx.disable_authz();
        let mut find = self.facade.find(entity).unwrap();
        for (name, value) in fields {
            find = find.eq(name, value.clone());
        }
        find.count().unwrap()
    }

    fn room(&self, external: &str) -> String {
        self.one(
            "moqui.chat.ChatRoomBridge",
            &[("chatBridgeId", text(BRIDGE)), ("externalRoomId", text(external))],
        )
        .unwrap_or_else(|| panic!("no room {external}"))["chatRoomId"]
            .clone()
    }

    /// The messages of a room: (sender actor, body HTML, reply's eventSeq, edited), oldest first; a deleted one's body
    /// is `[deleted]`.
    fn messages(&self, room: &str) -> Vec<(String, String, String, bool)> {
        let _authz = self.ctx.disable_authz();
        self.facade
            .find("moqui.chat.ChatEvent")
            .unwrap()
            .eq("chatRoomId", text(room))
            .eq("eventTypeEnumId", text("CetMessage"))
            .order_by("eventSeq", false)
            .list()
            .unwrap()
            .values()
            .iter()
            .map(|row| {
                let get = |name: &str| row.get(name).map(to_plain_string).unwrap_or_default();
                let body_of = |content: &str| {
                    serde_json::from_str::<Json>(content).unwrap_or(Json::Null)["body"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string()
                };
                // its latest edit's words, else its own
                let edit = self
                    .facade
                    .find("moqui.chat.ChatEvent")
                    .unwrap()
                    .eq("chatRoomId", text(room))
                    .eq("eventTypeEnumId", text("CetEdit"))
                    .eq("editsEventSeq", row.get("eventSeq").cloned().unwrap_or(Value::Null))
                    .order_by("eventSeq", true)
                    .list()
                    .unwrap()
                    .values()
                    .first()
                    .map(|edit| body_of(&edit.get("contentJson").map(to_plain_string).unwrap_or_default()));
                let body = if !get("redactedDate").is_empty() {
                    "[deleted]".to_string()
                } else {
                    edit.clone().unwrap_or_else(|| body_of(&get("contentJson")))
                };
                (get("senderActorId"), body, get("replyToEventSeq"), edit.is_some())
            })
            .collect()
    }

    /// The reactions on event `seq` of `room` not taken back: (sender actor, key).
    fn reactions(&self, room: &str, seq: i64) -> Vec<(String, String)> {
        let _authz = self.ctx.disable_authz();
        self.facade
            .find("moqui.chat.ChatEvent")
            .unwrap()
            .eq("chatRoomId", text(room))
            .eq("eventTypeEnumId", text("CetReaction"))
            .eq("relatesToEventSeq", Value::I64(seq))
            .order_by("eventSeq", false)
            .list()
            .unwrap()
            .values()
            .iter()
            .filter(|row| {
                row.get("redactedDate")
                    .is_none_or(|date| to_plain_string(date).is_empty())
            })
            .map(|row| {
                let content = row.get("contentJson").map(to_plain_string).unwrap_or_default();
                (
                    row.get("senderActorId").map(to_plain_string).unwrap_or_default(),
                    serde_json::from_str::<Json>(&content).unwrap_or(Json::Null)["key"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string(),
                )
            })
            .collect()
    }

    /// The local event of the Mac's `guid` in room `external`.
    fn seq_of(&self, external: &str, guid: &str) -> i64 {
        self.one(
            "moqui.chat.ChatEventExternal",
            &[
                ("chatBridgeId", text(BRIDGE)),
                ("externalRoomId", text(external)),
                ("externalEventId", text(guid)),
            ],
        )
        .unwrap_or_else(|| panic!("no event {guid}"))["eventSeq"]
            .parse()
            .unwrap()
    }

    /// The actor of a person on the bridge.
    fn actor_of(&self, address: &str) -> String {
        let person = self
            .one(
                "moqui.chat.ChatExternalUser",
                &[("chatBridgeId", text(BRIDGE)), ("externalUserId", text(address))],
            )
            .unwrap_or_else(|| panic!("no person {address}"));
        self.one(
            "moqui.chat.ChatActor",
            &[("chatExternalUserId", text(&person["chatExternalUserId"]))],
        )
        .unwrap()["chatActorId"]
            .clone()
    }

    /// `user` writes `body` (HTML) in the room; its eventSeq.
    fn send(&self, user: &str, room: &str, body: &str, extra: &[(&str, Value)]) -> i64 {
        login(user);
        let mut parameters = vec![("chatRoomId", text(room)), ("body", text(body))];
        parameters.extend(extra.iter().cloned());
        let out = ok("org.moqui.chat.ChatServices.send#Message", &parameters);
        out_text(&out, "eventSeq").parse().unwrap()
    }

    fn react(&self, room: &str, seq: i64, key: &str, mode: &str) {
        login("alice");
        ok(
            "org.moqui.chat.ChatServices.react#Message",
            &[
                ("chatRoomId", text(room)),
                ("eventSeq", Value::I64(seq)),
                ("key", text(key)),
                ("mode", text(mode)),
            ],
        );
    }

    /// A delivery round now.
    fn deliver(&self) {
        let _authz = self.ctx.disable_authz();
        ok(
            "org.moqui.chat.ChatBridgeServices.run#BridgeDeliveries",
            &[("nowMillis", Value::I64(now()))],
        );
    }

    /// The delivery of event `seq` of `room`: (state, reason, remote id, last error, receipt).
    fn delivery(&self, room: &str, seq: i64) -> (String, String, String, String, String) {
        let row = self
            .one(
                "moqui.chat.ChatBridgeDelivery",
                &[("chatRoomId", text(room)), ("eventSeq", Value::I64(seq))],
            )
            .unwrap_or_else(|| panic!("no delivery of {seq}"));
        let get = |name: &str| row.get(name).cloned().unwrap_or_default();
        (
            get("statusId"),
            get("reasonCode"),
            get("remoteEventId"),
            get("lastError"),
            get("receiptStatus"),
        )
    }

    /// A file alice put in a room.
    fn upload(&self, room: &str, name: &str, content_type: &str, bytes: &[u8]) -> String {
        let _authz = self.ctx.disable_authz();
        let mut file = self.facade.make_value("moqui.chat.ChatAttachment").unwrap();
        file.set_sequenced_id_primary(&self.facade).unwrap();
        let id = file.get("chatAttachmentId").map(to_plain_string).unwrap();
        let location = format!("dbresource://chat/{room}/{id}/{name}");
        self.ctx.factory().resource().write_bytes(&location, bytes).unwrap();
        for (field, value) in [
            ("chatRoomId", text(room)),
            ("location", text(&location)),
            ("fileName", text(name)),
            ("contentType", text(content_type)),
            ("fileSize", Value::I64(i64::try_from(bytes.len()).unwrap())),
            ("uploadedByUserId", text("alice")),
        ] {
            file.set(field, value);
        }
        file.create(&self.facade).unwrap();
        id
    }

    fn status(&self) -> (String, String) {
        (self.bridge_field("statusId"), self.bridge_field("lastError"))
    }

    /// Bob's message in the direct chat, caught up: its room.
    fn dm_from_bob(&self, guid: &str, words: &str) -> String {
        self.fake
            .put(self.fake.incoming(guid, DM_GUID, BOB, words, now() - 5 * MINUTE));
        self.round();
        self.room(DM)
    }
}

// ---- the tests ----

/// The capabilities follow the Mac: tapbacks with the Private API, edit and unsend with it on macOS 13 or later; iMessage
/// is end to end between Apple devices and decrypted on the Mac; the webhook's secret is checked on the local node from
/// the URL's query.
#[test]
fn the_capabilities_follow_the_macs_private_api_and_macos() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    assert_eq!(
        bed.round(),
        Round {
            taken: 0,
            complete: true
        }
    );
    assert_eq!(bed.status().0, "CbsConnected");
    let caps = bed.adapter.capabilities(&bed.info());
    assert!(caps.reaction && caps.edit && caps.delete && !caps.idempotent);
    assert_eq!(caps.encryption, Encryption::BridgeDecrypted);
    assert_eq!(
        bed.adapter.webhook_verification(),
        WebhookVerification::CoreQuery { parameter: "secret" }
    );
    // macOS 12: tapbacks, no edit or unsend
    bed.fake.info(|info| info["os_version"] = json!("12.7.4"));
    bed.round();
    let caps = bed.adapter.capabilities(&bed.info());
    assert!(caps.reaction && !caps.edit && !caps.delete);
    // the Private API off: none of them, and a tapback is refused before the change
    bed.fake.info(|info| info["helper_connected"] = json!(false));
    bed.round();
    let caps = bed.adapter.capabilities(&bed.info());
    assert!(!caps.reaction && !caps.edit && !caps.delete);
    let room = bed.dm_from_bob("IN-1", "hello");
    let seq = bed.seq_of(DM, "IN-1");
    login("alice");
    call(
        "org.moqui.chat.ChatServices.react#Message",
        &[
            ("chatRoomId", text(&room)),
            ("eventSeq", Value::I64(seq)),
            ("key", text("❤️")),
            ("mode", text("add")),
        ],
    );
    errors();
    assert!(bed.reactions(&room, seq).is_empty(), "refused before the change");
    assert!(bed.fake.seen("POST", "/api/v1/message/react").is_empty());
    // the health on the bridge
    let health: Json = serde_json::from_str(&bed.bridge_field("healthJson")).unwrap();
    assert_eq!(health["serverVersion"], "1.9.12");
    assert_eq!(health["helperConnected"], false);
    assert_eq!(health["imessageAddress"], "alice@icloud.com");
    assert_eq!(health["webhook"]["on"], false);
    // below 1.9.10: not connected
    bed.fake.info(|info| info["server_version"] = json!("1.9.9"));
    bed.round();
    let (status, error) = bed.status();
    assert_eq!(status, "CbsNotConnected");
    assert!(error.starts_with("oldServer"), "{error}");
}

/// A text and a photo each way: Bob's text and picture come in (the picture fetched from the Mac with the password, its
/// address kept without it); alice's text goes with its tempGuid and her photo as a file of its own, the file's guid
/// kept as the message's too, so its echo is known.
#[test]
fn a_text_and_a_photo_each_way() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    bed.fake.file("PIC-1", "image/jpeg", b"jpeg bytes");
    let mut photo = bed
        .fake
        .incoming("IN-1", DM_GUID, BOB, "\u{FFFC}Look", now() - 5 * MINUTE);
    photo["attachments"] = json!([{"guid": "PIC-1", "mimeType": "image/jpeg", "transferName": "IMG_1.jpeg"}]);
    bed.fake.put(photo);
    bed.round();
    let room = bed.room(DM);
    let messages = bed.messages(&room);
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(messages[0].1.contains("Look"));
    assert_eq!(messages[0].0, bed.actor_of(BOB));
    let file = bed
        .one("moqui.chat.ChatAttachment", &[("chatRoomId", text(&room))])
        .expect("the photo kept");
    assert_eq!(file["contentType"], "image/jpeg");
    let fetched = bed.fake.seen("GET", "/api/v1/attachment/PIC-1/download");
    assert_eq!(fetched.len(), 1);
    assert!(fetched[0].query.contains("password="));
    // the room: alice owns it, named for Bob's address
    assert_eq!(
        bed.one("moqui.chat.ChatRoom", &[("chatRoomId", text(&room))]).unwrap()["roomName"],
        BOB
    );
    assert_eq!(
        bed.one("moqui.chat.ChatRoomBridge", &[("chatRoomId", text(&room))])
            .unwrap()["externalThreadId"],
        DM_GUID
    );

    let seq = bed.send("alice", &room, "<p>Nice!</p>", &[]);
    let picture = bed.upload(&room, "beach.png", "image/png", b"png bytes");
    let with_file = bed.send(
        "alice",
        &room,
        "",
        &[("chatAttachmentIdList", Value::List(vec![text(&picture)]))],
    );
    bed.deliver();
    let (state, _, remote, error, _) = bed.delivery(&room, seq);
    assert_eq!(state, "CdsAccepted", "{error}");
    let sent = bed.fake.seen("POST", "/api/v1/message/text");
    assert_eq!(sent.len(), 1);
    let body = sent[0].json();
    assert_eq!(body["chatGuid"], DM_GUID);
    assert_eq!(body["message"], "Nice!");
    assert_eq!(body["method"], "apple-script");
    assert!(body["tempGuid"].as_str().unwrap().starts_with("mq-"));
    assert_eq!(bed.fake.message(&remote)["text"], "Nice!");
    let (state, _, file_remote, error, _) = bed.delivery(&room, with_file);
    assert_eq!(state, "CdsAccepted", "{error}");
    assert!(file_remote.starts_with("SENT-"));
    let files = bed.fake.seen("POST", "/api/v1/message/attachment");
    assert_eq!(files.len(), 1);
    let file = bed.fake.message(&file_remote)["attachments"][0].clone();
    assert_eq!(file["transferName"], "beach.png");
    assert_eq!(file["mimeType"], "image/png");
    // the Mac's copies of both come back as ours, and are left
    bed.round_at(5 * MINUTE);
    assert_eq!(bed.messages(&room).len(), 3);
}

/// A reply each way: Bob's inline reply names the message it replies to; alice's goes through the Private API with
/// the message's guid, and as a plain message without it.
#[test]
fn a_reply_each_way() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let room = bed.dm_from_bob("IN-1", "Dinner?");
    let first = bed.seq_of(DM, "IN-1");
    let mut reply = bed.fake.incoming("IN-2", DM_GUID, BOB, "At six", now() - 4 * MINUTE);
    reply["threadOriginatorGuid"] = json!("IN-1");
    bed.fake.put(reply);
    bed.round();
    let messages = bed.messages(&room);
    assert_eq!(messages[1].2, first.to_string(), "{messages:?}");

    bed.send("alice", &room, "<p>Yes</p>", &[("replyToEventSeq", Value::I64(first))]);
    bed.deliver();
    let sent = bed.fake.seen("POST", "/api/v1/message/text");
    let body = sent.last().unwrap().json();
    assert_eq!(body["method"], "private-api");
    assert_eq!(body["selectedMessageGuid"], "IN-1");
    // without the Private API: plain
    bed.fake.info(|info| info["private_api"] = json!(false));
    bed.round();
    bed.send("alice", &room, "<p>Sure</p>", &[("replyToEventSeq", Value::I64(first))]);
    bed.deliver();
    let body = bed.fake.seen("POST", "/api/v1/message/text").last().unwrap().json();
    assert_eq!(body["method"], "apple-script");
    assert!(body.get("selectedMessageGuid").is_none());
}

/// Tapbacks: Carol's love in the group comes in as her ❤️, and her removal takes it; alice's 👍 goes as a like and its
/// echo is left; her removal goes as -like; a tapback alice made on her iPhone is hers here, and its removal takes it;
/// an emoji tapback's emoji comes from its text; each tapback is taken once, however often it is read.
#[test]
fn tapbacks_each_way_with_their_removals() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let t = now() - 30 * MINUTE;
    bed.fake
        .put(bed.fake.incoming("IN-1", GROUP_GUID, BOB, "Photos are up", t));
    bed.round();
    let room = bed.room(GROUP);
    assert_eq!(
        bed.one("moqui.chat.ChatRoom", &[("chatRoomId", text(&room))]).unwrap()["roomName"],
        "Family"
    );
    let seq = bed.seq_of(GROUP, "IN-1");
    let tapback = |guid: &str, from: &str, kind: Json, words: &str, at: i64| {
        let mut message = bed.fake.incoming(guid, GROUP_GUID, from, words, at);
        message["associatedMessageType"] = kind;
        message["associatedMessageGuid"] = json!("p:0/IN-1");
        if from.is_empty() {
            message["isFromMe"] = json!(true);
            message["handle"] = Json::Null;
        }
        message
    };
    bed.fake
        .put(tapback("TB-1", CAROL, json!("love"), "Loved “Photos are up”", t + 1));
    bed.fake.put(tapback(
        "TB-2",
        BOB,
        json!(2006),
        "Reacted 🎉 to “Photos are up”",
        t + 2,
    ));
    bed.round();
    let carol = bed.actor_of(CAROL);
    let bob = bed.actor_of(BOB);
    let reactions = bed.reactions(&room, seq);
    assert!(reactions.contains(&(carol.clone(), "❤️".to_string())), "{reactions:?}");
    assert!(reactions.contains(&(bob.clone(), "🎉".to_string())), "{reactions:?}");
    // read again (the recheck): nothing twice
    bed.session
        .borrow_mut()
        .recheck(bed.adapter.inner(), &bed.facade, &bed.slot(), now());
    assert_eq!(bed.reactions(&room, seq).len(), 2);
    bed.fake.put(tapback(
        "TB-3",
        CAROL,
        json!("-love"),
        "Removed a heart from “Photos are up”",
        t + 3,
    ));
    bed.round();
    assert_eq!(bed.reactions(&room, seq), vec![(bob.clone(), "🎉".to_string())]);

    // alice's own from here, its echo, and its removal
    bed.react(&room, seq, "👍", "add");
    bed.deliver();
    let reacted = bed.fake.seen("POST", "/api/v1/message/react");
    assert_eq!(reacted.len(), 1);
    assert_eq!(reacted[0].json()["reaction"], "like");
    assert_eq!(reacted[0].json()["selectedMessageGuid"], "IN-1");
    bed.round_at(5 * MINUTE);
    let mine: Vec<(String, String)> = bed
        .reactions(&room, seq)
        .into_iter()
        .filter(|(actor, _)| actor == "alice")
        .collect();
    assert_eq!(
        mine,
        vec![("alice".to_string(), "👍".to_string())],
        "the echo is not a second"
    );
    bed.react(&room, seq, "👍", "remove");
    bed.deliver();
    assert_eq!(
        bed.fake.seen("POST", "/api/v1/message/react").last().unwrap().json()["reaction"],
        "-like"
    );
    // another emoji is not one of iMessage's six
    bed.react(&room, seq, "🎉", "add");
    bed.deliver();
    assert_eq!(
        bed.count(
            "moqui.chat.ChatBridgeDelivery",
            &[("chatRoomId", text(&room)), ("reasonCode", text("reactionNotCarried"))]
        ),
        1
    );

    // alice on her iPhone: hers here, then taken back there
    bed.fake
        .put(tapback("TB-4", "", json!("laugh"), "Laughed at “Photos are up”", now()));
    bed.round_at(5 * MINUTE);
    assert!(bed
        .reactions(&room, seq)
        .contains(&("alice".to_string(), "😂".to_string())));
    bed.fake
        .put(tapback("TB-5", "", json!("-laugh"), "Removed a laugh", now()));
    bed.round_at(5 * MINUTE);
    assert!(!bed.reactions(&room, seq).iter().any(|(_, key)| key == "😂"));
}

/// Bob's edit twice and his unsend come in each once, by their own ids (a repeat read changes nothing); alice's edit
/// and unsend go through the Private API, and are refused without it.
#[test]
fn edits_and_unsends_each_way() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let room = bed.dm_from_bob("IN-1", "Dinner at 6");
    bed.fake.change("IN-1", |message| {
        message["text"] = json!("Dinner at 7");
        message["dateEdited"] = json!(now() - 3 * MINUTE);
    });
    assert_eq!(bed.webhook("updated-message", "IN-1", &secret()).0, 200);
    bed.webhook("updated-message", "IN-1", &secret());
    let messages = bed.messages(&room);
    assert!(messages[0].1.contains("Dinner at 7") && messages[0].3, "{messages:?}");
    bed.fake.change("IN-1", |message| {
        message["text"] = json!("Dinner at 8");
        message["dateEdited"] = json!(now() - 2 * MINUTE);
    });
    bed.webhook("updated-message", "IN-1", &secret());
    assert!(bed.messages(&room)[0].1.contains("Dinner at 8"));
    let edits = bed.count(
        "moqui.chat.ChatEvent",
        &[("chatRoomId", text(&room)), ("eventTypeEnumId", text("CetEdit"))],
    );
    assert_eq!(edits, 2);
    bed.fake
        .change("IN-1", |message| message["dateRetracted"] = json!(now() - MINUTE));
    bed.webhook("updated-message", "IN-1", &secret());
    bed.webhook("updated-message", "IN-1", &secret());
    assert_eq!(bed.messages(&room)[0].1, "[deleted]");
    assert_eq!(
        bed.count(
            "moqui.chat.ChatEvent",
            &[("chatRoomId", text(&room)), ("eventTypeEnumId", text("CetRedaction"))]
        ),
        1
    );

    // alice's own
    let seq = bed.send("alice", &room, "<p>See you</p>", &[]);
    bed.deliver();
    let remote = bed.delivery(&room, seq).2;
    login("alice");
    ok(
        "org.moqui.chat.ChatServices.edit#Message",
        &[
            ("chatRoomId", text(&room)),
            ("eventSeq", Value::I64(seq)),
            ("body", text("<p>See you soon</p>")),
        ],
    );
    bed.deliver();
    let edited = bed.fake.seen("POST", &format!("/api/v1/message/{remote}/edit"));
    assert_eq!(edited.len(), 1);
    assert_eq!(edited[0].json()["editedMessage"], "See you soon");
    login("alice");
    ok(
        "org.moqui.chat.ChatServices.redact#Message",
        &[("chatRoomId", text(&room)), ("eventSeq", Value::I64(seq))],
    );
    bed.deliver();
    assert_eq!(
        bed.fake.seen("POST", &format!("/api/v1/message/{remote}/unsend")).len(),
        1
    );
    // the Mac's refusal (past iMessage's window) fails the change with its words
    let late = bed.send("alice", &room, "<p>Typo</p>", &[]);
    bed.deliver();
    let late_remote = bed.delivery(&room, late).2;
    bed.fake.script(
        &format!("POST /api/v1/message/{late_remote}/edit"),
        400,
        &json!({"status": 400, "error": {"message": "Message is too old to edit"}}).to_string(),
    );
    login("alice");
    ok(
        "org.moqui.chat.ChatServices.edit#Message",
        &[
            ("chatRoomId", text(&room)),
            ("eventSeq", Value::I64(late)),
            ("body", text("<p>Typed</p>")),
        ],
    );
    bed.deliver();
    let refused = bed
        .one(
            "moqui.chat.ChatBridgeDelivery",
            &[("chatRoomId", text(&room)), ("reasonCode", text("networkRefused"))],
        )
        .expect("the edit refused");
    assert!(refused["lastError"].contains("too old"), "{refused:?}");
}

/// A message of ours delivered, then read: its receipts, which a repeat does not change; a send the Mac could not make
/// fails its delivery.
#[test]
fn a_delivery_then_a_read() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let room = bed.dm_from_bob("IN-1", "hi");
    let seq = bed.send("alice", &room, "<p>Hello</p>", &[]);
    bed.deliver();
    let remote = bed.delivery(&room, seq).2;
    bed.fake
        .change(&remote, |message| message["dateDelivered"] = json!(now()));
    bed.webhook("updated-message", &remote, &secret());
    assert_eq!(bed.delivery(&room, seq).4, "delivered");
    bed.fake.change(&remote, |message| message["dateRead"] = json!(now()));
    bed.webhook("updated-message", &remote, &secret());
    bed.webhook("updated-message", &remote, &secret());
    assert_eq!(bed.delivery(&room, seq).4, "read");
    let failing = bed.send("alice", &room, "<p>Again</p>", &[]);
    bed.deliver();
    let remote = bed.delivery(&room, failing).2;
    bed.fake.change(&remote, |message| message["error"] = json!(22));
    bed.webhook("message-send-error", &remote, &secret());
    let (state, reason, ..) = bed.delivery(&room, failing);
    assert_eq!((state.as_str(), reason.as_str()), ("CdsFailed", "deliveryFailed"));
}

/// Our send's echo, when the webhook comes before the send returns, is held and then left; a message alice sent on her
/// iPhone is held until it is three minutes old (the catch-up's mark stops before it), then taken as hers.
#[test]
fn our_echo_is_left_and_the_owners_own_message_is_hers() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let room = bed.dm_from_bob("IN-1", "hi");
    // the Mac made it and its webhook came first: held, nothing stored
    bed.fake.put(bed.fake.mine("ECHO-1", DM_GUID, "On my way", now()));
    assert_eq!(bed.webhook("new-message", "ECHO-1", &secret()).0, 200);
    assert_eq!(bed.messages(&room).len(), 1, "held");
    // then the send answers that guid
    bed.fake
        .state
        .lock()
        .unwrap()
        .next_guids
        .push_back("ECHO-1".to_string());
    let seq = bed.send("alice", &room, "<p>On my way</p>", &[]);
    bed.deliver();
    assert_eq!(bed.delivery(&room, seq).2, "ECHO-1");
    // alice's own, on her iPhone
    let sent_at = now() + 5;
    bed.fake
        .put(bed.fake.mine("PHONE-1", DM_GUID, "Sent from my iPhone", sent_at));
    let young = bed.round();
    assert!(!young.complete, "held: the mark stops before it");
    let cursor: i64 = bed.bridge_field("syncCursor").parse().unwrap();
    assert!(cursor < sent_at, "the mark is before the held message: {cursor}");
    assert_eq!(bed.messages(&room).len(), 2);
    let old = bed.round_at(4 * MINUTE);
    assert!(old.complete);
    let messages = bed.messages(&room);
    assert_eq!(messages.len(), 3, "{messages:?}");
    assert_eq!(messages[2].0, "alice");
    assert!(messages[2].1.contains("Sent from my iPhone"));
}

/// alice's edit on her iPhone, twice, and her unsend there come in as hers, each once, and go back to no bridge; a
/// message she unsent before it was ever taken stays out.
#[test]
fn the_owners_edits_and_unsend_from_the_iphone_are_hers() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let room = bed.dm_from_bob("IN-1", "hi");
    bed.fake
        .put(bed.fake.mine("PHONE-1", DM_GUID, "Running late", now() - 5 * MINUTE));
    bed.round();
    assert_eq!(bed.messages(&room)[1].0, "alice");
    for (words, ago) in [("Running very late", 2), ("Here soon", 1)] {
        bed.fake.change("PHONE-1", |message| {
            message["text"] = json!(words);
            message["dateEdited"] = json!(now() - ago * MINUTE);
        });
        // taken before, so a webhook brings it at once; a repeat changes nothing
        bed.webhook("updated-message", "PHONE-1", &secret());
        bed.webhook("updated-message", "PHONE-1", &secret());
        let messages = bed.messages(&room);
        assert!(messages[1].1.contains(words) && messages[1].3, "{messages:?}");
    }
    let edits = |kind: &str| {
        bed.count(
            "moqui.chat.ChatEvent",
            &[
                ("chatRoomId", text(&room)),
                ("eventTypeEnumId", text(kind)),
                ("senderUserId", text("alice")),
            ],
        )
    };
    assert_eq!(edits("CetEdit"), 2);
    bed.fake
        .change("PHONE-1", |message| message["dateRetracted"] = json!(now()));
    bed.webhook("updated-message", "PHONE-1", &secret());
    bed.round_at(5 * MINUTE);
    assert_eq!(bed.messages(&room)[1].1, "[deleted]");
    assert_eq!(edits("CetRedaction"), 1);
    assert_eq!(
        bed.count("moqui.chat.ChatBridgeDelivery", &[("chatRoomId", text(&room))]),
        0,
        "nothing goes back to the Mac"
    );
    // unsent before it was ever taken
    let mut gone = bed.fake.mine("PHONE-2", DM_GUID, "Oops", now() - 5 * MINUTE);
    gone["dateRetracted"] = json!(now() - 4 * MINUTE);
    bed.fake.put(gone);
    bed.round_at(6 * MINUTE);
    assert_eq!(bed.messages(&room).len(), 2);
}

/// alice's edit and unsend from here come back from the Mac as echoes, never a second time, also an edit whose webhook
/// comes before its send answers (by its words, or by its send under way, claimed or waiting to retry, when the words are
/// a later edit's); an older iPhone edit come late, before our edit's echo, is stale behind ours; her edit and unsend on the iPhone of messages
/// sent from here come in as hers, an edit of other words too while one of ours stays uncertain.
#[test]
fn our_own_edit_and_unsend_are_taken_once() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let room = bed.dm_from_bob("IN-1", "hi");
    let seq = bed.send("alice", &room, "<p>See you</p>", &[]);
    bed.deliver();
    let remote = bed.delivery(&room, seq).2;
    let edit = |body: &str| {
        login("alice");
        ok(
            "org.moqui.chat.ChatServices.edit#Message",
            &[
                ("chatRoomId", text(&room)),
                ("eventSeq", Value::I64(seq)),
                ("body", text(body)),
            ],
        );
    };
    let count = |kind: &str| {
        bed.count(
            "moqui.chat.ChatEvent",
            &[("chatRoomId", text(&room)), ("eventTypeEnumId", text(kind))],
        )
    };
    edit("<p>See you soon</p>");
    bed.deliver();
    // an older edit of the iPhone's, come after ours was taken and before its echo: stale behind ours
    let ours = bed.fake.message(&remote);
    bed.fake.change(&remote, |message| {
        message["text"] = json!("Old words");
        message["dateEdited"] = json!(ours["dateEdited"].as_i64().unwrap() - 10_000);
    });
    bed.webhook("updated-message", &remote, &secret());
    assert_eq!(count("CetEdit"), 1);
    // then our own edit's echo, twice
    bed.fake.change(&remote, |message| *message = ours.clone());
    bed.webhook("updated-message", &remote, &secret());
    bed.webhook("updated-message", &remote, &secret());
    assert_eq!(count("CetEdit"), 1);
    // the Mac's webhook before the send answers
    edit("<p>See you at 6</p>");
    bed.fake.change(&remote, |message| {
        message["text"] = json!("See you at 6");
        message["dateEdited"] = json!(now() + 500);
    });
    bed.webhook("updated-message", &remote, &secret());
    bed.deliver();
    bed.webhook("updated-message", &remote, &secret());
    assert_eq!(count("CetEdit"), 2);
    // her own on the iPhone
    bed.fake.change(&remote, |message| {
        message["text"] = json!("See you at 7");
        message["dateEdited"] = json!(now() + 1_000);
    });
    bed.webhook("updated-message", &remote, &secret());
    bed.deliver();
    assert_eq!(count("CetEdit"), 3);
    let messages = bed.messages(&room);
    assert!(messages[1].1.contains("See you at 7"), "{messages:?}");
    assert_eq!(
        bed.fake.seen("POST", &format!("/api/v1/message/{remote}/edit")).len(),
        2,
        "her iPhone's edit is not sent back"
    );
    // two quick edits: the Mac tells of the first while its send is under way, with the second's words already here
    edit("<p>Half past 7</p>");
    edit("<p>Quarter to 8</p>");
    // a field of the room's pending deliveries
    let pending = |field: &str, value: Value| {
        let _authz = bed.ctx.disable_authz();
        bed.facade
            .find("moqui.chat.ChatBridgeDelivery")
            .unwrap()
            .eq("chatRoomId", text(&room))
            .eq("statusId", text("CdsPending"))
            .update_all([(field.to_string(), value)])
            .unwrap();
    };
    let lease = |owner: Value| pending("leaseOwner", owner);
    lease(text("another-node"));
    bed.fake.change(&remote, |message| {
        message["text"] = json!("Half past 7");
        message["dateEdited"] = json!(now() + 2_000);
    });
    bed.webhook("updated-message", &remote, &secret());
    assert_eq!(count("CetEdit"), 5);
    let messages = bed.messages(&room);
    assert!(messages[1].1.contains("Quarter to 8"), "{messages:?}");
    lease(Value::Null);
    bed.deliver();
    // again while the sends wait to retry (tried once, no lease): still under way
    edit("<p>Nine</p>");
    edit("<p>Ten</p>");
    pending("attemptCount", Value::I64(1));
    bed.fake.change(&remote, |message| {
        message["text"] = json!("Nine");
        message["dateEdited"] = json!(now() + 3_000);
    });
    bed.webhook("updated-message", &remote, &secret());
    assert_eq!(count("CetEdit"), 7);
    bed.deliver();
    // one of ours left uncertain: an edit of other words on the iPhone is still hers
    edit("<p>Eleven</p>");
    pending("statusId", text("CdsUncertain"));
    bed.fake.change(&remote, |message| {
        message["text"] = json!("Twelve, from my phone");
        message["dateEdited"] = json!(now() + 5_000);
    });
    bed.webhook("updated-message", &remote, &secret());
    assert_eq!(count("CetEdit"), 9);
    let messages = bed.messages(&room);
    assert!(messages[1].1.contains("Twelve, from my phone"), "{messages:?}");
    login("alice");
    ok(
        "org.moqui.chat.ChatServices.redact#Message",
        &[("chatRoomId", text(&room)), ("eventSeq", Value::I64(seq))],
    );
    bed.deliver();
    bed.webhook("updated-message", &remote, &secret());
    assert_eq!(count("CetRedaction"), 1);
    // an unsend on the iPhone of one sent from here
    let typo = bed.send("alice", &room, "<p>Typo</p>", &[]);
    bed.deliver();
    let typo_remote = bed.delivery(&room, typo).2;
    bed.fake
        .change(&typo_remote, |message| message["dateRetracted"] = json!(now()));
    bed.webhook("updated-message", &typo_remote, &secret());
    bed.deliver();
    assert_eq!(count("CetRedaction"), 2);
    assert_eq!(bed.messages(&room)[2].1, "[deleted]");
    assert!(bed
        .fake
        .seen("POST", &format!("/api/v1/message/{typo_remote}/unsend"))
        .is_empty());
}

/// The webhook: a wrong secret is refused as unsigned; it is answered before the message it names is read; one naming a
/// guid the Mac does not know ingests nothing; its body is never read (the message is fetched), and one event is read
/// once; a webhook event id keeps an edit and a read of one message apart.
#[test]
fn a_webhook_is_checked_by_its_secret_and_only_names_a_message() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    bed.round();
    assert_eq!(bed.webhook("new-message", "IN-1", "wrong").0, 401);
    let (status, body) = bed.webhook("new-message", "NOT-THERE", &secret());
    assert_eq!((status, body.contains("queued")), (200, true), "{body}");
    bed.fake
        .put(bed.fake.incoming("IN-1", DM_GUID, BOB, "the Mac's words", now()));
    bed.webhook("new-message", "IN-1", &secret());
    let room = bed.room(DM);
    let messages = bed.messages(&room);
    assert_eq!(messages.len(), 1);
    assert!(messages[0].1.contains("the Mac's words"));
    let reads = || bed.fake.seen("GET", "/api/v1/message/IN-1").len();
    let before = reads();
    let (status, body) = bed.webhook("new-message", "IN-1", &secret());
    assert_eq!((status, body.contains("duplicate")), (200, true), "{body}");
    assert_eq!(reads(), before, "one event is read once");
    // an SMS chat through the iPhone stays on the SMS bridge
    let mut sms = bed
        .fake
        .incoming("SMS-1", "SMS;-;+15550009", "+15550009", "a text", now());
    sms["handle"]["service"] = json!("SMS");
    bed.fake.put(sms);
    bed.webhook("new-message", "SMS-1", &secret());
    assert_eq!(
        bed.count("moqui.chat.ChatRoomBridge", &[("chatBridgeId", text(BRIDGE))]),
        1
    );
    // the event ids of an edit and a read differ
    let key = |data: Json| {
        let request = WebhookRequest {
            method: "POST".to_string(),
            url: format!("/channels/{BRIDGE}/webhook?secret=x"),
            headers: Vec::new(),
            body: json!({"type": "updated-message", "data": data})
                .to_string()
                .into_bytes(),
            client_ip: String::new(),
            now_millis: 0,
        };
        bed.adapter.webhook_event_id(&bed.info(), &request).unwrap().event_id
    };
    assert_eq!(key(json!({"guid": "G", "dateEdited": 5})), "bb:updated-message:G:5:::");
    assert_ne!(
        key(json!({"guid": "G", "dateEdited": 5})),
        key(json!({"guid": "G", "dateEdited": 5, "dateRead": 9}))
    );
}

/// The webhook is made on the Mac only with webhooks on and a public address, at the bridge's path with its secret;
/// with them off the old one goes and the catch-up alone brings messages, as the health says.
#[test]
fn the_webhook_is_registered_only_with_an_address_and_the_old_one_deleted() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    bed.fake.state.lock().unwrap().webhooks.push((
        900,
        format!("https://old.example.test/channels/{BRIDGE}/webhook?secret=old"),
    ));
    bed.fake
        .state
        .lock()
        .unwrap()
        .webhooks
        .push((901, "https://someone.else.test/hook".to_string()));
    // no public address: the old one of this bridge goes, another's stays
    bed.round();
    assert_eq!(bed.fake.webhooks(), vec!["https://someone.else.test/hook".to_string()]);
    let health: Json = serde_json::from_str(&bed.bridge_field("healthJson")).unwrap();
    assert_eq!(health["webhook"]["on"], false);
    assert!(health["webhook"]["reason"]
        .as_str()
        .unwrap()
        .contains("webhooks-enabled"));
    // on, with an address: made once, at the bridge's path with its secret
    *bed.session.borrow_mut() = Session::with_webhooks(public_webhooks());
    bed.round();
    bed.round();
    let wanted = format!(
        "https://chat.example.test/channels/{BRIDGE}/webhook?secret={}",
        secret()
    );
    assert_eq!(
        bed.fake.webhooks(),
        vec!["https://someone.else.test/hook".to_string(), wanted.clone()]
    );
    assert_eq!(bed.fake.seen("POST", "/api/v1/webhook").len(), 1);
    let made = bed.fake.seen("POST", "/api/v1/webhook")[0].json();
    assert_eq!(
        made["events"],
        json!([
            "new-message",
            "updated-message",
            "message-send-error",
            "group-name-change"
        ])
    );
    // a new secret: the old address goes, the new one is made
    bed.configure(|config| config["webhookSecret"] = json!("another-secret"));
    bed.round();
    assert_eq!(
        bed.fake.webhooks(),
        vec![
            "https://someone.else.test/hook".to_string(),
            format!("https://chat.example.test/channels/{BRIDGE}/webhook?secret=another-secret")
        ]
    );
}

/// Only the node that holds the bridge's lease registers its webhook and catches up; another takes over when it stops.
#[test]
fn the_webhook_is_registered_only_by_the_lease_holder() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    bed.configure(|config| config["sync"] = json!(true));
    let quick = || Timing {
        pass: Duration::from_millis(50),
        lease: Duration::from_secs(2),
        node_max: 10,
        webhooks: public_webhooks(),
    };
    let wait_until = |what: &str, done: &dyn Fn() -> bool| {
        let until = std::time::Instant::now() + Duration::from_secs(8);
        while !done() {
            assert!(std::time::Instant::now() < until, "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let a = BlueBubblesAdapter::with_timing(quick());
    a.start(&bed.info()).unwrap();
    let held = |adapter: &BlueBubblesAdapter| adapter.coordinator().is_some_and(|c| c.held().contains(BRIDGE));
    wait_until("node a holds and registers", &|| {
        held(&a) && bed.fake.webhooks().len() == 1
    });
    let b = BlueBubblesAdapter::with_timing(quick());
    b.start(&bed.info()).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert!(!held(&b), "node b waits while node a holds it");
    assert_eq!(
        bed.fake.seen("GET", "/api/v1/webhook").len(),
        1,
        "only the holder asks the Mac"
    );
    a.coordinator().unwrap().stop_all();
    wait_until("node b takes over", &|| {
        held(&b) && bed.fake.seen("GET", "/api/v1/webhook").len() == 2
    });
    assert_eq!(bed.fake.webhooks().len(), 1, "the same address, not a second");
    b.coordinator().unwrap().stop_all();
}

/// The catch-up takes what a lost webhook missed, and its mark holds at a message that failed until it is taken; the
/// recheck of the last day brings an edit a lost webhook carried; a new bridge's backfill pages through its history.
#[test]
fn the_catch_up_the_recheck_and_the_backfill() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let t = now() - 10 * MINUTE;
    *bed.session.borrow_mut() = Session::with_webhooks(Some(WebhookSettings {
        enabled: false,
        public_url: None,
    }))
    .paged(2);
    for (index, words) in ["one", "two", "three", "four", "five"].iter().enumerate() {
        bed.fake.put(bed.fake.incoming(
            &format!("IN-{index}"),
            DM_GUID,
            BOB,
            words,
            t + i64::try_from(index).unwrap(),
        ));
    }
    let round = bed.round();
    assert_eq!(
        round,
        Round {
            taken: 5,
            complete: true
        }
    );
    let queries = bed.fake.seen("POST", "/api/v1/message/query");
    assert_eq!(queries.len(), 3, "pages of 2");
    assert_eq!(queries[1].json()["offset"], 2);
    let room = bed.room(DM);
    assert_eq!(bed.messages(&room).len(), 5);
    let cursor: i64 = bed.bridge_field("syncCursor").parse().unwrap();
    assert_eq!(cursor, t + 4);
    // a lost webhook: the next round takes it; a message whose room cannot be made stops the mark before it
    bed.fake.put(bed.fake.incoming("IN-5", DM_GUID, BOB, "six", t + 5));
    let mut broken = bed.fake.incoming("IN-6", GROUP_GUID, BOB, "seven", t + 6);
    broken["chats"][0]["guid"] = json!("iMessage;+;chat!bad");
    bed.fake.put(broken);
    bed.fake.put(bed.fake.incoming("IN-7", DM_GUID, BOB, "eight", t + 7));
    bed.round();
    assert_eq!(bed.messages(&room).len(), 7);
    assert_eq!(
        bed.bridge_field("syncCursor"),
        (t + 7).to_string(),
        "a chat not carried is left on purpose"
    );
    // a failed page holds the mark until the next round takes it
    bed.fake.put(bed.fake.incoming("IN-8", DM_GUID, BOB, "nine", t + 8));
    bed.fake.script("POST /api/v1/message/query", 500, "{}");
    let failed = bed.round();
    assert!(!failed.complete);
    assert_eq!(bed.bridge_field("syncCursor"), (t + 7).to_string());
    bed.round();
    assert_eq!(bed.bridge_field("syncCursor"), (t + 8).to_string());
    // an edit whose webhook was lost: only the recheck sees it
    bed.fake.change("IN-0", |message| {
        message["text"] = json!("one, edited");
        message["dateEdited"] = json!(now());
    });
    bed.round();
    assert!(!bed.messages(&room)[0].1.contains("edited"));
    bed.session
        .borrow_mut()
        .recheck(bed.adapter.inner(), &bed.facade, &bed.slot(), now());
    assert!(bed.messages(&room)[0].1.contains("one, edited"));
}

/// Messages too long for one page all come: the catch-up reads fewer a page.
#[test]
fn a_catch_up_of_long_messages_reads_fewer_a_page() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let t = now() - 10 * MINUTE;
    for index in 0..60 {
        // texts through the iPhone, which are left: only their length counts here
        let mut long = bed.fake.incoming(
            &format!("SMS-{index}"),
            "SMS;-;+15550009",
            "+15550009",
            "a text",
            t + index,
        );
        long["attributedBody"] = json!("x".repeat(150 * 1024));
        bed.fake.put(long);
    }
    bed.fake
        .put(bed.fake.incoming("IN-1", DM_GUID, BOB, "the last", t + 60));
    let round = bed.round();
    assert!(round.complete);
    assert_eq!(bed.messages(&bed.room(DM)).len(), 1);
    assert_eq!(bed.bridge_field("syncCursor"), (t + 60).to_string());
    // and so does the recheck
    bed.fake.change("IN-1", |message| {
        message["text"] = json!("the last, edited");
        message["dateEdited"] = json!(now());
    });
    let recheck = |bed: &Bed| {
        bed.session
            .borrow_mut()
            .recheck(bed.adapter.inner(), &bed.facade, &bed.slot(), now())
    };
    recheck(&bed);
    assert!(bed.messages(&bed.room(DM))[0].1.contains("the last, edited"));
}

/// The address guard: https to a public Mac (an internal address refused), http only to a private address with
/// lanHttp (a cloud's metadata address never), and the client follows no redirect.
#[test]
fn the_address_guard_with_and_without_lan_http() {
    use super::address_refusal;
    // the webhook's address, which carries its secret, is held to the same
    let webhook = |url: &str, lan_http: bool| {
        let config = super::Config::of(&json!({"webhookSecret": secret(), "webhookUrl": url, "lanHttp": lan_http}));
        super::sync::webhook_address(&config, "IM1", &public_webhooks().unwrap())
    };
    assert!(webhook("https://chat.example.com/hook", false)
        .unwrap()
        .starts_with("https://chat.example.com/hook?secret="));
    assert!(webhook("http://192.168.1.5/hook", true).is_ok());
    assert!(webhook("http://192.168.1.5/hook", false)
        .unwrap_err()
        .contains("not https"));
    assert!(address_refusal("https://mac.example.com", false, false).is_none());
    assert!(address_refusal("http://mac.example.com", false, false)
        .unwrap()
        .starts_with("notHttps"));
    assert!(address_refusal("http://192.168.1.20:1234", false, false)
        .unwrap()
        .starts_with("notHttps"));
    assert!(address_refusal("http://192.168.1.20:1234", true, false).is_none());
    assert!(address_refusal("http://127.0.0.1:1234", true, false).is_none());
    assert!(address_refusal("http://169.254.169.254", true, false).is_some());
    assert!(address_refusal("http://mac.example.com", true, false).is_some());
    assert!(address_refusal("ftp://mac", false, false)
        .unwrap()
        .starts_with("badUrl"));

    let bed = bed();
    let _entered = bed.ctx.enter();
    // a LAN Mac at a loopback address, over http: reached
    bed.configure(|config| {
        config["allowInternalAddresses"] = json!(false);
        config["lanHttp"] = json!(true);
    });
    bed.round();
    assert_eq!(bed.status().0, "CbsConnected");
    // a public Mac whose address is internal: refused before anything is sent
    let seen = bed.fake.seen("GET", "/api/v1/server/info").len();
    bed.configure(|config| {
        config["lanHttp"] = json!(false);
        config["serverUrl"] = json!(bed.fake.base.replace("http://", "https://"));
    });
    bed.round();
    let (status, error) = bed.status();
    assert_eq!(status, "CbsNotConnected");
    assert!(error.contains("connectFailed"), "{error}");
    assert_eq!(bed.fake.seen("GET", "/api/v1/server/info").len(), seen);
    // check#Server says the same
    login("alice");
    let out = ok(
        "org.moqui.chat.IMessageServices.check#Server",
        &[
            ("serverUrl", text(&bed.fake.base)),
            ("password", text(&password())),
            ("lanHttp", Value::Bool(true)),
        ],
    );
    assert_eq!(out_text(&out, "ok"), "true");
    assert_eq!(out_text(&out, "serverVersion"), "1.9.12");
    let out = ok(
        "org.moqui.chat.IMessageServices.check#Server",
        &[
            ("serverUrl", text(&bed.fake.base.replace("http://", "https://"))),
            ("password", text(&password())),
        ],
    );
    assert!(out_text(&out, "reason").starts_with("privateAddress"), "{out:?}");
    let out = ok(
        "org.moqui.chat.IMessageServices.check#Server",
        &[
            ("serverUrl", text(&bed.fake.base)),
            ("password", text("wrong")),
            ("lanHttp", Value::Bool(true)),
        ],
    );
    assert!(out_text(&out, "reason").starts_with("passwordRefused"), "{out:?}");
}

/// The password is never in a kept or logged error, nor in the settings' `Debug`; a refused password marks the bridge
/// not connected.
#[test]
fn the_password_is_never_in_an_error() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let config = Config::of(&config(&bed.fake.base));
    assert!(!format!("{config:?}").contains(&password()));
    assert_eq!(
        config.scrub(&format!(
            "GET {}/api/v1/server/info?password={}",
            bed.fake.base,
            password()
        )),
        format!("GET {}/api/v1/server/info?password=[secret]", bed.fake.base)
    );
    bed.fake.state.lock().unwrap().password = "changed-on-the-mac".to_string();
    bed.round();
    let (status, error) = bed.status();
    assert_eq!(status, "CbsNotConnected");
    assert!(error.starts_with("passwordRefused"), "{error}");
    // a lost answer's error names no password
    bed.fake.state.lock().unwrap().password = password();
    bed.fake.script("GET /api/v1/server/info", 0, "");
    bed.round();
    let error = bed.status().1;
    assert!(error.starts_with("connectFailed"), "{error}");
    assert!(!error.contains(&password()), "{error}");
}

/// A user connects their own Mac in Settings, Chat: a private or plain-http address is refused (an administrator adds
/// one on the server's network), the password is never shown, and disconnecting forgets it; an administrator's bridge
/// with lanHttp reaches a Mac on the network, gets a webhook secret, and one owner has one bridge.
#[test]
fn a_user_connects_their_own_mac_and_an_administrator_adds_one_on_the_network() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    login("bob");
    let mine = ok("org.moqui.chat.IMessageServices.get#MyIMessage", &[]);
    assert_eq!(out_text(&mine, "available"), "true");
    assert_eq!(out_text(&mine, "enabled"), "true");
    let refused = call(
        "org.moqui.chat.IMessageServices.connect#MyIMessage",
        &[("serverUrl", text(&bed.fake.base)), ("password", text(&password()))],
    );
    assert_eq!(out_text(&refused, "reasonCode"), "privateAddress");
    assert!(errors().contains("administrator"));
    let refused = call(
        "org.moqui.chat.IMessageServices.connect#MyIMessage",
        &[
            ("serverUrl", text("http://mac.example.test")),
            ("password", text(&password())),
        ],
    );
    assert_eq!(out_text(&refused, "reasonCode"), "notHttps");
    errors();
    // a password that reads every message: only from one who signed in just now (an internal login is not)
    let connect = || {
        call(
            "org.moqui.chat.IMessageServices.connect#MyIMessage",
            &[
                ("serverUrl", text("https://mac.example.test")),
                ("password", text(&password())),
            ],
        )
    };
    assert_eq!(out_text(&connect(), "reasonCode"), "reauthRequired");
    errors();
    // a caller that disabled authorization answers for it: then the Mac is asked, and it is not there
    let refused = {
        let _authz = bed.ctx.disable_authz();
        connect()
    };
    assert_eq!(out_text(&refused, "reasonCode"), "serverRefused");
    errors();
    moqui_lib::env::set_property("moqui_conf__chat__imessage_self_service", "false");
    let off = call(
        "org.moqui.chat.IMessageServices.connect#MyIMessage",
        &[
            ("serverUrl", text("https://mac.example.test")),
            ("password", text(&password())),
        ],
    );
    moqui_lib::env::set_property("moqui_conf__chat__imessage_self_service", "true");
    assert_eq!(out_text(&off, "reasonCode"), "selfServiceOff");
    errors();

    // alice's own bridge: her kept password never goes to a new address, which needs it typed again
    login("alice");
    let moved = {
        let _authz = bed.ctx.disable_authz();
        call(
            "org.moqui.chat.IMessageServices.connect#MyIMessage",
            &[("serverUrl", text("https://attacker.example.test"))],
        )
    };
    assert_eq!(out_text(&moved, "reasonCode"), "passwordRequired");
    errors();
    let kept: Json = serde_json::from_str(&bed.bridge_field("configJson")).unwrap();
    assert_eq!(kept["serverUrl"], bed.fake.base.as_str(), "nothing changed");
    // as Settings shows it
    bed.round();
    let mine = ok("org.moqui.chat.IMessageServices.get#MyIMessage", &[]);
    assert_eq!(out_text(&mine, "hasBridge"), "true");
    assert_eq!(out_text(&mine, "hasPassword"), "true");
    assert!(
        !format!("{mine:?}").contains(&password()),
        "the password is never shown"
    );
    assert!(
        out_text(&mine, "healthText").contains("BlueBubbles 1.9.12 on macOS 15.5"),
        "{mine:?}"
    );
    ok("org.moqui.chat.IMessageServices.disconnect#MyIMessage", &[]);
    let saved = bed
        .one("moqui.chat.ChatBridge", &[("chatBridgeId", text(BRIDGE))])
        .unwrap();
    assert_eq!(saved["statusId"], "CbsDisabled");
    assert!(!saved["configJson"].contains(&password()));

    // an administrator: a Mac on the network for bob, then a second for him refused
    for (entity, fields) in [
        (
            "moqui.security.UserAccount",
            vec![("userId", text("admin")), ("username", text("admin"))],
        ),
        ("moqui.security.UserGroup", vec![("userGroupId", text("BRIDGE_ADMIN"))]),
        (
            "moqui.security.UserGroupMember",
            vec![
                ("userGroupId", text("BRIDGE_ADMIN")),
                ("userId", text("admin")),
                ("fromDate", Value::I64(0)),
            ],
        ),
        (
            "moqui.security.UserGroupPermission",
            vec![
                ("userGroupId", text("BRIDGE_ADMIN")),
                ("userPermissionId", text("ChatBridgeAdmin")),
                ("fromDate", Value::I64(0)),
            ],
        ),
        (
            "moqui.basic.Enumeration",
            vec![
                ("enumId", text("CbtIMessage")),
                ("enumCode", text("imessage")),
                ("enumTypeId", text("ChatBridgeType")),
            ],
        ),
    ] {
        row(&bed.facade, entity, &fields);
    }
    login("admin");
    let store = |config: Json| {
        let out = call(
            "org.moqui.chat.ChatBridgeServices.store#Bridge",
            &[
                ("name", text("Bob's Mac")),
                ("typeEnumId", text("CbtIMessage")),
                ("configJson", text(&config.to_string())),
            ],
        );
        (out_text(&out, "chatBridgeId"), errors())
    };
    let (_, error) = store(json!({"serverUrl": bed.fake.base, "password": password(), "ownerUserId": "bob"}));
    assert!(error.contains("https"), "http without lanHttp: {error}");
    let (bridge, error) =
        store(json!({"serverUrl": bed.fake.base, "password": password(), "ownerUserId": "bob", "lanHttp": true}));
    assert!(error.is_empty(), "{error}");
    let saved = bed
        .one("moqui.chat.ChatBridge", &[("chatBridgeId", text(&bridge))])
        .unwrap();
    assert_eq!(saved["adapterName"], "bluebubbles");
    assert_eq!(saved["ownerUserId"], "bob");
    let kept: Json = serde_json::from_str(&saved["configJson"]).unwrap();
    assert_eq!(kept["webhookSecret"].as_str().unwrap().len(), 43);
    let (_, error) =
        store(json!({"serverUrl": bed.fake.base, "password": password(), "ownerUserId": "bob", "lanHttp": true}));
    assert!(error.contains("already"), "{error}");
}

/// Typing shows in the chat through the Private API; a read marks the chat read on the Mac only with `readReceipts`;
/// a group's new name renames its room.
#[test]
fn typing_reads_and_a_groups_new_name() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let t = now() - 10 * MINUTE;
    bed.fake.put(bed.fake.incoming("IN-1", GROUP_GUID, BOB, "hi all", t));
    bed.round();
    let info = bed.info();
    bed.adapter.typing(&info, GROUP).unwrap();
    let typed = bed.fake.seen("POST", "/api/v1/chat/");
    assert_eq!(typed.len(), 1);
    assert_eq!(
        typed[0].path,
        format!("/api/v1/chat/{}/typing", super::api::encode(GROUP_GUID))
    );
    bed.adapter.read(&info, GROUP, "IN-1").unwrap();
    assert!(bed
        .fake
        .seen("POST", "/api/v1/chat/")
        .iter()
        .all(|seen| !seen.path.ends_with("/read")));
    bed.configure(|config| config["readReceipts"] = json!(true));
    bed.adapter.read(&bed.info(), GROUP, "IN-1").unwrap();
    let reads = bed
        .fake
        .seen("POST", "/api/v1/chat/")
        .iter()
        .filter(|seen| seen.path.ends_with("/read"))
        .count();
    assert_eq!(reads, 1);
    let mut renamed = bed.fake.incoming("REN-1", GROUP_GUID, BOB, "", t + 1);
    renamed["itemType"] = json!(2);
    renamed["groupTitle"] = json!("Family trip");
    bed.fake.put(renamed);
    bed.round();
    let room = bed.room(GROUP);
    assert_eq!(
        bed.one("moqui.chat.ChatRoom", &[("chatRoomId", text(&room))]).unwrap()["roomName"],
        "Family trip"
    );
}

/// One message that keeps failing holds the mark only for a few rounds: then it is logged and left, and the catch-up goes
/// on past it.
#[test]
fn a_message_that_keeps_failing_is_left_after_three_rounds() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let t = now() - 10 * MINUTE;
    bed.fake.put(bed.fake.incoming("IN-1", DM_GUID, BOB, "hello", t));
    // its room cannot be made: the bridge's owner is gone
    {
        let _authz = bed.ctx.disable_authz();
        bed.facade
            .find("moqui.chat.ChatBridge")
            .unwrap()
            .eq("chatBridgeId", text(BRIDGE))
            .update_all(vec![("ownerUserId".to_string(), text("nobody"))])
            .unwrap();
    }
    let first = bed.round();
    assert!(!first.complete);
    let start = bed.bridge_field("syncCursor");
    let second = bed.round();
    assert!(!second.complete);
    assert_eq!(bed.bridge_field("syncCursor"), start, "held at the failing message");
    let third = bed.round();
    assert!(third.complete, "left after three rounds");
    assert_eq!(bed.bridge_field("syncCursor"), t.to_string());
}

/// A send whose answer was lost is uncertain; the Mac's copy of it, found by its tempGuid, is that message's echo, not the
/// owner's own message a second time, and its edit on the iPhone since is the owner's.
#[test]
fn the_echo_of_an_uncertain_send_is_not_a_second_message() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let room = bed.dm_from_bob("IN-1", "hi");
    bed.fake.script("POST /api/v1/message/text", 0, "keep");
    let seq = bed.send("alice", &room, "<p>Lost on the way</p>", &[]);
    bed.deliver();
    assert_eq!(bed.delivery(&room, seq).0, "CdsUncertain");
    // edited on the iPhone since: the edit is still the owner's
    let copy = bed.fake.state.lock().unwrap().messages.last().unwrap()["guid"]
        .as_str()
        .unwrap()
        .to_string();
    bed.fake.change(&copy, |message| {
        message["text"] = json!("Lost, then found");
        message["dateEdited"] = json!(now() + MINUTE);
    });
    bed.round_at(5 * MINUTE);
    let messages = bed.messages(&room);
    assert_eq!(messages.len(), 2, "{messages:?}");
    assert!(
        messages[1].1.contains("Lost, then found") && messages[1].3,
        "{messages:?}"
    );
    assert_eq!(
        bed.count(
            "moqui.chat.ChatEventExternal",
            &[("chatBridgeId", text(BRIDGE)), ("eventSeq", Value::I64(seq))]
        ),
        1,
        "its guid kept as the message's"
    );
}

/// react#Message's ownerEcho holds only for a caller that disabled authorization: with it on, a reaction goes to every
/// bridge as any local reaction does.
#[test]
fn owner_echo_is_ignored_with_authorization_on() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let room = bed.dm_from_bob("IN-1", "hi");
    let seq = bed.seq_of(DM, "IN-1");
    login("alice");
    ok(
        "org.moqui.chat.ChatServices.react#Message",
        &[
            ("chatRoomId", text(&room)),
            ("eventSeq", Value::I64(seq)),
            ("key", text("❤️")),
            ("mode", text("add")),
            ("ownerEcho", Value::Bool(true)),
            ("sourceChatBridgeId", text(BRIDGE)),
        ],
    );
    let reaction: i64 = bed
        .one(
            "moqui.chat.ChatEvent",
            &[("chatRoomId", text(&room)), ("eventTypeEnumId", text("CetReaction"))],
        )
        .unwrap()["eventSeq"]
        .parse()
        .unwrap();
    assert_eq!(
        bed.count(
            "moqui.chat.ChatBridgeDelivery",
            &[("chatRoomId", text(&room)), ("eventSeq", Value::I64(reaction))]
        ),
        1,
        "it goes to the bridge: ownerEcho was not honoured"
    );
}
