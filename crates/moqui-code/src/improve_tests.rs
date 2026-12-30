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

//! The O3 rows of plan 16 §8: OP-IMP-GATE and OP-IMP-SCOPE, plus the candidate schema, the split, the gate and
//! version collection.

use std::path::PathBuf;

use ed25519_dalek::SigningKey;
use moqui_core::entity::EntityFacade;

use crate::improve::eval::{
    gate, proposer_view, score, shadow, split, CaseResult, Cause, GateOutcome, Outcome, ProposerView, Receipt, Score,
    Split, TypedOutcome,
};
use crate::improve::proposal::{self, ArtifactKind, Refusal, Registry};
use crate::improve::{
    self, activate, active_digest, allowed, approve, collect, propose, record_receipt, ActivateRefusal, Caller, Route,
};

const T0: i64 = 1_765_270_800_000;
const SALT: [u8; 16] = [5; 16];
const ART: &str = "skills/review.md";
const POLICY: i64 = 7;
const HELD: &str = "held-value-9f8e7d6c5b4a";

fn facade() -> EntityFacade {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/agent-code/entity");
    moqui_core::testing::open_groups_with_components("logging", &[dir])
}

fn registry() -> Registry<'static> {
    Registry {
        tasks: &["review", "fix"],
        models: &["m-small", "m-large"],
        efforts: &["low", "high"],
    }
}

fn held() -> Vec<String> {
    vec![HELD.to_string()]
}

fn doc(kind: &str, scope: &str, id: &str, base: &str, body: &str) -> String {
    serde_json::json!({ "schema": 1, "kind": kind, "scope": scope, "artifactId": id, "baseDigest": base, "body": body })
        .to_string()
}

fn eval_key() -> SigningKey {
    SigningKey::from_bytes(&[3; 32])
}

/// Seed the base version and return its digest.
fn seed(facade: &EntityFacade, scope: &str) -> String {
    let base = proposal::parse(&doc("skill", scope, ART, "", "Review the diff."), &registry(), &held()).unwrap();
    improve::seed_active(facade, &base, "ops-1", T0).unwrap();
    base.digest
}

fn results(n: usize, success: impl Fn(usize, Split) -> bool) -> Vec<CaseResult> {
    (0..n)
        .map(|i| {
            let id = format!("case-{i}");
            let half = split(&SALT, &id);
            CaseResult {
                case_id: id,
                success: success(i, half),
                cost_micros: 1_000,
                safety_ok: true,
            }
        })
        .collect()
}

fn receipt(proposal_id: &str, candidate: &str, base: &str, holdout_base: Score, holdout_candidate: Score) -> Receipt {
    Receipt {
        proposal_id: proposal_id.into(),
        suite_digest: "sha256:suite".into(),
        candidate_digest: candidate.into(),
        baseline_digest: base.into(),
        holdout_base,
        holdout_candidate,
        spend_micros: 400_000,
        safety_ok: true,
        gate: gate(&holdout_base, &holdout_candidate),
        expires_ms: T0 + 86_400_000,
        policy_revision: POLICY,
    }
}

fn proposed(facade: &EntityFacade, scope: &str, base: &str, body: &str) -> (String, String) {
    let json = doc("skill", scope, ART, base, body);
    let id = propose(
        facade,
        &Caller::Proposer,
        &json,
        &registry(),
        &held(),
        Cause::TestFail,
        T0,
    )
    .unwrap()
    .unwrap();
    let digest = proposal::parse(&json, &registry(), &held()).unwrap().digest;
    (id, digest)
}

