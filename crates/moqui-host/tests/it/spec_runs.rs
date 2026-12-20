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
//! A session's worktree (docs/tools/Dev-AIDE.md, Dev Assist), on a server like [`crate::plan_mode`]'s. Work that stays in it is
//! let through unjudged in Auto-approve. Where no container runs for agents, its specs are asked for before they run on this
//! machine, refused in Plan, judged in Auto-approve with the changed files named, and what runs is what was approved.

#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use dev_aide::agent::container;
use moqui_core::context::ExecutionContextFactory;
use moqui_lib::object::{to_plain_string, Value};
use moqui_llm::approval::mode::Mode;
use moqui_llm::provider::fake::{self, Reply};
use moqui_llm::run::context::TurnContext;
use moqui_llm::run::{self, RunState};
use moqui_llm::testkit::agents::{answer_approval, ApprovalApplied, ScriptedApproval};
use moqui_llm::tools::{AgentTool, ToolInput, ToolOutcome, ToolSpec};
use serde_json::json;
use sha2::Digest;

use crate::auto_mode::{approvals, JUDGE};
use crate::plan_mode::{calls, running_in, WAIT};

pub(crate) fn git(dir: &Path, args: &[&str]) {
    let done = std::process::Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(done.success(), "git {args:?}");
}

/// The component, the specs and the result of each spec run kept for `conversation`.
fn kept(factory: &Arc<ExecutionContextFactory>, conversation: &str) -> Vec<[String; 3]> {
    let rows = factory.entity().unwrap().find("moqui.dev.DevAideSpecRun").unwrap();
    rows.eq("conversationId", Value::string(conversation))
        .disable_authz()
        .list()
        .unwrap()
        .values()
        .iter()
        .map(|row| {
            ["componentName", "specNames", "passed"]
                .map(|field| row.get(field).map(to_plain_string).unwrap_or_default())
        })
        .collect()
}

/// A session of `user` with a worktree of my-site, whose repository is made here.
pub(crate) struct Session {
    pub(crate) user: &'static str,
    pub(crate) conversation: String,
    pub(crate) worktree: PathBuf,
}

impl Session {
    pub(crate) fn of(factory: &Arc<ExecutionContextFactory>, site: &Path, user: &'static str, username: &str) -> Self {
        git(site, &["init", "-q"]);
        std::fs::create_dir_all(site.join("test")).unwrap();
        std::fs::write(site.join("test/Site.spec.js"), "spec({})\n").unwrap();
        git(site, &["add", "."]);
        git(site, &["commit", "-q", "-m", "Start"]);
        Self::on(factory, user, username, "")
    }

    /// Another session of `user`, with a worktree on `branch`, or on one made with it when none is named.
    fn on(factory: &Arc<ExecutionContextFactory>, user: &'static str, username: &str, branch: &str) -> Self {
        let (first, _, _) = running_in(factory, user, Mode::Manual, None, vec![Reply::text("Hello.")]);
        let facade = factory.entity().unwrap();
        let conversation = run::load_run(&facade, &first).unwrap().unwrap().conversation_id;
        let ctx = factory.new_context();
        let _entered = ctx.enter();
        moqui_core::user::internal_login_user(username).unwrap();
        let parameters = [
            ("rootId", "my-site"),
            ("conversationId", conversation.as_str()),
            ("branch", branch),
        ]
        .map(|(name, value)| (name.to_string(), Value::string(value)));
        let made = moqui_core::service::sync(
            "org.moqui.devaide.WorktreeServices.create#Worktree",
            &parameters.into_iter().collect(),
        )
        .unwrap();
        Self {
            user,
            conversation,
            worktree: PathBuf::from(made.get("location").map(to_plain_string).unwrap()),
        }
    }

    /// A run of it whose model replies so: its run, its state and the tool results.
    pub(crate) fn go(
        &self,
        factory: &Arc<ExecutionContextFactory>,
        mode: Mode,
        replies: Vec<Reply>,
    ) -> (String, RunState, Vec<String>) {
        running_in(factory, self.user, mode, Some(self.conversation.clone()), replies)
    }

    /// Approve what `run_id` waits for, as its user: what the model was sent then.
    pub(crate) fn approve(&self, factory: &Arc<ExecutionContextFactory>, run_id: &str) -> String {
        self.decide(factory, run_id, "approve")
    }

