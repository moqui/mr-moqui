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
//! Specs of a session's worktree where no container runs for agents (docs/tools/Dev-AIDE.md, Dev Assist), on a server like
//! [`crate::plan_mode`]'s: a worktree's changes are asked for before they run on this machine, refused in Plan, judged in
//! Auto-approve with the changed files named, and what runs is what was approved.

use std::path::Path;
use std::sync::Arc;

use moqui_core::context::ExecutionContextFactory;
use moqui_lib::object::{to_plain_string, Value};
use moqui_llm::approval::mode::Mode;
use moqui_llm::provider::fake::{self, Reply};
use moqui_llm::run::{self, RunState};
use moqui_llm::testkit::agents::{answer_approval, ApprovalApplied, ScriptedApproval};
use serde_json::json;

use crate::auto_mode::{approvals, JUDGE};
use crate::plan_mode::{calls, running, running_in, WAIT};

fn git(dir: &Path, args: &[&str]) {
    let done = std::process::Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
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

#[test]
fn a_worktrees_specs_are_asked_for_on_this_machine() {
    if !crate::common::own_process() {
        return;
    }
    let gate = crate::plan_mode::gate();
    let factory = gate.server.factory();
    let site = &gate.runtime.join("components/addon/my-site");
    let context = factory.new_context();
    let _entered = context.enter();
    git(site, &["init", "-q"]);
    std::fs::create_dir_all(site.join("test")).unwrap();
    std::fs::write(site.join("test/Site.spec.js"), "spec({})\n").unwrap();
    git(site, &["add", "."]);
    git(site, &["commit", "-q", "-m", "Start"]);
    let (first, _, _) = running(factory, Mode::Manual, vec![Reply::text("Hello.")]);
    let facade = factory.entity().unwrap();
    let conversation = run::load_run(&facade, &first).unwrap().unwrap().conversation_id;
    let made = {
        let ctx = factory.new_context();
        let _entered = ctx.enter();
        moqui_core::user::internal_login_user("john.doe").unwrap();
        let _authz = ctx.disable_authz();
        let parameters = [("rootId", "my-site"), ("conversationId", conversation.as_str())]
            .map(|(name, value)| (name.to_string(), Value::string(value)));
        moqui_core::service::sync(
            "org.moqui.devaide.WorktreeServices.create#Worktree",
            &parameters.into_iter().collect(),
        )
        .unwrap()
    };
    let worktree = std::path::PathBuf::from(made.get("location").map(to_plain_string).unwrap());
    let spec = worktree.join("test/Site.spec.js");
    std::fs::write(&spec, "spec({})\n// the session's\n").unwrap();
    let specs = || {
        calls(&[(
            "run_specs".to_string(),
            json!({"component": "my-site", "specs": ["Site"]}),
        )])
    };
    let go = |mode: Mode| {
        let replies = vec![specs(), Reply::text("Done.")];
        running_in(factory, mode, Some(conversation.clone()), replies)
    };
    let approve = |run_id: &str| {
        let approval = ScriptedApproval {
            kind: "approve".to_string(),
            ..ScriptedApproval::default()
        };
        let applied = answer_approval(factory, run_id, "EX_JOHN_DOE", &approval);
        assert_eq!(applied, ApprovalApplied::Applied);
        assert_eq!(run::wait_for(factory, run_id, WAIT).unwrap(), RunState::Completed);
        fake::requests(crate::plan_mode::ENDPOINT).last().unwrap().to_string()
    };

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
