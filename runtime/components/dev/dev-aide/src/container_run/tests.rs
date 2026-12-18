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
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use moqui_git::ci::driver::docker::{start_local, Hardening, LocalRun};
use moqui_lib::docker::fake::FakeEngine;

use super::{
    copies_dir, engine_for, engine_sockets, find_container, follow, followed, labels, lock, sweep, Bounds, End, Engine,
    Followed, Line, LocalEngine, NoRoom, Phase, Writes, LABEL_CONVERSATION,
};

/// A fake engine as one of this machine's.
pub(crate) fn local(engine: &FakeEngine, kind: Engine) -> LocalEngine {
    LocalEngine {
        host: std::sync::Arc::new(engine.host()),
        socket: PathBuf::from(format!("/fake/{kind:?}")),
        engine: kind,
    }
}

/// The engine is looked for where Podman and Docker put their sockets: the one `DOCKER_HOST` names first, then a rootless
/// Podman's before those whose daemon is root.
#[test]
fn a_rootless_podman_is_asked_before_docker() {
    let sockets = |docker_host, runtime_dir, uid| -> Vec<String> {
        engine_sockets(docker_host, runtime_dir, uid)
            .iter()
            .map(|path| path.display().to_string())
            .collect()
    };
    assert_eq!(
        sockets(
            Some("unix:///home/ann/.docker/run/docker.sock"),
            Some("/run/user/1000"),
            Some(1000)
        ),
        [
            "/home/ann/.docker/run/docker.sock",
            "/run/user/1000/podman/podman.sock",
            "/var/run/docker.sock",
            "/run/podman/podman.sock"
        ]
    );
    assert_eq!(
        sockets(Some("tcp://10.0.0.2:2375"), None, None),
        ["/var/run/docker.sock", "/run/podman/podman.sock"],
        "only a unix socket of DOCKER_HOST"
    );
}

/// Of the engines that answer, the one that holds the image runs it, whichever comes first; with none, the first may pull.
#[test]
fn the_engine_that_holds_the_image_runs_it() {
    let (podman, docker) = (FakeEngine::podman(), FakeEngine::docker());
    let both = || vec![local(&podman, Engine::Podman), local(&docker, Engine::Docker)];
    assert_eq!(
        engine_for(both(), "here").unwrap().engine,
        Engine::Podman,
        "both hold it"
    );
    assert_eq!(engine_for(both(), "missing/app:1").unwrap().engine, Engine::Podman);
    docker.host().pull("missing/app:1").unwrap();
    assert_eq!(engine_for(both(), "missing/app:1").unwrap().engine, Engine::Docker);
    assert!(engine_for(Vec::new(), "here").is_none());
}

fn run(name: &str, runtime: &Path, user: &str, conversation: Option<&str>) -> LocalRun {
    let mut labels = labels(runtime, name, user);
    labels.extend(conversation.map(|id| (LABEL_CONVERSATION.to_string(), id.to_string())));
    LocalRun {
        name: name.into(),
        image: "app".into(),
        labels,
        network_mode: "none".into(),
        ..LocalRun::default()
    }
}

fn follows(name: &str, conversation: Option<&str>) {
    lock(followed()).insert(
        name.into(),
        Followed {
            user: "EX_ANN".into(),
            conversation: conversation.map(str::to_string),
            phase: Phase::Running,
            cancelled: false,
        },
    );
}

