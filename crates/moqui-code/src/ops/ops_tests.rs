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

//! The O0 rows of plan 16 §8: OP-S0-FREEZE, OP-SWITCH, OP-QUAR and OP-POSTMORTEM, plus the breaker and the closed
//! error list.

use std::path::PathBuf;

use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value;

use super::*;

fn facade() -> EntityFacade {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/agent-code/entity");
    moqui_core::testing::open_groups_with_components("logging", &[dir])
}

fn op() -> Actor {
    Actor::Operator("ops-1".to_owned())
}

fn target(project: &str) -> Target {
    Target {
        cell: "cell-1".to_owned(),
        project: project.to_owned(),
        driver: "claude".to_owned(),
        provider: "anthropic".to_owned(),
        model: "m-1".to_owned(),
    }
}

const SECRET: &str = "s3cr3t-value-0123456789abcdef";

#[test]
fn ops_s0_freeze_withholds_the_value_and_freezes_within_one_transaction() {
    let f = facade();
    let t = target("p1");
    let t0 = 1_000_000;
    let stream = admit(&f, Effect::Outbound, &t, "att-1", t0).unwrap().unwrap();
    let held = vec![SECRET.to_owned()];
    assert_eq!(
        screen_output(&f, "plain output", &held, "p1", "run-1", t0).unwrap(),
        None
    );
    let freeze = screen_output(&f, &format!("key={SECRET}"), &held, "p1", "run-1", t0 + 10)
        .unwrap()
        .expect("a match freezes");

    // The freeze is committed at once: well inside the 5 s bound.
    for effect in [
        Effect::Outbound,
        Effect::Publish,
        Effect::StartRun,
        Effect::Continue,
        Effect::ModelCall,
    ] {
        let denied = admit(&f, effect.clone(), &t, "att-1", t0 + 20).unwrap().unwrap_err();
        assert_eq!(denied.scope_id, "p1", "{effect:?}");
    }
    assert_eq!(
        admit(&f, Effect::Publish, &t, "att-1", t0 + 20)
            .unwrap()
            .unwrap_err()
            .scope,
        SwitchScope::Project,
        "the most restrictive switch decides"
    );
    assert!(
        admit(&f, Effect::Publish, &target("p2"), "att-9", t0 + 20)
            .unwrap()
            .is_ok(),
        "other projects run"
    );
    assert_eq!(
        renew(&f, &stream, &t, t0 + 500).unwrap(),
        Err(Some(Denied {
            scope: SwitchScope::Project,
            scope_id: "p1".to_owned(),
            generation: freeze.generation
        })),
        "an open stream loses its permit at the next renewal"
    );

    // Only typed fields and the HMAC are stored.
    let incident = f
        .find(INCIDENT)
        .unwrap()
        .eq("monitorIncidentId", Value::string(&freeze.incident_id))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(text_of(&incident, "opsSeverity").unwrap(), "S0");
    assert_eq!(text_of(&incident, "severity").unwrap(), "critical");
    assert_eq!(text_of(&incident, "errorClass").unwrap(), "secret.exposed");
    assert_eq!(text_of(&incident, "evidenceHmac").unwrap(), secret_hmac(SECRET));
    let mut stored = format!("{incident:?}");
    for row in f.find(SWITCH).unwrap().disable_authz().list().unwrap().into_values() {
        assert_eq!(
            text_of(&row, "incidentId").as_deref(),
            Some(freeze.incident_id.as_str())
        );
        stored.push_str(&format!("{row:?}"));
    }
    assert!(
        !stored.contains(SECRET) && !stored.contains("key="),
        "the value is not stored"
    );

    // The freeze stays until recovery checks pass, and only an operator clears it.
    let svc = Actor::IncidentService;
    assert_eq!(
        clear_switch(&f, &svc, SwitchScope::Project, "p1", t0 + 30).unwrap(),
        Err(OpsRefusal::NotAuthorized)
    );
    assert_eq!(
        clear_switch(&f, &op(), SwitchScope::Project, "p1", t0 + 30).unwrap(),
        Err(OpsRefusal::RecoveryUnchecked {
            incident_id: freeze.incident_id.clone()
        })
    );
    record_recovery(&f, &op(), &freeze.incident_id, t0 + 40)
        .unwrap()
        .unwrap();
    for scope in [
        SwitchScope::Project,
        SwitchScope::LandingHold,
        SwitchScope::EgressLockdown,
    ] {
        clear_switch(&f, &op(), scope, "p1", t0 + 50).unwrap().unwrap();
    }
    assert!(admit(&f, Effect::Outbound, &t, "att-2", t0 + 60).unwrap().is_ok());
}

