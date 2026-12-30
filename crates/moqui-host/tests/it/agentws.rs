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

//! The gates of the Agent Code socket, `/agentws` (docs/ai/Agent-Code.md, plans/agent-code/14-Security.md): off, the
//! socket and the descriptor are 404; on, another origin is 403, no sign-in and a scoped key are 401, a user without
//! `AgentCodeUse` is closed with 1008, a user with it gets the hello and the shell stream, and past a user's socket cap
//! the upgrade is 429. The public descriptor does not name the host's OS.

#![cfg(all(unix, feature = "embedded-postgres", feature = "axum", feature = "code"))]

use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use tungstenite::stream::MaybeTlsStream;
use tungstenite::{connect, ClientRequestBuilder, Message, WebSocket};

type Ws = WebSocket<MaybeTlsStream<TcpStream>>;

/// A user in no group but ALL_USERS (password moqui, as john.doe), so without `AgentCodeUse`.
const PLAIN_USER: &str = r#"<entity-facade-xml type="seed">
    <moqui.security.UserAccount userId="PLAIN_USER" username="plain.user" userFullName="Plain User"
        currentPassword="16ac58bbfa332c1c55bd98b53e60720bfa90d394" passwordHashType="SHA"/>
</entity-facade-xml>"#;

fn switch(enabled: &str) -> String {
    format!(
        r#"<webapp-list><webapp name="webroot"><endpoint path="/agentws" enabled="{enabled}"/></webapp></webapp-list>"#
    )
}

fn request(address: SocketAddr, headers: &[(&str, &str)]) -> ClientRequestBuilder {
    let uri: tungstenite::http::Uri = format!("ws://{address}/agentws?protocol=1").parse().unwrap();
    headers
        .iter()
        .fold(ClientRequestBuilder::new(uri), |request, (name, value)| {
            request.with_header(*name, *value)
        })
}

/// The HTTP status an upgrade with `headers` is refused with; panics when it opens.
fn refused(address: SocketAddr, headers: &[(&str, &str)]) -> u16 {
    match connect(request(address, headers)) {
        Err(tungstenite::Error::Http(response)) => response.status().as_u16(),
        Ok(_) => panic!("the socket opened with {headers:?}"),
        Err(err) => panic!("expected an HTTP refusal, got {err}"),
    }
}

fn open(address: SocketAddr, cookie: &str) -> Ws {
    let (mut socket, response) = connect(request(address, &[("Cookie", cookie)])).unwrap();
    assert_eq!(response.status().as_u16(), 101);
    if let MaybeTlsStream::Plain(stream) = socket.get_mut() {
        stream.set_read_timeout(Some(Duration::from_millis(200))).unwrap();
    }
    socket
}

/// The next text frame within 20 s, as JSON, or the close code and reason.
fn next(socket: &mut Ws) -> Result<serde_json::Value, (u16, String)> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        assert!(Instant::now() < deadline, "no frame in 20 s");
        match socket.read() {
            Ok(Message::Text(text)) => return Ok(serde_json::from_str(text.as_str()).unwrap()),
            Ok(Message::Close(frame)) => {
                return Err(frame.map_or((0, String::new()), |frame| {
                    (u16::from(frame.code), frame.reason.to_string())
                }))
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(err))
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(err) => panic!("read: {err}"),
        }
    }
}

fn get(address: SocketAddr, path: &str) -> (u16, String) {
    let (status, _, body) = crate::common::exchange(address, &crate::common::http_request("GET", path, &[], ""));
    (status, body)
}

#[test]
fn agent_code_is_404_while_its_switch_is_off() {
    if !crate::common::own_process() {
        return;
    }
    let gate = crate::common::start_with_conf("agentws-off", &switch("false"), &[]);
    let address = gate.server.address();
    let cookie = crate::common::sign_in(address, "john.doe", "moqui");
    gate.server.factory().flush_sessions().unwrap();
    assert_eq!(refused(address, &[("Cookie", &cookie)]), 404);
    assert_eq!(get(address, "/.well-known/moqui/agent-code").0, 404);
}

