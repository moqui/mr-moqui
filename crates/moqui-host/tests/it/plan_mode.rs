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
//! Plan mode (docs/ai/Assist.md, Modes) with every tool of the server registered: each write of the table is called in
//! Plan and refused with `plan_mode`, and nothing is written or asked; each read of it is called and not refused. The
//! table names every registered tool, so one added later fails the test until it says what it does; what it cannot call
//! here it says where it is tested. The tools made from rows, remote agents' and MCP servers', are in moqui-llm's
//! `tools/remote_tests.rs`, and a worker's writes in `approval/plan_tests.rs`.

#![cfg(unix)]

use std::sync::Arc;
use std::time::Duration;

use moqui_core::context::ExecutionContextFactory;
use moqui_lib::object::{to_plain_string, Value};
use moqui_llm::approval::mode::Mode;
use moqui_llm::provider::fake::{self, Reply, Step};
use moqui_llm::run::{self, RunState, StartRequest};
use serde_json::{json, Value as Json};

pub(crate) const ENDPOINT: &str = "plan-mode-fake";
pub(crate) const WAIT: Duration = Duration::from_secs(60);

/// What a registered tool does in Plan.
enum Does {
    /// It reads: this call of it runs.
    Reads(Json),
    /// Each of these calls writes: refused.
    Writes(Vec<Json>),
    /// It is not called here, for this reason.
    Elsewhere(#[allow(dead_code)] &'static str),
}

/// A call of `run_tool`.
pub(crate) fn lazy(name: &str, parameters: Json) -> Json {
    json!({"name": name, "parameters": parameters})
}

const SKILL: &str = "---\nname: close-the-office\ndescription: Use when the office closes\nkind: procedure\n---\n\n\
    # Close the office\n\n1. Lock the door.\n";

fn table() -> Vec<(&'static str, Does)> {
    let terminal = |action: &str| json!({"action": action, "sessionId": "s1", "text": "touch x"});
    vec![
        (
            "artifact",
            Does::Reads(json!({"action": "find", "text": "UserAccount"})),
        ),
        (
            "ask",
            Does::Elsewhere("it pauses for the user: the answer is a message"),
        ),
        ("browser", Does::Elsewhere("a presenter's own, in a call")),
        (
            "call_screen",
            Does::Elsewhere("a call's member's own: it takes one picture and changes nothing"),
        ),
        (
            "make_image",
            Does::Elsewhere("a picture kept with the conversation's step, and no record: moqui-llm imagine_tests.rs"),
        ),
        (
            "make_video",
            Does::Writes(vec![lazy("make_video", json!({"prompt": "A fox runs"}))]),
        ),
        (
            "cancel_video",
            Does::Writes(vec![lazy("cancel_video", json!({"llmVideoId": "NONE"}))]),
        ),
        (
            "page",
            Does::Elsewhere("it reads, points and goes in the user's own page: moqui-llm run/page_tests.rs"),
        ),
        (
            "check",
            Does::Reads(json!({"file": "component://my-site/component.xml"})),
        ),
        ("data", Does::Reads(json!({"path": "/apps/system/Visit/VisitList"}))),
        (
            "delegate_task",
            Does::Elsewhere(
                "an agent's with workers: it gives work to one that only reads, and no other: moqui-llm run/tasks_tests.rs, \
                 plan_gives_tasks_to_readers_alone",
            ),
        ),
        ("describe_tools", Does::Reads(json!({"names": ["plan_enum_update"]}))),
        ("discover", Does::Reads(json!({}))),
        // The Dev session owns no D1. These reach the document tools through run_tool in Plan
        // and must fail for lack of a reference, never for attempting a write.
        ("document_info", Does::Reads(lazy("document_info", json!({"ref":"D1"})))),
        ("document_read", Does::Reads(lazy("document_read", json!({"ref":"D1"})))),
        ("document_search", Does::Reads(lazy("document_search", json!({"ref":"D1","query":"amount"})))),
        ("find_tools", Does::Reads(json!({"text": "enumeration"}))),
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
            "present_plan",
            Does::Elsewhere("the conversation's own: the other parts of this test"),
        ),
        (
            "preview",
            Does::Elsewhere("pictures of a page, which read: a_screen_is_looked_at_in_plan"),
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
        ("rule", Does::Reads(json!({"id": "C01"}))),
        (
            "container",
            Does::Writes(vec![json!({"command": "ls", "keep": ["**"]})]),
        ),
        ("test_held", Does::Elsewhere("a test's, a call that lasts: dev_implement.rs")),
        ("test_keeps", Does::Elsewhere("a test's, for container: spec_runs.rs")),
        (
            "run_specs",
            Does::Elsewhere(
                "a process of its own with a database thrown away; a worktree's on this machine: spec_runs.rs",
            ),
        ),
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
        ("screen", Does::Elsewhere("agent_screens.rs, a_save_is_refused_in_plan")),
        ("search", Does::Reads(json!({"text": "john"}))),
        (
            "set_field",
            Does::Writes(vec![
                json!({"entityName": "moqui.basic.Enumeration", "pk": {"enumId": "PLAN_E1"},
                "fieldName": "description", "value": "Changed"}),
            ]),
        ),
        ("skill", Does::Reads(json!({"name": "moqui-dev"}))),
        ("source", Does::Reads(json!({"action": "roots"}))),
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
                json!({"action": "commit", "root": "my-site", "files": ["a.xml"], "summary": "x"}),
                json!({"action": "push", "root": "my-site"}),
            ]),
        ),
        (
            "task_cancel",
            Does::Elsewhere("an agent's with workers: it stops one, which changes nothing but the run's own work"),
        ),
        (
            "task_send",
            Does::Elsewhere("an agent's with workers: to one that only reads, as delegate_task, and tested with it"),
        ),
        (
            "task_status",
            Does::Elsewhere("an agent's with workers: it reads how their tasks stand"),
        ),
        (
            "task_wait",
            Does::Elsewhere("an agent's with workers: it pauses until their tasks ended, and writes nothing"),
        ),
        // a start keeps a row of its own, which says what to tell the agent of, and changes nothing else
        ("watch", Does::Reads(lazy("watch", json!({"action": "list"})))),
        ("write_ui", Does::Writes(vec![json!({"run": "saveIt"})])),
    ]
}

