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

//! What the user turned off for agents, in a run: a drawer run is narrowed and a job run is not, the parallel reads
//! are narrowed as the step is, a conversation keeps the tool list it started with, a tool turned off since is
//! refused (`tool_off`), and the catalog refuses a service tool turned off.

use std::sync::Arc;
use std::time::Duration;

use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::*;
use crate::provider::fake::{self, Step};
use crate::run::{start_run, wait_for, RunState, StartRequest};
use crate::tools::schema::{object, Property};
use crate::tools::{catalog, AgentTool, Classification, ClientCaps, ToolOutcome, ToolPolicy, ToolSpec};
use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_core::user::withhold::{self, AWT_PERMISSION, AWT_TOOL, WITHHOLD_ENTITY};

const USER: &str = "narrow.tester";
const PERMISSION: &str = "NARROW_PERM";
const WAIT: Duration = Duration::from_secs(15);
/// The capability of the probe; no surface has it.
const PROBE_CAP: &str = "test.narrow";

/// A read that says what the step's session may do: whether it is narrowed and holds [`PERMISSION`].
struct NarrowProbe(ToolSpec);

impl Default for NarrowProbe {
    fn default() -> Self {
        Self(
            ToolSpec::new(
                "narrow_probe",
                "Says whether the session is narrowed.",
                object(&[Property::optional("key", "string", "")]),
                Classification::Read,
            )
            .needs(&[PROBE_CAP]),
        )
    }
}

impl AgentTool for NarrowProbe {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn call(&self, _ctx: &mut crate::run::context::TurnContext<'_>, _args: Json) -> ToolOutcome {
        let narrowed = withhold::withheld().is_some();
        let held = moqui_core::user::has_permission(PERMISSION).unwrap_or(false);
        ToolOutcome::text(format!("narrowed={narrowed} holds={held}"))
    }
}

crate::submit_tool!(NarrowProbe);

struct Bed {
    ctx: ExecutionContext,
    factory: Arc<ExecutionContextFactory>,
    facade: EntityFacade,
    endpoint: String,
}

fn bed(name: &str, tools: &str, limits: &str) -> Bed {
    let endpoint = format!("narrow-{name}");
    let conf = format!(
        r#"<moqui-conf>{tools}<llm-facade>{limits}
            <endpoint id="{endpoint}" protocol="fake"/>
            <model id="{endpoint}" endpoint="{endpoint}" name="fake-1" context-window="32768"/>
            <bind feature="assist" model="{endpoint}" reasoning="none"/>
        </llm-facade></moqui-conf>"#
    );
    let ctx = ExecutionContextFactory::test_context_in(
        &conf,
        moqui_core::service::ServicePools::idle(),
        moqui_core::context::framework_dir(),
    );
    let facade = moqui_core::testing::open();
    ctx.factory().set_entity(facade.clone());
    fake::clear(&endpoint);
    row(
        &facade,
        "moqui.security.UserAccount",
        &[("userId", USER), ("username", USER), ("userFullName", "Narrow Tester")],
    );
    crate::run::grant_agent_use(&facade, USER);
    crate::run::test_support::grant(&facade, USER, PERMISSION);
    row(
        &facade,
        "moqui.agent.AgentDefinition",
        &[
            ("agentId", "assist"),
            ("agentName", "Assist"),
            ("featureId", "assist"),
            ("surfaces", "drawer,chat,job,tui"),
        ],
    );
    Bed {
        factory: Arc::clone(ctx.factory()),
        ctx,
        facade,
        endpoint,
    }
}

fn row(facade: &EntityFacade, entity: &str, fields: &[(&str, &str)]) {
    let mut value = facade.make_value(entity).unwrap();
    for (field, text) in fields {
        value.set(*field, Value::string(*text));
    }
    value.create(facade).unwrap();
}

fn withhold(bed: &Bed, kind: &str, id: &str) {
    row(
        &bed.facade,
        WITHHOLD_ENTITY,
        &[("userId", USER), ("withholdTypeEnumId", kind), ("withholdId", id)],
    );
}

