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

use std::path::{Path, PathBuf};
use std::time::Duration;

use moqui_git::ci::driver::docker::Engine;
use moqui_lib::docker::fake::FakeEngine;

use super::{
    check_on, runs_dir, AgentRun, Ask, Command, Ended, Image, Limits, Made, Progress, Refused, Whose, NOT_ASKED,
};
use crate::container_run::tests::local;
use crate::container_run::tree::tests::Scratch;
use crate::container_run::tree::{fill, Checkout};
use crate::container_run::{NoRoom, LABEL_CONVERSATION, LABEL_RUN, LABEL_USER};

const LIMITS: Limits = Limits {
    memory_mb: 2048,
    cpus: 2.0,
    pids: 512,
    timeout_minutes: 10,
    disk_mb: 64,
    at_once: 2,
};

const IMAGE: &str = "localhost/moqui-agent:latest";

fn image(engine: &FakeEngine, browser: bool) -> Image {
    Image {
        engine: local(engine, Engine::Docker),
        name: IMAGE.into(),
        executable: Some(PathBuf::from("/srv/bin/moqui-1")),
        chromium: browser.then(|| "/opt/chromium/chrome".to_string()),
        rust: None,
    }
}

const ANN: Whose<'static> = Whose {
    user: "EX_ANN",
    conversation: "100017",
};

fn prepared(engine: &FakeEngine, browser: bool, runtime: &Path) -> AgentRun {
    let mut said = Vec::new();
    let run = AgentRun::prepare_on(
        image(engine, browser),
        &LIMITS,
        runtime,
        ANN,
        &|| false,
        &mut |progress| said.push(progress),
        &mut |tree| tree.put("a.txt", b"a").map(|()| Made::default()),
    )
    .unwrap_or_else(|why| panic!("{why:?}"));
    assert_eq!(said.last(), Some(&Progress::Copying));
    run
}

fn argv(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_string()).collect()
}