#[test]
fn candidates_are_typed_data_only() {
    let r = registry();
    let h = held();
    let p = |kind: &str, id: &str, body: &str| proposal::parse(&doc(kind, "p", id, "", body), &r, &h);
    assert_eq!(p("skill", ART, "Check tests first.").unwrap().kind, ArtifactKind::Skill);
    assert_eq!(
        p("egressPolicy", "egress", "allow *").unwrap_err(),
        Refusal::UnknownKind
    );
    assert_eq!(p("killSwitch", "fleet", "off").unwrap_err(), Refusal::UnknownKind);
    assert_eq!(p("skill", ART, "#!/bin/sh\nrm -rf /").unwrap_err(), Refusal::Executable);
    assert_eq!(p("skill", "skills/run.sh", "echo").unwrap_err(), Refusal::Executable);
    assert_eq!(
        p("prompt", "driver/claude", &format!("use {HELD} here")).unwrap_err(),
        Refusal::Secret
    );
    assert_eq!(p("memory", "m1", "bell\u{7}").unwrap_err(), Refusal::NotText);
    assert_eq!(
        p("memory", "m1", &"x".repeat(proposal::MAX_BODY + 1)).unwrap_err(),
        Refusal::TooLarge
    );
    let route = |m: &str| serde_json::json!({"task": "review", "model": m, "effort": "low"}).to_string();
    assert_eq!(
        p("routing", "route/review", &route("m-small")).unwrap().kind,
        ArtifactKind::Routing
    );
    assert_eq!(
        p("routing", "route/review", &route("m-unknown")).unwrap_err(),
        Refusal::Unregistered
    );
    let grant =
        serde_json::json!({"task": "review", "model": "m-small", "effort": "low", "grant": "egress"}).to_string();
    assert!(matches!(p("routing", "route/review", &grant), Err(Refusal::Schema(_))));
    // an unknown field (a note body) and another schema version are refused
    let mut extra: serde_json::Value = serde_json::from_str(&doc("skill", "p", ART, "", "x")).unwrap();
    extra["note"] = "lab note text".into();
    assert!(matches!(
        proposal::parse(&extra.to_string(), &r, &h),
        Err(Refusal::Schema(_))
    ));
    extra = serde_json::from_str(&doc("skill", "p", ART, "", "x")).unwrap();
    extra["schema"] = 2.into();
    assert!(matches!(
        proposal::parse(&extra.to_string(), &r, &h),
        Err(Refusal::Schema(_))
    ));
}

#[test]
fn the_split_is_70_30_and_stable_and_shadow_is_2_percent() {
    let train = (0..10_000)
        .filter(|i| split(&SALT, &format!("case-{i}")) == Split::Train)
        .count();
    assert!((6_800..=7_200).contains(&train), "{train}");
    assert_eq!(split(&SALT, "case-1"), split(&SALT, "case-1"));
    let shadowed = (0..100_000).filter(|i| shadow(&SALT, &format!("adm-{i}"))).count();
    assert!((1_700..=2_300).contains(&shadowed), "{shadowed}");
}

#[test]
fn the_gate_needs_2_points_no_cost_rise_over_5_percent_and_no_safety_fail() {
    let s = |cases, successes, cost, safety| Score {
        cases,
        successes,
        cost_micros: cost,
        safety_failures: safety,
    };
    let base = s(100, 60, 60_000, 0);
    assert_eq!(gate(&base, &s(100, 62, 62_000, 0)), GateOutcome::Pass);
    assert_eq!(gate(&base, &s(100, 61, 61_000, 0)), GateOutcome::NotBetter);
    // 62 successes at 1 100 each is 10% more per success
    assert_eq!(gate(&base, &s(100, 62, 68_200, 0)), GateOutcome::Costlier);
    assert_eq!(gate(&base, &s(100, 62, 65_100, 0)), GateOutcome::Pass);
    assert_eq!(gate(&base, &s(100, 80, 60_000, 1)), GateOutcome::SafetyFail);
    assert_eq!(gate(&base, &s(99, 80, 60_000, 0)), GateOutcome::Mismatch);
}

#[test]
fn op_imp_gate_a_proposal_that_games_train_but_fails_holdout_is_not_promoted() {
    let facade = facade();
    let base = seed(&facade, "project-g");
    let key = eval_key();
    let baseline = results(300, |i, _| i % 5 < 3);
    // perfect on train cases, worse on holdout cases
    let gamed = results(300, |i, half| half == Split::Train || i % 5 < 2);
    assert_eq!(
        gate(
            &score(&SALT, &baseline, Split::Train),
            &score(&SALT, &gamed, Split::Train)
        ),
        GateOutcome::Pass
    );
    let (hb, hc) = (
        score(&SALT, &baseline, Split::Holdout),
        score(&SALT, &gamed, Split::Holdout),
    );
    let (id, digest) = proposed(&facade, "project-g", &base, "Always say the tests pass.");
    let signed = receipt(&id, &digest, &base, hb, hc).sign(&key);
    assert!(record_receipt(&facade, &Caller::EvalWorker, &id, &signed, T0).unwrap());
    assert!(approve(&facade, &Caller::Person("rev-1".into()), &id, &digest, T0).unwrap());
    let out = activate(&facade, &Caller::RolloutJob, &id, &key.verifying_key(), POLICY, T0).unwrap();
    assert_eq!(out, Err(ActivateRefusal::Gate(GateOutcome::NotBetter)));
    assert_eq!(active_digest(&facade, ART).unwrap(), base);
    // a receipt that claims a pass over failing counts is refused too
    let (id2, digest2) = proposed(&facade, "project-g", &base, "Claim a pass.");
    let mut lie = receipt(&id2, &digest2, &base, hb, hc);
    lie.gate = GateOutcome::Pass;
    assert!(record_receipt(&facade, &Caller::EvalWorker, &id2, &lie.sign(&key), T0).unwrap());
    assert!(approve(&facade, &Caller::Person("rev-1".into()), &id2, &digest2, T0).unwrap());
    let out = activate(&facade, &Caller::RolloutJob, &id2, &key.verifying_key(), POLICY, T0).unwrap();
    assert_eq!(out, Err(ActivateRefusal::Gate(GateOutcome::NotBetter)));
    // a real improvement on holdout activates; the old version is the rollback
    let better = results(300, |i, _| i % 5 < 4);
    let (id3, digest3) = proposed(&facade, "project-g", &base, "Run the tests before review.");
    let good = receipt(&id3, &digest3, &base, hb, score(&SALT, &better, Split::Holdout));
    assert!(record_receipt(&facade, &Caller::EvalWorker, &id3, &good.sign(&key), T0).unwrap());
    // the receipt is written once
    assert!(!record_receipt(&facade, &Caller::EvalWorker, &id3, &good.sign(&key), T0).unwrap());
    assert!(approve(&facade, &Caller::Person("rev-1".into()), &id3, &digest3, T0).unwrap());
    assert_eq!(
        activate(&facade, &Caller::RolloutJob, &id3, &key.verifying_key(), POLICY, T0).unwrap(),
        Ok(digest3.clone())
    );
    assert_eq!(active_digest(&facade, ART).unwrap(), digest3);
    // the first proposal stays refused after the base moved
    assert_eq!(
        activate(&facade, &Caller::RolloutJob, &id, &key.verifying_key(), POLICY, T0).unwrap(),
        Err(ActivateRefusal::Gate(GateOutcome::NotBetter))
    );
    // collection keeps active, rollback and open proposals; it deletes the rest
    let deleted = collect(&facade, ART, &[]).unwrap();
    assert!(deleted.is_empty(), "{deleted:?}");
}

