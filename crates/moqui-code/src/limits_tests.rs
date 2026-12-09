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

//! CAP-01 and CAP-02 (Agent Code plan 34 §8) on the catalog and the ledger. The broker cases are in
//! `egress/sec_tests.rs`; the CI half of CAP-01 is `scripts/check-limits.py`.

use std::sync::Arc;

use super::limits::{
    parse_rows, Actor, Ask, Catalog, ChangeError, Ledger, LimitKey, Refusal, Scope, BROKER_CALL, CHECKPOINT_GIT,
    ENTRY_POINTS, ENVIRONMENT_ID, HOST_OUTPUT, HOST_SPAWN,
};

fn person(may_raise: bool) -> Actor {
    Actor::Person {
        user_id: "ops".into(),
        may_raise,
    }
}

fn agent() -> Actor {
    Actor::Agent { run_id: "run-1".into() }
}

fn cell(resource: &str, dimension: &str) -> LimitKey {
    LimitKey::new(resource, "cell", "*", dimension)
}

fn sessions() -> [Ask; 1] {
    [Ask::work("sessions", 1)]
}

#[test]
fn the_seed_catalog_covers_every_entry_point_with_its_effective_settings() {
    let catalog = Catalog::seed().unwrap();
    assert_eq!(catalog.faults(), vec![], "seed faults");
    // each row resolves to the setting its enforcer applies
    let want = [
        (&HOST_SPAWN, "sessions", crate::host::DEFAULT_MAX_SESSIONS as u64),
        (&HOST_OUTPUT, "line-bytes", crate::host::MAX_LINE as u64),
        (&HOST_OUTPUT, "log-bytes", crate::host::MAX_LOG),
        (&CHECKPOINT_GIT, "git-processes", crate::checkpoint::MAX_GIT as u64),
        (&ENVIRONMENT_ID, "id-file-bytes", crate::environment::MAX_ID as u64),
    ];
    for (entry, dim, value) in want {
        assert_eq!(catalog.cell_value(entry, dim), Some(value), "{} {dim}", entry.id);
    }
    for entry in ENTRY_POINTS {
        for dim in entry.dimensions {
            assert!(catalog.cell_value(entry, dim).is_some(), "{} {dim}", entry.id);
        }
    }
}

#[test]
fn cap01_a_missing_row_disables_its_entry_point_at_startup() {
    let rows: Vec<_> = parse_rows(super::limits::SEED)
        .unwrap()
        .into_iter()
        .filter(|row| row.key != cell("compute", "sessions"))
        .collect();
    let ledger = Ledger::new(Catalog::new(rows).unwrap());
    assert!(ledger.catalog().disabled().contains("host.spawn"));
    let got = ledger.reserve(&HOST_SPAWN, &[Scope::cell()], &sessions(), "", 0);
    assert_eq!(got, Err(Refusal::Disabled("host.spawn")));
    // the other entry points still work
    let ask = [Ask::work("git-processes", 1)];
    assert!(ledger.reserve(&CHECKPOINT_GIT, &[Scope::cell()], &ask, "", 0).is_ok());
}

#[test]
fn cap01_a_row_with_an_unknown_enforcer_or_owner_disables_its_entry_point() {
    let text = super::limits::SEED.replace("enforcementId=\"checkpoint.git\"", "enforcementId=\"nobody\"");
    let catalog = Catalog::new(parse_rows(&text).unwrap()).unwrap();
    assert!(catalog.disabled().contains("checkpoint.git"));
    let text = super::limits::SEED.replace("ownerRole=\"Git\"", "ownerRole=\"Anyone\"");
    let catalog = Catalog::new(parse_rows(&text).unwrap()).unwrap();
    assert!(catalog.disabled().contains("checkpoint.git"));
}

#[test]
fn cap01_removing_a_row_at_runtime_blocks_new_admissions() {
    let ledger = Ledger::seed().unwrap();
    let held = ledger
        .reserve(&HOST_SPAWN, &[Scope::cell()], &sessions(), "", 0)
        .unwrap();
    ledger
        .change(&cell("compute", "sessions"), None, &person(false), "retire the pool")
        .unwrap();
    let got = ledger.reserve(&HOST_SPAWN, &[Scope::cell()], &sessions(), "", 0);
    assert_eq!(got, Err(Refusal::Disabled("host.spawn")));
    // the held session is use with no bound now: drain it
    assert_eq!(ledger.over_bound(), vec![cell("compute", "sessions")]);
    ledger.release(&held.id);
    assert_eq!(ledger.over_bound(), vec![]);
}

