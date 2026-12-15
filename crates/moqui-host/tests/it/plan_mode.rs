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
//! Plan mode (docs/ai/Assist.md, Modes) with every tool of the server registered: each way an agent has to write is
//! called in Plan and refused with `plan_mode`, and nothing is written or asked. The table names every registered tool, so
//! one added later fails the test until it says what it does.

use std::sync::Arc;
use std::time::Duration;

use moqui_core::context::ExecutionContextFactory;
use moqui_lib::object::{to_plain_string, Value};
use moqui_llm::approval::mode::Mode;
use moqui_llm::provider::fake::{self, Reply, Step};
use moqui_llm::run::{self, RunState, StartRequest};
use serde_json::{json, Value as Json};

const ENDPOINT: &str = "plan-mode-fake";
const WAIT: Duration = Duration::from_secs(60);

/// What a registered tool does in Plan.
enum Does {
    /// It only reads, or makes what is the conversation's own (a question, a canvas).
    Reads,
    /// Each of these calls writes: refused.
    Writes(Vec<Json>),
    /// It writes only through `approval::request`, which refuses in Plan, but a call of it needs more than this test has
    /// (a screen, a canvas, a record's AI field). The place that tests it is named.
    Asks(#[allow(dead_code)] &'static str),
}

/// A call of `run_tool`.
fn lazy(name: &str, parameters: Json) -> Json {
    json!({"name": name, "parameters": parameters})
}

const SKILL: &str = "---\nname: close-the-office\ndescription: Use when the office closes\nkind: procedure\n---\n\n\
    # Close the office\n\n1. Lock the door.\n";

fn table() -> Vec<(&'static str, Does)> {
    let terminal = |action: &str| json!({"action": action, "sessionId": "s1", "text": "touch x"});
    vec![
        ("artifact", Does::Reads),
        ("ask", Does::Reads),
        ("browser", Does::Reads),
        ("check", Does::Reads),
        ("data", Does::Reads),
        ("describe_tools", Does::Reads),
        ("discover", Does::Reads),
        ("find_tools", Does::Reads),
        (
            "hosting",
            Does::Writes(vec![lazy(
                "hosting",
                json!({"action": "comment", "root": "my-site", "number": "1", "text": "hello"}),
            )]),
        ),
        (
            "present",
            Does::Writes(vec![
                json!({"action": "start", "callSessionId": "c1"}),
                json!({"action": "stop"}),
                json!({"action": "do", "press": "Save"}),
            ]),
        ),
        (
            "propose_edit",
            Does::Writes(vec![json!({"summary": "a screen", "files": [
                {"file": "component://my-site/screen/Plan.xml", "text": "<screen/>"}]})]),
        ),
        (
            "remember",
            Does::Writes(vec![json!({"fact": "The office closes at five"})]),
        ),
        ("rule", Does::Reads),
        // its own database, thrown away
        ("run_specs", Does::Reads),
        (
            "run_tool",
            Does::Writes(vec![
                lazy(
                    "plan_enum_update",
                    json!({"enumId": "PLAN_E1", "description": "Changed"}),
                ),
                lazy("plan_enum_delete", json!({"enumId": "PLAN_E1"})),
            ]),
        ),
        (
            "save_skill",
            Does::Writes(vec![lazy("save_skill", json!({"markdown": SKILL}))]),
        ),
        ("screen", Does::Asks("agent_screens.rs")),
        ("search", Does::Reads),
        ("set_field", Does::Asks("moqui-llm approval/plan_tests.rs, request")),
        ("skill", Does::Reads),
        ("source", Does::Reads),
        (
            "terminal",
            Does::Writes(vec![
                terminal("run"),
                terminal("send"),
                terminal("end"),
                json!({"action": "open"}),
            ]),
        ),
        (
            "try_service",
            Does::Writes(vec![json!({"service": "update#moqui.basic.Enumeration", "real": true,
                "parameters": {"enumId": "PLAN_E1", "description": "Changed"}})]),
        ),
        (
            "vcs",
            Does::Writes(vec![
                lazy(
                    "vcs",
                    json!({"action": "commit", "root": "my-site", "files": ["a.xml"], "summary": "x"}),
                ),
                lazy("vcs", json!({"action": "push", "root": "my-site"})),
            ]),
        ),
        ("write_ui", Does::Asks("moqui-llm approval/plan_tests.rs, request")),
    ]
}

fn gate() -> crate::common::Gate {
    let agent = include_str!("../../../../runtime/components/dev/dev-aide/data/DevAideAgentData.xml");
    let agent =
        &agent[agent.find("<moqui.agent.AgentDefinition").unwrap()..agent.rfind("</entity-facade-xml>").unwrap()];
    let data = include_str!("../../../../runtime/components/dev/dev-aide/data/DevAideSecurityData.xml").replace(
        "</entity-facade-xml>",
        &format!(
            r#"{agent}    <moqui.llm.LlmEndpoint endpointId="{ENDPOINT}" protocol="fake" description="Plan mode fake" isLocal="Y"/>
    <moqui.llm.LlmModel modelId="{ENDPOINT}" endpointId="{ENDPOINT}" providerModel="fake-1" tier="fast" contextWindow="65536"/>
    <moqui.llm.LlmFeatureBinding featureId="assist" modelId="{ENDPOINT}" reasoningLevel="none"/>
    <moqui.basic.EnumerationType enumTypeId="PlanType" description="Plan"/>
    <moqui.basic.Enumeration enumId="PLAN_E1" enumTypeId="PlanType" description="Old"/>
    <moqui.agent.AgentToolExposure toolName="plan_enum_update" serviceName="update#moqui.basic.Enumeration"
        title="Change an enumeration" lockVersion="1"/>
    <moqui.agent.AgentToolExposure toolName="plan_enum_delete" serviceName="delete#moqui.basic.Enumeration"
        title="Remove an enumeration" lockVersion="1"/>
    <moqui.agent.AgentToolPolicy agentId="dev" sequenceNum="70" toolPattern="plan_enum_delete" allowDestructive="Y"/>
</entity-facade-xml>"#
        ),
    );
    let dev_aide = std::fs::canonicalize(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../runtime/components/dev/dev-aide"
    ))
    .unwrap();
    crate::common::start_with_files_and_links(
        "plan-mode",
        Some(&data),
        &[
            ("moqui_conf__instance__purpose", "dev"),
            ("moqui_conf__dev_aide__site_component", "my-site"),
        ],
        &[
            (
                "components/addon/my-site/component.xml",
                r#"<component name="my-site"/>"#,
            ),
            (
                "components/addon/upstream-app/component.xml",
                r#"<component name="upstream-app"/>"#,
            ),
        ],
        &[(dev_aide.to_str().unwrap(), "components/dev/dev-aide")],
    )
}

