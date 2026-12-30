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

//! EDGE-072 and the restore drill additions of plan 23 §7.5: a restore before collection and paid dispatch applies
//! current deletions, holds charges and needs fresh activation. A removed or forked deletion record blocks cutover.

use std::path::PathBuf;
use std::str::FromStr;

use ed25519_dalek::SigningKey;
use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value;
use rust_decimal::Decimal;

use crate::backup::{
    check_activation, effects_open, next_record, restore, verify_chain, Action, Activation, ActivationFault,
    ChainFault, Class, Expect, Head, Ledger, Record, Target, CATALOG,
};
use crate::budget::{self, BudgetSpec, Charge, DispatchRefusal, Key, State};

const T0: i64 = 1_765_270_800_000;
const HOME: &str = "cell-1";
const VERSION: &str = "moqui.agent.code.AgentArtifactVersion";

fn facade() -> EntityFacade {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/agent-code/entity");
    moqui_core::testing::open_groups_with_components("logging", &[dir])
}

fn keys() -> (SigningKey, SigningKey) {
    (SigningKey::from_bytes(&[7; 32]), SigningKey::from_bytes(&[8; 32]))
}

fn target(value: &str) -> Target {
    Target {
        entity: VERSION.into(),
        field: "artifactId".into(),
        value: value.into(),
    }
}

fn ledger(n: usize) -> Vec<Record> {
    let mut chain = Vec::new();
    for i in 0..n {
        let r = next_record(
            &chain,
            HOME,
            &format!("intent-{i}"),
            vec![target(&format!("v{i}"))],
            Action::Collect,
            T0 + i as i64,
        );
        chain.push(r);
    }
    chain
}

fn version_row(f: &EntityFacade, id: &str) {
    let mut row = f.make_value(VERSION).unwrap();
    row.set("artifactId", Value::string(id));
    row.set("digest", Value::string("d"));
    row.create(f).unwrap();
}

fn version_exists(f: &EntityFacade, id: &str) -> bool {
    f.find(VERSION)
        .unwrap()
        .eq("artifactId", Value::string(id))
        .disable_authz()
        .one()
        .unwrap()
        .is_some()
}

#[test]
fn backup_catalog_backs_up_only_class_a() {
    assert!(Class::A.backed_up());
    assert!(!Class::B.backed_up() && !Class::C.backed_up() && !Class::D.backed_up());
    let class_of = |name: &str| CATALOG.iter().find(|(n, _, _)| *n == name).map(|(_, c, _)| *c);
    assert_eq!(class_of("moqui database"), Some(Class::A));
    assert_eq!(class_of("deletion and collection records"), Some(Class::A));
    assert_eq!(class_of("CNPG replicas"), Some(Class::C), "a replica is not a backup");
    assert_eq!(class_of("live work roots between checkpoints"), Some(Class::D));
    assert_eq!(class_of("collected temporary threads"), Some(Class::D));
}

#[test]
fn backup_ledger_chain_refuses_missing_forked_and_tampered_records() {
    let (ledger_key, _) = keys();
    let public = ledger_key.verifying_key();
    let chain = ledger(4);
    let head = Head::sign(HOME, &chain, &ledger_key);
    // Any order and duplicates verify.
    let mut shuffled = chain.clone();
    shuffled.reverse();
    shuffled.push(chain[1].clone());
    assert_eq!(verify_chain(&shuffled, &head, &public).unwrap(), chain);
    // Drill 4: remove a record after the restore target.
    assert_eq!(verify_chain(&chain[..3], &head, &public), Err(ChainFault::Missing(4)));
    let mut gap = chain.clone();
    gap.remove(1);
    assert_eq!(verify_chain(&gap, &head, &public), Err(ChainFault::Missing(2)));
    // A forked record.
    let mut fork = chain.clone();
    fork[2].prev = "other".into();
    assert_eq!(verify_chain(&fork, &head, &public), Err(ChainFault::Fork(3)));
    // A tampered last record no longer matches the head.
    let mut tampered = chain.clone();
    tampered[3].targets = vec![target("other")];
    assert_eq!(verify_chain(&tampered, &head, &public), Err(ChainFault::HeadMismatch));
    // One intent with two contents.
    let mut twice = chain.clone();
    let mut copy = chain[0].clone();
    copy.recorded_ms += 1;
    twice.push(copy);
    assert_eq!(
        verify_chain(&twice, &head, &public),
        Err(ChainFault::IntentConflict("intent-0".into()))
    );
    // A head the authority did not sign.
    let (_, other) = keys();
    let forged = Head::sign(HOME, &chain, &other);
    assert_eq!(
        verify_chain(&chain, &forged, &public),
        Err(ChainFault::BadHeadSignature)
    );
}