/// A run is stopped when it passes its time, or when its folder takes more than it may, and one asked to stop is left to its
/// caller; one that ends by itself gives its exit code.
#[test]
fn a_followed_run_is_held_to_its_time_and_its_folder() {
    let scratch = crate::container_run::tree::tests::Scratch::new("follow");
    let engine = FakeEngine::docker();
    let host = std::sync::Arc::new(engine.host());
    let start = |name: &str| {
        start_local(
            &host,
            &run(name, &scratch.0, "EX_ANN", None),
            &Hardening::default(),
            &|| false,
        )
        .unwrap()
    };
    let hour = Duration::from_secs(3600);
    let id = start("follow-1");
    let bounds = Bounds {
        target: None,
        timeout: Duration::from_millis(1),
        writes: None,
    };
    assert_eq!(follow(&host, &id, "follow-1", &bounds, &|| false), End::TimedOut);
    assert_eq!(host.inspect(&id).unwrap().unwrap().status, "exited");
    // the folder grows while it runs
    let id = start("follow-2");
    std::fs::write(scratch.0.join("big"), "x".repeat(50_000)).unwrap();
    let bounds = Bounds {
        target: None,
        timeout: hour,
        writes: Some(Writes {
            folder: &scratch.0,
            most: 10_000,
        }),
    };
    assert_eq!(
        follow(&host, &id, "follow-2", &bounds, &|| false),
        End::NoRoom(NoRoom::Past)
    );
    assert_eq!(host.inspect(&id).unwrap().unwrap().status, "exited");
    let id = start("follow-3");
    let bounds = Bounds {
        target: None,
        timeout: hour,
        writes: None,
    };
    assert_eq!(follow(&host, &id, "follow-3", &bounds, &|| true), End::Cancelled);
    assert_eq!(host.inspect(&id).unwrap().unwrap().status, "exited", "stopped by it");
    // an engine that does not answer keeps neither Stop nor the time waiting
    let id = start("follow-slow");
    engine.slow(Duration::from_secs(20));
    let began = std::time::Instant::now();
    let soon = || began.elapsed() > Duration::from_millis(400);
    assert_eq!(follow(&host, &id, "follow-slow", &bounds, &soon), End::Cancelled);
    let short = Bounds {
        target: None,
        timeout: Duration::from_millis(400),
        writes: None,
    };
    assert_eq!(follow(&host, &id, "follow-slow", &short, &|| false), End::TimedOut);
    assert!(began.elapsed() < Duration::from_secs(5), "{:?}", began.elapsed());
    engine.slow(Duration::ZERO);
    engine.every_run_ends(3, "");
    let id = start("follow-4");
    assert_eq!(follow(&host, &id, "follow-4", &bounds, &|| false), End::Exited(Some(3)));
}

/// Runs past the count wait, are told how many are before them, and have their turn in the order they came; one that is
/// stopped while it waits leaves the line.
#[test]
fn runs_wait_in_line_in_the_order_they_came() {
    static LINE: Line = Line::new();
    static STOP: AtomicBool = AtomicBool::new(false);
    static WAITING: AtomicUsize = AtomicUsize::new(0);
    let never = || false;
    let first = LINE
        .turn(2, &never, &mut |_| panic!("it has its turn at once"))
        .unwrap();
    let second = LINE.turn(2, &never, &mut |_| panic!("so has the second")).unwrap();
    let order = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let wait = |name: &'static str, stopped: &'static (dyn Fn() -> bool + Sync)| {
        let order = std::sync::Arc::clone(&order);
        let before = WAITING.load(Ordering::SeqCst);
        let thread = std::thread::spawn(move || {
            let mut told = Vec::new();
            let turn = LINE.turn(2, &stopped, &mut |ahead| {
                told.push(ahead);
                WAITING.fetch_add(1, Ordering::SeqCst);
            });
            if turn.is_some() {
                lock(&order).push(name);
                std::thread::sleep(Duration::from_millis(50));
            }
            (turn.is_some(), told)
        });
        while WAITING.load(Ordering::SeqCst) == before {
            std::thread::sleep(Duration::from_millis(5));
        }
        thread
    };
    let third = wait("third", &|| false);
    let stopped = wait("stopped", &|| STOP.load(Ordering::SeqCst));
    let fourth = wait("fourth", &|| false);
    STOP.store(true, Ordering::SeqCst);
    assert_eq!(stopped.join().unwrap(), (false, vec![1]));
    // one that panics while it is told leaves the line as well
    let panicked = std::thread::spawn(|| LINE.turn(2, &|| false, &mut |_| panic!("told")).is_some());
    assert!(panicked.join().is_err());
    drop(first);
    let (had, told) = third.join().unwrap();
    assert!(had);
    assert_eq!(told, [0]);
    let (had, told) = fourth.join().unwrap();
    assert!(had);
    assert_eq!((told[0], *told.last().unwrap() < 2), (2, true), "{told:?}");
    assert_eq!(*lock(&order), ["third", "fourth"]);
    drop(second);
    assert!(LINE.turn(1, &never, &mut |_| ()).is_some(), "every turn was given back");
}

