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

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::{descriptor, session_state, snapshot};
use crate::ws::{Env, Session};

fn request(session: &mut Session, env: &Env<'_>, id: usize, tag: &str, payload: &Value) -> Value {
    let input = json!({"_tag":"Request","id":id,"tag":tag,"payload":payload,"headers":[]});
    let frames = session.on_text(env, &input.to_string());
    assert_eq!(frames.len(), 1);
    let response: Value = serde_json::from_str(&frames[0]).unwrap();
    assert_eq!(response["requestId"], id);
    response
}

fn with_env(work: impl FnOnce(&Env<'_>)) {
    let component = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/agent-code/entity");
    let facade = moqui_core::testing::open_groups_with_components("logging", &[component]);
    let runtime = std::env::temp_dir().join(format!(
        "agent-code-browser-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir_all(&runtime).unwrap();
    work(&Env {
        facade: &facade,
        runtime: Path::new(&runtime),
    });
    let _ = std::fs::remove_dir_all(runtime);
}

fn create(session: &mut Session, env: &Env<'_>) -> Value {
    let params = json!({"type":"thread.create","commandId":"create-1","threadId":"example","title":"Example",
        "modelSelection":{"instanceId":"codex","model":"m"}});
    let result = request(session, env, 9, "orchestration.dispatchCommand", &params);
    assert_eq!(result["exit"]["_tag"], "Success", "{result}");
    result
}

#[test]
fn browser_uses_one_environment_and_owner_scoped_snapshot() {
    with_env(|env| {
        let mut session = Session::browser("one".into(), true);
        let created = create(&mut session, env);
        assert_eq!(create(&mut session, env), created);
        let public = descriptor(env.facade, env.runtime, false).unwrap();
        let auth = session_state(true, true);
        assert_eq!(auth["authenticated"], true);
        assert!(auth.get("sessionId").is_none());
        assert_eq!(session_state(false, false)["authenticated"], false);
        let config = request(&mut session, env, 0, "server.getConfig", &json!({}));
        assert_eq!(
            config["exit"]["value"]["settings"]["defaultRuntimeMode"],
            "approval-required"
        );
        assert_eq!(
            config["exit"]["value"]["environment"]["environmentId"],
            public["environmentId"]
        );
        assert_eq!(public["platform"]["os"], "unknown");
        let config_feed = request(&mut session, env, 1, "subscribeServerConfig", &json!({}));
        assert_eq!(config_feed["values"][0]["config"], config["exit"]["value"]);
        let lifecycle = request(&mut session, env, 2, "subscribeServerLifecycle", &json!({}));
        assert_eq!(lifecycle["values"][1]["type"], "ready");
        let shell = request(
            &mut session,
            env,
            3,
            "orchestration.subscribeShell",
            &json!({"compactShell":true,"requestCompletionMarker":true}),
        );
        let http = snapshot(env.facade, "one").unwrap();
        assert_eq!(shell["values"][0]["snapshot"], http);
        assert_eq!(shell["values"][1]["throughSequence"], http["snapshotSequence"]);
        assert_eq!(http["threads"][0]["title"], "Example");
        let thread = request(
            &mut session,
            env,
            4,
            "orchestration.subscribeThread",
            &json!({"threadId":"example"}),
        );
        assert_eq!(thread["values"][0]["projection"]["thread"]["id"], "example");
        let mut other = Session::browser("other".into(), true);
        let denied = request(
            &mut other,
            env,
            5,
            "orchestration.getThreadProjection",
            &json!({"threadId":"example"}),
        );
        assert_eq!(denied["exit"]["_tag"], "Failure");
        assert_eq!(snapshot(env.facade, "other").unwrap()["threads"], json!([]));
        assert_eq!(
            request(&mut other, env, 6, "unsupported", &json!({}))["exit"]["_tag"],
            "Failure"
        );
    });
}

#[test]
fn browser_coalesces_while_unacknowledged_and_resumes_with_a_fresh_snapshot() {
    with_env(|env| {
        let mut session = Session::browser("one".into(), false);
        let first = request(&mut session, env, 0, "orchestration.subscribeShell", &json!({}));
        assert_eq!(first["values"][0]["snapshot"]["threads"], json!([]));
        create(&mut session, env);
        assert!(session.on_wake(env).is_empty());
        let updates = session.on_text(env, r#"{"_tag":"Ack","requestId":0}"#);
        let update: Value = serde_json::from_str(&updates[0]).unwrap();
        assert_eq!(update["values"][0]["snapshot"]["threads"][0]["id"], "example");
        session.on_text(env, r#"{"_tag":"Interrupt","requestId":0}"#);
        assert_eq!(session.stream_count(), 0);
        let mut reconnect = Session::browser("one".into(), false);
        let fresh = request(
            &mut reconnect,
            env,
            0,
            "orchestration.subscribeShell",
            &json!({"afterSequence":0}),
        );
        assert_eq!(fresh, update);
        assert_eq!(reconnect.on_text(env, r#"{"_tag":"Ping"}"#), vec![r#"{"_tag":"Pong"}"#]);
    });
}

#[test]
fn browser_cannot_read_or_edit_deleted_or_non_code_threads() {
    use moqui_lib::object::Value as Field;
    with_env(|env| {
        let mut session = Session::browser("one".into(), false);
        create(&mut session, env);
        let mut row = env
            .facade
            .find(crate::shell::CONVERSATION)
            .unwrap()
            .eq("conversationId", Field::string("example"))
            .one()
            .unwrap()
            .unwrap();
        for (surface, status) in [("AgsfAssist", "AgcActive"), (crate::shell::SURFACE, "AgcDeleted")] {
            row.set("surfaceEnumId", Field::string(surface));
            row.set("statusId", Field::string(status));
            row.update(env.facade).unwrap();
            let read = request(
                &mut session,
                env,
                0,
                "orchestration.getThreadProjection",
                &json!({"threadId":"example"}),
            );
            assert_eq!(read["exit"]["_tag"], "Failure");
            let write = request(
                &mut session,
                env,
                1,
                "orchestration.dispatchCommand",
                &json!({"type":"thread.metadata.update","threadId":"example","title":"denied","commandId":"edit"}),
            );
            assert_eq!(write["exit"]["_tag"], "Failure");
        }
    });
}

#[test]
fn launch_and_first_message_share_one_receipt_and_roll_back_together() {
    use moqui_lib::object::Value as Field;
    with_env(|env| {
        let mut project = env.facade.make_value(crate::workroot::PROJECT).unwrap();
        project.set("projectId", Field::string("p"));
        project.set("ownerUserId", Field::string("one"));
        project.create(env.facade).unwrap();
        let mut member = env.facade.make_value("moqui.agent.code.AgentProjectMember").unwrap();
        member.set("projectId", Field::string("p"));
        member.set("userId", Field::string("one"));
        member.set("roleEnumId", Field::string("AgpmMember"));
        member.create(env.facade).unwrap();
        let mut session = Session::browser("one".into(), false);
        let mut launch = json!({"commandId":"browser-launch-command-00000000000000000000000000000001","creationSource":"web","projectId":"p",
            "threadId":"t","title":"Test","workspaceStrategy":{"type":"root"},"modelSelection":{"instanceId":"codex","model":"m"},
            "runtimeMode":"approval-required","interactionMode":"default","initialMessage":{"messageId":"wire-message","text":"","attachments":[]}});
        let refused = request(&mut session, env, 1, "orchestration.launchThread", &launch);
        assert_eq!(refused["exit"]["_tag"], "Failure");
        assert_eq!(snapshot(env.facade, "one").unwrap()["threads"], json!([]));
        launch["initialMessage"]["text"] = json!("hello");
        let accepted = request(&mut session, env, 2, "orchestration.launchThread", &launch);
        assert_eq!(accepted["exit"]["_tag"], "Success", "{accepted}");
        let result = &accepted["exit"]["value"];
        assert_eq!(result["projection"]["messages"][0]["id"], "wire-message");
        assert_eq!(result["projection"]["runs"][0]["userMessageId"], "wire-message");
        assert_eq!(result["resumed"], false);
        assert_eq!(
            request(&mut session, env, 2, "orchestration.launchThread", &launch),
            accepted
        );
        launch["initialMessage"]["text"] = json!("changed");
        assert_eq!(
            request(&mut session, env, 3, "orchestration.launchThread", &launch)["exit"]["_tag"],
            "Failure"
        );
        for entity in [
            crate::run::RUN,
            crate::run::MESSAGE,
            "moqui.agent.code.AgentCodeEffect",
            crate::command::COMMAND,
        ] {
            assert_eq!(env.facade.find(entity).unwrap().count().unwrap(), 1, "{entity}");
        }
        assert_eq!(
            super::detail(env, "one", "t", true).unwrap()["items"][0]["item"]["text"],
            "hello"
        );
        assert!(super::detail(env, "other", "t", false).is_err());
    });
}

#[test]
fn provider_failure_updates_the_feed_and_wakes_the_next_queued_turn() {
    with_env(|env| {
        let mut session = Session::browser("one".into(), false);
        create(&mut session, env);
        for (id, mode) in [("draft", "defer_start"), ("queued", "queue_after_active")] {
            let message = json!({"commandId":id,"threadId":"example","type":"message.dispatch","messageId":id,"text":"hello","attachments":[],"dispatchMode":{"type":mode}});
            let reply = request(&mut session, env, 0, "orchestration.dispatchCommand", &message);
            assert_eq!(reply["exit"]["_tag"], "Success");
            if id == "draft" {
                let draft = super::detail(env, "one", "example", false).unwrap();
                let run = &draft["projection"]["runs"][0];
                assert_eq!(run["status"], "preparing");
                let release =
                    json!({"commandId":"release","threadId":"example","type":"prepared-run.release","runId":run["id"]});
                assert_eq!(
                    request(&mut session, env, 1, "orchestration.dispatchCommand", &release)["exit"]["_tag"],
                    "Success"
                );
            }
        }
        let before = super::detail(env, "one", "example", false).unwrap();
        assert_eq!(before["projection"]["runs"][0]["status"], "starting");
        assert_eq!(before["projection"]["runs"][1]["status"], "queued");
        crate::effect::run_due(env.facade, "worker").unwrap();
        let failed = super::detail(env, "one", "example", false).unwrap();
        assert!(failed["snapshotSequence"].as_i64() > before["snapshotSequence"].as_i64());
        assert_eq!(failed["projection"]["runs"][0]["status"], "failed");
        crate::effect::run_due(env.facade, "worker").unwrap();
        let next = super::detail(env, "one", "example", false).unwrap();
        assert_eq!(next["projection"]["runs"][1]["status"], "failed");
        assert_eq!(env.facade.find(crate::run::RUN_EVENT).unwrap().count().unwrap(), 2);
    });
}

#[test]
fn provider_config_only_exposes_checked_driver_and_public_model_fields() {
    use moqui_lib::object::Value as Field;
    with_env(|env| {
        let mut provider = env.facade.make_value(crate::run::PROVIDER).unwrap();
        provider.set("providerInstanceId", Field::string("codex-local"));
        provider.set("driverEnumId", Field::string("AghdCodex"));
        provider.set("lastCheckDate", crate::support::stamp(1_000));
        provider.set("homePath", Field::string("sensitive"));
        provider.set("statusJson",Field::string(json!({"installed":true,"status":"ready","token":"sensitive","models":[{"slug":"checked","key":"sensitive"}]}).to_string()));
        provider.create(env.facade).unwrap();
        let config = super::config(env, "one", true).unwrap();
        assert_eq!(config["providers"][0]["models"][0]["slug"], "checked");
        assert_eq!(config["providers"][0]["auth"]["status"], "unknown");
        assert!(!config.to_string().contains("sensitive"));
    });
}

#[test]
fn live_harness_approval_survives_reconnect_and_writes_one_decision() {
    use moqui_lib::object::Value as Field;
    with_env(|env| {
        let mut session = Session::browser("one".into(), false);
        create(&mut session, env);
        let start = json!({"commandId":"begin","threadId":"example","type":"message.dispatch","messageId":"client-message",
            "text":"inspect","attachments":[],"dispatchMode":{"type":"start_immediately"}});
        assert_eq!(
            request(&mut session, env, 0, "orchestration.dispatchCommand", &start)["exit"]["_tag"],
            "Success"
        );
        let mut run = env
            .facade
            .find(crate::run::RUN)
            .unwrap()
            .eq("conversationId", Field::string("example"))
            .one()
            .unwrap()
            .unwrap();
        run.set("statusId", Field::string(crate::run::INPUT_REQUIRED));
        run.set("harnessThreadId", Field::string("provider-thread"));
        run.update(env.facade).unwrap();
        let mut thread = env.facade.make_value(crate::run::HARNESS_THREAD).unwrap();
        thread.set("harnessThreadId", Field::string("provider-thread"));
        thread.set("conversationId", Field::string("example"));
        thread.set("harnessSessionId", Field::string("session"));
        thread.create(env.facade).unwrap();
        let mut approval = env.facade.make_value(crate::run::APPROVAL).unwrap();
        approval.set("agentApprovalId", Field::string("ask"));
        approval.set("agentRunId", run.get("agentRunId").unwrap().clone());
        approval.set("userId", Field::string("one"));
        approval.set("statusId", Field::string("AgaPending"));
        approval.set("targetName", Field::string("read"));
        approval.set("harnessRequestRef", Field::string("provider-request"));
        approval.set("requestedDate", crate::support::stamp(1000));
        approval.create(env.facade).unwrap();
        let input = json!({"threadId":"example","requestCompletionMarker":true});
        let first = request(&mut session, env, 1, "orchestration.subscribeThread", &input);
        let projection = &first["values"][0]["projection"];
        assert_eq!(projection["runtimeRequests"][0]["responseCapability"]["type"], "live");
        assert_eq!(projection["visibleTurnItems"][1]["item"]["requestId"], "ask");
        assert_eq!(first["values"][1]["kind"], "synchronized");
        let mut reconnect = Session::browser("one".into(), false);
        assert_eq!(
            request(&mut reconnect, env, 1, "orchestration.subscribeThread", &input),
            first
        );
        let accept = json!({"type":"runtime-request.respond","threadId":"example","requestId":"ask","commandId":"decision","decision":"acceptForSession"});
        let result = request(&mut reconnect, env, 2, "orchestration.dispatchCommand", &accept);
        assert_eq!(result["exit"]["_tag"], "Success");
        assert_eq!(
            request(&mut reconnect, env, 2, "orchestration.dispatchCommand", &accept),
            result
        );
        let row = env
            .facade
            .find(crate::run::APPROVAL)
            .unwrap()
            .eq("agentApprovalId", Field::string("ask"))
            .one()
            .unwrap()
            .unwrap();
        assert_eq!(
            crate::support::text_of(&row, "scopeEnumId").as_deref(),
            Some("AgasSession")
        );
        assert_eq!(
            env.facade
                .find("moqui.agent.code.AgentCodeEffect")
                .unwrap()
                .eq("effectType", Field::string(crate::run::effects::RESPOND))
                .count()
                .unwrap(),
            1
        );
    });
}

#[test]
fn stream_only_follows_the_owner_and_rejects_unknown_thread_ids() {
    with_env(|env| {
        let mut session = Session::browser("one".into(), false);
        let mut other = Session::browser("other".into(), false);
        request(&mut session, env, 0, "orchestration.subscribeShell", &json!({}));
        session.on_text(env, r#"{"_tag":"Ack","requestId":0}"#);
        create(&mut other, env);
        assert!(session.on_wake(env).is_empty());
        let denied = request(
            &mut session,
            env,
            1,
            "orchestration.subscribeThread",
            &json!({"threadId":"example"}),
        );
        assert_eq!(
            denied["exit"]["cause"][0]["error"]["_tag"],
            "OrchestrationV2GetThreadProjectionError"
        );
        assert_eq!(session.stream_count(), 1);
    });
}

#[test]
fn a_large_browser_message_preserves_every_byte() {
    with_env(|env| {
        let mut session = Session::browser("one".into(), false);
        create(&mut session, env);
        let body = "  draft turn 🌐東京 \n".repeat(1600);
        let message = json!({"type":"message.dispatch","dispatchMode":{"type":"defer_start"},"commandId":"send","threadId":"example","messageId":"wire","text":body,"attachments":[]});
        assert_eq!(
            request(&mut session, env, 0, "orchestration.dispatchCommand", &message)["exit"]["_tag"],
            "Success"
        );
        let snapshot = request(
            &mut session,
            env,
            1,
            "orchestration.subscribeThread",
            &json!({"threadId":"example"}),
        );
        let projection = &snapshot["values"][0]["projection"];
        assert_eq!(projection["messages"][0]["text"].as_str(), Some(body.as_str()));
        assert_eq!(
            projection["visibleTurnItems"][0]["item"]["text"].as_str(),
            Some(body.as_str())
        );
    });
}

#[test]
fn fresh_install_can_start_in_a_private_project_and_replay_its_creation() {
    with_env(|env| {
        let mut one = Session::browser("one".into(), false);
        let mut two = Session::browser("two".into(), false);
        let first = request(&mut one, env, 1, "projects.ensureScratch", &json!({}));
        let id = &first["exit"]["value"]["projectId"];
        assert!(id.is_string(), "{first}");
        assert_eq!(first, request(&mut one, env, 1, "projects.ensureScratch", &json!({})));
        let other = request(&mut two, env, 2, "projects.ensureScratch", &json!({}));
        assert_ne!(id, &other["exit"]["value"]["projectId"]);
        let create = json!({"type":"thread.create","title":"First run","threadId":"first","projectId":id,
            "commandId":"first-run","modelSelection":{"instanceId":"codex","model":"m"}});
        assert_eq!(
            request(&mut two, env, 3, "orchestration.dispatchCommand", &create)["exit"]["_tag"],
            "Failure"
        );
        assert_eq!(
            request(&mut one, env, 4, "orchestration.dispatchCommand", &create)["exit"]["_tag"],
            "Success"
        );
        let shell = snapshot(env.facade, "one").unwrap();
        assert_eq!(shell["projects"].as_array().unwrap().len(), 1);
        assert_eq!(shell["projects"][0]["id"], *id);
        let named = request(&mut one, env, 5, "projects.createNew", &json!({"name":"../../outside"}));
        let root = Path::new(named["exit"]["value"]["workspaceRoot"].as_str().unwrap());
        assert_eq!(
            root.parent().unwrap(),
            env.runtime.canonicalize().unwrap().join("agent-projects")
        );
        assert!(root.is_dir());
        let register =
            json!({"type":"project.register","projectId":"bad","commandId":"bad","title":"x","workspaceRoot":"/"});
        assert!(crate::command::dispatch(env.facade, "one", &register, false).is_err());
    });
}

#[cfg(unix)]
#[test]
fn managed_project_rejects_a_link_to_another_directory() {
    with_env(|env| {
        std::os::unix::fs::symlink(env.runtime, env.runtime.join("agent-projects")).unwrap();
        let mut session = Session::browser("one".into(), false);
        let rejected = request(&mut session, env, 1, "projects.ensureScratch", &json!({}));
        assert_eq!(rejected["exit"]["_tag"], "Failure");
        assert_eq!(snapshot(env.facade, "one").unwrap()["projects"], json!([]));
    });
}
