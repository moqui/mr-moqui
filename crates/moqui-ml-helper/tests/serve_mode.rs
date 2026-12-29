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

//! The built binary's serve mode (plans/archive/Candle-Vulkan.md §6, RH2): `moqui-ml-helper serve` under its sandbox
//! (Landlock and seccomp on Linux), over HTTPS with a key, answering a chat; refused a model's files that came after it
//! was confined (Landlock holding it); serving off loopback only confined; and refusing to start off loopback without
//! keys. A standalone helper (RH3) serving from its TOML settings, writing out the scripts it carries, listing its
//! catalog and refusing to pull a model no catalog has. The routes one by one are the library's tests
//! (`src/api/tests.rs`), the standalone settings, scripts and `pull` against a local server `src/standalone/tests.rs`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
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

/// An embedder that loads its weights' one file: a model whose files the sandbox does not reach does not load.
const EMBED: &str = r"
;({
  load(weights, conf) { return {w: ec.ml.load(weights.files['model.safetensors']).get('w')}; },
  embed(model, texts, opts) { return texts.map(() => [1, 0, 0, 0]); },
})
";

/// `w`, 4 x 4 f32 of zeros, as safetensors.
fn safetensors() -> Vec<u8> {
    let mut header = json!({"w": {"dtype": "F32", "shape": [4, 4], "data_offsets": [0, 64]}}).to_string();
    while !header.len().is_multiple_of(8) {
        header.push(' ');
    }
    let mut bytes = (header.len() as u64).to_le_bytes().to_vec();
    bytes.extend_from_slice(header.as_bytes());
    bytes.extend_from_slice(&[0_u8; 64]);
    bytes
}

/// Whether this kernel has Landlock.
fn landlock() -> bool {
    cfg!(target_os = "linux")
        && std::fs::read_to_string("/sys/kernel/security/lsm")
            .is_ok_and(|lsm| lsm.split(',').any(|name| name == "landlock"))
}

/// A test's own directory, removed when it is dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("moqui-ml-helper-serve-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir.canonicalize().unwrap())
    }
}