#[test]
fn backup_activation_refuses_replay() {
    let (_, authority) = keys();
    let public = authority.verifying_key();
    let expect = Expect {
        installation: "inst-2",
        project_epoch: 5,
        challenge: "live-challenge",
        authority: &public,
    };
    let fresh = Activation::sign("inst-2", 5, "live-challenge", T0, &authority);
    assert_eq!(check_activation(&fresh, &expect, T0 + 1), Ok(()));
    let stale = Activation::sign("inst-2", 4, "live-challenge", T0, &authority);
    assert_eq!(check_activation(&stale, &expect, T0), Err(ActivationFault::StaleEpoch));
    let replay = Activation::sign("inst-2", 5, "old-challenge", T0, &authority);
    assert_eq!(
        check_activation(&replay, &expect, T0),
        Err(ActivationFault::WrongChallenge)
    );
    let elsewhere = Activation::sign("inst-1", 5, "live-challenge", T0, &authority);
    assert_eq!(
        check_activation(&elsewhere, &expect, T0),
        Err(ActivationFault::WrongInstallation)
    );
    assert_eq!(
        check_activation(&fresh, &expect, T0 + 600_001),
        Err(ActivationFault::Expired)
    );
    let mut forged = fresh.clone();
    forged.project_epoch = 6;
    assert_eq!(
        check_activation(&forged, &expect, T0),
        Err(ActivationFault::BadSignature)
    );
}

/// EDGE-072: restore before collection and paid dispatch. Replay stale activation.
#[test]
fn edge_072_restore_applies_deletions_holds_charges_and_needs_fresh_activation() {
    let f = facade();
    let (ledger_key, authority) = keys();
    let ledger_public = ledger_key.verifying_key();
    let authority_public = authority.verifying_key();
    // The restored copy predates two collections and a paid dispatch.
    version_row(&f, "v0");
    version_row(&f, "v1");
    version_row(&f, "keep");
    let b = budget::create_budget(
        &f,
        &BudgetSpec {
            scope_type: "project",
            scope_id: "p1",
            currency: "USD",
            limit: Decimal::from_str("5").unwrap(),
            period_start: T0 - 1,
            period_end: T0 + 86_400_000,
        },
    )
    .unwrap();
    let key = Key {
        origin: HOME.into(),
        effect: "e1".into(),
        attempt: 1,
        charge: Charge::Tokens,
        currency: "USD".into(),
    };
    budget::reserve(&f, &key, &[&b], Some(Decimal::ONE), "run-1", 1, T0)
        .unwrap()
        .unwrap();
    assert!(effects_open(&f).unwrap(), "no restore ran yet");

    let chain = ledger(2);
    let head = Head::sign(HOME, &chain, &ledger_key);
    let expect = Expect {
        installation: "inst-2",
        project_epoch: 5,
        challenge: "live-challenge",
        authority: &authority_public,
    };
    // A replay of the old installation's activation keeps the gate closed.
    let stale = Activation::sign("inst-2", 4, "old-challenge", T0 - 86_400_000, &authority);
    let report = restore(
        &f,
        T0 - 10,
        Ledger {
            records: &chain,
            head: &head,
            key: &ledger_public,
        },
        Some(&stale),
        &expect,
        T0,
    )
    .unwrap();
    assert_eq!(
        report.deleted,
        vec![target("v0"), target("v1")],
        "current deletions apply"
    );
    assert!(!version_exists(&f, "v0") && !version_exists(&f, "v1"));
    assert!(version_exists(&f, "keep"));
    assert_eq!(report.held, 1);
    assert!(
        report.closed.iter().any(|r| r.starts_with("activation")),
        "{:?}",
        report.closed
    );
    assert!(!effects_open(&f).unwrap());
    // While the restore gate is closed, no effect may dispatch.
    assert_eq!(
        budget::dispatch(&f, &key, 1).unwrap(),
        Err(DispatchRefusal::RestoreClosed)
    );
    assert_eq!(
        budget::totals(&f, &b).unwrap().held,
        Decimal::ONE,
        "the charge stays held"
    );

    // A fresh activation opens the gate. A second run applies nothing new.
    let fresh = Activation::sign("inst-2", 5, "live-challenge", T0, &authority);
    let report = restore(
        &f,
        T0 - 10,
        Ledger {
            records: &chain,
            head: &head,
            key: &ledger_public,
        },
        Some(&fresh),
        &expect,
        T0 + 1,
    )
    .unwrap();
    assert!(report.closed.is_empty(), "{:?}", report.closed);
    assert!(report.deleted.is_empty());
    assert!(effects_open(&f).unwrap());
    // Even after the gate opens, the restored hold stays unknown and cannot dispatch.
    assert_eq!(
        budget::dispatch(&f, &key, 1).unwrap(),
        Err(DispatchRefusal::NotReserved(State::Unknown))
    );
}

/// Drill 4: post-target deletion records removed from the ledger copy block cutover, and nothing is applied.
#[test]
fn backup_missing_deletion_record_blocks_cutover() {
    let f = facade();
    let (ledger_key, authority) = keys();
    let authority_public = authority.verifying_key();
    version_row(&f, "v0");
    let chain = ledger(3);
    let head = Head::sign(HOME, &chain, &ledger_key);
    let expect = Expect {
        installation: "inst-2",
        project_epoch: 5,
        challenge: "c",
        authority: &authority_public,
    };
    let fresh = Activation::sign("inst-2", 5, "c", T0, &authority);
    let public = ledger_key.verifying_key();
    let ledger = Ledger {
        records: &chain[..2],
        head: &head,
        key: &public,
    };
    let report = restore(&f, T0, ledger, Some(&fresh), &expect, T0).unwrap();
    assert_eq!(report.closed, vec!["ledger: Missing(3)".to_owned()]);
    assert!(report.deleted.is_empty());
    assert!(version_exists(&f, "v0"));
    assert!(!effects_open(&f).unwrap());
}