#[test]
fn ops_switch_only_trusted_actors_change_switches_and_permits_expire_within_one_second() {
    let f = facade();
    let t = target("p1");
    let agent = Actor::Agent("run-1".to_owned());
    assert_eq!(
        set_switch(&f, &agent, SwitchScope::Fleet, ALL, "x", 0).unwrap(),
        Err(OpsRefusal::NotAuthorized),
        "the agent has no switch route"
    );
    assert_eq!(
        record_recovery(&f, &agent, "INC", 0).unwrap(),
        Err(OpsRefusal::NotAuthorized)
    );
    assert_eq!(generation(&f).unwrap(), 0);

    let permit = admit(&f, Effect::ModelCall, &t, "att-1", 0).unwrap().unwrap();
    assert_eq!(permit.expire_ms, PERMIT_MS);
    assert!(
        permit.live(999) && !permit.live(1_000),
        "the receiver deadline is strict"
    );
    assert_eq!(
        renew(&f, &permit, &t, 1_000).unwrap(),
        Err(None),
        "an expired permit does not renew"
    );
    let renewed = renew(&f, &permit, &t, 900).unwrap().unwrap();
    assert_eq!(renewed.expire_ms, 1_900);

    // Each scope denies only its effects.
    let g1 = set_switch(&f, &op(), SwitchScope::Model, "m-1", "bad output", 950)
        .unwrap()
        .unwrap();
    let g2 = set_switch(&f, &op(), SwitchScope::Tool, "bash", "abuse", 950)
        .unwrap()
        .unwrap();
    assert!(g2 > g1 && g1 > 0, "each change raises the generation");
    assert_eq!(generation(&f).unwrap(), g2);
    assert_eq!(
        renew(&f, &renewed, &t, 960).unwrap().unwrap_err().unwrap().scope,
        SwitchScope::Model
    );
    assert!(admit(&f, Effect::StartRun, &t, "a", 960).unwrap().is_err());
    assert!(
        admit(&f, Effect::Continue, &t, "a", 960).unwrap().is_ok(),
        "a model switch leaves tools and steps"
    );
    let bash = Effect::ToolCall {
        tool: "bash".to_owned(),
    };
    assert_eq!(
        admit(&f, bash.clone(), &t, "a", 960).unwrap().unwrap_err().scope,
        SwitchScope::Tool
    );
    assert!(admit(
        &f,
        Effect::ToolCall {
            tool: "read".to_owned()
        },
        &t,
        "a",
        960
    )
    .unwrap()
    .is_ok());
    let other = Target {
        model: "m-2".to_owned(),
        ..t.clone()
    };
    assert!(admit(&f, Effect::ModelCall, &other, "a", 960).unwrap().is_ok());

    // The fleet switch wins over all others.
    set_switch(&f, &Actor::IncidentService, SwitchScope::Fleet, ALL, "S0", 970)
        .unwrap()
        .unwrap();
    assert_eq!(
        admit(&f, bash, &t, "a", 980).unwrap().unwrap_err().scope,
        SwitchScope::Fleet
    );
    let g = clear_switch(&f, &op(), SwitchScope::Fleet, ALL, 990).unwrap().unwrap();
    assert!(g > g2, "a clear raises the generation too");
    assert_eq!(active(&f).unwrap().len(), 2);
    assert_eq!(
        clear_switch(&f, &op(), SwitchScope::Cell, "none", 990).unwrap(),
        Err(OpsRefusal::Missing)
    );

    // A landing hold refuses only publication.
    set_switch(&f, &op(), SwitchScope::LandingHold, ALL, "audit", 995)
        .unwrap()
        .unwrap();
    assert!(admit(&f, Effect::Publish, &other, "a", 996).unwrap().is_err());
    assert!(admit(&f, Effect::Outbound, &other, "a", 996).unwrap().is_ok());
}