impl std::ops::Deref for Scratch {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An address of this machine's that is not loopback (the one it would send from), if it has one; no packet is sent.
fn own_address() -> Option<std::net::IpAddr> {
    let probe = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    probe.connect("192.0.2.1:9").ok()?;
    let address = probe.local_addr().ok()?.ip();
    (!address.is_loopback() && !address.is_unspecified()).then_some(address)
}

fn spec(id: &str, mode: Mode, script: PathBuf, dir: PathBuf, files: Vec<String>) -> ModelSpec {
    ModelSpec {
        id: id.to_string(),
        mode,
        script,
        script_sha256: None,
        settings: json!({}),
        dir,
        files,
        file_sha256: Vec::new(),
        file_loads: Vec::new(),
        need: Need {
            weights_bytes: 64,
            working_bytes: 1 << 20,
            exact: true,
        },
        dtype: None,
        device: Some(DeviceKind::Cpu),
        lib_roots: Vec::new(),
    }
}

/// Settings offering a chat model whose script and directory are in `dir`, the models location beside them, and an
/// embedder (`late`) whose directory is made only once the helper is confined.
fn settings(dir: &Path) -> PathBuf {
    let models = dir.join("models");
    let model = dir.join("chat-model");
    std::fs::create_dir_all(&models).unwrap();
    std::fs::create_dir_all(&model).unwrap();
    let script = dir.join("chat.js");
    std::fs::write(&script, CHAT).unwrap();
    let chat = spec("chat", Mode::Chat, script, model, Vec::new());
    let embed_script = dir.join("embed.js");
    std::fs::write(&embed_script, EMBED).unwrap();
    let late = spec(
        "late",
        Mode::Embed,
        embed_script,
        dir.join("late-model"),
        vec!["model.safetensors".to_string()],
    );
    let configure = Configure::of(EngineConfig {
        models_location: models,
        device: DeviceKind::Cpu,
        ..EngineConfig::default()
    });
    let file = dir.join("settings.json");
    std::fs::write(
        &file,
        json!({"configure": configure, "models": [chat, late]}).to_string(),
    )
    .unwrap();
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

/// A helper serving on `listen` with a key (and `extra` arguments): the process, its port, read from its log, and its
/// log until it serves, with the rest to come.
fn start(
    dir: &Path,
    listen: &str,
    extra: &[&std::ffi::OsStr],
) -> (Running, u16, Vec<String>, std::sync::mpsc::Receiver<String>) {
    let keys = dir.join("keys");
    std::fs::write(&keys, format!("{KEY}\n")).unwrap();
    let mut command = helper();
    command
        .args(["serve", "--listen", listen, "--config"])
        .arg(settings(dir))
        .arg("--keys")
        .arg(&keys)
        .args(extra);
    run(command)
}

/// The helper `command` serving: as [`start`].
fn run(mut command: Command) -> (Running, u16, Vec<String>, std::sync::mpsc::Receiver<String>) {
    let mut child = Running(
        command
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
    let mut log: Vec<String> = Vec::new();
    let mut port = None;
    loop {
        let line = read
            .recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("it did not serve: {log:#?}"));
        if let Some((_, rest)) = line.split_once("listening on ") {
            let address = rest.split_whitespace().next().unwrap();
            port = address.rsplit_once(':').and_then(|(_, port)| port.parse().ok());
        }
        let serving = line.contains("serving OpenAI's API");
        log.push(line);
        if serving {
            let port = port.unwrap_or_else(|| panic!("no address in its log: {log:#?}"));
            return (child, port, log, read);
        }
    }
}

/// `body` posted to `path` with the key, over `stream`.
fn post(mut stream: impl Read + Write, path: &str, body: &Json) -> (u16, Json) {
    let body = body.to_string();
    write!(
        stream,
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nAuthorization: Bearer {KEY}\r\n\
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

fn connect(port: u16) -> TcpStream {
    connect_to(std::net::IpAddr::from([127, 0, 0, 1]), port)
}

fn connect_to(address: std::net::IpAddr, port: u16) -> TcpStream {
    let stream = TcpStream::connect((address, port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    stream
}

/// A self-signed certificate of `localhost`, written as PEM in `dir`: the files, and the certificate to trust.
fn certificate(dir: &Path) -> (PathBuf, PathBuf, rustls::pki_types::CertificateDer<'static>) {
    use base64::Engine as _;
    let key = rcgen::KeyPair::generate().unwrap();
    let cert = rcgen::CertificateParams::new(vec!["localhost".to_string()])
        .unwrap()
        .self_signed(&key)
        .unwrap();
    let pem = |label: &str, der: &[u8]| {
        let text = base64::engine::general_purpose::STANDARD.encode(der);
        let lines: Vec<&str> = text
            .as_bytes()
            .chunks(64)
            .map(|line| std::str::from_utf8(line).unwrap())
            .collect();
        format!("-----BEGIN {label}-----\n{}\n-----END {label}-----\n", lines.join("\n"))
    };
    let (cert_path, key_path) = (dir.join("cert.pem"), dir.join("key.pem"));
    std::fs::write(&cert_path, pem("CERTIFICATE", cert.der())).unwrap();
    std::fs::write(&key_path, pem("PRIVATE KEY", &key.serialize_der())).unwrap();
    (cert_path, key_path, cert.der().clone())
}

#[test]
fn the_binary_serves_https_under_its_sandbox_and_reads_nothing_given_after() {
    let dir = Scratch::new("tls");
    let (cert, key, der) = certificate(&dir);
    let (child, port, mut lines, log) = start(
        &dir,
        "127.0.0.1:0",
        &[
            "--tls-cert".as_ref(),
            cert.as_os_str(),
            "--tls-key".as_ref(),
            key.as_os_str(),
        ],
    );
    let mut roots = rustls::RootCertStore::empty();
    roots.add(der).unwrap();
    let client = Arc::new(
        rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth(),
    );
    let tls = || {
        let name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
        rustls::StreamOwned::new(
            rustls::ClientConnection::new(Arc::clone(&client), name).unwrap(),
            connect(port),
        )
    };
    let (status, answer) = post(
        tls(),
        "/v1/chat/completions",
        &json!({"model": "chat", "messages": [{"role": "user", "content": "hi"}]}),
    );
    assert_eq!(status, 200, "{answer}\n{lines:#?}");
    assert_eq!(answer["choices"][0]["message"]["content"], "hello");
    // a model's files made after the helper was confined: Landlock gave it no rule for them, so they do not load
    let late = dir.join("late-model");
    std::fs::create_dir_all(&late).unwrap();
    std::fs::write(late.join("model.safetensors"), safetensors()).unwrap();
    let (status, answer) = post(tls(), "/v1/embeddings", &json!({"model": "late", "input": "abc"}));
    drop(child);
    lines.extend(log.try_iter());
    if landlock() {
        assert!(
            lines
                .iter()
                .any(|line| line.contains("held by Landlock to its directories")),
            "{lines:#?}"
        );
        assert!(
            lines.iter().any(|line| line.contains("no new socket (seccomp)")),
            "{lines:#?}"
        );
        assert_eq!(
            (status, answer["error"]["code"].clone()),
            (503, json!("model_not_available")),
            "{lines:#?}"
        );
        assert!(
            lines
                .iter()
                .any(|line| line.to_lowercase().contains("permission denied")),
            "the sandbox refused the late model's files: {lines:#?}"
        );
    } else {
        eprintln!("passed over the sandbox's checks: this kernel has no Landlock");
    }
}

#[test]
fn the_binary_serves_off_loopback_only_confined() {
    if !landlock() {
        eprintln!("passed over: this kernel has no Landlock, so the helper would not serve off loopback");
        return;
    }
    let Some(address) = own_address() else {
        eprintln!("passed over: this machine has no address but loopback");
        return;
    };
    let dir = Scratch::new("strict");
    // off loopback (on this machine's own address alone, with a key): it serves, since both Landlock and seccomp hold
    // it (it exits 3 when one does not: the library's test of that decision)
    let listen = std::net::SocketAddr::new(address, 0).to_string();
    let (child, port, lines, _log) = start(&dir, &listen, &[]);
    let (status, answer) = post(connect_to(address, port), "/v1/models", &json!({}));
    drop(child);
    assert!(lines.iter().any(|line| line.contains("held by Landlock")), "{lines:#?}");
    assert_eq!(status, 405, "{answer}");
}

/// A stop signal is handled, not left to its default, which the first process of a container does not have.
#[cfg(unix)]
#[test]
fn the_binary_ends_by_itself_when_told_to_stop() {
    let dir = Scratch::new("stop");
    let (mut child, port, _lines, _log) = start(&dir, "127.0.0.1:0", &[]);
    assert_eq!(post(connect(port), "/v1/models", &json!({})).0, 405);
    let told = Command::new("kill").arg(child.0.id().to_string()).status().unwrap();
    assert!(told.success());
    let until = std::time::Instant::now() + Duration::from_secs(5);
    let ended = loop {
        if let Some(ended) = child.0.try_wait().unwrap() {
            break ended;
        }
        assert!(std::time::Instant::now() < until, "it did not end");
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(ended.code(), Some(0), "{ended:?}");
}

#[test]
fn the_binary_will_not_serve_off_loopback_without_keys() {
    let dir = Scratch::new("open");
    let output = helper()
        .args(["serve", "--listen", "0.0.0.0:0", "--config"])
        .arg(settings(&dir))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--keys is required"));
}

/// A standalone helper (plans/archive/Candle-Vulkan.md §6, RH3) serves from its TOML settings alone, its listener and keys
/// read from there: a catalog of its own beside the framework's, with a script directory of its own, under its
/// sandbox.
#[test]
fn the_binary_serves_from_standalone_settings() {
    let dir = Scratch::new("standalone");
    let weights = safetensors();
    std::fs::create_dir_all(dir.join("models/tiny")).unwrap();
    std::fs::write(dir.join("models/tiny/model.safetensors"), &weights).unwrap();
    std::fs::create_dir_all(dir.join("scripts")).unwrap();
    std::fs::write(dir.join("scripts/tiny.js"), EMBED).unwrap();
    let sha256: String = {
        use sha2::Digest;
        sha2::Sha256::digest(&weights)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    };
    let catalog = json!({"format": 1, "models": [{
        "id": "tiny", "mode": "embed", "script": "component://framework/ml/tiny.js",
        "files": [{"path": "model.safetensors", "url": "https://models.example/tiny", "sha256": sha256,
            "size": weights.len()}],
        "licence": {"code": "MIT", "weights": "MIT"}, "attribution": "Test", "embedding": {"dims": 4},
    }]});
    std::fs::write(dir.join("catalog.json"), catalog.to_string()).unwrap();
    std::fs::write(dir.join("keys"), format!("{KEY}\n")).unwrap();
    let settings = dir.join("helper.toml");
    std::fs::write(
        &settings,
        "listen = \"127.0.0.1:0\"\nkeys = \"keys\"\ncatalogs = [\"catalog.json\"]\nscripts = \"scripts\"\n\
         device = \"cpu\"\n\n[[model]]\nid = \"tiny\"\n",
    )
    .unwrap();
    let mut command = helper();
    command.arg("serve").arg("--config").arg(&settings);
    let (child, port, mut lines, log) = run(command);
    let (status, answer) = post(
        connect(port),
        "/v1/embeddings",
        &json!({"model": "tiny", "input": "abc"}),
    );
    drop(child);
    lines.extend(log.try_iter());
    assert_eq!(status, 200, "{answer}\n{lines:#?}");
    assert_eq!(answer["data"][0]["embedding"], json!([1.0, 0.0, 0.0, 0.0]));
    if landlock() {
        assert!(
            lines
                .iter()
                .any(|line| line.contains("held by Landlock to its directories")),
            "{lines:#?}"
        );
    }
}

/// With nothing but a models location, it writes out the scripts it carries to the user's cache (the models
/// location's `.scripts` when there is no cache to write) and serves nothing it has not downloaded; `list` shows the
/// framework's catalog, and `pull` refuses a model no catalog has, before any network.
#[test]
fn the_binary_writes_out_its_scripts_lists_its_catalog_and_pulls_only_catalog_models() {
    let dir = Scratch::new("carried");
    let models = dir.join("models");
    let blocked = dir.join("not-a-directory");
    std::fs::write(&blocked, "").unwrap();
    // the user's cache is in the home on macOS, whatever XDG_CACHE_HOME says
    let home = dir.join("home");
    let cache = if cfg!(target_os = "macos") {
        home.join("Library/Caches")
    } else {
        dir.join("cache")
    };
    // a cache of the test's own, then one that cannot be made
    for (cache_home, home, place) in [
        (dir.join("cache"), home, cache.join("moqui-ml-helper")),
        (blocked.clone(), blocked, models.join(".scripts")),
    ] {
        let output = helper()
            .env("XDG_CACHE_HOME", &cache_home)
            .env("HOME", &home)
            .args(["serve", "--listen", "127.0.0.1:0", "--models"])
            .arg(&models)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{said}");
        assert!(said.contains("no model to offer"), "{said}");
        let written: Vec<PathBuf> = std::fs::read_dir(&place)
            .unwrap_or_else(|error| panic!("{}: {error}\n{said}", place.display()))
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.is_dir())
            .collect();
        assert_eq!(written.len(), 1, "{written:?}");
        assert!(written[0].with_extension("lock").is_file(), "its lock beside it");
        for file in ["catalog.json", "chat.js", "qwen3_embed.js", "lib/transformer.js"] {
            assert!(written[0].join(file).is_file(), "{file}");
        }
    }

    let output = helper().args(["list", "--models"]).arg(&models).output().unwrap();
    let listed = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(0));
    assert!(
        listed
            .lines()
            .any(|line| line.starts_with("qwen3-embedding-0.6b") && line.ends_with("missing")),
        "{listed}"
    );

    let output = helper()
        .args(["pull", "nothing-such", "--models"])
        .arg(&models)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("in no catalog"));
    assert_eq!(helper().arg("pull").output().unwrap().status.code(), Some(2));
}

/// The manager has separate credentials, owns the helper across a restart, and can
/// load the same tiny catalog model in place and from a verified managed copy.
#[cfg(target_os = "linux")]
#[test]
fn managed_pair_and_model_lifecycle() {
    use landlock::{Access, AccessNet, CompatLevel, Compatible, Ruleset, RulesetAttr, ABI};
    if Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessNet::from_all(ABI::V4))
        .and_then(|rules| rules.create())
        .is_err()
    {
        eprintln!("managed transfer requires Linux Landlock ABI 4");
        return;
    }
    let dir = Scratch::new("managed");
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mirror = format!("http://{}/pinned", server.local_addr().unwrap());
    let source = dir.join("source");
    std::fs::create_dir(&source).unwrap();
    let bytes = safetensors();
    std::fs::write(source.join("model.safetensors"), &bytes).unwrap();
    let entry = json!({"id":"tiny","mode":"embed","script":"component://framework/ml/tiny.js",
       "files":[{"path":"model.safetensors","url":"https://localhost/w","sha256":moqui_ml_helper::standalone::scripts::sha256_hex(&bytes),"size":bytes.len()}],
       "licence":{"code":"MIT","weights":"MIT"},"attribution":"Test","embedding":{"dims":4},"working_memory_mb":1});
    let tower = b"sample vision file";
    let chat = json!({"id":"picture","mode":"chat","script":"component://framework/ml/picture.js",
        "files":entry["files"],"licence":entry["licence"],"attribution":"Test","working_memory_mb":1,
        "vision":{"path":"mmproj.gguf","url":"https://localhost/tower",
        "sha256":moqui_ml_helper::standalone::scripts::sha256_hex(tower),"size":tower.len()}});
    std::fs::write(dir.join("picture.js"), CHAT).unwrap();
    std::fs::write(
        dir.join("catalog.json"),
        json!({"format":1,"models":[entry,chat]}).to_string(),
    )
    .unwrap();
    std::fs::write(dir.join("tiny.js"), EMBED).unwrap();
    std::fs::write(
        dir.join("helper.toml"),
        "catalogs=['catalog.json']\nmodel-roots=['source']\nscripts='.'\ndevice='cpu'\n",
    )
    .unwrap();
    const BOOT: &str = "initial-admin-secret";
    const ADMIN: &str = "manager-admin-secret";
    const INFER: &str = "manager-inference-secret";
    std::fs::write(dir.join("keys"), KEY).unwrap();
    std::fs::write(dir.join("bootstrap"), BOOT).unwrap();
    let command = || {
        let mut cmd = helper();
        cmd.current_dir(&*dir).args([
            "serve",
            "--listen",
            "127.0.0.1:0",
            "--config",
            "helper.toml",
            "--keys",
            "keys",
            "--admin-key",
            "bootstrap",
            "--copy-from",
            &mirror,
        ]);
        cmd
    };
    let request = |port, key: &str, path: &str, body: Json, status: u16| {
        let method = if body.is_null() { "GET" } else { "POST" };
        let body = if body.is_null() {
            String::new()
        } else {
            body.to_string()
        };
        let mut stream = connect(port);
        write!(stream,"{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nAuthorization: Bearer {key}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",body.len()).unwrap();
        let mut raw = String::new();
        let _ = stream.read_to_string(&mut raw);
        assert!(raw.starts_with(&format!("HTTP/1.1 {status} ")), "{path}: {raw}");
        for secret in [BOOT, KEY, ADMIN, INFER] {
            assert!(!raw.contains(secret));
        }
        serde_json::from_str::<Json>(raw.split_once("\r\n\r\n").unwrap().1).unwrap()
    };
    let (process, port, _, _log) = run(command());
    let status = "/moqui/v1/status";
    let pair = "/moqui/v1/pair";
    let offer = "/v1/models";
    assert_eq!(request(port, BOOT, status, Json::Null, 200)["paired"], false);
    request(port, KEY, status, Json::Null, 401);
    request(port, BOOT, "/moqui/v2/status", Json::Null, 404);
    request(port, BOOT, "/moqui/v1/remove", json!({"model":"tiny"}), 403);
    request(port, BOOT, pair, json!({"adminKey":ADMIN,"inferenceKey":ADMIN}), 400);
    let replace = json!({"adminKey":ADMIN,"inferenceKey":INFER});
    request(port, BOOT, pair, replace.clone(), 200);
    // If the manager missed the response it already holds both replacement keys.
    request(port, BOOT, status, Json::Null, 401);
    request(port, KEY, offer, Json::Null, 401);
    request(port, ADMIN, offer, Json::Null, 401);
    request(port, INFER, status, Json::Null, 401);
    request(port, ADMIN, pair, replace, 400);
    assert_eq!(request(port, INFER, offer, Json::Null, 200)["data"], json!([]));
    let configure = "/moqui/v1/configure";
    request(
        port,
        ADMIN,
        configure,
        json!({"model":"tiny","filesLocation":dir.join("models")}),
        400,
    );
    request(
        port,
        ADMIN,
        configure,
        json!({"model":"tiny","filesLocation":source,"device":"cpu"}),
        200,
    );
    drop(process);
    let (_process, port, _, _log) = run(command());
    request(port, BOOT, status, Json::Null, 401);
    assert_eq!(request(port, ADMIN, status, Json::Null, 200)["models"][0]["id"], "tiny");
    let change = |name: &str| request(port, ADMIN, &format!("/moqui/v1/{name}"), json!({"model":"tiny"}), 200);
    assert!(change("place")["fit"].is_string());
    change("check");
    change("load");
    assert_eq!(request(port, ADMIN, status, Json::Null, 200)["loaded"][0]["id"], "tiny");
    assert_eq!(change("unload")["unloaded"], 1);
    assert_eq!(change("remove")["detached"], true);
    request(
        port,
        ADMIN,
        "/moqui/v1/copy",
        json!({"model":"tiny","source":source}),
        200,
    );
    let file = dir.join("models/tiny/model.safetensors");
    assert_eq!(std::fs::read(&file).unwrap(), bytes);
    change("pull"); // A verified copy is not fetched a second time.
    change("load");
    let out = request(
        port,
        INFER,
        "/v1/embeddings",
        json!({"model":"tiny","input":"one"}),
        200,
    );
    assert_eq!(out["data"][0]["embedding"][0], 1.0);
    change("remove");
    assert!(!file.exists());
    assert_eq!(std::fs::read(source.join("model.safetensors")).unwrap(), bytes);
    assert!(!std::fs::metadata(source.join("model.safetensors"))
        .unwrap()
        .permissions()
        .readonly());
    // An exact mirror grant permits both the base files and the requested projector,
    // but does not expose the rest of the same host. The worker never forwards either key.
    request(
        port,
        ADMIN,
        "/moqui/v1/copy",
        json!({"model":"picture","source":format!("{mirror}/other")}),
        400,
    );
    let sender = std::thread::spawn(move || {
        server.set_nonblocking(true).unwrap();
        let started = std::time::Instant::now();
        for (name, content) in [
            ("model.safetensors", bytes.as_slice()),
            ("mmproj.gguf", tower.as_slice()),
        ] {
            let mut client = loop {
                match server.accept() {
                    Ok((stream, _)) => break stream,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(started.elapsed() < Duration::from_secs(5), "no request for {name}");
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    Err(e) => panic!("mirror: {e}"),
                }
            };
            client.set_nonblocking(false).unwrap();
            client.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            let mut headers = BufReader::new(&mut client).lines();
            assert_eq!(headers.next().unwrap().unwrap(), format!("GET /pinned/{name} HTTP/1.1"));
            for header in headers.map_while(Result::ok).take_while(|line| !line.is_empty()) {
                assert!(!header.to_ascii_lowercase().starts_with("authorization:"));
            }
            write!(
                client,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                content.len()
            )
            .unwrap();
            client.write_all(content).unwrap();
        }
    });
    let answer = request(
        port,
        ADMIN,
        "/moqui/v1/copy",
        json!({"model":"picture","source":mirror,"vision":true}),
        200,
    );
    assert_eq!(answer["offered"], true);
    sender.join().unwrap();
    assert_eq!(std::fs::read(dir.join("models/picture/mmproj.gguf")).unwrap(), tower);
    request(port, ADMIN, "/moqui/v1/log", Json::Null, 200);
}