#[test]
fn cap01_a_process_host_with_no_session_row_starts_nothing() {
    let rows: Vec<_> = parse_rows(super::limits::SEED)
        .unwrap()
        .into_iter()
        .filter(|row| row.key != cell("compute", "sessions"))
        .collect();
    let ledger = Arc::new(Ledger::new(Catalog::new(rows).unwrap()));
    let dir = std::env::temp_dir().join(format!("agent-code-limits-{}", std::process::id()));
    let host = crate::host::ProcessHost::new(dir.join("logs"), 4).with_limits(ledger);
    let spec = crate::host::LaunchSpec {
        program: "/bin/true".into(),
        args: vec![],
        cwd: std::env::temp_dir(),
        env: vec![],
        pass_env: vec![],
    };
    let got = host.spawn(&spec, "s1");
    assert!(matches!(got, Err(crate::host::HostError::Limit(_))), "{:?}", got.err());
    assert_eq!(host.running(), 0);
}

#[test]
fn zero_is_a_hard_zero_and_an_unlisted_dimension_has_no_limit() {
    let ledger = Ledger::seed().unwrap();
    ledger
        .change(&cell("compute", "sessions"), Some(0), &person(false), "freeze")
        .unwrap();
    let got = ledger.reserve(&HOST_SPAWN, &[Scope::cell()], &sessions(), "", 0);
    assert!(matches!(got, Err(Refusal::Full { limit: 0, .. })), "{got:?}");
    let got = ledger.reserve(&HOST_SPAWN, &[Scope::cell()], &[Ask::work("gpu", 1)], "", 0);
    assert!(matches!(got, Err(Refusal::NoLimit { .. })), "{got:?}");
    // a chain with no cell scope has no ceiling: refused
    let got = ledger.reserve(
        &BROKER_CALL,
        &[Scope::new("run", "r1")],
        &[Ask::work("calls", 1)],
        "",
        0,
    );
    assert!(matches!(got, Err(Refusal::NoLimit { .. })), "{got:?}");
}

#[test]
fn cap02_limit_writes_are_out_of_agent_reach_and_raises_need_an_authorized_person() {
    let ledger = Ledger::seed().unwrap();
    let key = cell("compute", "sessions");
    assert_eq!(
        ledger.change(&key, Some(64), &agent(), "more"),
        Err(ChangeError::AgentRefused)
    );
    assert_eq!(
        ledger.change(&key, Some(1), &agent(), "less"),
        Err(ChangeError::AgentRefused)
    );
    assert_eq!(
        ledger.change(&key, None, &agent(), "gone"),
        Err(ChangeError::AgentRefused)
    );
    assert_eq!(
        ledger.change(&key, Some(64), &person(false), "more"),
        Err(ChangeError::NotAllowedToRaise)
    );
    assert_eq!(
        ledger.change(&key, Some(64), &person(true), " "),
        Err(ChangeError::NoReason)
    );
    // a new narrower row is a raise from nothing: it needs the permission too
    let project = LimitKey::new("compute", "project", "p1", "sessions");
    assert_eq!(
        ledger.change(&project, Some(2), &person(false), "cap"),
        Err(ChangeError::NotAllowedToRaise)
    );
    assert_eq!(ledger.change(&key, Some(64), &person(true), "load test"), Ok(2));
    let catalog = ledger.catalog();
    assert_eq!(catalog.row(&key).map(|r| (r.value, r.revision)), Some((64, 2)));
    assert_eq!(catalog.audit().len(), 1);
    assert!(catalog.audit()[0].contains("16 -> 64 rev=2 by=ops reason=load test"));
}

#[test]
fn cap02_a_decrease_stops_new_admissions_and_lists_use_to_drain() {
    let ledger = Ledger::seed().unwrap();
    let key = cell("compute", "sessions");
    let held: Vec<_> = (0..3)
        .map(|_| {
            ledger
                .reserve(&HOST_SPAWN, &[Scope::cell()], &sessions(), "", 0)
                .unwrap()
        })
        .collect();
    ledger.change(&key, Some(2), &person(false), "shrink").unwrap();
    assert!(matches!(
        ledger.reserve(&HOST_SPAWN, &[Scope::cell()], &sessions(), "", 0),
        Err(Refusal::Full { held: 3, limit: 2, .. })
    ));
    assert_eq!(ledger.over_bound(), vec![key.clone()]);
    ledger.release(&held[0].id);
    assert_eq!(ledger.over_bound(), vec![]);
    // at the bound: still full
    assert!(ledger
        .reserve(&HOST_SPAWN, &[Scope::cell()], &sessions(), "", 0)
        .is_err());
    ledger.release(&held[1].id);
    assert!(ledger
        .reserve(&HOST_SPAWN, &[Scope::cell()], &sessions(), "", 0)
        .is_ok());
}

