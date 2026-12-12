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

//! The built binary's serve mode (plans/Candle-Vulkan.md §6, RH2): `moqui-ml-helper serve` on loopback under its
//! sandbox (Landlock and seccomp on Linux), with a key, answering a chat; and refusing to start off loopback without
//! keys. The routes one by one are the library's tests (`src/api/tests.rs`).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use moqui_ml_proto::message::Configure;
use moqui_ml_proto::types::{DeviceKind, EngineConfig, Mode, ModelSpec, Need};
use serde_json::{json, Value as Json};

const KEY: &str = "serve-mode-key-0123456789";

const CHAT: &str = r"
;({
  load() { return {}; },
  info(model) { return {context: 2048, tool_format: 'hermes'}; },
  generate(model, messages, options, onToken) {
    onToken('hello');
    return {text: 'hello', finish: 'stop', usage: {input: 1, output: 1}};
  },
})
";

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("moqui-ml-helper-serve-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

/// Settings offering a chat model whose script and directory are in `dir`, the models location beside them.
fn settings(dir: &Path) -> PathBuf {
    let models = dir.join("models");
    let model = dir.join("chat-model");
    std::fs::create_dir_all(&models).unwrap();
    std::fs::create_dir_all(&model).unwrap();
    let script = dir.join("chat.js");
    std::fs::write(&script, CHAT).unwrap();
    let spec = ModelSpec {
        id: "chat".to_string(),
        mode: Mode::Chat,
        script,
        script_sha256: None,
        settings: json!({}),
        dir: model,
        files: Vec::new(),
        file_sha256: Vec::new(),
        file_loads: Vec::new(),
        need: Need {
            weights_bytes: 0,
            working_bytes: 1 << 20,
            exact: true,
        },
        dtype: None,
        device: Some(DeviceKind::Cpu),
        engine: None,
        lib_roots: Vec::new(),
    };
    let configure = Configure::of(EngineConfig {
        models_location: models,
        device: DeviceKind::Cpu,
        ..EngineConfig::default()
    });
    let file = dir.join("settings.json");
    std::fs::write(&file, json!({"configure": configure, "models": [spec]}).to_string()).unwrap();
    file
}

fn helper() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_moqui-ml-helper"));
    command.env("RUST_LOG", "info");
    command
}

/// A helper process, killed and waited for when dropped.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A helper serving on a port of loopback: the process and its address, read from its log, and the rest of its log.
fn start(dir: &Path) -> (Running, String, std::sync::mpsc::Receiver<String>) {
    let keys = dir.join("keys");
    std::fs::write(&keys, format!("{KEY}\n")).unwrap();
    let mut child = Running(
        helper()
            .args(["serve", "--listen", "127.0.0.1:0", "--config"])
            .arg(settings(dir))
            .arg("--keys")
            .arg(&keys)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let (lines, read) = std::sync::mpsc::channel();
    let stderr = child.0.stderr.take().unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if lines.send(line).is_err() {
                return;
            }
        }
    });
    let mut log = Vec::new();
    loop {
        let line = read
            .recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("no address in its log: {log:#?}"));
        if let Some((_, rest)) = line.split_once("listening on ") {
            let address = rest.split_whitespace().next().unwrap().to_string();
            return (child, address, read);
        }
        log.push(line);
    }
}

fn post(address: &str, path: &str, body: &Json) -> (u16, Json) {
    let mut stream = TcpStream::connect(address).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let body = body.to_string();
    write!(
        stream,
        "POST {path} HTTP/1.1\r\nHost: helper\r\nConnection: close\r\nAuthorization: Bearer {KEY}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut raw = String::new();
    let _ = stream.read_to_string(&mut raw);
    let (head, body) = raw.split_once("\r\n\r\n").unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    (status, serde_json::from_str(body).unwrap_or(Json::Null))
}

#[test]
fn the_binary_serves_a_chat_on_loopback_under_its_sandbox() {
    let dir = scratch("chat");
    let (child, address, log) = start(&dir);
    let (status, answer) = post(
        &address,
        "/v1/chat/completions",
        &json!({"model": "chat", "messages": [{"role": "user", "content": "hi"}]}),
    );
    drop(child);
    let lines: Vec<String> = log.try_iter().collect();
    assert_eq!(status, 200, "{answer}\n{lines:#?}");
    assert_eq!(answer["choices"][0]["message"]["content"], "hello");
    if cfg!(target_os = "linux") {
        assert!(
            lines.iter().any(|line| line.contains("Landlock")),
            "the log says how it is held: {lines:#?}"
        );
    }
}

#[test]
fn the_binary_will_not_serve_off_loopback_without_keys() {
    let dir = scratch("open");
    let output = helper()
        .args(["serve", "--listen", "0.0.0.0:0", "--config"])
        .arg(settings(&dir))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--keys is required"));
}