pub(crate) fn gate() -> crate::common::Gate {
    let judge = crate::auto_mode::JUDGE;
    let agent = crate::common::dev_agent_rows();
    let data = include_str!("../../../../runtime/components/dev/dev-aide/data/DevAideSecurityData.xml").replace(
        "</entity-facade-xml>",
        &format!(
            r#"{agent}    <moqui.llm.LlmEndpoint llmEndpointId="{ENDPOINT}" protocol="fake" description="Plan mode fake" isLocal="Y"/>
    <moqui.llm.LlmModel modelId="{ENDPOINT}" llmEndpointId="{ENDPOINT}" providerModel="fake-1" tier="fast" contextWindow="65536"/>
    <moqui.llm.LlmFeatureBinding featureId="assist" modelId="{ENDPOINT}" reasoningLevel="none"/>
    <moqui.llm.LlmEndpoint llmEndpointId="{judge}" protocol="fake" description="Auto-approve fake" isLocal="Y"/>
    <moqui.llm.LlmModel modelId="{judge}" llmEndpointId="{judge}" providerModel="fake-2" tier="fast" contextWindow="65536"/>
    <moqui.llm.LlmFeatureBinding featureId="auto-approve" modelId="{judge}" reasoningLevel="low"/>
    <moqui.security.UserAccount userId="PLAN_EXT" username="plan.ext" userFullName="Site Extender"/>
    <moqui.security.UserGroupMember userGroupId="DEV_AIDE_EXTENDERS" userId="PLAN_EXT" fromDate="0"/>
    <moqui.security.UserGroup userGroupId="PLAN_AGENTS" description="Plan mode test"/>
    <moqui.security.UserGroupPermission userGroupId="PLAN_AGENTS" userPermissionId="AgentUse" fromDate="0"/>
    <moqui.security.UserGroupMember userGroupId="PLAN_AGENTS" userId="PLAN_EXT" fromDate="0"/>
    <moqui.basic.EnumerationType enumTypeId="PlanType" description="Plan"/>
    <moqui.basic.Enumeration enumId="PLAN_E1" enumTypeId="PlanType" description="Old"/>
    <moqui.agent.AgentToolExposure toolName="plan_enum_update" serviceName="update#moqui.basic.Enumeration"
        title="Change an enumeration" lockVersion="1"/>
    <moqui.agent.AgentToolExposure toolName="plan_enum_delete" serviceName="delete#moqui.basic.Enumeration"
        title="Remove an enumeration" lockVersion="1"/>
    <moqui.security.ArtifactGroup artifactGroupId="PLAN_ENUMS" description="Plan mode test"/>
    <moqui.security.ArtifactGroupMember artifactGroupId="PLAN_ENUMS" artifactName="moqui.basic.Enumeration" artifactTypeEnumId="AT_ENTITY"/>
    <moqui.security.ArtifactAuthz artifactAuthzId="PLAN_ENUMS" userGroupId="ADMIN" artifactGroupId="PLAN_ENUMS" authzTypeEnumId="AUTHZT_ALWAYS" authzActionEnumId="AUTHZA_ALL"/>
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
            ("moqui_conf__dev_aide__developed_default", "false"),
            // specs run on this machine, whatever engine it has
            ("moqui_conf__dev_aide__agent_container", "false"),
            ("moqui_conf__llm_facade__auto_approve__enabled", "true"),
            ("moqui_conf__llm_facade__auto_approve__max_denials_in_row", "0"),
            ("moqui_conf__llm_facade__auto_approve__max_denials", "0"),
            // more runs of one user than a person starts in the limit's time
            (
                "moqui_conf__artifact_execution_facade__artifact_execution__AT_LLM__tarpit_enabled",
                "false",
            ),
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
            (
                "components/addon/bare-app/component.xml",
                r#"<component name="bare-app"/>"#,
            ),
        ],
        &[(dev_aide.to_str().unwrap(), "components/dev/dev-aide")],
    )
}

