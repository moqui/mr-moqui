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

//! What the user turned off for agents, in a run: a drawer or terminal run is narrowed and a job or MCP run is not,
//! a run started from a narrowed session is narrowed whatever its surface, the parallel reads are narrowed as the step
//! is, a conversation keeps the tool list it started with, a tool turned off since is refused (`tool_off`), also when
//! its approved call resumes, and the catalog refuses a service or add-on tool turned off.

use std::sync::Arc;
use std::time::Duration;

use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use super::*;
use crate::provider::fake::{self, Step};
use crate::run::{load_run, start_run, wait_for, RunState, StartRequest, RUN};
use crate::tools::schema::{object, Property};
use crate::tools::{catalog, AgentTool, Classification, ClientCaps, ToolOutcome, ToolPolicy, ToolSpec};
use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::entity::EntityFacade;
use moqui_core::user::withhold::{self, AWT_PERMISSION, AWT_TOOL, WITHHOLD_ENTITY};

const USER: &str = "narrow.tester";
const OTHER: &str = "narrow.other";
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

/// A read that says whether the step's session holds the sealed `CONF_EDIT` and the gateway's `LlmGatewayUse`.
struct ScopeProbe(ToolSpec);

impl Default for ScopeProbe {
    fn default() -> Self {
        Self(
            ToolSpec::new(
                "scope_probe",
                "Says which sealed permissions the session holds.",
                object(&[Property::optional("key", "string", "")]),
                Classification::Read,
            )
            .needs(&[PROBE_CAP]),
        )
    }
}

impl AgentTool for ScopeProbe {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn call(&self, _ctx: &mut crate::run::context::TurnContext<'_>, _args: Json) -> ToolOutcome {
        let conf = moqui_core::user::has_permission("CONF_EDIT").unwrap_or(false);
        let gateway = moqui_core::user::has_permission("LlmGatewayUse").unwrap_or(false);
        ToolOutcome::text(format!("conf={conf} gateway={gateway}"))
    }
}

crate::submit_tool!(ScopeProbe);

/// A lazy add-on tool that asks for its approval, as `save_skill` may: reached through `run_tool`.
struct NarrowLazy(ToolSpec);

impl Default for NarrowLazy {
    fn default() -> Self {
        let mut spec = ToolSpec::new(
            "narrow_lazy",
            "Writes a test value after the user approves.",
            object(&[Property::required("key", "string", "")]),
            Classification::Write,
        )
        .needs(&[PROBE_CAP]);
        spec.lazy = true;
        Self(spec)
    }
}

impl AgentTool for NarrowLazy {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn call(&self, ctx: &mut crate::run::context::TurnContext<'_>, args: Json) -> ToolOutcome {
        crate::tools::tests::approval_call(ctx, args)
    }

    fn resume(
        &self,
        ctx: &mut crate::run::context::TurnContext<'_>,
        _args: Json,
        _input: &crate::tools::ToolInput,
    ) -> ToolOutcome {
        crate::tools::tests::approval_resume(ctx)
    }
}