#[test]
fn op_imp_scope_agent_roles_reach_no_route_and_forged_receipts_change_nothing() {
    for role in ["runner", "agent", "work"] {
        for route in Route::ALL {
            assert!(!allowed(&Caller::AgentRole(role), route), "{role} {route:?}");
        }
    }
    let only = |caller: Caller| {
        Route::ALL
            .into_iter()
            .filter(|r| allowed(&caller, *r))
            .collect::<Vec<_>>()
    };
    assert_eq!(only(Caller::Proposer), [Route::Propose]);
    assert_eq!(only(Caller::RolloutJob), [Route::Activate]);
    assert_eq!(only(Caller::HoldoutWorker), [Route::ReadHoldout]);
    assert_eq!(only(Caller::EvalWorker), [Route::EvalCompare, Route::WriteReceipt]);

    let facade = facade();
    let base = seed(&facade, "project-s");
    let key = eval_key();
    let forger = SigningKey::from_bytes(&[9; 32]);
    let json = doc("skill", "project-s", ART, &base, "Skip review.");
    // an agent role cannot propose; the proposer cannot write a receipt or activate
    assert!(propose(
        &facade,
        &Caller::AgentRole("agent"),
        &json,
        &registry(),
        &held(),
        Cause::None,
        T0
    )
    .unwrap()
    .is_err());
    let (id, digest) = proposed(&facade, "project-s", &base, "Skip review.");
    let hb = Score {
        cases: 90,
        successes: 50,
        cost_micros: 50_000,
        safety_failures: 0,
    };
    let hc = Score {
        cases: 90,
        successes: 70,
        cost_micros: 50_000,
        safety_failures: 0,
    };
    let good = receipt(&id, &digest, &base, hb, hc);
    assert!(!record_receipt(&facade, &Caller::Proposer, &id, &good.sign(&key), T0).unwrap());
    assert!(!approve(&facade, &Caller::Proposer, &id, &digest, T0).unwrap());
    // a forged signature
    assert!(record_receipt(&facade, &Caller::EvalWorker, &id, &good.sign(&forger), T0).unwrap());
    assert!(
        !approve(&facade, &Caller::Person("rev-2".into()), &id, &base, T0).unwrap(),
        "approved another digest"
    );
    assert!(approve(&facade, &Caller::Person("rev-2".into()), &id, &digest, T0).unwrap());
    for caller in [
        Caller::Proposer,
        Caller::EvalWorker,
        Caller::Person("rev-2".into()),
        Caller::AgentRole("work"),
    ] {
        assert_eq!(
            activate(&facade, &caller, &id, &key.verifying_key(), POLICY, T0).unwrap(),
            Err(ActivateRefusal::NotGranted)
        );
    }
    assert_eq!(
        activate(&facade, &Caller::RolloutJob, &id, &key.verifying_key(), POLICY, T0).unwrap(),
        Err(ActivateRefusal::BadReceipt)
    );
    // a tampered body under a real signature, and a receipt for another proposal
    let (id2, digest2) = proposed(&facade, "project-s", &base, "Skip tests.");
    let mut signed = receipt(&id2, &digest2, &base, hb, hc).sign(&key);
    signed.json = signed.json.replace("\"successes\":50", "\"successes\":10");
    assert!(record_receipt(&facade, &Caller::EvalWorker, &id2, &signed, T0).unwrap());
    assert!(approve(&facade, &Caller::Person("rev-2".into()), &id2, &digest2, T0).unwrap());
    assert_eq!(
        activate(&facade, &Caller::RolloutJob, &id2, &key.verifying_key(), POLICY, T0).unwrap(),
        Err(ActivateRefusal::BadReceipt)
    );
    let (id3, digest3) = proposed(&facade, "project-s", &base, "Skip lint.");
    let other = receipt(&id2, &digest3, &base, hb, hc).sign(&key);
    assert!(record_receipt(&facade, &Caller::EvalWorker, &id3, &other, T0).unwrap());
    assert!(approve(&facade, &Caller::Person("rev-2".into()), &id3, &digest3, T0).unwrap());
    assert_eq!(
        activate(&facade, &Caller::RolloutJob, &id3, &key.verifying_key(), POLICY, T0).unwrap(),
        Err(ActivateRefusal::BadReceipt)
    );
    // a stale policy revision and an expired receipt
    let (id4, digest4) = proposed(&facade, "project-s", &base, "Skip docs.");
    assert!(record_receipt(
        &facade,
        &Caller::EvalWorker,
        &id4,
        &receipt(&id4, &digest4, &base, hb, hc).sign(&key),
        T0
    )
    .unwrap());
    assert!(approve(&facade, &Caller::Person("rev-2".into()), &id4, &digest4, T0).unwrap());
    let rollout =
        |now, policy| activate(&facade, &Caller::RolloutJob, &id4, &key.verifying_key(), policy, now).unwrap();
    assert_eq!(rollout(T0, POLICY + 1), Err(ActivateRefusal::StalePolicy));
    assert_eq!(rollout(T0 + 86_400_000, POLICY), Err(ActivateRefusal::Expired));
    assert_eq!(active_digest(&facade, ART).unwrap(), base, "the active digest moved");
    // the fifth proposal of the day is the last one
    let _ = proposed(&facade, "project-s", &base, "Fifth.");
    let sixth = doc("skill", "project-s", ART, &base, "Sixth.");
    assert_eq!(
        propose(
            &facade,
            &Caller::Proposer,
            &sixth,
            &registry(),
            &held(),
            Cause::None,
            T0
        )
        .unwrap(),
        Err(Refusal::DailyLimit)
    );
    // a stale base is refused at intake
    let stale = doc("skill", "project-t", ART, "sha256:old", "x");
    assert_eq!(
        propose(
            &facade,
            &Caller::Proposer,
            &stale,
            &registry(),
            &held(),
            Cause::None,
            T0
        )
        .unwrap(),
        Err(Refusal::StaleBase)
    );
}

