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

//! The engine in its helper, the helper's loop run in this process ([`in_process`]): a call through it, the idle exit
//! and the start again, a refused hello and a helper not installed, and where weights are held on a helper's devices.
//! The helper's binary, its restart after a kill, its streams and cancels are the integration test's
//! (tests/ml_helper.rs).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use moqui_helper::process::{HelperChild, HelperProcess, Spawn};
use moqui_ml::session::EngineHooks;
use moqui_ml_meta::hardware::Memory;
use moqui_ml_proto::message::{write_message, Body, DeviceInfo, Envelope, Hello, Status};
use moqui_ml_proto::types::{EmbedKind, TensorEngine};
use serde_json::json;

use super::in_process::{in_process, in_process_of};
use super::*;

const EMBED: &str = r"
;({
  load() { return {}; },
  embed(model, texts) { return texts.map((t) => new Float32Array([t.length, 1])); },
})
";

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("moqui-llm-remote-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("models/tiny")).unwrap();
        std::fs::write(dir.join("models/tiny/config.json"), "{}").unwrap();
        std::fs::write(dir.join("tiny.js"), EMBED).unwrap();
        Scratch(dir.canonicalize().unwrap())
    }

    fn config(&self) -> EngineConfig {
        EngineConfig {
            models_location: self.0.join("models"),
            device: DeviceKind::Cpu,
            idle_unload_minutes: 0,
            ..EngineConfig::default()
        }
    }

    fn conf(&self, helper: &str, idle_exit: Option<Duration>) -> HelperConf {
        HelperConf {
            helper: helper.to_string(),
            idle_exit,
            lib_roots: Vec::new(),
            script_roots: vec![self.0.clone()],
            spill: self.0.join("spill"),
            files_locations: Vec::new(),
            runtime: self.0.join("runtime"),
        }
    }

    fn spec(&self) -> ModelSpec {
        ModelSpec {
            id: "tiny".to_string(),
            mode: Mode::Embed,
            script: self.0.join("tiny.js"),
            script_sha256: None,
            settings: json!({}),
            dir: self.0.join("models/tiny"),
            files: vec!["config.json".to_string()],
            file_sha256: Vec::new(),
            file_loads: Vec::new(),
            need: Need::default(),
            dtype: None,
            device: None,
            engine: None,
            lib_roots: Vec::new(),
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn embed(engine: &RemoteEngine, spec: &ModelSpec) -> Vec<Vec<f32>> {
    let session = engine
        .open_bounded(spec, "user-1", json!({}), OpenBounds::default())
        .expect("a session");
    let request = Request::Embed {
        texts: vec!["abc".to_string()],
        kind: EmbedKind::Document,
    };
    match session.call(request).expect("an answer") {
        Response::Embeddings { vectors } => vectors,
        other => panic!("embeddings, not {other:?}"),
    }
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < until, "{what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn an_idle_helper_is_stopped_and_started_again_at_the_next_need() {
    let scratch = Scratch::new("idle");
    let engine = RemoteEngine::with_spawn(
        scratch.config(),
        scratch.conf("auto", Some(Duration::from_millis(300))),
        in_process(EngineHooks::default()),
    );
    assert!(!engine.helper().1, "not started at boot");
    assert_eq!(embed(&engine, &scratch.spec()), vec![vec![3.0, 1.0]]);
    assert!(engine.helper().1, "started at the first open");
    assert_eq!(engine.loaded().len(), 1, "its status: the model loaded");
    // with no session or call, it is stopped after its idle time
    until("stopped idle", || !engine.helper().1 && engine.spawns() == 0);
    assert!(engine.loaded().is_empty());
    // and started again at the next need
    assert_eq!(embed(&engine, &scratch.spec()), vec![vec![3.0, 1.0]]);
    assert_eq!(engine.spawns(), 1);
    engine.shutdown();
    let refused = engine.open_bounded(&scratch.spec(), "user-1", json!({}), OpenBounds::default());
    assert!(matches!(
        refused,
        Err(SessionError {
            kind: ErrorKind::Closed(_),
            ..
        })
    ));
}

/// A change of the catalog models' own files locations stops the helper that runs (its sandbox is fixed at its
/// configure), and the next open starts one configured with them; the same locations again change nothing.
#[test]
fn a_changed_files_location_starts_the_helper_again_configured_with_it() {
    let scratch = Scratch::new("files");
    let engine = RemoteEngine::with_spawn(
        scratch.config(),
        scratch.conf("auto", None),
        in_process(EngineHooks::default()),
    );
    assert_eq!(embed(&engine, &scratch.spec()), vec![vec![3.0, 1.0]]);
    let configured = |engine: &RemoteEngine| {
        lock(&engine.inner.run)
            .as_ref()
            .map(|run| run.wire.configure().files_locations.clone())
    };
    assert_eq!(configured(&engine), Some(Vec::new()));
    let own = scratch.0.join("disk");
    std::fs::create_dir_all(&own).unwrap();
    crate::local::models::allow_test_root(&scratch.0);
    assert!(engine.set_files_locations(vec![own.clone()]).changed());
    assert!(!engine.helper().1 && configured(&engine).is_none(), "stopped");
    assert_eq!(embed(&engine, &scratch.spec()), vec![vec![3.0, 1.0]]);
    assert_eq!(configured(&engine), Some(vec![own.clone()]), "started again with it");
    assert!(
        !engine.set_files_locations(vec![own.clone()]).changed(),
        "the same again"
    );
    assert!(engine.helper().1, "and the helper runs on");
    // checked again as a helper starts: one refused now is left out, said in the log
    assert!(engine
        .set_files_locations(vec![own.clone(), PathBuf::from("/etc")])
        .changed());
    assert_eq!(embed(&engine, &scratch.spec()), vec![vec![3.0, 1.0]]);
    assert_eq!(configured(&engine), Some(vec![own.clone()]), "/etc left out");
    // a model in one left out (not there as the helper started) is refused saying so, not left to the sandbox; once
    // it is there, the helper starts again with it
    let late = scratch.0.join("late");
    assert!(engine.set_files_locations(vec![own.clone(), late.clone()]).changed());
    assert_eq!(embed(&engine, &scratch.spec()), vec![vec![3.0, 1.0]]);
    assert_eq!(configured(&engine), Some(vec![own.clone()]), "not there yet");
    let mut in_late = scratch.spec();
    in_late.dir = late.join("tiny");
    let Err(refused) = engine.open_bounded(&in_late, "user-1", json!({}), OpenBounds::default()) else {
        panic!("refused");
    };
    assert!(
        matches!(&refused.kind, ErrorKind::Config(why) if why.contains("not given")),
        "{refused:?}"
    );
    std::fs::create_dir_all(late.join("tiny")).unwrap();
    std::fs::write(late.join("tiny/config.json"), "{}").unwrap();
    assert_eq!(embed(&engine, &in_late), vec![vec![3.0, 1.0]]);
    assert_eq!(configured(&engine), Some(vec![own.clone(), late.clone()]), "taken back");
    // left out again and back within the minute: not taken back again yet (a restart ends every session)
    assert!(engine.set_files_locations(vec![own.clone()]).changed());
    std::fs::rename(&late, scratch.0.join("away")).unwrap();
    assert!(engine.set_files_locations(vec![own.clone(), late.clone()]).changed());
    assert_eq!(embed(&engine, &scratch.spec()), vec![vec![3.0, 1.0]]);
    std::fs::rename(scratch.0.join("away"), &late).unwrap();
    let Err(damped) = engine.open_bounded(&in_late, "user-1", json!({}), OpenBounds::default()) else {
        panic!("damped");
    };
    assert!(
        matches!(&damped.kind, ErrorKind::Config(why) if why.contains("less than")),
        "{damped:?}"
    );
    engine.shutdown();
    // a helper of an older build ignores the files locations: a model in one is refused naming the stale build
    let older = Hello {
        protocol: (1, 2),
        ..Hello::new("0.0.1", TensorEngine::Candle)
    };
    let mut kept = scratch.spec();
    kept.dir = own.join("tiny");
    let why = stale_for_files(&older, std::slice::from_ref(&own), &kept).expect("refused");
    assert!(why.contains("older build") && why.contains("./moq build"), "{why}");
    assert_eq!(
        stale_for_files(&older, std::slice::from_ref(&own), &scratch.spec()),
        None,
        "in the store"
    );
    let current = Hello::new("0.0.1", TensorEngine::Candle);
    assert_eq!(stale_for_files(&current, std::slice::from_ref(&own), &kept), None);
}

/// A helper of this server's build says so; one of another build (a helper left from an older `./moq build`) is used,
/// since its protocol agrees, and its difference names both builds and how to rebuild it.
#[test]
fn a_helper_of_another_build_is_used_and_said_to_differ() {
    let scratch = Scratch::new("build");
    let engine = RemoteEngine::with_spawn(
        scratch.config(),
        scratch.conf("auto", None),
        in_process(EngineHooks::default()),
    );
    assert_eq!(embed(&engine, &scratch.spec()), vec![vec![3.0, 1.0]]);
    let hello = engine.hello().expect("its hello");
    assert_eq!(hello.revision.as_deref(), Some(moqui_ml_helper::REVISION));
    assert_eq!(engine.build_difference(), None, "the same build");
    engine.shutdown();

    let engine = RemoteEngine::with_spawn(
        scratch.config(),
        scratch.conf("auto", None),
        in_process_of(EngineHooks::default(), "0123456789abcdef-older"),
    );
    assert_eq!(
        embed(&engine, &scratch.spec()),
        vec![vec![3.0, 1.0]],
        "used all the same"
    );
    let difference = engine.build_difference().expect("another build");
    assert!(difference.contains("revision 0123456789abcdef-older"), "{difference}");
    assert!(
        difference.contains(&format!("revision {}", moqui_core::build_info::GIT_REVISION)),
        "{difference}"
    );
    assert!(
        difference.contains("./moq build"),
        "says how to rebuild it: {difference}"
    );
    engine.shutdown();

    // a hello from before the revision was in it is of an unknown one; another version differs however the revision is
    let mut old = Hello::new(link::SERVER_VERSION, TensorEngine::Candle);
    let difference = link::build_difference(&old, link::SERVER_VERSION, "abc").expect("unknown differs");
    assert!(difference.contains("revision unknown"), "{difference}");
    old.revision = Some("abc".to_string());
    assert_eq!(link::build_difference(&old, link::SERVER_VERSION, "abc"), None);
    old.version = "0.0.0-older".to_string();
    let difference = link::build_difference(&old, link::SERVER_VERSION, "abc").expect("another version");
    assert!(
        difference.contains("the helper 0.0.0-older (revision abc)"),
        "{difference}"
    );
}

/// A helper that says a hello of `protocol` and reads its input to its end.
struct OtherVersion;

struct Child(Arc<Mutex<Option<i32>>>);

impl HelperChild for Child {
    fn try_exit(&mut self) -> Option<Option<i32>> {
        self.0.lock().unwrap().map(Some)
    }

    fn kill(&mut self) {}
}

impl Spawn for OtherVersion {
    fn spawn(&self, _args: &[String]) -> std::io::Result<HelperProcess> {
        let (mut stdin_read, stdin_write) = std::io::pipe()?;
        let (out_read, mut out_write) = std::io::pipe()?;
        let exit = Arc::new(Mutex::new(None));
        let thread_exit = Arc::clone(&exit);
        std::thread::spawn(move || {
            let mut hello = Hello::new("99.0", TensorEngine::Candle);
            hello.protocol = (99, 99);
            hello.devices = vec![DeviceInfo {
                kind: DeviceKind::Cpu.into(),
                name: "cpu".to_string(),
                total_bytes: None,
                free_bytes: None,
                bf16: None,
                integrated: None,
                beats_cpu: None,
            }];
            hello.memory = Memory::default();
            let _ = write_message(&mut out_write, &Envelope::new(Body::Hello(hello)), None);
            let mut rest = Vec::new();
            let _ = std::io::Read::read_to_end(&mut stdin_read, &mut rest);
            *thread_exit.lock().unwrap() = Some(2);
        });
        Ok(HelperProcess {
            stdin: Box::new(stdin_write),
            stdout: Box::new(out_read),
            stderr: None,
            child: Box::new(Child(exit)),
        })
    }

    fn program(&self) -> String {
        "moqui-ml-helper (version 99)".to_string()
    }
}

#[test]
fn a_helper_of_another_version_is_refused_and_one_not_installed_is_said_so() {
    let scratch = Scratch::new("refused");
    let engine = RemoteEngine::with_spawn(scratch.config(), scratch.conf("auto", None), Arc::new(OtherVersion));
    let started = Instant::now();
    let refused = engine
        .open_bounded(&scratch.spec(), "user-1", json!({}), OpenBounds::default())
        .expect_err("refused");
    // a configuration error: not built in for the caller, not tried again
    let ErrorKind::Config(why) = &refused.kind else {
        panic!("a configuration error: {refused:?}");
    };
    assert!(why.contains("refused") && why.contains("99"), "{why}");
    assert!(started.elapsed() < Duration::from_secs(10));
    engine.shutdown();

    let missing = scratch.0.join("no-such-moqui-ml-helper");
    let engine = RemoteEngine::new(scratch.config(), scratch.conf(&missing.display().to_string(), None));
    let started = Instant::now();
    let refused = engine
        .open_bounded(&scratch.spec(), "user-1", json!({}), OpenBounds::default())
        .expect_err("not installed");
    assert!(refused.to_string().contains("was not found"), "{refused}");
    assert!(
        refused.to_string().contains("ml@helper"),
        "says how to set it: {refused}"
    );
    assert!(started.elapsed() < Duration::from_secs(5), "said at once");
    assert!(matches!(refused.kind, ErrorKind::Config(_)), "{refused:?}");
    // not started again with backoff for ever: no run is kept, and the next open answers at once without one
    assert_eq!(engine.spawns(), 0);
    std::thread::sleep(Duration::from_millis(1200));
    assert_eq!(engine.spawns(), 0, "no helper started again by itself");
    let again = Instant::now();
    let refused = engine
        .open_bounded(&scratch.spec(), "user-1", json!({}), OpenBounds::default())
        .expect_err("still not installed");
    assert!(refused.to_string().contains("was not found"), "{refused}");
    assert!(again.elapsed() < Duration::from_millis(200), "{:?}", again.elapsed());
    assert_eq!(engine.spawns(), 0, "not looked for again within the minute");
    // its fit is the engine's check with nothing loaded, and nothing is loaded
    assert_eq!(engine.fit("tiny", &Need::default()), Fit::Fits);
    assert!(engine.loaded().is_empty());
    engine.shutdown();
}

/// A helper that says a hello of `protocol` and then nothing, reading its input until it ends or it is killed (counted).
struct Silent {
    protocol: (u32, u32),
    kills: Arc<std::sync::atomic::AtomicUsize>,
}

struct SilentChild {
    exit: Arc<Mutex<Option<i32>>>,
    kills: Arc<std::sync::atomic::AtomicUsize>,
}

impl HelperChild for SilentChild {
    fn try_exit(&mut self) -> Option<Option<i32>> {
        self.exit.lock().unwrap().map(Some)
    }

    fn kill(&mut self) {
        self.kills.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.exit.lock().unwrap().get_or_insert(137);
    }
}

impl Spawn for Silent {
    fn spawn(&self, _args: &[String]) -> std::io::Result<HelperProcess> {
        let (mut stdin_read, stdin_write) = std::io::pipe()?;
        let (out_read, mut out_write) = std::io::pipe()?;
        let exit = Arc::new(Mutex::new(None));
        let thread_exit = Arc::clone(&exit);
        let protocol = self.protocol;
        std::thread::spawn(move || {
            let mut hello = Hello::new(link::SERVER_VERSION, TensorEngine::Candle);
            hello.protocol = protocol;
            let _ = write_message(&mut out_write, &Envelope::new(Body::Hello(hello)), None);
            let mut rest = Vec::new();
            let _ = std::io::Read::read_to_end(&mut stdin_read, &mut rest);
            drop(out_write);
            thread_exit.lock().unwrap().get_or_insert(0);
        });
        Ok(HelperProcess {
            stdin: Box::new(stdin_write),
            stdout: Box::new(out_read),
            stderr: None,
            child: Box::new(SilentChild {
                exit,
                kills: Arc::clone(&self.kills),
            }),
        })
    }

    fn program(&self) -> String {
        format!("moqui-ml-helper (silent, protocol {:?})", self.protocol)
    }
}

/// plans/Candle-Vulkan.md V6: a helper of protocol 4 that never says its ready status after the configure is not taken
/// as ready, and is killed when its wait is over; one of protocol 3, which says none, is ready at once.
#[test]
fn a_helper_that_never_says_it_is_ready_is_killed_and_one_before_version_4_is_not_waited_for() {
    let scratch = Scratch::new("ready-status");
    let kills = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let silent = Arc::new(Silent {
        protocol: moqui_ml_proto::PROTOCOL,
        kills: Arc::clone(&kills),
    });
    let engine = RemoteEngine::with_spawn_waiting(
        scratch.config(),
        scratch.conf("auto", None),
        silent,
        Duration::from_millis(400),
    );
    let bounds = OpenBounds {
        wait: Some(Duration::from_millis(1500)),
        ..OpenBounds::default()
    };
    let refused = engine.open_bounded(&scratch.spec(), "user-1", json!({}), bounds);
    assert!(refused.is_err(), "never ready: {refused:?}");
    assert!(engine.hello().is_none(), "not taken as ready");
    until("the silent helper is killed", || {
        kills.load(std::sync::atomic::Ordering::SeqCst) > 0
    });
    engine.shutdown();

    let older = Arc::new(Silent {
        protocol: (1, moqui_ml_proto::READY_STATUS - 1),
        kills: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
    });
    let engine = RemoteEngine::with_spawn_waiting(
        scratch.config(),
        scratch.conf("auto", None),
        older,
        Duration::from_secs(30),
    );
    let started = Instant::now();
    // it answers no open, but its handshake is done without a ready status: its hello is there long before the wait
    std::thread::scope(|scope| {
        scope.spawn(|| engine.open_bounded(&scratch.spec(), "user-1", json!({}), OpenBounds::default()));
        until("the version 3 helper is ready", || engine.hello().is_some());
        assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
        engine.shutdown();
    });
}

#[test]
fn asks_of_an_idle_helper_hold_its_stop_off_only_while_they_wait() {
    let scratch = Scratch::new("asks");
    let engine = RemoteEngine::with_spawn(
        scratch.config(),
        scratch.conf("auto", Some(Duration::from_millis(300))),
        in_process(EngineHooks::default()),
    );
    assert_eq!(embed(&engine, &scratch.spec()), vec![vec![3.0, 1.0]]);
    // a page asking the status and a fit every 50 ms does not keep it
    let started = Instant::now();
    while engine.helper().1 {
        assert!(started.elapsed() < Duration::from_secs(5), "stopped though asked");
        let _ = engine.fit("tiny", &Need::default());
        let _ = engine.status();
        std::thread::sleep(Duration::from_millis(50));
    }
    engine.shutdown();
}

#[test]
fn a_slow_choice_of_the_helper_holds_up_only_the_opens_that_wait_for_it() {
    let scratch = Scratch::new("choose");
    let missing = scratch.0.join("no-such-moqui-ml-helper").display().to_string();
    let chooser: Chooser = Arc::new(move |_, _| {
        // a GPU helper's probe: its driver starting
        std::thread::sleep(Duration::from_secs(2));
        Chosen {
            program: missing.clone(),
            hello: None,
        }
    });
    let engine = RemoteEngine::start(scratch.config(), scratch.conf("auto", None), None, chooser, HELLO_WAIT);
    let started = Instant::now();
    let bounds = OpenBounds {
        wait: Some(Duration::from_millis(200)),
        ..OpenBounds::default()
    };
    let waited = engine
        .open_bounded(&scratch.spec(), "user-1", json!({}), bounds)
        .expect_err("still being chosen");
    assert!(
        matches!(&waited.kind, ErrorKind::Closed(why) if why.contains("chosen")),
        "{waited:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(1),
        "within its wait: {:?}",
        started.elapsed()
    );
    // the rest of the engine does not wait for the probe
    let others = Instant::now();
    assert!(engine.hello().is_none());
    assert_eq!(engine.helper(), (None, false));
    assert!(engine.status().is_none());
    assert_eq!(engine.fit("tiny", &Need::default()), Fit::Fits);
    assert!(engine.helper_pid().is_none());
    // a give_up ends a wait sooner
    let give_up = || true;
    let given_up = engine.open_bounded(
        &scratch.spec(),
        "user-1",
        json!({}),
        OpenBounds {
            give_up: Some(&give_up),
            ..OpenBounds::default()
        },
    );
    assert!(given_up.is_err());
    engine.shutdown();
    assert!(others.elapsed() < Duration::from_millis(500), "{:?}", others.elapsed());
    let after = engine.open_bounded(&scratch.spec(), "user-1", json!({}), OpenBounds::default());
    assert!(
        matches!(&after, Err(SessionError { kind: ErrorKind::Closed(why), .. }) if why.contains("shut down")),
        "{after:?}"
    );
}

#[test]
fn a_helpers_devices_say_where_weights_are_held() {
    let hello = |engine: TensorEngine, built: &[&str], kind: DeviceKind| {
        let mut hello = Hello::new("1", engine);
        hello.built_with = built.iter().map(|name| (*name).to_string()).collect();
        for kind in [DeviceKind::Cpu, kind] {
            hello.devices.push(DeviceInfo {
                kind: kind.into(),
                name: kind.name(),
                total_bytes: None,
                free_bytes: None,
                bf16: None,
                integrated: None,
                beats_cpu: None,
            });
        }
        hello
    };
    let cuda = hello(TensorEngine::Candle, &["cpu", "cuda"], DeviceKind::Cuda(0));
    let vulkan = hello(
        TensorEngine::Burn,
        &["cpu", "burn", "burn-vulkan"],
        DeviceKind::Vulkan(0),
    );
    let config = |engine, per_device| EngineConfig {
        engine,
        per_device,
        ..EngineConfig::default()
    };
    let (candle, burn) = (config(TensorEngine::Candle, false), config(TensorEngine::Burn, false));
    let auto = config(TensorEngine::Candle, true);
    // no GPU, or none said yet: the engine's CPU (candle's quantizes)
    assert_eq!(held_on(&candle, None, DeviceKind::Auto, None), HeldOn::CandleCpu);
    assert_eq!(held_on(&burn, None, DeviceKind::Auto, None), HeldOn::Cpu);
    assert_eq!(held_on(&candle, None, DeviceKind::Auto, Some(&cuda)), HeldOn::Gpu);
    assert_eq!(held_on(&candle, None, DeviceKind::Cpu, Some(&cuda)), HeldOn::CandleCpu);
    assert_eq!(held_on(&candle, None, DeviceKind::Cuda(0), Some(&cuda)), HeldOn::Gpu);
    assert_eq!(
        held_on(&candle, None, DeviceKind::Cuda(1), Some(&cuda)),
        HeldOn::CandleCpu
    );
    // Vulkan is Burn's: ml@engine candle on a Vulkan helper runs on its CPU; burn on its GPU, its CPU being Flex
    assert_eq!(
        held_on(&candle, None, DeviceKind::Auto, Some(&vulkan)),
        HeldOn::CandleCpu
    );
    assert_eq!(held_on(&burn, None, DeviceKind::Auto, Some(&vulkan)), HeldOn::Gpu);
    assert_eq!(held_on(&burn, None, DeviceKind::Cpu, Some(&vulkan)), HeldOn::Cpu);
    // ...and named, its Vulkan GPU is not candle's to run (the helper refuses the open): the CPU's plan
    assert_eq!(
        held_on(&candle, None, DeviceKind::Vulkan(0), Some(&vulkan)),
        HeldOn::CandleCpu
    );
    // a helper with candle's Vulkan (the default helper, plans/Candle-Vulkan.md V6) runs it for ml@engine candle or
    // auto, named or for device auto
    let candle_vulkan = hello(TensorEngine::Candle, &["cpu", "vulkan"], DeviceKind::Vulkan(0));
    assert_eq!(
        held_on(&candle, None, DeviceKind::Vulkan(0), Some(&candle_vulkan)),
        HeldOn::Gpu
    );
    for config in [&candle, &auto] {
        assert_eq!(
            held_on(config, None, DeviceKind::Auto, Some(&candle_vulkan)),
            HeldOn::Gpu
        );
    }
    // ml@engine auto (plans/archive/ML-Helper.md H7): the Vulkan GPU on Burn, the CPU on candle's, which quantizes; a
    // row's burn-cpu on Flex
    assert_eq!(held_on(&auto, None, DeviceKind::Auto, Some(&vulkan)), HeldOn::Gpu);
    assert_eq!(held_on(&auto, None, DeviceKind::Vulkan(0), Some(&vulkan)), HeldOn::Gpu);
    assert_eq!(held_on(&auto, None, DeviceKind::Cpu, Some(&vulkan)), HeldOn::CandleCpu);
    assert_eq!(
        held_on(&auto, Some(TensorEngine::Burn), DeviceKind::Cpu, Some(&vulkan)),
        HeldOn::Cpu
    );
    assert_eq!(
        engine_on(&auto, None, DeviceKind::Vulkan(0), Some(&vulkan)),
        TensorEngine::Burn
    );
    assert_eq!(
        engine_on(&auto, None, DeviceKind::Cuda(0), Some(&cuda)),
        TensorEngine::Candle
    );
    assert_eq!(
        gpu_of(&vulkan, &auto, None, DeviceKind::Auto).map(|gpu| gpu.kind.name()),
        Some("vulkan:0".to_string())
    );
    assert!(gpu_of(&vulkan, &candle, None, DeviceKind::Auto).is_none());
    // a helper from before H7 (protocol version 1) runs every session on the configure's engine (candle for auto): its
    // Vulkan GPU is not one a session opens, and its sessions' weights are candle's CPU's
    let older = Hello {
        protocol: (1, 1),
        ..vulkan.clone()
    };
    assert!(per_device(&auto, Some(&vulkan)) && !per_device(&auto, Some(&older)));
    assert!(per_device(&auto, None), "before a hello, as the conf says");
    assert_eq!(
        engine_on(&auto, None, DeviceKind::Vulkan(0), Some(&older)),
        TensorEngine::Candle
    );
    assert!(gpu_of(&older, &auto, None, DeviceKind::Auto).is_none());
    assert_eq!(held_on(&auto, None, DeviceKind::Auto, Some(&older)), HeldOn::CandleCpu);
    // device auto passes over an integrated GPU, as the helper's own auto does; named, it is taken
    let mut integrated = vulkan.clone();
    for device in &mut integrated.devices {
        if device.kind.known() == Some(DeviceKind::Vulkan(0)) {
            device.integrated = Some(true);
        }
    }
    assert!(gpu_of(&integrated, &auto, None, DeviceKind::Auto).is_none());
    assert!(gpu_of(&integrated, &burn, None, DeviceKind::Auto).is_none());
    assert_eq!(
        held_on(&auto, None, DeviceKind::Auto, Some(&integrated)),
        HeldOn::CandleCpu
    );
    assert_eq!(
        gpu_of(&integrated, &auto, None, DeviceKind::Vulkan(0)).map(|gpu| gpu.kind.name()),
        Some("vulkan:0".to_string())
    );
    // candle's integrated GPU: auto takes it only when its ready status says it won its probe against the CPU (VK4)
    let mut igpu = candle_vulkan.clone();
    for device in &mut igpu.devices {
        if device.kind.known() == Some(DeviceKind::Vulkan(0)) {
            device.integrated = Some(true);
        }
    }
    assert!(gpu_of(&igpu, &auto, None, DeviceKind::Auto).is_none(), "not weighed");
    let status = |beats_cpu| Status {
        devices: igpu
            .devices
            .iter()
            .cloned()
            .map(|mut device| {
                if device.integrated == Some(true) {
                    device.beats_cpu = Some(beats_cpu);
                }
                device
            })
            .collect(),
        ..Status::default()
    };
    let mut lost = igpu.clone();
    super::link::take_weighed(&mut lost, &status(false));
    assert!(gpu_of(&lost, &auto, None, DeviceKind::Auto).is_none(), "lost: the CPU");
    assert_eq!(held_on(&auto, None, DeviceKind::Auto, Some(&lost)), HeldOn::CandleCpu);
    let mut won = igpu.clone();
    super::link::take_weighed(&mut won, &status(true));
    assert_eq!(
        gpu_of(&won, &auto, None, DeviceKind::Auto).map(|gpu| gpu.kind.name()),
        Some("vulkan:0".to_string())
    );
    // auto's order: a CUDA GPU before a Vulkan one (the hello lists CUDA's first), a discrete Vulkan GPU before an
    // integrated one that won
    let mut both = hello(TensorEngine::Candle, &["cpu", "cuda", "vulkan"], DeviceKind::Cuda(0));
    both.devices.extend(won.devices.iter().skip(1).cloned());
    assert_eq!(
        gpu_of(&both, &auto, None, DeviceKind::Auto).map(|gpu| gpu.kind.name()),
        Some("cuda:0".to_string())
    );
    // listed as the helper numbers them, discrete GPUs first: the integrated one that won is vulkan:1
    let mut discrete = won.clone();
    discrete.devices[1].kind = DeviceKind::Vulkan(1).into();
    let mut card = candle_vulkan.devices[1].clone();
    card.integrated = Some(false);
    discrete.devices.insert(1, card);
    assert_eq!(
        gpu_of(&discrete, &auto, None, DeviceKind::Auto).map(|gpu| gpu.kind.name()),
        Some("vulkan:0".to_string())
    );
    // a fit with nothing loaded: past the memory, most of what is free, or within it
    let config = EngineConfig::default();
    let memory = Memory {
        total_bytes: Some(1000),
        available_bytes: Some(500),
    };
    let need = |weights_bytes| Need {
        weights_bytes,
        working_bytes: 0,
        exact: true,
    };
    assert_eq!(fit_unloaded(&config, &need(2000), memory), Fit::TooLarge);
    assert_eq!(fit_unloaded(&config, &need(450), memory), Fit::Tight);
    assert_eq!(fit_unloaded(&config, &need(100), memory), Fit::Fits);
}

/// `moqui models` reads an integrated GPU's probe from the record the helper keeps, for the helper's revision, so it
/// takes the device the helper's auto does (plans/Candle-Vulkan.md VK4).
#[test]
fn a_reader_takes_the_probe_from_the_record_for_the_helpers_revision() {
    use moqui_ml_meta::device_probe::{verdict, ProbeKey, PROBE_VERSION};
    let scratch = Scratch::new("record");
    let kernels = scratch.0.join("models/.kernels");
    let mut hello = Hello::new(link::SERVER_VERSION, TensorEngine::Candle);
    hello.revision = Some("rev-a".to_string());
    hello.built_with = vec!["cpu".to_string(), "vulkan".to_string()];
    hello.devices = vec![DeviceInfo {
        kind: DeviceKind::Vulkan(0).into(),
        name: "AMD Radeon Graphics (RADV RAPHAEL_MENDOCINO)".to_string(),
        total_bytes: None,
        free_bytes: None,
        bf16: None,
        integrated: Some(true),
        beats_cpu: None,
    }];
    let key = |revision: &str| ProbeKey {
        gpu: "AMD Radeon Graphics (RADV RAPHAEL_MENDOCINO)".to_string(),
        vendor_id: 0x1002,
        device_id: 0,
        driver: "radv".to_string(),
        cpu: "cpu".to_string(),
        threads: 12,
        revision: revision.to_string(),
        probe: PROBE_VERSION,
    };
    let mut none = hello.clone();
    take_recorded_probes(&mut none, &kernels);
    assert_eq!(none.devices[0].beats_cpu, None, "no record");
    verdict(&kernels, &key("rev-b"), || {
        Ok((Duration::from_millis(1), Duration::from_millis(10)))
    });
    let mut other = hello.clone();
    take_recorded_probes(&mut other, &kernels);
    assert_eq!(other.devices[0].beats_cpu, None, "another build's probe");
    verdict(&kernels, &key("rev-a"), || {
        Ok((Duration::from_millis(10), Duration::from_millis(1)))
    });
    take_recorded_probes(&mut hello, &kernels);
    assert_eq!(hello.devices[0].beats_cpu, Some(false));
    let config = EngineConfig {
        per_device: true,
        ..EngineConfig::default()
    };
    assert!(
        gpu_of(&hello, &config, None, DeviceKind::Auto).is_none(),
        "lost: the CPU"
    );
    assert!(
        gpu_of(&other, &config, None, DeviceKind::Auto).is_none(),
        "not weighed: the CPU"
    );
    other.devices[0].beats_cpu = Some(true);
    assert!(
        gpu_of(&other, &config, None, DeviceKind::Auto).is_some(),
        "won: the GPU"
    );
}
