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
use std::path::Path;

use moqui_git::ci::driver::docker::Engine;
use moqui_lib::docker::fake::FakeEngine;

use super::{
    any_moqui, now, read, record_file, sweep, take, with_moqui, write, Owner, Record, Slot, Stamps, KEPT_UNUSED,
    LABEL_RUNTIME_DIR,
};
use crate::container_run::clean;
use crate::container_run::tests::local;
use crate::container_run::tree::tests::Scratch;

const MR: &str = "/work/mr-moqui";
const GB: u64 = 1024 * 1024 * 1024;

fn owner<'a>(user: &'a str, root: &'a str) -> Owner<'a> {
    Owner {
        user,
        root: Path::new(root),
    }
}

/// A slot that `user` built in `ago` seconds ago, with the `moqui` of `moqui`.
fn used(engine: &FakeEngine, runtime: &Path, user: &str, ago: u64, moqui: Option<&str>) -> String {
    let slot = taken(engine, runtime, user, 100).unwrap();
    let record = Record {
        used: now() - ago,
        moqui: moqui.map(str::to_string),
        ..Record::default()
    };
    write(&record_file(runtime, &slot.volume), &record).unwrap();
    slot.volume.clone()
}

fn taken(engine: &FakeEngine, runtime: &Path, user: &str, most: usize) -> Option<Slot> {
    take(&local(engine, Engine::Docker), runtime, owner(user, MR), most).unwrap()
}

/// A person gets their own slot back for the same repository, and never another person's, nor theirs of another repository.
#[test]
fn a_slot_is_one_persons_for_one_repository() {
    let scratch = Scratch::new("slots-own");
    let engine = FakeEngine::docker();
    let volume = used(&engine, &scratch.0, "EX_ANN", 10, None);
    assert_eq!(taken(&engine, &scratch.0, "EX_ANN", 100).unwrap().volume, volume);
    let bob = taken(&engine, &scratch.0, "EX_BOB", 100).unwrap().volume.clone();
    assert_ne!(bob, volume);
    let site = take(
        &local(&engine, Engine::Docker),
        &scratch.0,
        owner("EX_ANN", "/work/site"),
        100,
    );
    let site = site.unwrap().unwrap().volume.clone();
    assert!(site != volume && site != bob);
    assert_eq!(engine.volumes().len(), 3);
    // another server's on the same engine is not its own
    let other = Scratch::new("slots-other");
    assert_ne!(taken(&engine, &other.0, "EX_ANN", 100).unwrap().volume, volume);
}

/// One build at a time is in a slot. A person's second has a slot of its own while there is room, and waits for the first when
/// there is none, though another person's is idle; who has none takes the place of the one longest unused.
#[test]
fn the_slot_longest_unused_makes_place_and_never_for_a_second_build() {
    let scratch = Scratch::new("slots-place");
    let engine = FakeEngine::docker();
    let runtime = &scratch.0;
    let ann = used(&engine, runtime, "EX_ANN", 500, None);
    let bob = used(&engine, runtime, "EX_BOB", 100, None);
    let first = taken(&engine, runtime, "EX_ANN", 2).unwrap();
    assert_eq!(first.volume, ann);
    assert!(taken(&engine, runtime, "EX_ANN", 2).is_none(), "bob's stays");
    let second = taken(&engine, runtime, "EX_ANN", 3).unwrap();
    assert!(second.volume != ann && second.volume != bob);
    drop((first, second));
    assert_eq!(engine.volumes().len(), 3);
    // bob's is the one longest unused now, as a slot that was begun in is used
    let again = taken(&engine, runtime, "EX_ANN", 3).unwrap();
    again.begin().unwrap();
    drop(again);
    let cat = taken(&engine, runtime, "EX_CAT", 2).unwrap();
    let left = engine.volumes();
    assert_eq!(left.len(), 2, "{left:?}");
    assert!(!left.contains_key(&bob) && left.contains_key(&cat.volume));
    assert!(!record_file(runtime, &bob).exists());
}

