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

//! Worker agents on embedded Postgres, whose row locks order what their engine does (docs/ai/Assist.md "Workers",
//! `crates/moqui-llm/src/run/tasks.rs`): two workers that end at the same moment as their manager answers, and one that is
//! stopped as it ends, for several rounds. Each end is read once, the manager goes on, and its totals are what all spent.
//! Locks taken in another order would show here as a deadlock.

#![cfg(all(unix, feature = "embedded-postgres", feature = "axum", feature = "llm"))]

use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

use moqui_lib::object::{to_plain_string, Value};
use moqui_llm::provider::fake::{self, Reply, Step};
use moqui_llm::run::{self, RunState, StartRequest};

const ROUNDS: usize = 12;
const DATA: &str = r#"<entity-facade-xml type="seed">
    <moqui.llm.LlmEndpoint llmEndpointId="rw-a" protocol="fake"/>
    <moqui.llm.LlmEndpoint llmEndpointId="rw-b" protocol="fake"/>
    <moqui.llm.LlmEndpoint llmEndpointId="rw-c" protocol="fake"/>
    <moqui.llm.LlmModel modelId="rw-a" llmEndpointId="rw-a" providerModel="a" tier="fast" priceInput="2" priceOutput="8"/>
    <moqui.llm.LlmModel modelId="rw-b" llmEndpointId="rw-b" providerModel="b" tier="fast" priceInput="1" priceOutput="4"/>
    <moqui.llm.LlmModel modelId="rw-c" llmEndpointId="rw-c" providerModel="c" tier="fast"/>
    <moqui.llm.LlmFeatureBinding featureId="rw-manager" modelId="rw-a" reasoningLevel="none"/>
    <moqui.llm.LlmFeatureBinding featureId="RW_ONE" modelId="rw-b" reasoningLevel="none"/>
    <moqui.llm.LlmFeatureBinding featureId="RW_TWO" modelId="rw-c" reasoningLevel="none"/>
    <moqui.agent.AgentDefinition agentId="RW_MANAGER" featureId="rw-manager" allowedWorkers="RW_ONE,RW_TWO" maxTokens="900000" maxCost="50"/>
    <moqui.agent.AgentDefinition agentId="RW_ONE"/>
    <moqui.agent.AgentDefinition agentId="RW_TWO"/>
</entity-facade-xml>"#;

fn behind(gate: &str, text: &str) -> Reply {
    Reply::steps(vec![
        Step::Gate(gate.to_string()),
        Step::Text(text.to_string()),
        Step::Finish("stop".to_string()),
    ])
}

fn until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn workers_that_end_together_are_each_read_once_on_postgres() {
    if !crate::common::own_process() {
        return;
    }
    // few request and service workers leave the connections that a manager and its two workers need
    let conf = r#"<tools request-pool-max="4" worker-pool-core="2" worker-pool-max="4"/>"#;
    let gate = crate::common::start_with_conf_properties("workers", Some(DATA), conf, &[]);
    let factory = Arc::clone(gate.server.factory());
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let facade = factory.entity().unwrap();
    // the rounds are more starts than a user may make in so short a time
    facade
        .find("moqui.security.ArtifactTarpit")
        .unwrap()
        .delete_all()
        .unwrap();
    let tasks = |run_id: &str| {
        facade
            .find("moqui.agent.AgentDelegatedTask")
            .unwrap()
            .eq("parentRunId", Value::string(run_id))
            .order_by("taskId", false)
            .list()
            .unwrap()
            .values()
            .to_vec()
    };
    let text = |row: &moqui_core::entity::EntityValue, field: &str| {
        row.get(field)
            .filter(|value| !value.is_null())
            .map(to_plain_string)
            .unwrap_or_default()
    };
    let give = |at: usize, agent: &str| Step::Tool {
        id: format!("t{at}"),
        name: "delegate_task".to_string(),
        arguments: format!(r#"{{"agent": "{agent}", "title": "Look", "task": "Look"}}"#),
        pieces: 1,
    };
    for round in 0..ROUNDS {
        let gate = |name: &str| format!("rw-{name}-{round}");
        for endpoint in ["rw-a", "rw-b", "rw-c"] {
            fake::clear(endpoint);
        }
        let gives = vec![
            give(1, "RW_ONE"),
            give(2, "RW_TWO"),
            Step::Finish("tool_calls".to_string()),
        ];
        fake::script("rw-a", vec![Reply::steps(gives), behind(&gate("a"), "So far.")]);
        fake::script("rw-a", vec![Reply::text("Read."); 4]);
        fake::script("rw-b", vec![behind(&gate("b"), "Found B")]);
        fake::script("rw-c", vec![behind(&gate("c"), "Found C")]);
        let request = StartRequest {
            user_id: "EX_JOHN_DOE".to_string(),
            agent_id: "RW_MANAGER".to_string(),
            text: "Look into it".to_string(),
            ..StartRequest::default()
        };
        let run_id = run::start_run(&factory, &request).unwrap().run_id;
        until("all three are at work at once", || {
            ["rw-a", "rw-b", "rw-c"].map(|endpoint| fake::requests(endpoint).len()) == [2, 1, 1]
        });
        let stopped = text(&tasks(&run_id)[1], "childRunId");
        let stops = round % 3 == 2;
        let together = Arc::new(Barrier::new(4));
        std::thread::scope(|scope| {
            for name in ["a", "b", "c"] {
                let (gate, together) = (gate(name), Arc::clone(&together));
                scope.spawn(move || {
                    together.wait();
                    fake::open_gate(&gate);
                });
            }
            together.wait();
            if stops {
                run::cancel_run(&factory, &stopped, None).unwrap();
            }
        });
        let state = || run::load_run(&facade, &run_id).unwrap().unwrap().state;
        until(&format!("round {round} ends"), || state().is_terminal());
        assert_eq!(state(), RunState::Completed, "round {round}");
        let sent = fake::requests("rw-a").last().unwrap().to_string();
        assert_eq!(sent.matches("Found B").count(), 1, "round {round}: {sent}");
        assert_eq!(sent.matches("<worker-task").count(), 2, "round {round}: {sent}");
        let tasks = tasks(&run_id);
        let causes: Vec<String> = tasks.iter().map(|task| text(task, "terminalCause")).collect();
        assert_eq!(causes[0], "answered");
        assert!(
            causes[1] == "answered" || (stops && causes[1] == "stopped"),
            "round {round}: {causes:?}"
        );
        assert!(tasks
            .iter()
            .all(|task| text(task, "deliveryStatusId") == "AgddDelivered" && !text(task, "settledDate").is_empty()));
        let mut all = run::spend::Spend::default();
        let spent = run::spend::by_model(&facade, &run_id).unwrap();
        spent.values().for_each(|spend| all.add(spend));
        let totals = run::load_run(&facade, &run_id).unwrap().unwrap();
        assert_eq!(
            (all.input + all.output, all.cost.round_dp(5)),
            (totals.input_tokens + totals.output_tokens, totals.cost.round_dp(5)),
            "round {round}: the manager's totals are its own calls' and its workers'"
        );
    }
}
