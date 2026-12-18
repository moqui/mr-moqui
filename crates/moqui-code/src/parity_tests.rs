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

//! T3 parity, slice A (plans 11-PoC section 5.5): each T3 scenario runs end to end on the replayed provider. Client
//! commands go through `command::dispatch`, effects through `effect::run_due`, the global supervisor runs the real
//! driver, and the mirror writes the rows. The test then reads the thread back as a T3-shaped projection and
//! compares it with what the transcript says.
//!
//! | Projection | From |
//! |---|---|
//! | `runs` | `AgentRun` by `runOrdinal`: T3 status (`completed`, `interrupted`, ...) |
//! | `userTexts` | user message parts (a steer included), in order; every steer input is consumed |
//! | `assistantTexts` | assistant text parts |
//! | `tools` | `AgentToolCall`: name and T3 status (`AgtcUnknownOutcome` is `interrupted`) |
//! | `approvals` | `AgentApproval`: T3 status and decision |
//!
//! Each run's `AgentRunEvent` hash chain must verify. A rolled-back run's messages are not in the projection, as T3
//! drops a reverted turn from the thread.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use moqui_core::entity::EntityFacade;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use crate::command::dispatch;
use crate::driver::replay::{fixture, Protocol, Replay};
use crate::effect;
use crate::host::{HostError, LaunchSpec, Launcher, ProcessHost};
use crate::run::supervisor::{self, Supervisor};
use crate::run::{APPROVAL, INPUT, MESSAGE, PART, PROVIDER, RUN, TOOL_CALL};
use crate::support::text_of;

const USER: &str = "U1";
const WAIT: Duration = Duration::from_secs(20);

/// The replay of each work root: the global supervisor's launcher finds a case's transcript by the launch `cwd`.
static ROUTES: Mutex<BTreeMap<PathBuf, Arc<Replay>>> = Mutex::new(BTreeMap::new());

fn supervisor() -> Arc<Supervisor> {
    static SUPERVISOR: OnceLock<Arc<Supervisor>> = OnceLock::new();
    SUPERVISOR
        .get_or_init(|| {
            let launcher: Launcher = Arc::new(|spec: &LaunchSpec| {
                let replay = ROUTES
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .get(&spec.cwd)
                    .cloned()
                    .ok_or_else(|| HostError::Spawn(format!("no replay for {}", spec.cwd.display())))?;
                (replay.launcher())(spec)
            });
            let logs = std::env::temp_dir().join(format!("moqui-code-parity-{}", std::process::id()));
            let host = ProcessHost::new(logs, 32).with_launcher(launcher);
            let installed = supervisor::install(Supervisor::new(host, Duration::from_secs(5)));
            assert!(
                Arc::ptr_eq(&installed, &supervisor::global()),
                "another test installed the node supervisor first"
            );
            installed
        })
        .clone()
}

fn facade() -> EntityFacade {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/agent-code/entity");
    moqui_core::testing::open_groups_with_components("logging", &[dir])
}

/// One scenario on one provider: its database, thread and replay.
struct Case {
    name: String,
    facade: EntityFacade,
    thread: String,
    replay: Arc<Replay>,
    prompts: std::vec::IntoIter<String>,
    commands: usize,
}

impl Case {
    fn new(scenario: &str, protocol: Protocol) -> Self {
        Self::with_workspace(scenario, protocol, None)
    }

