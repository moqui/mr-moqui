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

use moqui_git::ci::driver::docker::{DockerHost, Engine, LocalMount};
use moqui_lib::docker::fake::{FakeContainer, FakeEngine};

use super::{AgentRun, Command, Ended, Image, Limits, Made, Own, Progress, Refused, Uses, Whose};
use crate::container_run::build::{cargo_home, crates, fitted, Memory, MARK};
use crate::container_run::session::moqui_hash;
use crate::container_run::tests::local;
use crate::container_run::tree::tests::Scratch;
use crate::container_run::tree::{fill, TreeCopy};
use crate::container_run::{slots, LocalEngine, NoRoom};

const LIMITS: Limits = Limits {
    memory_mb: 6144,
    cpus: 8.0,
    pids: 4096,
    timeout_minutes: 60,
    disk_mb: 64,
    at_once: 2,
};
const MB: u64 = 1024 * 1024;
const ANN: Whose<'static> = Whose {
    user: "EX_ANN",
    conversation: "100017",
};

fn image(engine: &FakeEngine) -> Image {
    Image {
        engine: local(engine, Engine::Docker),
        name: "localhost/moqui-agent:latest".into(),
        executable: Some(PathBuf::from("/srv/bin/moqui-1")),
        chromium: None,
        rust: Some("1.100.0".into()),
    }
}

/// A cargo home as a developer has it.
fn home(scratch: &Scratch) -> PathBuf {
    for path in [
        "home/registry/cache/a.crate",
        "home/git/db/a",
        "home/bin/cargo",
        "home/credentials.toml",
        "home/config.toml",
    ] {
        scratch.write(path, "x");
    }
    scratch.0.join("home")
}

fn a_tree(tree: &mut TreeCopy) -> Result<Made, String> {
    tree.put("rust-toolchain.toml", b"[toolchain]\nchannel = \"1.100.0\"\n")?;
    tree.put("crates/a/src/lib.rs", b"fn a() {}")?;
    tree.put("crates/a/Cargo.toml", b"[package]")?;
    tree.put("docs/a.md", b"a").map(|()| Made::default())
}

fn prepared_by(
    whose: Whose<'_>,
    image: Image,
    scratch: &Scratch,
    fill: &mut dyn FnMut(&mut TreeCopy) -> Result<Made, String>,
) -> Result<AgentRun, Refused> {
    AgentRun::build_on(
        image,
        &LIMITS,
        &|| None,
        100 * MB,
        crates(Some(&home(scratch))),
        &scratch.0,
        whose,
        Path::new("/work/mr-moqui"),
        &|| false,
        &mut |_| {},
        fill,
    )
}

fn prepared(engine: &FakeEngine, scratch: &Scratch) -> AgentRun {
    prepared_by(ANN, image(engine), scratch, &mut a_tree).unwrap_or_else(|why| panic!("{why:?}"))
}

fn runs(run: &AgentRun, line: &str) -> Ended {
    let argv = ["bash", "-c", line].map(str::to_string);
    let command = Command {
        argv: &argv,
        folder: "crates/a",
        ..Command::default()
    };
    run.run(&command, &|| false, &mut |_| {}).unwrap().ended
}

fn last(engine: &FakeEngine) -> FakeContainer {
    let mut all: Vec<FakeContainer> = engine.containers_ever().into_values().collect();
    all.sort_by_key(|made| made.id.trim_start_matches('c').parse::<u64>().unwrap_or(0));
    all.pop().unwrap()
}

fn env_of(made: &FakeContainer) -> Vec<String> {
    let env = made.body["Env"].as_array().unwrap().iter();
    env.map(|one| one.as_str().unwrap().to_string()).collect()
}

