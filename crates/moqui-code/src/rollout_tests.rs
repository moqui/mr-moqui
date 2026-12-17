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

//! The O2 rows of plan 16 §8 that run without a cluster: OP-PIN, OP-COHORT, OP-ROUTE, OP-ABORT, OP-BUDGET and
//! OP-WAVE, plus the step gates and the SipHash vectors.

use std::path::PathBuf;

use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value;

use crate::rollout::analysis::{analyze, Metric, Observation, Rate, Verdict};
use crate::rollout::cohort::{assign, bucket, siphash24, Color, Tester};
use crate::rollout::gateway::{green_share, http_route, reconciled, Backends, RouteIntent};
use crate::rollout::waves::{
    deploy_window, may_start, plan, Cell, CellHealth, FastPath, StartRefusal, Traffic, WaveRun, WaveStatus,
};
use crate::rollout::{self, decide, Decision, Kind, Next, StartSpec, Status, STEPS};

const T0: i64 = 1_765_270_800_000; // Tuesday 2025-12-09 09:00 UTC
const H: i64 = 3_600_000;

fn facade() -> EntityFacade {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/agent-code/entity");
    moqui_core::testing::open_groups_with_components("logging", &[dir])
}

#[test]
fn siphash_matches_the_reference_vectors() {
    let key: [u8; 16] = core::array::from_fn(|i| u8::try_from(i).unwrap());
    let msg: Vec<u8> = (0..15).collect();
    assert_eq!(siphash24(&key, &[]), 0x726f_db47_dd0e_0e31);
    assert_eq!(siphash24(&key, &msg[..8]), 0x93f5_f579_9a93_2462);
    assert_eq!(siphash24(&key, &msg), 0xa129_ca61_49be_45e5);
}

#[test]
fn op_cohort_one_percent_of_100000_keys_is_green_and_stable() {
    let salt = [7u8; 16];
    let green = (0..100_000)
        .filter(|i| assign(&salt, &format!("project-{i}"), Tester::None, None, 100) == Color::Green)
        .count();
    assert!((900..=1_100).contains(&green), "{green}");
    for i in 0..1_000 {
        let key = format!("project-{i}");
        assert_eq!(bucket(&salt, &key), bucket(&salt, &key));
    }
    // another salt gives another cohort
    let other = (0..1_000)
        .filter(|i| bucket(&salt, &format!("project-{i}")) != bucket(&[8u8; 16], &format!("project-{i}")))
        .count();
    assert!(other > 900);
    // forced cohorts come from server state: staff at step 1, staff and opt-in after
    assert_eq!(assign(&salt, "p", Tester::Staff, Some(Tester::Staff), 0), Color::Green);
    assert_eq!(assign(&salt, "p", Tester::OptIn, Some(Tester::Staff), 0), Color::Blue);
    assert_eq!(assign(&salt, "p", Tester::OptIn, Some(Tester::OptIn), 0), Color::Green);
    assert_eq!(assign(&salt, "p", Tester::None, Some(Tester::OptIn), 0), Color::Blue);
}

#[test]
fn steps_wait_for_time_and_samples_then_expire_at_the_deadline() {
    // step 3: 1%, 24 h, 200 runs, deadline 72 h
    assert_eq!(decide(2, 23 * H, 500, &Verdict::Pass), Decision::Wait);
    assert_eq!(decide(2, 24 * H, 199, &Verdict::Pass), Decision::Wait);
    assert_eq!(decide(2, 24 * H, 200, &Verdict::Hold), Decision::Wait);
    assert_eq!(decide(2, 24 * H, 200, &Verdict::Pass), Decision::Advance);
    assert_eq!(decide(2, 72 * H, 10, &Verdict::Pass), Decision::Expire);
    assert_eq!(decide(2, H, 0, &Verdict::Abort("s0")), Decision::Abort("s0"));
    // step 6 goes to 100%
    assert_eq!(decide(5, 12 * H, 500, &Verdict::Pass), Decision::Promote);
    assert_eq!(STEPS[1].deadline_ms(), 72 * H);
    assert_eq!(
        STEPS.iter().map(|s| s.weight_bp).collect::<Vec<_>>(),
        [0, 0, 100, 500, 2_500, 5_000, 10_000]
    );
}