/// One reply that makes `calls`.
pub(crate) fn calls(calls: &[(String, Json)]) -> Reply {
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
    running(factory, Mode::Plan, replies)
}

/// [`planning`] in `mode`.
pub(crate) fn running(
    factory: &Arc<ExecutionContextFactory>,
    mode: Mode,
    replies: Vec<Reply>,
) -> (String, RunState, Vec<String>) {
    running_in(factory, "EX_JOHN_DOE", mode, None, replies)
}

/// [`running`] as `user_id`, in `conversation_id`, a new one when none is given.
pub(crate) fn running_in(
    factory: &Arc<ExecutionContextFactory>,
    user_id: &str,
    mode: Mode,
    conversation_id: Option<String>,
    replies: Vec<Reply>,
) -> (String, RunState, Vec<String>) {
    fake::clear(ENDPOINT);
    fake::script(ENDPOINT, replies);
    let started = run::start_run(
        factory,
        &StartRequest {
            user_id: user_id.to_string(),
            agent_id: "dev".to_string(),
            conversation_id,
            text: "Change it all".to_string(),
            extra_caps: [moqui_llm::tools::caps::PRESENT, moqui_llm::ai_task::AI_FIELD_CAP]
                .map(str::to_string)
                .to_vec(),
            mode: Some(mode),
            said: Some(json!(true)),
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

/// A plan's `.md` file is written with no card, recorded with the channel `mode`, and again when it is as Plan left it;
/// a link, another type, another folder, an upstream component and a path out of the folder are refused; and a file that
/// was there before asks.
fn plan_files(factory: &Arc<ExecutionContextFactory>, site: &std::path::Path) {
    std::fs::create_dir_all(site.join("plan")).unwrap();
    std::fs::write(site.join("plan/Mine.md"), "# Mine\n").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(site.join("component.xml"), site.join("plan/link.md")).unwrap();
        std::os::unix::fs::symlink(site.join("new.xml"), site.join("plan/dangling.md")).unwrap();
        std::os::unix::fs::symlink(site.join("nowhere"), site.join("plan/away")).unwrap();
    }
    let propose = |file: &str, change: Json| {
        let mut change = change;
        change["file"] = json!(file);
        (
            "propose_edit".to_string(),
            json!({"summary": "the plan", "files": [change]}),
        )
    };
    let text = || json!({"text": "# Orders\n\nAdd a field.\n"});
    let orders = "component://my-site/plan/Orders.md";
    let made = [
        (propose(orders, text()), true),
        (
            propose(orders, json!({"edits": [{"old": "a field", "new": "two fields"}]})),
            true,
        ),
        (propose("component://my-site/plan/../screen/Orders.md", text()), false),
        #[cfg(unix)]
        (propose("component://my-site/plan/link.md", text()), false),
        #[cfg(unix)]
        (propose("component://my-site/plan/dangling.md", text()), false),
        (propose("component://my-site/plan/Orders.xml", text()), false),
        (propose("component://my-site/screen/Orders.md", text()), false),
        (propose("component://upstream-app/plan/Orders.md", text()), false),
        (propose("component://my-site/plans/../plan.md", text()), false),
        #[cfg(unix)]
        (propose("component://my-site/plan/away/Orders.md", text()), false),
        // a name with no folder goes to the folder of the plans made here, which is not there yet
        (propose("Short.md", text()), true),
        (
            propose("Short.md", json!({"edits": [{"old": "a field", "new": "no field"}]})),
            true,
        ),
    ];
    let made_calls: Vec<(String, Json)> = made.iter().map(|(call, _)| call.clone()).collect();
    let (run_id, state, results) = planning(
        factory,
        vec![
            calls(&[("skill".to_string(), json!({"name": "moqui-dev"}))]),
            calls(&made_calls),
            calls(&[propose("component://my-site/plan/Mine.md", text())]),
        ],
    );
    assert_eq!(
        state,
        RunState::InputRequired,
        "a file Plan did not write asks: {results:?}"
    );
    for (((_, arguments), written), result) in made.iter().zip(&results[1..]) {
        assert_eq!(result.starts_with("Written: "), *written, "{arguments}: {result}");
    }
    assert_eq!(
        std::fs::read_to_string(site.join("plan/Orders.md")).unwrap(),
        "# Orders\n\nAdd two fields.\n"
    );
    assert_eq!(std::fs::read_to_string(site.join("plan/Mine.md")).unwrap(), "# Mine\n");
    assert_eq!(
        std::fs::read_to_string(site.join("plan/assist/Short.md")).unwrap(),
        "# Orders\n\nAdd no field.\n"
    );
    for absent in ["screen/Orders.md", "plan/Orders.xml", "new.xml", "nowhere", "plan.md"] {
        assert!(!site.join(absent).exists(), "{absent}");
    }
    let mut decided: Vec<String> = factory
        .entity()
        .unwrap()
        .find("moqui.agent.AgentApproval")
        .unwrap()
        .eq("agentRunId", Value::string(&run_id))
        .disable_authz()
        .list()
        .unwrap()
        .values()
        .iter()
        .map(|row| {
            let text = |field: &str| row.get(field).map(to_plain_string).unwrap_or_default();
            format!("{} {}", text("statusId"), text("decisionChannel"))
        })
        .collect();
    decided.sort();
    let mut expected = vec!["AgaExecuted mode"; 4];
    expected.push("AgaPending ");
    assert_eq!(decided, expected);
}

/// A plan presented as text goes in a file of the project it names, the site component or one of a root developed here:
/// in `plans/assist/` when it has a `plans/` folder, else in `plan/assist/`, made for it when neither is there; with no
/// card for the file and never over one that is there. It outlives its approval: the user edits the file, and what it
/// says then is what the next run presents.
fn a_plan_is_kept_in_a_file(factory: &Arc<ExecutionContextFactory>, site: &std::path::Path) {
    let (upstream, bare) = (site.with_file_name("upstream-app"), site.with_file_name("bare-app"));
    {
        let context = factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        for (id, location) in [("PLAN_UP", &upstream), ("PLAN_BARE", &bare)] {
            let mut root = factory.entity().unwrap().make_value("moqui.dev.DevAideRoot").unwrap();
            root.set("rootId", Value::string(id));
            root.set("location", Value::string(location.display().to_string()));
            root.set("developed", Value::string("Y"));
            root.create(&factory.entity().unwrap()).unwrap();
        }
    }
    let plan = |component: &str| {
        calls(&[(
            "present_plan".to_string(),
            json!({"title": "Order dates", "summary": "A date for each order", "steps": ["Add the field"],
                "text": format!("Add it in component://{component}/entity/Orders.xml.")}),
        )])
    };
    std::fs::write(site.join("plan/assist/Order-Dates.md"), "# Mine\n").unwrap();
    std::fs::create_dir(upstream.join("plans")).unwrap();
    let card = |run_id: &str| {
        let facade = factory.entity().unwrap();
        let run = run::load_run(&facade, run_id).unwrap().unwrap();
        moqui_llm::approval::load(&facade, &run.pause_ref.unwrap())
            .unwrap()
            .unwrap()
    };
    let kept_at = "component://my-site/plan/assist/Order-Dates-2.md";
    let (run_id, state, _) = planning(factory, vec![plan("my-site")]);
    assert_eq!(state, RunState::InputRequired);
    assert_eq!(card(&run_id).args["file"], kept_at);
    assert_eq!(
        std::fs::read_to_string(site.join("plan/assist/Order-Dates.md")).unwrap(),
        "# Mine\n"
    );
    let file = site.join("plan/assist/Order-Dates-2.md");
    let kept = std::fs::read_to_string(&file).unwrap();
    assert!(
        kept.starts_with("# Order dates\n") && kept.contains("1. Add the field"),
        "{kept}"
    );
    assert_eq!(card(&run_id).args["text"].as_str().map(str::trim), Some(kept.trim()));

    assert!(!bare.join("plan").exists());
    for (component, folder) in [("upstream-app", "plans/assist"), ("bare-app", "plan/assist")] {
        let (other, _, _) = planning(factory, vec![plan(component)]);
        assert_eq!(
            card(&other).args["file"],
            format!("component://{component}/{folder}/Order-Dates.md")
        );
        assert!(site
            .with_file_name(component)
            .join(folder)
            .join("Order-Dates.md")
            .exists());
    }
    assert!(!upstream.join("plan").exists());

    // the first one's wait runs out, the user edits the file, and it is presented as it is now
    let facade = factory.entity().unwrap();
    facade
        .find("moqui.agent.AgentRun")
        .unwrap()
        .eq("agentRunId", Value::string(&run_id))
        .disable_authz()
        .update_all([(
            "pauseExpireDate".to_string(),
            moqui_core::user::stamp_value(jiff::Timestamp::now().as_millisecond() - 60_000),
        )])
        .unwrap();
    assert!(run::lease::expire_pauses(factory).unwrap() >= 1);
    std::fs::write(
        &file,
        kept.replace("a date", "two dates").replace("A date", "Two dates"),
    )
    .unwrap();
    let conversation_id = run::load_run(&facade, &run_id).unwrap().unwrap().conversation_id;
    fake::clear(ENDPOINT);
    let said = json!({"title": "Order dates", "summary": "Two dates for each order", "steps": ["Add both fields"],
        "file": kept_at});
    fake::script(
        ENDPOINT,
        vec![
            calls(&[("present_plan".to_string(), json!({"action": "again"}))]),
            calls(&[("present_plan".to_string(), said)]),
        ],
    );
    let next = run::start_run(
        factory,
        &StartRequest {
            user_id: "EX_JOHN_DOE".to_string(),
            agent_id: "dev".to_string(),
            conversation_id: Some(conversation_id),
            text: "Go on with the plan".to_string(),
            ..StartRequest::default()
        },
    )
    .unwrap();
    assert_eq!(
        run::wait_for(factory, &next.run_id, WAIT).unwrap(),
        RunState::InputRequired
    );
    let again = card(&next.run_id);
    assert_eq!(again.args["file"], kept_at);
    assert_eq!(again.args["steps"], json!(["Add both fields"]));
    let sent = fake::requests(ENDPOINT).last().unwrap().to_string();
    assert!(
        sent.contains("plan_edited"),
        "the old steps are not shown beside it: {sent}"
    );
    assert!(
        again.args["text"]
            .as_str()
            .unwrap()
            .contains("Two dates for each order"),
        "{}",
        again.args
    );
    assert!(!site.join("plan/assist/Order-Dates-3.md").exists());

    // approved, the note that ends Plan says what to do with the file when the work is complete
    fake::script(ENDPOINT, vec![Reply::text("Going on.")]);
    let answer = moqui_llm::testkit::agents::spec::ScriptedApproval {
        kind: "approve".to_string(),
        ..Default::default()
    };
    moqui_llm::testkit::agents::answer_approval(factory, &next.run_id, "EX_JOHN_DOE", &answer);
    assert_eq!(run::wait_for(factory, &next.run_id, WAIT).unwrap(), RunState::Completed);
    let note = || {
        let sent = fake::requests(ENDPOINT).last().unwrap()["messages"].clone();
        sent.as_array().unwrap().last().unwrap()["text"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let closes =
        |note: &str| note.starts_with("<mode name=\"manual\">") && note.contains(&format!("delete its file {kept_at}"));
    assert!(closes(&note()), "{}", note());

    // edited once more, an approved plan is read with its steps and those done, which the file does not say
    std::fs::write(&file, "# Order dates\n\nMine now.\n").unwrap();
    fake::script(
        ENDPOINT,
        vec![
            calls(&[
                ("present_plan".to_string(), json!({"action": "done", "step": 1})),
                (
                    "present_plan".to_string(),
                    json!({"action": "read", "plan": "Order dates"}),
                ),
            ]),
            Reply::text("Read."),
        ],
    );
    let read = run::start_run(
        factory,
        &StartRequest {
            user_id: "EX_JOHN_DOE".to_string(),
            agent_id: "dev".to_string(),
            conversation_id: Some(next.conversation_id.clone()),
            text: "Where are we?".to_string(),
            ..StartRequest::default()
        },
    )
    .unwrap();
    run::wait_for(factory, &read.run_id, WAIT).unwrap();
    let sent = fake::requests(ENDPOINT).last().unwrap()["messages"].to_string();
    assert!(
        sent.contains("1. Add both fields (done)") && sent.contains("Mine now."),
        "{sent}"
    );

    // and a compaction long after says it again
    for turn in 1..=4 {
        if turn == 4 {
            facade
                .find("moqui.agent.AgentConversation")
                .unwrap()
                .eq("conversationId", Value::string(&next.conversation_id))
                .disable_authz()
                .update_all([("summarizeNext".to_string(), Value::string("Y"))])
                .unwrap();
            fake::script(ENDPOINT, vec![Reply::text("They planned dates.")]);
        }
        fake::script(ENDPOINT, vec![Reply::text("Yes.")]);
        let run = run::start_run(
            factory,
            &StartRequest {
                user_id: "EX_JOHN_DOE".to_string(),
                agent_id: "dev".to_string(),
                conversation_id: Some(next.conversation_id.clone()),
                text: format!("Message {turn}"),
                ..StartRequest::default()
            },
        )
        .unwrap();
        run::wait_for(factory, &run.run_id, WAIT).unwrap();
    }
    assert!(closes(&note()), "{}", note());
}

/// A plan's file the user had before stays theirs once they approve a change of it: Plan neither deletes nor rewrites it
/// with no card after, whether the change was proposed in Plan or approved after Plan was turned on.
fn an_approved_change_makes_no_file_plans_own(factory: &Arc<ExecutionContextFactory>, site: &std::path::Path) {
    let file = "component://my-site/plan/Theirs.md";
    let path = site.join("plan/Theirs.md");
    let propose = |change: Json| {
        let mut change = change;
        change["file"] = json!(file);
        (
            "propose_edit".to_string(),
            json!({"summary": "the plan", "files": [change]}),
        )
    };
    for proposed_in in [Mode::Plan, Mode::Manual] {
        std::fs::write(&path, "# Theirs\n").unwrap();
        let (run_id, state, _) = running(
            factory,
            proposed_in,
            vec![
                calls(&[("skill".to_string(), json!({"name": "moqui-dev"}))]),
                calls(&[propose(json!({"edits": [{"old": "Theirs", "new": "Ours"}]}))]),
                calls(&[propose(json!({"delete": true}))]),
                calls(&[propose(json!({"text": "# Mine alone\n"}))]),
            ],
        );
        assert_eq!(state, RunState::InputRequired);
        let facade = factory.entity().unwrap();
        let conversation_id = run::load_run(&facade, &run_id).unwrap().unwrap().conversation_id;
        let (runtime, interaction) = Mode::Plan.enum_ids();
        facade
            .find("moqui.agent.AgentConversation")
            .unwrap()
            .eq("conversationId", Value::string(&conversation_id))
            .disable_authz()
            .update_all([
                ("runtimeModeEnumId".to_string(), Value::string(runtime)),
                ("interactionModeEnumId".to_string(), Value::string(interaction)),
            ])
            .unwrap();
        let answer = moqui_llm::testkit::agents::spec::ScriptedApproval {
            kind: "approve".to_string(),
            ..Default::default()
        };
        moqui_llm::testkit::agents::answer_approval(factory, &run_id, "EX_JOHN_DOE", &answer);
        // the deletion is refused, and the rewrite asks
        assert_eq!(
            run::wait_for(factory, &run_id, WAIT).unwrap(),
            RunState::InputRequired,
            "{proposed_in:?}"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "# Ours\n", "{proposed_in:?}");
        let sent = fake::requests(ENDPOINT).last().unwrap().to_string();
        assert!(sent.contains("Plan deletes only a plan's file"), "{sent}");
    }
}

/// A change set deletes a file once its user approved, beside an edit of another, and only when it is as it was
/// proposed; a folder, a file outside the roots and one that is changed too are refused. The card says what goes. In Plan
/// only a plan's file that Plan wrote goes, with no card.
fn a_change_set_deletes_files(factory: &Arc<ExecutionContextFactory>, site: &std::path::Path) {
    let name = |file: &str| format!("component://my-site/{file}");
    let propose = |files: Json| {
        (
            "propose_edit".to_string(),
            json!({"summary": "Tidy up", "files": files}),
        )
    };
    let delete = |file: &str| json!({"file": file, "delete": true});
    let skill = || calls(&[("skill".to_string(), json!({"name": "moqui-dev"}))]);
    std::fs::create_dir_all(site.join("notes")).unwrap();
    for (file, text) in [
        ("Gone.txt", "one\ntwo\n"),
        ("Keep.txt", "old\n"),
        ("Late.txt", "as proposed\n"),
    ] {
        std::fs::write(site.join("notes").join(file), text).unwrap();
    }
    let decide = |run_id: &str| {
        let facade = factory.entity().unwrap();
        let run = run::load_run(&facade, run_id).unwrap().unwrap();
        let view = moqui_llm::approval::load(&facade, &run.pause_ref.unwrap())
            .unwrap()
            .unwrap();
        let answer = moqui_llm::testkit::agents::spec::ScriptedApproval {
            kind: "approve".to_string(),
            ..Default::default()
        };
        assert_eq!(
            moqui_llm::testkit::agents::answer_approval(factory, run_id, "EX_JOHN_DOE", &answer),
            moqui_llm::testkit::agents::ApprovalApplied::Applied
        );
        assert_eq!(run::wait_for(factory, run_id, WAIT).unwrap(), RunState::Completed);
        view
    };

    let (run_id, state, results) = running(
        factory,
        Mode::Manual,
        vec![
            skill(),
            calls(&[
                propose(json!([delete(&name("notes"))])),
                propose(json!([delete("/etc/hostname")])),
                propose(json!([{"file": name("notes/Gone.txt"), "delete": true, "text": "x"}])),
                propose(json!([delete(&name("notes/Gone.txt")), {"file": name("notes/Gone.txt"), "text": "x"}])),
                propose(json!([delete(&name("notes/None.txt"))])),
            ]),
            calls(&[propose(json!([
                delete(&name("notes/Gone.txt")),
                {"file": name("notes/Keep.txt"), "edits": [{"old": "old", "new": "new"}]}]))]),
            Reply::text("Done."),
        ],
    );
    assert_eq!(state, RunState::InputRequired, "{results:?}");
    for (at, code) in [
        "does_not_apply",
        "no_root",
        "does_not_apply",
        "bad_arguments",
        "does_not_apply",
    ]
    .iter()
    .enumerate()
    {
        assert!(results[at + 1].contains(code), "{at}: {results:?}");
    }
    let card = decide(&run_id).to_json();
    assert_eq!(card["summary"], "Tidy up (deletes 1 file)");
    assert_eq!(
        (&card["changeSet"]["deletes"], &card["canEdit"]),
        (&json!(1), &json!(false))
    );
    let gone = &card["changeSet"]["files"][1];
    assert_eq!(
        (&gone["deleted"], &gone["removed"], &gone["removedText"]),
        (&json!(true), &json!(2), &json!("one\ntwo\n")),
        "{card}"
    );
    assert!(!site.join("notes/Gone.txt").exists());
    assert_eq!(std::fs::read_to_string(site.join("notes/Keep.txt")).unwrap(), "new\n");

    // changed since the proposal: it stays
    let (late, state, _) = running(
        factory,
        Mode::Manual,
        vec![
            skill(),
            calls(&[propose(json!([delete(&name("notes/Late.txt"))]))]),
            Reply::text("Done."),
        ],
    );
    assert_eq!(state, RunState::InputRequired);
    std::fs::write(site.join("notes/Late.txt"), "changed since\n").unwrap();
    let view = decide(&late);
    let now = moqui_llm::approval::load(&factory.entity().unwrap(), &view.approval_id)
        .unwrap()
        .unwrap();
    assert_eq!(now.status, moqui_llm::approval::ApprovalStatus::Conflict);
    assert!(site.join("notes/Late.txt").exists());

    let (_, state, results) = planning(
        factory,
        vec![
            skill(),
            calls(&[
                propose(json!([{"file": "Passing.md", "text": "# Passing\n"}])),
                propose(json!([delete("Passing.md")])),
                propose(json!([delete(&name("plan/Mine.md"))])),
            ]),
            Reply::text("Done."),
        ],
    );
    assert_eq!(state, RunState::Completed, "{results:?}");
    assert!(
        results[2].starts_with("Deleted: ") && results[3].contains("plan_mode"),
        "{results:?}"
    );
    assert!(!site.join("plan/assist/Passing.md").exists() && site.join("plan/Mine.md").exists());
}

/// A plan's service calls are tried in order in the sim: each says the rows it would change on what the one before it
/// left, a call that fails says why, and nothing is kept. A call that is no service tool runs none of them.
fn tried_steps(factory: &Arc<ExecutionContextFactory>) {
    let update = |id: &str, text: &str| lazy("plan_enum_update", json!({"enumId": id, "description": text}));
    let attempt = |calls: Json| ("present_plan".to_string(), json!({"action": "try", "calls": calls}));
    let (_, state, results) = planning(
        factory,
        vec![
            calls(&[
                attempt(json!([
                    update("PLAN_E1", "First"),
                    update("PLAN_E1", "Second"),
                    update("PLAN_E2", "Third")
                ])),
                attempt(json!([
                    update("PLAN_E1", "First"),
                    lazy("hosting", json!({"action": "status"}))
                ])),
            ]),
            Reply::text("Here is the plan."),
        ],
    );
    assert_eq!(state, RunState::Completed, "{results:?}");
    let tried: Json = serde_json::from_str(&results[0]).unwrap_or_else(|error| panic!("{error}: {results:?}"));
    let step = &tried["tried"][1];
    assert_eq!((&step["ok"], &step["rowCount"]), (&json!(true), &json!(1)), "{tried}");
    let fields = step["rows"][0]["fields"].as_array().unwrap();
    assert!(
        fields
            .iter()
            .any(|field| field["before"] == "First" && field["after"] == "Second"),
        "{tried}"
    );
    assert_eq!(tried["tried"][2]["ok"], false, "{tried}");
    assert!(
        results[1].contains("not_in_sim") && results[1].contains("call 2"),
        "{results:?}"
    );
    assert_eq!(rows(factory, "moqui.basic.Enumeration", "enumId", "PLAN_E1"), ["Old"]);
}

/// The browser of `preview`: it gives pictures, and keeps the request and the proposed text that its page was drawn with.
#[derive(Default)]
struct Looks(std::sync::Mutex<Vec<(moqui_llm::picture::PageRequest, bool)>>);

impl moqui_llm::picture::PagePictures for Looks {
    fn take(
        &self,
        request: &moqui_llm::picture::PageRequest,
    ) -> Result<moqui_llm::picture::PagePicture, moqui_llm::picture::PictureError> {
        let factory = moqui_core::context::ExecutionContext::with_current(|ec| Arc::clone(ec.factory())).unwrap();
        let token = request.path.split_once("moquiPreview=").map(|(_, token)| token);
        let stands = token
            .and_then(|token| moqui_core::screen::overlay::for_token(&factory, token))
            .is_some_and(|overlay| !overlay.is_empty());
        self.0.lock().unwrap().push((request.clone(), stands));
        Ok(moqui_llm::picture::PagePicture {
            bytes: vec![1],
            more: vec![vec![2], vec![3]],
            path: "/apps/tools/Home".to_string(),
            title: "Home".to_string(),
            ..moqui_llm::picture::PagePicture::default()
        })
    }
}

/// Dev Assist looks at a screen in Plan too, since that writes nothing: as saved, and as proposed, whose text stands in
/// place only while the pictures are taken. A model that sees nothing is told so and no page is opened.
fn a_screen_is_looked_at_in_plan(factory: &Arc<ExecutionContextFactory>) {
    let file = "component://my-site/screen/Look.xml";
    let call = |files: Option<&str>| {
        // the fragment is not sent, and takes nothing with it
        let mut parameters = json!({"path": "/apps/tools/Home?a=1#top"});
        if let Some(text) = files {
            parameters["files"] = json!([{"file": file, "text": text}]);
        }
        ("run_tool".to_string(), lazy("preview", parameters))
    };
    let looks = Arc::new(Looks::default());
    moqui_llm::picture::install_page_pictures(looks.clone());
    let (_, _, blind) = planning(factory, vec![calls(&[call(None)]), Reply::text("No.")]);
    assert!(blind[0].contains("reads no images"), "{blind:?}");
    assert!(looks.0.lock().unwrap().is_empty());
    let verdict = |sees| {
        let _authz = moqui_core::context::ExecutionContext::with_current(|ec| ec.disable_authz());
        moqui_llm::registry::store_verdict(
            &factory.entity().unwrap(),
            ENDPOINT,
            "vision",
            sees,
            moqui_llm::registry::VerdictSource::Admin,
            None,
        )
        .unwrap();
    };
    verdict(moqui_llm::registry::Verdict::Yes);
    let screen = "<screen><widgets><label text=\"Look\"/></widgets></screen>";
    let script = |code: &str| format!("<screen><actions><script>{code}</script></actions><widgets/></screen>");
    let saves = script("ec.service.sync().name('org.moqui.dev.ComponentServices.save#ConfFile').call()");
    let asked = [
        call(None),
        call(Some(screen)),
        call(Some("<screen><widgets>")),
        call(Some(&script("const a = ;"))),
        call(Some(&saves)),
    ];
    let (_, _, said) = planning(factory, vec![calls(&asked), Reply::text("I looked.")]);
    moqui_llm::picture::clear_page_pictures();
    verdict(moqui_llm::registry::Verdict::No);
    assert!(
        said[0].contains("3 pictures") && said[0].contains("as saved"),
        "{said:?}"
    );
    assert!(said[0].contains("light, dark, 390 px wide"), "{said:?}");
    assert!(said[1].contains("the proposed screens in place"), "{said:?}");
    for at in [2, 3] {
        assert!(
            said[at].contains("Look.xml"),
            "what does not parse is said: {}",
            said[at]
        );
    }
    assert!(
        said[4].contains("not_in_preview") && said[4].contains("save#ConfFile"),
        "what a page that is drawn may not call is said: {}",
        said[4]
    );
    let seen = looks.0.lock().unwrap();
    let [(saved, none), (proposed, stood)] = seen.as_slice() else {
        panic!("{seen:?}");
    };
    assert_eq!(
        (saved.user_id.as_str(), saved.path.as_str()),
        ("EX_JOHN_DOE", "/apps/tools/Home?a=1")
    );
    let sizes: Vec<(u32, bool)> = saved.looks.iter().map(|look| (look.size.width, look.dark)).collect();
    assert_eq!(sizes, [(1440, false), (1440, true), (390, false)]);
    assert!(!none && *stood, "{seen:?}");
    let context = factory.new_context();
    let _entered = context.enter();
    moqui_core::user::internal_login_user("john.doe").unwrap();
    let (_, token) = proposed.path.split_once("&moquiPreview=").unwrap();
    let after = moqui_core::screen::overlay::for_token(factory, token);
    assert!(
        after.is_none_or(|overlay| overlay.is_empty()),
        "the proposal is gone after"
    );

    // and the server refuses it all the same when such a page calls it by a way that was not seen: no file is written
    let conf = factory
        .components()
        .iter()
        .find(|component| component.name == "my-site")
        .unwrap()
        .location
        .join("MoquiConf.xml");
    let parameters = std::collections::BTreeMap::from([
        ("fileIndex".to_string(), Value::I64(0)),
        ("text".to_string(), Value::string("<moqui-conf/>")),
        ("expectedHash".to_string(), Value::string("x")),
    ]);
    let before = std::fs::read(&conf).ok();
    let guard = moqui_core::entity::fence::enter("a preview of proposed screen text");
    let _authz = context.disable_authz();
    let answered = moqui_core::service::sync("org.moqui.dev.ComponentServices.save#ConfFile", &parameters);
    let said = format!("{answered:?} {}", context.message().errors().join("; "));
    context.message().clear_errors();
    assert!(
        said.contains("read fence:") && said.contains("save#ConfFile"),
        "{said} {:?}",
        guard.violations()
    );
    assert_eq!(std::fs::read(&conf).ok(), before);
}

#[test]
fn an_agent_in_plan_writes_nothing_but_its_plan() {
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

    let reads: Vec<(String, Json)> = table
        .iter()
        .filter_map(|(name, does)| match does {
            Does::Reads(arguments) if arguments.get("parameters").is_some() => {
                Some(("run_tool".into(), arguments.clone()))
            }
            Does::Reads(arguments) => Some(((*name).to_string(), arguments.clone())),
            _ => None,
        })
        .collect();
    let (_, state, results) = planning(&factory, vec![calls(&reads), Reply::text("I looked.")]);
    assert_eq!(
        (state, results.len()),
        (RunState::Completed, reads.len()),
        "{results:?}"
    );
    for ((tool, arguments), result) in reads.iter().zip(&results) {
        assert!(!result.contains("plan_mode"), "{tool} was refused: {result}");
        if arguments["name"]
            .as_str()
            .is_some_and(|name| name.starts_with("document_"))
        {
            assert!(result.contains("unavailable"), "{arguments}: {result}");
        }
    }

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
    assert!(rows(&factory, "moqui.agent.AgentApproval", "agentRunId", &run_id).is_empty());
    assert_eq!(rows(&factory, "moqui.basic.Enumeration", "enumId", "PLAN_E1"), ["Old"]);
    assert!(rows(&factory, "moqui.agent.AgentMemory", "userId", "EX_JOHN_DOE").is_empty());
    let site = gate.runtime.join("components/addon/my-site");
    assert!(!site.join("screen/Plan.xml").exists());

    plan_files(&factory, &site);
    a_plan_is_kept_in_a_file(&factory, &site);
    an_approved_change_makes_no_file_plans_own(&factory, &site);
    a_change_set_deletes_files(&factory, &site);
    tried_steps(&factory);
    a_screen_is_looked_at_in_plan(&factory);
    crate::auto_mode::every_tool_in_auto(&factory, &site);
}