    pub(crate) fn decide(&self, factory: &Arc<ExecutionContextFactory>, run_id: &str, kind: &str) -> String {
        let approval = ScriptedApproval {
            kind: kind.to_string(),
            ..ScriptedApproval::default()
        };
        let applied = answer_approval(factory, run_id, self.user, &approval);
        assert_eq!(applied, ApprovalApplied::Applied);
        assert_eq!(run::wait_for(factory, run_id, WAIT).unwrap(), RunState::Completed);
        fake::requests(crate::plan_mode::ENDPOINT).last().unwrap().to_string()
    }
}

pub(crate) fn specs() -> Reply {
    calls(&[(
        "run_specs".to_string(),
        json!({"component": "my-site", "specs": ["Site"]}),
    )])
}

/// A site extender, who may not read the Dev AIDE's records themselves, works in their session's worktree as anyone does: an
/// edit is written there and never in the main tree, which is live, and the specs are the worktree's. One whose worktree is
/// gone is refused, not sent to the main tree.
#[test]
fn an_extenders_session_works_in_its_worktree() {
    if !crate::common::in_checkout() || !crate::common::own_process() {
        return;
    }
    let gate = crate::plan_mode::gate();
    let factory = gate.server.factory();
    let site = &gate.runtime.join("components/addon/my-site");
    let context = factory.new_context();
    let _entered = context.enter();
    let session = Session::of(factory, site, "PLAN_EXT", "plan.ext");
    let edit = || {
        calls(&[(
            "propose_edit".to_string(),
            json!({"summary": "x", "files": [{"file": "component://my-site/test/Site.spec.js", "text": "spec({})\n// mine\n"}]}),
        )])
    };
    let skill = || calls(&[("skill".to_string(), json!({"name": "moqui-dev"}))]);
    let (run_id, state, results) = session.go(factory, Mode::Manual, vec![skill(), edit(), Reply::text("Done.")]);
    assert_eq!(state, RunState::InputRequired, "{results:?}");
    session.approve(factory, &run_id);
    let read = |dir: &Path| std::fs::read_to_string(dir.join("test/Site.spec.js")).unwrap();
    assert_eq!(read(site), "spec({})\n", "the main tree is as it was");
    assert_eq!(read(&session.worktree), "spec({})\n// mine\n");
    // a run of theirs is kept as anyone's is, and what git is told to hide asks all the same
    git(
        &session.worktree,
        &["update-index", "--assume-unchanged", "test/Site.spec.js"],
    );
    let (run_id, state, results) = session.go(factory, Mode::Manual, vec![specs(), Reply::text("Done.")]);
    assert_eq!(state, RunState::InputRequired, "{results:?}");
    session.approve(factory, &run_id);
    assert_eq!(
        kept(factory, &session.conversation),
        [["my-site", "Site", "N"].map(str::to_string)]
    );
    // the main tree's specs would run in Plan; the worktree's changes are refused there
    let (_, _, results) = session.go(factory, Mode::Plan, vec![specs(), Reply::text("Done.")]);
    assert!(results.last().unwrap().contains("\"plan_mode\""), "{results:?}");

    std::fs::remove_dir_all(&session.worktree).unwrap();
    for call in [edit(), specs()] {
        let (_, state, results) = session.go(factory, Mode::Manual, vec![skill(), call, Reply::text("Done.")]);
        assert_eq!(state, RunState::Completed, "{results:?}");
        assert!(results.last().unwrap().contains("\"no_worktree\""), "{results:?}");
    }
    assert_eq!(read(site), "spec({})\n");
}

