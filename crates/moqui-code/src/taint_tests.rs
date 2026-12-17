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

//! IP-3.2 (plan 05 §1, §4, §9): a private checkout taints the run before any spawn, flags stay sticky, readers need
//! every retained ACL, only the write-slot holder mounts the live root, and the broker vault lease binds, replays,
//! expires and revokes.

use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value;

use crate::egress::lease::{
    activate_revision, approve, ask, check_dispatch, revoke_lease, revoke_route, use_lease, Ask, AskRefusal,
    LeaseRefusal, RunBinding, MAX_LEASE_MS, ROUTE,
};
use crate::taint::{
    acquire_acl, admit_run, approval_covers, check_live_mount, claim_write_slot, classify, load, mark, reader_allowed,
    retained_acls, Admission, AdmitRefusal, Evidence, Flag, Fork, Target, Visibility, CONVERSATION, RUN, WORK_ROOT,
};

const T0: i64 = 1_765_270_800_000;

fn facade() -> EntityFacade {
    let f = crate::state_lease::tests::facade();
    for (entity, pk, id) in [
        (CONVERSATION, "conversationId", "c1"),
        (CONVERSATION, "conversationId", "c2"),
        (RUN, "agentRunId", "r1"),
        (RUN, "agentRunId", "r2"),
        (WORK_ROOT, "workRootId", "w1"),
    ] {
        let mut row = f.make_value(entity).unwrap();
        row.set(pk, Value::string(id));
        row.create(&f).unwrap();
    }
    f
}

fn admission<'a>(run: &'a str, conversation: &'a str, visibility: Visibility, fork: Fork) -> Admission<'a> {
    Admission {
        run_id: run,
        conversation_id: conversation,
        work_root_id: "w1",
        visibility,
        fork,
        evidence_id: "adm1",
    }
}

#[test]
fn taint_private_checkout_before_spawn_and_sticky() {
    let f = facade();
    assert_eq!(classify(Visibility::Public, Fork::Trusted), vec![]);
    assert_eq!(
        classify(Visibility::Unknown, Fork::Unknown),
        vec![Flag::PrivateRead, Flag::UntrustedRead]
    );
    let t = admit_run(&f, &admission("r1", "c1", Visibility::Private, Fork::Trusted))
        .unwrap()
        .unwrap();
    assert!(t.has(Flag::PrivateRead) && !t.has(Flag::UntrustedRead));
    assert_eq!(
        t.private_read.as_ref().unwrap(),
        &Evidence::new("adm1", "work-root-admission")
    );
    // The work root and the conversation keep it.
    assert!(load(&f, Target::WorkRoot("w1"))
        .unwrap()
        .unwrap()
        .0
        .has(Flag::PrivateRead));
    assert!(load(&f, Target::Conversation("c1"))
        .unwrap()
        .unwrap()
        .0
        .has(Flag::PrivateRead));
    // A later run on the retained root starts private even when the checkout is now public.
    let t2 = admit_run(&f, &admission("r2", "c1", Visibility::Public, Fork::Trusted))
        .unwrap()
        .unwrap();
    assert!(t2.has(Flag::PrivateRead));
    // Sticky: the first evidence stays and the version does not move on a repeat.
    let (_, v) = load(&f, Target::Run("r1")).unwrap().unwrap();
    let ev = Evidence::new("dispatch-9", "broker");
    mark(&f, Target::Run("r1"), Flag::ExternalCommunication, &ev)
        .unwrap()
        .unwrap();
    let again = mark(
        &f,
        Target::Run("r1"),
        Flag::ExternalCommunication,
        &Evidence::new("x", "y"),
    )
    .unwrap()
    .unwrap();
    assert_eq!(again.external_communication, Some(ev));
    assert_eq!(load(&f, Target::Run("r1")).unwrap().unwrap().1, v + 1);
    assert_eq!(
        mark(&f, Target::Run("nope"), Flag::PrivateRead, &Evidence::new("a", "b")).unwrap(),
        None
    );
}

