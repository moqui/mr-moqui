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

use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value;

use super::{claim, expired_runs, held, release, renew, DEFAULT_LEASE_MS};
use crate::driver::HarnessEvent;
use crate::run::batch::{self, Batch, Outcome};
use crate::run::mirror::RunTarget;
use crate::run::{recovery, COMPLETED, RUN, WORKING};
use crate::support::text_of;

const T0: i64 = 1_765_270_800_000;

fn facade() -> EntityFacade {
    let f = crate::state_lease::tests::facade();
    let mut conv = f.make_value(crate::shell::CONVERSATION).unwrap();
    conv.set("conversationId", Value::string("c1"));
    conv.create(&f).unwrap();
    let mut run = f.make_value(RUN).unwrap();
    run.set("agentRunId", Value::string("r1"));
    run.set("conversationId", Value::string("c1"));
    run.set("harnessThreadId", Value::string("ht1"));
    run.set("statusId", Value::string(WORKING));
    run.create(&f).unwrap();
    f
}

#[test]
fn lease_claim_renew_takeover_fences_stale_batch() {
    let f = facade();
    // Worker A claims the run -> generation 1.
    let gen1 = claim(&f, "r1", "node-a", DEFAULT_LEASE_MS, T0).unwrap().unwrap();
    assert_eq!(gen1, 1);
    assert!(held(&f, "r1", "node-a", gen1, T0 + 10_000).unwrap());

    // Worker B cannot take over while the lease is live.
    assert_eq!(claim(&f, "r1", "node-b", DEFAULT_LEASE_MS, T0 + 10_000).unwrap(), None);

    // Worker A renews -> same generation 1, extended deadline.
    assert!(renew(&f, "r1", "node-a", gen1, DEFAULT_LEASE_MS, T0 + 15_000).unwrap());
    assert!(held(&f, "r1", "node-a", gen1, T0 + 70_000).unwrap());
    assert_eq!(claim(&f, "r1", "node-b", DEFAULT_LEASE_MS, T0 + 70_000).unwrap(), None);

    // After expiry, Worker A cannot renew and Worker B takes over at generation 2.
    let after = T0 + 15_000 + DEFAULT_LEASE_MS;
    assert!(!renew(&f, "r1", "node-a", gen1, DEFAULT_LEASE_MS, after).unwrap());
    assert_eq!(expired_runs(&f, after).unwrap().len(), 1);
    let gen2 = claim(&f, "r1", "node-b", DEFAULT_LEASE_MS, after).unwrap().unwrap();
    assert_eq!(gen2, 2);

    // Stale Worker A's runner batch at generation 1 is refused by run::batch::commit.
    let target = RunTarget {
        run_id: "r1".into(),
        conversation_id: "c1".into(),
        user_id: "u1".into(),
        harness_session_id: "s1".into(),
        harness_thread_id: "ht1".into(),
        attempt_seq: 1,
        lease: None,
    };
    let frames = [HarnessEvent::Protocol {
        message: "late-frame".into(),
    }];
    let stale = batch::commit(
        &f,
        &target,
        &Batch {
            runner_generation: gen1,
            first_frame: 1,
            frames: &frames,
        },
    )
    .unwrap();
    assert_eq!(stale, Outcome::StaleGeneration { current: gen2 });

    // Worker A's stale release is a no-op; Worker B releases and keeps generation monotonic.
    assert!(!release(&f, "r1", "node-a", gen1).unwrap());
    assert!(release(&f, "r1", "node-b", gen2).unwrap());
    let gen3 = claim(&f, "r1", "node-a", DEFAULT_LEASE_MS, after + 1_000)
        .unwrap()
        .unwrap();
    assert_eq!(gen3, 3);
}