/// A build has the host's crates read only and nothing else of cargo's home, its slot as `target`, cargo offline, the limits of
/// a build, and no network, capability or writable root, as any run of an agent's.
#[test]
fn a_build_has_the_crates_read_only_and_nothing_else_of_cargos_home() {
    let scratch = Scratch::new("build-mounts");
    let engine = FakeEngine::docker();
    engine.every_run_ends(0, "    Finished\n");
    let run = prepared(&engine, &scratch);
    assert_eq!(runs(&run, "cargo check"), Ended::Exited(0));
    let made = last(&engine);
    let host = &made.body["HostConfig"];
    assert_eq!(host["NetworkMode"], "none");
    assert_eq!(host["ReadonlyRootfs"], true);
    assert_eq!(host["CapDrop"], serde_json::json!(["ALL"]));
    assert!(host.get("CapAdd").is_none());
    assert_eq!(host["Memory"], 6144_i64 * 1024 * 1024);
    let volume = engine.volumes().into_keys().next().unwrap();
    let home = scratch.0.join("home");
    let mounts: Vec<(String, String, String, bool)> = host["Mounts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|mount| {
            let text = |key: &str| mount[key].as_str().unwrap().to_string();
            (text("Type"), text("Source"), text("Target"), mount["ReadOnly"] == true)
        })
        .collect();
    let mount = |kind: &str, source: &Path, target: &str, read_only| {
        (
            kind.to_string(),
            source.display().to_string(),
            target.to_string(),
            read_only,
        )
    };
    assert_eq!(
        mounts,
        [
            mount("bind", &run.tree().dir, "/workspace", false),
            mount("bind", Path::new("/srv/bin/moqui-1"), "/usr/local/bin/moqui", true),
            mount("bind", &home.join("registry"), "/cargo/registry", true),
            mount("bind", &home.join("git"), "/cargo/git", true),
            mount("volume", Path::new(&volume), "/workspace/target", false),
        ]
    );
    let env = env_of(&made);
    for one in [
        "CARGO_HOME=/cargo",
        "CARGO_NET_OFFLINE=true",
        "CARGO_TARGET_DIR=/workspace/target",
    ] {
        assert!(env.iter().any(|set| set == one), "{one}: {env:?}");
    }
    assert!(run.tree().dir.join("target").is_dir(), "where the volume is mounted");
    let labels = engine.volumes()[&volume]["Labels"].clone();
    assert_eq!(labels["moqui.devaide.user"], "EX_ANN");
    assert_eq!(labels["moqui.devaide.builds"], "/work/mr-moqui");
}

/// Where nothing can be built, it says why and what to do: an image with no Rust, a machine with no crates, and a tree that
/// asks for another Rust.
#[test]
fn what_cannot_be_built_says_what_to_do() {
    let scratch = Scratch::new("build-refused");
    let engine = FakeEngine::docker();
    let why = |made: Result<AgentRun, Refused>| match made {
        Err(Refused::Unavailable(why)) => why,
        Err(other) => panic!("{other:?}"),
        Ok(_) => panic!("it was prepared"),
    };
    let without = Image {
        rust: None,
        chromium: Some("/opt/chromium/chrome".into()),
        ..image(&engine)
    };
    let no_rust = why(prepared_by(ANN, without, &scratch, &mut a_tree));
    if cfg!(target_os = "linux") {
        assert!(
            no_rust.contains("has no Rust")
                && no_rust.contains("build.sh --agent-image --chromium --engine docker --rust"),
            "{no_rust}"
        );
    } else {
        assert!(no_rust.contains("only where the server is on Linux"), "{no_rust}");
    }
    let other = why(prepared_by(ANN, image(&engine), &scratch, &mut |tree| {
        tree.put("rust-toolchain.toml", b"[toolchain]\nchannel = \"1.101.0\"\n")
            .map(|()| Made::default())
    }));
    assert!(
        other.contains("has Rust 1.100.0") && other.contains("asks for 1.101.0"),
        "{other}"
    );
    assert!(engine.containers_ever().is_empty());
    let none = crates(Some(&scratch.0.join("empty"))).unwrap_err();
    assert!(none.contains("cargo fetch"), "{none}");
    assert!(crates(None).is_err());
}

