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

use moqui_lib::object::Value;
use serde_json::json;

use super::{merkle_root, seal, verify_all, Leaf};
use crate::run::chain::fill;
use crate::run::{RUN, RUN_EVENT};

const T0: i64 = 1_700_000_000_000;

fn facade() -> moqui_core::entity::EntityFacade {
    crate::state_lease::tests::facade()
}

fn add_run(facade: &moqui_core::entity::EntityFacade, run_id: &str, status: &str, events: i64, start: i64) {
    let mut run = facade.make_value(RUN).unwrap();
    run.set("agentRunId", Value::string(run_id));
    run.set("statusId", Value::string(status));
    run.set("lastEventSeq", Value::I64(events));
    run.create(facade).unwrap();
    for seq in 1..=events {
        let mut row = facade.make_value(RUN_EVENT).unwrap();
        fill(
            facade,
            &mut row,
            run_id,
            seq,
            "run.state",
            &json!({"n": seq}),
            start + seq * 1000,
        )
        .unwrap();
        row.create(facade).unwrap();
    }
}

fn leaf(run_id: &str) -> Leaf {
    Leaf {
        run_id: run_id.into(),
        event_seq: 1,
        event_hash: "00".into(),
        terminal: false,
    }
}

#[test]
fn the_empty_root_and_an_odd_leaf_follow_the_rules() {
    let hex = |bytes: &[u8]| moqui_lib::codec::hex_encode(&<sha2::Sha256 as sha2::Digest>::digest(bytes));
    assert_eq!(merkle_root(&[]), hex(&[0x02]));
    // one leaf: the root is the leaf hash
    let one = leaf("a");
    let mut bytes = vec![0x00];
    bytes.extend(moqui_lib::json::canonical(&one.to_json()).as_bytes());
    assert_eq!(merkle_root(std::slice::from_ref(&one)), hex(&bytes));
    // three leaves: the third pairs with itself, and input order does not count
    let abc = merkle_root(&[leaf("a"), leaf("b"), leaf("c")]);
    assert_eq!(abc, merkle_root(&[leaf("c"), leaf("a"), leaf("b")]));
    assert_ne!(abc, merkle_root(&[leaf("a"), leaf("b")]));
    let four = merkle_root(&[leaf("a"), leaf("b"), leaf("c"), leaf("c")]);
    assert_eq!(abc, four);
}

#[test]
fn anchors_link_and_verify() {
    let facade = facade();
    assert_eq!(seal(&facade, "env1", T0, T0).unwrap(), 1);
    add_run(&facade, "R1", "AgrCompleted", 3, T0);
    add_run(&facade, "R2", "AgrRunning", 2, T0);
    assert_eq!(seal(&facade, "env1", T0 + 2500, T0 + 2500).unwrap(), 2);
    assert_eq!(seal(&facade, "env1", T0 + 10_000, T0 + 10_000).unwrap(), 3);
    assert!(seal(&facade, "env1", T0, T0 + 10_000).is_err());
    let report = verify_all(&facade, "env1").unwrap();
    assert_eq!(report.failures, Vec::<String>::new());
    assert_eq!(report.anchors, 3);
    assert_eq!(report.last_verified, 3);
    assert_eq!(report.coverage.get("R1"), Some(&3));
    assert_eq!(report.coverage.get("R2"), Some(&2));
    // anchor 2 saw only the first two events of each run, and R1 was not yet at its terminal event
    let row = facade
        .find("moqui.agent.code.AgentEventAnchor")
        .unwrap()
        .eq("anchorSeq", Value::I64(2))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    let manifest: serde_json::Value =
        serde_json::from_str(&crate::support::text_of(&row, "manifestJson").unwrap()).unwrap();
    assert_eq!(manifest["leafCount"], 2);
    assert_eq!(manifest["leaves"][0]["eventSeq"], 2);
    assert_eq!(manifest["leaves"][0]["terminal"], false);
    // another environment has its own sequence
    assert_eq!(seal(&facade, "env2", T0, T0).unwrap(), 1);
}

