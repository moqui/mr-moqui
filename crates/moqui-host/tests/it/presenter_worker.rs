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

//! The presenter's browser worker on its own (plans/archive/Assist-Presenter.md §2.2, §2.7 to §2.9): no database and no
//! server, a loopback page standing in for the server's origin. The worker's socket refuses a node without its token;
//! a session signs in with its one-time key in a POST body, reads the page, types and clicks, refuses a password field,
//! an upload and an external site, and ends. With no Chromium, or one that will not run with its sandbox, the test logs
//! that and passes.
#![cfg(feature = "presenter")]

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use moqui_host::browser_worker::{serve_on, Worker, WorkerOptions};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::tungstenite::Message;

const HOME: &str = "<!doctype html><title>Orders</title><h1>Find Orders</h1>\
    <label>Region <input id=region></label>\
    <label>Password <input id=pw type=password></label>\
    <label>Attachment <input id=file type=file></label>\
    <button onclick=\"document.getElementById('out').textContent = document.getElementById('region').value + ' shown'\">Show</button>\
    <p id=out>nothing yet</p>";

/// The requests the stand-in server saw: method, path and body.
type Seen = Arc<Mutex<Vec<(String, String, String)>>>;

/// A loopback HTTP server: the sign-in answers a redirect to `/home`, `/home` the page.
fn origin() -> (u16, Seen) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen: Seen = Arc::default();
    let log = Arc::clone(&seen);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let log = Arc::clone(&log);
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                if reader.read_line(&mut line).is_err() {
                    return;
                }
                let mut parts = line.split_whitespace();
                let method = parts.next().unwrap_or("").to_string();
                let path = parts.next().unwrap_or("").to_string();
                let mut length = 0;
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).is_err() || header.trim().is_empty() {
                        break;
                    }
                    if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap_or(0);
                    }
                }
                let mut body = vec![0; length];
                let _ = reader.read_exact(&mut body);
                log.lock()
                    .unwrap()
                    .push((method, path.clone(), String::from_utf8_lossy(&body).into_owned()));
                let answer = if path == "/presenter/signin" {
                    "HTTP/1.1 302 Found\r\nLocation: /home\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                } else {
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{HOME}",
                        HOME.len()
                    )
                };
                let mut stream = stream;
                let _ = stream.write_all(answer.as_bytes());
            });
        }
    });
    (port, seen)
}