/// One reply that makes `calls`.
fn calls(calls: &[(String, Json)]) -> Reply {
    let mut steps: Vec<Step> = calls
        .iter()
        .enumerate()
        .map(|(at, (name, arguments))| Step::Tool {
            id: format!("c{at}"),
            name: name.clone(),
            arguments: arguments.to_string(),
            pieces: 1,
        })
        .collect();
    steps.push(Step::Finish("tool_calls".to_string()));
    Reply::steps(steps)
}

/// A run of `john.doe`'s dev agent in Plan that gets `replies`: its run, its state, and the tool results it read.
fn planning(factory: &Arc<ExecutionContextFactory>, replies: Vec<Reply>) -> (String, RunState, Vec<String>) {
    fake::clear(ENDPOINT);
    fake::script(ENDPOINT, replies);
    let started = run::start_run(
        factory,
        &StartRequest {
            user_id: "EX_JOHN_DOE".to_string(),
            agent_id: "dev".to_string(),
            text: "Change it all".to_string(),
            extra_caps: vec![moqui_llm::tools::caps::PRESENT.to_string()],
            mode: Some(Mode::Plan),
            ..StartRequest::default()
        },
    )
    .unwrap();
    let state = run::wait_for(factory, &started.run_id, WAIT).unwrap();
    let results = fake::requests(ENDPOINT)
        .last()
        .and_then(|sent| sent["messages"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter(|message| message["role"] == "tool")
        .map(|message| message["text"].as_str().unwrap_or_default().to_string())
        .collect();
    (started.run_id, state, results)
}

fn rows(factory: &Arc<ExecutionContextFactory>, entity: &str, field: &str, value: &str) -> Vec<String> {
    factory
        .entity()
        .unwrap()
        .find(entity)
        .unwrap()
        .eq(field, Value::string(value))
        .disable_authz()
        .list()
        .unwrap()
        .values()
        .iter()
        .map(|row| row.get("description").map(to_plain_string).unwrap_or_default())
        .collect()
}

#[test]
fn every_write_an_agent_can_make_is_refused_in_plan() {
    if !crate::common::own_process() {
        return;
    }
    let table = table();
    let unknown: Vec<&str> = moqui_llm::tools::registered()
        .iter()
        .map(|tool| tool.spec().name.as_str())
        .filter(|name| !table.iter().any(|(known, _)| known == name))
        .collect();
    assert!(
        unknown.is_empty(),
        "say in the table what {unknown:?} may do in Plan: a tool that writes must be refused there"
    );
    let gate = gate();
    let factory = Arc::clone(gate.server.factory());
    let context = factory.new_context();
    let _entered = context.enter();

    let mut made: Vec<(String, Json)> = Vec::new();
    for (name, does) in &table {
        if let Does::Writes(writes) = does {
            for arguments in writes {
                // a tool the dev agent does not pin is reached through run_tool
                let tool = if arguments.get("parameters").is_some() && arguments.get("name").is_some() {
                    "run_tool"
                } else {
                    name
                };
                made.push((tool.to_string(), arguments.clone()));
            }
        }
    }
    // propose_edit needs its skill first
    let skill = calls(&[("skill".to_string(), json!({"name": "moqui-dev"}))]);
    let (run_id, state, results) = planning(&factory, vec![skill, calls(&made), Reply::text("Here is the plan.")]);
    assert_eq!(state, RunState::Completed, "nothing is asked: {results:?}");
    assert_eq!(results.len(), made.len() + 1);
    for ((tool, arguments), result) in made.iter().zip(&results[1..]) {
        assert!(
            result.contains("\"plan_mode\""),
            "{tool} {arguments} was not refused for Plan: {result}"
        );
    }
    assert!(rows(&factory, "moqui.agent.AgentApproval", "runId", &run_id).is_empty());
    assert_eq!(rows(&factory, "moqui.basic.Enumeration", "enumId", "PLAN_E1"), ["Old"]);
    assert!(rows(&factory, "moqui.agent.AgentMemory", "userId", "EX_JOHN_DOE").is_empty());
    let site = gate.runtime.join("components/addon/my-site");
    assert!(!site.join("screen/Plan.xml").exists());
}
