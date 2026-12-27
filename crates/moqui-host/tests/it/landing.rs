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
//! A session's worktrees from their making to their landing (docs/tools/Dev-AIDE.md, Dev Assist), on a server like
//! [`crate::plan_mode`]'s: what is free in Auto-approve, what is the user's in every mode, and that what lands is what was
//! shown. The merges themselves are tested in the dev-aide crate.

#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use moqui_core::context::ExecutionContextFactory;
use moqui_lib::object::Value;
use moqui_llm::approval::mode::Mode;
use moqui_llm::approval::ApprovalView;
use moqui_llm::provider::fake::{self, Reply};
use moqui_llm::run::RunState;
use serde_json::{json, Value as Json};

use crate::auto_mode::{approvals, JUDGE};
use crate::plan_mode::{calls, running_in};
use crate::spec_runs::{git, specs, Session};

fn out(dir: &Path, args: &[&str]) -> String {
    let done = std::process::Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    String::from_utf8(done.stdout).unwrap().trim().to_string()
}

fn write(dir: &Path, path: &str, text: &str) {
    let path = dir.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn commit(dir: &Path, message: &str) {
    git(dir, &["add", "-A"]);
    git(dir, &["commit", "-q", "-m", message]);
}

fn vcs(args: Json) -> Vec<Reply> {
    vec![calls(&[("vcs".to_string(), args)]), Reply::text("Done.")]
}

/// What the last call answered, of all that the model was sent.
fn last(told: &str) -> String {
    let told: Json = serde_json::from_str(told).unwrap();
    let messages = told["messages"].as_array().unwrap().iter().rev();
    let mut answers = messages.filter(|message| message["role"] == "tool");
    answers.next().unwrap()["text"].as_str().unwrap().to_string()
}

/// The last approval of `run_id`.
fn asked(factory: &Arc<ExecutionContextFactory>, run_id: &str) -> ApprovalView {
    let rows = factory.entity().unwrap().find("moqui.agent.AgentApproval").unwrap();
    let rows = rows
        .eq("agentRunId", Value::string(run_id))
        .order_by("requestedDate", true)
        .disable_authz()
        .list()
        .unwrap();
    ApprovalView::of(&rows.values()[0])
}

/// The repository of `dir` commits as a test does, whatever this machine's settings say.
fn settle(dir: &Path) {
    for (key, value) in [
        ("user.name", "Test"),
        ("user.email", "test@example.com"),
        ("commit.gpgsign", "false"),
    ] {
        git(dir, &["config", key, value]);
    }
}

/// A root that is a repository of its own, beside my-site.
fn repository(dir: &Path) {
    git(dir, &["init", "-q", "-b", "master"]);
    settle(dir);
    commit(dir, "Start");
}

/// The agent makes a worktree of each root its work is in, always on a new branch: free in Auto-approve, as nothing live
/// changes, the user's in Manual, and refused in Plan. One that runs a hook is judged.
#[test]
fn the_agent_makes_its_worktrees() {
    if !crate::common::own_process() {
        return;
    }
    let gate = crate::plan_mode::gate();
    let factory = gate.server.factory();
    let context = factory.new_context();
    let _entered = context.enter();
    let components = gate.runtime.join("components/addon");
    for name in ["my-site", "upstream-app"] {
        repository(&components.join(name));
    }
    let site = components.join("my-site");
    let (first, _, _) = running_in(factory, "EX_JOHN_DOE", Mode::Manual, None, vec![Reply::text("Hello.")]);
    let facade = factory.entity().unwrap();
    let session = Session {
        user: "EX_JOHN_DOE",
        conversation: moqui_llm::run::load_run(&facade, &first)
            .unwrap()
            .unwrap()
            .conversation_id,
        worktree: PathBuf::new(),
    };
    let make = |root: &str, branch: &str| vcs(json!({"action": "worktree", "root": root, "branch": branch}));
    let trees = || out(&site, &["worktree", "list"]).lines().count();
    let (_, _, results) = session.go(factory, Mode::Plan, make("my-site", ""));
    assert!(results.last().unwrap().contains("\"plan_mode\""), "{results:?}");
    let (run_id, state, results) = session.go(factory, Mode::Manual, make("my-site", ""));
    assert_eq!(state, RunState::InputRequired, "{results:?}");
    session.decide(factory, &run_id, "reject");
    fake::clear(JUDGE);
    let (_, state, results) = session.go(factory, Mode::Auto, make("my-site", "master"));
    assert_eq!(state, RunState::Completed, "{results:?}");
    assert!(
        results.last().unwrap().contains("has a branch master already"),
        "{results:?}"
    );
    assert_eq!(trees(), 1);
    // a branch that an earlier worktree of the conversation left is not taken again
    let own = format!("agent/{}", session.conversation.to_lowercase());
    git(&site, &["branch", &own]);
    write(&site, "docs/mine.md", "mine\n");
    for root in ["my-site", "upstream-app"] {
        let (run_id, state, results) = session.go(factory, Mode::Auto, make(root, ""));
        assert_eq!(state, RunState::Completed, "{results:?}");
        assert_eq!(
            approvals(factory, &run_id),
            [["AgaExecuted", "auto", "needs no judging"].map(str::to_string)]
        );
        let told = results.last().unwrap();
        assert_eq!(told.contains("1 file of the main tree"), root == "my-site", "{told}");
    }
    assert!(fake::requests(JUDGE).is_empty());
    assert!(out(&site, &["worktree", "list"]).contains(&format!("[{own}-2]")));
    let (_, _, results) = session.go(factory, Mode::Auto, make("my-site", ""));
    assert!(
        results.last().unwrap().contains("has a worktree of my-site already"),
        "{results:?}"
    );
    assert_eq!(trees(), 2);

    // what git runs as it fills the tree is judged
    let bare = components.join("bare-app");
    repository(&bare);
    write(&bare, ".git/hooks/post-checkout", "#!/bin/sh\n");
    let runs = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(bare.join(".git/hooks/post-checkout"), runs).unwrap();
    fake::script(JUDGE, vec![crate::auto_mode::answer("ask")]);
    let (run_id, state, results) = session.go(factory, Mode::Auto, make("bare-app", ""));
    assert_eq!(state, RunState::InputRequired, "{results:?}");
    assert!(fake::requests(JUDGE)[0].to_string().contains("post-checkout"));
    session.decide(factory, &run_id, "reject");
}

/// A landing asks in every mode but Plan, which refuses it, and shows the specs that ran on exactly what lands. Approved, it is
/// merged and signed as git is set up; one whose branch or main tree moved since is not.
#[test]
fn a_landing_is_the_users_and_is_what_was_shown() {
    if !crate::common::in_checkout() || !crate::common::own_process() {
        return;
    }
    let gate = crate::plan_mode::gate();
    let factory = gate.server.factory();
    let context = factory.new_context();
    let _entered = context.enter();
    let site = &gate.runtime.join("components/addon/my-site");
    let session = Session::of(factory, site, "EX_JOHN_DOE", "john.doe");
    settle(site);
    let worktree = &session.worktree;
    let land = || vcs(json!({"action": "land", "summary": "Land the docs"}));
    let head = || out(site, &["rev-parse", "HEAD"]);
    let start = head();
    let (_, _, results) = session.go(factory, Mode::Auto, land());
    assert!(results.last().unwrap().contains("nothing to land"), "{results:?}");
    write(worktree, "docs/a.md", "# A\n");
    write(worktree, "service/Site.xml", "<services/>\n");
    write(worktree, "src/lib.rs", "// rust\n");
    let (_, _, results) = session.go(factory, Mode::Auto, land());
    assert!(results.last().unwrap().contains("\"uncommitted\""), "{results:?}");
    commit(worktree, "Docs");
    let run_specs = || {
        let (run_id, state, results) = session.go(factory, Mode::Manual, vec![specs(), Reply::text("Done.")]);
        assert_eq!(state, RunState::InputRequired, "{results:?}");
        session.approve(factory, &run_id);
    };
    let (_, _, results) = session.go(factory, Mode::Plan, land());
    assert!(results.last().unwrap().contains("\"plan_mode\""), "{results:?}");
    fake::clear(JUDGE);
    let ask = |mode: Mode| {
        let (run_id, state, results) = session.go(factory, mode, land());
        assert_eq!(state, RunState::InputRequired, "{results:?}");
        (asked(factory, &run_id), run_id)
    };
    let specs_of = |view: &ApprovalView| view.to_json()["landing"]["specs"].clone();
    let (card, run_id) = ask(Mode::Manual);
    assert_eq!(specs_of(&card)["runs"], json!([]));
    assert_eq!(specs_of(&card)["notes"], json!(["No specs ran on exactly what lands"]));
    session.decide(factory, &run_id, "reject");
    run_specs();
    let (card, run_id) = ask(Mode::Auto);
    assert!(fake::requests(JUDGE).is_empty(), "no model says what lands");
    let shown = card.to_json();
    assert_eq!(shown["targetKind"], "landing");
    assert_eq!(
        shown["landing"]["files"][0]["path"], "service/Site.xml",
        "{}",
        shown["landing"]
    );
    let specs = specs_of(&card);
    assert!(
        specs["runs"][0]["line"].as_str().unwrap().starts_with("my-site Site: "),
        "{specs}"
    );
    assert!(specs["notes"].to_string().contains("moqui is built from"), "{specs}");
    assert!(card.changes()[0].label == "Into my-site", "{:?}", card.changes()[0]);

    // moved while it waited, it is another landing
    write(worktree, "docs/a.md", "# B\n");
    commit(worktree, "Another");
    let told = last(&session.approve(factory, &run_id));
    assert!(told.contains("A commit was made meanwhile"), "{told}");
    assert_eq!(approvals(factory, &run_id)[0][0], "AgaConflict");
    let (card, run_id) = ask(Mode::Auto);
    let specs = specs_of(&card);
    assert_eq!(specs["runs"], json!([]), "a run on another tree is not shown");
    assert!(
        specs["notes"]
            .to_string()
            .contains("1 run not counted: on another state"),
        "{specs}"
    );
    write(site, "docs/b.md", "# Main\n");
    commit(site, "Main");
    let told = last(&session.approve(factory, &run_id));
    assert!(told.contains("A commit was made meanwhile"), "{told}");
    let (card, run_id) = ask(Mode::Manual);
    assert!(specs_of(&card)["notes"][0]
        .as_str()
        .unwrap()
        .contains("commits that the worktree has not"));
    session.decide(factory, &run_id, "reject");
    let moved = head();
    assert!(moved != start && out(site, &["status", "--porcelain"]).is_empty());

    // a program that signs leaves a mark, here with no signature, so there is no commit and the tree is as it was
    let mark = gate.runtime.join("tmp/signed");
    let signs = gate.runtime.join("tmp/sign.sh");
    write(
        &gate.runtime,
        "tmp/sign.sh",
        &format!("#!/bin/sh\ntouch {}\n", mark.display()),
    );
    std::fs::set_permissions(&signs, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    git(site, &["config", "gpg.program", &signs.display().to_string()]);
    git(site, &["config", "gpg.format", "openpgp"]);
    git(site, &["config", "commit.gpgsign", "true"]);
    let (card, run_id) = ask(Mode::Manual);
    assert_eq!(card.to_json()["landing"]["repositories"][0]["signed"], true);
    let told = last(&session.approve(factory, &run_id));
    assert!(mark.exists() && told.contains("Nothing has landed"), "{told}");
    assert_eq!(approvals(factory, &run_id)[0][0], "AgaFailed");
    assert_eq!((head(), out(site, &["status", "--porcelain"])), (moved, String::new()));
    git(site, &["config", "commit.gpgsign", "false"]);
    let (_, run_id) = ask(Mode::Auto);
    let told = last(&session.approve(factory, &run_id));
    assert!(
        told.contains("restartNeeded") && told.contains("worktree stays"),
        "{told}"
    );
    assert_eq!(out(site, &["log", "-1", "--format=%s"]), "Land the docs");
    assert_eq!(
        out(site, &["rev-list", "--parents", "-1", "HEAD"]).split(' ').count(),
        3
    );
    assert!(site.join("service/Site.xml").is_file() && worktree.is_dir());
}

/// What conflicts is solved in the worktree: the main tree's branch is merged into it, free in Auto-approve, and lands then. Two
/// worktrees land together; where the second is not merged, the answer says what stays.
#[test]
fn a_conflict_is_solved_in_the_worktree_and_worktrees_land_together() {
    if !crate::common::own_process() {
        return;
    }
    let gate = crate::plan_mode::gate();
    let factory = gate.server.factory();
    let context = factory.new_context();
    let _entered = context.enter();
    let components = gate.runtime.join("components/addon");
    let (site, other) = (&components.join("my-site"), &components.join("upstream-app"));
    repository(other);
    let session = Session::of(factory, site, "EX_JOHN_DOE", "john.doe");
    settle(site);
    let worktree = &session.worktree;
    let go = |mode: Mode, args: Json| session.go(factory, mode, vcs(args));
    write(site, "test/Site.spec.js", "spec({})\n// main\n");
    commit(site, "Main");
    write(worktree, "test/Site.spec.js", "spec({})\n// mine\n");
    commit(worktree, "Mine");
    let (_, _, results) = go(Mode::Auto, json!({"action": "land"}));
    let told = results.last().unwrap();
    assert!(told.contains("\"conflict\"") && told.contains("merge_main"), "{told}");
    let merge = || json!({"action": "merge_main", "root": "my-site"});
    let (_, _, results) = go(Mode::Plan, merge());
    assert!(results.last().unwrap().contains("\"plan_mode\""), "{results:?}");
    let (run_id, state, results) = go(Mode::Manual, merge());
    assert_eq!(state, RunState::InputRequired, "{results:?}");
    session.decide(factory, &run_id, "reject");
    fake::clear(JUDGE);
    let (_, state, results) = go(Mode::Auto, merge());
    assert_eq!(state, RunState::Completed, "{results:?}");
    assert!(
        results
            .last()
            .unwrap()
            .contains("\"conflicts\":[\"test/Site.spec.js\"]"),
        "{results:?}"
    );
    assert_eq!(out(site, &["status", "--porcelain"]), "", "the main tree is as it was");
    let (_, _, results) = go(Mode::Auto, json!({"action": "land"}));
    assert!(results.last().unwrap().contains("\"in_progress\""), "{results:?}");
    write(worktree, "test/Site.spec.js", "spec({})\n// both\n");
    let solved =
        json!({"action": "commit", "root": "my-site", "files": ["test/Site.spec.js"], "summary": "Merge master"});
    let (_, state, results) = go(Mode::Auto, solved);
    assert_eq!(state, RunState::Completed, "{results:?}");
    assert!(fake::requests(JUDGE).is_empty());

    let (_, _, results) = go(Mode::Auto, json!({"action": "worktree", "root": "upstream-app"}));
    let second = gate
        .runtime
        .join("worktrees")
        .join(format!("upstream-app-{}", session.conversation.to_lowercase()));
    assert!(second.is_dir(), "{results:?}");
    write(&second, "docs/c.md", "# C\n");
    commit(&second, "C");
    let (_, _, results) = go(Mode::Auto, json!({"action": "land", "root": "my-site"}));
    assert!(results.last().unwrap().contains("land together"), "{results:?}");
    // the second asks for a signature that its program does not give
    write(other, ".git/sign.sh", "#!/bin/sh\necho not today >&2\nexit 1\n");
    let sign = other.join(".git/sign.sh");
    std::fs::set_permissions(&sign, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    git(other, &["config", "gpg.program", &sign.display().to_string()]);
    git(other, &["config", "gpg.format", "openpgp"]);
    git(other, &["config", "commit.gpgsign", "true"]);
    let (run_id, _, _) = go(Mode::Auto, json!({"action": "land"}));
    let card = asked(factory, &run_id).to_json();
    assert_eq!(card["landing"]["repositories"].as_array().unwrap().len(), 2, "{card}");
    let told = last(&session.approve(factory, &run_id));
    assert!(
        told.contains("Only a part has landed") && told.contains("not today") && told.contains("It is as it was"),
        "{told}"
    );
    let landed = |dir: &Path| out(dir, &["log", "-1", "--format=%s"]).starts_with("Merge branch 'agent/");
    assert_eq!((landed(site), landed(other)), (true, false));
    git(other, &["config", "commit.gpgsign", "false"]);
    let (run_id, _, _) = go(Mode::Auto, json!({"action": "land"}));
    session.approve(factory, &run_id);
    assert!(landed(other) && other.join("docs/c.md").is_file());

    // a site extender may not merge into a main tree, and is not asked whether to
    let (_, state, results) = running_in(factory, "PLAN_EXT", Mode::Manual, None, vcs(json!({"action": "land"})));
    assert_eq!(state, RunState::Completed, "{results:?}");
    assert!(results.last().unwrap().contains("\"not_allowed\""), "{results:?}");
}

/// On a machine whose git has no name and email the agent's commit, its merge and its landing each say so, to the agent and to the
/// user, and the work is still there; so does what the user commits, merges and picks in the Workspace. Set, it goes on.
#[test]
fn work_that_git_commits_for_nobody_is_told_and_kept() {
    if !crate::common::own_process() {
        return;
    }
    let gate = crate::plan_mode::gate();
    let factory = gate.server.factory();
    let context = factory.new_context();
    let _entered = context.enter();
    let site = &gate.runtime.join("components/addon/my-site");
    // the server's git and this test's alike
    for name in ["AUTHOR_NAME", "AUTHOR_EMAIL", "COMMITTER_NAME", "COMMITTER_EMAIL"] {
        std::env::remove_var(format!("GIT_{name}"));
    }
    for (name, value) in [
        ("HOME", gate.runtime.display().to_string()),
        ("XDG_CONFIG_HOME", gate.runtime.display().to_string()),
        ("GIT_CONFIG_GLOBAL", "/dev/null".to_string()),
        ("GIT_CONFIG_NOSYSTEM", "1".to_string()),
        ("GIT_TERMINAL_PROMPT", "0".to_string()),
    ] {
        std::env::set_var(name, value);
    }
    let session = Session::of(factory, site, "EX_JOHN_DOE", "john.doe");
    let worktree = &session.worktree;
    // git makes none up of the account and the host, whatever this machine is called
    git(site, &["config", "user.useConfigOnly", "true"]);
    let branch = out(worktree, &["symbolic-ref", "--short", "HEAD"]);
    let state = |dir: &Path| (out(dir, &["rev-parse", "HEAD"]), out(dir, &["status", "--porcelain"]));
    let nobody = "git on this server has no name and email set, which every commit needs.";
    let go = |args: Json| session.go(factory, Mode::Auto, vcs(args));
    // as the user, in the Workspace
    let call = |name: &str, parameters: &[(&str, &str)]| {
        let ctx = factory.new_context();
        let _entered = ctx.enter();
        moqui_core::user::internal_login_user("john.doe").unwrap();
        let given = [("rootId", "my-site")].iter().chain(parameters);
        let given = given.map(|(name, value)| ((*name).to_string(), Value::string(*value)));
        let done = moqui_core::service::sync(&format!("org.moqui.devaide.VcsServices.{name}"), &given.collect());
        let errors = ctx.message().errors().join("; ");
        match done {
            Ok(_) if errors.is_empty() => Ok(()),
            Ok(_) => Err(errors),
            Err(why) => Err(format!("{why} {errors}")),
        }
    };

    write(worktree, "docs/a.md", "# A\n");
    let (head, _) = state(worktree);
    let commit_it = || json!({"action": "commit", "root": "my-site", "files": ["docs/a.md"], "summary": "A"});
    let (run_id, _, results) = go(commit_it());
    let told = results.last().unwrap();
    assert!(
        told.contains("\"no_identity\"")
            && told.contains(nobody)
            && told.contains("Nothing is lost: what was staged still is.")
            && told.contains("pass the commands on to them"),
        "{told}"
    );
    assert_eq!(approvals(factory, &run_id)[0][0], "AgaFailed");
    assert_eq!(state(worktree), (head, "A  docs/a.md".to_string()));
    commit(worktree, "A");

    write(site, "docs/b.md", "# B\n");
    call("stage#Files", &[("paths", "docs/b.md")]).unwrap();
    let told = call("commit#Changes", &[("summary", "B")]).unwrap_err();
    assert!(
        told.contains(&format!("Not committed: {nobody}")) && !told.contains("pass the commands on"),
        "{told}"
    );
    assert_eq!(state(site).1, "A  docs/b.md");
    commit(site, "B");

    let (there, here) = (state(worktree), state(site));
    let kept = format!("The work is still committed on {branch}.");
    let (_, _, results) = go(json!({"action": "merge_main", "root": "my-site"}));
    let told = results.last().unwrap();
    assert!(
        told.contains("\"no_identity\"") && told.contains(&format!("Not merged: {nobody} {kept}")),
        "{told}"
    );
    let (run_id, _, _) = go(json!({"action": "land"}));
    let told = last(&session.approve(factory, &run_id));
    assert!(
        told.contains(&format!("my-site was not merged: {nobody} {kept}"))
            && told.contains("Nothing has landed")
            && told.contains("pass the commands on to them"),
        "{told}"
    );
    let told = call("merge#Branch", &[("branch", &there.0), ("mergeCommit", "true")]).unwrap_err();
    assert!(
        told.contains(&format!("Not committed: {nobody} Nothing was changed.")),
        "{told}"
    );
    assert_eq!((state(worktree), state(site)), (there.clone(), here.clone()));
    let told = call("cherryPick#Commit", &[("commitId", &there.0)]).unwrap_err();
    assert!(
        told.contains(&format!("{nobody} The change is there, staged and not committed."))
            && told.contains("commit it."),
        "{told}"
    );
    assert_eq!(state(site), (here.0, "A  docs/a.md".to_string()));

    // set, what was picked is committed as told
    settle(site);
    call("commit#Changes", &[("summary", "A, picked")]).unwrap();
    assert_eq!(out(site, &["log", "-1", "--format=%an %s"]), "Test A, picked");
    let (_, _, results) = go(json!({"action": "merge_main", "root": "my-site"}));
    assert!(results.last().unwrap().contains("\"merged\":\"m"), "{results:?}");
    let (run_id, _, _) = go(json!({"action": "land"}));
    session.approve(factory, &run_id);
    assert_eq!(
        out(site, &["rev-list", "--parents", "-1", "HEAD"]).split(' ').count(),
        3
    );
}

/// Specs that ran on files not yet committed count for a landing of a commit of exactly those files, in one commit or two: what
/// a run tested is the content of the tree. One run before an edit that lands too does not count.
#[test]
fn specs_that_ran_before_the_commit_count_for_what_lands() {
    if !crate::common::in_checkout() || !crate::common::own_process() {
        return;
    }
    let gate = crate::plan_mode::gate();
    let factory = gate.server.factory();
    let context = factory.new_context();
    let _entered = context.enter();
    let site = &gate.runtime.join("components/addon/my-site");
    let session = Session::of(factory, site, "EX_JOHN_DOE", "john.doe");
    settle(site);
    let worktree = &session.worktree;
    let run_specs = || {
        let (run_id, state, results) = session.go(factory, Mode::Manual, vec![specs(), Reply::text("Done.")]);
        assert_eq!(state, RunState::InputRequired, "{results:?}");
        session.approve(factory, &run_id);
    };
    let land = || {
        let (run_id, state, results) = session.go(
            factory,
            Mode::Auto,
            vcs(json!({"action": "land", "summary": "Land it"})),
        );
        assert_eq!(state, RunState::InputRequired, "{results:?}");
        let card = asked(factory, &run_id).to_json()["landing"]["specs"].clone();
        session.decide(factory, &run_id, "reject");
        card
    };
    write(worktree, "docs/a.md", "# A\n");
    write(worktree, "docs/b.md", "# B\n");
    run_specs();
    git(worktree, &["add", "docs/a.md"]);
    git(worktree, &["commit", "-q", "-m", "A"]);
    git(worktree, &["add", "docs/b.md"]);
    git(worktree, &["commit", "-q", "-m", "B"]);
    let specs = land();
    assert!(
        specs["runs"][0]["line"]
            .as_str()
            .is_some_and(|line| line.starts_with("my-site Site: ")),
        "{specs}"
    );

    // an edit after the run, which lands too
    write(worktree, "docs/b.md", "# B, again\n");
    commit(worktree, "B again");
    let specs = land();
    assert_eq!(specs["runs"], json!([]), "{specs}");
    assert!(specs["notes"].to_string().contains("on another state"), "{specs}");
}

/// What stands in for the containers of a clean build, which this server has none of: its build waits until the test lets it
/// end, and each spec run passes.
struct NoContainer(std::sync::Mutex<std::sync::mpsc::Receiver<()>>);

impl dev_aide::agent::clean_build::StandIn for NoContainer {
    fn build(&self) -> Result<(), String> {
        let go = self.0.lock().unwrap().recv_timeout(std::time::Duration::from_secs(10));
        go.map_err(|_| "never let go".to_string())
    }

    fn run(&self, argv: &[String]) -> (i64, String) {
        let words = ["/workspace/target/debug/moqui", "test", "my-site", "--spec", "Site"];
        assert_eq!(argv, words.map(str::to_string), "the clean moqui, by its path");
        (
            0,
            "Site > works  PASSED (0.01s)\n1 features: 1 passed, 0 failed\n".to_string(),
        )
    }
}

/// A clean build is the user's, from the card of a landing that waits for them. Where no container runs it says why and starts
/// nothing. Where one does (a stand-in here) it builds and runs the specs the card names again, one build at a time, and Stop
/// ends it; each run is kept as one of a clean build, which the card, read again, counts and marks, the Rust that lands with it.
/// A landing that was decided, or another approval, has none.
#[test]
fn a_clean_build_counts_on_the_landing_card() {
    if !crate::common::in_checkout() || !crate::common::own_process() {
        return;
    }
    let gate = crate::plan_mode::gate();
    let factory = gate.server.factory();
    let context = factory.new_context();
    let _entered = context.enter();
    let site = &gate.runtime.join("components/addon/my-site");
    let session = Session::of(factory, site, "EX_JOHN_DOE", "john.doe");
    settle(site);
    let worktree = &session.worktree;
    write(worktree, "src/lib.rs", "// rust\n");
    commit(worktree, "Rust");
    let (run_id, state, results) = session.go(factory, Mode::Manual, vec![specs(), Reply::text("Done.")]);
    assert_eq!(state, RunState::InputRequired, "{results:?}");
    let specs_approval = asked(factory, &run_id).approval_id;
    session.approve(factory, &run_id);
    let (run_id, state, results) = session.go(
        factory,
        Mode::Auto,
        vcs(json!({"action": "land", "summary": "Land it"})),
    );
    assert_eq!(state, RunState::InputRequired, "{results:?}");
    let card = asked(factory, &run_id);
    assert_eq!(card.to_json()["landing"]["cleanBuild"], "/qapps/dev/Workspace");
    let call_as = |username: &str, verb: &str, approval: &str| -> Result<Json, String> {
        let ctx = factory.new_context();
        let _entered = ctx.enter();
        moqui_core::user::internal_login_user(username).unwrap();
        let parameters = [("approvalId".to_string(), Value::string(approval))]
            .into_iter()
            .collect();
        let name = format!("org.moqui.devaide.LocalRunServices.{verb}#CleanBuild");
        let out = moqui_core::service::call::sync_checked(&name, &parameters, &Default::default());
        let out = out.map_err(|err| err.to_string())?;
        Ok(Json::Object(
            out.iter()
                .map(|(key, value)| (key.clone(), moqui_lib::json::to_json(value)))
                .collect(),
        ))
    };
    let call = |verb: &str, approval: &str| call_as("john.doe", verb, approval);
    let ended = || {
        for _ in 0..200 {
            let now = call("get", &card.approval_id).unwrap();
            if now["state"] != "running" {
                return now;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        panic!("the clean build did not end");
    };

    let none = call("get", &card.approval_id).unwrap();
    assert_eq!(
        (&none["available"], &none["state"]),
        (&json!(false), &json!("none")),
        "{none}"
    );
    assert!(none["reason"].as_str().unwrap().contains("agent-container"), "{none}");
    assert!(call("start", &card.approval_id)
        .unwrap_err()
        .contains("agent-container"));

    let (go, wait) = std::sync::mpsc::channel();
    dev_aide::agent::clean_build::stand_in(Some(std::sync::Arc::new(NoContainer(std::sync::Mutex::new(wait)))));
    assert!(call("start", &specs_approval).unwrap_err().contains("no landing"));
    assert_eq!(call("start", &card.approval_id).unwrap()["state"], "running");
    assert!(call("start", &card.approval_id)
        .unwrap_err()
        .contains("one runs at a time"));
    // the gates: an agent's fence, a header login and another user stop nothing and start nothing
    {
        let _fenced = moqui_core::entity::fence::enter("tool container");
        for verb in ["start", "stop"] {
            let refused = call(verb, &card.approval_id).unwrap_err();
            assert!(
                refused.contains("fence") || refused.contains("agent"),
                "{verb}: {refused}"
            );
        }
    }
    for transition in ["startCleanBuild", "stopCleanBuild", "cleanBuild"] {
        // each by the method it declares: the state of a build is a GET, starting and stopping one a POST
        let authorization = crate::common::basic("john.doe", "moqui");
        let headers = [
            ("Authorization", authorization.as_str()),
            ("Content-Type", "application/x-www-form-urlencoded"),
        ];
        let approval = format!("approvalId={}", card.approval_id);
        let path = format!("/apps/dev/Workspace/{transition}");
        let request = if transition == "cleanBuild" {
            crate::common::http_request("GET", &format!("{path}?{approval}"), &headers[..1], "")
        } else {
            crate::common::http_request("POST", &path, &headers, &approval)
        };
        let (_, _, answer) = crate::common::exchange(gate.server.address(), &request);
        assert!(answer.contains("logged in by a header"), "{transition}: {answer}");
    }
    let facade = factory.entity().unwrap();
    {
        let _authz = context.disable_authz();
        for (entity, fields) in [
            (
                "moqui.security.UserAccount",
                vec![("userId", "CLEAN_OTHER"), ("username", "clean.other")],
            ),
            (
                "moqui.security.UserGroupMember",
                vec![
                    ("userGroupId", "DEV_AIDE_USERS"),
                    ("userId", "CLEAN_OTHER"),
                    ("fromDate", "0"),
                ],
            ),
        ] {
            let mut row = facade.make_value(entity).unwrap();
            for (name, value) in fields {
                row.set(name, Value::string(value));
            }
            row.create(&facade).unwrap();
        }
    }
    for verb in ["get", "start"] {
        let refused = call_as("clean.other", verb, &card.approval_id).unwrap_err();
        assert!(refused.contains("no landing"), "{verb}: {refused}");
    }
    assert_eq!(
        call_as("clean.other", "stop", &card.approval_id).unwrap()["stopped"],
        false
    );
    assert_eq!(call("get", &card.approval_id).unwrap()["state"], "running");
    assert_eq!(call("stop", &card.approval_id).unwrap()["stopped"], true);
    go.send(()).unwrap();
    assert_eq!(ended()["state"], "stopped");

    call("start", &card.approval_id).unwrap();
    go.send(()).unwrap();
    let done = ended();
    assert_eq!(done["state"], "passed", "{done}");
    assert_eq!(
        done["ran"],
        json!([{"line": "my-site Site: 1 passed", "passed": true}]),
        "{done}"
    );
    let runs = done["specs"]["runs"].as_array().unwrap();
    let clean: Vec<&Json> = runs.iter().filter(|run| run["clean"] == true).collect();
    assert_eq!(clean.len(), 1, "{done}");
    assert!(
        clean[0]["line"]
            .as_str()
            .unwrap()
            .ends_with("1 passed, on a clean build of the server's own"),
        "{done}"
    );
    assert!(
        done["specs"]["notes"]
            .to_string()
            .contains("the specs that are not on a clean build ran on"),
        "the run on the server's moqui says nothing of the Rust: {done}"
    );
    let kept = factory.entity().unwrap().find("moqui.dev.DevAideSpecRun").unwrap();
    let kept = kept
        .eq("conversationId", Value::string(&session.conversation))
        .eq("moquiOf", Value::string("clean"))
        .disable_authz()
        .list()
        .unwrap();
    assert_eq!(kept.values().len(), 1);
    let built = kept.values()[0]
        .get("moquiHash")
        .map(moqui_lib::object::to_plain_string);
    assert!(
        built.is_some_and(|built| built.len() > 20),
        "the hash of what it was built from"
    );
    // what came of each feature, with the text of the spec in the tree that was tested
    let came = kept.values()[0]
        .get("featureResults")
        .map(moqui_lib::object::to_plain_string);
    let came: Json = serde_json::from_str(&came.unwrap()).unwrap();
    let text = std::fs::read(worktree.join("test/Site.spec.js")).unwrap();
    assert_eq!(
        came["specs"],
        json!([{"spec": "test/Site.spec.js", "hash": moqui_devkit::testkit::results::spec_hash(&text),
            "features": [{"name": "works", "outcome": "passed"}]}])
    );

    // what moqui is built from is another now, in a component that the spec's tree does not hold (as a run of another
    // component's specs would see it): the run counts, and not for the Rust
    {
        let _authz = context.disable_authz();
        let mut row = kept.values()[0].clone();
        row.set("moquiHash", Value::string("an earlier build"));
        row.update(&facade).unwrap();
    }
    let now = call("get", &card.approval_id).unwrap();
    let runs = now["specs"]["runs"].as_array().unwrap();
    assert!(runs.iter().all(|run| run["clean"] != true), "{now}");
    assert!(
        runs.iter().any(|run| run["line"]
            .as_str()
            .unwrap()
            .ends_with("on a clean build of an earlier state of the Rust code")),
        "{now}"
    );
    let notes = now["specs"]["notes"].to_string();
    assert!(
        notes.contains("1 run on a clean build of an earlier state of the Rust code, which they say nothing of"),
        "{notes}"
    );

    session.decide(factory, &run_id, "reject");
    assert!(call("start", &card.approval_id).unwrap_err().contains("was decided"));
    dev_aide::agent::clean_build::stand_in(None);
}