#[test]
fn a_changed_event_or_manifest_fails() {
    let facade = facade();
    add_run(&facade, "R1", "AgrCompleted", 3, T0);
    seal(&facade, "env1", T0 + 10_000, T0 + 10_000).unwrap();
    seal(&facade, "env1", T0 + 20_000, T0 + 20_000).unwrap();
    let mut event = facade
        .find(RUN_EVENT)
        .unwrap()
        .eq("agentRunId", Value::string("R1"))
        .eq("eventSeq", Value::I64(2))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    event.set("payloadJson", Value::string(r#"{"n":9}"#));
    event.update(&facade).unwrap();
    let report = verify_all(&facade, "env1").unwrap();
    assert!(
        report.failures.iter().any(|f| f.contains("chain breaks at event 2")),
        "{:?}",
        report.failures
    );
    assert_eq!(report.last_verified, 0);

    let facade = self::facade();
    add_run(&facade, "R1", "AgrCompleted", 1, T0);
    seal(&facade, "env1", T0 + 10_000, T0 + 10_000).unwrap();
    seal(&facade, "env1", T0 + 20_000, T0 + 20_000).unwrap();
    let mut anchor = facade
        .find("moqui.agent.code.AgentEventAnchor")
        .unwrap()
        .eq("anchorSeq", Value::I64(2))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    let text = crate::support::text_of(&anchor, "manifestJson")
        .unwrap()
        .replace("\"leafCount\":1", "\"leafCount\":0");
    anchor.set("manifestJson", Value::string(text));
    anchor.update(&facade).unwrap();
    let report = verify_all(&facade, "env1").unwrap();
    assert_eq!(report.last_verified, 1);
    assert!(
        report.failures.iter().any(|f| f.contains("anchor 2: the manifest")),
        "{:?}",
        report.failures
    );
}

fn anchor_row(facade: &moqui_core::entity::EntityFacade, seq: i64) -> moqui_core::entity::EntityValue {
    facade
        .find("moqui.agent.code.AgentEventAnchor")
        .unwrap()
        .eq("anchorSeq", Value::I64(seq))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap()
}

#[test]
fn a_signed_anchor_covers_the_audit_stream_and_fails_on_a_bad_signature() {
    use std::sync::Arc;

    use crate::ops::{set_switch, Actor, SwitchScope};
    use crate::record_sign::{enroll, ANCHOR};
    use crate::record_sign_tests::KeySigner;

    let facade = self::facade();
    let key = ed25519_dalek::SigningKey::from_bytes(&[41; 32]);
    let public = key.verifying_key().to_bytes();
    let key_id = enroll(&facade, ANCHOR, &public, Arc::new(KeySigner(key)), T0).unwrap();
    add_run(&facade, "R1", "AgrCompleted", 2, T0);
    set_switch(
        &facade,
        &Actor::Operator("o".into()),
        SwitchScope::Tool,
        "bash",
        "abuse",
        T0 + 500,
    )
    .unwrap()
    .unwrap();
    seal(&facade, "env1", T0 + 10_000, T0 + 10_000).unwrap();

    let anchor = anchor_row(&facade, 1);
    assert_eq!(
        crate::support::text_of(&anchor, "keyId").as_deref(),
        Some(key_id.as_str())
    );
    let report = verify_all(&facade, "env1").unwrap();
    assert!(report.failures.is_empty(), "{:?}", report.failures);
    assert_eq!(
        report.coverage.get("audit:ops"),
        Some(&1),
        "the audit stream head is a leaf"
    );
    assert_eq!(report.coverage.get("R1"), Some(&2));

    // A rewritten audit event fails the anchor that covers it.
    let mut event = facade
        .find(crate::audit::EVENT)
        .unwrap()
        .eq("streamId", Value::string("ops"))
        .eq("auditSeq", Value::I64(1))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    event.set("payloadJson", Value::string(r#"{"actor":"nobody"}"#));
    event.update(&facade).unwrap();
    let report = verify_all(&facade, "env1").unwrap();
    assert!(
        report.failures.iter().any(|f| f.contains("audit:ops chain breaks")),
        "{:?}",
        report.failures
    );

    // A changed signature fails.
    let facade = self::facade();
    let key = ed25519_dalek::SigningKey::from_bytes(&[42; 32]);
    let public = key.verifying_key().to_bytes();
    enroll(&facade, ANCHOR, &public, Arc::new(KeySigner(key)), T0).unwrap();
    seal(&facade, "env1", T0, T0).unwrap();
    let mut anchor = anchor_row(&facade, 1);
    let other = crate::link::b64(&[0u8; 64]);
    anchor.set("signature", Value::string(other));
    anchor.update(&facade).unwrap();
    let report = verify_all(&facade, "env1").unwrap();
    assert!(
        report
            .failures
            .iter()
            .any(|f| f.contains("the signature does not verify")),
        "{:?}",
        report.failures
    );
}

#[test]
fn an_unsigned_anchor_fails_once_signatures_are_required() {
    let facade = self::facade();
    seal(&facade, "env1", T0, T0).unwrap();
    assert!(
        verify_all(&facade, "env1").unwrap().failures.is_empty(),
        "unsigned passes while not required"
    );
    crate::settings::set_server(&facade, "signedRecordsRequired", &json!(true), "A").unwrap();
    let report = verify_all(&facade, "env1").unwrap();
    assert!(
        report
            .failures
            .iter()
            .any(|f| f.contains("the signature does not verify")),
        "{:?}",
        report.failures
    );
    assert!(
        seal(&facade, "env1", T0 + 1, T0 + 1).is_err(),
        "no anchor key: sealing is refused"
    );
}