/// All in use, the next waits, also for one that a run only has the `moqui` of.
#[test]
fn a_slot_in_use_is_never_emptied() {
    let scratch = Scratch::new("slots-held");
    let engine = FakeEngine::docker();
    let runtime = &scratch.0;
    let volume = used(&engine, runtime, "EX_ANN", 3 * KEPT_UNUSED.as_secs(), Some("abc"));
    let here = || local(&engine, Engine::Docker);
    assert!(any_moqui(runtime));
    let reads = with_moqui(&here(), runtime, "EX_ANN", "abc").unwrap();
    assert_eq!(reads.volume, volume);
    assert!(
        with_moqui(&here(), runtime, "EX_ANN", "abd").is_none(),
        "another tree's"
    );
    assert!(
        with_moqui(&here(), runtime, "EX_BOB", "abc").is_none(),
        "another person's"
    );
    assert!(taken(&engine, runtime, "EX_BOB", 1).is_none());
    sweep(&[here()], runtime, 1, GB);
    assert!(engine.volumes().contains_key(&volume));
    drop(reads);
    assert!(taken(&engine, runtime, "EX_BOB", 1).is_some());
    assert!(!engine.volumes().contains_key(&volume));
}

/// A container that a stopped server left has a slot's volume until it is removed, which the next build sees to; one that the
/// engine keeps is passed over, and the build waits.
#[test]
fn a_container_left_behind_keeps_no_one_from_building() {
    use moqui_git::ci::driver::docker::{start_local, Hardening, LocalRun, LocalVolume};
    let scratch = Scratch::new("slots-left");
    let engine = FakeEngine::docker();
    let runtime = &scratch.0;
    let ann = used(&engine, runtime, "EX_ANN", 10, None);
    let left = |name: &str, labels| {
        let run = LocalRun {
            name: name.into(),
            image: "app".into(),
            labels,
            volumes: vec![LocalVolume {
                name: ann.clone(),
                target: "/workspace/target".into(),
                read_only: false,
            }],
            network_mode: "none".into(),
            ..LocalRun::default()
        };
        start_local(&engine.host(), &run, &Hardening::default(), &|| false).unwrap()
    };
    // not a run of this server's, so it is not removed
    let other = left("other", Vec::new());
    assert!(taken(&engine, runtime, "EX_BOB", 1).is_none());
    assert!(engine.volumes().contains_key(&ann));
    engine.host().remove(&other).unwrap();
    let mut labels = crate::container_run::labels(runtime, "left", "EX_ANN");
    labels.push((crate::container_run::LABEL_CONVERSATION.to_string(), "1".to_string()));
    left("left", labels);
    assert!(taken(&engine, runtime, "EX_BOB", 1).is_some());
    assert!(engine.containers().is_empty() && !engine.volumes().contains_key(&ann));
}

/// A build leaves the kept `moqui`s that runs have, and the one that a run which begins meanwhile is given.
#[test]
fn a_build_leaves_the_moquis_that_runs_have() {
    let scratch = Scratch::new("slots-needed");
    let engine = FakeEngine::docker();
    let runtime = &scratch.0;
    used(&engine, runtime, "EX_ANN", 10, Some("one"));
    let here = local(&engine, Engine::Docker);
    let reads = with_moqui(&here, runtime, "EX_ANN", "one").unwrap();
    let slot = taken(&engine, runtime, "EX_ANN", 2).unwrap();
    slot.begin().unwrap();
    slot.end(Record {
        moqui: Some("two".into()),
        ..Record::default()
    });
    let before = slot.begin().unwrap();
    assert_eq!(slot.needed(&before), ["one", "two"]);
    drop(reads);
    assert_eq!(slot.needed(&before), ["two"]);
}

