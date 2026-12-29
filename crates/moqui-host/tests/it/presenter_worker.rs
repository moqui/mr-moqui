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
    <label>Due <input id=due type=date value=2026-03-04></label>\
    <label>Count <input id=count type=number value=17></label>\
    <label>Note <textarea id=note>two words</textarea></label>\
    <label>Status <select id=status><option>Placed</option><option selected>Approved</option></select></label>\
    <details open><summary>Totals</summary>and loose text<p>grand total 41</p></details>\
    <label>Done <progress max=100 value=60></progress></label>\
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
            with_parent: false,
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
                "origins": [origin], "signIn": {"path": "/presenter/signin", "key": "K1 one/time"}, "home": "/home", "redactKeys": ["badgeNo"],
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
        let after = after["text"].as_str().unwrap();
        assert!(after.contains("west shown"), "{after}");
        // a field's own inner parts are part of it: its value is read, and nothing of it is said to be left out
        for value in ["value=\"west\"", "2026-03-04", "17", "two words", "Approved", "grand total 41", "and loose text"] {
            assert!(after.contains(value), "{value} in {after}");
        }
        assert!(!after.contains("kept from agents"), "{after}");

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
        // its text: what may be read with its refs, and a line with the reason for each part that may not
        let read = ask(&mut socket, &mut id, command(json!({ "action": "read" }))).await;
        let text = read["text"].as_str().unwrap_or_default();
        for part in [
            "Seen",
            "[kept from agents: field ssn, kept from AI]",
            "[kept from agents: a terminal]",
        ] {
            assert!(text.contains(part), "{part} in {read}");
        }
        for part in [
            "SEEN-NOT",
            "A section",
            "loose text",
            "A terminal",
            "An option",
            "drawn late",
            "abc",
        ] {
            assert!(!text.contains(part), "{part} in {text}");
        }
        ref_of(text, "button \"Far down\"");
        ref_of(text, "textbox \"Password\" (a secret field)");
        let find = command(json!({ "action": "find", "text": "SEEN-NOT-7" }));
        assert_eq!(ask(&mut socket, &mut id, find).await["error"], "refused");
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

        // and of one that draws what is kept from agents for a moment after its window changed its size, which a capture of
        // what is below the window does: not in any of them, and the window is as it was
        for late in [0, 5, 10, 20, 40, 80] {
            let url = format!("/qapps/x?resized={late}");
            let open = command(json!({ "action": "open", "url": url }));
            assert_eq!(ask(&mut socket, &mut id, open).await["ok"], true);
            let whole = pixels(&ask(&mut socket, &mut id, shot(true)).await);
            assert_eq!((whole.width(), whole.height()), (1024, 1440));
            let red = |x: u32, y: u32| whole.get_pixel(x, y)[0] > 200 && whole.get_pixel(x, y)[1] < 80;
            let shown = (325..465).any(|x| (705..745).any(|y| red(x, y)));
            assert!(
                !shown,
                "what is kept from agents shows, drawn {late} ms after the resize"
            );
        }
        let part = pixels(&ask(&mut socket, &mut id, shot(false)).await);
        assert_eq!((part.width(), part.height()), (1024, 768));

        // one kept as a whole is not read
        let open = command(json!({ "action": "open", "url": "/qapps/x?whole" }));
        assert_eq!(ask(&mut socket, &mut id, open).await["ok"], true);
        let kept = ask(&mut socket, &mut id, command(json!({ "action": "read" }))).await;
        assert!(kept["message"].as_str().unwrap().contains("kept from agents"), "{kept}");

        // a picture that is stopped ends then, not when its page has loaded or its time is over
        let picture = json!({
            "type": "picture", "picture": "P1", "id": 900, "size": {"width": 800, "height": 600, "scale": 1},
            "origins": [origin], "signIn": {"path": "/presenter/signin", "key": "K3"}, "home": "/qapps/x?slow",
        });
        socket.send(Message::text(picture.to_string())).await.unwrap();
        tokio::time::sleep(Duration::from_millis(2500)).await;
        let began = std::time::Instant::now();
        socket
            .send(Message::text(json!({ "type": "stop", "picture": "P1" }).to_string()))
            .await
            .unwrap();
        let stopped = next(&mut socket).await;
        assert_eq!(
            (&stopped["id"], &stopped["error"]),
            (&json!(900), &json!("stopped")),
            "{stopped}"
        );
        assert!(began.elapsed() < Duration::from_secs(3));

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
            "redactKeys": ["badgeNo"],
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
    let red = shot.pixels().filter(|p| p[0] > 190 && p[1] < 80 && p[2] < 80).count();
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
    // one rule with the outline of the same page: nothing of it is read either
    let outline = seen
        .lock()
        .unwrap()
        .iter()
        .find(|(_, path, _)| path == "/outline")
        .unwrap()
        .2
        .clone();
    assert!(
        outline.contains("SEEN-NOT-1") && outline.contains("SEEN-NOT-7"),
        "{outline}"
    );
    let read = moqui_llm::picture::as_read(&outline, &["badgeNo".to_string()]);
    assert!(!read.contains("SEEN-NOT"), "{read}");
    // an element by what it is, on a page that scrolls; with the input of forms this render does not have, which is said and
    // waited for once, and of one it has, whose status the page fills in by itself
    let gone: Vec<String> = (0..7).map(|n| format!("f{n}")).collect();
    let values: serde_json::Map<String, Value> = gone.iter().map(|name| (name.clone(), json!("x"))).collect();
    let forms = json!([{"domId": "Gone", "values": values, "dirty": gone}, {"domId": "Gone2", "values": {"a": "1"}, "dirty": ["a"]},
        {"domId": "Known", "values": {"title": "Typed", "status": "open"}, "dirty": ["title", "status"]}]);
    let began = std::time::Instant::now();
    let far = take(
        "/qapps/x",
        json!({"target": {"role": "button", "name": "Far down", "nth": 0}, "forms": forms}),
    )
    .unwrap();
    assert!(began.elapsed() < Duration::from_secs(10), "{:?}", began.elapsed());
    assert_eq!((&far["found"], &far["fields"]), (&json!(true), &json!(["title"])));
    assert_eq!(far["missing"].as_array().unwrap().len(), 8, "{}", far["missing"]);
    let part = pixels(&far);
    assert!(
        part.width() < 200 && part.height() < 100,
        "{} by {}",
        part.width(),
        part.height()
    );
    assert_eq!(part.get_pixel(part.width() / 2, 20).0, [0, 170, 0]);

    // one page in several looks: each whole, light and dark with the covers of each, and as wide as a phone
    let look = |width: u32, dark: bool| json!({"size": {"width": width, "height": 720, "scale": 1}, "dark": dark});
    let looks = json!({
        "size": {"width": 800, "height": 720, "scale": 1}, "origins": [format!("http://127.0.0.1:{port}")],
        "signIn": {"path": "/presenter/signin", "key": "K3"}, "home": "/qapps/x", "side": 1568, "redactKeys": ["badgeNo"],
        "looks": [look(800, false), look(800, true), look(390, false)],
    });
    let all = runtime
        .block_on(moqui_host::browser_worker::picture::take(&binary, &temp, &looks))
        .unwrap();
    let more = all["more"].as_array().unwrap();
    let shots = [&all["png"], &more[0], &more[1]].map(|png| pixels(&json!({ "png": png })));
    let sizes = shots.each_ref().map(|shot| (shot.width(), shot.height() > 1300));
    assert_eq!(sizes, [(800, true), (800, true), (390, true)]);
    for (shot, gray) in shots
        .iter()
        .zip([[0xc7, 0xcc, 0xd4], [0x4a, 0x4f, 0x57], [0xc7, 0xcc, 0xd4]])
    {
        assert_eq!(shot.get_pixel(20, 75).0, gray);
        assert_eq!(
            shot.pixels().filter(|p| p[0] > 190 && p[1] < 80 && p[2] < 80).count(),
            0
        );
        assert_eq!(shot.get_pixel(140, 1265).0, [0, 170, 0], "its end is in it");
    }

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

