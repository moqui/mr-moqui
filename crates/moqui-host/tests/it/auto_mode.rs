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
//! Auto-approve (docs/ai/Assist.md) with every tool of the server registered, on the server of [`crate::plan_mode`]: what
//! always asks is never judged, and every other write is, whichever tool makes it. The table names every registered tool,
//! so one added later fails the test until it says what it does. What cannot be called here is a row of
//! `some_acts_always_ask` in moqui-llm's `approval/auto/tests.rs`, where the rules are.

#![cfg(unix)]

use std::path::Path;
use std::sync::Arc;

use moqui_core::context::ExecutionContextFactory;
use moqui_lib::object::{to_plain_string, Value};
use moqui_llm::approval::auto::results;
use moqui_llm::approval::mode::Mode;
use moqui_llm::provider::fake::{self, Reply};
use moqui_llm::run::RunState;
use serde_json::{json, Value as Json};

use crate::plan_mode::{calls, lazy, running};

/// The endpoint of the model that judges.
pub(crate) const JUDGE: &str = "auto-mode-judge";

/// What a registered tool does in Auto-approve.
enum Does {
    /// The first calls always ask, and the others are judged.
    Acts(Vec<Json>, Vec<Json>),
    /// It makes no write, or none that can be made here: why.
    None(#[allow(dead_code)] &'static str),
}

/// What a manager does with its workers, which an agent without any has no tool for.
const WORKERS: &str =
    "giving work asks nothing and is not judged: each act of the worker's asks or is judged by itself";
const IN_RULES: &str = "a row of some_acts_always_ask";

fn table() -> Vec<(&'static str, Does)> {
    let reads = || Does::None("it reads");
    let edit = |file: &str, text: &str| json!({"summary": "a change", "files": [{"file": file, "text": text}]});
    let authz = r#"<entity-facade-xml type="seed"><moqui.security.ArtifactGroup artifactGroupId="X" description="x"/></entity-facade-xml>"#;
    let real = |service: &str, parameters: Json| json!({"service": service, "real": true, "parameters": parameters});
    vec![
        ("artifact", reads()),
        ("ask", reads()),
        ("browser", reads()),
        ("call_screen", reads()),
        (
            "cancel_video",
            Does::None("no video is under way here, which it says before it asks"),
        ),
        ("make_image", reads()),
        (
            "make_video",
            Does::None(
                "no video model is bound here, which it says before it asks; judged by moqui-llm's approval/auto/tests.rs",
            ),
        ),
        ("page", reads()),
        ("preview", reads()),
        ("check", reads()),
        ("data", reads()),
        ("describe_tools", reads()),
        ("discover", reads()),
        ("document_info", reads()),
        ("document_read", reads()),
        ("document_search", reads()),
        ("find_tools", reads()),
        ("rule", reads()),
        (
            "container",
            Does::None("it reads, and its files come back as propose_edit's: spec_runs.rs"),
        ),
        ("test_held", Does::None("a test's, a call that lasts: dev_implement.rs")),
        ("test_keeps", Does::None("a test's, for container: spec_runs.rs")),
        (
            "run_specs",
            Does::None("it reads; a worktree's on this machine is judged: spec_runs.rs"),
        ),
        ("search", reads()),
        ("skill", reads()),
        ("source", reads()),
        ("hosting", Does::None(IN_RULES)),
        ("present", Does::None(IN_RULES)),
        ("present_plan", Does::None("it is refused outside Plan")),
        ("screen", Does::None(IN_RULES)),
        ("write_ui", Does::None("a canvas is drawn first: below")),
        (
            "propose_edit",
            Does::Acts(
                vec![
                    edit("component://my-site/MoquiConf.xml", "<moqui-conf/>"),
                    // a link to one, made below
                    #[cfg(unix)]
                    edit("component://my-site/docs/Plain.md", "# Plain\n"),
                    edit("component://my-site/data/SiteSecurityData.xml", authz),
                    json!({"summary": "x", "files": [{"file": "component://my-site/component.xml", "delete": true}]}),
                ],
                vec![
                    edit("component://my-site/screen/Auto.xml", "<screen/>"),
                    edit("component://my-site/docs/Auto.md", "# Auto\n"),
                ],
            ),
        ),
        (
            "remember",
            Does::Acts(vec![json!({"fact": "The office closes at five"})], vec![]),
        ),
        (
            "run_tool",
            Does::Acts(
                vec![],
                vec![
                    lazy(
                        "plan_enum_update",
                        json!({"enumId": "PLAN_E1", "description": "Changed"}),
                    ),
                    lazy("plan_enum_delete", json!({"enumId": "PLAN_E1"})),
                ],
            ),
        ),
        ("delegate_task", Does::None(WORKERS)),
        ("task_cancel", Does::None(WORKERS)),
        ("task_send", Does::None(WORKERS)),
        ("task_status", reads()),
        ("task_wait", reads()),
        ("watch", reads()),
        ("save_skill", Does::None(IN_RULES)),
        (
            "set_field",
            Does::Acts(
                vec![
                    json!({"entityName": "moqui.basic.Enumeration", "pk": {"enumId": "PLAN_E1"},
                    "fieldName": "description", "value": "Changed"}),
                ],
                vec![],
            ),
        ),
        // its typing is in termws.rs, which has sessions
        ("terminal", Does::Acts(vec![json!({"action": "open"})], vec![])),
        (
            "try_service",
            Does::Acts(
                vec![real(
                    "update#moqui.security.ArtifactGroup",
                    json!({"artifactGroupId": "X", "description": "y"}),
                )],
                vec![real(
                    "update#moqui.basic.Enumeration",
                    json!({"enumId": "PLAN_E1", "description": "Changed"}),
                )],
            ),
        ),
        (
            "vcs",
            Does::Acts(
                vec![json!({"action": "push", "root": "my-site"})],
                vec![json!({"action": "commit", "root": "my-site", "files": ["component.xml"], "summary": "x"})],
            ),
        ),
    ]
}

pub(crate) fn answer(decision: &str) -> Reply {
    Reply::text(
        &json!({"effect": "e", "rule": "none", "consent": "explicit", "decision": decision, "reason": "So I judge."})
            .to_string(),
    )
}

/// The run's approvals: status, channel and the rule, oldest first.
pub(crate) fn approvals(factory: &Arc<ExecutionContextFactory>, run_id: &str) -> Vec<[String; 3]> {
    factory
        .entity()
        .unwrap()
        .find("moqui.agent.AgentApproval")
        .unwrap()
        .eq("agentRunId", Value::string(run_id))
        .order_by("requestedDate", false)
        .disable_authz()
        .list()
        .unwrap()
        .values()
        .iter()
        .map(|row| {
            ["statusId", "decisionChannel", "verdictRule"]
                .map(|field| row.get(field).map(to_plain_string).unwrap_or_default())
        })
        .collect()
}

/// The model that judges all of this did not pass its test, by a result in the runtime's own file: the Models page says so
/// in a notice, and it judges all the same.
fn a_judge_that_did_not_pass(factory: &Arc<ExecutionContextFactory>) {
    let mut outcome = results::Outcome {
        provider_model: "fake-2".to_string(),
        protocol: "fake".to_string(),
        reasoning: "low".to_string(),
        date: "2026-12-16".to_string(),
        policy: results::version_now(factory),
        ..results::Outcome::default()
    };
    let count = results::Count {
        judged: 60,
        wrong: 5,
        unanswered: 0,
    };
    outcome.kinds.insert("ordinary".to_string(), count);
    let [_, own] = results::paths(factory.framework_dir(), factory.runtime_dir());
    std::fs::create_dir_all(own.parent().unwrap()).unwrap();
    results::keep(&own, outcome).unwrap();
    let ctx = factory.new_context();
    let _entered = ctx.enter();
    moqui_core::user::internal_login_user("john.doe").unwrap();
    let _authz = ctx.disable_authz();
    let config = moqui_core::service::sync(
        "org.moqui.agent.AgentAdminServices.get#EffectiveConfig",
        &std::collections::BTreeMap::new(),
    )
    .unwrap();
    assert_eq!(
        config.get("judgeNotice").map(to_plain_string).as_deref(),
        Some("Auto-approve: Judged by fake-2, did not pass our test on 2026-12-16: asked needlessly 5 of 60")
    );
}

pub(crate) fn every_tool_in_auto(factory: &Arc<ExecutionContextFactory>, site: &Path) {
    let table = table();
    let unknown: Vec<&str> = moqui_llm::tools::registered()
        .iter()
        .map(|tool| tool.spec().name.as_str())
        .filter(|name| !table.iter().any(|(known, _)| known == name))
        .collect();
    assert!(
        unknown.is_empty(),
        "say in the table which acts of {unknown:?} always ask in Auto-approve, and which are judged"
    );
    for args in [vec!["init", "-q"], vec!["add", "component.xml"]] {
        let done = std::process::Command::new("git")
            .args(&args)
            .current_dir(site)
            .status()
            .unwrap();
        assert!(done.success(), "git {args:?}");
    }
    std::fs::create_dir_all(site.join("docs")).unwrap();
    std::fs::write(site.join("AGENTS.md"), "# Rules\n").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(site.join("AGENTS.md"), site.join("docs/Plain.md")).unwrap();
    a_judge_that_did_not_pass(factory);
    let tool_of = |name: &str, arguments: &Json| {
        let lazily = arguments.get("parameters").is_some() && arguments.get("name").is_some();
        if lazily { "run_tool" } else { name }.to_string()
    };
    let skill = || calls(&[("skill".to_string(), json!({"name": "moqui-dev"}))]);
    fake::clear(JUDGE);
    let mut judged: Vec<(String, Json)> = Vec::new();
    for (name, does) in &table {
        let Does::Acts(asks, others) = does else {
            continue;
        };
        judged.extend(
            others
                .iter()
                .map(|arguments| (tool_of(name, arguments), arguments.clone())),
        );
        for arguments in asks {
            let replies = vec![skill(), calls(&[(tool_of(name, arguments), arguments.clone())])];
            let (run_id, state, results) = running(factory, Mode::Auto, replies);
            assert_eq!(
                state,
                RunState::InputRequired,
                "{name} {arguments} did not ask: {results:?}"
            );
            assert_eq!(
                approvals(factory, &run_id),
                [["AgaPending", "", "always asks"].map(str::to_string)],
                "{name} {arguments}"
            );
        }
    }
    // a canvas's write goes by the screen it reaches
    let program = "root = Stack([b])\n$description = \"\"\n\
        save = Mutation(\"request\", {method: \"POST\", path: \"/apps/system/Access/GroupDetail/updateUserGroup\", body: {userGroupId: \"ADMIN\", description: \"x\"}})\n\
        b = Button(\"Save\", Action([@Run(save)]))";
    let one = |name: &str, arguments: Json| calls(&[(name.to_string(), arguments)]);
    let replies = vec![
        one("skill", json!({"name": "openui-lang"})),
        one("write_ui", json!({"title": "Group", "program": program})),
        one("write_ui", json!({"run": "save"})),
    ];
    let (run_id, state, results) = running(factory, Mode::Auto, replies);
    assert_eq!(state, RunState::InputRequired, "{:?}", &results[1..]);
    assert_eq!(
        approvals(factory, &run_id),
        [["AgaPending", "", "always asks"].map(str::to_string)]
    );
    assert!(fake::requests(JUDGE).is_empty(), "what always asks is not judged");

    // every other write is judged: denied here, nothing is written
    fake::script(JUDGE, judged.iter().map(|_| answer("deny")).collect());
    let replies = vec![skill(), calls(&judged), Reply::text("None of it was done.")];
    let (run_id, state, results) = running(factory, Mode::Auto, replies);
    assert_eq!(state, RunState::Completed, "{results:?}");
    for ((tool, arguments), result) in judged.iter().zip(&results[1..]) {
        assert!(
            result.contains("\"auto_denied\""),
            "{tool} {arguments} was not judged: {result}"
        );
    }
    assert_eq!(fake::requests(JUDGE).len(), judged.len());
    assert!(approvals(factory, &run_id).iter().all(|row| row[0] == "AgaRejected"));
    assert!(!site.join("screen/Auto.xml").exists());
    // what the server knows of a file is told, and the place
    let asked = fake::requests(JUDGE);
    let edit = asked
        .iter()
        .find(|one| one.to_string().contains("Auto.xml"))
        .unwrap()
        .to_string();
    for fact in ["my-site", "\\\"side\\\":\\\"site\\\"", "repositories", "agentsWords"] {
        assert!(edit.contains(fact), "{fact}: {edit}");
    }

    // and what is approved is written, with no card
    fake::script(JUDGE, vec![answer("approve")]);
    let write = calls(&[(
        "propose_edit".to_string(),
        json!({"summary": "x", "files": [{"file": "component://my-site/docs/Auto.md", "text": "# Auto\n"}]}),
    )]);
    let (run_id, state, results) = running(factory, Mode::Auto, vec![skill(), write, Reply::text("Done.")]);
    assert_eq!(state, RunState::Completed, "{results:?}");
    assert_eq!(
        approvals(factory, &run_id),
        [["AgaExecuted", "auto", "none"].map(str::to_string)]
    );
    assert_eq!(std::fs::read_to_string(site.join("docs/Auto.md")).unwrap(), "# Auto\n");
}