/// The sweep removes the containers and folders of agents' runs that nobody follows, and leaves a run that is followed, one
/// in a job's image that ended just now, and whatever another server on the machine made.
#[test]
fn the_sweep_removes_what_nobody_follows_and_nothing_else() {
    let scratch = crate::container_run::tree::tests::Scratch::new("sweep");
    let runtime = scratch.0.join("runtime");
    let another = scratch.0.join("another");
    let engine = FakeEngine::podman();
    let host = engine.host();
    for (name, whose, conversation) in [
        ("sweep-left", &runtime, Some("100")),
        ("sweep-followed", &runtime, Some("101")),
        ("sweep-job", &runtime, None),
        ("sweep-theirs", &another, Some("100")),
    ] {
        start_local(
            &host,
            &run(name, whose, "EX_ANN", conversation),
            &Hardening::default(),
            &|| false,
        )
        .unwrap();
    }
    follows("sweep-followed", Some("101"));
    for dir in [copies_dir(&runtime), super::agent::runs_dir(&runtime)] {
        for name in ["sweep-left", "sweep-followed"] {
            std::fs::create_dir_all(dir.join(name)).unwrap();
        }
    }
    assert_eq!(sweep(&[local(&engine, Engine::Podman)], &runtime), 1);
    let mut left: Vec<String> = engine.containers().into_values().map(|one| one.name).collect();
    left.sort();
    assert_eq!(left, ["sweep-followed", "sweep-job", "sweep-theirs"]);
    for dir in [copies_dir(&runtime), super::agent::runs_dir(&runtime)] {
        assert!(!dir.join("sweep-left").exists() && dir.join("sweep-followed").exists());
    }
    lock(followed()).remove("sweep-followed");
}

/// A run is found on the engine that has it.
#[test]
fn a_run_is_found_on_the_engine_that_has_it() {
    let (podman, docker) = (FakeEngine::podman(), FakeEngine::docker());
    start_local(
        &docker.host(),
        &run("found", Path::new("/r"), "EX_ANN", None),
        &Hardening::default(),
        &|| false,
    )
    .unwrap();
    let both = || vec![local(&podman, Engine::Podman), local(&docker, Engine::Docker)];
    let (engine, info) = find_container(both(), "found").unwrap().unwrap();
    assert_eq!((engine.engine, info.name.as_str()), (Engine::Docker, "found"));
    assert!(find_container(both(), "not-there").unwrap().is_none());
}

/// A disk is full for a run when it has few files left, whatever it has in bytes; and a slot has too many by how many its disk
/// lost while it was built in, with those of the builds before.
#[test]
fn files_run_out_as_bytes_do() {
    assert!(super::few_files(499_999, 60_000_000) && !super::few_files(500_000, 60_000_000));
    assert!(super::few_files(99_999, 1_000_000) && !super::few_files(100_000, 1_000_000));
    let scratch = crate::container_run::tree::tests::Scratch::new("files");
    let target = |files, lost: u64| super::Target {
        volume: "v".into(),
        most: 1,
        disk: Some(scratch.0.clone()),
        files,
        free_files: super::free_files(&scratch.0).map(|free| free + lost),
    };
    if super::free_files(&scratch.0).is_none() {
        return;
    }
    assert!(!target(0, 100_000).has_too_many());
    assert!(target(0, super::TARGET_FILES + 100_000).has_too_many());
    assert!(target(super::TARGET_FILES, 100_000).has_too_many());
    let engine = FakeEngine::docker();
    let id = start_local(
        &engine.host(),
        &run("many", &scratch.0, "EX_ANN", None),
        &Hardening::default(),
        &|| false,
    );
    let target = target(0, super::TARGET_FILES + 100_000);
    let bounds = Bounds {
        target: Some(&target),
        timeout: Duration::from_secs(30),
        writes: Some(Writes {
            folder: &scratch.0,
            most: 1,
        }),
    };
    let end = super::watch(
        &std::sync::Arc::new(engine.host()),
        &id.unwrap(),
        &bounds,
        &|| false,
        None,
    );
    assert_eq!(end, End::NoRoom(NoRoom::Target));
}

