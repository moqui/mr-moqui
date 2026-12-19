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

//! A remote chat member (docs/ai/Assist.md "Remote members") on a seeded server on embedded Postgres, with authorization
//! on: a person's mention wakes the member's webhook (a receiver on loopback) through the service workers and the push
//! outbox, and the member, a user in the seed's AGENT_MCP_USERS and nothing else, reads the room with
//! `chat_get_timeline` and answers with `chat_reply` over HTTP, as its own grants allow. The rules (the refusals, a
//! turn-bound write's room card) are checked on the in-memory database in `crates/moqui-llm/src/remote_member_tests.rs`.

#![cfg(all(unix, feature = "embedded-postgres", feature = "axum", feature = "llm"))]

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use moqui_core::context::ExecutionContextFactory;
use moqui_lib::object::{to_plain_string, Value};
use serde_json::{json, Value as Json};

use crate::common::{exchange, http_request, merge_cookies, session_token, sign_in, start_with_conf_properties};

const CONF: &str = r#"<llm-facade>
        <a2a><push allow-http="true" allow-hosts="127.0.0.1"/></a2a>
        <mcp server-enabled="true" approval-wait-seconds="1" tools-ttl-ms="0"/>
    </llm-facade>"#;

const DATA: &str = r#"<entity-facade-xml type="seed">
    <moqui.security.UserAccount userId="RM_ANN" username="ann.rm" userFullName="Ann Remote"
        currentPassword="16ac58bbfa332c1c55bd98b53e60720bfa90d394" passwordHashType="SHA"/>
    <moqui.security.UserAccount userId="RM_WRITER" username="writer.rm" userFullName="Wanda Writer"
        currentPassword="16ac58bbfa332c1c55bd98b53e60720bfa90d394" passwordHashType="SHA"/>
    <moqui.security.UserAccount userId="RM_CLAUDE" username="claude.rm" userFullName="Claude"/>
    <moqui.security.UserAccount userId="RM_ADMIN" username="admin.rm" userFullName="Admin Remote"/>
    <moqui.security.UserGroupMember userGroupId="ADMIN" userId="RM_ADMIN" fromDate="1265184000000"/>
    <moqui.security.UserGroup userGroupId="RM_PEOPLE" description="Remote member test: people of the agents"/>
    <moqui.security.UserGroupMember userGroupId="RM_PEOPLE" userId="RM_ANN" fromDate="1265184000000"/>
    <moqui.security.UserGroupPermission userGroupId="RM_PEOPLE" userPermissionId="AgentUse" fromDate="1265184000000"/>
    <moqui.security.UserGroupMember userGroupId="BASIC_COMMS_USERS" userId="RM_ANN" fromDate="0"/>
    <!-- the member is in AGENT_MCP_USERS and nothing else -->
    <moqui.security.UserGroupMember userGroupId="AGENT_MCP_USERS" userId="RM_CLAUDE" fromDate="1265184000000"/>
    <moqui.agent.AgentDefinition agentId="rm_claude" agentName="Claude" surfaces="chat" chatUserId="RM_CLAUDE"/>
    <!-- a write the member may make, which wanda may make too and ann may not -->
    <moqui.basic.EnumerationType enumTypeId="RM_TYPE" description="Before"/>
    <moqui.agent.AgentToolExposure toolName="rm_update_enum_type" serviceName="update#moqui.basic.EnumerationType"
        title="Change an enumeration type" exposeMcp="Y" exposeAssistant="N" lockVersion="1"/>
    <moqui.security.ArtifactGroup artifactGroupId="RM_WRITES" description="Remote member test: the write"/>
    <moqui.security.ArtifactGroupMember artifactGroupId="RM_WRITES" artifactName="update#moqui.basic.EnumerationType"
        artifactTypeEnumId="AT_SERVICE"/>
    <moqui.security.ArtifactGroupMember artifactGroupId="RM_WRITES" artifactName="moqui.basic.EnumerationType"
        artifactTypeEnumId="AT_ENTITY"/>
    <moqui.security.UserGroup userGroupId="RM_WRITERS" description="Remote member test: writers"/>
    <moqui.security.UserGroupMember userGroupId="RM_WRITERS" userId="RM_CLAUDE" fromDate="1265184000000"/>
    <moqui.security.UserGroupMember userGroupId="RM_WRITERS" userId="RM_WRITER" fromDate="1265184000000"/>
    <moqui.security.ArtifactAuthz artifactAuthzId="RM_WRITES_WRITERS" userGroupId="RM_WRITERS" artifactGroupId="RM_WRITES"
        authzTypeEnumId="AUTHZT_ALWAYS" authzActionEnumId="AUTHZA_ALL"/>
