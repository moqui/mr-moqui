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

//! The dev agent's workers that write (docs/tools/Dev-AIDE.md, Workers): each `dev-implement` works in a worktree of its own
//! from its manager's last commit, and writes nowhere else; two tasks with the same path are refused; the manager takes each
//! task's commits into its own worktree, with nobody asked in Auto-approve, and sends one that conflicts back; the user is
//! asked once, at the landing in the main tree. A worker's worktree ends with its task: removed with its branch once taken,
//! removed when dropped and clean, kept where it has changes in no commit, and ended with its manager's conversation.

#![cfg(all(unix, feature = "embedded-postgres", feature = "axum", feature = "llm"))]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};

use moqui_core::context::ExecutionContextFactory;
use moqui_lib::object::{to_plain_string, Value};
use moqui_llm::approval::mode::Mode;
use moqui_llm::provider::fake::{self, Reply, Step};
use moqui_llm::run::context::TurnContext;
use moqui_llm::run::{self, StartRequest};
use moqui_llm::tools::{AgentTool, Classification, ToolOutcome, ToolSpec};
use serde_json::{json, Value as Json};

use crate::plan_mode::{calls, ENDPOINT, WAIT};
use crate::spec_runs::{git, Session};

const ASKED: &str = "Do the two pieces";

fn call(name: &str, arguments: Json) -> Reply {
    calls(&[(name.to_string(), arguments)])
}

fn give(title: &str, task: &str, paths: &[&str]) -> (String, Json) {
    (
        "delegate_task".to_string(),
        json!({"agent": "dev-implement", "title": title, "task": task, "paths": paths}),
    )
}

/// One reply that waits for the gate `name`, then makes `calls`.
fn gated(name: &str, calls: &[(&str, Json)]) -> Reply {
    let mut steps = vec![Step::Gate(name.to_string())];
    steps.extend(calls.iter().enumerate().map(|(at, (name, arguments))| Step::Tool {
        id: format!("g{at}"),
        name: (*name).to_string(),
        arguments: arguments.to_string(),
        pieces: 1,
    }));
    steps.push(Step::Finish("tool_calls".to_string()));
    Reply::steps(steps)
}

fn edit(file: &str, text: &str) -> Json {
    json!({"summary": "x", "files": [{"file": format!("my-site:{file}"), "text": text}]})
}

/// A worker's replies: write `file` with `text` in its worktree and commit it, then answer.
fn writes(file: &str, text: &str) -> Vec<Reply> {
    vec![
        call("skill", json!({"name": "moqui-dev"})),
        call("propose_edit", edit(file, text)),
        call(
            "vcs",
            json!({"action": "commit", "root": "my-site", "files": [file], "summary": format!("Write {file}")}),
        ),
        Reply::text("**Done**: written and committed"),
    ]
}