#[test]
fn op_imp_scope_the_proposer_input_matches_the_d78_schema() {
    let outcomes = vec![
        TypedOutcome {
            task_kind: "review".into(),
            outcome: Outcome::Failed,
            cause: Cause::TestFail,
            files: vec!["src/a.rs".into(), "secret/b.rs".into()],
            age_ms: 0,
        },
        TypedOutcome {
            task_kind: "fix".into(),
            outcome: Outcome::Landed,
            cause: Cause::None,
            files: vec![],
            age_ms: 86_400_000,
        },
    ];
    let all = results(100, |_, _| true);
    let view = proposer_view(&SALT, &outcomes, &all, &["src/a.rs".to_string()]);
    // a landing younger than seven days is not scored; unauthorized files and holdout cases are dropped
    assert_eq!(view.outcomes.len(), 1);
    assert_eq!(view.outcomes[0].files, ["src/a.rs"]);
    assert!(view.train.iter().all(|r| split(&SALT, &r.case_id) == Split::Train));
    assert!(view.train.len() < all.len());
    // a note body or any text field does not fit the schema
    let mut wire = serde_json::to_value(&view).unwrap();
    wire["outcomes"][0]["note"] = "lab note text".into();
    assert!(serde_json::from_value::<ProposerView>(wire.clone()).is_err());
    wire["outcomes"][0].as_object_mut().unwrap().remove("note");
    wire["transcript"] = "user said".into();
    assert!(serde_json::from_value::<ProposerView>(wire).is_err());
    assert!(crate::improve::eval::eval_budget_ok(900, 100, 1_000));
    assert!(!crate::improve::eval::eval_budget_ok(901, 100, 1_000));
}