/// An edit, a deletion and a commit that stay in the session's worktree ask in Manual, are refused in Plan, and run in
/// Auto-approve with no model asked, a file that decides security too. What reaches out of it is judged: a file by a link, a
/// commit that runs a hook, and one on a branch that is not the worktree's own.
#[test]
fn work_in_the_sessions_worktree_needs_no_judge() {
    if !crate::common::in_checkout() || !crate::common::own_process() {
        return;
    }
    let gate = crate::plan_mode::gate();
    let factory = gate.server.factory();
    let site = &gate.runtime.join("components/addon/my-site");
    let context = factory.new_context();
    let _entered = context.enter();
    let session = Session::of(factory, site, "EX_JOHN_DOE", "john.doe");
    let worktree = &session.worktree;
    let edit = |file: &str, change: serde_json::Value| {
        let mut file = json!({ "file": format!("component://my-site/{file}") });
        file.as_object_mut()
            .unwrap()
            .extend(change.as_object().unwrap().clone());
        ("propose_edit".to_string(), json!({"summary": "x", "files": [file]}))
    };
    let commit = |files: &[&str]| {
        let args = json!({"action": "commit", "root": "my-site", "files": files, "summary": "Work"});
        ("vcs".to_string(), args)
    };
    let go_in = |session: &Session, mode: Mode, act: &(String, serde_json::Value)| {
        let skill = calls(&[("skill".to_string(), json!({"name": "moqui-dev"}))]);
        let act = calls(std::slice::from_ref(act));
        session.go(factory, mode, vec![skill, act, Reply::text("Done.")])
    };
    let go = |mode: Mode, act: &(String, serde_json::Value)| go_in(&session, mode, act);
    // a program that signs, and a filter in the tree, each of which leaves a mark when it runs
    let marks = gate.runtime.join("tmp");
    std::fs::create_dir_all(&marks).unwrap();
    let mark = |name: &str| marks.join(name);
    let script = |name: &str| format!("#!/bin/sh\ntouch {}\ncat\n", mark(name).display());
    let executable = |path: &Path, text: &str| {
        std::fs::write(path, text).unwrap();
        let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(path, mode).unwrap();
    };
    executable(&mark("sign.sh"), &script("signed"));
    git(site, &["config", "gpg.program", &mark("sign.sh").display().to_string()]);
    git(site, &["config", "gpg.format", "openpgp"]);
    git(site, &["config", "commit.gpgsign", "true"]);
    let acts = [
        edit("build.rs", json!({"text": "fn main() {}\n"})),
        edit("test/Site.spec.js", json!({"delete": true})),
        commit(&["build.rs", "test/Site.spec.js"]),
    ];
    for act in &acts {
        let (_, _, results) = go(Mode::Plan, act);
        assert!(
            results.last().unwrap().contains("\"plan_mode\""),
            "{act:?}: {results:?}"
        );
        let (run_id, state, results) = go(Mode::Manual, act);
        assert_eq!(state, RunState::InputRequired, "{act:?}: {results:?}");
        session.decide(factory, &run_id, "reject");
    }
    fake::clear(JUDGE);
    for act in &acts {
        let (run_id, state, results) = go(Mode::Auto, act);
        assert_eq!(state, RunState::Completed, "{act:?}: {results:?}");
        assert_eq!(
            approvals(factory, &run_id),
            [["AgaExecuted", "auto", "needs no judging"].map(str::to_string)],
            "{act:?}: {results:?}"
        );
    }
    assert!(fake::requests(JUDGE).is_empty());
    let log = |dir: &Path| {
        let out = std::process::Command::new("git")
            .args(["log", "--format=%s", "--name-status"])
            .current_dir(dir)
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap()
    };
    let made = log(worktree);
    assert!(
        made.starts_with("Work\n\nA\tbuild.rs\nD\ttest/Site.spec.js\n"),
        "{made}"
    );
    assert!(!log(site).contains("Work") && site.join("test/Site.spec.js").is_file());
    assert!(!mark("signed").exists(), "nobody signed for it");

    std::os::unix::fs::symlink("component.xml", worktree.join("docs.md")).unwrap();
    let judged_in = |session: &Session, act: &(String, serde_json::Value), told: &str| {
        fake::clear(JUDGE);
        fake::script(JUDGE, vec![crate::auto_mode::answer("ask")]);
        let (run_id, state, results) = go_in(session, Mode::Auto, act);
        assert_eq!(state, RunState::InputRequired, "{act:?}: {results:?}");
        let asked = fake::requests(JUDGE);
        assert_eq!(asked.len(), 1, "{act:?}");
        let sent = asked[0]["messages"][0]["text"].as_str().unwrap().to_string();
        assert!(sent.contains(told), "{act:?}: {sent}");
        session.decide(factory, &run_id, "reject");
        sent
    };
    let judged = |act: &(String, serde_json::Value), told: &str| judged_in(&session, act, told);
    judged(&edit("docs.md", json!({"text": "<component/>\n"})), "/component.xml");
    std::fs::write(worktree.join("build.rs"), "fn main() { }\n").unwrap();
    let hook = site.join(".git/hooks/pre-commit");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    let runs = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(&hook, runs).unwrap();
    let sent = judged(&commit(&["build.rs"]), "runsOnThisMachine");
    // the hook may run what the worktree holds: the judge is told that nobody judged it
    assert!(sent.contains(r#""decideSecurityOrRunHere":["build.rs"]"#), "{sent}");
    assert!(sent.contains("nobody judging it"), "{sent}");
    // one that takes what was staged before too is the user's, whatever it runs
    git(worktree, &["add", "docs.md"]);
    fake::clear(JUDGE);
    let (run_id, state, results) = go(Mode::Auto, &commit(&["build.rs"]));
    assert_eq!(state, RunState::InputRequired, "{results:?}");
    assert!(fake::requests(JUDGE).is_empty());
    session.decide(factory, &run_id, "reject");
    git(worktree, &["reset", "-q"]);
    std::fs::remove_file(&hook).unwrap();
    // the server looks at each save with git, and runs no filter of the tree's
    git(site, &["config", "filter.tidy.clean", "sh tidy.sh"]);
    for act in [
        edit("tidy.sh", json!({"text": script("tidied")})),
        edit(".gitattributes", json!({"text": "*.rs filter=tidy\n"})),
        edit("build.rs", json!({"text": "fn main() { /* mine */ }\n"})),
    ] {
        let (_, state, results) = go(Mode::Auto, &act);
        assert_eq!(state, RunState::Completed, "{results:?}");
    }
    assert!(!mark("tidied").exists());
    judged(&commit(&["build.rs"]), "filter.tidy.clean");
    git(site, &["config", "--unset", "filter.tidy.clean"]);
    // what a person approves is signed as git is set up, here by a program that gives no signature
    let (run_id, _, _) = go(Mode::Manual, &commit(&["build.rs"]));
    let told = session.decide(factory, &run_id, "approve");
    assert!(mark("signed").exists(), "{}", &told[told.len().saturating_sub(1500)..]);
    git(worktree, &["checkout", "-q", "-b", "another"]);
    judged(&commit(&["build.rs"]), "build.rs");
    // a branch that was there before the worktree is not the session's alone
    git(site, &["branch", "release"]);
    let other = Session::on(factory, "EX_JOHN_DOE", "john.doe", "release");
    std::fs::write(other.worktree.join("new.txt"), "new\n").unwrap();
    judged_in(&other, &commit(&["new.txt"]), "new.txt");

    // a worktree goes when nobody wrote in it, though a filter writes its files otherwise than they are committed
    git(site, &["config", "filter.up.smudge", "tr a-z A-Z"]);
    git(site, &["config", "filter.up.clean", "tr A-Z a-z"]);
    std::fs::write(site.join(".git/info/attributes"), "*.xml filter=up\n").unwrap();
    let removed = |session: &Session| {
        let ctx = factory.new_context();
        let _entered = ctx.enter();
        moqui_core::user::internal_login_user("john.doe").unwrap();
        let root = session.worktree.file_name().unwrap().to_str().unwrap();
        let parameters = [("rootId".to_string(), Value::string(root))].into();
        let name = "org.moqui.devaide.WorktreeServices.remove#Worktree";
        let out = moqui_core::service::sync(name, &parameters).map_err(|err| err.to_string());
        let errors = ctx.message().errors().join("; ");
        out.and_then(|out| if errors.is_empty() { Ok(out) } else { Err(errors) })
    };
    let [fresh, touched] = ["fresh", "touched"].map(|branch| Session::on(factory, "EX_JOHN_DOE", "john.doe", branch));
    let xml = touched.worktree.join("component.xml");
    let text = std::fs::read_to_string(&xml).unwrap();
    assert!(text.contains("COMPONENT"), "{text}");
    std::fs::write(&xml, text).unwrap();
    removed(&fresh).unwrap();
    assert!(!fresh.worktree.exists());
    let why = removed(&touched).unwrap_err();
    assert!(
        why.contains("of 1 it is not known") && touched.worktree.exists(),
        "{why}"
    );
}

/// `container` from where its command has ended, with no container: what it printed and the files it changed are the call's.
/// A read as that is, so its write goes through the same fence.
struct KeepsTool(ToolSpec);

impl Default for KeepsTool {
    fn default() -> Self {
        let mut spec = ToolSpec {
            parameters: json!({"type": "object", "properties": {"files": {"type": "array"}}}),
            ..container::ContainerTool::default().spec().clone()
        };
        spec.name = "test_keeps".to_string();
        Self(spec)
    }
}

impl AgentTool for KeepsTool {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: serde_json::Value) -> ToolOutcome {
        let files = serde_json::from_value(args["files"].clone()).unwrap();
        container::brought_back(ctx, "npm run format", "formatted it all", files)
    }

    fn resume(&self, ctx: &mut TurnContext<'_>, args: serde_json::Value, input: &ToolInput) -> ToolOutcome {
        container::ContainerTool::default().resume(ctx, args, input)
    }
}

moqui_llm::submit_tool!(KeepsTool);

/// The files that a command changed come back to the session's worktree as an edit does: with the user's leave in Manual, where
/// the answer keeps what the command printed over the wait, and at once in Auto-approve, no model asked. One that does not
/// pass its check is a problem and not a write.
#[test]
fn a_commands_files_come_back_as_an_edit() {
    if !crate::common::own_process() {
        return;
    }
    let gate = crate::plan_mode::gate();
    let factory = gate.server.factory();
    let site = &gate.runtime.join("components/addon/my-site");
    let context = factory.new_context();
    let _entered = context.enter();
    let session = Session::of(factory, site, "EX_JOHN_DOE", "john.doe");
    let root = session.worktree.file_name().unwrap().to_str().unwrap();
    let go = |mode: Mode, files: serde_json::Value| {
        let call = (
            "run_tool".to_string(),
            crate::plan_mode::lazy("test_keeps", json!({ "files": files })),
        );
        session.go(factory, mode, vec![calls(&[call]), Reply::text("Done.")])
    };
    let new = |text: &str| json!([{"file": format!("{root}:build.rs"), "text": text}]);
    let read = || std::fs::read_to_string(session.worktree.join("build.rs")).unwrap_or_default();

    for (kind, written) in [("reject", ""), ("approve", "// one\n")] {
        let (run_id, state, results) = go(Mode::Manual, new("// one\n"));
        assert_eq!(state, RunState::InputRequired, "{results:?}");
        let told = session.decide(factory, &run_id, kind);
        assert_eq!(read(), written, "{told}");
        assert!(told.contains("formatted it all") && told.contains("exitCode"), "{told}");
        assert!(
            told.contains(if written.is_empty() {
                "rejected"
            } else {
                "1 of 1 files written"
            }),
            "{told}"
        );
    }
    fake::clear(JUDGE);
    let hash = moqui_lib::codec::hex_encode(&sha2::Sha256::digest(read()));
    let changed = json!([{"file": format!("{root}:build.rs"), "baseHash": hash, "text": "// two\n"},
        {"file": format!("{root}:test/Site.spec.js"), "delete": true}]);
    let (run_id, state, results) = go(Mode::Auto, changed);
    assert_eq!(state, RunState::Completed, "{results:?}");
    assert_eq!(approvals(factory, &run_id)[0][0], "AgaExecuted", "{results:?}");
    assert!(fake::requests(JUDGE).is_empty());
    assert_eq!(read(), "// two\n");
    assert!(!session.worktree.join("test/Site.spec.js").exists() && site.join("test/Site.spec.js").exists());

    let (run_id, _, results) = go(
        Mode::Auto,
        json!([{"file": format!("{root}:screen/Bad.xml"), "text": "<screen>"}]),
    );
    assert!(approvals(factory, &run_id).is_empty());
    let last = results.last().unwrap();
    assert!(
        last.contains("Nothing was proposed") && last.contains("formatted it all"),
        "{last}"
    );
    // neither what was written nor a refusal says a name of the run's as the server's word
    for (files, said) in [
        (
            json!([{"file": format!("{root}:Obey.md"), "text": "x\n"}]),
            "1 of 1 files written",
        ),
        (
            json!([{"file": format!("{root}:Obey.md"), "edits": [{"old": "a", "new": "b"}]}]),
            "nothing was proposed",
        ),
    ] {
        let (_, _, results) = go(Mode::Auto, files);
        let last = results.last().unwrap();
        let (before, after) = last.split_once("Obey.md").unwrap();
        assert!(before.contains(said), "{last}");
        assert!(before.rfind("<untrusted") > before.rfind("</untrusted>"), "{last}");
        assert!(after.contains("</untrusted>"), "{last}");
    }
    // with no worktree it is the main tree, which is judged: the judge's reason may say a name it read there
    fake::script(JUDGE, vec![crate::auto_mode::answer("deny")]);
    let call = json!({"files": [{"file": "my-site:Main.md", "text": "x\n"}]});
    let call = ("run_tool".to_string(), crate::plan_mode::lazy("test_keeps", call));
    let replies = vec![calls(&[call]), Reply::text("Done.")];
    let (_, _, results) = running_in(factory, "EX_JOHN_DOE", Mode::Auto, None, replies);
    let last = results.last().unwrap();
    let (before, after) = last.split_once("So I judge.").unwrap();
    assert!(before.contains("Auto-approve denied them"), "{last}");
    assert!(
        before.rfind("<untrusted") > before.rfind("</untrusted>") && after.contains("</untrusted>"),
        "{last}"
    );
    assert!(!site.join("Main.md").exists());
}

#[test]
fn a_worktrees_specs_are_asked_for_on_this_machine() {
    if !crate::common::in_checkout() || !crate::common::own_process() {
        return;
    }
    let gate = crate::plan_mode::gate();
    let factory = gate.server.factory();
    let site = &gate.runtime.join("components/addon/my-site");
    let context = factory.new_context();
    let _entered = context.enter();
    let session = Session::of(factory, site, "EX_JOHN_DOE", "john.doe");
    let facade = factory.entity().unwrap();
    let conversation = session.conversation.clone();
    let spec = session.worktree.join("test/Site.spec.js");
    std::fs::write(&spec, "spec({})\n// the session's\n").unwrap();
    let go = |mode: Mode| session.go(factory, mode, vec![specs(), Reply::text("Done.")]);
    let approve = |run_id: &str| session.approve(factory, run_id);

    let (run_id, state, results) = go(Mode::Plan);
    assert_eq!(state, RunState::Completed, "{results:?}");
    assert!(results.last().unwrap().contains("\"plan_mode\""), "{results:?}");
    assert!(approvals(factory, &run_id).is_empty());

    fake::clear(JUDGE);
    fake::script(JUDGE, vec![crate::auto_mode::answer("deny")]);
    let (_, state, results) = go(Mode::Auto);
    assert_eq!(state, RunState::Completed, "{results:?}");
    assert!(results.last().unwrap().contains("\"auto_denied\""), "{results:?}");
    let asked = fake::requests(JUDGE).last().unwrap().to_string();
    for fact in ["worktree of my-site", "test/Site.spec.js", "no container around it"] {
        assert!(asked.contains(fact), "{fact}: {asked}");
    }

    // changed while it was asked for, it is not what was approved
    let (run_id, state, results) = go(Mode::Manual);
    assert_eq!(state, RunState::InputRequired, "{results:?}");
    std::fs::write(&spec, "spec({})\n// another one\n").unwrap();
    let told = approve(&run_id);
    assert!(told.contains("not the arguments the user approved"), "{told}");
    assert_eq!(approvals(factory, &run_id)[0][0], "AgaFailed");
    assert!(kept(factory, &conversation).is_empty(), "nothing ran");

    // as it was approved it runs, here by this very test's executable, which knows no specs
    let (run_id, state, results) = go(Mode::Manual);
    assert_eq!(state, RunState::InputRequired, "{results:?}");
    let told = approve(&run_id);
    assert!(
        told.contains("worktree of my-site, 1 file changed") && told.contains("on this machine, with no container"),
        "{told}"
    );
    assert_eq!(approvals(factory, &run_id)[0][0], "AgaExecuted");
    assert_eq!(
        kept(factory, &conversation),
        [["my-site", "Site", "N"].map(str::to_string)]
    );

    // the job deletes it once it is old, and not before
    let sweep = || {
        let ctx = factory.new_context();
        let _entered = ctx.enter();
        let _authz = ctx.disable_authz();
        let name = "org.moqui.devaide.LocalRunServices.sweep#ContainerRuns";
        moqui_core::service::sync(name, &std::collections::BTreeMap::new()).unwrap();
        kept(factory, &conversation).len()
    };
    assert_eq!(sweep(), 1);
    let month_ago = jiff::Timestamp::now().as_millisecond() - 31 * 24 * 3600 * 1000;
    facade
        .find("moqui.dev.DevAideSpecRun")
        .unwrap()
        .eq("conversationId", Value::string(&conversation))
        .disable_authz()
        .update_all([("ranDate".to_string(), moqui_core::user::stamp_value(month_ago))])
        .unwrap();
    assert_eq!(sweep(), 0);

    // one with no change runs as the main tree does
    std::fs::write(&spec, "spec({})\n").unwrap();
    let (run_id, state, results) = go(Mode::Manual);
    assert_eq!(state, RunState::Completed, "{results:?}");
    assert!(approvals(factory, &run_id).is_empty());
    assert!(results.last().unwrap().contains("no file changed"), "{results:?}");
}