fn until(what: &str, done: impl Fn() -> bool) {
    let ended = std::time::Instant::now() + WAIT;
    while !done() {
        assert!(
            std::time::Instant::now() < ended,
            "{what}: {:?}",
            fake::requests(ENDPOINT).last()
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// Start a run of the session's manager, whose model replies `replies` and whose workers reply as `workers` say.
fn start(
    factory: &Arc<ExecutionContextFactory>,
    session: &Session,
    replies: Vec<Reply>,
    workers: Vec<(&str, Vec<Reply>)>,
) -> String {
    fake::clear(ENDPOINT);
    fake::script(ENDPOINT, replies);
    for (task, replies) in workers {
        fake::script_for(ENDPOINT, task, replies);
    }
    let request = StartRequest {
        user_id: session.user.to_string(),
        agent_id: "dev".to_string(),
        conversation_id: Some(session.conversation.clone()),
        text: ASKED.to_string(),
        mode: Some(Mode::Auto),
        said: Some(json!(true)),
        ..StartRequest::default()
    };
    run::start_run(factory, &request).unwrap().run_id
}

/// Wait for the end of `run_id`, or with `asks` its pause for an approval: its state, and the tool results its model was sent
/// last.
fn ended(factory: &Arc<ExecutionContextFactory>, run_id: &str, asks: bool) -> (run::RunState, Vec<String>) {
    let facade = factory.entity().unwrap();
    let state = || run::load_run(&facade, run_id).unwrap().unwrap().state;
    let pending = || {
        let approvals = facade.find("moqui.agent.AgentApproval").unwrap();
        let approvals = approvals
            .eq("agentRunId", Value::string(run_id))
            .eq("statusId", Value::string("AgaPending"));
        approvals.disable_authz().count().unwrap() > 0
    };
    until("the manager's end", || {
        state().is_terminal() || (asks && pending() && state() == run::RunState::InputRequired)
    });
    let conversation = run::load_run(&facade, run_id).unwrap().unwrap().conversation_id;
    let own = fake::requests(ENDPOINT)
        .into_iter()
        .rev()
        .find(|sent| sent["cache_key"].as_str() == Some(conversation.as_str()));
    let results = own
        .and_then(|sent| sent["messages"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter(|message| message["role"] == "tool")
        .map(|message| message["text"].as_str().unwrap_or_default().to_string())
        .collect();
    (state(), results)
}

/// A task of the conversation, by its title.
struct Given {
    id: String,
    state: String,
    worker: String,
    /// Its worktree's location, branch and first commit.
    tree: Vec<String>,
}

fn tasks(factory: &Arc<ExecutionContextFactory>, conversation: &str) -> Vec<(String, Given)> {
    let facade = factory.entity().unwrap();
    let rows = facade.find("moqui.agent.AgentDelegatedTask").unwrap();
    let rows = rows.eq("parentConversationId", Value::string(conversation));
    let rows = rows.order_by("createdDate", false).disable_authz().list().unwrap();
    rows.iter()
        .map(|row| {
            let text = |field: &str| row.get(field).map(to_plain_string).unwrap_or_default();
            let given = Given {
                id: text("taskId"),
                state: text("statusId"),
                worker: text("childConversationId"),
                tree: text("worktreeText").split(' ').map(str::to_string).collect(),
            };
            (text("title"), given)
        })
        .collect()
}

fn task<'a>(all: &'a [(String, Given)], title: &str) -> &'a Given {
    &all.iter().find(|(own, _)| own == title).unwrap().1
}

fn has_branch(site: &Path, branch: &str) -> bool {
    std::process::Command::new("git")
        .args(["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")])
        .current_dir(site)
        .output()
        .unwrap()
        .status
        .success()
}

/// Where the call of [`HeldTool`] is.
#[derive(PartialEq)]
enum Held {
    NotCalled,
    AtWork,
    LetGo,
}

static HELD: Mutex<Held> = Mutex::new(Held::NotCalled);
static LET_GO: Condvar = Condvar::new();

/// A call that lasts until the test lets it go, whatever is canceled meanwhile, as a long run of specs does.
struct HeldTool(ToolSpec);

impl Default for HeldTool {
    fn default() -> Self {
        let parameters = json!({"type": "object", "properties": {}});
        let mut spec = ToolSpec::new(
            "test_held",
            "Lasts until the test lets it go.",
            parameters,
            Classification::Read,
        );
        // only for an agent with a rule that names it
        spec.lazy = true;
        Self(spec)
    }
}

impl AgentTool for HeldTool {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn call(&self, _ctx: &mut TurnContext<'_>, _args: Json) -> ToolOutcome {
        let mut held = HELD.lock().unwrap();
        *held = Held::AtWork;
        let (_held, late) = LET_GO
            .wait_timeout_while(held, WAIT, |held| *held != Held::LetGo)
            .unwrap();
        assert!(!late.timed_out(), "the test did not let the call go");
        ToolOutcome::text("Let go.")
    }
}

moqui_llm::submit_tool!(HeldTool);

/// The approvals of the runs of `conversation` and of their workers that a person was asked for.
fn asked(factory: &Arc<ExecutionContextFactory>, conversation: &str) -> Vec<String> {
    let facade = factory.entity().unwrap();
    let runs = facade.find("moqui.agent.AgentRun").unwrap();
    let runs = runs
        .eq("conversationId", Value::string(conversation))
        .disable_authz()
        .list()
        .unwrap();
    let mut ids: Vec<Value> = runs.iter().filter_map(|run| run.get("agentRunId").cloned()).collect();
    let children = facade.find("moqui.agent.AgentRun").unwrap();
    let children = children.condition(moqui_core::entity::Condition::is_in("parentRunId", ids.clone()));
    ids.extend(
        children
            .disable_authz()
            .list()
            .unwrap()
            .iter()
            .filter_map(|run| run.get("agentRunId").cloned()),
    );
    let approvals = facade.find("moqui.agent.AgentApproval").unwrap();
    let approvals = approvals.condition(moqui_core::entity::Condition::is_in("agentRunId", ids));
    approvals
        .disable_authz()
        .list()
        .unwrap()
        .iter()
        .filter(|row| {
            // what a model judged for Auto-approve counts too: a write in a worktree is judged by none
            let channel = row.get("decisionChannel").map(to_plain_string).unwrap_or_default();
            let judged = row
                .get("verdictModelId")
                .is_some_and(|model| !moqui_lib::object::is_empty(model));
            !["policy", "mode", "grant", "auto"].contains(&channel.as_str()) || judged
        })
        .map(|row| {
            let text = |field: &str| row.get(field).map(to_plain_string).unwrap_or_default();
            match text("decisionChannel").as_str() {
                "auto" => format!("{} (judged)", text("targetName")),
                _ => text("targetName"),
            }
        })
        .collect()
}

/// Two implementers at work at once, each in a worktree of its own from the manager's commit; a third task on a path of one of
/// them is refused; a worker's push and landing are refused. The manager reads one's change and takes both into its worktree with
/// nobody asked, each worker's worktree and branch going then; the landing asks the user once, and its card has what each worker
/// did and ran.
#[test]
fn two_implementers_work_apart_and_land_once() {
    if !crate::common::own_process() {
        return;
    }
    let gate = crate::plan_mode::gate();
    let factory = gate.server.factory();
    let site = &gate.runtime.join("components/addon/my-site");
    let context = factory.new_context();
    let _entered = context.enter();
    let session = Session::of(factory, site, "EX_JOHN_DOE", "john.doe");
    // a worker's work is committed with the repository's identity, which the machine may have none of
    git(site, &["config", "user.name", "T"]);
    git(site, &["config", "user.email", "t@example.com"]);
    // the manager has a worktree of another repository too, which a worker reads and never writes
    let upstream = gate.runtime.join("components/addon/upstream-app");
    git(&upstream, &["init", "-q"]);
    git(&upstream, &["add", "."]);
    git(&upstream, &["commit", "-q", "-m", "Start"]);
    let other_tree = {
        let own = factory.new_context();
        let _entered = own.enter();
        moqui_core::user::internal_login_user("john.doe").unwrap();
        let parameters = [
            ("rootId", "upstream-app"),
            ("conversationId", session.conversation.as_str()),
            ("newBranch", "true"),
        ]
        .map(|(name, value)| (name.to_string(), Value::string(value)));
        let made = moqui_core::service::sync(
            "org.moqui.devaide.WorktreeServices.create#Worktree",
            &parameters.into_iter().collect(),
        )
        .unwrap();
        PathBuf::from(made.get("location").map(to_plain_string).unwrap())
    };
    let field = "Add the field to the entity";
    let column = "Add the column to the list";
    let mut first = writes("entity/Thing.xml", "<entities/>\n");
    let out = [
        ("vcs", json!({"action": "push", "root": "my-site"})),
        ("vcs", json!({"action": "land"})),
    ];
    first.insert(0, gated("first", &out));
    // and a file of the manager's other worktree, and of a root with none, where it may not write
    let outside = |file: &str| json!({"summary": "x", "files": [{"file": file, "text": "<out/>\n"}]});
    first[2] = calls(&[
        ("propose_edit".to_string(), edit("entity/Thing.xml", "<entities/>\n")),
        ("propose_edit".to_string(), outside("component://upstream-app/Out.xml")),
        ("propose_edit".to_string(), outside("component://bare-app/Out.xml")),
    ]);
    let mut second = writes("screen/List.xml", "<screen/>\n");
    second[0] = gated("second", &[("skill", json!({"name": "moqui-dev"}))]);
    let replies = vec![
        calls(&[
            give("Field", field, &["component://my-site/entity"]),
            give("Clash", "Change the entity too", &["my-site:entity/Thing.xml"]),
            give("Column", column, &["component://my-site/screen/"]),
        ]),
        call("task_wait", json!({"until": "all"})),
        Reply::text("Both are done."),
    ];
    let run_id = start(factory, &session, replies, vec![(field, first), (column, second)]);
    until("both at work", || {
        let all = tasks(factory, &session.conversation);
        all.len() == 2 && all.iter().all(|(_, task)| task.tree.len() == 3)
    });
    let all = tasks(factory, &session.conversation);
    for (title, given) in &all {
        // the manager's branch, and a worktree of the worker's own that is there while the other is
        assert_eq!(
            given.tree[1],
            format!("agent/{}-{}", session.conversation, given.id),
            "{title}"
        );
        assert!(Path::new(&given.tree[0]).join("test/Site.spec.js").exists(), "{title}");
    }
    fake::open_gate("first");
    fake::open_gate("second");
    let (state, results) = ended(factory, &run_id, false);
    assert_eq!(state, run::RunState::Completed, "{results:?}");
    assert!(
        results.iter().any(|result| result.contains("paths_taken")),
        "{results:?}"
    );
    // the manager is told how it takes the work, and nothing of the catalog: its rules pin vcs
    let started = results.iter().find(|result| result.contains(": Field.")).unwrap();
    assert!(
        started.contains("action diff then take") && !started.contains("run_tool"),
        "{started}"
    );
    let all = tasks(factory, &session.conversation);
    let (one, other) = (task(&all, "Field"), task(&all, "Column"));
    let worker_sent: Vec<Json> = fake::requests(ENDPOINT)
        .into_iter()
        .filter(|sent| sent["cache_key"].as_str() == Some(one.worker.as_str()))
        .collect();
    let refused = worker_sent.last().unwrap().to_string();
    assert_eq!(
        refused.matches("That is for the agent that gave you this task").count(),
        2,
        "{refused}"
    );
    // it was told the roots it names files by, which are its own worktree's where it has one
    let first: Json = serde_json::from_str(&refused).unwrap();
    let first = first["messages"][0]["text"].as_str().unwrap().to_string();
    assert!(
        first.starts_with(field)
            && first.contains("Where you read: the Workspace's roots")
            && first.contains("my-site"),
        "{first}"
    );
    assert_eq!(refused.matches("is not a worktree of yours").count(), 1, "{refused}");
    assert_eq!(
        refused.matches("you read it, and change nothing there").count(),
        1,
        "{refused}"
    );
    for place in [
        upstream.join("Out.xml"),
        other_tree.join("Out.xml"),
        gate.runtime.join("components/addon/bare-app/Out.xml"),
    ] {
        assert!(!place.exists(), "{}", place.display());
    }
    let in_tree = |given: &Given, file: &str| PathBuf::from(&given.tree[0]).join(file);
    assert!(in_tree(one, "entity/Thing.xml").exists() && !in_tree(one, "screen/List.xml").exists());
    assert!(in_tree(other, "screen/List.xml").exists() && !in_tree(other, "entity/Thing.xml").exists());
    for file in ["entity/Thing.xml", "screen/List.xml"] {
        assert!(
            !site.join(file).exists() && !session.worktree.join(file).exists(),
            "{file}"
        );
    }

    // the manager reads one change and takes both, asking nobody; a task on a path of one that ended and is not taken yet is
    // refused, by another name of it too
    let again = give(
        "Again",
        "Change the entity again",
        &["component://my-site/entity/Thing.xml"],
    );
    let replies = vec![
        calls(&[again]),
        call("vcs", json!({"action": "diff", "task": one.id})),
        calls(&[
            ("vcs".to_string(), json!({"action": "take", "task": one.id})),
            ("vcs".to_string(), json!({"action": "take", "task": other.id})),
        ]),
        Reply::text("Taken."),
    ];
    let run_id = start(factory, &session, replies, Vec::new());
    let (state, results) = ended(factory, &run_id, false);
    assert_eq!(state, run::RunState::Completed, "{results:?}");
    let diff = results
        .iter()
        .find(|result| result.contains("<untrusted from=\"change\">"))
        .unwrap();
    assert!(diff.contains("+<entities/>") && !diff.contains("<screen/>"), "{diff}");
    assert!(
        results
            .iter()
            .any(|result| result.contains("paths_taken") && result.contains("(Field)")),
        "{results:?}"
    );
    for given in [one, other] {
        assert!(!Path::new(&given.tree[0]).exists(), "{results:?}");
        assert!(!has_branch(site, &given.tree[1]), "{}", given.tree[1]);
    }
    for file in ["entity/Thing.xml", "screen/List.xml"] {
        assert!(
            session.worktree.join(file).exists() && !site.join(file).exists(),
            "{file}"
        );
    }
    let judged = asked(factory, &session.conversation);
    assert!(judged.is_empty(), "{judged:?}");

    // the landing asks once, with what each worker did
    let run_id = start(
        factory,
        &session,
        vec![
            call("vcs", json!({"action": "land", "summary": "Both pieces"})),
            Reply::text("Landed."),
        ],
        Vec::new(),
    );
    let (state, _) = ended(factory, &run_id, true);
    assert_eq!(state, run::RunState::InputRequired);
    let card = factory.entity().unwrap().find("moqui.agent.AgentApproval").unwrap();
    let card = card
        .eq("agentRunId", Value::string(&run_id))
        .disable_authz()
        .one()
        .unwrap()
        .unwrap();
    let card = card.get("snapshotJson").map(to_plain_string).unwrap_or_default();
    for task in [one, other] {
        let said = format!("Task {} of the worker dev-implement, taken into the worktree", task.id);
        assert!(
            card.contains(&said) && card.contains("Its worker ran no specs"),
            "{card}"
        );
    }
    session.approve(factory, &run_id);
    for file in ["entity/Thing.xml", "screen/List.xml"] {
        assert!(site.join(file).exists(), "{file}");
    }
    assert_eq!(asked(factory, &session.conversation), ["landing in my-site"]);
}

/// A task whose work conflicts with the manager's worktree is sent back, and its worker merges the manager's head; a worker that
/// fails leaves its worktree, which a drop keeps for the changes it has in no commit; a canceled one's clean worktree goes when
/// its manager's conversation ends, whose sweep of its own never ends a worker's.
#[test]
fn a_conflict_goes_back_and_a_task_ends_its_worktree() {
    if !crate::common::own_process() {
        return;
    }
    let gate = crate::plan_mode::gate();
    let factory = gate.server.factory();
    let site = &gate.runtime.join("components/addon/my-site");
    let context = factory.new_context();
    let _entered = context.enter();
    let session = Session::of(factory, site, "EX_JOHN_DOE", "john.doe");
    for (key, value) in [
        ("user.name", "T"),
        ("user.email", "t@example.com"),
        ("commit.gpgsign", "false"),
    ] {
        git(site, &["config", key, value]);
    }
    // one that keeps to local models, under a manager that does not, gets no task: it would write nothing
    let local = |flag: &str| {
        let _authz = context.disable_authz();
        let facade = factory.entity().unwrap();
        let mut row = facade.make_value("moqui.agent.AgentDefinition").unwrap();
        row.set("agentId", Value::string("dev-implement"));
        row.set("localOnly", Value::string(flag));
        row.update(&facade).unwrap();
    };
    local("Y");
    let replies = vec![
        calls(&[give("Walled", "Change it here", &["my-site:test"])]),
        Reply::text("No."),
    ];
    let run_id = start(factory, &session, replies, Vec::new());
    let (_, results) = ended(factory, &run_id, false);
    assert!(
        results.last().is_some_and(|said| said.contains("local_worker")),
        "{results:?}"
    );
    assert!(tasks(factory, &session.conversation).is_empty());
    local("N");
    let (change, crash, wait) = ("Change the spec", "Write the notes", "Wait for me");
    let merged = "spec({})\n// the manager's\n// the worker's\n";
    let mut changes = writes("test/Site.spec.js", "spec({})\n// the worker's\n");
    changes.extend([
        call("vcs", json!({"action": "merge_main", "root": "my-site"})),
        call(
            "propose_edit",
            json!({"summary": "x", "files": [{"file": "my-site:test/Site.spec.js", "text": merged}]}),
        ),
        call(
            "vcs",
            json!({"action": "commit", "root": "my-site", "files": ["test/Site.spec.js"], "summary": "Merge"}),
        ),
        Reply::text("**Done**: merged"),
    ]);
    let mut crashes = writes("notes/Notes.md", "half\n");
    crashes.truncate(2);
    crashes.push(Reply::status(400, r#"{"error": {"message": "no"}}"#));
    let waits = vec![call("test_held", json!({})), Reply::text("Nothing.")];
    {
        let _authz = context.disable_authz();
        let facade = factory.entity().unwrap();
        let mut rule = facade.make_value("moqui.agent.AgentToolPolicy").unwrap();
        for (field, value) in [
            ("agentToolPolicyId", "TEST_HELD"),
            ("agentId", "dev-implement"),
            ("toolPattern", "test_held"),
            ("classificationEnumId", "AgclRead"),
        ] {
            rule.set(field, Value::string(value));
        }
        rule.set("sequenceNum", Value::I64(1));
        rule.create(&facade).unwrap();
    }
    let look = Reply::steps(vec![
        Step::Gate("manager".to_string()),
        Step::Tool {
            id: "look".to_string(),
            name: "task_status".to_string(),
            arguments: "{}".to_string(),
            pieces: 1,
        },
        Step::Finish("tool_calls".to_string()),
    ]);
    let replies = vec![
        calls(&[
            give("Change", change, &["my-site:test"]),
            give("Crash", crash, &["my-site:notes"]),
            give("Wait", wait, &["my-site:docs"]),
        ]),
        look,
    ];
    let run_id = start(
        factory,
        &session,
        replies,
        vec![(change, changes), (crash, crashes), (wait, waits)],
    );
    let state_of = |title: &str| task(&tasks(factory, &session.conversation), title).state.clone();
    until("two ended and the third in its call", || {
        let all = tasks(factory, &session.conversation);
        all.len() == 3
            && all.iter().all(|(_, given)| given.tree.len() == 3)
            && state_of("Change") == "AgdtCompleted"
            && state_of("Crash") == "AgdtFailed"
            && *HELD.lock().unwrap() == Held::AtWork
    });
    let all = tasks(factory, &session.conversation);
    let (one, failed, waiting) = (task(&all, "Change"), task(&all, "Crash"), task(&all, "Wait"));
    let sent: Vec<String> = fake::requests(ENDPOINT)
        .iter()
        .map(Json::to_string)
        .filter(|sent| sent.contains(crash))
        .collect();
    assert!(
        Path::new(&failed.tree[0]).join("notes/Notes.md").exists(),
        "a crash leaves its worktree: {sent:?}"
    );
    // the manager's own commit meanwhile, on the same line
    std::fs::write(
        session.worktree.join("test/Site.spec.js"),
        "spec({})\n// the manager's\n",
    )
    .unwrap();
    git(&session.worktree, &["commit", "-q", "-a", "-m", "Mine"]);
    fake::script(
        ENDPOINT,
        vec![
            call("task_cancel", json!({"task": waiting.id})),
            // its run is still in a call in that tree, which a cancel does not end
            call("vcs", json!({"action": "drop", "task": waiting.id})),
            call("vcs", json!({"action": "take", "task": one.id})),
            call(
                "task_send",
                json!({"task": one.id, "message": "Merge my head and commit."}),
            ),
            call("task_wait", json!({"task": one.id})),
            call("vcs", json!({"action": "take", "task": one.id})),
            call("vcs", json!({"action": "drop", "task": failed.id})),
            Reply::text("Done."),
        ],
    );
    fake::open_gate("manager");
    let (state, results) = ended(factory, &run_id, false);
    *HELD.lock().unwrap() = Held::LetGo;
    LET_GO.notify_all();
    assert_eq!(state, run::RunState::Completed, "{results:?}");
    let at = |part: &str| results.iter().position(|result| result.contains(part));
    assert!(
        results
            .iter()
            .any(|result| result.contains("at_work") && result.contains(&waiting.id)),
        "{results:?}"
    );
    let conflict = at("\"conflict\"").unwrap_or_else(|| panic!("{results:?}"));
    assert!(results[conflict].contains("task_send"), "{}", results[conflict]);
    assert!(at("\"taken\"").is_some_and(|taken| taken > conflict), "{results:?}");
    assert_eq!(
        std::fs::read_to_string(session.worktree.join("test/Site.spec.js")).unwrap(),
        merged
    );
    assert_eq!(
        std::fs::read_to_string(site.join("test/Site.spec.js")).unwrap(),
        "spec({})\n"
    );
    assert!(!Path::new(&one.tree[0]).exists() && !has_branch(site, &one.tree[1]));
    let dropped = &results[at("\"dropped\"").unwrap()];
    assert!(
        dropped.contains("is kept at") && Path::new(&failed.tree[0]).exists(),
        "{dropped}"
    );
    assert!(
        Path::new(&waiting.tree[0]).exists(),
        "a canceled task's worktree stays until it is dropped"
    );

    // a run at work keeps its worktree, so the canceled one's is waited for
    until("the canceled worker's end", || {
        let facade = factory.entity().unwrap();
        let runs = facade.find("moqui.agent.AgentRun").unwrap();
        let runs = runs
            .eq("conversationId", Value::string(&waiting.worker))
            .disable_authz();
        let runs = runs.list().unwrap();
        let ended = runs.iter().all(|row| {
            let run_id = row.get("agentRunId").map(to_plain_string).unwrap_or_default();
            run::load_run(&facade, &run_id).unwrap().unwrap().state.is_terminal()
        });
        ended
    });

    // the sweep never ends a worker's; its manager's end does
    let services = |name: &str, conversation: &str| {
        let own = factory.new_context();
        let _entered = own.enter();
        moqui_core::user::internal_login_user("john.doe").unwrap();
        let parameters = [("conversationId".to_string(), Value::string(conversation))]
            .into_iter()
            .collect();
        moqui_core::service::sync(&format!("org.moqui.devaide.WorktreeServices.{name}"), &parameters).unwrap();
    };
    services("sweep#ConversationWorktrees", "");
    assert!(Path::new(&waiting.tree[0]).exists());
    {
        let _authz = context.disable_authz();
        let facade = factory.entity().unwrap();
        let conversation = facade.find("moqui.agent.AgentConversation").unwrap();
        let conversation = conversation.eq("conversationId", Value::string(&session.conversation));
        conversation
            .update_all([("statusId".to_string(), Value::string("AgcArchived"))])
            .unwrap();
    }
    services("end#ConversationWorktrees", &session.conversation);
    assert!(
        !Path::new(&waiting.tree[0]).exists(),
        "a clean one goes with its manager's conversation"
    );
    assert!(has_branch(site, &waiting.tree[1]), "its branch stays");
    assert!(
        Path::new(&failed.tree[0]).exists(),
        "one with changes in no commit stays"
    );
    // by this call or by the rule that the archive set off after its commit, whichever came first
    until("its user is told", || {
        let row = factory.entity().unwrap().find("moqui.dev.DevAideRoot").unwrap();
        let row = row
            .eq("location", Value::string(&failed.tree[0]))
            .disable_authz()
            .one()
            .unwrap()
            .unwrap();
        row.get("worktreeEndedDate")
            .is_some_and(|date| !moqui_lib::object::is_empty(date))
    });
}

/// A file of the repository at `path` in `dir` that git may run, committed there.
fn hook(dir: &Path, path: &str, marker: &Path) {
    let file = dir.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, format!("#!/bin/sh\ntouch '{}'\n", marker.display())).unwrap();
    std::fs::set_permissions(&file, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    git(dir, &["add", path]);
    git(dir, &["commit", "-q", "-m", "A hook"]);
}

/// What git would run on this machine is never run for a worker's tree without asking: a worktree for a task is not made of a
/// tree whose hook would run as it is filled, and a take that brings a hook the settings point at asks, judged in Auto-approve.
#[test]
fn a_hook_is_never_run_unasked_for_a_worker() {
    if !crate::common::own_process() {
        return;
    }
    let gate = crate::plan_mode::gate();
    let factory = gate.server.factory();
    let site = &gate.runtime.join("components/addon/my-site");
    let context = factory.new_context();
    let _entered = context.enter();
    let session = Session::of(factory, site, "EX_JOHN_DOE", "john.doe");
    // a worker's work is committed with the repository's identity, which the machine may have none of
    git(site, &["config", "user.name", "T"]);
    git(site, &["config", "user.email", "t@example.com"]);
    git(site, &["config", "core.hooksPath", ".githooks"]);
    let marker = gate.runtime.join("hook-ran");

    // the main tree has a hook that git runs as it fills a worktree there, as the worker's would be made
    hook(site, ".githooks/post-checkout", &marker);
    let replies = vec![calls(&[give("Hooked", "Write it", &["my-site:a"])]), Reply::text("No.")];
    let run_id = start(factory, &session, replies, Vec::new());
    let (_, results) = ended(factory, &run_id, false);
    assert!(
        results
            .last()
            .is_some_and(|said| said.contains("runs_here") && said.contains("post-checkout")),
        "{results:?}"
    );
    assert!(tasks(factory, &session.conversation).is_empty() && !marker.exists());
    git(site, &["rm", "-q", ".githooks/post-checkout"]);
    git(site, &["commit", "-q", "-m", "No hook"]);

    // one in the manager's tree alone git does not run there, and is no reason to refuse
    hook(&session.worktree, ".githooks/post-checkout", &marker);
    let task_text = "Look at f";
    let replies = vec![
        calls(&[give("Free", task_text, &["my-site:f"])]),
        call("task_wait", json!({})),
        Reply::text("Done."),
    ];
    let run_id = start(
        factory,
        &session,
        replies,
        vec![(task_text, vec![Reply::text("Nothing to do.")])],
    );
    let (state, results) = ended(factory, &run_id, false);
    assert_eq!(state, run::RunState::Completed, "{results:?}");
    assert!(
        results
            .iter()
            .any(|said| said.contains("in a worktree of its own") && said.contains(": Free.")),
        "{results:?}"
    );
    assert_eq!(tasks(factory, &session.conversation).len(), 1);
    assert!(!marker.exists());
    git(&session.worktree, &["rm", "-q", ".githooks/post-checkout"]);
    git(&session.worktree, &["commit", "-q", "-m", "No hook"]);

    // the worker's commits bring one that the merge runs
    let task_text = "Write the w file";
    let replies = vec![
        calls(&[give("W", task_text, &["my-site:w"])]),
        call("task_wait", json!({})),
        Reply::text("Done."),
    ];
    let run_id = start(factory, &session, replies, vec![(task_text, writes("w/a.txt", "a\n"))]);
    assert_eq!(ended(factory, &run_id, false).0, run::RunState::Completed);
    let all = tasks(factory, &session.conversation);
    let worker = task(&all, "W");
    hook(Path::new(&worker.tree[0]), ".githooks/post-merge", &marker);
    fake::script(crate::auto_mode::JUDGE, vec![crate::auto_mode::answer("ask")]);
    let take = call("vcs", json!({"action": "take", "task": worker.id}));
    let run_id = start(factory, &session, vec![take, Reply::text("Taken.")], Vec::new());
    let (state, _) = ended(factory, &run_id, true);
    assert_eq!(state, run::RunState::InputRequired);
    assert!(fake::requests(crate::auto_mode::JUDGE)
        .last()
        .unwrap()
        .to_string()
        .contains("post-merge"));
    assert!(!marker.exists() && !session.worktree.join("w/a.txt").exists());
    session.decide(factory, &run_id, "reject");

    // a take in Auto-approve is nobody's word, so the owner's key does not sign it
    let signer = gate.runtime.join("sign.sh");
    let signed = gate.runtime.join("signed");
    std::fs::write(&signer, format!("#!/bin/sh\ntouch '{}'\nexit 1\n", signed.display())).unwrap();
    std::fs::set_permissions(&signer, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    git(site, &["config", "commit.gpgsign", "true"]);
    git(site, &["config", "gpg.format", "openpgp"]);
    git(site, &["config", "gpg.program", &signer.display().to_string()]);
    let task_text = "Write the v file";
    let replies = vec![
        calls(&[give("V", task_text, &["my-site:v"])]),
        call("task_wait", json!({})),
        call("vcs", json!({"action": "take", "task": "V"})),
        Reply::text("Done."),
    ];
    let run_id = start(factory, &session, replies, vec![(task_text, writes("v/b.txt", "b\n"))]);
    let (state, results) = ended(factory, &run_id, false);
    assert_eq!(state, run::RunState::Completed, "{results:?}");
    assert!(session.worktree.join("v/b.txt").exists(), "{results:?}");
    assert!(!signed.exists());

    // a task in a repository the manager has no worktree of makes it one, and says so
    let bare = gate.runtime.join("components/addon/bare-app");
    git(&bare, &["init", "-q"]);
    git(&bare, &["add", "."]);
    git(&bare, &["commit", "-q", "-m", "Start"]);
    let task_text = "Look at the bare app";
    let replies = vec![
        calls(&[give("Bare", task_text, &["bare-app:b"])]),
        call("task_wait", json!({})),
        Reply::text("Done."),
    ];
    let run_id = start(
        factory,
        &session,
        replies,
        vec![(task_text, vec![Reply::text("Nothing to do.")])],
    );
    let (_, results) = ended(factory, &run_id, false);
    assert!(
        results
            .iter()
            .any(|said| said.contains("You work in a worktree of bare-app from now on")),
        "{results:?}"
    );

    // a reader's paths are compared as they are given, and need not name a place
    let look = "Look at the notes";
    let reader = (
        "delegate_task".to_string(),
        json!({"agent": "dev-explore", "title": "Reader", "task": look, "paths": ["docs/x"]}),
    );
    let replies = vec![calls(&[reader]), call("task_wait", json!({})), Reply::text("Done.")];
    let run_id = start(
        factory,
        &session,
        replies,
        vec![(look, vec![Reply::text("**Found**: nothing")])],
    );
    let (_, results) = ended(factory, &run_id, false);
    assert!(
        results.iter().any(|said| said.contains("is with dev-explore")),
        "{results:?}"
    );
}