</entity-facade-xml>"#;

/// A webhook receiver on loopback: each request's body goes to the channel, answered 200.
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
            let mut body = String::new();
            while let Ok(count) = stream.read(&mut chunk) {
                if count == 0 {
                    break;
                }
                seen.extend_from_slice(&chunk[..count]);
                let text = String::from_utf8_lossy(&seen).into_owned();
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
                        body = text[at + 4..].to_string();
                        break;
                    }
                }
            }
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
            );
            if tx.send(body).is_err() {
                return;
            }
        }
    });
    (url, rx)
}

/// Run `work` in a context of the server, signed in as `username`; with `unfenced`, authorization off (the set-up a
/// person makes in the Chat screens, which is not under test).
fn as_user<T>(factory: &Arc<ExecutionContextFactory>, username: &str, unfenced: bool, work: impl FnOnce() -> T) -> T {
    let context = factory.new_context();
    let _entered = context.enter();
    moqui_core::user::internal_login_user(username).unwrap();
    let _authz = unfenced.then(|| context.disable_authz());
    work()
}

/// A service call whose errors fail the test.
fn call(name: &str, parameters: &[(&str, Value)]) -> BTreeMap<String, Value> {
    let parameters: BTreeMap<String, Value> = parameters
        .iter()
        .map(|(key, value)| ((*key).to_string(), value.clone()))
        .collect();
    let run = || moqui_core::service::sync(name, &parameters).unwrap_or_else(|error| panic!("{name}: {error}"));
    let out = if name.starts_with("org.moqui.chat.ChatServices.") {
        crate::common::through_screen("component://basic-comms/screen/BasicComms.xml", run)
    } else {
        run()
    };
    let errors =
        moqui_core::context::ExecutionContext::with_current(|ec| ec.message().errors().join("\n")).unwrap_or_default();
    assert!(errors.is_empty(), "{name}: {errors}");
    out
}

fn text(value: &str) -> Value {
    Value::string(value)
}

/// A `tools/call` or `tools/list` of `key` over HTTP: the JSON-RPC response.
fn rpc(address: SocketAddr, key: &str, method: &str, mut params: Json) -> Json {
    params["_meta"] = json!({"io.modelcontextprotocol/protocolVersion": "2026-07-28",
        "io.modelcontextprotocol/clientCapabilities": {},
        "io.modelcontextprotocol/clientInfo": {"name": "remote-member-it", "version": "1"}});
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    let auth = format!("Bearer {key}");
    let mut headers = vec![
        ("Content-Type", "application/json"),
        ("Accept", "application/json"),
        ("MCP-Protocol-Version", "2026-07-28"),
        ("Mcp-Method", method),
        ("Authorization", auth.as_str()),
    ];
    let name = params["name"].as_str().unwrap_or_default().to_string();
    if !name.is_empty() {
        headers.push(("Mcp-Name", name.as_str()));
    }
    let (status, _, text) = exchange(address, &http_request("POST", "/mcp", &headers, &body.to_string()));
    assert_eq!(status, 200, "{method} {name}: {text}");
    serde_json::from_str(&text).unwrap()
}

