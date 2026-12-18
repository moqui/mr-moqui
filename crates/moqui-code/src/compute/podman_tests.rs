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

//! The Podman adapter (plan 15 §2, IP-2.8). The ID map and path rules run everywhere. The fixture runs only when
//! rootless Podman and the role image (`MOQUI_PODMAN_IMAGE`, default `localhost/moqui-session:poc`) are present.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde_json::json;

use super::podman::{container_name, pool_rows, HostFacts, PodmanAdapter, PodmanConfig, Slot};
use super::{
    AdapterError, Collected, ComputeAdapter, EventKind, ExecSpec, HostKind, Limits, Recorded, Role, SessionHandle,
    SessionSpec, StopOutcome, StorageSpec, Tier,
};

const WAIT: Duration = Duration::from_secs(30);
const GRACE: Duration = Duration::from_secs(1);

#[test]
fn slots_give_each_role_and_allocation_its_own_ids() {
    let a = Slot(0);
    let b = Slot(1);
    assert_eq!(
        a.id_flags(Role::Agent),
        vec![
            "--uidmap=0:1:2048",
            "--uidmap=65534:2049:1",
            "--gidmap=0:1:1003",
            "--gidmap=1003:4099:1",
            "--gidmap=1004:1005:1044",
            "--gidmap=65534:2049:1",
        ]
    );
    assert_eq!(a.id_flags(Role::Work)[0], "--uidmap=0:2050:2048");
    assert_eq!(b.id_flags(Role::Agent)[0], "--uidmap=0:4100:2048");
    assert_eq!(a.shared(), 4099);
    assert_eq!(b.shared(), 8198);
    // the last slot of a 65536 range stays inside it
    let facts = HostFacts {
        version: "5.4.0".into(),
        rootless: true,
        cgroup_v2: true,
        controllers: vec!["cpu".into(), "memory".into(), "pids".into()],
        sub_ids: 65536,
    };
    assert_eq!(facts.slots(), 15);
    assert!(Slot(facts.slots() - 1).shared() <= 65536);
    assert_eq!(facts.refusal(), None);
}

#[test]
fn host_facts_come_from_podman_info() {
    let info = json!({
        "version": {"Version": "6.1.4"},
        "host": {
            "security": {"rootless": true},
            "cgroupVersion": "v2",
            "cgroupControllers": ["cpu", "io", "memory", "pids"],
            "idMappings": {
                "uidmap": [{"container_id": 0, "host_id": 1000, "size": 1}, {"container_id": 1, "host_id": 524288, "size": 65536}],
                "gidmap": [{"container_id": 0, "host_id": 1000, "size": 1}, {"container_id": 1, "host_id": 524288, "size": 4096}]
            }
        }
    });
    let facts = HostFacts::parse(&info);
    assert_eq!(facts.version, "6.1.4");
    assert!(facts.rootless && facts.cgroup_v2);
    assert_eq!(facts.sub_ids, 4096);
    assert_eq!(facts.slots(), 0);
    assert!(facts.refusal().unwrap().contains("slot"));
    let old = HostFacts {
        version: "4.9.3".into(),
        ..facts.clone()
    };
    assert!(old.refusal().unwrap().contains("older"));
    let rootful = HostFacts {
        rootless: false,
        sub_ids: 65536,
        ..facts
    };
    assert_eq!(rootful.refusal().unwrap(), "podman is not rootless");
}

#[test]
fn names_carry_session_generation_and_role() {
    assert_eq!(container_name("s1", 3, Role::Work), "mq-s1-g3-work");
    assert_eq!(container_name("s1", 3, Role::Agent), "mq-s1-g3-agent");
}

#[test]
fn pool_rows_come_from_podman_ps_json() {
    let list = json!([
        {"Names": ["mq-s1-g2-agent"], "Labels": {"moqui.pool": "p", "moqui.allocation": "al1", "moqui.generation": "2"}},
        {"Names": ["other"], "Labels": {"moqui.pool": "p"}},
        {"Names": ["mq-s1-gx-work"], "Labels": {"moqui.allocation": "al1", "moqui.generation": "x"}}
    ]);
    assert_eq!(
        pool_rows(&list),
        vec![("mq-s1-g2-agent".to_string(), "al1".to_string(), 2)]
    );
    assert!(pool_rows(&json!(null)).is_empty());
}

fn image() -> String {
    std::env::var("MOQUI_PODMAN_IMAGE").unwrap_or_else(|_| "localhost/moqui-session:poc".into())
}