fn release(bed: &Bed, kind: &str, id: &str) {
    bed.facade
        .find(WITHHOLD_ENTITY)
        .unwrap()
        .eq("userId", Value::string(USER))
        .eq("withholdTypeEnumId", Value::string(kind))
        .eq("withholdId", Value::string(id))
        .delete_all()
        .unwrap();
}

fn request(surface: Surface, conversation_id: Option<&str>) -> StartRequest {
    StartRequest {
        user_id: USER.to_string(),
        text: "Check".to_string(),
        surface,
        conversation_id: conversation_id.map(str::to_string),
        extra_caps: vec![PROBE_CAP.to_string(), crate::tools::tests::TEST_CAP.to_string()],
        ..StartRequest::default()
    }
}

fn calls(names: &[(&str, &str)]) -> fake::Reply {
    let mut steps: Vec<Step> = names
        .iter()
        .map(|(id, name)| Step::Tool {
            id: (*id).to_string(),
            name: (*name).to_string(),
            arguments: json!({"key": id}).to_string(),
            pieces: 1,
        })
        .collect();
    steps.push(Step::Finish("tool_calls".to_string()));
    fake::Reply::steps(steps)
}

/// Run one turn whose model calls `names` and then answers; the tool results it read, and the tool names it was
/// offered.
fn turn(bed: &Bed, request: &StartRequest, names: &[(&str, &str)]) -> (String, Vec<String>, Vec<String>) {
    let before = fake::requests(&bed.endpoint).len();
    fake::script(&bed.endpoint, vec![calls(names), fake::Reply::text("Done.")]);
    let started = start_run(&bed.factory, request).unwrap();
    assert_eq!(
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::Completed
    );
    let sent = fake::requests(&bed.endpoint);
    let last = &sent[sent.len() - 1];
    let results = last["messages"]
        .as_array()
        .unwrap()
        .iter()
        .skip_while(|message| message["role"] != "assistant")
        .filter(|message| message["role"] == "tool")
        .map(|message| message["text"].as_str().unwrap_or_default().to_string())
        .collect();
    let offered = sent[before]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_string))
        .collect();
    (started.conversation_id, results, offered)
}

#[test]
fn only_the_drawer_and_the_terminal_are_narrowed() {
    let bed = bed("surfaces", "", "");
    let _entered = bed.ctx.enter();
    for surface in Surface::ALL {
        assert!(for_surface(surface, USER).unwrap().is_none(), "nothing turned off yet");
    }
    withhold(&bed, AWT_PERMISSION, PERMISSION);
    for surface in Surface::ALL {
        let narrowing = for_surface(surface, USER).unwrap();
        assert_eq!(
            narrowing.is_some(),
            matches!(surface, Surface::Drawer | Surface::Tui),
            "{surface:?}"
        );
    }
    assert!(narrows(Surface::Tui) && !narrows(Surface::Mcp) && !narrows(Surface::A2a) && !narrows(Surface::Chat));
}

#[test]
fn a_drawer_run_is_narrowed_and_a_job_run_is_not() {
    let bed = bed("runs", "", "");
    let _entered = bed.ctx.enter();
    let (_, open, _) = turn(&bed, &request(Surface::Drawer, None), &[("p1", "narrow_probe")]);
    assert_eq!(open, ["narrowed=false holds=true"]);
    withhold(&bed, AWT_PERMISSION, PERMISSION);
    let (_, drawer, _) = turn(&bed, &request(Surface::Drawer, None), &[("p2", "narrow_probe")]);
    assert_eq!(drawer, ["narrowed=true holds=false"]);
    let (_, job, _) = turn(&bed, &request(Surface::Job, None), &[("p3", "narrow_probe")]);
    assert_eq!(
        job,
        ["narrowed=false holds=true"],
        "a job run keeps the user's full authority"
    );
}

#[test]
fn parallel_reads_are_narrowed_as_the_step_is() {
    // room for one agent worker and one more read beside its own (run/tests.rs, the parallel reads)
    let bed = bed(
        "parallel",
        r#"<tools request-pool-max="1" worker-pool-max="0"/>
            <webapp-list><webapp name="webroot" transfer-workers="2"/></webapp-list>"#,
        r#"<limits max-concurrent-runs="1"/>"#,
    );
    let _entered = bed.ctx.enter();
    assert_eq!(crate::run::engine(&bed.factory).parallel_reads(), 2);
    withhold(&bed, AWT_PERMISSION, PERMISSION);
    let (_, results, _) = turn(
        &bed,
        &request(Surface::Drawer, None),
        &[("q1", "narrow_probe"), ("q2", "narrow_probe")],
    );
    assert_eq!(results, ["narrowed=true holds=false", "narrowed=true holds=false"]);
}