#[test]
fn analysis_aborts_on_s0_or_a_significant_regression_and_holds_without_samples() {
    let fivexx = |b: u64, g: u64, n: u64| {
        (
            Metric::Http5xx,
            Observation::Rate {
                blue: Rate::new(b, n),
                green: Rate::new(g, n),
                floor: 1_000,
            },
        )
    };
    // 0.2% against 1.5% over 4 000 requests each: worse by 1.3 points and significant
    let (verdict, checks) = analyze(0, &[fivexx(8, 60, 4_000)]).unwrap();
    assert_eq!(verdict, Verdict::Abort("http.5xx"));
    assert_eq!(checks[0].sample, 4_000);
    // the same rates below the floor hold the step
    assert_eq!(analyze(0, &[fivexx(1, 8, 500)]).unwrap().0, Verdict::Hold);
    // worse by less than 0.5 points passes
    assert_eq!(analyze(0, &[fivexx(8, 20, 4_000)]).unwrap().0, Verdict::Pass);
    // S0 aborts with no samples
    assert_eq!(analyze(1, &[]).unwrap().0, Verdict::Abort("s0"));
    // success drops 10 points over 400 runs each
    let success = (
        Metric::RunSuccess,
        Observation::Rate {
            blue: Rate::new(360, 400),
            green: Rate::new(320, 400),
            floor: 200,
        },
    );
    assert_eq!(analyze(0, &[success]).unwrap().0, Verdict::Abort("run.success"));
    let cost = |g: f64| {
        (
            Metric::TokenCost,
            Observation::Ratio {
                blue: 1.0,
                green: g,
                blue_n: 40,
                green_n: 40,
                floor: 30,
            },
        )
    };
    assert_eq!(analyze(0, &[cost(1.10)]).unwrap().0, Verdict::Pass);
    assert_eq!(analyze(0, &[cost(1.20)]).unwrap().0, Verdict::Abort("token.cost"));
    assert!(analyze(0, &vec![cost(1.0); 13]).is_err());
}

#[test]
fn op_route_a_path_canary_leaves_other_paths_blue_and_returns_on_expiry() {
    let backends = Backends {
        blue: "moqui-blue".into(),
        green: "moqui-green".into(),
        port: 8080,
    };
    let targeted = vec!["/api/search".to_string()];
    let intent = |bp| RouteIntent {
        name: "moqui-cell",
        namespace: "moqui",
        gateway: "cell-gw",
        host: "cell-1.example.test",
        rollout_id: "R1",
        step: 3,
        targeted: &targeted,
        green_bp: bp,
    };
    let route = http_route(&intent(500), &backends);
    assert_eq!(green_share(&route, "/api/search", "moqui-green"), 500);
    assert_eq!(green_share(&route, "/api/search/x", "moqui-green"), 500);
    assert_eq!(green_share(&route, "/api/searchy", "moqui-green"), 0);
    assert_eq!(green_share(&route, "/api/runs", "moqui-green"), 0);
    assert_eq!(route["metadata"]["labels"]["moqui.rollout/id"], "R1");
    // the deadline passes with too few samples: the rollout holds and the route writes weight 0
    assert_eq!(decide(3, 72 * H, 3, &Verdict::Hold), Decision::Expire);
    let back = http_route(&intent(0), &backends);
    assert_eq!(green_share(&back, "/api/search", "moqui-green"), 0);
    // the bake starts only after the controller accepts the current generation
    let mut observed = back.clone();
    observed["metadata"]["generation"] = 4.into();
    assert!(!reconciled(&observed));
    observed["status"] = serde_json::json!({"parents": [{"conditions": [{"type": "Accepted", "status": "True", "observedGeneration": 3}]}]});
    assert!(!reconciled(&observed));
    observed["status"]["parents"][0]["conditions"][0]["observedGeneration"] = 4.into();
    assert!(reconciled(&observed));
}

fn cell(id: &str, cloud: &str, canary: bool, traffic: Traffic) -> Cell {
    Cell {
        id: id.into(),
        cloud: cloud.into(),
        staging: id.starts_with("stage"),
        canary,
        traffic,
    }
}