/// The `moqui` that a build left runs the tree it was built from, read only, with the server's not there to take its place; a
/// tree with another file that it is built from has the server's, and so has another person.
#[test]
fn a_built_moqui_runs_only_the_tree_it_was_built_from() {
    let scratch = Scratch::new("build-moqui");
    let engine = FakeEngine::docker();
    engine.every_run_ends(0, "    Finished\n");
    let build = prepared(&engine, &scratch);
    runs(&build, "cargo check");
    assert!(!build.built_moqui(), "it left none");
    // what the container does
    std::fs::write(build.tree().dir.join(MARK), "").unwrap();
    runs(&build, "cargo build -p moqui");
    assert!(build.built_moqui());
    assert!(build.changes().unwrap().is_empty(), "the mark is the server's");
    drop(build);
    let hash_of = |more: &[(&str, &str)]| {
        let mut tree = TreeCopy::unwritten(MB, "x");
        for (path, text) in more {
            tree.put(path, text.as_bytes()).unwrap();
        }
        a_tree(&mut tree).unwrap();
        moqui_hash(&tree)
    };
    let of = |user: &str, moqui: String| {
        let run = AgentRun::prepare_on(
            image(&engine),
            &LIMITS,
            &scratch.0,
            ANN,
            &|| false,
            &mut |_| {},
            &mut a_tree,
        )
        .unwrap_or_else(|why| panic!("{why:?}"));
        let own = run.own_of(user, moqui);
        AgentRun {
            uses: own.map(Uses::Own),
            ..run
        }
    };
    let hash = hash_of(&[("docs/b.md", "no part of it")]);
    let own = of("EX_ANN", hash.clone());
    assert!(own.has_own_moqui());
    runs(&own, "moqui test a");
    let made = last(&engine);
    let mounts = made.body["HostConfig"]["Mounts"].as_array().unwrap();
    assert_eq!(mounts.len(), 2, "{mounts:?}");
    assert_eq!(mounts[1]["Type"], "volume");
    assert_eq!(mounts[1]["ReadOnly"], true);
    let path = format!("PATH=/workspace/target/.agent/{hash}:/usr/local/sbin:");
    assert!(env_of(&made).iter().any(|set| set.starts_with(&path)), "{made:?}");
    assert!(!of("EX_ANN", hash_of(&[("crates/a/src/b.rs", "")])).has_own_moqui());
    assert!(!of("EX_BOB", hash).has_own_moqui());
}

/// A build that changed what it built leaves no `moqui` of its tree, and the next one takes what it changed as new, so cargo
/// does not take the old for it.
#[test]
fn a_build_that_changes_its_tree_is_of_no_tree() {
    let scratch = Scratch::new("build-changes");
    let engine = FakeEngine::docker();
    engine.every_run_ends(0, "");
    let times = |run: &AgentRun| {
        let time = |path: &str| {
            std::fs::metadata(run.tree().dir.join(path))
                .unwrap()
                .modified()
                .unwrap()
        };
        [
            "crates/a/src/lib.rs",
            "crates/a/src",
            "crates/a/Cargo.toml",
            "docs/a.md",
        ]
        .map(time)
    };
    let first = prepared(&engine, &scratch);
    let before = times(&first);
    runs(&first, "cargo check");
    drop(first);
    let second = prepared(&engine, &scratch);
    assert_eq!(times(&second), before, "the same files, the same times");
    let dir = second.tree().dir.clone();
    std::fs::write(dir.join("crates/a/src/lib.rs"), "fn changed() {}").unwrap();
    std::fs::write(dir.join(MARK), "").unwrap();
    runs(&second, "sed -i s/a/b/ src/lib.rs; cargo build -p moqui");
    assert!(!second.built_moqui());
    assert!(!slots::any_moqui(&scratch.0));
    drop(second);
    let third = times(&prepared(&engine, &scratch));
    assert!(third[0] > before[0], "as it was, and not as it was built");
    assert!(third[1] > before[1], "its folder too");
    assert_eq!(third[2..], before[2..]);
}