fn result_text(response: &Json) -> String {
    response["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_string()
}

#[test]
fn a_remote_member_is_woken_and_replies_over_http_with_its_own_grants() {
    if !crate::common::own_process() {
        return;
    }
    let (hook_url, hooks) = receiver();
    let gate = start_with_conf_properties("remote_member", Some(DATA), CONF, &[]);
    let factory = Arc::clone(gate.server.factory());
    let address = gate.server.address();
    // the endpoint, at the receiver, set as an admin sets it (through System › LLM › Agents, whose screen authorizes the
    // service; the service itself checks AgentAdmin)
    as_user(&factory, "admin.rm", true, || {
        call(
            "org.moqui.agent.RemoteAgentServices.store#AgentRemoteEndpoint",
            &[
                ("agentId", text("rm_claude")),
                ("kindEnumId", text("ArekWebhook")),
                ("url", text(&hook_url)),
                ("token", text("rm-hook-secret")),
                ("allowWrites", text("Y")),
            ],
        )
    });
    // ann's room with the member in it, as a moderator adds an agent
    let (room, seq) = as_user(&factory, "ann.rm", true, || {
        let room = to_plain_string(
            call(
                "org.moqui.chat.ChatServices.create#Room",
                &[("roomTypeEnumId", text("private")), ("roomName", text("Remote ops"))],
            )
            .get("chatRoomId")
            .unwrap(),
        );
        for (role, agent_ref) in [
            ("agent", None),
            ("agent", Some("org.moqui.agent.RemoteAgentServices.deliver#ChatTurn")),
        ] {
            let mut parameters = vec![
                ("chatRoomId", text(&room)),
                ("userId", text("RM_CLAUDE")),
                ("roleEnumId", text(role)),
            ];
            match agent_ref {
                None => {
                    call("org.moqui.chat.ChatServices.add#Member", &parameters);
                }
                Some(agent_ref) => {
                    parameters.push(("agentRef", text(agent_ref)));
                    call("org.moqui.chat.ChatServices.set#MemberRole", &parameters);
                }
            }
        }
        let sent = call(
            "org.moqui.chat.ChatServices.send#Message",
            &[
                ("chatRoomId", text(&room)),
                (
                    "body",
                    text("<p><span data-mention-id=\"RM_CLAUDE\">@Claude</span> is the nightly import done?</p>"),
                ),
            ],
        );
        (
            room,
            to_plain_string(sent.get("eventSeq").unwrap()).parse::<i64>().unwrap(),
        )
    });

    // the wake, through the service workers and the push outbox
    let body: Json = serde_json::from_str(&hooks.recv_timeout(Duration::from_secs(30)).expect("a wake")).unwrap();
    let turn = &body["statusUpdate"]["metadata"]["org.moqui/chatTurn"];
    assert_eq!(
        (turn["chatRoomId"].as_str(), turn["eventSeq"].as_i64()),
        (Some(room.as_str()), Some(seq)),
        "{body}"
    );
    let token = turn["turn"].as_str().unwrap().to_string();

    // the member over MCP, with its own grants: it reads the room and answers in the turn
    let key = as_user(&factory, "claude.rm", false, || {
        moqui_core::user::get_login_key(None).unwrap()
    });
    let listed = rpc(address, &key, "tools/list", json!({}));
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .unwrap_or_else(|| panic!("{listed}"))
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    for name in ["chat_get_timeline", "chat_reply"] {
        assert!(names.contains(&name), "{name} in {names:?}");
    }
    let timeline = rpc(
        address,
        &key,
        "tools/call",
        json!({"name": "chat_get_timeline", "arguments": {"chatRoomId": room}}),
    );
    assert_eq!(timeline["result"]["isError"], false, "{timeline}");
    assert!(result_text(&timeline).contains("nightly import"), "{timeline}");
    let replied = rpc(
        address,
        &key,
        "tools/call",
        json!({"name": "chat_reply", "arguments": {"turn": token, "text": "Yes: it finished at 02:10."}}),
    );
    assert_eq!(replied["result"]["isError"], false, "{replied}");
    let posted = as_user(&factory, "ann.rm", true, || {
        let rows = factory
            .entity()
            .unwrap()
            .find("moqui.chat.ChatEvent")
            .unwrap()
            .eq("chatRoomId", text(&room))
            .eq("senderUserId", text("RM_CLAUDE"))
            .eq("eventTypeEnumId", text("CetMessage"))
            .list()
            .unwrap();
        rows.values()
            .iter()
            .map(|row| {
                (
                    row.get("bodyText").map(to_plain_string).unwrap_or_default(),
                    row.get("threadRootEventSeq").map(to_plain_string),
                )
            })
            .collect::<Vec<_>>()
    });
    assert_eq!(
        posted,
        vec![("Yes: it finished at 02:10.".to_string(), Some(seq.to_string()))],
        "the reply, as the member, in the turn's thread"
    );
    // a write with no token goes to its one open turn: a card in the room, which ann (the room's owner, who may not
    // make the write herself, SEC-AI-01) cannot approve and wanda, a moderator, can; the member's retry then runs it once
    as_user(&factory, "ann.rm", true, || {
        call(
            "org.moqui.chat.ChatServices.add#Member",
            &[
                ("chatRoomId", text(&room)),
                ("userId", text("RM_WRITER")),
                ("roleEnumId", text("moderator")),
            ],
        )
    });
    let arguments = json!({"enumTypeId": "RM_TYPE", "description": "After"});
    let asked = rpc(
        address,
        &key,
        "tools/call",
        json!({"name": "rm_update_enum_type", "arguments": arguments}),
    );
    assert_eq!(asked["result"]["resultType"], "input_required", "{asked}");
    let approval = &asked["result"]["_meta"]["org.moqui/approval"];
    assert_eq!(approval["chatRoomId"], room.as_str(), "{asked}");
    let approval_id = approval["approvalId"].as_str().unwrap().to_string();
    let state = asked["result"]["requestState"].as_str().unwrap().to_string();
    let card_seq = (0..100)
        .find_map(|_| {
            let found = as_user(&factory, "ann.rm", true, || {
                factory
                    .entity()
                    .unwrap()
                    .find("moqui.chat.ChatEvent")
                    .unwrap()
                    .eq("chatRoomId", text(&room))
                    .eq("senderUserId", text("RM_CLAUDE"))
                    .list()
                    .unwrap()
                    .values()
                    .iter()
                    .find(|row| {
                        row.get("contentJson")
                            .map(to_plain_string)
                            .is_some_and(|content| content.contains(&approval_id))
                    })
                    .and_then(|row| row.get("eventSeq").map(to_plain_string))
            });
            if found.is_none() {
                std::thread::sleep(Duration::from_millis(100));
            }
            found
        })
        .expect("the approval card in the room");
    let press = |username: &str| {
        let cookie = sign_in(address, username, "moqui");
        let (_, headers, html) = exchange(
            address,
            &http_request("GET", "/qapps", &[("Cookie", &cookie), ("Accept", "text/html")], ""),
        );
        let token = session_token(&html)
            .or_else(|| crate::common::header(&headers, "moquiSessionToken"))
            .expect("a session token");
        let cookie = merge_cookies(&cookie, &headers);
        let body = format!("chatRoomId={room}&eventSeq={card_seq}&decision=approve");
        let (status, _, text) = exchange(
            address,
            &http_request(
                "POST",
                "/chatAssistCard",
                &[
                    ("Cookie", &cookie),
                    ("Accept", "application/json"),
                    ("Content-Type", "application/x-www-form-urlencoded"),
                    ("X-CSRF-Token", &token),
                ],
                &body,
            ),
        );
        (status, text)
    };
    let (status, refused) = press("ann.rm");
    assert!(status != 200 && refused.contains("yourself"), "{status} {refused}");
    let (status, approved) = press("writer.rm");
    assert_eq!(status, 200, "{approved}");
    let ran = rpc(
        address,
        &key,
        "tools/call",
        json!({"name": "rm_update_enum_type", "arguments": arguments, "requestState": state}),
    );
    assert_eq!(ran["result"]["isError"], false, "{ran}");
    let description = as_user(&factory, "ann.rm", true, || {
        factory
            .entity()
            .unwrap()
            .find("moqui.basic.EnumerationType")
            .unwrap()
            .eq("enumTypeId", text("RM_TYPE"))
            .one()
            .unwrap()
            .and_then(|row| row.get("description").map(to_plain_string))
    });
    assert_eq!(description.as_deref(), Some("After"));

    // a screen session made in the turn is tied to its room; a call in it after the turn ended is not
    let names = rpc(address, &key, "tools/list", json!({}))["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_string))
        .collect::<Vec<_>>();
    assert!(names.iter().any(|name| name == "screen"), "{names:?}");
    let first = rpc(
        address,
        &key,
        "tools/call",
        json!({"name": "screen", "arguments": {"go": "/apps"}}),
    );
    let first_text = result_text(&first);
    let session = first_text
        .rsplit_once("session: ")
        .and_then(|(_, rest)| rest.split_whitespace().next())
        .unwrap_or_else(|| panic!("a session: {first}"))
        .to_string();
    let tie = || {
        as_user(&factory, "ann.rm", true, || {
            factory
                .entity()
                .unwrap()
                .find("moqui.agent.AgentConversation")
                .unwrap()
                .eq("conversationId", text(&session))
                .one()
                .unwrap()
                .map(|row| {
                    (
                        row.get("chatRoomId").map(to_plain_string).filter(|id| !id.is_empty()),
                        row.get("remoteTurnId").map(to_plain_string).filter(|id| !id.is_empty()),
                    )
                })
        })
    };
    let (tied_room, tied_turn) = tie().expect("the session's conversation");
    assert_eq!(tied_room.as_deref(), Some(room.as_str()));
    assert!(tied_turn.is_some());
    as_user(&factory, "ann.rm", true, || {
        factory
            .entity()
            .unwrap()
            .find("moqui.agent.AgentRemoteTurn")
            .unwrap()
            .eq("chatRoomId", text(&room))
            .update_all([(
                "expireDate".to_string(),
                Value::Timestamp(jiff::Timestamp::now() - jiff::SignedDuration::from_secs(60)),
            )])
            .unwrap()
    });
    rpc(
        address,
        &key,
        "tools/call",
        json!({"name": "screen", "arguments": {"go": "/apps", "session": session}}),
    );
    assert_eq!(tie(), Some((None, None)), "no room after the turn ended");

    // writes turned off: the member keeps screen to read with, and no write tool; a write call is refused
    as_user(&factory, "admin.rm", true, || {
        call(
            "org.moqui.agent.RemoteAgentServices.store#AgentRemoteEndpoint",
            &[("agentId", text("rm_claude")), ("allowWrites", text("N"))],
        )
    });
    let names = rpc(address, &key, "tools/list", json!({}))["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_string))
        .collect::<Vec<_>>();
    assert!(names.iter().any(|name| name == "screen"), "{names:?}");
    assert!(!names.iter().any(|name| name == "rm_update_enum_type"), "{names:?}");
    let read = rpc(
        address,
        &key,
        "tools/call",
        json!({"name": "screen", "arguments": {"go": "/apps"}}),
    );
    assert_eq!(read["result"]["isError"], false, "{read}");
    let refused = rpc(
        address,
        &key,
        "tools/call",
        json!({"name": "rm_update_enum_type", "arguments": {"enumTypeId": "RM_TYPE", "description": "No"}}),
    );
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("Allow writes"),
        "{refused}"
    );
}