/// The part this process plays in [`a_child_worker_ends_with_its_server`].
#[cfg(unix)]
const ROLE: &str = "MOQUI_TEST_WORKER_ROLE";

/// A worker that a server started (`--with-parent`) ends when that server is gone, also one that was killed.
#[cfg(unix)]
#[test]
fn a_child_worker_ends_with_its_server() {
    use std::process::{Command, Stdio};
    let again = |role: &str| {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "presenter_worker::a_child_worker_ends_with_its_server",
                "--nocapture",
            ])
            .env(ROLE, role)
            .env("MOQUI_TEST_WORKER_TOKEN", "t");
        command
    };
    match std::env::var(ROLE).as_deref() {
        Ok("worker") => {
            // no browser is needed, so none is started
            let args = [
                "--listen",
                "127.0.0.1:0",
                "--token-env",
                "MOQUI_TEST_WORKER_TOKEN",
                "--with-parent",
                "--chromium",
                "/none",
            ];
            std::process::exit(moqui_host::browser_worker::main(&args.map(str::to_string)));
        }
        Ok(_) => {
            let mut worker = again("worker")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()
                .unwrap();
            let _held = worker.stdin.take();
            println!("\nworker {}", worker.id());
            let _ = worker.wait();
            std::thread::sleep(Duration::from_secs(30));
            return;
        }
        Err(_) => {}
    }
    let mut server = again("server").stdout(Stdio::piped()).spawn().unwrap();
    let mut lines = BufReader::new(server.stdout.take().unwrap()).lines();
    let pid = lines
        .find_map(|line| line.unwrap().strip_prefix("worker ").map(str::to_string))
        .unwrap();
    let alive = || {
        let mut kill = Command::new("kill");
        kill.args(["-0", &pid])
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success()
    };
    std::thread::sleep(Duration::from_millis(800));
    assert!(alive(), "it runs while its server does");
    server.kill().unwrap();
    server.wait().unwrap();
    let until = std::time::Instant::now() + Duration::from_secs(8);
    while alive() && std::time::Instant::now() < until {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!alive(), "the worker {pid} outlived its server");
}
