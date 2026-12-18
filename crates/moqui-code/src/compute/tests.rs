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

//! `EN-CONF` on the `PoC` process adapter (plan 15 §9, phase E0 exit), and the placement rules (D13).

use std::path::PathBuf;
use std::time::Duration;

use moqui_core::entity::EntityFacade;

use super::process::ProcessAdapter;
use super::{
    place, record_probe, AdapterError, Capabilities, Capacity, Collected, ComputeAdapter, EventKind, ExecSpec,
    HostKind, Limits, Need, PoolState, Probe, Recorded, Refusal, Role, SessionHandle, SessionSpec, StopOutcome,
    StorageHandle, StorageSpec, Tier,
};

const WAIT: Duration = Duration::from_secs(5);
const GRACE: Duration = Duration::from_millis(500);

fn dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("agent-code-compute-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn adapter(root: &std::path::Path) -> ProcessAdapter {
    ProcessAdapter::open(root, 8).unwrap().with_stop_grace(GRACE)
}

fn storage(allocation: &str) -> StorageSpec {
    StorageSpec {
        work_root_id: "wr_1".into(),
        allocation_id: allocation.into(),
        image_refs: vec!["sha256:aa".into()],
    }
}

fn sh(spawn: &str, script: &str) -> ExecSpec {
    ExecSpec {
        attempt: 1,
        spawn_id: spawn.into(),
        role: Role::Work,
        argv: vec!["/bin/sh".into(), "-c".into(), script.into()],
        env: vec![],
        cwd: ".".into(),
    }
}

fn session(adapter: &ProcessAdapter, allocation: &str, id: &str, generation: u64) -> (StorageHandle, SessionHandle) {
    let store = adapter.prepare(&storage(allocation)).unwrap();
    let handle = adapter.start(id, generation, &store, &SessionSpec::default()).unwrap();
    (store, handle)
}

fn stdout(events: &[super::Event]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::Stdout(text) => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// The pid runs the same process (not a zombie): a test-side copy of the adapter's check.
fn running(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|text| text.rfind(')').map(|at| text[at + 2..].starts_with('Z')))
        .is_some_and(|zombie| !zombie)
}

#[test]
fn en_conf_a_lost_reply_replays_and_changed_inputs_are_refused() {
    let root = dir("replay");
    let adapter = adapter(&root);
    let first = adapter.prepare(&storage("al_1")).unwrap();
    assert_eq!(adapter.prepare(&storage("al_1")).unwrap(), first, "prepare replays");
    let mut other = storage("al_1");
    other.image_refs = vec!["sha256:bb".into()];
    assert_eq!(adapter.prepare(&other), Err(AdapterError::Changed("al_1".into())));

    let spec = SessionSpec::default();
    let handle = adapter.start("se_1", 1, &first, &spec).unwrap();
    assert_eq!(
        adapter.start("se_1", 1, &first, &spec).unwrap(),
        handle,
        "start replays"
    );
    let changed = SessionSpec {
        env_allow: vec!["LANG".into()],
        ..SessionSpec::default()
    };
    assert!(matches!(
        adapter.start("se_1", 1, &first, &changed),
        Err(AdapterError::Changed(_))
    ));

    let exec = sh("sp_1", "echo one; echo two");
    let spawned = adapter.exec(&handle, &exec).unwrap();
    let pid = adapter.pid_of("sp_1").unwrap();
    adapter.wait(&handle, "sp_1", WAIT).unwrap();
    let again = adapter.exec(&handle, &exec).unwrap();
    assert_eq!(again.spawn_id, spawned.spawn_id);
    assert_eq!(adapter.pid_of("sp_1"), Some(pid), "the replay starts no second process");
    assert_eq!(again.cursor, 3, "two lines and the exit are committed");
    let mut changed = exec.clone();
    changed.argv[2] = "echo three".into();
    assert_eq!(
        adapter.exec(&handle, &changed),
        Err(AdapterError::Changed("sp_1".into()))
    );
    let events = adapter.read(&handle, "sp_1", 0).unwrap();
    assert_eq!(stdout(&events), ["one", "two"]);
    assert_eq!(events.last().unwrap().kind, EventKind::Exit(Some(0)));
}

