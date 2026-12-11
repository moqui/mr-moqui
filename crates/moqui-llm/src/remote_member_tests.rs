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

//! Remote chat members (docs/ai/Assist.md "Remote members") on the in-memory database, with the chat services and a
//! webhook receiver on loopback: a mention wakes the member's endpoint with the room, the message and the turn's token;
//! no wake for another agent's message, a sender without AgentUse or a room with an outside member; `chat_reply` posts
//! as the member in the turn's thread and is refused with another token, an ended turn, another user or past the
//! turn's replies; a write in the turn is a card in the room that a person there decides and the member cannot, and the
//! retry runs it once. With authorization on, over HTTP, is `crates/moqui-host/tests/it/remote_member.rs`.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use moqui_lib::object::{to_plain_string, Value};
use serde_json::{json, Value as Json};

use crate::approval::{self, ApprovalStatus, Channel, DecideError, Decider, Decision};
use crate::mcp::{Answer, HttpRequest};
use crate::run::observe;
use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;

const WAIT: Duration = Duration::from_secs(10);
const MEMBER: &str = "claude.member";
const ASSIST: &str = "_AGENT_ASSIST_";
const KEY: &str = "bWNwLXRlc3Qta2V5LW9mLWF0LWxlYXN0LTMyLWJ5dGVzLWxvbmc=";
const HOOK_TOKEN: &str = "hook-secret";

struct Bed {
    ctx: ExecutionContext,
    factory: Arc<ExecutionContextFactory>,
    facade: EntityFacade,
    hooks: mpsc::Receiver<String>,
}

/// A webhook receiver on loopback: each request it reads goes to the channel, answered 200.
fn receiver() -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/hook", listener.local_addr().unwrap());
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            let mut seen = Vec::new();
            let mut chunk = [0_u8; 8192];
            while let Ok(count) = stream.read(&mut chunk) {
                if count == 0 {
                    break;
                }
                seen.extend_from_slice(&chunk[..count]);
                let text = String::from_utf8_lossy(&seen);
                if let Some(at) = text.find("\r\n\r\n") {
                    let length: usize = text[..at]
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            name.eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse().ok())?
                        })
                        .unwrap_or(0);
                    if seen.len() >= at + 4 + length {
                        break;
                    }
                }
            }
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
            );
            if tx.send(String::from_utf8_lossy(&seen).into_owned()).is_err() {
                return;
            }
        }
    });
    (url, rx)
}

fn row(facade: &EntityFacade, entity: &str, fields: &[(&str, &str)]) {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let mut value = facade.make_value(entity).unwrap();
    for (field, text) in fields {
        let typed = if *field == "fromDate" {
            Value::I64(text.parse().unwrap_or(0))
        } else {
            Value::string(*text)
        };
        value.set(*field, typed);
    }
    value.create(facade).unwrap();
}

/// A group of users with `permissions`, every entity and service allowed to it.
fn group(facade: &EntityFacade, group_id: &str, permissions: &[&str], users: &[&str]) {
    row(facade, "moqui.security.UserGroup", &[("userGroupId", group_id)]);
    for permission in permissions {
        row(
            facade,
            "moqui.security.UserGroupPermission",
            &[
                ("userGroupId", group_id),
                ("userPermissionId", permission),
                ("fromDate", "0"),
            ],
        );
    }
    for user in users {
        row(
            facade,
            "moqui.security.UserGroupMember",
            &[("userGroupId", group_id), ("userId", user), ("fromDate", "0")],
        );
    }
}