#[test]
fn the_agent_code_socket_checks_origin_sign_in_key_scope_permission_and_its_cap() {
    if !crate::common::own_process() {
        return;
    }
    let gate = crate::common::start_with_conf_properties("agentws-on", Some(PLAIN_USER), &switch("true"), &[]);
    let address = gate.server.address();
    let john = crate::common::sign_in(address, "john.doe", "moqui");
    let plain = crate::common::sign_in(address, "plain.user", "moqui");
    gate.server.factory().flush_sessions().unwrap();

    // the public descriptor: no user data, and not the host's OS or arch
    let (status, body) = get(address, "/.well-known/moqui/agent-code");
    assert_eq!(status, 200, "{body}");
    let descriptor: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert!(
        descriptor["environmentId"]
            .as_str()
            .is_some_and(|id| id.starts_with("env_")),
        "{body}"
    );
    assert!(descriptor["platform"].get("os").is_none(), "{body}");

    // another origin, no sign-in, a bad key, a key of one scope
    assert_eq!(
        refused(address, &[("Cookie", &john), ("Origin", "https://elsewhere.example")]),
        403
    );
    assert_eq!(refused(address, &[]), 401);
    assert_eq!(refused(address, &[("login_key", "not-a-key")]), 401);
    let scoped = {
        let factory = gate.server.factory();
        let context = factory.new_context();
        let _entered = context.enter();
        moqui_core::user::internal_login_user("john.doe").unwrap();
        moqui_core::user::get_scoped_key("git", "agentws test").unwrap()
    };
    assert_eq!(refused(address, &[("login_key", &scoped)]), 401);

    // signed in without AgentCodeUse: the socket opens and closes with 1008, naming the permission
    let mut socket = open(address, &plain);
    let (code, reason) = next(&mut socket).unwrap_err();
    assert_eq!(code, 1008);
    assert!(reason.contains("AgentCodeUse"), "{reason}");

    // with it (john.doe is in ADMIN): the hello, then the shell stream's snapshot
    let mut socket = open(address, &john);
    let hello = next(&mut socket).unwrap();
    assert_eq!(hello["hello"]["user"]["userId"], "EX_JOHN_DOE", "{hello}");
    assert_eq!(hello["hello"]["environmentId"], descriptor["environmentId"], "{hello}");
    assert!(hello["hello"]["platform"]["os"].is_string(), "{hello}");
    socket
        .send(Message::Text(
            r#"{"id":1,"m":"orchestration.subscribeShell","s":true,"p":{}}"#.into(),
        ))
        .unwrap();
    let item = next(&mut socket).unwrap();
    assert_eq!(item["id"], 1, "{item}");
    assert_eq!(item["i"]["kind"], "snapshot", "{item}");

    // a user's sockets are capped: this one and 15 more open, the next is 429
    let more: Vec<Ws> = (1..moqui_code::ws::MAX_SOCKETS_PER_USER)
        .map(|_| open(address, &john))
        .collect();
    assert_eq!(refused(address, &[("Cookie", &john)]), 429);
    drop(more);
}

