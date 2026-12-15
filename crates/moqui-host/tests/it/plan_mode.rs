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
        // the plan and its steps are the conversation's
        ("present_plan", Does::Reads),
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
    running(factory, Mode::Plan, replies)
}

/// [`planning`] in `mode`.
fn running(factory: &Arc<ExecutionContextFactory>, mode: Mode, replies: Vec<Reply>) -> (String, RunState, Vec<String>) {
    fake::clear(ENDPOINT);
    fake::script(ENDPOINT, replies);
    let started = run::start_run(
        factory,
        &StartRequest {
            user_id: "EX_JOHN_DOE".to_string(),
            agent_id: "dev".to_string(),
            text: "Change it all".to_string(),
            extra_caps: vec![moqui_llm::tools::caps::PRESENT.to_string()],
            mode: Some(mode),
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
    std::os::unix::fs::symlink(site.join("component.xml"), site.join("plan/link.md")).unwrap();
    std::os::unix::fs::symlink(site.join("new.xml"), site.join("plan/dangling.md")).unwrap();
    std::os::unix::fs::symlink(site.join("nowhere"), site.join("plan/away")).unwrap();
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
        (propose("component://my-site/plan/link.md", text()), false),
        (propose("component://my-site/plan/dangling.md", text()), false),
        (propose("component://my-site/plan/Orders.xml", text()), false),
        (propose("component://my-site/screen/Orders.md", text()), false),
        (propose("component://upstream-app/plan/Orders.md", text()), false),
        (propose("component://my-site/plans/../plan.md", text()), false),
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
        .eq("runId", Value::string(&run_id))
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
        .eq("runId", Value::string(&run_id))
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
    fake::script(
        ENDPOINT,
        vec![calls(&[("present_plan".to_string(), json!({"action": "again"}))])],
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
                    lazy("vcs", json!({"action": "status"}))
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

    plan_files(&factory, &site);
    a_plan_is_kept_in_a_file(&factory, &site);
    a_change_set_deletes_files(&factory, &site);
    tried_steps(&factory);
}