    /// A case whose thread has the `workspaceStrategy` `strategy`; a worktree strategy makes the root a Git
    /// repository with one commit first, and the replay answers in the worktree too.
    fn with_workspace(scenario: &str, protocol: Protocol, strategy: Option<Json>) -> Self {
        let name = format!("{scenario}-{protocol:?}{}", if strategy.is_some() { "-wt" } else { "" }).to_lowercase();
        let replay = Replay::load(&fixture(scenario, protocol)).unwrap();
        let root = std::env::temp_dir().join(format!("moqui-code-parity-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        ROUTES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(root.clone(), Arc::clone(&replay));
        let facade = facade();
        let (instance, driver) = match protocol {
            Protocol::Codex => ("codex", "AghdCodex"),
            Protocol::Claude => ("claudeAgent", "AghdClaude"),
        };
        let mut row = facade.make_value(PROVIDER).unwrap();
        for (field, value) in [
            ("providerInstanceId", instance),
            ("driverEnumId", driver),
            ("binaryPath", "/nonexistent/replayed"),
            ("enabled", "Y"),
        ] {
            row.set(field, Value::string(value));
        }
        row.create(&facade).unwrap();
        let mut project = facade.make_value("moqui.agent.code.AgentProject").unwrap();
        project.set("projectId", Value::string(&name));
        project.set("rootLocation", Value::string(root.to_string_lossy()));
        project.create(&facade).unwrap();
        let mut member = facade.make_value("moqui.agent.code.AgentProjectMember").unwrap();
        member.set("projectId", Value::string(&name));
        member.set("userId", Value::string(USER));
        member.set("roleEnumId", Value::string("AgpmOwner"));
        member.create(&facade).unwrap();
        let prompts = replay.prompts.clone().into_iter();
        let mut case = Self {
            thread: format!("T-{name}"),
            name,
            facade,
            replay,
            prompts,
            commands: 0,
        };
        let project = case.name.clone();
        let mut create = json!({
            "type": "thread.create",
            "title": scenario,
            "projectId": project,
            "modelSelection": {"instanceId": instance, "model": "default"},
        });
        if let Some(strategy) = strategy {
            for args in [
                &["init", "-q"][..],
                &["commit", "-q", "--allow-empty", "-m", "base"][..],
            ] {
                crate::checkpoint::git(&root, None, args).unwrap();
            }
            create["workspaceStrategy"] = strategy;
        }
        case.send(create);
        if let Some(location) = case.work_root().and_then(|row| text_of(&row, "location")) {
            ROUTES
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .insert(PathBuf::from(location), Arc::clone(&case.replay));
        }
        case
    }

    /// The thread's work root row, when it has one.
    fn work_root(&self) -> Option<moqui_core::entity::EntityValue> {
        self.rows(
            "moqui.agent.code.AgentWorkRoot",
            "conversationId",
            &self.thread,
            "workRootId",
        )
        .into_iter()
        .next()
    }

    /// Dispatch one client command and run the effects it made.
    fn send(&mut self, mut command: Json) -> Json {
        self.commands += 1;
        command["commandId"] = json!(format!("{}-{}", self.name, self.commands));
        command["threadId"] = json!(self.thread);
        let receipt = dispatch(&self.facade, USER, &command, false)
            .unwrap_or_else(|err| panic!("{}: {command}: {}: {}", self.name, err.code, err.message));
        supervisor();
        effect::run_due(&self.facade, "parity").unwrap();
        receipt.result
    }

    fn effects(&self) -> usize {
        let rows = self
            .facade
            .find("moqui.agent.code.AgentCodeEffect")
            .unwrap()
            .eq("conversationId", Value::string(&self.thread))
            .disable_authz()
            .list()
            .unwrap();
        rows.len()
    }

    fn message(&mut self, mode: Option<&str>) -> Json {
        let text = self
            .prompts
            .next()
            .unwrap_or_else(|| panic!("{}: no prompt left", self.name));
        let mut command = json!({"type": "message.dispatch", "text": text});
        if let Some(mode) = mode {
            command["dispatchMode"] = json!(mode);
        }
        self.send(command)
    }

    fn rows(&self, entity: &str, field: &str, value: &str, order: &str) -> Vec<moqui_core::entity::EntityValue> {
        let rows = self
            .facade
            .find(entity)
            .unwrap()
            .eq(field, Value::string(value))
            .order_by(order, false)
            .disable_authz()
            .list()
            .unwrap();
        rows.iter().cloned().collect()
    }

    fn runs(&self) -> Vec<moqui_core::entity::EntityValue> {
        self.rows(RUN, "conversationId", &self.thread, "runOrdinal")
    }

    fn statuses(&self) -> Vec<String> {
        self.runs()
            .iter()
            .map(|run| t3_status(text_of(run, "statusId").as_deref()))
            .collect()
    }

    /// Block until `check` holds; woken by each harness event.
    fn until(&self, what: &str, check: impl Fn(&Self) -> bool) {
        assert!(
            supervisor().wait_until(WAIT, || check(self)),
            "{}: {what} did not happen: runs {:?}, replay {:?}",
            self.name,
            self.statuses(),
            self.replay.state()
        );
    }

    fn until_runs(&self, want: &[&str]) {
        self.until(&format!("runs {want:?}"), |case| case.statuses() == want);
    }

    fn until_waiting(&self, label: &str) {
        assert!(
            self.replay.wait_until(WAIT, |state| state
                .waiting
                .as_deref()
                .is_some_and(|w| w.starts_with(label))),
            "{}: the replay never waited for {label}: {:?}",
            self.name,
            self.replay.state()
        );
    }

    fn active_run(&self) -> String {
        let runs = self.runs();
        let run = runs
            .iter()
            .find(|run| crate::run::ACTIVE.contains(&text_of(run, "statusId").unwrap_or_default().as_str()));
        run.and_then(|run| text_of(run, "agentRunId"))
            .unwrap_or_else(|| panic!("{}: no active run", self.name))
    }

    /// The thread as T3 shows it.
    fn projection(&self) -> Json {
        let runs = self.runs();
        let rolled_back: Vec<String> = runs
            .iter()
            .filter(|run| text_of(run, "statusId").as_deref() == Some("AgrRolledBack"))
            .filter_map(|run| text_of(run, "agentRunId"))
            .collect();
        let mut user = Vec::new();
        let mut assistant = Vec::new();
        for message in self.rows(MESSAGE, "conversationId", &self.thread, "messageSeq") {
            if text_of(&message, "agentRunId").is_some_and(|run| rolled_back.contains(&run)) {
                continue;
            }
            let role = text_of(&message, "role").unwrap_or_default();
            let id = text_of(&message, "agentMessageId").unwrap_or_default();
            for part in self.rows(PART, "agentMessageId", &id, "partSeq") {
                if text_of(&part, "partKindEnumId").as_deref() != Some("AgpkText") {
                    continue;
                }
                let text = text_of(&part, "textValue").unwrap_or_default();
                match role.as_str() {
                    "user" => user.push(text),
                    "assistant" => assistant.push(text),
                    _ => {}
                }
            }
        }
        let mut tools = Vec::new();
        let mut approvals = Vec::new();
        for run in &runs {
            let run_id = text_of(run, "agentRunId").unwrap_or_default();
            // a steer is a user message too; its input row only says it was taken
            let open = self.rows(INPUT, "agentRunId", &run_id, "inputId");
            assert!(
                open.iter().all(|input| text_of(input, "consumedDate").is_some()),
                "{}: an input was not taken",
                self.name
            );
            for tool in self.rows(TOOL_CALL, "agentRunId", &run_id, "toolCallId") {
                tools.push(json!({
                    "name": text_of(&tool, "toolName"),
                    "status": tool_status(text_of(&tool, "statusId").as_deref()),
                }));
            }
            for approval in self.rows(APPROVAL, "agentRunId", &run_id, "agentApprovalId") {
                let status = text_of(&approval, "statusId").unwrap_or_default();
                approvals.push(json!({
                    "status": if status == "AgaPending" { "pending" } else { "resolved" },
                    "decision": match status.as_str() {
                        "AgaApproved" => "accept",
                        "AgaRejected" => "decline",
                        _ => "",
                    },
                }));
            }
        }
        json!({
            "runs": self.statuses(),
            "userTexts": user,
            "assistantTexts": assistant,
            "tools": tools,
            "approvals": approvals,
        })
    }

    /// Stop the thread, wait for every replayed runtime to exit, and check the projection.
    fn finish(self, runs: &[&str], tools: &[&str], approvals: &[&str]) {
        let texts = Texts {
            user: self.replay.prompts.clone(),
            replies: self.replay.replies.clone(),
            absent: Vec::new(),
        };
        self.finish_with(runs, tools, approvals, &texts);
    }

    /// [`Self::finish`] with the texts the projection must show and must not show.
    fn finish_with(self, runs: &[&str], tools: &[&str], approvals: &[&str], texts: &Texts) {
        supervisor().stop_thread(&self.thread);
        assert!(
            self.replay
                .wait_until(WAIT, |state| state.exits == self.replay.part_count),
            "{}: the runtime did not exit: {:?}",
            self.name,
            self.replay.state()
        );
        let state = self.replay.state();
        assert!(state.diffs.is_empty(), "{}: {:#?}", self.name, state.diffs);
        for run in self.runs() {
            let run_id = text_of(&run, "agentRunId").unwrap_or_default();
            assert_eq!(
                crate::run::chain::verify(&self.facade, &run_id).unwrap(),
                None,
                "{}: the event chain of {run_id}: {:#?}",
                self.name,
                self.facade
                    .find(crate::run::RUN_EVENT)
                    .unwrap()
                    .eq("agentRunId", Value::string(&run_id))
                    .order_by("eventSeq", false)
                    .disable_authz()
                    .list()
                    .unwrap()
                    .iter()
                    .map(|row| format!(
                        "{} {} {} prev={} hash={} date={:?}",
                        crate::support::int_of(row, "eventSeq").unwrap_or_default(),
                        text_of(row, "eventType").unwrap_or_default(),
                        text_of(row, "payloadJson").unwrap_or_default(),
                        &text_of(row, "prevHash").unwrap_or_default()[..8],
                        &text_of(row, "eventHash").unwrap_or_default()[..8],
                        crate::support::millis_of(row, "eventDate")
                    ))
                    .collect::<Vec<_>>()
            );
        }
        let view = self.projection();
        assert_eq!(view["runs"], json!(runs), "{}: {view:#}", self.name);
        assert_eq!(view["userTexts"], json!(texts.user), "{}: {view:#}", self.name);
        for text in &texts.absent {
            assert!(
                !view["assistantTexts"].as_array().unwrap().contains(&json!(text)),
                "{}: the rolled-back reply {text:?} shows: {view:#}",
                self.name
            );
        }
        for reply in &texts.replies {
            assert!(
                view["assistantTexts"].as_array().unwrap().contains(&json!(reply)),
                "{}: the reply {reply:?} is missing: {view:#}",
                self.name
            );
        }
        let statuses: Vec<Json> = view["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["status"].clone())
            .collect();
        assert_eq!(
            statuses,
            tools.iter().map(|s| json!(s)).collect::<Vec<_>>(),
            "{}: tools {view:#}",
            self.name
        );
        let decisions: Vec<Json> = view["approvals"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["decision"].clone())
            .collect();
        assert_eq!(
            decisions,
            approvals.iter().map(|d| json!(d)).collect::<Vec<_>>(),
            "{}: {view:#}",
            self.name
        );
    }
}

/// The texts a projection must show (`user` in order, each of `replies`) and must not show (`absent`).
struct Texts {
    user: Vec<String>,
    replies: Vec<String>,
    absent: Vec<String>,
}

/// The T3 status of a run state.
fn t3_status(status: Option<&str>) -> String {
    match status {
        Some("AgrCompleted") => "completed",
        Some("AgrInterrupted") => "interrupted",
        Some("AgrFailed") => "failed",
        Some("AgrCanceled") => "cancelled",
        Some("AgrRolledBack") => "rolled_back",
        Some("AgrQueued") => "queued",
        Some("AgrLimited") => "limited",
        Some("AgrPrepared") => "prepared",
        Some(_) => "running",
        None => "",
    }
    .to_string()
}

/// The T3 status of a tool call state: a tool cut off by the turn's end is `interrupted`.
fn tool_status(status: Option<&str>) -> &'static str {
    match status {
        Some("AgtcDone") => "completed",
        Some("AgtcFailed") => "failed",
        Some("AgtcUnknownOutcome") => "interrupted",
        Some("AgtcRunning") => "running",
        _ => "",
    }
}

fn interrupt_label(protocol: Protocol) -> &'static str {
    match protocol {
        Protocol::Codex => "turn/interrupt",
        Protocol::Claude => "query.interrupt",
    }
}

const PROTOCOLS: [Protocol; 2] = [Protocol::Codex, Protocol::Claude];

#[test]
fn simple() {
    for protocol in PROTOCOLS {
        let mut case = Case::new("simple", protocol);
        let first = case.message(None);
        case.until_runs(&["completed"]);
        // the same command again: the same receipt, no second run and no new effect
        let effects = case.effects();
        let mut again = json!({"type": "message.dispatch", "text": case.replay.prompts[0]});
        again["commandId"] = json!(format!("{}-2", case.name));
        again["threadId"] = json!(case.thread);
        let receipt = dispatch(&case.facade, USER, &again, false).unwrap();
        assert_eq!(receipt.result, first, "{}", case.name);
        assert_eq!(case.effects(), effects, "{}", case.name);
        case.finish(&["completed"], &[], &[]);
    }
}

#[test]
fn multi_turn() {
    for protocol in PROTOCOLS {
        let mut case = Case::new("multi_turn", protocol);
        case.message(None);
        case.until_runs(&["completed"]);
        case.message(None);
        case.until_runs(&["completed", "completed"]);
        case.finish(&["completed", "completed"], &[], &[]);
    }
}

#[test]
fn queued_turn() {
    for protocol in PROTOCOLS {
        let mut case = Case::new("queued_turn", protocol);
        case.replay.hold_before(match protocol {
            Protocol::Codex => "turn/completed",
            Protocol::Claude => "result",
        });
        case.message(None);
        assert!(
            case.replay.wait_until(WAIT, |state| state.held.is_some()),
            "{}: no hold",
            case.name
        );
        let queued = case.message(Some("queue_after_active"));
        assert_eq!(queued["dispatchMode"], json!("queue_after_active"), "{queued}");
        assert_eq!(case.statuses(), ["running", "queued"]);
        case.replay.release();
        case.until_runs(&["completed", "completed"]);
        case.finish(&["completed", "completed"], &[], &[]);
    }
}

#[test]
fn message_steering() {
    for protocol in PROTOCOLS {
        let mut case = Case::new("message_steering", protocol);
        case.message(None);
        let steer = case.message(None);
        assert_eq!(steer["dispatchMode"], json!("steer_active"), "{steer}");
        case.until_runs(&["completed"]);
        case.finish(&["completed"], &[], &[]);
    }
}

#[test]
fn turn_interrupt() {
    for protocol in PROTOCOLS {
        let mut case = Case::new("turn_interrupt", protocol);
        case.message(None);
        case.until_waiting(interrupt_label(protocol));
        let run_id = case.active_run();
        case.send(json!({"type": "run.interrupt", "runId": run_id}));
        case.until_runs(&["interrupted"]);
        case.finish(&["interrupted"], &[], &[]);
    }
}

#[test]
fn turn_interrupt_mid_tool() {
    for protocol in PROTOCOLS {
        let mut case = Case::new("turn_interrupt_mid_tool", protocol);
        case.message(None);
        case.until_waiting(interrupt_label(protocol));
        case.until("a running tool", |case| {
            case.projection()["tools"]
                .as_array()
                .is_some_and(|tools| !tools.is_empty())
        });
        let run_id = case.active_run();
        case.send(json!({"type": "run.interrupt", "runId": run_id}));
        case.until_runs(&["interrupted"]);
        case.finish(&["interrupted"], &["interrupted"], &[]);
    }
}

#[test]
fn tool_call_read_only_on_request() {
    for protocol in PROTOCOLS {
        let mut case = Case::new("tool_call_read_only_on_request", protocol);
        case.message(None);
        case.until("a pending approval", |case| {
            case.projection()["approvals"].as_array().is_some_and(|a| !a.is_empty())
        });
        let run_id = case.active_run();
        let approval = case.rows(APPROVAL, "agentRunId", &run_id, "agentApprovalId");
        let approval_id = text_of(&approval[0], "agentApprovalId").unwrap();
        case.send(json!({"type": "runtime-request.respond", "requestId": approval_id, "decision": "allow"}));
        case.until_runs(&["completed"]);
        case.finish(&["completed"], &["completed"], &["accept"]);
    }
}

#[test]
fn thread_rollback() {
    for protocol in PROTOCOLS {
        let mut case = Case::new("thread_rollback", protocol);
        // a Git work root, so the rollback writes the files back too
        let root = std::env::temp_dir().join(format!("moqui-code-parity-{}-{}", case.name, std::process::id()));
        let git = |args: &[&str]| {
            let status = std::process::Command::new("git")
                .current_dir(&root)
                .args(args)
                .output()
                .unwrap()
                .status;
            assert!(status.success(), "git {args:?}");
        };
        git(&["init", "-q"]);
        std::fs::write(root.join("kept.txt"), "before\n").unwrap();
        let texts = |case: &Case| -> Vec<String> {
            let view = case.projection();
            view["assistantTexts"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|text| text.as_str().map(str::to_string))
                .collect()
        };
        case.message(None);
        case.until_runs(&["completed"]);
        let after_one = texts(&case).len();
        std::fs::write(root.join("turn2.txt"), "made in turn 2\n").unwrap();
        case.message(None);
        case.until_runs(&["completed", "completed"]);
        let turn_two: Vec<String> = texts(&case).split_off(after_one);
        assert!(!turn_two.is_empty(), "{}: turn 2 has no reply", case.name);

        // the effect runs in send: the files are back and the native thread lost its last turn
        let result = case.send(json!({"type": "checkpoint.rollback", "turnCount": 1}));
        assert_eq!(
            result["runIds"].as_array().map(Vec::len),
            Some(1),
            "{}: {result}",
            case.name
        );
        assert!(
            !root.join("turn2.txt").exists(),
            "{}: the turn-2 file stayed",
            case.name
        );
        assert_eq!(std::fs::read_to_string(root.join("kept.txt")).unwrap(), "before\n");
        assert_eq!(case.statuses(), ["completed", "rolled_back"], "{}", case.name);

        case.message(None);
        case.until_runs(&["completed", "rolled_back", "completed"]);
        let prompts = &case.replay.prompts;
        let expected = Texts {
            user: vec![prompts[0].clone(), prompts[2].clone()],
            replies: case
                .replay
                .replies
                .iter()
                .filter(|reply| !turn_two.contains(reply))
                .cloned()
                .collect(),
            absent: turn_two,
        };
        // the thread view: the owner reads it, the rolled-back turn is marked, each turn has a checkpoint
        assert_eq!(
            crate::thread::snapshot(&case.facade, "someone-else", &case.thread).unwrap(),
            None
        );
        let view = crate::thread::snapshot(&case.facade, USER, &case.thread)
            .unwrap()
            .unwrap();
        let runs = view["runs"].as_array().unwrap();
        assert_eq!(runs[1]["status"], "rolled_back", "{}: {view:#}", case.name);
        assert!(
            runs.iter().all(|run| run["checkpoint"]["checkpointId"].is_string()),
            "{}: {view:#}",
            case.name
        );
        assert_eq!(
            runs[1]["checkpoint"]["status"], "AgcpRolledBack",
            "{}: {view:#}",
            case.name
        );
        let hidden = view["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["rolledBack"] == true)
            .count();
        assert!(hidden >= 2, "{}: {view:#}", case.name);
        case.finish_with(&["completed", "rolled_back", "completed"], &[], &[], &expected);
    }
}

#[test]
fn worktree_thread() {
    for protocol in PROTOCOLS {
        let mut case = Case::with_workspace("simple", protocol, Some(json!({"type": "worktree", "baseRef": "HEAD"})));
        let work_root = case.work_root().expect("the worktree thread has a work root");
        assert_eq!(text_of(&work_root, "kindEnumId").as_deref(), Some("AgwkWorktree"));
        let branch = text_of(&work_root, "branch").unwrap_or_default();
        assert!(branch.starts_with("agent/"), "{}: {branch}", case.name);
        let location = PathBuf::from(text_of(&work_root, "location").unwrap_or_default());
        assert!(
            !location.exists(),
            "{}: the command must not make the worktree",
            case.name
        );
        case.message(None);
        case.until_runs(&["completed"]);
        assert!(
            crate::checkpoint::is_repo(&location),
            "{}: the first run makes the worktree",
            case.name
        );
        // the checkpoint refs are in the worktree's repository
        let runs = case.runs();
        assert!(
            text_of(&runs[0], "checkpointId").is_some(),
            "{}: the worktree turn has a checkpoint",
            case.name
        );
        let _ = std::fs::remove_dir_all(&location);
    }
}
