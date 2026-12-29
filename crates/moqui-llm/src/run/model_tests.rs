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

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_core::search::semantic::Embedder as _;
use moqui_lib::object::Value;
use rust_decimal::Decimal;
use serde_json::json;

use super::super::{events, grant_agent_use, spend, start_run, wait_for, RunState, StartRequest, RUN};
use super::*;
use crate::conf::{LlmConf, ReasoningLevel};
use crate::provider::fake::{self, Step};
use crate::text_of;

pub(crate) const USER: &str = "model.tester";
pub(crate) const WAIT: Duration = Duration::from_secs(15);

/// A registry with two models on an endpoint elsewhere and, when `near`, two on a local one, and `binds`.
fn registry(near: bool, binds: &str) -> Registry {
    let near = if near {
        r#"<endpoint id="near" protocol="fake" local="true"/>
            <model id="near-mid" endpoint="near" name="m" tier="balanced"/>
            <model id="near-fast" endpoint="near" name="f" tier="fast"/>"#
    } else {
        ""
    };
    let conf = format!(
        r#"<moqui-conf><llm-facade><endpoint id="far" protocol="fake"/>
            <model id="far-mid" endpoint="far" name="m" tier="balanced"/>
            <model id="far-fast" endpoint="far" name="f" tier="fast"/>
            <model id="far-off" endpoint="far" name="o" tier="balanced" disabled="true"/>{near}{binds}
        </llm-facade></moqui-conf>"#
    );
    Registry::from_conf(&LlmConf::from_conf_text(&conf).unwrap())
}

fn agent(id: &str, feature: Option<&str>) -> AgentDef {
    AgentDef {
        agent_id: id.to_string(),
        feature_id: feature.map(str::to_string),
        ..AgentDef::default()
    }
}

/// The model, its reasoning level and what it fell back from.
fn said(target: Result<Target, Error>) -> (String, ReasoningLevel, Option<String>) {
    let target = target.unwrap();
    (target.model.id, target.reasoning, target.fell_back_from)
}

#[test]
fn a_worker_has_the_model_bound_to_its_feature_else_its_managers() {
    let bound = r#"<bind feature="assist" model="far-mid" reasoning="medium"/>
        <bind feature="explore" model="near-mid" reasoning="high"/>"#;
    let registry = registry(true, bound);
    let manager = agent("dev", Some("assist"));
    let of = |worker: &AgentDef, chose| said(of_worker(&registry, worker, &manager, chose));
    let mid = |level| ("far-mid".to_string(), level, None);
    let fast = |level| ("far-fast".to_string(), level, None);
    let near = ("near-mid".to_string(), ReasoningLevel::High, None);

    // bound: its own, whatever tier the user picked for the manager; a worker that names no feature has its own name's
    assert_eq!(of(&agent("w", Some("explore")), None), near);
    assert_eq!(of(&agent("w", Some("explore")), Some(Tier::Fast)), near);
    assert_eq!(of(&agent("explore", None), None), near);
    // not bound: the manager's, with the tier the user picked, at the worker's own reasoning level when it has one
    let mut review = agent("review", None);
    assert_eq!(of(&review, None), mid(ReasoningLevel::Medium));
    assert_eq!(of(&review, Some(Tier::Fast)), fast(ReasoningLevel::Medium));
    review.reasoning = Some(ReasoningLevel::Low);
    assert_eq!(of(&review, None), mid(ReasoningLevel::Low));
    // its own tier comes before the manager's model, and after a binding
    review.tier = Some(Tier::Fast);
    assert_eq!(of(&review, None), fast(ReasoningLevel::Low));
    review.feature_id = Some("explore".to_string());
    assert_eq!(of(&review, None).0, "near-mid");
}