/// The V2 command, run, message, receipt and event cursor commit together on the native path.
#[cfg(feature = "llm")]
#[test]
fn browser_launches_one_native_assist_turn() {
    use moqui_code::ws::{Env, Session};
    use moqui_llm::provider::fake;
    use moqui_llm::run::{self, RunState};
    use serde_json::{json, Value};

    if !crate::common::own_process() {
        return;
    }
    let seed = r#"<entity-facade-xml type="seed">
        <moqui.llm.LlmEndpoint llmEndpointId="browser-fake" protocol="fake" description="Browser fake" isLocal="Y"/>
        <moqui.llm.LlmModel modelId="browser-model" llmEndpointId="browser-fake" providerModel="fake-1" tier="balanced" contextWindow="131072"/>
        <moqui.llm.LlmFeatureBinding featureId="assist" modelId="browser-model" reasoningLevel="none"/>
        <moqui.agent.AgentDefinition agentId="assist" surfaces="drawer,chat,tui,code"/>
    </entity-facade-xml>"#;
    let gate = crate::common::start_with_conf_properties("agentws-native", Some(seed), &switch("true"), &[]);
    let factory = gate.server.factory();
    let context = factory.new_context();
    let _entered = context.enter();
    moqui_core::user::internal_login_user("john.doe").unwrap();
    let facade = factory.entity().unwrap();
    let env = Env {
        facade: &facade,
        runtime: factory.runtime_dir(),
    };
    let mut browser = Session::browser("EX_JOHN_DOE".into(), false);
    let mut send = |tag: &str, payload: &Value| {
        let frame = json!({"_tag":"Request","id":1,"tag":tag,"payload":payload,"headers":[]});
        let response = browser.on_text(&env, &frame.to_string());
        let decoded: Value = serde_json::from_str(&response[0]).unwrap();
        decoded["exit"].clone()
    };
    let config = send("server.getConfig", &json!({}));
    assert!(
        config["value"]["providers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|provider| { provider["instanceId"] == "native" && provider["models"][0]["slug"] == "assist" }),
        "{config}"
    );
    let project = send("projects.ensureScratch", &json!({}));
    let mut launch = json!({"threadId":"native-browser","commandId":"native-command","projectId":project["value"]["projectId"],
        "title":"Native turn","creationSource":"web","runtimeMode":"approval-required","interactionMode":"plan",
        "modelSelection":{"instanceId":"native","model":"assist"},"workspaceStrategy":{"type":"root"},
        "initialMessage":{"messageId":"native-message","text":"Reply with the test result.","attachments":[]}});
    let tag = "orchestration.launchThread";
    assert_eq!(send(tag, &launch)["_tag"], "Failure");
    assert!(moqui_code::t3::detail(&env, "EX_JOHN_DOE", "native-browser", false).is_err());
    launch["interactionMode"] = json!("default");
    fake::script("browser-fake", vec![fake::Reply::text("Native answer.")]);
    let reply = send(tag, &launch);
    assert_eq!(reply["_tag"], "Success", "{reply}");
    let run_id = reply["value"]["projection"]["runs"][0]["id"].as_str().unwrap();
    assert_eq!(
        run::wait_for(factory, run_id, Duration::from_secs(10)).unwrap(),
        RunState::Completed
    );
    let detail = moqui_code::t3::detail(&env, "EX_JOHN_DOE", "native-browser", false).unwrap();
    assert!(detail["snapshotSequence"].as_i64().unwrap() > reply["value"]["sequence"].as_i64().unwrap());
    let projection = &detail["projection"];
    assert_eq!(projection["runs"][0]["status"], "completed");
    assert_eq!(projection["messages"][0]["id"], "native-message");
    assert!(
        projection["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|message| { message["role"] == "assistant" && message["text"] == "Native answer." }),
        "{projection}"
    );
    assert!(moqui_code::t3::detail(&env, "another", "native-browser", false).is_err());
    let run = run::load_run(&facade, run_id).unwrap().unwrap();
    assert_eq!(run.surface, moqui_llm::prompt::Surface::Code);
    assert!(run.caps.to_text().is_empty());
    assert!(run.run_as_user_id.is_none());
    let drawer = run::StartRequest {
        user_id: "EX_JOHN_DOE".into(),
        conversation_id: Some("native-browser".into()),
        text: "Re-enter through a drawer".into(),
        ..run::StartRequest::default()
    };
    assert!(run::start_run(factory, &drawer).is_err());
    let rollback = json!({"commandId":"native-rollback","type":"checkpoint.rollback",
        "threadId":"native-browser","turnCount":1});
    assert_eq!(send("orchestration.dispatchCommand", &rollback)["_tag"], "Failure");
    let replay = send(tag, &launch);
    assert_eq!(replay["value"]["projection"]["runs"][0]["status"], "completed");
    assert_eq!(replay["value"]["sequence"], reply["value"]["sequence"]);
    assert_eq!(replay["value"]["projection"]["runs"].as_array().unwrap().len(), 1);
    launch["initialMessage"]["text"] = json!("different");
    assert_eq!(send(tag, &launch)["_tag"], "Failure");
    // A new command cannot attach a different thread to the user's previous message id.
    launch["threadId"] = json!("another-thread");
    launch["commandId"] = json!("another-command");
    assert_eq!(send(tag, &launch)["_tag"], "Failure");
    assert!(moqui_code::t3::detail(&env, "EX_JOHN_DOE", "another-thread", false).is_err());
}

/// ASVS 8.3.2: a socket with an open stream, which goes on with no call that would ask for its permission, is closed at
/// its next check once `AgentCodeUse` is taken from its user. The control: it stays open over several checks before.
/// Its hello is this server's first, with no descriptor read before it, so it stores the environment's id itself.
#[test]
fn an_open_agent_code_socket_ends_with_the_permission_it_was_opened_by() {
    if !crate::common::own_process() {
        return;
    }
    moqui_host::set_recheck_for_tests(Duration::from_millis(500));
    let gate = crate::common::start_with_conf_properties("agentws-ended", None, &switch("true"), &[]);
    let address = gate.server.address();
    let john = crate::common::sign_in(address, "john.doe", "moqui");
    gate.server.factory().flush_sessions().unwrap();
    let mut socket = open(address, &john);
    let hello = next(&mut socket).unwrap();
    assert!(
        hello["hello"]["environmentId"]
            .as_str()
            .is_some_and(|id| id.starts_with("env_")),
        "{hello}"
    );
    let subscribe = r#"{"id":1,"m":"orchestration.subscribeShell","s":true,"p":{}}"#;
    socket.send(Message::Text(subscribe.into())).unwrap();
    assert_eq!(next(&mut socket).unwrap()["i"]["kind"], "snapshot");
    std::thread::sleep(Duration::from_secs(2));
    socket
        .send(Message::Text(subscribe.replace(":1,", ":2,").into()))
        .unwrap();
    while next(&mut socket).expect("open while the permission stands")["id"] != 2 {}

    crate::common::end_grants(gate.server.factory(), "AgentCodeUse");
    let (code, reason) = loop {
        if let Err(closed) = next(&mut socket) {
            break closed;
        }
    };
    assert_eq!(code, 1008);
    assert!(reason.contains("AgentCodeUse"), "{reason}");
}