type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// The next message that is not a `room` or an `event`.
async fn next(socket: &mut Socket) -> Value {
    loop {
        let message = tokio::time::timeout(Duration::from_secs(30), socket.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        if let Message::Text(text) = message {
            let value: Value = serde_json::from_str(&text).unwrap();
            if value["type"] != "room" && value["type"] != "event" {
                return value;
            }
        }
    }
}

/// Send `message` with the next id and wait for its reply.
async fn ask(socket: &mut Socket, id: &mut u64, mut message: Value) -> Value {
    *id += 1;
    message["id"] = json!(*id);
    socket.send(Message::text(message.to_string())).await.unwrap();
    loop {
        let value = next(socket).await;
        if value["type"] == "reply" && value["id"] == json!(*id) {
            return value;
        }
    }
}

/// The ref of the first line of `text` that has `needle`.
fn ref_of(text: &str, needle: &str) -> String {
    let line = text
        .lines()
        .find(|line| line.contains(needle))
        .unwrap_or_else(|| panic!("{needle} in {text}"));
    line.trim()
        .trim_start_matches('[')
        .split(']')
        .next()
        .unwrap()
        .to_string()
}

#[test]
fn a_session_signs_in_reads_types_clicks_and_refuses_secrets_and_the_web() {
    let Ok(binary) = moqui_host::chromium::find_worker_browser("") else {
        eprintln!("no Chromium binary; skipped the browser worker test");
        return;
    };
    let (port, seen) = origin();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async move {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let temp = std::env::temp_dir().join(format!("moqui-worker-test-{}", std::process::id()));
        std::fs::create_dir_all(&temp).unwrap();
        let options = WorkerOptions {
            listen: address,
            token: "t0ken".into(),
            max_sessions: 1,
            chromium: Some(binary),
            temp: temp.clone(),
        };
        let worker = Worker::new(options).await;
        tokio::spawn(serve_on(listener, worker));
        let url = format!("ws://{address}/");

        // no token, no socket
        assert!(tokio_tungstenite::connect_async(url.as_str()).await.is_err());

        let mut request = url.as_str().into_client_request().unwrap();
        request
            .headers_mut()
            .insert("Authorization", "Bearer t0ken".parse().unwrap());
        let (mut socket, _) = tokio_tungstenite::connect_async(request).await.unwrap();
        let hello = next(&mut socket).await;
        assert_eq!(hello["type"], "hello");
        if hello["sandbox"] != "ok" {
            eprintln!(
                "Chromium does not run here: {}; skipped the browser worker test",
                hello["sandbox"]
            );
            return;
        }
        let mut id = 0;
        let origin = format!("http://127.0.0.1:{port}");
        let started = ask(
            &mut socket,
            &mut id,
            json!({
                "type": "start", "session": "S1", "size": {"width": 1024, "height": 768, "scale": 1},
                "origins": [origin], "signIn": {"path": "/presenter/signin", "key": "K1 one/time"}, "home": "/home",
                "actPreviewMs": 0,
            }),
        )
        .await;
        assert_eq!(started["ok"], true, "{started}");
        // the key went in a POST body, never in a URL
        {
            let seen = seen.lock().unwrap();
            assert!(
                seen.iter().any(|(method, path, body)| method == "POST"
                    && path == "/presenter/signin"
                    && body == "key=K1%20one%2Ftime"),
                "{seen:?}"
            );
            assert!(!seen.iter().any(|(_, path, _)| path.contains("K1")));
        }
        let command = |command: Value| json!({ "type": "command", "session": "S1", "command": command });

        let read = ask(&mut socket, &mut id, command(json!({ "action": "read" }))).await;
        assert_eq!(read["ok"], true, "{read}");
        let text = read["text"].as_str().unwrap().to_string();
        assert!(text.contains(&format!("url: {origin}/home")), "{text}");
        assert_eq!(read["internal"], true);
        let region = ref_of(&text, "textbox \"Region\"");
        let password = ref_of(&text, "textbox \"Password\"");
        let show = ref_of(&text, "button \"Show\"");

        let typed = ask(
            &mut socket,
            &mut id,
            command(json!({ "action": "act", "ref": region, "kind": "type", "value": "west" })),
        )
        .await;
        assert_eq!(typed["ok"], true, "{typed}");
        let clicked = ask(
            &mut socket,
            &mut id,
            command(json!({ "action": "act", "ref": show, "kind": "click" })),
        )
        .await;
        assert_eq!(clicked["ok"], true, "{clicked}");
        let after = ask(&mut socket, &mut id, command(json!({ "action": "read" }))).await;
        assert!(after["text"].as_str().unwrap().contains("west shown"), "{after}");

        let secret = ask(
            &mut socket,
            &mut id,
            command(json!({ "action": "act", "ref": password, "kind": "type", "value": "hunter2" })),
        )
        .await;
        assert_eq!(secret["ok"], false);
        assert_eq!(secret["error"], "refused");
        assert!(secret["message"].as_str().unwrap().contains("no passwords"), "{secret}");

        // a file input opens no chooser and is given nothing
        let attachment = text
            .lines()
            .find(|line| line.trim_start().starts_with('[') && line.contains("Attachment"))
            .map(|line| ref_of(line, "Attachment"))
            .unwrap_or_else(|| panic!("the file input in {text}"));
        let upload = ask(
            &mut socket,
            &mut id,
            command(json!({ "action": "act", "ref": attachment, "kind": "click" })),
        )
        .await;
        assert_eq!(upload["ok"], true, "{upload}");
        assert!(upload["text"].as_str().unwrap().contains("uploads nothing"), "{upload}");

        let stale = ask(
            &mut socket,
            &mut id,
            command(json!({ "action": "act", "ref": "e999999", "kind": "click" })),
        )
        .await;
        assert_eq!(stale["error"], "refused");

        let web = ask(
            &mut socket,
            &mut id,
            command(json!({ "action": "open", "url": "https://example.org/" })),
        )
        .await;
        assert_eq!(web["ok"], false);
        assert_eq!(web["error"], "refused", "{web}");

        let busy = ask(
            &mut socket,
            &mut id,
            json!({ "type": "start", "session": "S2", "origins": [format!("http://127.0.0.1:{port}")] }),
        )
        .await;
        assert_eq!(busy["error"], "busy", "{busy}");

        let ended = ask(&mut socket, &mut id, json!({ "type": "end", "session": "S1" })).await;
        assert_eq!(ended["ok"], true, "{ended}");
        let gone = ask(&mut socket, &mut id, command(json!({ "action": "read" }))).await;
        assert_eq!(gone["error"], "notFound");
        let _ = std::fs::remove_dir_all(&temp);
    });
}