/// Text that a build changed and put back counts as changed, with its old size and time too, and so does a folder that was
/// away meanwhile: cargo may have built what was there between. A folder that only got a file does not, nor what is in it.
#[test]
fn what_a_build_put_back_is_not_taken_for_built() {
    let scratch = Scratch::new("build-back");
    let engine = FakeEngine::docker();
    engine.every_run_ends(0, "");
    let time = |run: &AgentRun, path: &str| {
        std::fs::metadata(run.tree().dir.join(path))
            .unwrap()
            .modified()
            .unwrap()
    };
    let built = |act: &dyn Fn(&Path)| {
        let run = prepared(&engine, &scratch);
        let before = time(&run, "crates/a/src/lib.rs");
        act(&run.tree().dir);
        std::fs::write(run.tree().dir.join(MARK), "").unwrap();
        runs(&run, "cargo build -p moqui");
        assert!(run
            .changes()
            .unwrap()
            .iter()
            .all(|change| change.path.starts_with("docs/")));
        let kept = run.built_moqui();
        drop(run);
        let next = prepared(&engine, &scratch);
        (kept, time(&next, "crates/a/src/lib.rs") == before)
    };
    let nothing: (bool, bool) = built(&|dir| std::fs::write(dir.join("docs/new.md"), "new").unwrap());
    assert_eq!(nothing, (true, true));
    let text_back = built(&|dir| {
        let file = dir.join("crates/a/src/lib.rs");
        let (text, time) = (
            std::fs::read(&file).unwrap(),
            std::fs::metadata(&file).unwrap().modified().unwrap(),
        );
        std::fs::write(&file, "fn b() {}").unwrap();
        std::fs::write(&file, text).unwrap();
        std::fs::File::open(&file).unwrap().set_modified(time).unwrap();
    });
    assert_eq!(text_back, (false, false));
    let folder_back = built(&|dir| {
        std::fs::rename(dir.join("crates/a/src"), dir.join("away")).unwrap();
        std::fs::rename(dir.join("away"), dir.join("crates/a/src")).unwrap();
    });
    assert_eq!(folder_back, (false, false));
}

/// A slot is emptied after a build that filled it or its disk, and kept after one that ended in another way.
#[test]
fn a_build_that_fills_the_disk_gives_it_back() {
    use super::fills_its_slot;
    assert!(fills_its_slot(Ended::NoRoom(NoRoom::DiskFull)) && fills_its_slot(Ended::NoRoom(NoRoom::Target)));
    assert!(!fills_its_slot(Ended::NoRoom(NoRoom::Past)) && !fills_its_slot(Ended::Exited(101)));
}

/// A build has the memory of the setting, or what the machine can give when that is less, with the jobs that are enough for; it
/// does not start only where that is less than any build needs, and says the setting and what the machine has.
#[test]
fn a_build_is_fitted_to_the_machine() {
    let limits = Limits {
        memory_mb: 16384,
        cpus: 1.0,
        ..LIMITS
    };
    let of = |free, total| fitted(&limits, Some(Memory { free, total })).map(|(limits, _)| limits.memory_mb);
    assert_eq!(of(60_000, 64_000), Ok(16384));
    assert_eq!(of(9_216, 15_900), Ok(8192), "a laptop of 16 GB");
    let why = of(7_000, 15_900).unwrap_err();
    for said in ["agent-build-memory-mb is 16384", "7000 of its 15900 MB"] {
        assert!(why.contains(said), "{why}");
    }
    let jobs = |free, cpus| {
        let limits = Limits { cpus, ..limits };
        fitted(&limits, Some(Memory { free, total: 64_000 })).unwrap().1
    };
    let processors = std::thread::available_parallelism().unwrap().get();
    assert_eq!(jobs(60_000, 1.0), 1);
    assert_eq!(jobs(60_000, 64.0), 8.min(processors));
    assert_eq!(jobs(7_168, 0.0), 3.min(processors));
    assert_eq!(fitted(&limits, None).unwrap().0.memory_mb, 16384);

    let scratch = Scratch::new("build-memory");
    let engine = FakeEngine::docker();
    engine.every_run_ends(0, "");
    let made = |free| {
        AgentRun::build_on(
            image(&engine),
            &limits,
            &|| Some(Memory { free, total: 15_900 }),
            MB,
            Ok(Vec::new()),
            &scratch.0,
            ANN,
            Path::new("/work/mr-moqui"),
            &|| false,
            &mut |_| {},
            &mut a_tree,
        )
    };
    assert!(matches!(made(7_000), Err(Refused::Unavailable(why)) if why.contains("7000 of its 15900 MB")));
    assert!(engine.volumes().is_empty());
    runs(&made(9_216).unwrap_or_else(|why| panic!("{why:?}")), "cargo check");
    let container = last(&engine);
    assert_eq!(container.body["HostConfig"]["Memory"], 8192_i64 * 1024 * 1024);
    assert!(env_of(&container).iter().any(|set| set == "CARGO_BUILD_JOBS=1"));
}

