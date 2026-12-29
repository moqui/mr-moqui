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

//! A manager can restart on either side of the remote commit. Use real HTTP, the helper rows,
//! and the same persistent secret store a production registration reads.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::seal::{file, Keeper, Mode, SealConf};

use super::*;

const ID: &str = "test-worker";
const BOOTSTRAP: &str = "temporary-administration-key";

pub(super) struct Scratch(pub(super) PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) fn manager(f: &EntityFacade, dir: &Path) -> ExecutionContext {
    let keeper = Keeper::open(&file::path_in(dir), SealConf::with_purpose("dev")).unwrap();
    keeper.start(Mode::Unattended).unwrap();
    assert!(!keeper.is_ephemeral());
    let ctx = ExecutionContextFactory::test_context_with_conf("<moqui-conf/>");
    ctx.factory().set_entity(f.clone());
    ctx.factory().set_seal_keeper(Arc::new(keeper));
    ctx
}

fn receive(stream: &mut TcpStream, route: &str, key: &str) -> Json {
    stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert!(line.starts_with(route), "unexpected route");
    let mut length = 0;
    let mut authorized = false;
    loop {
        line.clear();
        assert!(reader.read_line(&mut line).unwrap() > 0);
        if line.trim().is_empty() {
            break;
        }
        let (name, value) = line.split_once(':').unwrap();
        if name.eq_ignore_ascii_case("content-length") {
            length = value.trim().parse().unwrap();
        }
        if name.eq_ignore_ascii_case("authorization") {
            authorized = value.trim() == format!("Bearer {key}");
        }
    }
    assert!(authorized, "the manager sent the wrong credential");
    if length == 0 {
        return Json::Null;
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    serde_json::from_slice(&body).unwrap()
}

fn send(stream: &mut TcpStream, status: &str, body: Json) {
    let body = body.to_string();
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
}

fn worker(listener: TcpListener) -> Json {
    listener.set_nonblocking(true).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    let accept = || loop {
        if let Ok((stream, _)) = listener.accept() {
            // on macOS it takes the listener's mode, and a read before the request is there would fail
            stream.set_nonblocking(false).unwrap();
            return stream;
        }
        assert!(Instant::now() < deadline, "the manager did not finish pairing");
        std::thread::sleep(Duration::from_millis(2));
    };
    let mut probe = accept();
    receive(&mut probe, "GET /moqui/v1/status ", BOOTSTRAP);
    send(&mut probe, "200 OK", json!({"paired":false,"version":1}));
    let mut first = accept();
    let pair = receive(&mut first, "POST /moqui/v1/pair ", BOOTSTRAP);
    let admin = pair["adminKey"].as_str().unwrap();
    let inference = pair["inferenceKey"].as_str().unwrap();
    assert!(admin != inference && admin != BOOTSTRAP && inference != BOOTSTRAP);
    send(&mut first, "503 Unavailable", json!({}));
    let mut retry = accept();
    assert!(
        pair == receive(&mut retry, "POST /moqui/v1/pair ", BOOTSTRAP),
        "a retry changed the reserved keys"
    );
    // The helper has now replaced its keys, but the reply was lost.
    drop(retry);
    let mut refresh = accept();
    receive(&mut refresh, "GET /moqui/v1/status ", admin);
    send(
        &mut refresh,
        "200 OK",
        json!({"paired":true,"version":1,"models":[{"id":"tiny-chat","mode":"chat","contextLength":8192,"agent":{"tier":"balanced","max_output":2048}}]}),
    );
    let mut catalog = accept();
    receive(&mut catalog, "GET /moqui/v1/models ", admin);
    send(&mut catalog, "200 OK", json!({"version":1,"models":[]}));
    pair
}

#[test]
fn pairing_survives_failures_before_and_after_key_replacement() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");
    let dir = std::env::temp_dir().join(format!("moqui-pair-{}-{}", std::process::id(), addr.port()));
    std::fs::create_dir(&dir).unwrap();
    let dir = Scratch(dir);
    let f = moqui_core::testing::open();
    let p = Params::from([
        ("baseUrl".to_string(), Value::string(format!("{base}/"))),
        ("adminPassword".to_string(), Value::string(BOOTSTRAP)),
    ]);
    let thread = std::thread::spawn(move || worker(listener));
    for attempt in 0..2 {
        let ctx = manager(&f, &dir.0);
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        let err = perform(&f, &p, ID, "pair").unwrap_err();
        if attempt == 0 {
            assert!(err.to_string().contains("503"), "{err}");
        }
        assert!(!err.to_string().contains(BOOTSTRAP));
        let pending = row(&f, ID).unwrap().unwrap();
        assert_eq!(text_of(&pending, "state").as_deref(), Some("pairing"));
        assert_eq!(text_of(&pending, "baseUrl").as_deref(), Some(base.as_str()));
        assert_eq!(flag_of(&pending, "isLocal"), Some(false));
        assert!(secrets::named(&key_name(ID, &base, "admin")).is_some());
        assert!(secrets::named(&key_name(ID, &base, "inference")).is_some());
    }
    let ctx = manager(&f, &dir.0);
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    perform(&f, &Params::new(), ID, "status").unwrap();
    let keys = thread.join().unwrap();
    let mut helper = row(&f, ID).unwrap().unwrap();
    assert_eq!(text_of(&helper, "state").as_deref(), Some("ready"));
    for purpose in ["admin", "inference"] {
        let saved = secrets::named(&key_name(ID, &base, purpose)).unwrap();
        assert!(keys[format!("{purpose}Key")].as_str() == Some(saved.as_str()));
        assert!(!text_of(&helper, "statusJson").unwrap().contains(saved.as_str()));
    }
    let model = f
        .find(MODEL)
        .unwrap()
        .eq("modelId", Value::string("mh-tiny-chat"))
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(crate::int_of(&model, "contextWindow"), Some(8192));
    assert_eq!(crate::int_of(&model, "maxOutput"), Some(2048));
    assert_eq!(text_of(&model, "tier").as_deref(), Some("balanced"));
    assert!(perform(&f, &p, ID, "pair")
        .unwrap_err()
        .to_string()
        .contains("registered"));
    helper.set("baseUrl", Value::string("https://other.example"));
    let err = update(&f, &mut helper, "status", &Json::Null).unwrap_err();
    assert!(err.to_string().contains("Missing administration key"), "{err}");
}