fn bed() -> Bed {
    let (url, hooks) = receiver();
    let conf = format!(
        r#"<moqui-conf><llm-facade>
            <a2a><push allow-http="true" allow-hosts="127.0.0.1" max-attempts="1"/></a2a>
            <mcp server-enabled="true" request-state-key="{KEY}" approval-wait="1" tools-ttl-ms="0" turn-replies="2"/>
        </llm-facade></moqui-conf>"#
    );
    let ctx = ExecutionContextFactory::test_context_in(
        &conf,
        moqui_core::service::ServicePools::inline(),
        moqui_core::context::framework_dir(),
    );
    let facade = moqui_core::testing::open();
    ctx.factory().set_entity(facade.clone());
    for (id, name) in [
        ("erin", "Erin"),
        ("olaf", "Olaf"),
        ("oscar", "Oscar Outside"),
        (MEMBER, "Claude"),
        (ASSIST, "Assist"),
    ] {
        row(
            &facade,
            "moqui.security.UserAccount",
            &[("userId", id), ("username", id), ("userFullName", name)],
        );
    }
    group(&facade, "PEOPLE", &[], &["erin", "olaf", "oscar", MEMBER, ASSIST]);
    group(
        &facade,
        "USERS_OF_AGENTS",
        &["AgentUse", "McpServerUse"],
        &["erin", MEMBER],
    );
    row(
        &facade,
        "moqui.security.UserPermission",
        &[("userPermissionId", "EXTERNAL_USER")],
    );
    group(&facade, "OUTSIDE", &["EXTERNAL_USER"], &["oscar"]);
    row(&facade, "moqui.security.ArtifactGroup", &[("artifactGroupId", "ALL")]);
    for kind in ["AT_ENTITY", "AT_SERVICE"] {
        row(
            &facade,
            "moqui.security.ArtifactGroupMember",
            &[
                ("artifactGroupId", "ALL"),
                ("artifactName", ".*"),
                ("nameIsPattern", "Y"),
                ("artifactTypeEnumId", kind),
            ],
        );
    }
    row(
        &facade,
        "moqui.security.ArtifactAuthz",
        &[
            ("artifactAuthzId", "PEOPLE_ALL"),
            ("userGroupId", "PEOPLE"),
            ("artifactGroupId", "ALL"),
            ("authzTypeEnumId", "AUTHZT_ALLOW"),
            ("authzActionEnumId", "AUTHZA_ALL"),
        ],
    );
    row(
        &facade,
        "moqui.agent.AgentDefinition",
        &[
            ("agentId", "mcp"),
            ("agentName", "MCP"),
            ("surfaces", "mcp"),
            ("exposeMcp", "Y"),
        ],
    );
    row(
        &facade,
        "moqui.agent.AgentDefinition",
        &[
            ("agentId", "assist"),
            ("agentName", "Assist"),
            ("surfaces", "drawer,chat"),
            ("chatUserId", ASSIST),
        ],
    );
    row(
        &facade,
        "moqui.agent.AgentRemoteEndpoint",
        &[
            ("endpointId", "CLAUDE"),
            ("kindEnumId", "ArekWebhook"),
            ("url", &url),
            ("token", HOOK_TOKEN),
        ],
    );
    row(
        &facade,
        "moqui.agent.AgentDefinition",
        &[
            ("agentId", "claude"),
            ("agentName", "Claude"),
            ("surfaces", "chat"),
            ("chatUserId", MEMBER),
            ("remoteEndpointId", "CLAUDE"),
        ],
    );
    row(
        &facade,
        "moqui.basic.EnumerationType",
        &[("enumTypeId", "McpType"), ("description", "MCP")],
    );
    row(
        &facade,
        "moqui.basic.Enumeration",
        &[("enumId", "MCP_E1"), ("enumTypeId", "McpType"), ("description", "Old")],
    );
    row(
        &facade,
        crate::tools::catalog::EXPOSURE,
        &[
            ("toolName", "enum_update"),
            ("serviceName", "update#moqui.basic.Enumeration"),
            ("title", "Change an enumeration"),
            ("exposeMcp", "Y"),
            ("exposeAssistant", "N"),
            ("lockVersion", "1"),
        ],
    );
    Bed {
        factory: Arc::clone(ctx.factory()),
        ctx,
        facade,
        hooks,
    }
}

fn login(user_id: &str) {
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    moqui_core::user::internal_login_user(user_id).unwrap();
}

fn call(name: &str, parameters: &[(&str, Value)]) -> BTreeMap<String, Value> {
    let parameters: BTreeMap<String, Value> = parameters
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect();
    let out = moqui_core::service::sync(name, &parameters).unwrap_or_else(|error| panic!("{name}: {error}"));
    let errors = ExecutionContext::with_current(|ec| {
        let text = ec.message().errors().join("\n");
        ec.message().clear_errors();
        text
    })
    .unwrap_or_default();
    assert!(errors.is_empty(), "{name}: {errors}");
    out
}

fn text(value: &str) -> Value {
    Value::string(value)
}

fn field(out: &BTreeMap<String, Value>, key: &str) -> String {
    out.get(key).map(to_plain_string).unwrap_or_default()
}