#[test]
fn taint_retained_acls_and_write_slot() {
    let f = facade();
    let s1 = claim_write_slot(&f, "w1", "c1").unwrap().unwrap();
    assert_eq!(claim_write_slot(&f, "w1", "c1").unwrap().unwrap(), s1);
    assert!(check_live_mount(&f, "w1", "c1", s1.fence).unwrap());
    assert!(!check_live_mount(&f, "w1", "c2", s1.fence).unwrap());
    assert_eq!(
        admit_run(&f, &admission("r2", "c2", Visibility::Public, Fork::Trusted)).unwrap(),
        Err(AdmitRefusal::NotSlotHolder)
    );
    let s2 = claim_write_slot(&f, "w1", "c2").unwrap().unwrap();
    assert!(s2.fence > s1.fence && s2.generation > s1.generation);
    assert!(!check_live_mount(&f, "w1", "c1", s1.fence).unwrap());

    let ev = Evidence::new("acl-1", "source-acl");
    assert!(acquire_acl(&f, "w1", "r1", &["ana", "bo"], &ev).unwrap());
    assert!(acquire_acl(&f, "w1", "r1", &["ana", "cy"], &ev).unwrap());
    assert!(acquire_acl(&f, "w1", "r1", &["bo", "ana"], &ev).unwrap());
    let acls = retained_acls(&f, "w1").unwrap();
    assert_eq!(acls.len(), 2);
    assert!(load(&f, Target::Run("r1")).unwrap().unwrap().0.has(Flag::PrivateRead));
    assert!(reader_allowed("ana", &acls));
    assert!(!reader_allowed("bo", &acls));
    assert!(!reader_allowed("cy", &acls));
    assert!(approval_covers(&["bo", "cy"], &acls));
    assert!(!approval_covers(&["bo"], &acls));
    assert!(reader_allowed("anyone", &[]));
}

fn route(f: &EntityFacade, approval: &str) {
    let mut r = f.make_value(ROUTE).unwrap();
    for (k, v) in [
        ("routeId", "rt1"),
        ("tenantId", "t"),
        ("cellId", "cell"),
        ("brokerRole", "scm"),
        ("itemId", "item"),
        ("fieldName", "token"),
        ("origin", "https://api.example.test"),
        ("operationsText", "pr.create\npr.read"),
        ("approvalEnumId", approval),
        ("enabled", "Y"),
    ] {
        r.set(k, Value::string(v));
    }
    r.set("revision", Value::I64(1));
    r.set("revocationSeq", Value::I64(0));
    r.create(f).unwrap();
}

fn asking(request: &str, key: &str) -> Ask {
    Ask {
        broker_instance: "b1".into(),
        request_id: request.into(),
        route_id: "rt1".into(),
        operation_id: "pr.create".into(),
        expected_revision: 1,
        ephemeral_key: key.into(),
        run: Some(RunBinding {
            user_id: "ana".into(),
            run_id: "r1".into(),
            generation: 2,
        }),
        not_after: None,
    }
}

#[test]
fn broker_lease_bind_replay_approve_use() {
    let f = facade();
    route(&f, "user");
    let l = ask(&f, &asking("q1", "k1"), T0).unwrap().unwrap();
    assert_eq!((l.status.as_str(), l.expires), ("asked", T0 + MAX_LEASE_MS));
    assert_eq!(ask(&f, &asking("q1", "k1"), T0 + 5).unwrap().unwrap(), l);
    assert_eq!(
        ask(&f, &asking("q1", "k2"), T0).unwrap(),
        Err(AskRefusal::BindingChanged)
    );
    let mut early = asking("q2", "k1");
    early.not_after = Some(T0 + 60_000);
    assert_eq!(ask(&f, &early, T0).unwrap().unwrap().expires, T0 + 60_000);
    let mut bad = asking("q3", "k1");
    bad.operation_id = "repo.delete".into();
    assert_eq!(ask(&f, &bad, T0).unwrap(), Err(AskRefusal::Operation));
    bad = asking("q4", "k1");
    bad.expected_revision = 0;
    assert_eq!(ask(&f, &bad, T0).unwrap(), Err(AskRefusal::StaleRevision));
    bad = asking("q5", "k1");
    bad.run = None;
    assert_eq!(ask(&f, &bad, T0).unwrap(), Err(AskRefusal::NoRunBinding));

    assert_eq!(
        use_lease(&f, &l.lease_id, "b1", "pr.create", T0).unwrap(),
        Err(LeaseRefusal::NotApproved)
    );
    assert_eq!(
        approve(&f, &l.lease_id, "ana", "other", T0).unwrap(),
        Err(LeaseRefusal::Digest)
    );
    approve(&f, &l.lease_id, "ana", &l.digest, T0).unwrap().unwrap();
    assert_eq!(
        use_lease(&f, &l.lease_id, "b2", "pr.create", T0).unwrap(),
        Err(LeaseRefusal::WrongBroker)
    );
    assert_eq!(
        use_lease(&f, &l.lease_id, "b1", "pr.read", T0).unwrap(),
        Err(LeaseRefusal::Operation)
    );
    let seq = use_lease(&f, &l.lease_id, "b1", "pr.create", T0 + 1).unwrap().unwrap();
    assert_eq!(
        check_dispatch(&f, &l.lease_id, "b1", "pr.create", seq, T0 + 2).unwrap(),
        Ok(())
    );
    assert_eq!(
        check_dispatch(&f, &l.lease_id, "b1", "pr.create", seq, T0 + MAX_LEASE_MS).unwrap(),
        Err(LeaseRefusal::Expired)
    );
}