/// The sweep empties what takes more than a slot may, what nobody used for two weeks, what it has no record of, and those past
/// the count, the longest unused first; and it deletes the records of those that are gone.
#[test]
fn the_sweep_empties_what_is_too_large_old_or_unknown() {
    let scratch = Scratch::new("slots-sweep");
    let engine = FakeEngine::docker();
    let runtime = &scratch.0;
    let here = || [local(&engine, Engine::Docker)];
    let good = used(&engine, runtime, "EX_1", 10, None);
    let large = used(&engine, runtime, "EX_2", 5, None);
    let old = used(&engine, runtime, "EX_3", KEPT_UNUSED.as_secs() + 60, None);
    let unknown = used(&engine, runtime, "EX_4", 5, None);
    std::fs::remove_file(record_file(runtime, &unknown)).unwrap();
    let gone = used(&engine, runtime, "EX_5", 5, None);
    engine.host().remove_volume(&gone).unwrap();
    engine.volume_takes(&good, GB);
    engine.volume_takes(&large, GB + 1);
    engine.host().create_volume("moqui-agent-build-mine", &[]).unwrap();
    sweep(&here(), runtime, 10, GB);
    let left: Vec<String> = engine.volumes().into_keys().collect();
    let mut expected = vec!["moqui-agent-build-mine".to_string(), good.clone()];
    expected.sort();
    assert_eq!(left, expected, "a volume with no label of this server's is not its own");
    for volume in [&large, &old, &gone] {
        assert!(!record_file(runtime, volume).exists());
    }
    let longest = used(&engine, runtime, "EX_6", 1000, None);
    sweep(&here(), runtime, 1, GB);
    assert!(engine.volumes().contains_key(&good) && !engine.volumes().contains_key(&longest));
    // no engine answers: nothing is known, and no record goes
    sweep(&[], runtime, 1, GB);
    assert!(record_file(runtime, &good).exists());
}

/// The sweep of one server leaves the volumes of every other, a clean build's too, whether the other's runtime is there or not.
#[test]
fn the_sweep_leaves_what_is_another_servers() {
    let (here, there, gone) = (
        Scratch::new("slots-here"),
        Scratch::new("slots-there"),
        Scratch::new("slots-gone"),
    );
    let engine = FakeEngine::docker();
    let stays = used(&engine, &there.0, "EX_ANN", 10, None);
    let stays_too = used(&engine, &gone.0, "EX_ANN", 10, None);
    let mut labels = crate::container_run::labels(&gone.0, "clean", "EX_ANN");
    labels.push((clean::LABEL_CLEAN.to_string(), "true".to_string()));
    labels.push((LABEL_RUNTIME_DIR.to_string(), gone.0.display().to_string()));
    engine.host().create_volume("moqui-clean-build-other", &labels).unwrap();
    let own = used(&engine, &here.0, "EX_ANN", KEPT_UNUSED.as_secs() + 60, None);
    drop(gone);
    sweep(&[local(&engine, Engine::Docker)], &here.0, 0, 0);
    clean::sweep(&[local(&engine, Engine::Docker)], &here.0);
    let mut expected = vec!["moqui-clean-build-other".to_string(), stays, stays_too];
    expected.sort();
    assert_eq!(engine.volumes().into_keys().collect::<Vec<_>>(), expected);
    assert!(!expected.contains(&own));
}

/// A build whose end the server does not see leaves its slot with no known tree; one that took too much has its slot emptied.
#[test]
fn a_slot_is_of_no_known_tree_while_it_is_built_in() {
    let scratch = Scratch::new("slots-record");
    let engine = FakeEngine::docker();
    let runtime = &scratch.0;
    let slot = taken(&engine, runtime, "EX_ANN", 2).unwrap();
    assert_eq!(slot.begin().unwrap(), Record::default());
    let stamps: Stamps = [(
        "a.rs".to_string(),
        super::Stamp {
            hash: "1".into(),
            modified: 5,
        },
    )]
    .into();
    let record = Record {
        stamps: stamps.clone(),
        moqui: Some("abc".into()),
        ..Record::default()
    };
    slot.end(record.clone());
    let before = slot.begin().unwrap();
    assert_eq!((&before.stamps, before.moqui.as_deref()), (&stamps, Some("abc")));
    let meanwhile = read(&record_file(runtime, &slot.volume)).unwrap();
    assert!(meanwhile.stamps.is_empty() && meanwhile.used + 5 > now());
    assert_eq!(meanwhile.moqui.as_deref(), Some("abc"), "a run may have it meanwhile");
    slot.end(Record { spent: true, ..record });
    let volume = slot.volume.clone();
    assert!(with_moqui(&local(&engine, Engine::Docker), runtime, "EX_ANN", "abc").is_none());
    drop(slot);
    let next = taken(&engine, runtime, "EX_ANN", 2).unwrap();
    assert_ne!(next.volume, volume);
    assert!(!engine.volumes().contains_key(&volume));
}