fn drain(bed: &Bed) {
    for _ in 0..20 {
        if bed.factory.service_pools().run_pending() == 0 {
            return;
        }
    }
}

/// A room of erin's with `others`, the member in it as a remote member.
fn room_with(others: &[&str]) -> String {
    login("erin");
    let room = field(
        &call(
            "org.moqui.chat.ChatServices.create#Room",
            &[
                ("roomTypeEnumId", text("private")),
                ("roomName", text("Ops")),
                (
                    "memberUserIdList",
                    Value::List(others.iter().map(|id| text(id)).collect()),
                ),
            ],
        ),
        "chatRoomId",
    );
    for user in [MEMBER, ASSIST] {
        call(
            "org.moqui.chat.ChatServices.add#Member",
            &[
                ("chatRoomId", text(&room)),
                ("userId", text(user)),
                ("roleEnumId", text("agent")),
            ],
        );
    }
    for (user, entry) in [
        (MEMBER, "org.moqui.agent.RemoteAgentServices.deliver#ChatTurn"),
        (ASSIST, "org.moqui.agent.AgentServices.handle#ChatMessage"),
    ] {
        call(
            "org.moqui.chat.ChatServices.set#MemberRole",
            &[
                ("chatRoomId", text(&room)),
                ("userId", text(user)),
                ("roleEnumId", text("agent")),
                ("agentRef", text(entry)),
            ],
        );
    }
    room
}

/// `user` sends `body` (HTML) to the room. Out its eventSeq.
fn send(bed: &Bed, user: &str, room: &str, body: &str) -> i64 {
    login(user);
    let sent = call(
        "org.moqui.chat.ChatServices.send#Message",
        &[("chatRoomId", text(room)), ("body", text(body))],
    );
    drain(bed);
    field(&sent, "eventSeq").parse().unwrap()
}

fn mention(what: &str) -> String {
    format!("<p><span data-mention-id=\"{MEMBER}\">@Claude</span> {what}</p>")
}

/// The next wake the receiver got: its headers and its JSON body.
fn next_wake(bed: &Bed) -> (String, Json) {
    let request = bed.hooks.recv_timeout(WAIT).expect("a wake at the endpoint");
    let (head, body) = request.split_once("\r\n\r\n").unwrap();
    (head.to_ascii_lowercase(), serde_json::from_str(body).unwrap())
}

fn no_wake(bed: &Bed) {
    assert!(
        bed.hooks.recv_timeout(Duration::from_millis(200)).is_err(),
        "no wake at the endpoint"
    );
}

fn turns(bed: &Bed, room: &str) -> i64 {
    let _authz = bed.ctx.disable_authz();
    bed.facade
        .find(super::TURN)
        .unwrap()
        .eq("chatRoomId", text(room))
        .count()
        .unwrap()
}

/// The messages of `sender` in a room, oldest first: (eventSeq, thread root, plain text, content).
fn messages_of(bed: &Bed, room: &str, sender: &str) -> Vec<(i64, Option<i64>, String, Json)> {
    let _authz = bed.ctx.disable_authz();
    bed.facade
        .find("moqui.chat.ChatEvent")
        .unwrap()
        .eq("chatRoomId", text(room))
        .eq("senderUserId", text(sender))
        .eq("eventTypeEnumId", text("CetMessage"))
        .order_by("eventSeq", false)
        .list()
        .unwrap()
        .values()
        .iter()
        .map(|row| {
            (
                crate::int_of(row, "eventSeq").unwrap_or(0),
                crate::int_of(row, "threadRootEventSeq"),
                crate::text_of(row, "bodyText").unwrap_or_default(),
                crate::text_of(row, "contentJson")
                    .and_then(|text| serde_json::from_str(&text).ok())
                    .unwrap_or(Json::Null),
            )
        })
        .collect()
}

/// A login key of `username`, made in the context entered.
fn login_key(username: &str) -> String {
    moqui_core::user::internal_login_user(username).unwrap();
    let key = moqui_core::user::get_login_key(None).unwrap();
    moqui_core::user::logout().unwrap();
    key
}