#[test]
fn cap02_every_enclosing_scope_counts_and_a_refusal_charges_nothing() {
    let ledger = Ledger::seed().unwrap();
    let calls = [Ask::work("calls", 1)];
    let run = |id: &str| [Scope::cell(), Scope::new("run", id)];
    // the run row (60 a minute) stops one run
    for _ in 0..60 {
        ledger.reserve(&BROKER_CALL, &run("r1"), &calls, "", 1_000).unwrap();
    }
    let got = ledger.reserve(&BROKER_CALL, &run("r1"), &calls, "", 1_000);
    assert!(
        matches!(got, Err(Refusal::Full { ref key, .. }) if key.scope_type == "run" && key.scope_id == "r1"),
        "{got:?}"
    );
    assert_eq!(
        ledger.held(&cell("broker", "calls")),
        60,
        "the refusal charged the cell"
    );
    // nine more runs fill the cell row (600 a minute)
    for n in 2..=10 {
        for _ in 0..60 {
            ledger
                .reserve(&BROKER_CALL, &run(&format!("r{n}")), &calls, "", 1_000)
                .unwrap();
        }
    }
    let got = ledger.reserve(&BROKER_CALL, &run("r11"), &calls, "", 1_000);
    assert!(
        matches!(got, Err(Refusal::Full { ref key, .. }) if key.scope_type == "cell"),
        "{got:?}"
    );
    // a narrower row for one run lowers its bound only
    ledger
        .change(
            &LimitKey::new("broker", "run", "r12", "calls"),
            Some(0),
            &person(true),
            "quarantine",
        )
        .unwrap();
    let got = ledger.reserve(&BROKER_CALL, &run("r12"), &calls, "", 61_000);
    assert!(matches!(got, Err(Refusal::Full { limit: 0, .. })), "{got:?}");
    // the next window admits again
    assert!(ledger.reserve(&BROKER_CALL, &run("r1"), &calls, "", 61_000).is_ok());
}

#[test]
fn cap02_rate_uses_are_not_returned_by_a_release() {
    let ledger = Ledger::seed().unwrap();
    let asks = [Ask::work("in-flight", 1), Ask::work("calls", 1)];
    let chain = [Scope::cell(), Scope::new("run", "r1")];
    for _ in 0..60 {
        let booking = ledger.reserve(&BROKER_CALL, &chain, &asks, "", 5).unwrap();
        ledger.release(&booking.id);
    }
    assert_eq!(ledger.held(&cell("broker", "in-flight")), 0);
    assert!(matches!(
        ledger.reserve(&BROKER_CALL, &chain, &asks, "", 5),
        Err(Refusal::Full { .. })
    ));
}

#[test]
fn cap02_a_reconnect_books_its_overlap_before_the_old_stream_closes() {
    let ledger = Ledger::seed().unwrap();
    ledger
        .change(&cell("compute", "sessions"), Some(2), &person(false), "two streams")
        .unwrap();
    let a = ledger
        .reserve(&HOST_SPAWN, &[Scope::cell()], &sessions(), "", 0)
        .unwrap();
    let b = ledger
        .reserve(&HOST_SPAWN, &[Scope::cell()], &sessions(), "", 0)
        .unwrap();
    // the replacement for a is booked while a is open: both count, so it is refused at the bound
    assert!(ledger
        .reserve(&HOST_SPAWN, &[Scope::cell()], &sessions(), "", 0)
        .is_err());
    ledger.release(&a.id);
    let a2 = ledger
        .reserve(&HOST_SPAWN, &[Scope::cell()], &sessions(), "", 0)
        .unwrap();
    assert_eq!(ledger.held(&cell("compute", "sessions")), 2);
    ledger.release(&b.id);
    ledger.release(&a2.id);
    assert_eq!(ledger.held(&cell("compute", "sessions")), 0);
    assert_eq!(ledger.open(), 0);
}

