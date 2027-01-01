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

//! The socket of a live conversation with Assist, `/assist/live` (docs/ai/Assist.md, "Talking"), with the fake engine:
//! another origin is 403 and no sign-in 401; a user without `AgentUse` is told so and closed; one with it talks, and the
//! request the voice hands on is answered through a turn of the drawer's. A picture it is shown is seen.

#![cfg(all(unix, feature = "embedded-postgres", feature = "axum", feature = "llm"))]

use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use moqui_llm::provider::fake;
use serde_json::{json, Value as Json};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{connect, ClientRequestBuilder, Message, WebSocket};

type Ws = WebSocket<MaybeTlsStream<TcpStream>>;

const ENDPOINT: &str = "live-talk";
const CONF: &str = r#"<llm-facade>
    <endpoint id="live-talk" protocol="fake"/>
    <model id="live-talk" endpoint="live-talk" name="fake-1" context-window="32768"/>
    <endpoint id="live-here" protocol="local" local="true"/>
    <model id="talks" endpoint="live-here" name="fake:live"><api-config>{"sees": true}</api-config></model>
    <model id="speaks" endpoint="live-here" name="fake:tts"/>
    <bind feature="assist" model="live-talk" reasoning="none"/>
    <bind feature="live" model="talks"/>
    <bind feature="speak" model="speaks"/>
</llm-facade>"#;
/// A user in no group but ALL_USERS (password moqui, as john.doe), so without `AgentUse`.
const PLAIN_USER: &str = r#"<entity-facade-xml type="seed">
    <moqui.security.UserAccount userId="PLAIN_USER" username="plain.user" userFullName="Plain User"
        currentPassword="16ac58bbfa332c1c55bd98b53e60720bfa90d394" passwordHashType="SHA"/>
</entity-facade-xml>"#;

fn request(address: SocketAddr, headers: &[(&str, &str)]) -> ClientRequestBuilder {
    let uri: tungstenite::http::Uri = format!("ws://{address}/assist/live").parse().unwrap();
    headers
        .iter()
        .fold(ClientRequestBuilder::new(uri), |request, (name, value)| {
            request.with_header(*name, *value)
        })
}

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
        stream.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
    }
    socket
        .send(Message::Text(json!({"type": "start"}).to_string().into()))
        .unwrap();
    socket
}

/// Sound of `millis`, a tone or quiet.
fn sound(socket: &mut Ws, millis: usize, loud: bool) {
    for _ in 0..millis / 80 {
        let bytes: Vec<u8> = (0..1280)
            .map(|n| {
                if loud {
                    ((n as f32 * 0.17).sin() * 6000.0) as i16
                } else {
                    0
                }
            })
            .flat_map(i16::to_le_bytes)
            .collect();
        socket.send(Message::Binary(bytes.into())).unwrap();
    }
}

/// The next message of `kind` within 20 s, and the bytes of speech before it; quiet is sent while it waits.
fn until(socket: &mut Ws, kind: &str) -> (Json, usize) {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut speech = 0;
    while Instant::now() < deadline {
        match socket.read() {
            Ok(Message::Text(text)) => {
                let message: Json = serde_json::from_str(text.as_str()).unwrap();
                if message["type"] == kind {
                    return (message, speech);
                }
                assert_ne!(message["type"], "end", "{message}");
            }
            Ok(Message::Binary(bytes)) => speech += bytes.len() - 4,
            Ok(_) => {}
            Err(tungstenite::Error::Io(err))
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                if kind != "end" {
                    sound(socket, 80, false);
                }
            }
            Err(err) => panic!("read: {err}"),
        }
    }
    panic!("no {kind} in 20 s");
}

#[test]
fn a_conversation_over_the_socket() {
    if !crate::common::own_process() {
        return;
    }
    let gate = crate::common::start_with_conf_properties("assist-live", Some(PLAIN_USER), CONF, &[]);
    let address = gate.server.address();
    let (john, token) = crate::assist::browser(address, "john.doe");
    let plain = crate::common::sign_in(address, "plain.user", "moqui");
    gate.server.factory().flush_sessions().unwrap();

    assert_eq!(
        refused(address, &[("Cookie", &john), ("Origin", "https://elsewhere.example")]),
        403
    );
    assert_eq!(refused(address, &[]), 401);
    let (end, _) = until(&mut open(address, &plain), "end");
    assert_eq!(end["reason"], "forbidden", "{end}");

    fake::clear(ENDPOINT);
    fake::script(ENDPOINT, vec![fake::Reply::text("Forty orders are open.")]);
    let mut socket = open(address, &john);
    until(&mut socket, "ready");
    // the next binary frame is the picture, and those after it are sound again
    let picture = json!({"type": "picture"}).to_string();
    socket.send(Message::Text(picture.into())).unwrap();
    socket.send(Message::Binary(vec![7; 100_000].into())).unwrap();
    sound(&mut socket, 800, true);
    sound(&mut socket, 1600, false);
    let (ask, _) = until(&mut socket, "ask");
    assert!(ask["text"].as_str().unwrap().ends_with("a picture of 100000"), "{ask}");
    let turn = json!({"text": ask["text"], "clientMessageId": "live-1", "clientId": "tab-1"}).to_string();
    let (status, _, body) = crate::common::exchange(
        address,
        &crate::common::http_request(
            "POST",
            "/assist/turn",
            &[
                ("Cookie", &john),
                ("Content-Type", "application/json"),
                ("Accept", "application/json"),
                ("moquiSessionToken", &token),
            ],
            &turn,
        ),
    );
    assert_eq!(status, 200, "{body}");
    let run: Json = serde_json::from_str(&body).unwrap();
    let asked = json!({"type": "asked", "call": ask["call"], "runId": run["runId"]});
    socket.send(Message::Text(asked.to_string().into())).unwrap();
    let (text, _) = until(&mut socket, "text");
    assert!(text["delta"].as_str().unwrap().starts_with("Forty"), "{text}");
    let (_, speech) = until(&mut socket, "spoken");
    assert!(speech > 24_000, "{speech} bytes of speech");
}