/// What a run writes where no walk meets it counts, and what cannot be measured, or not in time, is no small size.
#[test]
fn a_run_that_hides_what_it_writes_is_measured_or_stopped() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::Instant;
    let scratch = crate::container_run::tree::tests::Scratch::new("hides");
    let dir = scratch.0.join("run");
    std::fs::create_dir_all(dir.join("shut")).unwrap();
    let writes = |most| Writes { folder: &dir, most };
    let measured = |id: &str| writes(1 << 20).measured(id, Instant::now() + Duration::from_secs(30));
    assert_eq!(measured("no-container"), Some(Ok(())));
    assert_eq!(
        writes(1 << 20).measured("no-container", Instant::now()),
        None,
        "its time is over"
    );
    assert!(writes(u64::MAX).disk_full() && !writes(1).disk_full());
    std::fs::set_permissions(dir.join("shut"), std::fs::Permissions::from_mode(0o311)).unwrap();
    assert_eq!(measured("no-container"), Some(Err(NoRoom::Unmeasured)));
    std::fs::set_permissions(dir.join("shut"), std::fs::Permissions::from_mode(0o700)).unwrap();
    // a file with two names is one
    std::fs::write(dir.join("one"), [1; 700 << 10]).unwrap();
    std::fs::hard_link(dir.join("one"), dir.join("two")).unwrap();
    assert_eq!(measured("no-container"), Some(Ok(())));
    // a file taken out of its folder while it is open, by this very process
    let own = Path::new("/proc/self");
    if own.join("task").is_dir() {
        use std::os::unix::fs::MetadataExt;
        let file = std::fs::File::create(dir.join("gone")).unwrap();
        std::io::Write::write_all(&mut &file, &[1; 3 << 20]).unwrap();
        file.sync_all().unwrap();
        std::fs::remove_file(dir.join("gone")).unwrap();
        let (disk, inode) = (std::fs::metadata(&dir).unwrap().dev(), file.metadata().unwrap().ino());
        let (mut files, mut looked) = (std::collections::BTreeMap::new(), 0);
        let until = Instant::now() + Duration::from_secs(30);
        assert!(super::folder::taken_out(own, disk, &mut files, &mut looked, until).is_none());
        assert!(files.get(&inode).is_some_and(|bytes| *bytes >= 3 << 20), "{files:?}");
    }
    // a measurement that does not come back ends the run too
    let learned = super::Learned::new(super::MEASURING);
    assert_eq!(learned.room(), Ok(()));
    *lock(&learned.measuring) = Instant::now().checked_sub(Duration::from_secs(10));
    assert_eq!(learned.room(), Err(NoRoom::Unmeasured));
    // a build makes the machine slow by itself, and has longer
    let build = super::Learned::new(super::MEASURING_BUILD);
    *lock(&build.measuring) = *lock(&learned.measuring);
    assert_eq!(build.room(), Ok(()));
}

/// A folder whose container was not seen to end is left: by the run that drops it, and by a sweep until the engine it is on
/// says so.
#[test]
fn a_folder_is_deleted_only_once_its_container_ended() {
    let scratch = crate::container_run::tree::tests::Scratch::new("marked");
    let engine = FakeEngine::docker();
    let host = engine.host();
    let id = start_local(
        &host,
        &run("marked-1", &scratch.0, "EX_ANN", None),
        &Hardening::default(),
        &|| false,
    )
    .unwrap();
    let dir = scratch.0.join("marked-1");
    let copy = super::tree::TreeCopy::new(dir.clone(), 1024, "agent-run-disk-mb").unwrap();
    super::mark(&dir, Path::new("/fake/Docker"), "marked-1").unwrap();
    copy.hold(true);
    drop(copy);
    super::sweep_folders(&scratch.0, &[]);
    super::sweep_folders(&scratch.0, &[local(&engine, Engine::Docker)]);
    assert!(dir.exists(), "its container runs, or its engine does not say");
    // a mark that cannot be read is not the same as none
    let mark = super::mark_of(&dir);
    let written = std::fs::read(&mark).unwrap();
    std::fs::write(&mark, [0xff, 0xfe]).unwrap();
    super::sweep_folders(&scratch.0, &[local(&engine, Engine::Docker)]);
    assert!(dir.exists(), "which container writes it is not known");
    std::fs::write(&mark, written).unwrap();
    host.remove(&id).unwrap();
    super::sweep_folders(&scratch.0, &[local(&engine, Engine::Docker)]);
    assert_eq!(std::fs::read_dir(&scratch.0).unwrap().count(), 0, "with its mark");
}