#[test]
fn recover_expired_takes_over_another_nodes_lapsed_run_and_fences_it() {
    let f = facade();
    let gen1 = claim(&f, "r1", "dead-node", DEFAULT_LEASE_MS, T0).unwrap().unwrap();
    assert_eq!(gen1, 1);
    // Still live -> recover_expired does nothing.
    let none = recovery::recover_expired(&f, "live-node", false, T0 + 10_000).unwrap();
    assert_eq!(none.interrupted, 0);
    assert_eq!(none.restarted, 0);

    // Once expired -> live-node takes over, bumps leaseGeneration, and interrupts/restarts the run.
    let report = recovery::recover_expired(&f, "live-node", false, T0 + DEFAULT_LEASE_MS).unwrap();
    assert_eq!(report.restarted, 1);
    let row = f
        .find(RUN)
        .unwrap()
        .eq("agentRunId", Value::string("r1"))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(text_of(&row, "leaseOwner"), None);
    assert!(crate::support::int_of(&row, "leaseGeneration").unwrap_or(0) > gen1);

    // Terminal runs cannot be claimed.
    let mut done = row;
    done.set("statusId", Value::string(COMPLETED));
    done.update(&f).unwrap();
    assert_eq!(
        claim(&f, "r1", "live-node", DEFAULT_LEASE_MS, T0 + DEFAULT_LEASE_MS + 1).unwrap(),
        None
    );
}

#[test]
fn start_run_refuses_when_restore_closed_or_kill_switch_active() {
    use crate::host::ProcessHost;
    use crate::ops;
    use crate::run::supervisor::{Started, Supervisor, UNRESPONSIVE_AFTER};
    use crate::run::SUBMITTED;

    let f = facade();
    let mut conv = f
        .find(crate::shell::CONVERSATION)
        .unwrap()
        .eq("conversationId", Value::string("c1"))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    conv.set("projectId", Value::string("p1"));
    conv.update(&f).unwrap();

    let mut r2 = f.make_value(RUN).unwrap();
    r2.set("agentRunId", Value::string("r2"));
    r2.set("conversationId", Value::string("c1"));
    r2.set("statusId", Value::string(SUBMITTED));
    r2.create(&f).unwrap();

    let sup = Supervisor::new(
        ProcessHost::new(std::env::temp_dir().join("moqui-code-lease-gate-test"), 2),
        UNRESPONSIVE_AFTER,
    );

    // 1. Closed restore gate fails the run before opening any harness session.
    let mut gate = f.make_value(crate::backup::GATE).unwrap();
    gate.set("restoreId", Value::string("rst-1"));
    gate.set("checkedDate", crate::support::stamp(T0));
    gate.set("statusId", Value::string("closed"));
    gate.create(&f).unwrap();

    let res = sup.start_run(&f, "r2").unwrap();
    assert!(matches!(res, Started::Failed(_)));
    let r2_row = f
        .find(RUN)
        .unwrap()
        .eq("agentRunId", Value::string("r2"))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(text_of(&r2_row, "errorCode").as_deref(), Some("restore_closed"));

    // 2. Open the gate, then trigger an S0 secret freeze on project p1 -> start_run fails with kill_switch.
    let mut open = f.make_value(crate::backup::GATE).unwrap();
    open.set("restoreId", Value::string("rst-2"));
    open.set("checkedDate", crate::support::stamp(T0 + 1));
    open.set("statusId", Value::string("open"));
    open.create(&f).unwrap();
    ops::on_secret_match(&f, "p1", "deadbeef", "egress", T0 + 2).unwrap();

    let mut r3 = f.make_value(RUN).unwrap();
    r3.set("agentRunId", Value::string("r3"));
    r3.set("conversationId", Value::string("c1"));
    r3.set("statusId", Value::string(SUBMITTED));
    r3.create(&f).unwrap();

    let res = sup.start_run(&f, "r3").unwrap();
    assert!(matches!(res, Started::Failed(_)));
    let r3_row = f
        .find(RUN)
        .unwrap()
        .eq("agentRunId", Value::string("r3"))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(text_of(&r3_row, "errorCode").as_deref(), Some("kill_switch"));
}