#[test]
fn cap02_a_retried_effect_reuses_its_booking() {
    let ledger = Ledger::seed().unwrap();
    let asks = [Ask {
        dimension: "in-flight",
        work: 1,
        settle: 1,
    }];
    let chain = [Scope::cell()];
    let first = ledger.reserve(&BROKER_CALL, &chain, &asks, "effect-7", 0).unwrap();
    let again = ledger.reserve(&BROKER_CALL, &chain, &asks, "effect-7", 0).unwrap();
    assert!(!first.replayed);
    assert!(again.replayed);
    assert_eq!(first.id, again.id);
    assert_eq!(ledger.held(&cell("broker", "in-flight")), 2, "the retry charged again");
    // the same key with another ask is refused
    let other = [Ask::work("in-flight", 3)];
    assert_eq!(
        ledger.reserve(&BROKER_CALL, &chain, &other, "effect-7", 0),
        Err(Refusal::KeyReused("effect-7".into()))
    );
    // after release the settlement part keeps the booking: a late retry still reuses it
    ledger.release(&first.id);
    assert!(
        ledger
            .reserve(&BROKER_CALL, &chain, &asks, "effect-7", 0)
            .unwrap()
            .replayed
    );
    assert_eq!(ledger.held(&cell("broker", "in-flight")), 1);
}

#[test]
fn cap02_settlement_reserves_stay_available_until_the_enforcer_settles() {
    let ledger = Ledger::seed().unwrap();
    let chain = [Scope::cell()];
    // 8 in flight: 4 calls of work 1 and settle 1
    let ask = [Ask {
        dimension: "in-flight",
        work: 1,
        settle: 1,
    }];
    let booked: Vec<_> = (0..4)
        .map(|n| ledger.reserve(&BROKER_CALL, &chain, &ask, &format!("e{n}"), 0).unwrap())
        .collect();
    assert!(ledger
        .reserve(&BROKER_CALL, &chain, &[Ask::work("in-flight", 1)], "", 0)
        .is_err());
    for b in &booked {
        ledger.release(&b.id);
    }
    // the work came back; the four reserves did not, and new work cannot take them
    assert_eq!(ledger.held(&cell("broker", "in-flight")), 4);
    let fill: Vec<_> = (0..4)
        .map(|_| {
            ledger
                .reserve(&BROKER_CALL, &chain, &[Ask::work("in-flight", 1)], "", 0)
                .unwrap()
        })
        .collect();
    assert!(ledger
        .reserve(&BROKER_CALL, &chain, &[Ask::work("in-flight", 1)], "", 0)
        .is_err());
    // only the enforcer settles
    assert_eq!(ledger.settle(&booked[0].id, "host.ProcessHost"), Err(Refusal::NotOwner));
    ledger.settle(&booked[0].id, "limits.Ledger").unwrap();
    assert_eq!(
        ledger.settle(&booked[0].id, "limits.Ledger"),
        Err(Refusal::Unknown(booked[0].id.clone()))
    );
    assert!(ledger
        .reserve(&BROKER_CALL, &chain, &[Ask::work("in-flight", 1)], "", 0)
        .is_ok());
    for b in fill {
        ledger.release(&b.id);
    }
}

#[test]
fn the_catalog_refuses_a_repeated_key_and_a_bad_row() {
    let row = super::limits::SEED
        .lines()
        .find(|l| l.contains("ResourceLimit "))
        .unwrap()
        .to_string();
    let twice = format!("{row}\n{row}\n");
    assert!(Catalog::new(parse_rows(&twice).unwrap()).is_err());
    assert!(parse_rows(&row.replace("limitValue=\"16\"", "limitValue=\"many\"")).is_err());
    assert!(parse_rows(&row.replace(" dimension=\"sessions\"", "")).is_err());
}

#[test]
fn the_catalog_loads_from_the_resource_limit_entity_as_seeded() {
    let dir =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/agent-code/entity");
    let facade = moqui_core::testing::open_groups_with_components("logging", &[dir]);
    moqui_core::entity::load_feed::load_entity_xml_text(
        &facade,
        "AgentCodeLimitData.xml",
        super::limits::SEED,
        &moqui_core::entity::load_feed::LoadOptions::default(),
    )
    .unwrap();
    let loaded = Catalog::load(&facade).unwrap();
    let seed = Catalog::seed().unwrap();
    for row in parse_rows(super::limits::SEED).unwrap() {
        assert_eq!(loaded.row(&row.key), seed.row(&row.key), "{}", row.key);
    }
    assert_eq!(loaded.faults(), vec![]);
}