#[test]
fn local_only_goes_down_to_a_worker() {
    let held = |near: bool, binds: &str, worker: &AgentDef, manager_local: bool| {
        let registry = registry(near, binds);
        let mut manager = agent("dev", Some("assist"));
        manager.local_only = manager_local;
        let target = of_worker(&registry, worker, &manager, None);
        // where its calls go when the endpoint is down is held the same way
        let local_only = keeps_local_under(&registry, worker, Some(&manager));
        if let Ok(target) = &target {
            assert!(!local_only || target.endpoint.local, "{}", target.model.id);
            let next = registry.unreachable_fallback(target, local_only);
            assert!(!local_only || next.is_none_or(|next| next.endpoint.local));
        }
        target
    };
    let explore = agent("explore", None);
    let near = r#"<bind feature="assist" model="near-mid"/><bind feature="explore" model="far-mid" fallback="FALL"/>"#;
    let to = |fallback: &str| near.replace("FALL", fallback);

    // a binding elsewhere under a local manager: its local fallback, else the manager's model, and either says so
    let from = Some("far-mid".to_string());
    let (model, _, fell) = said(held(true, &to("near-fast"), &explore, true));
    assert_eq!((model.as_str(), fell), ("near-fast", from.clone()));
    let (model, _, fell) = said(held(true, &to("far-fast"), &explore, true));
    assert_eq!((model.as_str(), fell), ("near-mid", from.clone()));
    // the manager's feature keeps to local ones as its agent may
    let by_feature = to("far-fast").replace(r#"model="near-mid""#, r#"model="near-mid" local-only="true""#);
    assert_eq!(said(held(true, &by_feature, &explore, false)).0, "near-mid");
    assert_eq!(said(held(true, &to("far-fast"), &explore, false)).0, "far-mid");

    // no local model: refused, naming why, and so is a local worker of a manager elsewhere
    let far = r#"<bind feature="assist" model="far-mid"/><bind feature="explore" model="far-mid"/>"#;
    let error = held(false, far, &explore, true).unwrap_err().to_string();
    assert!(
        error.contains("agent explore keeps to local models, as its manager does"),
        "{error}"
    );
    assert!(error.contains("endpoint far of model far-mid is not local"), "{error}");
    let mut own = agent("review", None);
    own.local_only = true;
    let error = held(true, far, &own, false).unwrap_err().to_string();
    assert!(
        error.contains("agent review keeps to local models, as it does"),
        "{error}"
    );

    // a binding that cannot take a call for another reason is an error, not the manager's model
    let off = r#"<bind feature="assist" model="near-mid"/><bind feature="explore" model="far-off"/>"#;
    for local in [true, false] {
        let error = held(true, off, &explore, local).unwrap_err().to_string();
        assert!(error.contains("model far-off is disabled"), "{error}");
    }
}

pub(crate) struct Bed {
    pub ctx: ExecutionContext,
    pub factory: Arc<ExecutionContextFactory>,
    pub facade: EntityFacade,
}

pub(crate) fn row(facade: &EntityFacade, entity: &str, fields: &[(&str, &str)]) {
    let mut value = facade.make_value(entity).unwrap();
    for (field, text) in fields {
        value.set(*field, Value::string(*text));
    }
    value.create(facade).unwrap();
}

/// `assist` with the workers `explore` and `review`; each model is on an endpoint of its own, `<name>-a` and so on.
/// Those of `near`, and `own` where it is bound, are local. `binds` are the conf's, with NAME for `name`.
pub(crate) fn bed(name: &str, binds: &str) -> Bed {
    let conf = format!(
        r#"<moqui-conf><llm-facade>
            <endpoint id="NAME-a" protocol="fake"/><endpoint id="NAME-b" protocol="fake"/><endpoint id="NAME-c" protocol="fake"/>
            <endpoint id="NAME-near" protocol="fake" local="true"/>
            <model id="NAME-a" endpoint="NAME-a" name="a" context-window="32768" price-input="2" price-output="8"/>
            <model id="NAME-b" endpoint="NAME-b" name="b" context-window="32768"/>
            <model id="NAME-c" endpoint="NAME-c" name="c" context-window="32768" price-input="1" price-output="1"/>
            <model id="NAME-near" endpoint="NAME-near" name="near" context-window="32768"/>
            <model id="NAME-off" endpoint="NAME-a" name="off" context-window="32768" disabled="true"/>{binds}
        </llm-facade></moqui-conf>"#
    );
    // a second local one, which would answer for the first, only for a bed that binds it
    let own = r#"<llm-facade><endpoint id="NAME-own" protocol="fake" local="true"/>
            <model id="NAME-own" endpoint="NAME-own" name="own" context-window="32768"/>"#;
    let conf = if binds.contains("NAME-own") {
        conf.replace("<llm-facade>", own)
    } else {
        conf
    };
    let conf = conf.replace("NAME", name);
    let ctx = ExecutionContextFactory::test_context_in(
        &conf,
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
    );
    // with the row locks of a database, since a worker's end and its manager's step write the same run; and room for a
    // manager beside its workers: the agent pool has what the others leave of the connections
    let locked = [
        ("agent_run", "agent_run_id"),
        ("agent_conversation", "conversation_id"),
        ("agent_delegated_task", "task_id"),
    ];
    let facade = moqui_core::testing::open_with_row_locks(&locked, 1000);
    facade.assume_db_tables();
    ctx.factory().set_entity(facade.clone());
    for endpoint in ["a", "b", "c", "near", "own"] {
        fake::clear(&format!("{name}-{endpoint}"));
    }
    row(
        &facade,
        "moqui.security.UserAccount",
        &[("userId", USER), ("username", USER), ("userFullName", "Model Tester")],
    );
    grant_agent_use(&facade, USER);
    for (id, feature, workers) in [
        ("assist", "assist", "explore, review"),
        ("explore", "explore", ""),
        ("review", "", ""),
    ] {
        row(
            &facade,
            "moqui.agent.AgentDefinition",
            &[
                ("agentId", id),
                ("agentName", id),
                ("featureId", feature),
                ("allowedWorkers", workers),
                ("surfaces", "drawer"),
            ],
        );
    }
    Bed {
        factory: Arc::clone(ctx.factory()),
        ctx,
        facade,
    }
}

fn calls_worker(worker: &str) -> fake::Reply {
    let arguments = json!({"agent": worker, "title": "Look", "task": "Look", "mode": "wait"}).to_string();
    fake::Reply::steps(vec![
        Step::Tool {
            id: format!("call-{worker}"),
            name: "delegate_task".to_string(),
            arguments,
            pieces: 1,
        },
        Step::Finish("tool_calls".to_string()),
    ])
}

pub(crate) fn start(bed: &Bed) -> String {
    let request = StartRequest {
        user_id: USER.to_string(),
        text: "Do it".to_string(),
        ..StartRequest::default()
    };
    start_run(&bed.factory, &request).unwrap().run_id
}

/// Wait for a run's end, its waits for its workers included.
pub(crate) fn ended(bed: &Bed, run_id: &str) -> RunState {
    until(|| load_run(&bed.facade, run_id).unwrap().unwrap().state.is_terminal());
    wait_for(&bed.factory, run_id, WAIT).unwrap()
}

pub(crate) fn until(done: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + WAIT;
    while !done() {
        assert!(std::time::Instant::now() < deadline, "it did not come to that");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Change a row's field.
pub(crate) fn set(bed: &Bed, entity: &str, key: (&str, &str), field: &str, value: &str) {
    let mut row = bed.facade.make_value(entity).unwrap();
    row.set(key.0, Value::string(key.1));
    row.set(field, Value::string(value));
    row.create_or_update(&bed.facade).unwrap();
}

/// How many calls an endpoint had.
pub(crate) fn asked(endpoint: &str) -> usize {
    fake::requests(endpoint).len()
}

/// An endpoint that takes no call, through every retry.
pub(crate) fn down() -> Vec<fake::Reply> {
    vec![fake::Reply::steps(vec![Step::Cut]); 20]
}

/// A worker's answer that comes once the gate opens.
pub(crate) fn behind(gate: &str) -> fake::Reply {
    fake::Reply::steps(vec![
        Step::Gate(gate.to_string()),
        Step::Text("Found".to_string()),
        Step::Finish("stop".to_string()),
    ])
}

/// The user's own turn in a run's conversation.
pub(crate) fn turn_in(bed: &Bed, run: &RunRow, text: &str) -> String {
    let turn = StartRequest {
        user_id: USER.to_string(),
        agent_id: run.agent_id.clone(),
        conversation_id: Some(run.conversation_id.clone()),
        text: text.to_string(),
        ..StartRequest::default()
    };
    start_run(&bed.factory, &turn).unwrap().run_id
}

/// Run assist to its end.
fn run(bed: &Bed) -> String {
    let run_id = start(bed);
    assert_eq!(ended(bed, &run_id), RunState::Completed);
    run_id
}

pub(crate) fn rows(bed: &Bed, entity: &str, field: &str, id: &str) -> Vec<EntityValue> {
    bed.facade
        .find(entity)
        .unwrap()
        .eq(field, Value::string(id))
        .disable_authz()
        .list()
        .unwrap()
        .values()
        .to_vec()
}

/// Each step of a run: its model and what that answered in place of.
pub(crate) fn steps(bed: &Bed, run_id: &str) -> Vec<(String, Option<String>)> {
    let mut steps = rows(bed, "moqui.agent.AgentRunStep", "agentRunId", run_id);
    steps.sort_by_key(|step| crate::int_of(step, "stepSeq"));
    steps
        .iter()
        .map(|step| (text_of(step, "modelId").unwrap(), text_of(step, "fellBackFromModelId")))
        .collect()
}

pub(crate) fn worker_run(bed: &Bed, manager: &str, worker: &str) -> String {
    rows(bed, RUN, "parentRunId", manager)
        .iter()
        .find(|run| text_of(run, "agentId").as_deref() == Some(worker))
        .and_then(|run| text_of(run, "agentRunId"))
        .unwrap()
}

/// What a run said of its fallbacks: from and to what, the end of one as `from` ended.
fn fallbacks(bed: &Bed, run_id: &str) -> Vec<(String, String)> {
    events::stored_after(&bed.facade, run_id, 0, 10_000)
        .unwrap()
        .iter()
        .filter(|event| event.event_type == "model.fallback")
        .map(|event| {
            let name = |key: &str| event.payload[key].as_str().unwrap().to_string();
            let ended = if event.payload["ended"] == true { " ended" } else { "" };
            (name("from") + ended, name("to"))
        })
        .collect()
}

#[test]
fn a_runs_workers_call_their_own_models_and_its_spend_is_told_by_model() {
    let bed = bed(
        "models",
        r#"<bind feature="assist" model="NAME-a"/><bind feature="explore" model="NAME-b"/>"#,
    );
    let _entered = bed.ctx.enter();
    // review is not bound, so it answers on the manager's model
    fake::script(
        "models-a",
        vec![
            calls_worker("explore"),
            calls_worker("review"),
            fake::Reply::text("Reviewed"),
            fake::Reply::text("Done"),
        ],
    );
    fake::script("models-b", vec![fake::Reply::text("Found")]);
    let run_id = run(&bed);
    let a = ("models-a".to_string(), None);
    assert_eq!(steps(&bed, &run_id), vec![a.clone(); 3]);
    assert_eq!(
        steps(&bed, &worker_run(&bed, &run_id, "explore")),
        [("models-b".to_string(), None)]
    );
    assert_eq!(steps(&bed, &worker_run(&bed, &run_id, "review")), [a]);

    let spent = spend::by_model(&bed.facade, &run_id).unwrap();
    let calls: BTreeMap<&str, u64> = spent
        .iter()
        .map(|(model, spend)| (model.as_str(), spend.calls))
        .collect();
    assert_eq!(calls, BTreeMap::from([("models-a", 4), ("models-b", 1)]));
    assert_eq!(
        spent["models-b"].cost,
        Decimal::ZERO,
        "a model with no price costs nothing"
    );
    let mut all = spend::Spend::default();
    spent.values().for_each(|spend| all.add(spend));
    let totals = load_run(&bed.facade, &run_id).unwrap().unwrap();
    assert!(all.cost > Decimal::ZERO);
    assert_eq!(
        (all.input + all.output, all.cost),
        (totals.input_tokens + totals.output_tokens, totals.cost),
        "the spend by model is the manager's totals"
    );
}

#[test]
fn a_fallback_is_on_each_step_it_answered_and_said_once() {
    let bed = bed(
        "fell",
        r#"<bind feature="assist" model="NAME-off" fallback="NAME-a"/>
            <bind feature="explore" model="NAME-b" fallback="NAME-c"/>"#,
    );
    let _entered = bed.ctx.enter();
    // the manager's model is disabled; the worker's endpoint gives nothing, so its fallback answers
    fake::script("fell-a", vec![calls_worker("explore"), fake::Reply::text("Done")]);
    fake::script("fell-b", vec![fake::Reply::steps(vec![Step::Cut]); 10]);
    fake::script("fell-c", vec![fake::Reply::text("Found")]);
    let run_id = run(&bed);
    let pair = |from: &str, to: &str| (from.to_string(), to.to_string());
    let step = |model: &str, from: &str| (model.to_string(), Some(from.to_string()));
    assert_eq!(steps(&bed, &run_id), vec![step("fell-a", "fell-off"); 2]);
    assert_eq!(fallbacks(&bed, &run_id), [pair("fell-off", "fell-a")]);
    let worker = worker_run(&bed, &run_id, "explore");
    assert_eq!(steps(&bed, &worker), [step("fell-c", "fell-b")]);
    assert_eq!(fallbacks(&bed, &worker), [pair("fell-b", "fell-c")]);
    assert_eq!(
        load_run(&bed.facade, &worker)
            .unwrap()
            .unwrap()
            .fell_back_from
            .as_deref(),
        Some("fell-b")
    );
}

#[test]
fn the_ways_an_agent_is_run_and_the_features_of_workers() {
    let bed = bed("ways", r#"<bind feature="assist" model="NAME-a"/>"#);
    let _entered = bed.ctx.enter();
    let registry = crate::facade(&bed.factory).registry(&bed.facade);
    let ways = |id: &str| {
        let agent = AgentDef::load(&bed.facade, id).unwrap().unwrap();
        super::ways(&registry, &bed.facade, &agent)
            .unwrap()
            .into_iter()
            .map(|way| (way.manager, way.target.unwrap().model.id))
            .collect::<Vec<_>>()
    };
    let under = (Some("assist".to_string()), "ways-a".to_string());
    assert_eq!(ways("assist"), [(None, "ways-a".to_string())]);
    // not bound, so no model on its own
    assert_eq!(ways("explore"), std::slice::from_ref(&under));
    assert_eq!(ways("review"), [(None, "ways-a".to_string()), under]);
    let features = worker_features(&bed.facade).unwrap();
    let named: Vec<(&str, usize)> = features
        .iter()
        .map(|(feature, of)| (feature.as_str(), of.managers.len()))
        .collect();
    assert_eq!(named, [("explore", 1), ("review", 1)]);
}

const AGENT: &str = "moqui.agent.AgentDefinition";
const MODEL: &str = "moqui.llm.LlmModel";

#[test]
fn a_worker_of_a_local_manager_never_calls_elsewhere_nor_does_a_later_turn_in_its_conversation() {
    let bed = bed(
        "held",
        r#"<bind feature="assist" model="NAME-near" fallback="NAME-c"/><bind feature="explore" model="NAME-b"/>"#,
    );
    let _entered = bed.ctx.enter();
    set(&bed, AGENT, ("agentId", "assist"), "localOnly", "Y");
    let near = |replies: Vec<fake::Reply>| fake::script("held-near", replies);
    near(vec![
        calls_worker("explore"),
        fake::Reply::text("Found"),
        fake::Reply::text("Done"),
        fake::Reply::text("Found more"),
    ]);
    let run_id = run(&bed);
    let worker = load_run(&bed.facade, &worker_run(&bed, &run_id, "explore"))
        .unwrap()
        .unwrap();
    // the user's own turn in the worker's conversation, which has the manager's task in it
    let turn = turn_in(&bed, &worker, "And now?");
    assert_eq!(ended(&bed, &turn), RunState::Completed);
    let step = [("held-near".to_string(), Some("held-b".to_string()))];
    assert_eq!(steps(&bed, &worker.run_id), step);
    assert_eq!(steps(&bed, &turn), step);

    // the local endpoint down: the worker's run fails, though the manager's binding has a fallback elsewhere
    fake::clear("held-near");
    near(std::iter::once(calls_worker("explore")).chain(down()).collect());
    let run_id = start(&bed);
    // through every retry of the worker's calls and then the manager's, some seconds alone and more beside other tests
    let deadline = std::time::Instant::now() + 4 * WAIT;
    while !load_run(&bed.facade, &run_id).unwrap().unwrap().state.is_terminal() {
        assert!(std::time::Instant::now() < deadline, "it did not end");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(wait_for(&bed.factory, &run_id, WAIT).unwrap(), RunState::Failed);
    let worker = worker_run(&bed, &run_id, "explore");
    assert_eq!(load_run(&bed.facade, &worker).unwrap().unwrap().state, RunState::Failed);
    assert_eq!((asked("held-b"), asked("held-c")), (0, 0));
}

#[test]
fn a_run_held_to_local_models_meanwhile_leaves_a_fallback_elsewhere() {
    let bed = bed(
        "later",
        r#"<bind feature="assist" model="NAME-near" fallback="NAME-b"/><bind feature="explore" model="NAME-c"/>"#,
    );
    let _entered = bed.ctx.enter();
    fake::script("later-near", down());
    fake::script("later-b", vec![calls_worker("explore")]);
    fake::script("later-c", vec![behind("later-gate")]);
    let run_id = start(&bed);
    until(|| asked("later-c") == 1);
    set(&bed, AGENT, ("agentId", "assist"), "localOnly", "Y");
    fake::clear("later-near");
    fake::script("later-near", vec![fake::Reply::text("Done")]);
    fake::open_gate("later-gate");
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    let near = "later-near".to_string();
    assert_eq!(
        steps(&bed, &run_id),
        [("later-b".to_string(), Some(near.clone())), (near, None)]
    );
    assert_eq!(asked("later-b"), 1);
}

#[test]
fn a_run_says_when_its_fallback_changes_and_when_its_own_model_answers_again() {
    let bed = bed(
        "turns",
        r#"<bind feature="assist" model="NAME-off" fallback="NAME-b"/><bind feature="explore" model="NAME-c"/>"#,
    );
    let _entered = bed.ctx.enter();
    let mut replies = vec![calls_worker("explore")];
    replies.extend(down());
    fake::script("turns-b", replies);
    fake::script("turns-near", vec![calls_worker("explore")]);
    fake::script("turns-a", vec![fake::Reply::text("Done")]);
    fake::script("turns-c", vec![fake::Reply::text("Found"), behind("turns-gate")]);
    let run_id = start(&bed);
    until(|| asked("turns-c") == 2);
    set(&bed, MODEL, ("modelId", "turns-off"), "disabled", "N");
    fake::open_gate("turns-gate");
    assert_eq!(ended(&bed, &run_id), RunState::Completed);
    let off = || Some("turns-off".to_string());
    assert_eq!(
        steps(&bed, &run_id),
        [
            ("turns-b".to_string(), off()),
            ("turns-near".to_string(), off()),
            ("turns-off".to_string(), None)
        ]
    );
    let said = |from: &str, to: &str| (from.to_string(), to.to_string());
    assert_eq!(
        fallbacks(&bed, &run_id),
        [
            said("turns-off", "turns-b"),
            said("turns-off", "turns-near"),
            said("turns-off ended", "turns-off")
        ]
    );
}

/// A call beside a run's steps keeps to what the run does, and one that goes by tier to what its feature does.
#[test]
fn the_calls_made_for_a_run_keep_to_its_rule() {
    let bed = bed(
        "beside",
        r#"<bind feature="assist" model="NAME-near"/><bind feature="summarize" model="NAME-a"/>
            <bind feature="embed" model="NAME-a"/><bind feature="text-action" model="NAME-off" local-only="true"/>"#,
    );
    let _entered = bed.ctx.enter();
    let llm = crate::facade(&bed.factory);
    let run_id = run(&bed);
    let summarize = || {
        llm.resolve_feature(&bed.facade, "summarize")
            .map(|target| target.model.id)
    };
    bed.ctx.set_agent_origin(Some(moqui_core::context::AgentOrigin {
        agent_id: "assist".to_string(),
        run_id: Some(run_id),
        withheld: None,
        floor_scope: None,
        mesh_session: None,
    }));
    assert_eq!(summarize().unwrap(), "beside-a");
    set(&bed, AGENT, ("agentId", "assist"), "localOnly", "Y");
    assert!(summarize().unwrap_err().to_string().contains("not local"));
    assert!(
        crate::embed::bound_embedder(&bed.factory).is_none(),
        "nor the words of a search"
    );
    // the search facade's embedder: a search's words and the texts to rank; only the site's index goes where it is kept
    let embedder =
        crate::embed::LlmEmbedder::for_factory(&bed.factory, crate::embed::EmbedWith::Feature("embed".into()), None)
            .unwrap();
    let words = ["payroll".to_string()];
    for held in [embedder.embed(&words), embedder.embed_quick(&words)] {
        let why = held.unwrap_err().to_string();
        assert!(why.contains("not local"), "{why}");
    }
    let index = embedder.embed_for_site_index(&words).unwrap_err().to_string();
    assert!(!index.contains("not local"), "{index}");
    bed.ctx.set_agent_origin(None);
    assert_eq!(summarize().unwrap(), "beside-a");
    assert!(crate::embed::bound_embedder(&bed.factory).is_some());

    let before = asked("beside-a");
    let ask = crate::CompleteRequest {
        feature: Some("text-action".to_string()),
        tier: Some(Tier::Fast),
        prompt: Some("Shorten it".to_string()),
        ..crate::CompleteRequest::default()
    };
    let answer = llm.complete_or_by_tier(&bed.facade, &ask).unwrap();
    assert_eq!((answer.model_id.as_str(), asked("beside-a")), ("beside-near", before));
}

/// A user's later turn in a worker's conversation is a worker's run: it starts no workers of its own, which would not
/// know the first manager's rule.
#[test]
fn a_later_turn_in_a_workers_conversation_starts_no_workers() {
    let bed = bed(
        "chain",
        r#"<bind feature="assist" model="NAME-near"/><bind feature="review" model="NAME-b"/>"#,
    );
    let _entered = bed.ctx.enter();
    set(&bed, AGENT, ("agentId", "assist"), "localOnly", "Y");
    set(&bed, AGENT, ("agentId", "explore"), "allowedWorkers", "review");
    fake::script(
        "chain-near",
        vec![
            calls_worker("explore"),
            fake::Reply::text("Found"),
            fake::Reply::text("Done"),
            calls_worker("review"),
            fake::Reply::text("I cannot"),
        ],
    );
    let run_id = run(&bed);
    let worker = load_run(&bed.facade, &worker_run(&bed, &run_id, "explore"))
        .unwrap()
        .unwrap();
    let turn = turn_in(&bed, &worker, "Have it reviewed");
    assert_eq!(ended(&bed, &turn), RunState::Completed);
    assert!(
        rows(&bed, RUN, "parentRunId", &turn).is_empty(),
        "no worker was started"
    );
    assert_eq!(asked("chain-b"), 0);

    // the manager gone: what the conversation keeps to is not known, and the user is told what to do
    bed.facade
        .find(RUN)
        .unwrap()
        .eq("agentRunId", Value::string(&run_id))
        .disable_authz()
        .delete_all()
        .unwrap();
    let turn = turn_in(&bed, &worker, "And now?");
    assert_eq!(ended(&bed, &turn), RunState::Failed);
    let told = text_of(&rows(&bed, RUN, "agentRunId", &turn)[0], "errorText").unwrap();
    assert!(told.contains("start a new conversation"), "{told}");
}

/// A run another run's tool starts, in a new conversation or one that is there, carries its words: from one that keeps
/// to local models it is held to them, and so is its conversation after. One an adapter marks as answering what is
/// there for all is not; a surface its caller names is no such mark.
#[test]
fn a_run_started_from_a_local_run_is_held_as_it_is() {
    let bed = bed(
        "from",
        r#"<bind feature="assist" model="NAME-near"/><bind feature="explore" model="NAME-a"/>"#,
    );
    let _entered = bed.ctx.enter();
    set(&bed, AGENT, ("agentId", "explore"), "surfaces", "drawer,chat,job");
    let run_id = run(&bed);
    let ask = |conversation_id: Option<String>| StartRequest {
        user_id: USER.to_string(),
        agent_id: "explore".to_string(),
        conversation_id,
        text: "Look".to_string(),
        ..StartRequest::default()
    };
    let go = |request: StartRequest| {
        let started = start_run(&bed.factory, &request).unwrap();
        (ended(&bed, &started.run_id), started)
    };
    let (state, there) = go(ask(None));
    assert_eq!(
        (state, asked("from-a")),
        (RunState::Completed, 1),
        "its own rule is none"
    );

    set(&bed, AGENT, ("agentId", "assist"), "localOnly", "Y");
    let origin = |run_id: Option<&str>| {
        bed.ctx
            .set_agent_origin(run_id.map(|run_id| moqui_core::context::AgentOrigin {
                agent_id: "assist".to_string(),
                run_id: Some(run_id.to_string()),
                withheld: None,
                floor_scope: None,
                mesh_session: None,
            }));
    };
    origin(Some(&run_id));
    let (state, fresh) = go(ask(None));
    assert_eq!(state, RunState::Failed);
    assert_eq!(go(ask(Some(there.conversation_id.clone()))).0, RunState::Failed);
    let chat = StartRequest {
        surface: Surface::Chat,
        ..ask(None)
    };
    let marked = StartRequest {
        answers_all: true,
        ..chat.clone()
    };
    assert_eq!(go(chat).0, RunState::Failed);
    assert_eq!((asked("from-a"), go(marked).0), (1, RunState::Completed));
    // the user's own turn there, later
    origin(None);
    for conversation_id in [fresh.conversation_id, there.conversation_id] {
        let (state, started) = go(ask(Some(conversation_id)));
        assert_eq!(state, RunState::Failed);
        let told = text_of(&rows(&bed, RUN, "agentRunId", &started.run_id)[0], "errorText").unwrap();
        assert!(told.contains("start a new conversation"), "{told}");
    }
    assert_eq!(asked("from-a"), 2);
}

/// A run given words of a conversation that keeps to local models (an evaluation's item) keeps its own to them.
#[test]
fn a_run_asked_to_keep_to_local_models_marks_its_conversation() {
    let bed = bed("kept", r#"<bind feature="assist" model="NAME-near"/>"#);
    let _entered = bed.ctx.enter();
    let request = StartRequest {
        user_id: USER.to_string(),
        agent_id: "assist".to_string(),
        text: "Look".to_string(),
        keep_local: true,
        ..StartRequest::default()
    };
    let started = start_run(&bed.factory, &request).unwrap();
    assert_eq!(ended(&bed, &started.run_id), RunState::Completed);
    let conversation = rows(&bed, CONVERSATION, "conversationId", &started.conversation_id);
    assert_eq!(text_of(&conversation[0], "localOnly").as_deref(), Some("Y"));
}

/// The MCP server's agent calls no model, so a feature bound as local only for others does not hold its tools' calls.
#[test]
fn an_agent_for_mcp_alone_is_not_held_by_the_default_feature() {
    let registry = registry(true, r#"<bind feature="assist" model="near-mid" local-only="true"/>"#);
    let mut mcp = agent("mcp", None);
    mcp.surfaces = vec![Surface::Mcp];
    assert!(!keeps_local(&registry, &mcp));
    assert!(keeps_local(&registry, &agent("other", None)));
    mcp.local_only = true;
    assert!(keeps_local(&registry, &mcp));
}