/// An agent's command runs with no network, on the tree alone, with the server's executable read only, the limits, its
/// labels, and no capability; its output and exit code come back, and its container and its tree are gone after.
#[test]
fn a_command_runs_with_no_network_on_its_tree_alone() {
    let scratch = Scratch::new("agent-run");
    let engine = FakeEngine::docker();
    engine.every_run_ends(1, "one\n2 features: 1 passed, 1 failed\n");
    let run = prepared(&engine, false, &scratch.0);
    let tree = run.tree().dir.clone();
    assert_eq!(std::fs::read_to_string(tree.join("a.txt")).unwrap(), "a");
    let words = argv(&["moqui", "test", "it's", "--spec", "A;B"]);
    let env = [("CI".to_string(), "true".to_string())];
    let outcome = run
        .run(
            &Command {
                argv: &words,
                folder: "runtime/components/addon/shop",
                env: &env,
                ..Command::default()
            },
            &|| false,
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(outcome.ended, Ended::Exited(1));
    assert!(outcome.output.contains("1 failed"), "{}", outcome.output);
    assert!(engine.containers().is_empty(), "its container is removed");
    let made = engine.containers_ever().into_values().next().unwrap();
    let host = &made.body["HostConfig"];
    assert_eq!(host["NetworkMode"], "none");
    assert_eq!(host["Privileged"], false);
    assert_eq!(host["ReadonlyRootfs"], true);
    assert_eq!(host["CapDrop"], serde_json::json!(["ALL"]));
    assert!(host.get("CapAdd").is_none(), "{host}");
    assert_eq!(host["SecurityOpt"], serde_json::json!(["no-new-privileges"]));
    assert_eq!(host["Memory"], 2048_i64 * 1024 * 1024);
    assert_eq!(host["NanoCpus"], 2_000_000_000_i64);
    assert_eq!(host["PidsLimit"], 512);
    let mounts: Vec<(String, String, bool)> = host["Mounts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|mount| {
            (
                mount["Source"].as_str().unwrap().to_string(),
                mount["Target"].as_str().unwrap().to_string(),
                mount["ReadOnly"].as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        mounts,
        [
            (tree.display().to_string(), "/workspace".to_string(), false),
            ("/srv/bin/moqui-1".to_string(), "/usr/local/bin/moqui".to_string(), true),
        ]
    );
    let command: Vec<&str> = made.body["Cmd"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|word| word.as_str())
        .collect();
    assert!(command[2].contains("cd '/workspace/runtime/components/addon/shop' || exit 1\nexec \"$@\""));
    assert!(command[2].contains("sleep 630;"), "its own watchdog: {}", command[2]);
    assert_eq!(
        command[4..],
        ["moqui", "test", "it's", "--spec", "A;B"],
        "no shell reads the words"
    );
    assert_eq!(made.labels[LABEL_USER], "EX_ANN");
    assert_eq!(made.labels[LABEL_CONVERSATION], "100017");
    assert_eq!(made.labels[LABEL_RUN], made.name);
    // a second command is another container, on the same tree
    run.run(
        &Command {
            argv: &words,
            ..Command::default()
        },
        &|| false,
        &mut |_| {},
    )
    .unwrap();
    assert_eq!(engine.containers_ever().len(), 2);
    drop(run);
    assert!(!tree.exists(), "the tree goes with the run");
}

/// Chromium's seccomp profile and the capability its sandbox needs are for a browser's run alone, and one is refused in an
/// image that has no Chromium.
#[test]
fn only_a_browsers_run_has_chromiums_profile() {
    let scratch = Scratch::new("agent-browser");
    let engine = FakeEngine::docker();
    engine.every_run_ends(0, "");
    let words = argv(&["moqui", "test-client"]);
    let browser = Command {
        argv: &words,
        browser: true,
        ..Command::default()
    };
    let without = prepared(&engine, false, &scratch.0)
        .run(&browser, &|| false, &mut |_| {})
        .unwrap_err();
    assert!(without.contains("--agent-image --chromium"), "{without}");
    prepared(&engine, true, &scratch.0)
        .run(&browser, &|| false, &mut |_| {})
        .unwrap();
    let made = engine.containers_ever().into_values().next().unwrap();
    let host = &made.body["HostConfig"];
    assert_eq!(host["CapAdd"], serde_json::json!(["SYS_CHROOT"]));
    assert_eq!(host["NetworkMode"], "none");
    assert!(
        host["SecurityOpt"][1].as_str().unwrap().starts_with("seccomp={"),
        "{host}"
    );
    let env = made.body["Env"].to_string();
    assert!(env.contains("chromium_path=/opt/chromium/chrome"), "{env}");
}

/// Stop removes the running container, and a run stopped while it waits for its turn, or while it is made, leaves nothing.
#[test]
fn stop_removes_the_container_and_the_tree() {
    let scratch = Scratch::new("agent-stop");
    let engine = FakeEngine::docker();
    let run = prepared(&engine, false, &scratch.0);
    let words = argv(&["sleep", "600"]);
    let outcome = run
        .run(
            &Command {
                argv: &words,
                ..Command::default()
            },
            // asked once the container runs
            &|| engine.containers().values().any(|made| made.status == "running"),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(outcome.ended, Ended::Canceled);
    assert!(engine.containers().is_empty());
    drop(run);
    let refused = AgentRun::prepare_on(
        image(&engine, false),
        &LIMITS,
        &scratch.0,
        ANN,
        &|| true,
        &mut |_| {},
        &mut |_| Ok(Made::default()),
    );
    assert!(matches!(refused, Err(Refused::Canceled)));
    let failed = AgentRun::prepare_on(
        image(&engine, false),
        &LIMITS,
        &scratch.0,
        ANN,
        &|| false,
        &mut |_| {},
        &mut |_| Err("no listing".into()),
    );
    assert!(matches!(failed, Err(Refused::Failed(why)) if why == "no listing"));
    assert_eq!(std::fs::read_dir(runs_dir(&scratch.0)).unwrap().count(), 0);
}

/// What passes its time is killed at once, as what writes too much is: a grace would be one more time to write in. Its output
/// and its end come back.
#[test]
fn what_passes_its_time_is_killed_at_once() {
    let scratch = Scratch::new("agent-time");
    let engine = FakeEngine::docker();
    let run = prepared(&engine, false, &scratch.0);
    let words = argv(&["sleep", "600"]);
    let outcome = run
        .run(
            &Command {
                argv: &words,
                timeout: Some(Duration::from_millis(1)),
                ..Command::default()
            },
            &|| false,
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(outcome.ended, Ended::TimedOut);
    assert!(!outcome.output.is_empty());
    assert!(engine.calls().iter().any(|call| call.ends_with("/stop?t=0")));
    assert!(engine.containers().is_empty());
}

/// An engine that answers no more keeps neither the user's Stop nor the run's time waiting: the caller has its answer, and
/// the command's own thread keeps the tree, which no other command may have, until the container is seen to be gone.
#[test]
fn an_engine_that_hangs_keeps_no_caller_waiting() {
    let scratch = Scratch::new("agent-hangs");
    let engine = FakeEngine::docker();
    let run = prepared(&engine, false, &scratch.0);
    let dir = run.tree().dir.clone();
    let words = argv(&["sleep", "600"]);
    let command = Command {
        argv: &words,
        ..Command::default()
    };
    let hung = std::sync::atomic::AtomicBool::new(false);
    let stop = || {
        if !engine.containers().values().any(|made| made.status == "running") {
            return false;
        }
        if !hung.swap(true, std::sync::atomic::Ordering::Relaxed) {
            engine.hangs(Duration::from_secs(5));
        }
        true
    };
    let began = std::time::Instant::now();
    let outcome = run.run(&command, &stop, &mut |_| {}).unwrap();
    assert_eq!(outcome.ended, Ended::Canceled);
    assert!(began.elapsed() < Duration::from_millis(4500), "{:?}", began.elapsed());
    let refused = run.run(&command, &|| false, &mut |_| {}).unwrap_err();
    assert!(refused.contains("not seen to end"), "{refused}");
    assert_eq!(engine.containers_ever().len(), 1);
    drop(run);
    assert!(dir.exists(), "its container may still write it");
    engine.hangs(Duration::ZERO);
    while dir.exists() && began.elapsed() < Duration::from_secs(30) {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(!dir.exists() && engine.containers().is_empty());
}

/// Stop is heard while an engine is asked whether it has the image, before there is a run.
#[test]
fn stop_is_heard_while_the_engine_is_asked() {
    let began = std::time::Instant::now();
    let slow = || std::thread::sleep(Duration::from_secs(5));
    let answer = super::unless_canceled(&|| began.elapsed() > Duration::from_millis(200), slow);
    assert!(matches!(answer, Err(Refused::Canceled)));
    assert!(began.elapsed() < Duration::from_secs(2));
    assert!(matches!(super::unless_canceled(&|| false, || 3), Ok(3)));
}

/// The tool is on only where an engine holds the image and the server's `moqui` starts in it, which is asked once for an
/// image and again when asked to; otherwise it says what to build.
#[test]
fn the_image_is_asked_whether_the_servers_moqui_runs_in_it() {
    let scratch = Scratch::new("agent-check");
    let engine = FakeEngine::docker();
    let moqui = scratch.0.join("moqui");
    std::fs::write(&moqui, "").unwrap();
    let check = |name: &str, ask: Ask| {
        check_on(
            vec![local(&engine, Engine::Docker)],
            name,
            &LIMITS,
            ask,
            Some(moqui.clone()),
            &scratch.0,
        )
    };
    let version = concat!("moqui ", env!("CARGO_PKG_VERSION"), " (maximal): axum");
    let why = |answer: Result<Image, String>| answer.err().unwrap_or_default();
    let missing = why(check("missing/moqui-agent:latest", Ask::Once));
    assert!(missing.contains("podman/build.sh --agent-image"), "{missing}");
    assert!(engine.containers_ever().is_empty());
    assert_eq!(why(check(IMAGE, Ask::Never)), NOT_ASKED);
    // an engine that fails says nothing of the image: what is told is not remembered
    engine.starts_fail(1, "no such device");
    let failed = why(check(IMAGE, Ask::Once));
    assert!(failed.contains("no such device"), "{failed}");
    assert_eq!(why(check(IMAGE, Ask::Never)), NOT_ASKED);
    engine.every_run_ends(0, "");
    let silent = why(check(IMAGE, Ask::Once));
    assert!(silent.contains("said nothing"), "{silent}");
    assert_eq!(why(check(IMAGE, Ask::Never)), NOT_ASKED);
    engine.every_run_ends(1, "moqui: /lib/libc.so.6: version `GLIBC_2.43' not found\n");
    let old = why(check(IMAGE, Ask::Once));
    assert!(old.contains("GLIBC_2.43") && old.contains("--agent-image"), "{old}");
    engine.every_run_ends(0, &format!("{version}\n"));
    assert_eq!(why(check(IMAGE, Ask::Once)), old, "known, so not asked again");
    assert_eq!(engine.containers_ever().len(), 3);
    engine.label_image(IMAGE, "moqui.agent.chromium", "/opt/chromium/chrome");
    engine.label_image(IMAGE, "moqui.agent.rust", "1.100.0");
    let image = check(IMAGE, Ask::Again).unwrap();
    assert_eq!(image.chromium.as_deref(), Some("/opt/chromium/chrome"));
    assert_eq!(image.rust.as_deref(), Some("1.100.0"));
    assert!(check(IMAGE, Ask::Never).is_ok());
    let made = engine.containers_ever();
    assert_eq!(made.len(), 4);
    assert!(made.values().all(|one| one.body["HostConfig"]["NetworkMode"] == "none"));
    engine.every_run_ends(0, "moqui 0.0.9 (maximal)\n");
    let other = why(check(IMAGE, Ask::Again));
    assert!(other.contains("moqui 0.0.9"), "{other}");
    assert!(
        why(check_on(Vec::new(), IMAGE, &LIMITS, Ask::Once, None, &scratch.0)).contains("Neither Podman nor Docker")
    );
}

/// The trial's kind of run on a real engine (opt-in, as `in_a_real_engine_a_job_runs_on_a_copy_of_the_tree` is): the limits
/// hold, the network is not there, nothing of the host is, and what the run leaves is found.
/// `MOQUI_CI_DOCKER_SOCKET=/run/user/1000/podman/podman.sock cargo test -p dev-aide --lib in_a_real -- --ignored
/// --nocapture` (the image of `podman/build.sh --agent-image` on that engine, or the one `MOQUI_AGENT_IMAGE` names).
#[test]
#[ignore = "opt-in: a real Docker or Podman socket"]
fn in_a_real_engine_an_agents_run_is_kept_in() {
    let Some(socket) = std::env::var("MOQUI_CI_DOCKER_SOCKET")
        .ok()
        .filter(|socket| !socket.is_empty())
    else {
        eprintln!("MOQUI_CI_DOCKER_SOCKET is not set: nothing run");
        return;
    };
    let scratch = Scratch::new("agent-real");
    let host = moqui_git::ci::driver::docker::DockerHost::unix(&socket);
    let engine = host.engine().unwrap();
    let name = std::env::var("MOQUI_AGENT_IMAGE").unwrap_or_else(|_| IMAGE.into());
    let labels = host.image(&name).unwrap().expect("the image is on the engine").labels;
    let chromium = labels
        .get(super::CHROMIUM_LABEL)
        .filter(|path| !path.is_empty())
        .cloned();
    let image = Image {
        engine: crate::container_run::LocalEngine {
            host: std::sync::Arc::new(host),
            socket: socket.into(),
            engine,
        },
        name,
        executable: None,
        chromium: chromium.clone(),
        rust: None,
    };
    let limits = Limits { disk_mb: 32, ..LIMITS };
    let run = AgentRun::prepare_on(image, &limits, &scratch.0, ANN, &|| false, &mut |_| {}, &mut |tree| {
        tree.put("a.txt", b"a\n")?;
        tree.put("folder/b.txt", b"b\n").map(|()| Made::default())
    })
    .unwrap_or_else(|why| panic!("{why:?}"));
    let sh = |line: &str, browser: bool, secs: u64| {
        let words = argv(&["bash", "-c", line]);
        let outcome = run
            .run(
                &Command {
                    argv: &words,
                    folder: "folder",
                    browser,
                    timeout: Some(Duration::from_secs(secs)),
                    ..Command::default()
                },
                &|| false,
                &mut |line| eprintln!("live: {line}"),
            )
            .unwrap();
        eprintln!("{:?} in {:?}\n{}", outcome.ended, outcome.took, outcome.output);
        outcome
    };
    let outcome = sh(
        "pwd; cat b.txt; id -u; echo made > ../made.txt; rm ../a.txt; ln -s /etc/passwd ../link; \
         touch /usr/x 2>&1; (exec 3<>/dev/tcp/1.1.1.1/53) 2>&1; ls /sys/class/net; grep Cap /proc/self/status; exit 4",
        false,
        60,
    );
    assert_eq!(outcome.ended, Ended::Exited(4));
    for said in [
        "/workspace/folder",
        "Read-only file system",
        "unreachable",
        "CapEff:\t0000000000000000",
    ] {
        assert!(outcome.output.contains(said), "{said}: {}", outcome.output);
    }
    assert!(!outcome
        .output
        .lines()
        .any(|line| line == "0" || line.starts_with("eth")));
    let changed: Vec<String> = run
        .tree()
        .changes()
        .unwrap()
        .into_iter()
        .map(|change| change.path)
        .collect();
    assert_eq!(changed, ["a.txt", "link", "made.txt"]);
    assert_eq!(run.tree().read("made.txt", 100).unwrap(), b"made\n");
    assert!(run.tree().read("link", 10_000).is_err());
    assert_eq!(sh("sleep 60", false, 2).ended, Ended::TimedOut);
    let large = sh(
        "head -c 20M /dev/zero > big; head -c 20M /dev/zero > big2; sleep 60",
        false,
        50,
    );
    assert_eq!(large.ended, Ended::NoRoom(NoRoom::Past));
    let one = sh(
        "rm big big2; head -c 200M /dev/zero > big; ls -l big; rm big",
        false,
        50,
    );
    assert!(
        one.output.contains(" 33554432 "),
        "a file no larger than the run may take: {}",
        one.output
    );
    // where no walk meets it: in a folder it shut, in files it took out of their folder, past the longest path
    let shut = sh(
        "mkdir shut; chmod 311 shut; head -c 20M /dev/zero > shut/a; sleep 60",
        false,
        50,
    );
    assert_eq!(shut.ended, Ended::NoRoom(NoRoom::Unmeasured));
    let held = sh(
        "chmod 700 shut; rm -r shut; exec 3>x 4>y; rm x y; head -c 20M /dev/zero >&3; head -c 20M /dev/zero >&4; sleep 60",
        false,
        50,
    );
    assert_eq!(held.ended, Ended::NoRoom(NoRoom::Past));
    let deep = sh(
        "perl -e 'for (1..20000) { mkdir \"d\"; chdir \"d\" } open F, \">f\"; print F \"x\" x 1000; close F; sleep 60'",
        false,
        50,
    );
    assert_eq!(deep.ended, Ended::NoRoom(NoRoom::Unmeasured));
    crate::container_run::tree::remove_folder(&run.tree().dir.join("folder/d"));
    assert!(!run.tree().dir.join("folder/d").exists());
    // more to look through than a measurement has time for, and a process that shuts its descriptors, end the run as soon
    let many = sh(
        "perl -e 'for (1..100) { next if fork; open F, \">h$$\"; unlink \"h$$\"; my @held; \
         for (1..50000) { open my $h, \">&F\" or last; push @held, $h } print F \"x\" x 24000000; sleep 60; exit } sleep 60'",
        false,
        50,
    );
    // where the engine counts the kernel's memory for them, that may come first
    assert!(matches!(many.ended, Ended::NoRoom(_) | Ended::OutOfMemory), "{many:?}");
    assert!(many.took < Duration::from_secs(15), "{:?}", many.took);
    let shut = sh("perl -e 'syscall(157, 4, 0, 0, 0, 0) == 0 or die; sleep 60'", false, 50);
    assert_eq!(shut.ended, Ended::NoRoom(NoRoom::Unmeasured));
    // a crash leaves nothing on the host: not the dump, and no helper of the host's is started for it
    let crash = sh("perl -e 'kill SEGV => $$'; ulimit -c", false, 50);
    assert!(
        crash.output.lines().any(|line| line == "0" || line == "1"),
        "{}",
        crash.output
    );
    assert!(!crash.output.contains("core dumped"), "{}", crash.output);
    let hungry = sh(
        "node -e 'const held = []; for (;;) held.push(Buffer.alloc(50000000, 1))'; echo ended $?; exit 7",
        false,
        60,
    );
    assert!(
        hungry.output.contains("ended 137"),
        "the kernel kills what takes more: {hungry:?}"
    );
    if let Some(chromium) = chromium {
        let page = sh(
            "$moqui_conf__screen_facade__pdf__chromium_path --headless=new --disable-gpu --user-data-dir=/tmp/p --dump-dom 'data:text/html,<p>in it</p>' 2>/dev/null",
            true,
            60,
        );
        assert!(page.output.contains("in it"), "{chromium}: {}", page.output);
    }
    let dir = run.tree().dir.clone();
    drop(run);
    assert!(!dir.exists());
}

/// Runs started together all start, on a real engine (opt-in, as above): a rootless Podman fails some that do.
#[test]
#[ignore = "opt-in: a real Docker or Podman socket"]
fn in_a_real_engine_runs_started_together_all_start() {
    let Some(socket) = std::env::var("MOQUI_CI_DOCKER_SOCKET")
        .ok()
        .filter(|socket| !socket.is_empty())
    else {
        eprintln!("MOQUI_CI_DOCKER_SOCKET is not set: nothing run");
        return;
    };
    let scratch = Scratch::new("agent-together");
    let limits = Limits { at_once: 4, ..LIMITS };
    let name = std::env::var("MOQUI_AGENT_IMAGE").unwrap_or_else(|_| IMAGE.into());
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                for _ in 0..10 {
                    let host = moqui_git::ci::driver::docker::DockerHost::unix(&socket);
                    let engine = host.engine().unwrap();
                    let image = Image {
                        engine: crate::container_run::LocalEngine {
                            host: std::sync::Arc::new(host),
                            socket: PathBuf::from(&socket),
                            engine,
                        },
                        name: name.clone(),
                        executable: None,
                        chromium: None,
                        rust: None,
                    };
                    let run =
                        AgentRun::prepare_on(image, &limits, &scratch.0, ANN, &|| false, &mut |_| {}, &mut |tree| {
                            tree.put("a.txt", b"a").map(|()| Made::default())
                        })
                        .unwrap_or_else(|why| panic!("{why:?}"));
                    let words = argv(&["cat", "a.txt"]);
                    let outcome = run
                        .run(
                            &Command {
                                argv: &words,
                                ..Command::default()
                            },
                            &|| false,
                            &mut |_| {},
                        )
                        .unwrap();
                    assert_eq!((outcome.ended, outcome.output.as_str()), (Ended::Exited(0), "a"));
                }
            });
        }
    });
}