/// What runs in the container: the `moqui` at the command's end is kept under its tree's hash and marked, those that stay are
/// left, the others go, and one that the command did not leave is not kept.
#[test]
fn a_builds_script_keeps_the_moqui_it_left() {
    use crate::container_run::build::SCRIPT;
    let scratch = Scratch::new("build-script");
    for kept in ["one", "two", "three"] {
        scratch.write(&format!("target/.agent/{kept}/moqui"), kept);
    }
    scratch.write("target/debug/moqui", "old");
    let script = SCRIPT.replace("/workspace", &scratch.0.display().to_string());
    let runs = |moqui: &str, stay: &str, line: &str| {
        let words = ["-c", &script, "sh", moqui, stay, "sh", "-c", line];
        let ended = std::process::Command::new("sh")
            .args(words)
            .current_dir(&scratch.0)
            .output()
            .unwrap();
        (ended.status.code(), scratch.0.join(MARK).exists())
    };
    let kept = || {
        let mut names: Vec<String> = std::fs::read_dir(scratch.0.join("target/.agent"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        names
    };
    assert_eq!(
        runs("four", "one three", "exit 3"),
        (Some(3), false),
        "the old one is not the command's"
    );
    assert_eq!(kept(), ["one", "three"]);
    assert_eq!(
        runs("four", "one three", "echo new > target/debug/moqui"),
        (Some(0), true)
    );
    assert_eq!(kept(), ["four", "one", "three"]);
    // cargo finds the same one up to date
    let same = "ln target/.agent/four/moqui target/debug/moqui";
    assert_eq!(runs("four", "four", same), (Some(0), true));
    assert_eq!(kept(), ["four"]);
    assert_eq!(
        std::fs::read_to_string(scratch.0.join("target/.agent/four/moqui")).unwrap(),
        "new\n"
    );
}

/// A build whose volume takes more than it may is stopped, and the volume is not used again.
#[test]
fn a_build_that_fills_its_target_is_stopped() {
    let scratch = Scratch::new("build-full");
    let engine = FakeEngine::docker();
    let run = prepared(&engine, &scratch);
    let volume = engine.volumes().into_keys().next().unwrap();
    engine.volume_takes(&volume, 100 * MB + 1);
    assert_eq!(runs(&run, "cargo build"), Ended::NoRoom(NoRoom::Target));
    assert!(engine.containers().is_empty(), "its container is gone");
    drop(run);
    drop(prepared(&engine, &scratch));
    assert!(!engine.volumes().contains_key(&volume));
}

/// Two builds at once on the server, and the next says that it waits, until it is stopped.
#[test]
fn a_third_build_waits_until_it_is_stopped() {
    let scratch = Scratch::new("build-line");
    let engine = FakeEngine::docker();
    let of = |user| Whose { user, ..ANN };
    let two = ["EX_ANN", "EX_BOB"].map(|user| prepared_by(of(user), image(&engine), &scratch, &mut a_tree).ok());
    assert!(two.iter().all(Option::is_some));
    let waited = std::sync::atomic::AtomicBool::new(false);
    let third = AgentRun::build_on(
        image(&engine),
        &LIMITS,
        &|| None,
        100 * MB,
        Ok(Vec::new()),
        &scratch.0,
        of("EX_CAT"),
        Path::new("/work/mr-moqui"),
        &|| waited.load(std::sync::atomic::Ordering::Relaxed),
        &mut |progress| {
            assert!(matches!(progress, Progress::Waits(_)), "{progress:?}");
            waited.store(true, std::sync::atomic::Ordering::Relaxed);
        },
        &mut a_tree,
    );
    assert!(matches!(third, Err(Refused::Canceled)));
    assert_eq!(engine.volumes().len(), 2, "nobody's slot was emptied for it");
}

/// This checkout built on a real engine (opt-in), with the image of `podman/build.sh --agent-image --rust` and this machine's
/// crates: a whole build, which takes some minutes; the same tree again, which builds nothing; its `moqui`, which runs in
/// place of the server's; a changed file with an old time, which is built; and what the container does not have.
/// `MOQUI_CI_DOCKER_SOCKET=/run/user/1000/podman/podman.sock cargo test -p dev-aide --lib in_a_real_engine_this --
/// --ignored --nocapture`.
#[test]
#[ignore = "opt-in: a real Docker or Podman socket, and some minutes"]
fn in_a_real_engine_this_checkout_is_built() {
    let setting = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
    let Some(socket) = setting("MOQUI_CI_DOCKER_SOCKET") else {
        eprintln!("MOQUI_CI_DOCKER_SOCKET is not set: nothing run");
        return;
    };
    let scratch = Scratch::new("agent-build");
    let name = setting("MOQUI_AGENT_IMAGE").unwrap_or_else(|| "localhost/moqui-agent:latest".into());
    let engine = || {
        let host = DockerHost::unix(&socket);
        let engine = host.engine().unwrap();
        LocalEngine {
            host: std::sync::Arc::new(host),
            socket: PathBuf::from(&socket),
            engine,
        }
    };
    let image = || {
        let engine = engine();
        let labels = engine
            .host
            .image(&name)
            .unwrap()
            .expect("the image is on the engine")
            .labels;
        Image {
            engine,
            name: name.clone(),
            executable: None,
            chromium: None,
            rust: labels
                .get(crate::container_run::build::RUST_LABEL)
                .filter(|rust| !rust.is_empty())
                .cloned(),
        }
    };
    /// Empties the slot, whatever the test comes to.
    struct Emptied<'a>(&'a dyn Fn() -> LocalEngine, &'a Path);
    impl Drop for Emptied<'_> {
        fn drop(&mut self) {
            slots::sweep(&[(self.0)()], self.1, 0, 0);
        }
    }
    let _emptied = Emptied(&engine, &scratch.0);
    let limits = Limits {
        memory_mb: setting("MOQUI_AGENT_BUILD_MB").map_or(16384, |mb| mb.parse().unwrap()),
        disk_mb: 4096,
        ..LIMITS
    };
    let checkout = super::tests::this_checkout();
    let git = crate::container_run::tree::tests::git();
    let changed = |tree: &mut TreeCopy, change: bool| -> Result<Made, String> {
        let path = "crates/moqui-lib/src/lib.rs";
        if change {
            let text = std::fs::read_to_string(checkout.top.join(path)).unwrap();
            tree.put(path, format!("{text}\n// another\n").as_bytes())?;
        }
        fill(tree, &git, &checkout, None, &[])
    };
    let mounts: Result<Vec<LocalMount>, String> = crates(cargo_home().as_deref());
    let build = |line: &str, change: bool| {
        let run = AgentRun::build_on(
            image(),
            &limits,
            &Memory::now,
            40 * 1024 * MB,
            mounts.clone(),
            &scratch.0,
            ANN,
            &checkout.top,
            &|| false,
            &mut |_| {},
            &mut |tree| changed(tree, change),
        )
        .unwrap_or_else(|why| panic!("{why:?}"));
        let argv = ["bash", "-c", line].map(str::to_string);
        let command = Command {
            argv: &argv,
            ..Command::default()
        };
        let outcome = run.run(&command, &|| false, &mut |_| {}).unwrap();
        let end: Vec<&str> = outcome.output.lines().rev().take(8).collect();
        eprintln!("{line}: {:?} in {:?}\n{}", outcome.ended, outcome.took, end.join("\n"));
        (outcome, run.built_moqui(), moqui_hash(run.tree()))
    };
    let (kept_in, _, _) = build(
        "ls -A /cargo; touch /cargo/registry/x; (exec 3<>/dev/tcp/1.1.1.1/53); \
         grep Cap /proc/self/status; cargo search x; true",
        false,
    );
    for said in [
        "git\nregistry\n",
        "Read-only file system",
        "unreachable",
        "CapEff:\t0000000000000000",
    ] {
        assert!(kept_in.output.contains(said), "{said}: {}", kept_in.output);
    }
    let (first, moqui, hash) = build("cargo build -p moqui", false);
    assert_eq!(first.ended, Ended::Exited(0), "{}", first.output);
    assert!(moqui, "its moqui is kept");
    let (again, moqui, _) = build("cargo build -p moqui && command -v moqui", false);
    assert_eq!(again.ended, Ended::Exited(0));
    assert!(moqui && !again.output.contains("Compiling"), "{}", again.output);
    assert!(
        again.output.contains("/workspace/target/debug/moqui"),
        "{}",
        again.output
    );
    // an agent that looks whether a test fails without its change does this: cargo has built what is not there any more
    let (back, moqui, _) = build(
        "cp -p crates/moqui/src/main.rs /tmp/was && echo 'const _: u8 = 1;' >> crates/moqui/src/main.rs && cargo build -p moqui && \
         cp -p /tmp/was crates/moqui/src/main.rs && cmp /tmp/was crates/moqui/src/main.rs",
        false,
    );
    assert!(back.ended == Ended::Exited(0) && !moqui, "{}", back.output);
    let (again, moqui, _) = build("cargo build -p moqui", false);
    assert!(moqui && again.output.contains("Compiling moqui v"), "{}", again.output);
    let run = AgentRun::prepare_on(image(), &limits, &scratch.0, ANN, &|| false, &mut |_| {}, &mut |tree| {
        fill(tree, &git, &checkout, Some("example"), &[])
    })
    .unwrap_or_else(|why| panic!("{why:?}"));
    let own: Own = run.own_of(ANN.user, hash).expect("its slot holds it");
    let run = AgentRun {
        uses: Some(Uses::Own(own)),
        ..run
    };
    let specs = ["moqui", "test", "example", "--spec", "Example"].map(str::to_string);
    let ran = run
        .run(
            &Command {
                argv: &specs,
                ..Command::default()
            },
            &|| false,
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(ran.ended, Ended::Exited(0), "{}", ran.output);
    drop(run);
    // the file's time is of now, as the server puts it there, or an old one would pass for built
    let (other, moqui, _) = build("cargo check -p moqui-lib", true);
    assert!(other.output.contains("Checking moqui-lib"), "{}", other.output);
    assert!(!moqui && other.took < Duration::from_secs(300));
    let many = "perl -e 'for (1..4000000) { open F, \">\", \"target/f$_\" or die $!; close F }'";
    let (many, _, _) = build(many, false);
    assert_eq!(many.ended, Ended::NoRoom(NoRoom::Target), "{}", many.output);
    let (after, _, _) = build("ls target | wc -l", false);
    assert_eq!(after.output.trim(), "0", "its slot was emptied");
}

/// A clean build has a volume of its own as `target`, made for it and gone with it, with the crates and the limits of an agent's
/// build and none of its slots; a run of its `moqui` has that volume read only and not the server's `moqui`. The sweep removes
/// such a volume that this server holds no more, and leaves one it holds.
#[test]
fn a_clean_build_has_a_volume_of_its_own_until_it_ends() {
    use std::sync::Arc;

    use crate::container_run::build::{Clean, CLEAN_MOQUI};
    use crate::container_run::clean::{self, CleanVolume};

    let scratch = Scratch::new("clean-build");
    let engine = FakeEngine::docker();
    engine.every_run_ends(0, "    Finished\n");
    let volume = Arc::new(CleanVolume::make(&local(&engine, Engine::Docker), &scratch.0, "EX_ANN").unwrap());
    let name = volume.name.clone();
    assert!(name.starts_with(clean::NAME_PREFIX), "{name}");
    let labels = engine.volumes()[&name]["Labels"].clone();
    assert_eq!(labels[clean::LABEL_CLEAN], "true");
    assert_eq!(labels["moqui.devaide.user"], "EX_ANN");
    assert!(labels.get(slots::LABEL_BUILDS).is_none(), "no build slot");
    let build = AgentRun::clean_build_on(
        image(&engine),
        &LIMITS,
        &|| None,
        100 * MB,
        crates(Some(&home(&scratch))),
        &scratch.0,
        ANN,
        &volume,
        &|| false,
        &mut |_| {},
        &mut a_tree,
    )
    .unwrap_or_else(|why| panic!("{why:?}"));
    let argv = ["cargo", "build", "-p", "moqui", "--bin", "moqui"].map(str::to_string);
    let command = Command {
        argv: &argv,
        ..Command::default()
    };
    assert_eq!(
        build.run(&command, &|| false, &mut |_| {}).unwrap().ended,
        Ended::Exited(0)
    );
    let made = last(&engine);
    let mounts = made.body["HostConfig"]["Mounts"].as_array().unwrap().clone();
    let of = |target: &str| mounts.iter().find(|mount| mount["Target"] == target).cloned();
    let target = of("/workspace/target").unwrap();
    assert_eq!(
        (&target["Source"], &target["ReadOnly"]),
        (&serde_json::json!(name), &serde_json::json!(false))
    );
    assert_eq!(of("/cargo/registry").unwrap()["ReadOnly"], true);
    assert!(env_of(&made).iter().any(|set| set == "CARGO_NET_OFFLINE=true"));
    assert!(
        !made.body["Cmd"].to_string().contains(".agent-built"),
        "not an agent's build script"
    );
    assert_eq!(engine.volumes().len(), 1, "no build slot was taken");
    drop(build);

    let run = AgentRun::prepare_on(
        image(&engine),
        &LIMITS,
        &scratch.0,
        ANN,
        &|| false,
        &mut |_| {},
        &mut a_tree,
    )
    .unwrap_or_else(|why| panic!("{why:?}"));
    let run = AgentRun {
        uses: Some(Uses::Clean(Clean {
            volume: Arc::clone(&volume),
            build: None,
        })),
        ..run
    };
    let argv = [CLEAN_MOQUI, "test", "a"].map(str::to_string);
    let command = Command {
        argv: &argv,
        ..Command::default()
    };
    run.run(&command, &|| false, &mut |_| {}).unwrap();
    let made = last(&engine);
    let mounts = made.body["HostConfig"]["Mounts"].as_array().unwrap();
    assert_eq!(
        mounts.len(),
        2,
        "the tree and the volume, and not the server's moqui: {mounts:?}"
    );
    assert_eq!(
        (&mounts[1]["Source"], &mounts[1]["ReadOnly"]),
        (&serde_json::json!(name), &serde_json::json!(true))
    );
    drop(run);

    let here = [local(&engine, Engine::Docker)];
    clean::sweep(&here, &scratch.0);
    assert!(engine.volumes().contains_key(&name), "it is held");
    drop(volume);
    assert!(engine.volumes().is_empty(), "it goes with its build");
    // as a server that stopped while it built left it
    let left = format!("{}left", clean::NAME_PREFIX);
    let mut labels = crate::container_run::labels(&scratch.0, &left, "EX_ANN");
    labels.push((clean::LABEL_CLEAN.to_string(), "true".to_string()));
    here[0].host.create_volume(&left, &labels).unwrap();
    clean::sweep(&here, &scratch.0);
    assert!(engine.volumes().is_empty(), "one left behind goes");
}