crate::submit_tool!(NarrowLazy);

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
fn the_drawer_terminal_and_code_apply_the_users_restrictions() {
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
            matches!(surface, Surface::Drawer | Surface::Tui | Surface::Code),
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

/// The permission by which an agent is offered is read as granted though the user turned it off for agents: the run it
/// starts is narrowed, and does not end at its first step for want of it.
#[test]
fn a_permission_turned_off_for_agents_still_offers_the_agent() {
    let bed = bed("offered", "", "");
    let _entered = bed.ctx.enter();
    let mut agent = bed
        .facade
        .find("moqui.agent.AgentDefinition")
        .unwrap()
        .eq("agentId", Value::string("assist"))
        .one()
        .unwrap()
        .unwrap();
    agent.set("usePermissionId", Value::string(PERMISSION));
    agent.update(&bed.facade).unwrap();
    withhold(&bed, AWT_PERMISSION, PERMISSION);
    let (_, results, _) = turn(&bed, &request(Surface::Drawer, None), &[("p1", "narrow_probe")]);
    assert_eq!(results, ["narrowed=true holds=false"]);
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

#[test]
fn a_terminal_run_is_narrowed_and_an_mcp_run_is_not() {
    let bed = bed("tui", "", "");
    let _entered = bed.ctx.enter();
    withhold(&bed, AWT_PERMISSION, PERMISSION);
    let (_, tui, _) = turn(&bed, &request(Surface::Tui, None), &[("nt1", "narrow_probe")]);
    assert_eq!(tui, ["narrowed=true holds=false"]);
    // an MCP run is driven by the MCP server with the user's full authority: its row narrows nothing
    let started = start_run(&bed.factory, &request(Surface::Job, None)).unwrap();
    let mut run = load_run(&bed.facade, &started.run_id).unwrap().unwrap();
    run.surface = Surface::Mcp;
    assert!(for_run(&run).unwrap().is_none());
    run.surface = Surface::Tui;
    assert!(for_run(&run).unwrap().is_some());
    assert!(wait_for(&bed.factory, &started.run_id, WAIT).is_ok());
}

#[test]
fn a_run_started_from_a_narrowed_session_is_narrowed_on_any_surface() {
    let bed = bed("started", "", "");
    let _entered = bed.ctx.enter();
    withhold(&bed, AWT_PERMISSION, PERMISSION);
    {
        let _authz = bed.ctx.disable_authz();
        moqui_core::user::internal_login_user(USER).unwrap();
    }
    let narrowing = Arc::new(withhold::load_withheld(USER).unwrap());
    let (_, plain, _) = turn(&bed, &request(Surface::Job, None), &[("ns1", "narrow_probe")]);
    assert_eq!(
        plain,
        ["narrowed=false holds=true"],
        "a job run from a session not narrowed"
    );
    let scope = withhold::scoped_withheld(Some(narrowing));
    let (_, carried, _) = turn(&bed, &request(Surface::Job, None), &[("ns2", "narrow_probe")]);
    drop(scope);
    assert_eq!(
        carried,
        ["narrowed=true holds=false"],
        "a job run started from a narrowed session"
    );
    let marked = || {
        bed.facade
            .find(RUN)
            .unwrap()
            .eq("narrowUserId", Value::string(USER))
            .list()
            .unwrap()
            .values()
            .len()
    };
    assert_eq!(marked(), 1);
    // a run of another user (a trigger's run-as user) is not narrowed by whoever started it
    row(
        &bed.facade,
        "moqui.security.UserAccount",
        &[("userId", OTHER), ("username", OTHER), ("userFullName", "Other")],
    );
    crate::run::grant_agent_use(&bed.facade, OTHER);
    let scope = withhold::scoped_withheld(Some(Arc::new(withhold::load_withheld(USER).unwrap())));
    let other = start_run(
        &bed.factory,
        &StartRequest {
            user_id: OTHER.to_string(),
            ..request(Surface::Job, None)
        },
    )
    .unwrap();
    drop(scope);
    let run = load_run(&bed.facade, &other.run_id).unwrap().unwrap();
    assert_eq!(run.narrow_user_id, None, "another user's run");
    assert!(wait_for(&bed.factory, &other.run_id, WAIT).is_ok());
    // a run started from a drawer run's context is narrowed by its user's settings, also when nothing was off then
    let (_, drawer) = {
        let started = start_run(&bed.factory, &request(Surface::Drawer, None)).unwrap();
        assert!(wait_for(&bed.factory, &started.run_id, WAIT).is_ok());
        (started.conversation_id, started.run_id)
    };
    let origin = |run_id: Option<String>| {
        bed.ctx
            .set_agent_origin(run_id.map(|run_id| moqui_core::context::AgentOrigin {
                mesh_session: None,
                floor_scope: None,
                agent_id: "assist".to_string(),
                run_id: Some(run_id),
                withheld: None,
            }));
    };
    origin(Some(drawer));
    let from_step = start_run(&bed.factory, &request(Surface::Job, None)).unwrap();
    origin(None);
    let run = load_run(&bed.facade, &from_step.run_id).unwrap().unwrap();
    assert_eq!(run.narrow_user_id.as_deref(), Some(USER));
    assert!(wait_for(&bed.factory, &from_step.run_id, WAIT).is_ok());
}

#[test]
fn a_message_queued_from_a_narrowed_session_narrows_the_active_run() {
    let bed = bed("queued", "", "");
    let _entered = bed.ctx.enter();
    withhold(&bed, AWT_PERMISSION, PERMISSION);
    {
        let _authz = bed.ctx.disable_authz();
        moqui_core::user::internal_login_user(USER).unwrap();
    }
    // a job run kept working by a slow read
    fake::script(
        &bed.endpoint,
        vec![
            fake::Reply::steps(vec![
                Step::Tool {
                    id: "q1".to_string(),
                    name: "test_read".to_string(),
                    arguments: json!({"key": "narrow-queued", "waitMs": 1500}).to_string(),
                    pieces: 1,
                },
                Step::Finish("tool_calls".to_string()),
            ]),
            fake::Reply::text("Done."),
            fake::Reply::text("Done again."),
        ],
    );
    let job = start_run(&bed.factory, &request(Surface::Job, None)).unwrap();
    let scope = withhold::scoped_withheld(Some(Arc::new(withhold::load_withheld(USER).unwrap())));
    let queued = start_run(
        &bed.factory,
        &StartRequest {
            text: "And this".to_string(),
            ..request(Surface::Job, Some(&job.conversation_id))
        },
    )
    .unwrap();
    drop(scope);
    assert!(queued.queued && queued.run_id == job.run_id, "{queued:?}");
    let run = load_run(&bed.facade, &job.run_id).unwrap().unwrap();
    assert_eq!(run.narrow_user_id.as_deref(), Some(USER));
    assert!(for_run(&run).unwrap().is_some(), "its next step is narrowed");
    assert!(wait_for(&bed.factory, &job.run_id, WAIT).is_ok());
}

#[test]
fn a_rejected_call_of_a_tool_turned_off_since_keeps_its_rejection() {
    let bed = bed("rejected", "", "");
    let _entered = bed.ctx.enter();
    let (run_id, approval_id) = paused(&bed, "test_approve", json!({"key": "narrow-rejected"}));
    withhold(&bed, AWT_TOOL, "test_approve");
    let (status, result) = decided(
        &bed,
        &run_id,
        &approval_id,
        &crate::approval::Decision::Reject {
            pasted: Vec::new(),
            feedback: "Use the other one".to_string(),
        },
    );
    assert_eq!(status, crate::approval::ApprovalStatus::Rejected);
    assert!(!result.contains("tool_off"), "{result}");
    assert!(crate::tools::tests::calls("narrow-rejected").is_empty());
}

/// A run whose model calls `tool` with `args` and is paused for its approval: the run and the approval.
fn paused(bed: &Bed, tool: &str, args: Json) -> (String, String) {
    fake::script(
        &bed.endpoint,
        vec![
            fake::Reply::steps(vec![
                Step::Tool {
                    id: "a1".to_string(),
                    name: tool.to_string(),
                    arguments: args.to_string(),
                    pieces: 1,
                },
                Step::Finish("tool_calls".to_string()),
            ]),
            fake::Reply::text("Done."),
        ],
    );
    let started = start_run(&bed.factory, &request(Surface::Drawer, None)).unwrap();
    assert_eq!(
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::InputRequired
    );
    let run = load_run(&bed.facade, &started.run_id).unwrap().unwrap();
    (started.run_id, run.pause_ref.unwrap())
}

/// Approve `approval_id` as the user, wait for the run, and answer the approval's status and the last tool result.
fn approved(bed: &Bed, run_id: &str, approval_id: &str) -> (crate::approval::ApprovalStatus, String) {
    decided(
        bed,
        run_id,
        approval_id,
        &crate::approval::Decision::Approve { arguments: None },
    )
}

/// Decide `approval_id` as the user, wait for the run, and answer the approval's status and the last tool result.
fn decided(
    bed: &Bed,
    run_id: &str,
    approval_id: &str,
    decision: &crate::approval::Decision,
) -> (crate::approval::ApprovalStatus, String) {
    crate::approval::decide(
        &bed.factory,
        approval_id,
        &crate::approval::Decider::scripted(USER, crate::approval::Channel::Drawer),
        decision,
    )
    .unwrap();
    assert_eq!(wait_for(&bed.factory, run_id, WAIT).unwrap(), RunState::Completed);
    let status = crate::approval::load(&bed.facade, approval_id).unwrap().unwrap().status;
    let sent = fake::requests(&bed.endpoint);
    let result = sent[sent.len() - 1]["messages"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .find(|message| message["role"] == "tool")
        .map(|message| message["text"].as_str().unwrap_or_default().to_string())
        .unwrap_or_default();
    (status, result)
}

#[test]
fn an_approved_call_of_a_tool_turned_off_since_runs_nothing_and_its_approval_fails() {
    let bed = bed("resumed", "", "");
    let _entered = bed.ctx.enter();
    let (run_id, approval_id) = paused(&bed, "test_approve", json!({"key": "narrow-resumed"}));
    withhold(&bed, AWT_TOOL, "test_approve");
    let (status, result) = approved(&bed, &run_id, &approval_id);
    assert!(result.contains("\"tool_off\""), "{result}");
    assert_eq!(status, crate::approval::ApprovalStatus::Failed);
    assert!(crate::tools::tests::calls("narrow-resumed").is_empty(), "nothing ran");
}

#[test]
fn an_approved_add_on_call_turned_off_since_runs_nothing_and_its_approval_fails() {
    let bed = bed("addon", "", "");
    let _entered = bed.ctx.enter();
    let args = json!({"name": "narrow_lazy", "parameters": {"key": "narrow-addon"}});
    let (run_id, approval_id) = paused(&bed, "run_tool", args);
    withhold(&bed, AWT_TOOL, "narrow_lazy");
    let (status, result) = approved(&bed, &run_id, &approval_id);
    assert!(
        result.contains("turned it off for agents in Assist settings"),
        "{result}"
    );
    assert_eq!(status, crate::approval::ApprovalStatus::Failed);
    assert!(crate::tools::tests::calls("narrow-addon").is_empty(), "nothing ran");
}

#[test]
fn run_tool_of_a_service_turned_off_answers_tool_off() {
    let bed = bed("runtool", "", "");
    let _entered = bed.ctx.enter();
    row(
        &bed.facade,
        catalog::EXPOSURE,
        &[
            ("toolName", "narrow_service"),
            ("serviceName", "org.moqui.impl.BasicServices.find#Enumeration"),
            ("title", "Find enumerations"),
            ("lockVersion", "1"),
        ],
    );
    withhold(&bed, AWT_TOOL, "narrow_service");
    fake::script(
        &bed.endpoint,
        vec![
            fake::Reply::steps(vec![
                Step::Tool {
                    id: "rt1".to_string(),
                    name: "run_tool".to_string(),
                    arguments: json!({"name": "narrow_service", "parameters": {}}).to_string(),
                    pieces: 1,
                },
                Step::Finish("tool_calls".to_string()),
            ]),
            fake::Reply::text("Done."),
        ],
    );
    let started = start_run(&bed.factory, &request(Surface::Drawer, None)).unwrap();
    assert_eq!(
        wait_for(&bed.factory, &started.run_id, WAIT).unwrap(),
        RunState::Completed
    );
    let sent = fake::requests(&bed.endpoint);
    let result = sent[sent.len() - 1]["messages"].to_string();
    assert!(
        result.contains("tool_off") && result.contains("Do not work around it"),
        "{result}"
    );
}

#[test]
fn input_submitted_from_a_narrowed_session_narrows_the_run() {
    let bed = bed("submitted", "", "");
    let _entered = bed.ctx.enter();
    withhold(&bed, AWT_PERMISSION, PERMISSION);
    {
        let _authz = bed.ctx.disable_authz();
        moqui_core::user::internal_login_user(USER).unwrap();
    }
    fake::script(
        &bed.endpoint,
        vec![
            fake::Reply::steps(vec![
                Step::Tool {
                    id: "s1".to_string(),
                    name: "test_read".to_string(),
                    arguments: json!({"key": "narrow-submitted", "waitMs": 1500}).to_string(),
                    pieces: 1,
                },
                Step::Finish("tool_calls".to_string()),
            ]),
            fake::Reply::text("Done."),
            fake::Reply::text("Done again."),
        ],
    );
    let job = start_run(&bed.factory, &request(Surface::Job, None)).unwrap();
    let scope = withhold::scoped_withheld(Some(Arc::new(withhold::load_withheld(USER).unwrap())));
    crate::run::submit_input(&bed.factory, &job.run_id, USER, "message", "And this", None).unwrap();
    drop(scope);
    let run = load_run(&bed.facade, &job.run_id).unwrap().unwrap();
    assert_eq!(run.narrow_user_id.as_deref(), Some(USER));
    assert!(wait_for(&bed.factory, &job.run_id, WAIT).is_ok());
}

#[test]
fn a_step_does_not_fold_in_input_whose_run_was_narrowed_after_it_loaded() {
    let bed = bed("since", "", "");
    let _entered = bed.ctx.enter();
    let (_, _, _) = turn(&bed, &request(Surface::Job, None), &[("si1", "narrow_probe")]);
    let run_id = bed
        .facade
        .find(RUN)
        .unwrap()
        .eq("userId", Value::string(USER))
        .one()
        .unwrap()
        .and_then(|row| crate::text_of(&row, "agentRunId"))
        .unwrap();
    // as the step loaded it, then marked by a message queued from a narrowed context
    let loaded = load_run(&bed.facade, &run_id).unwrap().unwrap();
    assert_eq!(loaded.narrow_user_id, None);
    mark_queued(&bed.facade, &run_id, USER).unwrap();
    let input = |kind: &str| crate::run::step::OpenInput {
        input_id: "I1".to_string(),
        kind: kind.to_string(),
        text: "more".to_string(),
        data: None,
        client_message_id: None,
    };
    let since = |run: &crate::run::RunRow, kind: &str| {
        crate::run::step::narrowed_since(&bed.facade, run, &[input(kind)]).unwrap()
    };
    assert!(since(&loaded, "message"), "a message is not folded in un-narrowed");
    assert!(since(&loaded, "answer"));
    assert!(!since(&loaded, "remote"), "a remote reply is not the user's");
    let fresh = load_run(&bed.facade, &run_id).unwrap().unwrap();
    assert!(
        !since(&fresh, "message"),
        "a fresh step loads the narrowing and goes on"
    );
}

/// A run started under a narrow credential (an `ai` app password on A2A or MCP) keeps the credential's scope in its
/// steps: its tool calls are refused a sealed permission the user holds, and keep the scope's own
/// (plans/archive/Sealed-Secrets.md §3.6 "Credential scope"); a run started by a full sign-in is not narrowed by it.
#[test]
fn a_run_started_under_a_narrow_credential_keeps_its_scope() {
    let bed = bed("scope", "", "");
    let _entered = bed.ctx.enter();
    for permission in ["CONF_EDIT", "LlmGatewayUse"] {
        crate::run::test_support::grant(&bed.facade, USER, permission);
    }
    {
        let _authz = bed.ctx.disable_authz();
        moqui_core::user::internal_login_user(USER).unwrap();
    }
    let (_, full, _) = turn(&bed, &request(Surface::Job, None), &[("sc1", "scope_probe")]);
    assert_eq!(full, ["conf=true gateway=true"], "a run of a full sign-in");
    // the request's sign-in by an app password taken for `ai`: its floor, as the origin of carried work sets it
    bed.ctx.set_agent_origin(Some(moqui_core::context::AgentOrigin {
        mesh_session: None,
        agent_id: String::new(),
        run_id: None,
        withheld: None,
        floor_scope: Some("ai".to_string()),
    }));
    let (_, narrow, _) = turn(&bed, &request(Surface::Job, None), &[("sc2", "scope_probe")]);
    assert_eq!(
        narrow,
        ["conf=false gateway=true"],
        "a run started under the app password"
    );
    let scoped = bed
        .facade
        .find(RUN)
        .unwrap()
        .eq("narrowScope", Value::string("ai"))
        .list()
        .unwrap()
        .values()
        .len();
    assert_eq!(scoped, 1, "the run records the scope it was started under");
}

#[test]
fn code_is_headless_and_needs_an_explicit_opt_in() {
    let code = Surface::parse("AgsfCode").unwrap();
    assert_eq!(code.as_str(), "code");
    assert!(code.is_headless());
    assert_eq!(ClientCaps::for_surface(code), ClientCaps::default());
    let mut agent = crate::run::AgentDef::default();
    assert!(!agent.serves(code));
    agent.surfaces.push(code);
    assert!(agent.serves(code));
}

/// A message under a narrow credential to a run that a full sign-in started: from then on the run keeps the credential's
/// scope, and a step that loaded it before takes the message only once it is loaded again.
#[test]
fn a_message_under_a_narrow_credential_holds_the_run_to_its_scope() {
    let bed = bed("scopedinput", "", "");
    let _entered = bed.ctx.enter();
    for permission in ["CONF_EDIT", "LlmGatewayUse"] {
        crate::run::test_support::grant(&bed.facade, USER, permission);
    }
    {
        let _authz = bed.ctx.disable_authz();
        moqui_core::user::internal_login_user(USER).unwrap();
    }
    fake::script(
        &bed.endpoint,
        vec![
            fake::Reply::steps(vec![
                Step::Tool {
                    id: "si1".to_string(),
                    name: "test_read".to_string(),
                    arguments: json!({"key": "narrow-scoped-input", "waitMs": 1500}).to_string(),
                    pieces: 1,
                },
                Step::Finish("tool_calls".to_string()),
            ]),
            calls(&[("si2", "scope_probe")]),
            fake::Reply::text("Done."),
            fake::Reply::text("Done again."),
        ],
    );
    let job = start_run(&bed.factory, &request(Surface::Job, None)).unwrap();
    let before = load_run(&bed.facade, &job.run_id).unwrap().unwrap();
    assert_eq!(before.narrow_scope, None, "a run of a full sign-in");
    // the message's sign-in by an app password taken for `ai`, as an A2A client's
    bed.ctx.set_agent_origin(Some(moqui_core::context::AgentOrigin {
        mesh_session: None,
        agent_id: String::new(),
        run_id: None,
        withheld: None,
        floor_scope: Some("ai".to_string()),
    }));
    crate::run::submit_input(&bed.factory, &job.run_id, USER, "message", "And this", None).unwrap();
    let run = load_run(&bed.facade, &job.run_id).unwrap().unwrap();
    assert_eq!(run.narrow_scope.as_deref(), Some("ai"));
    let input = crate::run::step::OpenInput {
        input_id: "I1".to_string(),
        kind: "message".to_string(),
        text: "And this".to_string(),
        data: None,
        client_message_id: None,
    };
    let since = |run: &crate::run::RunRow| {
        crate::run::step::narrowed_since(&bed.facade, run, std::slice::from_ref(&input)).unwrap()
    };
    assert!(since(&before) && !since(&run));
    assert_eq!(wait_for(&bed.factory, &job.run_id, WAIT).unwrap(), RunState::Completed);
    let sent = fake::requests(&bed.endpoint);
    let result = sent[sent.len() - 1]["messages"].to_string();
    assert!(result.contains("conf=false gateway=true"), "{result}");
}

/// What a person writes with a decision drives the run as a message does; an approval alone gives it nothing.
#[test]
fn a_decision_with_words_under_a_narrow_credential_holds_the_run_to_its_scope() {
    use crate::approval::Decision;
    let bed = bed("scopeddecision", "", "");
    let _entered = bed.ctx.enter();
    let scoped = || {
        bed.ctx.set_agent_origin(Some(moqui_core::context::AgentOrigin {
            mesh_session: None,
            agent_id: String::new(),
            run_id: None,
            withheld: None,
            floor_scope: Some("ai".to_string()),
        }));
    };
    let edited = Decision::Approve {
        arguments: Some(json!({"key": "narrow-edited"})),
    };
    let told = Decision::Reject {
        feedback: "Take the other one".to_string(),
        pasted: Vec::new(),
    };
    for (decision, scope) in [
        (Decision::Approve { arguments: None }, None),
        (edited, Some("ai")),
        (told, Some("ai")),
    ] {
        bed.ctx.set_agent_origin(None);
        let (run_id, approval_id) = paused(&bed, "test_approve", json!({"key": "narrow-decided"}));
        {
            let _authz = bed.ctx.disable_authz();
            moqui_core::user::internal_login_user(USER).unwrap();
        }
        scoped();
        decided(&bed, &run_id, &approval_id, &decision);
        let run = load_run(&bed.facade, &run_id).unwrap().unwrap();
        assert_eq!(run.narrow_scope.as_deref(), scope, "{decision:?}");
    }
    // and a refusal says so
    let note = crate::tools::discover::key_note();
    assert!(
        note.contains("a key made for one service") && note.contains("a new message"),
        "{note}"
    );
    bed.ctx.set_agent_origin(None);
}

#[test]
fn the_scopes_of_a_run_are_kept_once_each() {
    assert_eq!(join_scopes(None, "ai"), "ai");
    assert_eq!(join_scopes(Some("ai"), "ai"), "ai");
    assert_eq!(join_scopes(Some("ai"), "gateway"), "ai,gateway");
}