/// A JSON-RPC call to `/mcp` with `key`, `caps` the client's capabilities and `meta` more `_meta`.
fn rpc(bed: &Bed, key: &str, method: &str, mut params: Json, caps: Json, meta: Json) -> Json {
    let mut all = json!({"io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": caps,
        "io.modelcontextprotocol/clientInfo": {"name": "remote-member", "version": "1"}});
    if let (Some(all), Some(meta)) = (all.as_object_mut(), meta.as_object()) {
        all.extend(meta.clone());
    }
    params["_meta"] = all;
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    let mut headers: Vec<(String, String)> = vec![
        ("content-type".to_string(), "application/json".to_string()),
        ("accept".to_string(), "application/json".to_string()),
        ("mcp-protocol-version".to_string(), "2026-07-28".to_string()),
        ("mcp-method".to_string(), method.to_string()),
        ("authorization".to_string(), format!("Bearer {key}")),
    ];
    if let Some(name) = params["name"].as_str() {
        headers.push(("mcp-name".to_string(), name.to_string()));
    }
    let request = HttpRequest {
        method: "POST".to_string(),
        headers,
        body: body.to_string().into_bytes(),
        secure: true,
        client_ip: "127.0.0.1".to_string(),
        ..HttpRequest::default()
    };
    let reply = match crate::mcp::serve(&bed.factory, &request) {
        Answer::Reply(reply) => reply,
        Answer::Later { finish, .. } => finish(&|| false),
        Answer::Stream { .. } => panic!("the MCP server does not stream"),
    };
    serde_json::from_str(&reply.body).unwrap_or(Json::Null)
}

fn reply_call(bed: &Bed, key: &str, arguments: Json) -> Json {
    rpc(
        bed,
        key,
        "tools/call",
        json!({"name": "chat_reply", "arguments": arguments}),
        json!({}),
        json!({}),
    )
}