#[test]
fn broker_lease_revoke_and_gap() {
    let f = facade();
    route(&f, "machine");
    let mut m = asking("q1", "k1");
    m.run = None;
    let a = ask(&f, &m, T0).unwrap().unwrap();
    assert_eq!(a.status, "approved");
    let b = ask(&f, &asking("q2", "k2"), T0).unwrap().unwrap();
    let seq = use_lease(&f, &a.lease_id, "b1", "pr.create", T0).unwrap().unwrap();
    // Revoking one lease advances the sequence: a broker holding the old sequence sees a gap.
    let seq2 = revoke_lease(&f, &a.lease_id).unwrap().unwrap();
    assert_eq!(seq2, seq + 1);
    assert_eq!(
        check_dispatch(&f, &a.lease_id, "b1", "pr.create", seq2, T0).unwrap(),
        Err(LeaseRefusal::Revoked)
    );
    assert_eq!(
        check_dispatch(&f, &b.lease_id, "b1", "pr.create", seq, T0).unwrap(),
        Err(LeaseRefusal::Gap)
    );
    assert_eq!(
        check_dispatch(&f, &b.lease_id, "b1", "pr.create", seq2, T0).unwrap(),
        Ok(())
    );
    // Revoking the route revokes every lease and disables it until a new revision.
    let seq3 = revoke_route(&f, "rt1").unwrap().unwrap();
    assert_eq!(
        check_dispatch(&f, &b.lease_id, "b1", "pr.create", seq3, T0).unwrap(),
        Err(LeaseRefusal::Revoked)
    );
    assert_eq!(ask(&f, &asking("q3", "k3"), T0).unwrap(), Err(AskRefusal::Disabled));
    assert!(!activate_revision(&f, "rt1", 1).unwrap());
    assert!(activate_revision(&f, "rt1", 2).unwrap());
    let mut fresh = asking("q4", "k4");
    fresh.expected_revision = 2;
    assert_eq!(ask(&f, &fresh, T0).unwrap().unwrap().revision, 2);
}

#[test]
fn broker_lease_refuses_when_restore_closed_or_kill_switch_active() {
    let f = facade();
    // Tie r1 -> c1 -> project p1 so a project S0 egress lockdown matches.
    let mut conv = f
        .find(CONVERSATION)
        .unwrap()
        .eq("conversationId", Value::string("c1"))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    conv.set("projectId", Value::string("p1"));
    conv.update(&f).unwrap();
    let mut run = f
        .find(RUN)
        .unwrap()
        .eq("agentRunId", Value::string("r1"))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    run.set("conversationId", Value::string("c1"));
    run.update(&f).unwrap();

    route(&f, "user");
    let l = ask(&f, &asking("q1", "k1"), T0).unwrap().unwrap();
    approve(&f, &l.lease_id, "ana", &l.digest, T0).unwrap().unwrap();

    // Closed restore blocks use_lease.
    let mut gate = f.make_value(crate::backup::GATE).unwrap();
    gate.set("restoreId", Value::string("rst-1"));
    gate.set("checkedDate", crate::support::stamp(T0));
    gate.set("statusId", Value::string("closed"));
    gate.create(&f).unwrap();
    assert_eq!(
        use_lease(&f, &l.lease_id, "b1", "pr.create", T0).unwrap(),
        Err(LeaseRefusal::RestoreClosed)
    );
    let mut open = f.make_value(crate::backup::GATE).unwrap();
    open.set("restoreId", Value::string("rst-2"));
    open.set("checkedDate", crate::support::stamp(T0 + 1));
    open.set("statusId", Value::string("open"));
    open.create(&f).unwrap();

    let seq = use_lease(&f, &l.lease_id, "b1", "pr.create", T0 + 2).unwrap().unwrap();
    assert_eq!(
        check_dispatch(&f, &l.lease_id, "b1", "pr.create", seq, T0 + 3).unwrap(),
        Ok(())
    );

    // S0 secret freeze on project p1 blocks check_dispatch immediately.
    crate::ops::on_secret_match(&f, "p1", "tok-secret-456", "r1", T0 + 4).unwrap();
    assert!(matches!(
        check_dispatch(&f, &l.lease_id, "b1", "pr.create", seq, T0 + 5).unwrap(),
        Err(LeaseRefusal::KillSwitch(_))
    ));
}