#[test]
fn a_conversation_keeps_its_tool_list_and_a_tool_turned_off_since_is_refused() {
    let bed = bed("tools", "", "");
    let _entered = bed.ctx.enter();
    withhold(&bed, AWT_TOOL, "test_read");
    let (conversation_id, first, offered) = turn(&bed, &request(Surface::Drawer, None), &[("t1", "test_read")]);
    assert!(!offered.iter().any(|name| name == "test_read"), "{offered:?}");
    assert!(offered.iter().any(|name| name == "test_write"), "{offered:?}");
    assert!(first[0].contains("\"tool_off\""), "{first:?}");
    let stored = crate::prompt::frozen_tools_withheld(&bed.facade, &conversation_id).unwrap();
    assert_eq!(stored, Some(["test_read".to_string()].into_iter().collect()));
    // turned back on and another turned off: the list stays as it started, the newly off one is refused
    release(&bed, AWT_TOOL, "test_read");
    withhold(&bed, AWT_TOOL, "test_write");
    let (_, second, again) = turn(
        &bed,
        &request(Surface::Drawer, Some(&conversation_id)),
        &[("t2", "test_write"), ("t3", "test_read")],
    );
    assert_eq!(again, offered, "the tool list never changes in a conversation");
    assert!(
        second[0].contains("\"tool_off\"") && second[0].contains("Assist settings"),
        "{second:?}"
    );
    assert!(second[1].contains("\"tool_off\""), "{second:?}");
    // a new conversation takes the user's set as it is now
    let (_, _, fresh) = turn(&bed, &request(Surface::Drawer, None), &[("t4", "narrow_probe")]);
    assert!(fresh.iter().any(|name| name == "test_read") && !fresh.iter().any(|name| name == "test_write"));
    assert!(
        crate::tools::tests::calls("t2").is_empty(),
        "the tool turned off did not run"
    );
}

#[test]
fn the_catalog_refuses_a_service_tool_turned_off() {
    let bed = bed("catalog", "", "");
    let _entered = bed.ctx.enter();
    for tool in ["narrow_find", "narrow_other"] {
        row(
            &bed.facade,
            catalog::EXPOSURE,
            &[
                ("toolName", tool),
                ("serviceName", "org.moqui.impl.BasicServices.find#Enumeration"),
                ("title", "Find enumerations"),
                ("lockVersion", "1"),
            ],
        );
    }
    let caps = ClientCaps::for_surface(Surface::Drawer);
    let entry = |catalog: &catalog::Catalog, name: &str| catalog.get(name).cloned().unwrap();
    let open = catalog::Catalog::for_run(&bed.facade, &caps, &ToolPolicy::default(), &[]);
    assert!(entry(&open, "narrow_find").allowed);
    assert_eq!(entry(&open, "narrow_find").refusal_kind(), None);
    let narrowing = withhold::Withheld {
        tools: ["narrow_find".to_string()].into_iter().collect(),
        ..withhold::Withheld::default()
    };
    let _scope = withhold::scoped_withheld(Some(Arc::new(narrowing)));
    let narrowed = catalog::Catalog::for_run(&bed.facade, &caps, &ToolPolicy::default(), &[]);
    let off = entry(&narrowed, "narrow_find");
    assert!(!off.allowed);
    assert_eq!(off.refusal.as_deref(), Some(catalog::TURNED_OFF));
    assert_eq!(off.refusal_kind(), Some(catalog::RefusalKind::TurnedOff));
    assert!(entry(&narrowed, "narrow_other").allowed);
    assert!(!narrowed.names().contains(&"narrow_find"));
    assert!(crate::tools::tool_off("x")
        .to_text()
        .starts_with("{\"error\":\"tool_off\""));
}