fn tool_text(response: &Json) -> String {
    response["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

#[test]
fn a_mention_wakes_the_member_and_its_replies_post_in_the_turn() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let room = room_with(&["olaf"]);
    // a message that is not for it wakes nothing
    send(&bed, "erin", &room, "<p>morning all</p>");
    no_wake(&bed);
    let seq = send(&bed, "erin", &room, &mention("what changed overnight?"));
    let (head, body) = next_wake(&bed);
    assert!(head.starts_with("post /hook"), "{head}");
    assert!(
        head.contains(&format!("x-a2a-notification-token: {HOOK_TOKEN}")),
        "{head}"
    );
    let update = &body["statusUpdate"];
    assert_eq!(update["contextId"], room.as_str(), "{body}");
    assert_eq!(update["status"]["state"], "TASK_STATE_INPUT_REQUIRED");
    assert!(
        update["status"]["message"]["parts"][0]["text"]
            .as_str()
            .unwrap()
            .contains("what changed overnight?"),
        "{body}"
    );
    let turn = &update["metadata"]["org.moqui/chatTurn"];
    assert_eq!(
        (
            turn["roomName"].as_str(),
            turn["senderName"].as_str(),
            turn["eventSeq"].as_i64()
        ),
        (Some("Ops"), Some("Erin"), Some(seq)),
        "{body}"
    );
    assert_eq!(
        turn["threadRootEventSeq"].as_i64(),
        Some(seq),
        "a new thread on the message"
    );
    assert!(turn["mcpUrl"].as_str().unwrap().ends_with("/mcp"), "{body}");
    let token = turn["turn"].as_str().unwrap().to_string();
    assert!(token.starts_with("mrt_"), "{token}");
    assert_eq!(turns(&bed, &room), 1);
    // the same message again is no second turn
    login("erin");
    call(
        "org.moqui.agent.RemoteAgentServices.deliver#ChatTurn",
        &[
            ("chatRoomId", text(&room)),
            ("eventSeq", Value::I64(seq)),
            ("agentUserId", text(MEMBER)),
        ],
    );
    no_wake(&bed);
    assert_eq!(turns(&bed, &room), 1);

    let member_key = login_key(MEMBER);
    let erin_key = login_key("erin");
    let names = |key: &str| -> Vec<String> {
        rpc(&bed, key, "tools/list", json!({}), json!({}), json!({}))["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|tool| tool["name"].as_str().map(str::to_string))
            .collect()
    };
    assert!(names(&member_key).contains(&"chat_reply".to_string()));
    assert!(
        !names(&erin_key).contains(&"chat_reply".to_string()),
        "a person has no chat_reply"
    );
    let refused = reply_call(&bed, &erin_key, json!({"turn": token, "text": "as erin"}));
    assert_eq!(
        refused["error"]["code"].as_i64(),
        Some(crate::mcp::code::INVALID_PARAMS),
        "{refused}"
    );

    // another token is refused, and posts nothing
    let wrong = reply_call(&bed, &member_key, json!({"turn": "mrt_not-a-turn", "text": "hi"}));
    assert_eq!(wrong["result"]["isError"], true, "{wrong}");
    assert!(messages_of(&bed, &room, MEMBER).is_empty());

    let first = reply_call(
        &bed,
        &member_key,
        json!({"turn": token, "text": "Two deploys <ran>.\n\nBoth green."}),
    );
    assert_eq!(first["result"]["isError"], false, "{first}");
    assert!(tool_text(&first).contains("1 more"), "{first}");
    let posted = messages_of(&bed, &room, MEMBER);
    assert_eq!(posted.len(), 1, "{posted:?}");
    assert_eq!(posted[0].1, Some(seq), "in the turn's thread");
    assert!(posted[0].2.contains("Two deploys <ran>."), "{posted:?}");
    let body = posted[0].3["body"].as_str().unwrap_or_default().to_string();
    assert!(
        body.contains("&lt;ran&gt;") && body.contains("<p>Both green.</p>"),
        "escaped: {body}"
    );
    // the member's own message wakes nothing
    no_wake(&bed);

    let last = reply_call(&bed, &member_key, json!({"turn": token, "text": "That is all."}));
    assert!(tool_text(&last).contains("closed"), "{last}");
    let past = reply_call(&bed, &member_key, json!({"turn": token, "text": "One more"}));
    assert_eq!(past["result"]["isError"], true, "{past}");
    assert_eq!(messages_of(&bed, &room, MEMBER).len(), 2);

    // the sender's next message in that thread wakes it again; an expired turn takes no reply
    login("erin");
    let follow = field(
        &call(
            "org.moqui.chat.ChatServices.send#Message",
            &[
                ("chatRoomId", text(&room)),
                ("body", text("<p>and the database?</p>")),
                ("threadRootEventSeq", Value::I64(seq)),
            ],
        ),
        "eventSeq",
    );
    drain(&bed);
    let (_, body) = next_wake(&bed);
    let turn = &body["statusUpdate"]["metadata"]["org.moqui/chatTurn"];
    assert_eq!(
        turn["eventSeq"]
            .as_str()
            .map(str::to_string)
            .or(turn["eventSeq"].as_i64().map(|n| n.to_string())),
        Some(follow)
    );
    let second = turn["turn"].as_str().unwrap().to_string();
    {
        let _authz = bed.ctx.disable_authz();
        bed.facade
            .find(super::TURN)
            .unwrap()
            .eq("tokenHash", text(&super::token_hash(&second)))
            .update_all([(
                "expireDate".to_string(),
                crate::run::stamp(crate::run::now_millis() - 1000),
            )])
            .unwrap();
    }
    let expired = reply_call(&bed, &member_key, json!({"turn": second, "text": "late"}));
    assert_eq!(expired["result"]["isError"], true, "{expired}");
    assert!(tool_text(&expired).contains("expired"), "{expired}");
}

#[test]
fn no_wake_for_an_agent_a_sender_without_agent_use_or_a_room_with_an_outsider() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let room = room_with(&["olaf"]);
    // another agent's message (as the chat agent posts its replies)
    {
        let _authz = bed.ctx.disable_authz();
        call(
            "org.moqui.chat.ChatServices.send#Message",
            &[
                ("chatRoomId", text(&room)),
                ("senderUserId", text(ASSIST)),
                ("body", text(&mention("over to you"))),
            ],
        );
    }
    drain(&bed);
    no_wake(&bed);
    // olaf may not use the agents: one line says so
    send(&bed, "olaf", &room, &mention("help"));
    no_wake(&bed);
    assert_eq!(turns(&bed, &room), 0);
    assert!(
        messages_of(&bed, &room, MEMBER)
            .iter()
            .any(|(_, _, text, _)| text.contains("AgentUse")),
        "{:?}",
        messages_of(&bed, &room, MEMBER)
    );
    // a room with a member from outside the organization
    let outside = room_with(&["oscar"]);
    send(&bed, "erin", &outside, &mention("what are our margins?"));
    no_wake(&bed);
    assert_eq!(turns(&bed, &outside), 0);
    assert!(messages_of(&bed, &outside, MEMBER)
        .iter()
        .any(|(_, _, text, _)| text.contains("outside the organization")));
}

#[test]
fn a_write_in_the_turn_is_a_room_card_a_person_decides_then_the_retry_runs_it() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let room = room_with(&["olaf"]);
    send(&bed, "erin", &room, &mention("rename MCP_E1"));
    let (_, body) = next_wake(&bed);
    let token = body["statusUpdate"]["metadata"]["org.moqui/chatTurn"]["turn"]
        .as_str()
        .unwrap()
        .to_string();
    let member_key = login_key(MEMBER);
    let arguments = json!({"enumId": "MCP_E1", "description": "New"});
    let write = |meta: Json, extra: Json| {
        let mut params = json!({"name": "enum_update", "arguments": arguments});
        if let (Some(params), Some(extra)) = (params.as_object_mut(), extra.as_object()) {
            params.extend(extra.clone());
        }
        rpc(&bed, &member_key, "tools/call", params, json!({}), meta)
    };
    // with no turn, a client without URL elicitations cannot write; a token not of a live turn is refused
    assert_eq!(
        write(json!({}), json!({}))["error"]["code"].as_i64(),
        Some(crate::mcp::code::MISSING_CLIENT_CAPABILITY)
    );
    assert_eq!(
        write(json!({"org.moqui/turn": "mrt_nope"}), json!({}))["error"]["code"].as_i64(),
        Some(crate::mcp::code::INVALID_PARAMS)
    );
    let asked = write(json!({"org.moqui/turn": token}), json!({}));
    let result = &asked["result"];
    assert_eq!(result["resultType"], "input_required", "{asked}");
    assert!(result.get("inputRequests").is_none(), "no link: {asked}");
    let approval = &result["_meta"]["org.moqui/approval"];
    assert_eq!(approval["chatRoomId"], room.as_str(), "{asked}");
    let approval_id = approval["approvalId"].as_str().unwrap().to_string();
    let state = result["requestState"].as_str().unwrap().to_string();
    assert!(observe::settle(&bed.factory, WAIT));
    let card = messages_of(&bed, &room, MEMBER)
        .into_iter()
        .find(|(_, _, _, content)| content["assist"]["itemId"] == approval_id.as_str())
        .expect("the approval card in the room, posted by the member");
    assert_eq!(card.3["assist"]["requesterUserId"], MEMBER);
    let decide = |user: &str| {
        approval::decide(
            &bed.factory,
            &approval_id,
            &Decider::scripted(user, Channel::Chat),
            &Decision::Approve { arguments: None },
        )
    };
    // the member never decides, not from the room nor as its run's own user
    assert_eq!(decide(MEMBER), Err(DecideError::NotFound));
    assert_eq!(
        approval::decide(
            &bed.factory,
            &approval_id,
            &Decider::scripted(MEMBER, Channel::Link),
            &Decision::Approve { arguments: None },
        ),
        Err(DecideError::NotFound)
    );
    // waiting: the retry asks again
    let waited = write(json!({}), json!({"requestState": state}));
    assert_eq!(waited["result"]["resultType"], "input_required", "{waited}");
    assert_eq!(
        decide("erin").map(|decided| decided.status),
        Ok(ApprovalStatus::Approved),
        "a person in the room decides it"
    );
    let ran = write(json!({}), json!({"requestState": state}));
    assert_eq!(ran["result"]["isError"], false, "{ran}");
    let description = || {
        let _authz = bed.ctx.disable_authz();
        bed.facade
            .find("moqui.basic.Enumeration")
            .unwrap()
            .eq("enumId", text("MCP_E1"))
            .one()
            .unwrap()
            .and_then(|row| crate::text_of(&row, "description"))
    };
    assert_eq!(description().as_deref(), Some("New"));
    assert_eq!(
        approval::load(&bed.facade, &approval_id).unwrap().unwrap().status,
        ApprovalStatus::Executed
    );
    // run once: a replay changes nothing
    {
        let _authz = bed.ctx.disable_authz();
        bed.facade
            .find("moqui.basic.Enumeration")
            .unwrap()
            .eq("enumId", text("MCP_E1"))
            .update_all([("description".to_string(), text("Moved on"))])
            .unwrap();
    }
    let replayed = write(json!({}), json!({"requestState": state}));
    assert_eq!(replayed["result"]["content"], ran["result"]["content"], "{replayed}");
    assert_eq!(description().as_deref(), Some("Moved on"));
}