#[test]
fn ops_quar_two_distinct_crashes_quarantine_the_run() {
    let f = facade();
    let mut run = f.make_value(RUN).unwrap();
    run.set("agentRunId", Value::string("run-q"));
    run.create(&f).unwrap();
    let crash = |attempt: &str| record_crash(&f, "run-q", attempt, ErrorClass::RunnerCrash, 5).unwrap();
    assert_eq!(crash("att-1"), CrashVerdict::Restart);
    assert_eq!(crash("att-1"), CrashVerdict::Restart, "the same attempt counts once");
    assert!(auto_start_allowed(&f, "run-q").unwrap());
    assert_eq!(crash("att-2"), CrashVerdict::Quarantine);
    assert!(!auto_start_allowed(&f, "run-q").unwrap(), "no third automatic start");
    let row = f
        .find(RUN)
        .unwrap()
        .eq("agentRunId", Value::string("run-q"))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(text_of(&row, "quarantined").as_deref(), Some("Y"));
    assert!(auto_start_allowed(&f, "run-other").unwrap());
}

#[test]
fn ops_postmortem_s0_and_s1_need_a_postmortem_link_to_close() {
    let f = facade();
    let freeze = on_secret_match(&f, "p1", "run-1", SECRET, 0).unwrap();
    let id = &freeze.incident_id;
    assert_eq!(
        close_incident(&f, &Actor::IncidentService, id, 1).unwrap(),
        Err(OpsRefusal::NotAuthorized)
    );
    assert_eq!(
        close_incident(&f, &op(), id, 1).unwrap(),
        Err(OpsRefusal::PostmortemMissing)
    );
    assert_eq!(
        link_postmortem(&f, &Actor::Agent("run-1".to_owned()), id, "pm-1", 2).unwrap(),
        Err(OpsRefusal::NotAuthorized)
    );
    link_postmortem(&f, &op(), id, "2026-12-09-secret-exposed", 2)
        .unwrap()
        .unwrap();
    close_incident(&f, &op(), id, 3).unwrap().unwrap();
    assert_eq!(
        close_incident(&f, &op(), "INC-none", 3).unwrap(),
        Err(OpsRefusal::Missing)
    );

    // An S2 incident closes without one.
    let mut minor = f.make_value(INCIDENT).unwrap();
    minor.set("monitorIncidentId", Value::string("INC-S2"));
    minor.set("opsSeverity", Value::string("S2"));
    minor.create(&f).unwrap();
    close_incident(&f, &op(), "INC-S2", 4).unwrap().unwrap();
}

#[test]
fn ops_breaker_opens_after_five_failures_in_a_minute_and_probes_after_thirty_seconds() {
    let mut b = Breaker::default();
    for t in [0, 10_000, 20_000, 30_000] {
        b.failure(t);
    }
    b.failure(61_000);
    assert!(!b.is_open(), "the first failure left the window");
    b.failure(62_000);
    assert!(b.is_open());
    assert_eq!(b.gate(70_000), Gate::Deny);
    assert_eq!(b.gate(92_000), Gate::Probe);
    assert_eq!(b.gate(92_001), Gate::Deny, "one probe only");
    b.failure(93_000);
    assert_eq!(b.gate(110_000), Gate::Deny, "a failed probe waits a full cool time");
    assert_eq!(b.gate(123_000), Gate::Probe);
    b.success();
    assert_eq!(b.gate(123_001), Gate::Allow);
}

#[test]
fn ops_error_record_uses_closed_lists() {
    assert_eq!(ErrorClass::parse("secret.exposed"), Some(ErrorClass::SecretExposed));
    assert_eq!(ErrorClass::parse("whatever"), None);
    for class in ErrorClass::ALL {
        assert_eq!(ErrorClass::parse(class.as_str()), Some(*class));
    }
    let record = ErrorRecord::new(ErrorScope::Run, ErrorClass::SecretExposed);
    assert_eq!(record.retryable, Retryable::AfterApproval);
    assert_eq!(
        ErrorRecord::new(ErrorScope::Node, ErrorClass::NodeLost).retryable,
        Retryable::Yes
    );
    assert_eq!(Severity::parse("S1"), Some(Severity::S1));
    assert!(Severity::S1.needs_postmortem() && !Severity::S2.needs_postmortem());
    assert_eq!(SwitchScope::parse("egressLockdown"), Some(SwitchScope::EgressLockdown));
}