#[test]
fn op_wave_a_failure_in_wave_2_rolls_back_and_waves_3_to_5_never_start() {
    let mut cells = vec![
        cell("stage-1", "aws", false, Traffic::Low),
        cell("canary-1", "aws", true, Traffic::Low),
        cell("low-1", "gcp", false, Traffic::Low),
        cell("high-1", "aws", false, Traffic::High),
    ];
    for i in 0..8 {
        let cloud = ["aws", "gcp", "azure"][i % 3];
        cells.push(cell(&format!("c{i}"), cloud, false, Traffic::High));
    }
    let groups = plan(&cells);
    let waves: Vec<u8> = groups.iter().map(|g| g.wave).collect();
    assert_eq!(&waves[..5], [0, 1, 2, 2, 3]);
    assert!(groups[1].one_box);
    // wave 4 is 25% of the 8 remaining cells; groups change at most one cell per cloud, wave 5 at most 3 cells
    let w4: usize = groups.iter().filter(|g| g.wave == 4).map(|g| g.cells.len()).sum();
    assert_eq!(w4, 2);
    for g in &groups {
        let mut clouds: Vec<&str> = g
            .cells
            .iter()
            .map(|c| cells.iter().find(|x| &x.id == c).unwrap().cloud.as_str())
            .collect();
        clouds.sort_unstable();
        clouds.dedup();
        assert_eq!(clouds.len(), g.cells.len(), "{g:?}");
        if g.wave == 5 {
            assert!(g.cells.len() <= 3);
        }
    }
    let mut run = WaveRun::new(groups);
    run.begin(T0).unwrap();
    assert!(run.begin(T0).is_none(), "a second group started while one bakes");
    assert!(!run.bake(T0 + H, 0, false), "wave 0 needs the test suite");
    assert!(run.bake(T0 + H, 0, true));
    run.begin(T0 + H).unwrap();
    assert!(!run.bake(T0 + 2 * H, 99, true), "the one-box needs 100 runs");
    assert!(run.bake(T0 + 2 * H, 100, true));
    let g = run.begin(T0 + 2 * H).unwrap();
    assert_eq!((g.wave, g.cells.clone()), (2, vec!["canary-1".to_string()]));
    assert!(run.bake(T0 + 14 * H, 0, true));
    assert_eq!(run.begin(T0 + 14 * H).unwrap().cells, ["low-1"]);
    // green fails only in wave 2
    let back = run.alarm();
    assert_eq!(back, ["stage-1", "canary-1", "low-1"]);
    assert_eq!(run.status, WaveStatus::RolledBack);
    assert!(run.begin(T0 + 30 * H).is_none());
    assert!(!run.started().contains(&"high-1".to_string()));
    assert_eq!(run.records.len(), 3);
    assert_eq!(run.records[1].runs, 100);
}

#[test]
fn op_budget_no_rollout_without_budget_unless_a_fast_path_has_two_seniors() {
    let ok = CellHealth {
        open_s0_or_s1: false,
        budget_left: 0.4,
    };
    let spent = CellHealth {
        open_s0_or_s1: false,
        budget_left: 0.0,
    };
    assert_eq!(may_start(ok, true, None, false), Ok(()));
    assert_eq!(may_start(spent, true, None, false), Err(StartRefusal::Unhealthy));
    assert_eq!(
        may_start(
            CellHealth {
                open_s0_or_s1: true,
                ..ok
            },
            true,
            None,
            false
        ),
        Err(StartRefusal::Unhealthy)
    );
    assert_eq!(may_start(ok, false, None, false), Err(StartRefusal::OutsideWindow));
    let seniors = vec!["ana".to_string(), "bo".to_string(), "cy".to_string()];
    let two = vec!["ana".to_string(), "bo".to_string()];
    let same = vec!["ana".to_string(), "ana".to_string()];
    let junior = vec!["ana".to_string(), "dee".to_string()];
    let fast = |approvers| {
        Some(FastPath {
            approvers,
            seniors: &seniors,
        })
    };
    assert_eq!(may_start(spent, false, fast(&two), false), Ok(()));
    assert_eq!(may_start(spent, true, fast(&same), false), Err(StartRefusal::Approvals));
    assert_eq!(
        may_start(spent, true, fast(&junior), false),
        Err(StartRefusal::Approvals)
    );
    assert_eq!(
        may_start(spent, true, fast(&two), true),
        Err(StartRefusal::FastPathBusy)
    );
    // the deploy window: Tuesday 09:00 UTC, Friday afternoon, Saturday, a holiday, an offset
    assert!(deploy_window(T0, 0, &[]));
    assert!(!deploy_window(T0 - H, 0, &[]));
    assert!(!deploy_window(T0 + 3 * 24 * H + 4 * H, 0, &[]), "Friday 13:00");
    assert!(deploy_window(T0 + 3 * 24 * H + 2 * H, 0, &[]), "Friday 11:00");
    assert!(!deploy_window(T0 + 4 * 24 * H + 2 * H, 0, &[]), "Saturday");
    assert!(!deploy_window(T0 + 2 * H, 0, &[jiff::civil::date(2025, 12, 9)]));
    assert!(!deploy_window(T0, -300, &[]), "04:00 in UTC-5");
}

fn spec<'a>(cell: &'a str, routes: &'a [String]) -> StartSpec<'a> {
    StartSpec {
        cell,
        kind: Kind::Image,
        started_by: "rel-1",
        blue: "sha256:blue",
        green: "sha256:green",
        route_match: routes,
        health: CellHealth {
            open_s0_or_s1: false,
            budget_left: 1.0,
        },
        in_window: true,
        fast_path: None,
    }
}

fn pass() -> Vec<(Metric, Observation)> {
    vec![(
        Metric::Http5xx,
        Observation::Rate {
            blue: Rate::new(2, 2_000),
            green: Rate::new(2, 2_000),
            floor: 1_000,
        },
    )]
}