/// Rootless Podman with the role image, or `None` (the fixture is skipped).
fn fixture(name: &str) -> Option<(PathBuf, PodmanAdapter)> {
    // limit: podman.call (one probe of the test host)
    let found = Command::new("podman")
        .args(["image", "exists", &image()])
        .env("TMPDIR", "/tmp")
        .status();
    if !found.is_ok_and(|s| s.success()) {
        eprintln!("skipped: no podman or no image {}", image());
        return None;
    }
    let root = std::env::temp_dir().join(format!("agent-code-podman-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let mut config = PodmanConfig::new(&format!("test-{name}-{}", std::process::id()), &image());
    config.max_sessions = 4;
    match PodmanAdapter::open(&root, config) {
        Ok(adapter) => Some((root, adapter)),
        Err(err) => {
            eprintln!("skipped: {err}");
            None
        }
    }
}

fn spec(allocation: &str) -> StorageSpec {
    StorageSpec {
        work_root_id: "wr_1".into(),
        allocation_id: allocation.into(),
        image_refs: vec![image()],
    }
}

fn sh(spawn: &str, role: Role, script: &str) -> ExecSpec {
    ExecSpec {
        attempt: 1,
        spawn_id: spawn.into(),
        role,
        argv: vec!["/bin/sh".into(), "-c".into(), script.into()],
        env: vec![("GREETING".into(), "hello".into())],
        cwd: ".".into(),
    }
}

fn run(
    adapter: &PodmanAdapter,
    session: &SessionHandle,
    spawn: &str,
    role: Role,
    script: &str,
) -> (Vec<String>, Option<i32>) {
    adapter.exec(session, &sh(spawn, role, script)).unwrap();
    adapter.wait(session, spawn, WAIT).unwrap();
    let events = adapter.read(session, spawn, 0).unwrap();
    let mut lines = Vec::new();
    let mut code = None;
    for event in events {
        match event.kind {
            EventKind::Stdout(text) => lines.push(text),
            EventKind::Exit(c) => code = c,
            _ => {}
        }
    }
    (lines, code)
}

/// The host UID of a process.
fn host_uid(pid: u32) -> u32 {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    status
        .lines()
        .find_map(|l| l.strip_prefix("Uid:"))
        .and_then(|rest| rest.split_whitespace().next())
        .and_then(|uid| uid.parse().ok())
        .unwrap()
}

fn cleanup(adapter: &PodmanAdapter, root: &Path) {
    let _ = adapter.collect(&[]);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn podman_roles_are_separate_and_stop_with_proof() {
    let Some((root, adapter)) = fixture("roles") else {
        return;
    };
    let probe = adapter.probe();
    assert_eq!(probe.host_kind, HostKind::Pod);
    assert_eq!(probe.capabilities.tier, Tier::T2);
    assert!(probe.capabilities.roles_separate_uid && probe.capabilities.memory_limit);
    assert_eq!(probe.qualification_id, None);

    let store = adapter.prepare(&spec("al1")).unwrap();
    assert_eq!(adapter.prepare(&spec("al1")).unwrap(), store);
    let limits = Limits {
        memory_bytes: Some(256 * 1024 * 1024),
        cpu_millis: Some(500),
        pids: Some(64),
        disk_bytes: None,
    };
    let session_spec = SessionSpec {
        limits: limits.clone(),
        ..SessionSpec::default()
    };
    let refused = adapter.start(
        "s1",
        1,
        &store,
        &SessionSpec {
            limits: Limits {
                disk_bytes: Some(1),
                ..limits
            },
            ..SessionSpec::default()
        },
    );
    assert!(matches!(refused, Err(AdapterError::Refused(_))));
    let handle = adapter.start("s1", 1, &store, &session_spec).unwrap();
    // replay gives the same handle
    assert_eq!(adapter.start("s1", 1, &store, &session_spec).unwrap(), handle);

    // the two roles: own container UIDs, the shared group, the env, network none, only their own processes
    let (agent, code) = run(
        &adapter,
        &handle,
        "sp1",
        Role::Agent,
        "id -u; id -g; echo $GREETING; ls /sys/class/net; echo from-agent > a.txt; ls /proc | grep -c '^[0-9]'",
    );
    assert_eq!(code, Some(0), "{agent:?}");
    assert_eq!(agent[..4], ["1001", "1003", "hello", "lo"]);
    let procs: u32 = agent[4].parse().unwrap();
    assert!(procs <= 4, "the agent sees {procs} processes");
    let (work, code) = run(
        &adapter,
        &handle,
        "sp2",
        Role::Work,
        "id -u; cat a.txt; echo from-work >> a.txt; mkdir -p sub; echo w > sub/w.txt; cat /proc/1/cmdline | tr '\\0' ' '",
    );
    assert_eq!(code, Some(0), "{work:?}");
    assert_eq!(work[..2], ["1002", "from-agent"]);
    assert!(work[2].starts_with("sleep"), "{work:?}");
    let (back, code) = run(
        &adapter,
        &handle,
        "sp3",
        Role::Agent,
        "cat a.txt sub/w.txt; touch /etc/x 2>&1 || true",
    );
    assert_eq!(code, Some(0));
    assert_eq!(back[..3], ["from-agent", "from-work", "w"]);
    assert!(back[3].contains("Read-only"), "{back:?}");
    // the agent cannot reach the work container's processes: a kill of its sleep fails
    let (kill, _) = run(&adapter, &handle, "sp4", Role::Agent, "kill -0 1 && echo own-init");
    assert_eq!(kill, ["own-init"]);

    // separate host UIDs
    let agent_pid = adapter.role_pid(&handle, Role::Agent).unwrap();
    let work_pid = adapter.role_pid(&handle, Role::Work).unwrap();
    let (agent_uid, work_uid) = (host_uid(agent_pid), host_uid(work_pid));
    assert_ne!(agent_uid, work_uid);
    let me = rustix::process::getuid().as_raw();
    assert!(agent_uid != me && work_uid != me);

    let stats = adapter.stats(&handle).unwrap();
    assert!(stats.rss_bytes > 0);
    assert_eq!(stats.oom_events, 0);

    // stop: the containers are removed with proof; a replay gives the same proof
    let StopOutcome::Proven(proof) = adapter.stop(&handle, GRACE).unwrap() else {
        panic!("the stop is not proven");
    };
    assert_eq!(proof.method, "oci-removed");
    assert!(proof.pids.contains(&agent_pid) && proof.pids.contains(&work_pid));
    assert!(!Path::new(&format!("/proc/{agent_pid}")).exists());
    let StopOutcome::Proven(again) = adapter.stop(&handle, GRACE).unwrap() else {
        panic!("the replayed stop is not proven");
    };
    assert_eq!(again.pids, proof.pids);
    assert!(adapter.exec(&handle, &sh("sp5", Role::Agent, "true")).is_err());

    // generation 2 on the same workspace still reads the files of generation 1
    let next = adapter.start("s1", 2, &store, &session_spec).unwrap();
    let (lines, code) = run(&adapter, &next, "sp6", Role::Work, "cat sub/w.txt");
    assert_eq!((lines, code), (vec!["w".to_string()], Some(0)));
    assert!(matches!(
        adapter.start("s1", 1, &store, &session_spec),
        Err(AdapterError::Stale { .. })
    ));

    // collect: generation 2 is the recorded live one and stays; then nothing is recorded and all goes
    let kept = adapter.collect(&[Recorded {
        allocation_id: "al1".into(),
        generation: Some(2),
    }]);
    assert!(kept.is_empty(), "{kept:?}");
    let next_pid = adapter.role_pid(&next, Role::Agent).unwrap();
    assert!(Path::new(&format!("/proc/{next_pid}")).exists());
    let removed = adapter.collect(&[]);
    assert_eq!(removed, vec![Collected::Removed("al1".into())]);
    assert!(!store.root.exists());
    assert!(!Path::new(&format!("/proc/{next_pid}")).exists());
    cleanup(&adapter, &root);
}

#[test]
fn podman_collect_removes_unrecorded_containers() {
    let Some((root, adapter)) = fixture("collect") else {
        return;
    };
    let one = adapter.prepare(&spec("al1")).unwrap();
    let two = adapter.prepare(&spec("al2")).unwrap();
    let h1 = adapter.start("c1", 1, &one, &SessionSpec::default()).unwrap();
    let h2 = adapter.start("c2", 1, &two, &SessionSpec::default()).unwrap();
    // two allocations: different host UIDs for the same role
    let a1 = host_uid(adapter.role_pid(&h1, Role::Agent).unwrap());
    let a2 = host_uid(adapter.role_pid(&h2, Role::Agent).unwrap());
    assert_ne!(a1, a2);
    let out = adapter.collect(&[
        Recorded {
            allocation_id: "al1".into(),
            generation: Some(1),
        },
        Recorded {
            allocation_id: "al9".into(),
            generation: None,
        },
    ]);
    assert!(out.contains(&Collected::Removed("al2".into())), "{out:?}");
    assert!(out.contains(&Collected::Absent("al9".into())), "{out:?}");
    assert!(adapter.role_pid(&h2, Role::Agent).is_err());
    assert!(adapter.role_pid(&h1, Role::Agent).is_ok());
    // the freed slot is given again
    let three = adapter.prepare(&spec("al3")).unwrap();
    let h3 = adapter.start("c3", 1, &three, &SessionSpec::default()).unwrap();
    assert_eq!(host_uid(adapter.role_pid(&h3, Role::Agent).unwrap()), a2);
    cleanup(&adapter, &root);
    assert!(adapter.role_pid(&h1, Role::Agent).is_err());
}

/// Start a session with the default spec on a fresh allocation.
fn started(adapter: &PodmanAdapter, allocation: &str, session: &str) -> (super::StorageHandle, SessionHandle) {
    let store = adapter.prepare(&spec(allocation)).unwrap();
    let handle = adapter.start(session, 1, &store, &SessionSpec::default()).unwrap();
    (store, handle)
}

#[test]
fn en_conf_podman_restart_settles_and_stops_exactly() {
    let Some((root, adapter)) = fixture("restart") else {
        return;
    };
    let (store, handle) = started(&adapter, "al1", "e1");
    // a lost reply replays; another digest is refused
    let long = sh("sp1", Role::Work, "echo up; exec sleep 300");
    let first = adapter.exec(&handle, &long).unwrap();
    assert_eq!(adapter.exec(&handle, &long).unwrap(), first);
    let changed = sh("sp1", Role::Work, "echo other");
    assert!(matches!(adapter.exec(&handle, &changed), Err(AdapterError::Changed(_))));
    // the host restarts with the spawn running
    adapter.crash();
    let mut config = PodmanConfig::new(&format!("test-restart-{}", std::process::id()), &image());
    config.max_sessions = 4;
    let adapter = PodmanAdapter::open(&root, config).unwrap();
    assert!(matches!(
        adapter.exec(&handle, &sh("sp2", Role::Agent, "true")),
        Err(AdapterError::Unsettled(_))
    ));
    // a cursor past the committed end is refused; a stale generation is refused
    assert!(adapter.read(&handle, "sp1", 99).is_err());
    let stale = SessionHandle {
        generation: 0,
        ..handle.clone()
    };
    assert!(matches!(adapter.stop(&stale, GRACE), Err(AdapterError::Stale { .. })));
    adapter.settle(&handle, "sp1").unwrap();
    let events = adapter.read(&handle, "sp1", 0).unwrap();
    assert!(events.iter().any(|e| e.kind == EventKind::Lost), "{events:?}");
    // the role containers survived the restart; the stop removes them with proof
    let pid = adapter.role_pid(&handle, Role::Work).unwrap();
    let StopOutcome::Proven(proof) = adapter.stop(&handle, GRACE).unwrap() else {
        panic!("the stop is not proven");
    };
    assert!(proof.pids.contains(&pid));
    assert!(!Path::new(&format!("/proc/{pid}")).exists());
    assert!(store.root.exists());
    cleanup(&adapter, &root);
}

#[test]
fn en_conf_podman_mounts_limit_what_the_roles_reach() {
    let Some((root, adapter)) = fixture("mounts") else {
        return;
    };
    let store = adapter.prepare(&spec("al1")).unwrap();
    std::fs::create_dir(store.root.join("src")).unwrap();
    std::fs::create_dir(store.root.join("secret")).unwrap();
    let mounted = SessionSpec {
        mounts: vec![PathBuf::from("src")],
        ..SessionSpec::default()
    };
    // a mount outside the storage is refused
    let outside = SessionSpec {
        mounts: vec![root.clone()],
        ..SessionSpec::default()
    };
    assert!(adapter.start("m0", 1, &store, &outside).is_err());
    let handle = adapter.start("m1", 1, &store, &mounted).unwrap();
    let mut inside = sh("sp1", Role::Work, "ls /work; pwd");
    inside.cwd = "src".into();
    adapter.exec(&handle, &inside).unwrap();
    adapter.wait(&handle, "sp1", WAIT).unwrap();
    let lines: Vec<String> = adapter
        .read(&handle, "sp1", 0)
        .unwrap()
        .into_iter()
        .filter_map(|e| match e.kind {
            EventKind::Stdout(text) => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(lines, ["src", "/work/src"]);
    // a cwd outside the mounts, or with .., is refused before podman runs
    let mut secret = sh("sp2", Role::Work, "true");
    secret.cwd = "secret".into();
    assert!(matches!(adapter.exec(&handle, &secret), Err(AdapterError::Refused(_))));
    let mut up = sh("sp3", Role::Work, "true");
    up.cwd = "src/../secret".into();
    assert!(matches!(adapter.exec(&handle, &up), Err(AdapterError::Refused(_))));
    cleanup(&adapter, &root);
}

#[test]
fn en_conf_podman_collect_removes_a_container_with_no_record() {
    let Some((root, adapter)) = fixture("orphan") else {
        return;
    };
    let pool = format!("test-orphan-{}", std::process::id());
    let name = format!("mq-o9-g1-agent-{}", std::process::id());
    // a crash between podman run and the journal write leaves a labeled container
    let made = Command::new("podman")
        .args([
            "run",
            "--detach",
            "--name",
            &name,
            "--network=none",
            &format!("--label=moqui.pool={pool}"),
            "--label=moqui.allocation=al9",
            "--label=moqui.generation=1",
            &image(),
            "sleep",
            "infinity",
        ])
        .env("TMPDIR", "/tmp")
        .status()
        .unwrap();
    assert!(made.success());
    let out = adapter.collect(&[]);
    assert!(out.is_empty(), "{out:?}");
    let exists = Command::new("podman")
        .args(["container", "exists", &name])
        .env("TMPDIR", "/tmp")
        .status()
        .unwrap();
    assert!(!exists.success(), "the orphan container is still there");
    cleanup(&adapter, &root);
}

#[test]
fn en_tier_podman_roles_have_no_route_host_path_or_ambient_secret() {
    let Some((root, adapter)) = fixture("tier") else {
        return;
    };
    let (_, one) = started(&adapter, "al1", "t1");
    let (_, two) = started(&adapter, "al2", "t2");
    std::env::set_var("MOQUI_TEST_AMBIENT_SECRET", "x");
    let (lines, code) = run(
        &adapter,
        &one,
        "sp1",
        Role::Work,
        "tail -n +2 /proc/net/route | wc -l; test -e /home/user && echo home; env | cut -d= -f1 | sort | tr '\\n' ' '; echo; \
         ls /work; touch /usr/x 2>/dev/null || echo ro; cat /proc/self/status | grep CapEff",
    );
    std::env::remove_var("MOQUI_TEST_AMBIENT_SECRET");
    assert_eq!(code, Some(0), "{lines:?}");
    assert_eq!(lines[0].trim(), "0", "a route exists: {lines:?}");
    assert!(!lines.contains(&"home".to_string()), "{lines:?}");
    assert!(!lines[1].contains("MOQUI_TEST_AMBIENT_SECRET"), "{lines:?}");
    assert!(lines[1].contains("GREETING"), "{lines:?}");
    assert!(lines.contains(&"ro".to_string()), "{lines:?}");
    assert!(lines.iter().any(|l| l.ends_with("0000000000000000")), "{lines:?}");
    // the other session's workspace and processes are out of reach
    run(&adapter, &two, "sp2", Role::Agent, "echo peer > peer.txt");
    let (lines, _) = run(
        &adapter,
        &one,
        "sp3",
        Role::Agent,
        "ls /work; ps -e 2>/dev/null | wc -l; ls /proc | grep -c '^[0-9]'",
    );
    assert!(!lines.iter().any(|l| l.contains("peer")), "{lines:?}");
    let procs: u32 = lines.last().unwrap().trim().parse().unwrap();
    assert!(procs <= 4, "{lines:?}");
    cleanup(&adapter, &root);
}

#[test]
fn en_oom_a_work_build_over_its_limit_is_killed_and_the_rest_stays_up() {
    let Some((root, adapter)) = fixture("oom") else {
        return;
    };
    let store = adapter.prepare(&spec("al1")).unwrap();
    let limited = SessionSpec {
        limits: Limits {
            memory_bytes: Some(64 * 1024 * 1024),
            ..Limits::default()
        },
        ..SessionSpec::default()
    };
    let handle = adapter.start("o1", 1, &store, &limited).unwrap();
    // 2× the limit: tail -n keeps the one unterminated line in memory
    let (_, code) = run(
        &adapter,
        &handle,
        "sp1",
        Role::Work,
        "head -c 134217728 /dev/zero | tail -n 1 >/dev/null",
    );
    assert_ne!(code, Some(0));
    let stats = adapter.stats(&handle).unwrap();
    assert!(stats.oom_events >= 1, "{stats:?}");
    // the adapter, the agent role and this test process stay up
    let (lines, code) = run(&adapter, &handle, "sp2", Role::Agent, "echo alive");
    assert_eq!((lines, code), (vec!["alive".to_string()], Some(0)));
    assert!(matches!(adapter.stop(&handle, GRACE).unwrap(), StopOutcome::Proven(_)));
    cleanup(&adapter, &root);
}