/// This checkout with its components, as a server that runs from it has them.
pub(super) fn this_checkout() -> Checkout {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(4).unwrap();
    let mut components = Vec::new();
    for set in ["base", "addon", "dev"] {
        for entry in std::fs::read_dir(top.join("runtime/components").join(set))
            .unwrap()
            .flatten()
        {
            let file = entry.path().join("component.xml");
            let Ok(text) = std::fs::read_to_string(&file) else {
                continue;
            };
            let node = moqui_lib::node::MNode::parse_shared("component.xml", &text).unwrap();
            components.push(moqui_core::context::ComponentInfo {
                name: node.attribute("name").unwrap(),
                version: String::new(),
                location: entry.path(),
                depends_on: node
                    .named_iter("depends-on")
                    .filter_map(|on| on.attribute("name"))
                    .collect(),
                purposes: Vec::new(),
            });
        }
    }
    Checkout::of(&top.join("runtime/components/base/framework"), &components).unwrap()
}

/// Specs of this checkout on a real engine (opt-in), with a `moqui` built here: one component's pass; two at once with one
/// file changed in one of the trees, which alone fails; an application's with the old time zone names and the dates
/// they give; and a browser spec, where the image has a Chromium.
/// `MOQUI_CI_DOCKER_SOCKET=/var/run/docker.sock MOQUI_AGENT_MOQUI=$PWD/target/debug/moqui cargo test -p dev-aide --lib
/// in_a_real_engine_specs -- --ignored --nocapture`.
#[test]
#[ignore = "opt-in: a real Docker or Podman socket and a built moqui"]
fn in_a_real_engine_specs_run_on_their_own_trees() {
    let setting = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let (Some(socket), Some(moqui)) = (setting("MOQUI_CI_DOCKER_SOCKET"), setting("MOQUI_AGENT_MOQUI")) else {
        eprintln!("MOQUI_CI_DOCKER_SOCKET and MOQUI_AGENT_MOQUI are not both set: nothing run");
        return;
    };
    let scratch = Scratch::new("agent-specs");
    let limits = Limits {
        memory_mb: 4096,
        cpus: 4.0,
        pids: 1024,
        disk_mb: 4096,
        ..LIMITS
    };
    let checkout = this_checkout();
    let git = crate::git::Git {
        command: "git".into(),
        read_timeout: Duration::from_secs(60),
        network_timeout: Duration::from_secs(60),
        write_timeout: Duration::from_secs(60),
    };
    let checked = || {
        let host = moqui_git::ci::driver::docker::DockerHost::unix(&socket);
        let engine = host.engine().unwrap();
        check_on(
            vec![crate::container_run::LocalEngine {
                host: std::sync::Arc::new(host),
                socket: PathBuf::from(&socket),
                engine,
            }],
            &setting("MOQUI_AGENT_IMAGE").unwrap_or_else(|| IMAGE.into()),
            &limits,
            Ask::Once,
            Some(PathBuf::from(&moqui)),
            &scratch.0,
        )
        .unwrap_or_else(|why| panic!("{why}"))
    };
    let browser = checked().chromium.is_some();
    let specs = |component: &str, words: &[&str], changed: Option<(&str, &str, &str)>| {
        let started = std::time::Instant::now();
        let run = AgentRun::prepare_on(
            checked(),
            &limits,
            &scratch.0,
            ANN,
            &|| false,
            &mut |_| {},
            &mut |tree| {
                let made = fill(tree, &git, &checkout, Some(component), &[])?;
                if let Some((path, from, to)) = changed {
                    let path = tree.dir.join(path);
                    let text = std::fs::read_to_string(&path).unwrap();
                    assert!(text.contains(from));
                    std::fs::write(&path, text.replace(from, to)).unwrap();
                }
                Ok(made)
            },
        )
        .unwrap_or_else(|why| panic!("{why:?}"));
        eprintln!(
            "{component}: a tree of {} files, {} MB, {:?} in {:?}",
            run.tree().entries().len(),
            run.tree().bytes() / 1_000_000,
            run.made.components,
            started.elapsed()
        );
        let client = words[0] == "test-client";
        let words: Vec<&str> = ["moqui", words[0], component]
            .into_iter()
            .chain(words[1..].iter().copied())
            .collect();
        let outcome = run
            .run(
                &Command {
                    argv: &argv(&words),
                    browser: client,
                    ..Command::default()
                },
                &|| false,
                &mut |_| {},
            )
            .unwrap();
        let end: Vec<&str> = outcome.output.lines().rev().take(12).collect();
        eprintln!(
            "{words:?} {:?} in {:?}\n{}",
            outcome.ended,
            outcome.took,
            end.into_iter().rev().collect::<Vec<_>>().join("\n")
        );
        (outcome, run.tree().changes().unwrap().len())
    };
    let example = "runtime/components/dev/example/test/Example.spec.js";
    std::thread::scope(|scope| {
        let plain = scope.spawn(|| specs("example", &["test", "--spec", "Example"], None));
        let changed = specs(
            "example",
            &["test", "--spec", "Example"],
            Some((example, "then(", "thenNot(")),
        );
        let (plain, left) = plain.join().unwrap();
        assert_eq!(plain.ended, Ended::Exited(0), "{}", plain.output);
        eprintln!("{left} paths changed by the run");
        assert_ne!(changed.0.ended, Ended::Exited(0), "{}", changed.0.output);
    });
    if checkout.place_of("mr-mantle").is_some() {
        // every add-on is in its tree; the demo data of mr-boss prints checks, which needs no Chromium to load
        let (mantle, _) = specs("mr-mantle", &["test", "--spec", "RestApiTests"], None);
        assert_eq!(mantle.ended, Ended::Exited(0), "{}", mantle.output);
    }
    if browser {
        let (pages, _) = specs("dev-aide", &["test-client", "--offline"], None);
        assert_eq!(pages.ended, Ended::Exited(0), "{}", pages.output);
        let (served, _) = specs("example", &["test-client", "--serve"], None);
        assert_eq!(served.ended, Ended::Exited(0), "{}", served.output);
    }
}