#[test]
fn op_pin_a_run_admitted_on_blue_ends_on_blue_after_promotion() {
    let facade = facade();
    let id = rollout::start(&facade, &spec("cell-1", &[]), T0).unwrap().unwrap();
    // one rollout per cell
    assert_eq!(
        rollout::start(&facade, &spec("cell-1", &[]), T0).unwrap(),
        Err(StartRefusal::CellBusy)
    );
    let first = rollout::admit(&facade, &id, "run-1", "project-1", Tester::None, T0).unwrap();
    assert_eq!((first.color, first.digest.as_str()), (Color::Blue, "sha256:blue"));
    let staff = rollout::admit(&facade, &id, "run-s", "project-1", Tester::Staff, T0).unwrap();
    assert_eq!(staff.color, Color::Green);
    let mut now = T0;
    let mut seen = Vec::new();
    loop {
        now += 24 * H;
        match rollout::evaluate(&facade, &id, now, 1_000, 0, &pass()).unwrap() {
            Next::Advanced(step) => seen.push(step),
            Next::Promoted => break,
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(seen, [1, 2, 3, 4, 5]);
    let loaded = rollout::load(&facade, &id).unwrap().unwrap();
    assert_eq!((loaded.status, loaded.route_weight()), (Status::Promoted, 10_000));
    // a retry or a restore of run-1 keeps blue; a new run gets green
    assert_eq!(
        rollout::admit(&facade, &id, "run-1", "project-1", Tester::None, now).unwrap(),
        first
    );
    assert_eq!(
        rollout::admit(&facade, &id, "run-2", "project-1", Tester::None, now)
            .unwrap()
            .color,
        Color::Green
    );
    assert_eq!(
        rollout::evaluate(&facade, &id, now, 0, 1, &[]).unwrap(),
        Next::Settled(Status::Promoted)
    );
    // the cell is free again
    assert!(rollout::start(&facade, &spec("cell-1", &[]), now).unwrap().is_ok());
}

#[test]
fn op_abort_green_over_the_5xx_threshold_aborts_sets_weight_zero_and_opens_an_incident() {
    let facade = facade();
    let routes = vec!["/api/search".to_string()];
    let id = rollout::start(&facade, &spec("cell-2", &routes), T0).unwrap().unwrap();
    assert_eq!(
        rollout::evaluate(&facade, &id, T0 + 3 * H, 30, 0, &pass()).unwrap(),
        Next::Advanced(1)
    );
    assert_eq!(
        rollout::evaluate(&facade, &id, T0 + 28 * H, 150, 0, &pass()).unwrap(),
        Next::Advanced(2)
    );
    let failing = vec![(
        Metric::Http5xx,
        Observation::Rate {
            blue: Rate::new(4, 2_000),
            green: Rate::new(40, 2_000),
            floor: 1_000,
        },
    )];
    let Next::Aborted(incident) = rollout::evaluate(&facade, &id, T0 + 30 * H, 10, 0, &failing).unwrap() else {
        panic!("not aborted");
    };
    let loaded = rollout::load(&facade, &id).unwrap().unwrap();
    assert_eq!(
        (loaded.status, loaded.step, loaded.route_weight()),
        (Status::Aborted, 2, 0)
    );
    assert_eq!(loaded.route_match, routes);
    assert_eq!(loaded.incident_id.as_deref(), Some(incident.as_str()));
    let row = facade
        .find("moqui.monitor.MonitorIncident")
        .unwrap()
        .eq("monitorIncidentId", Value::string(&incident))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    assert_eq!(
        crate::support::text_of(&row, "errorClass").as_deref(),
        Some("rollout.abort")
    );
    assert_eq!(
        crate::support::text_of(&row, "resourceIds").as_deref(),
        Some(id.as_str())
    );
    // new admissions go blue; the checks of each step are kept
    assert_eq!(
        rollout::admit(&facade, &id, "run-9", "project-9", Tester::Staff, T0 + 31 * H)
            .unwrap()
            .color,
        Color::Blue
    );
    let checks = facade
        .find(rollout::CHECK)
        .unwrap()
        .eq("rolloutId", Value::string(&id))
        .disable_authz()
        .list()
        .unwrap();
    assert_eq!(checks.len(), 3);
}

#[test]
fn a_step_without_samples_holds_at_its_deadline() {
    let facade = facade();
    let id = rollout::start(&facade, &spec("cell-3", &[]), T0).unwrap().unwrap();
    assert_eq!(
        rollout::evaluate(&facade, &id, T0 + 3 * H, 5, 0, &pass()).unwrap(),
        Next::Wait
    );
    assert_eq!(
        rollout::evaluate(&facade, &id, T0 + 72 * H, 5, 0, &pass()).unwrap(),
        Next::Held
    );
    let loaded = rollout::load(&facade, &id).unwrap().unwrap();
    assert_eq!((loaded.status, loaded.route_weight()), (Status::Held, 0));
}