/// Exercise the complete sealed registration, registry, pool and provider with local, read-only GGUFs.
/// Supply absolute MOQUI_ML_HELPER and MOQUI_ML_QWEN4_DIR paths. The helper only listens on loopback.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires an external managed helper and the Qwen4 35B GSQ-RCO IQ3_S model and engram files"]
fn real_qwen4_pool() {
    use crate::conf::{LlmConf, ReasoningLevel};
    use crate::provider::{call, CallOptions, Message, ModelRequest};
    use crate::registry::Registry;
    use crate::usage::CallSource;
    use std::os::unix::fs::DirBuilderExt;
    use std::process::{Child, Command, Stdio};

    struct Server(Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let _turn = moqui_core::user::session::cookie_property_lock();
    moqui_core::outbound::clear_http_sender();
    let binary = std::env::var("MOQUI_ML_HELPER").expect("set MOQUI_ML_HELPER");
    let source = std::env::var("MOQUI_ML_QWEN4_DIR").expect("set MOQUI_ML_QWEN4_DIR");
    let source = std::fs::canonicalize(source).unwrap();
    let model = "qwen4-35b-a3b-gsq-rco-iq3_s";
    let dir = std::env::temp_dir().join(format!("moqui-real-pool-{}", std::process::id()));
    std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    let dir = Scratch(dir);
    let bootstrap = secrets::random_password().unwrap();
    std::fs::write(dir.0.join("keys"), secrets::random_password().unwrap().as_bytes()).unwrap();
    std::fs::write(dir.0.join("bootstrap"), bootstrap.as_bytes()).unwrap();
    let location = serde_json::to_string(&source).unwrap();
    let config = format!(
        "device='cpu'\nthreads=4\nmap-weights=true\nmodel-roots=[{location}]\n[[model]]\nid='{model}'\n\
         files-location={location}\ncontext-length=1024\nsettings={{kv_cache='auto',vision=false,mtp_drafts=0}}\n"
    );
    std::fs::write(dir.0.join("helper.toml"), config).unwrap();
    // Release builds omit info-level listener logs. Ask the OS for a free port and wait for the listener.
    let address = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let mut child = Server(
        Command::new(binary)
            .current_dir(&dir.0)
            .env("XDG_CACHE_HOME", dir.0.join("cache"))
            .env("VK_DRIVER_FILES", "/dev/null")
            .args([
                "serve",
                "--listen",
                &address.to_string(),
                "--config",
                "helper.toml",
                "--admin-key",
                "bootstrap",
                "--keys",
                "keys",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap(),
    );
    let start = Instant::now();
    while TcpStream::connect(address).is_err() {
        assert!(child.0.try_wait().unwrap().is_none() && start.elapsed() < Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(50));
    }
    let f = moqui_core::testing::open();
    let ctx = manager(&f, &dir.0);
    let _entered = ctx.enter();
    let _authz = ctx.disable_authz();
    let p = Params::from([
        ("baseUrl".to_string(), Value::string(format!("http://{address}"))),
        ("adminPassword".to_string(), Value::string(bootstrap.as_str())),
    ]);
    perform(&f, &p, ID, "pair").unwrap();
    let load = Params::from([("model".to_string(), Value::string(model))]);
    perform(&f, &load, ID, "load").unwrap();
    let registry = Registry::load(&LlmConf::from_conf_text("<moqui-conf/>").unwrap(), &f).unwrap();
    let target = registry.resolve_model(&model_id(model), ReasoningLevel::None).unwrap();
    assert_eq!(target.endpoint.members.len(), 1);
    let request = ModelRequest {
        history: vec![Message::user("Reply with just the city. The capital of France is")],
        reasoning: Some(ReasoningLevel::None),
        max_output: Some(16),
        ..ModelRequest::default()
    };
    let mut options = CallOptions::new(CallSource::Test);
    options.idle = Some(Duration::from_secs(120));
    options.max_attempts = 1;
    let reply = call(&target, &request, &mut options);
    eprintln!(
        "Qwen4 via {ID}, HTTP {:?}, {:?}, text {:?}",
        reply.http_status, reply.finish, reply.text
    );
    assert_eq!(reply.http_status, Some(200));
    assert!(!reply.text.trim().is_empty());
}
