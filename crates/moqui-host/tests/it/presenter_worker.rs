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
                let file = |name: &str| {
                    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
                    std::fs::read_to_string(root.join(name)).unwrap()
                };
                let web = "../../runtime/components/base/webroot/screen/webroot";
                let (kind, text) = match path.split('?').next().unwrap_or("") {
                    script if script.starts_with("/js/") => ("text/javascript", file(&format!("{web}{script}"))),
                    "/qapps/x" => ("text/html", file("tests/it/testdata/picture.html")),
                    _ => ("text/html", HOME.to_string()),
                };
                let answer = if path == "/presenter/signin" {
                    "HTTP/1.1 302 Found\r\nLocation: /home\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                } else {
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: {kind}; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                        text.len()
                    )
                };
                let mut stream = stream;
                let _ = stream.write_all(answer.as_bytes());
            });
        }
    });
    (port, seen)
}

/// The picture of an answer.
fn pixels(answer: &Value) -> image::RgbImage {
    use base64::Engine as _;
    let png = base64::engine::general_purpose::STANDARD
        .decode(answer["png"].as_str().unwrap())
        .unwrap();
    image::load_from_memory(&png).unwrap().to_rgb8()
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

        // a picture: not of a page that cannot say what of it may be shown; of one that can, with that covered, and the page
        // the call watches is as it was after
        let shot = |full: bool| command(json!({ "action": "screenshot", "full": full, "side": 1568 }));
        let untold = ask(&mut socket, &mut id, shot(false)).await;
        assert_eq!(untold["error"], "refused", "{untold}");
        let open = command(json!({ "action": "open", "url": "/qapps/x" }));
        assert_eq!(ask(&mut socket, &mut id, open).await["ok"], true);
        let seen_part = ask(&mut socket, &mut id, shot(false)).await;
        assert_eq!(seen_part["ok"], true, "{seen_part}");
        assert!(
            seen_part["text"].as_str().unwrap().contains("kept from agents: "),
            "{}",
            seen_part["text"]
        );
        let part = pixels(&seen_part);
        assert_eq!((part.width(), part.height()), (1024, 768));
        assert_eq!(
            part.get_pixel(500, 20).0,
            [255, 0, 0],
            "the page's frame may be seen, as its text is read"
        );
        assert_eq!(part.get_pixel(80, 255).0, [0xc7, 0xcc, 0xd4], "a password may not");
        let whole = pixels(&ask(&mut socket, &mut id, shot(true)).await);
        assert_eq!((whole.width(), whole.height()), (1024, 1440));
        let after = ask(
            &mut socket,
            &mut id,
            command(json!({ "action": "find", "text": "Far down" })),
        )
        .await;
        assert_eq!(after["ok"], true, "{after}");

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

/// The picture of a page as its user: the key goes once in a POST, only what may go to AI is in it, every other part is
/// one flat color, and there is no picture when that cannot be told or the page is kept as a whole.
#[test]
fn a_picture_of_a_page_shows_only_what_may_go_to_ai() {
    let Ok(binary) = moqui_host::chromium::find_worker_browser("") else {
        eprintln!("no Chromium binary; skipped the picture test");
        return;
    };
    let (port, seen) = origin();
    let temp = std::env::temp_dir().join(format!("moqui-picture-test-{}", std::process::id()));
    std::fs::create_dir_all(&temp).unwrap();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    let take = |home: &str, view: Value| {
        let message = json!({
            "size": {"width": 800, "height": 720, "scale": 1}, "origins": [format!("http://127.0.0.1:{port}")],
            "signIn": {"path": "/presenter/signin", "key": "K2"}, "home": home, "view": view, "side": 1568,
        });
        runtime.block_on(moqui_host::browser_worker::picture::take(&binary, &temp, &message))
    };
    let taken = match take(
        "/qapps/x",
        json!({"dark": false, "locale": "es-MX", "timeZone": "America/Denver"}),
    ) {
        Ok(taken) => taken,
        Err((_, why)) if why.contains("sandbox") || why.contains("did not answer") => {
            eprintln!("Chromium does not run here: {why}; skipped the picture test");
            return;
        }
        Err(other) => panic!("{other:?}"),
    };
    let shot = pixels(&taken);
    if let Some(dir) = std::env::var_os("MOQUI_PICTURE_DIR") {
        shot.save(std::path::Path::new(&dir).join("h-fixture.png")).unwrap();
    }
    assert_eq!(taken["title"], "Fixture");
    // below the header, whose place is left out of the picture with no dialog that may be seen
    assert_eq!((shot.width(), shot.height()), (800, 680), "{:?}", taken["left"]);
    let red = shot.pixels().filter(|p| p[0] > 120 && p[1] < 110 && p[2] < 110).count();
    assert_eq!(red, 0, "what is kept from AI shows");
    let count = |color: [u8; 3]| shot.pixels().filter(|p| p.0 == color).count();
    assert!(count([0, 170, 0]) > 5000, "what may be seen does");
    assert!(count([0, 0, 255]) > 5000, "and a chart");
    // the place of each is one flat block: the section, the field, the password, the key, the token in text, the frame and
    // what is in a shadow root
    for top in [110, 170, 230, 290, 350, 410, 470, 530, 590] {
        let gray = image::Rgb([0xc7, 0xcc, 0xd4]);
        for (x, y) in [(20, top + 5), (80, top + 25), (150, top + 45)] {
            assert_eq!(*shot.get_pixel(x, y - 40), gray, "at {x}, {y}");
        }
    }
    let left = taken["left"].to_string();
    for part in [
        "field ssn, kept from AI",
        "a secret field",
        "a secret in the text",
        "a terminal",
        "a frame",
    ] {
        assert!(left.contains(part), "{part} in {left}");
    }
    // an element by what it is, on a page that scrolls
    let far = take(
        "/qapps/x",
        json!({"target": {"role": "button", "name": "Far down", "nth": 0}}),
    )
    .unwrap();
    assert_eq!(far["found"], true);
    let part = pixels(&far);
    assert!(
        part.width() < 200 && part.height() < 100,
        "{} by {}",
        part.width(),
        part.height()
    );
    assert_eq!(part.get_pixel(part.width() / 2, 20).0, [0, 170, 0]);

    assert_eq!(take("/qapps/x?whole", json!({})).unwrap_err().0, "kept");
    let (error, why) = take("/qapps/x?broken", json!({})).unwrap_err();
    assert_eq!(error, "unproved", "{why}");
    assert!(std::fs::read_dir(&temp).unwrap().next().is_none(), "no profile is left");
    let _ = std::fs::remove_dir_all(&temp);
    let seen = seen.lock().unwrap();
    assert!(seen
        .iter()
        .any(|(method, path, body)| method == "POST" && path == "/presenter/signin" && body == "key=K2"));
    assert!(!seen.iter().any(|(_, path, _)| path.contains("K2")));
}