#[test]
fn en_conf_mounts_cwd_and_limits_stay_inside_the_grant() {
    let root = dir("mounts");
    let adapter = adapter(&root);
    let store = adapter.prepare(&storage("al_1")).unwrap();
    std::fs::create_dir_all(store.root.join("src")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("/etc", store.root.join("escape")).unwrap();
    let mounts = |paths: &[&str]| SessionSpec {
        mounts: paths.iter().map(PathBuf::from).collect(),
        ..SessionSpec::default()
    };
    #[cfg(unix)]
    let bad_mounts = ["/etc", "..", "escape"];
    #[cfg(not(unix))]
    let bad_mounts = ["/etc", ".."];
    for bad in bad_mounts {
        assert!(
            matches!(
                adapter.start("se_1", 1, &store, &mounts(&[bad])),
                Err(AdapterError::Refused(_))
            ),
            "{bad}"
        );
    }
    let limited = SessionSpec {
        limits: Limits {
            memory_bytes: Some(1 << 30),
            ..Limits::default()
        },
        ..SessionSpec::default()
    };
    assert!(matches!(
        adapter.start("se_1", 1, &store, &limited),
        Err(AdapterError::Refused(_))
    ));
    let egress = SessionSpec {
        egress_required: true,
        ..SessionSpec::default()
    };
    assert!(matches!(
        adapter.start("se_1", 1, &store, &egress),
        Err(AdapterError::Refused(_))
    ));

    let handle = adapter.start("se_1", 1, &store, &mounts(&["src"])).unwrap();
    let mut outside = sh("sp_1", "pwd");
    outside.cwd = "escape".into();
    assert!(matches!(adapter.exec(&handle, &outside), Err(AdapterError::Refused(_))));
    let mut runner = sh("sp_2", "true");
    runner.role = Role::Runner;
    assert!(matches!(adapter.exec(&handle, &runner), Err(AdapterError::Refused(_))));
    let mut inside = sh("sp_3", "pwd");
    inside.cwd = "src".into();
    adapter.exec(&handle, &inside).unwrap();
    adapter.wait(&handle, "sp_3", WAIT).unwrap();
    let events = adapter.read(&handle, "sp_3", 0).unwrap();
    let pwd = PathBuf::from(&stdout(&events)[0]);
    assert_eq!(pwd, store.root.join("src").canonicalize().unwrap());
    assert!(matches!(
        adapter.prepare(&storage("../up")),
        Err(AdapterError::Refused(_))
    ));
}

#[test]
fn en_conf_a_stale_generation_is_refused_and_a_new_one_needs_a_stop_proof() {
    let root = dir("generation");
    let adapter = adapter(&root);
    let (store, old) = session(&adapter, "al_1", "se_1", 1);
    adapter.exec(&old, &sh("sp_1", "echo up; exec sleep 30")).unwrap();
    assert!(
        matches!(
            adapter.start("se_1", 2, &store, &SessionSpec::default()),
            Err(AdapterError::Refused(_))
        ),
        "generation 1 has no stop proof yet"
    );
    let StopOutcome::Proven(proof) = adapter.stop(&old, GRACE).unwrap() else {
        panic!("the live child stops with proof")
    };
    assert_eq!((proof.generation, proof.allocation_id.as_str()), (1, "al_1"));
    let pid = proof.pids[0];
    assert!(!running(pid));
    let new = adapter.start("se_1", 2, &store, &SessionSpec::default()).unwrap();
    assert_eq!(new.generation, 2);
    assert_eq!(
        adapter.start("se_1", 1, &store, &SessionSpec::default()),
        Err(AdapterError::Stale { have: 2, got: 1 })
    );
    assert_eq!(
        adapter.exec(&old, &sh("sp_2", "true")),
        Err(AdapterError::Stale { have: 2, got: 1 })
    );
    assert_eq!(
        adapter.read(&old, "sp_1", 0),
        Err(AdapterError::Stale { have: 2, got: 1 })
    );
    assert_eq!(adapter.stop(&old, GRACE), Err(AdapterError::Stale { have: 2, got: 1 }));
    let future = SessionHandle {
        generation: 3,
        ..new.clone()
    };
    assert!(matches!(
        adapter.exec(&future, &sh("sp_3", "true")),
        Err(AdapterError::Unknown(_))
    ));
}

#[test]
fn en_conf_a_host_restart_leaves_an_uncertain_spawn_that_is_settled_and_stopped_exactly() {
    let root = dir("restart");
    let first = adapter(&root);
    let (_, handle) = session(&first, "al_1", "se_1", 1);
    first.exec(&handle, &sh("sp_1", "echo up; exec sleep 30")).unwrap();
    // wait for the first line only: the process keeps running
    first.wait(&handle, "sp_1", Duration::from_millis(300)).unwrap();
    assert_eq!(stdout(&first.read(&handle, "sp_1", 0).unwrap()), ["up"]);
    let pid = first.pid_of("sp_1").unwrap();
    first.crash();
    assert!(running(pid), "the crash leaves the child running");

    let second = adapter(&root);
    // replay attach: the committed events are there; a cursor past them is refused
    let events = second.read(&handle, "sp_1", 0).unwrap();
    assert_eq!(stdout(&events), ["up"]);
    assert!(second.read(&handle, "sp_1", 1).unwrap().is_empty());
    assert!(matches!(second.read(&handle, "sp_1", 5), Err(AdapterError::Refused(_))));
    assert_eq!(second.stats(&handle).unwrap().running, 1);
    // settle the uncertain spawn before a new one
    assert_eq!(
        second.exec(&handle, &sh("sp_2", "true")),
        Err(AdapterError::Unsettled("sp_1".into()))
    );
    second.settle(&handle, "sp_1").unwrap();
    assert!(!running(pid), "settle stops the exact process");
    assert_eq!(second.read(&handle, "sp_1", 1).unwrap()[0].kind, EventKind::Lost);
    second.exec(&handle, &sh("sp_2", "exec sleep 30")).unwrap();
    let pid2 = second.pid_of("sp_2").unwrap();
    second.crash();

    // a second restart: stop proves the leftover gone, and a replayed stop gives the same proof
    let third = adapter(&root);
    let StopOutcome::Proven(proof) = third.stop(&handle, GRACE).unwrap() else {
        panic!("the leftover stops with proof")
    };
    assert_eq!(proof.pids, vec![pid2]);
    assert!(!running(pid2));
    assert_eq!(third.stop(&handle, GRACE).unwrap(), StopOutcome::Proven(proof));
    assert_eq!(third.stats(&handle).unwrap().running, 0);
}

#[test]
fn en_conf_collect_fences_and_removes_orphans_and_keeps_the_recorded_generation() {
    let root = dir("collect");
    let adapter = adapter(&root);
    let (_, kept) = session(&adapter, "al_a", "se_a", 1);
    let (store_b, orphan) = session(&adapter, "al_b", "se_b", 1);
    adapter.exec(&kept, &sh("sp_a", "exec sleep 30")).unwrap();
    adapter.exec(&orphan, &sh("sp_b", "exec sleep 30")).unwrap();
    let (pid_a, pid_b) = (adapter.pid_of("sp_a").unwrap(), adapter.pid_of("sp_b").unwrap());
    std::fs::create_dir_all(root.join("storage").join("stray")).unwrap();
    let mut out = adapter.collect(&[
        Recorded {
            allocation_id: "al_a".into(),
            generation: Some(1),
        },
        Recorded {
            allocation_id: "al_c".into(),
            generation: None,
        },
    ]);
    out.sort_by_key(|c| format!("{c:?}"));
    assert_eq!(
        out,
        vec![
            Collected::Absent("al_c".into()),
            Collected::Removed("al_b".into()),
            Collected::Removed("stray".into()),
        ]
    );
    assert!(running(pid_a), "the recorded generation keeps running");
    assert!(!running(pid_b), "the orphan is stopped before its storage goes");
    assert!(!store_b.root.exists());
    assert!(matches!(
        adapter.read(&orphan, "sp_b", 0),
        Err(AdapterError::Unknown(_))
    ));
    // a recorded allocation whose session is not live any more: the session is fenced, the storage stays
    let out = adapter.collect(&[Recorded {
        allocation_id: "al_a".into(),
        generation: None,
    }]);
    assert!(out.is_empty(), "{out:?}");
    assert!(!running(pid_a));
    assert!(matches!(adapter.stop(&kept, GRACE).unwrap(), StopOutcome::Proven(_)));
}

fn qualified(tier: Tier) -> Probe {
    Probe {
        host_kind: HostKind::Pod,
        capabilities: Capabilities {
            tier,
            roles_separate_uid: true,
            egress_enforced: true,
            memory_limit: true,
            cpu_limit: true,
            pid_limit: true,
            disk_quota: false,
            snapshot: false,
            fork: false,
            gpu: false,
            kvm: false,
            devices_android: false,
            devices_ios: false,
            arch: "x86_64".into(),
            os: "linux".into(),
        },
        capacity: Capacity {
            sessions_max: 2,
            sessions_used: 0,
        },
        qualification_id: Some("q1".into()),
        facts_digest: "d1".into(),
        probed_at_ms: 1_000_000,
    }
}

#[test]
fn placement_refuses_t0_a_lower_tier_stale_or_changed_facts_and_missing_controls() {
    let root = dir("place");
    let poc = adapter(&root).probe();
    assert_eq!(poc.capabilities.tier, Tier::T0);
    let need = Need {
        min_tier: Tier::T1,
        limits: Limits::default(),
        egress_required: false,
        qualified_digest: Some(poc.facts_digest.clone()),
    };
    assert_eq!(place(&poc, &need, poc.probed_at_ms), Err(Refusal::NoSandbox));

    let now = 1_000_000 + 1000;
    let mut need = Need {
        min_tier: Tier::T2,
        limits: Limits::default(),
        egress_required: true,
        qualified_digest: Some("d1".into()),
    };
    assert_eq!(place(&qualified(Tier::T2), &need, now), Ok(Tier::T2));
    need.min_tier = Tier::default_min(true);
    assert_eq!(
        place(&qualified(Tier::T2), &need, now),
        Err(Refusal::BelowTier {
            need: Tier::T4,
            have: Tier::T2
        })
    );
    need.min_tier = Tier::T2;
    let mut probe = qualified(Tier::T3);
    probe.qualification_id = None;
    assert_eq!(place(&probe, &need, now), Err(Refusal::Unqualified));
    assert_eq!(
        place(&qualified(Tier::T3), &need, now + 3_600_000),
        Err(Refusal::StaleProbe)
    );
    let mut probe = qualified(Tier::T3);
    probe.facts_digest = "d2".into();
    assert_eq!(place(&probe, &need, now), Err(Refusal::FactsChanged));
    need.limits.disk_bytes = Some(1 << 30);
    assert_eq!(
        place(&qualified(Tier::T3), &need, now),
        Err(Refusal::Missing("disk_quota"))
    );
    need.limits.disk_bytes = None;
    let mut probe = qualified(Tier::T3);
    probe.capacity.sessions_used = 2;
    assert_eq!(place(&probe, &need, now), Err(Refusal::Full));
}

fn facade() -> EntityFacade {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/agent-code/entity");
    moqui_core::testing::open_groups_with_components("logging", &[dir])
}

#[test]
fn a_changed_fact_withdraws_a_qualified_pool_until_it_qualifies_again() {
    let facade = facade();
    let mut probe = qualified(Tier::T2);
    probe.probed_at_ms = crate::support::now_millis();
    assert_eq!(record_probe(&facade, "pool_1", "m1", &probe).unwrap(), PoolState::Ready);
    assert_eq!(record_probe(&facade, "pool_1", "m1", &probe).unwrap(), PoolState::Ready);
    probe.facts_digest = "d2".into();
    assert_eq!(
        record_probe(&facade, "pool_1", "m1", &probe).unwrap(),
        PoolState::Withdrawn
    );
    probe.facts_digest = "d1".into();
    assert_eq!(
        record_probe(&facade, "pool_1", "m1", &probe).unwrap(),
        PoolState::Withdrawn,
        "facts that come back do not undo a withdraw"
    );
    probe.qualification_id = Some("q2".into());
    probe.facts_digest = "d3".into();
    assert_eq!(record_probe(&facade, "pool_1", "m1", &probe).unwrap(), PoolState::Ready);
    let row = facade
        .find(super::POOL)
        .unwrap()
        .eq("poolId", moqui_lib::object::Value::string("pool_1"))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(crate::support::text_of(&row, "tierEnumId").as_deref(), Some("AgtiT2"));
    assert_eq!(crate::support::text_of(&row, "factsDigest").as_deref(), Some("d3"));
}

#[test]
fn the_event_log_stops_at_its_limit_and_still_records_the_exit() {
    let root = dir("truncate");
    let adapter = ProcessAdapter::open(&root, 8).unwrap().with_event_bytes(1024 + 200);
    let (_, handle) = session(&adapter, "al_1", "se_1", 1);
    adapter
        .exec(
            &handle,
            &sh("sp_1", "i=0; while [ $i -lt 50 ]; do echo line-$i; i=$((i+1)); done"),
        )
        .unwrap();
    adapter.wait(&handle, "sp_1", WAIT).unwrap();
    let events = adapter.read(&handle, "sp_1", 0).unwrap();
    let kinds: Vec<&EventKind> = events.iter().map(|e| &e.kind).collect();
    assert!(stdout(&events).len() < 50, "{kinds:?}");
    assert_eq!(kinds.iter().filter(|k| ***k == EventKind::Truncated).count(), 1);
    assert_eq!(*kinds.last().unwrap(), &EventKind::Exit(Some(0)));
    assert!(std::fs::metadata(root.join("events/sp_1.jsonl")).unwrap().len() <= 1024 + 200);
    // the seq numbers have no gaps
    assert!(events.iter().enumerate().all(|(n, e)| e.seq == n as u64 + 1));
}
