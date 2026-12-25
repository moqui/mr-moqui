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
//! The actions of `vcs` that go between a session's worktrees and their main trees (docs/tools/Dev-AIDE.md, Dev Assist):
//! `worktree` makes one of a root, on a new branch; `merge_main` merges the main tree's branch into it, whose conflict stays
//! there; and `land` merges the branches of all the session's worktrees into their main trees ([`super::landing`]), which the
//! user decides in every mode. Nothing here is pushed.

// hemp: dev-aide:process/LandWorktree
use std::sync::Mutex;

use moqui_core::context::ExecutionContext;
use moqui_lib::object::{to_plain_string, Value};
use moqui_llm::approval::{self, ActPlace, ApprovalRequest, ChangeRow, PreviewMode, Requested, TargetKind};
use moqui_llm::run::context::TurnContext;
use moqui_llm::tools::format::ToolError;
use moqui_llm::tools::{title, Classification, ToolOutcome};
use serde_json::{json, Value as Json};

use super::landing::card::{self, SpecRun, Specs};
use super::landing::{self, Landing, NotMade, Pair, Tree};
use super::{act_place, arg, session_context, unjudged};
use crate::container_run::agent::Limits;
use crate::container_run::session::{Session, Unbuilt};
use crate::git::Mode;
use crate::tier::Tier;
use crate::vcs::{audit_git, author_env};
use crate::workspace::Context;

/// The most spec runs a card has, and components whose tree is made out to find them.
const RUNS: usize = 50;
const COMPONENTS: usize = 8;
/// The most kept runs that are read.
const ROWS: i64 = 500;
/// The most characters of a merge's message.
const MESSAGE_CHARS: usize = 4_000;

fn fault(why: impl ToString) -> ToolError {
    ToolError::new("git", why.to_string())
}

/// The conversation of the call, which worktrees belong to.
fn conversation(ctx: &TurnContext<'_>) -> Result<String, ToolError> {
    ctx.run.map(|run| run.conversation_id.clone()).ok_or_else(|| {
        ToolError::new(
            "no_conversation",
            "A worktree belongs to a conversation, and there is none here.",
        )
    })
}

pub(super) fn ask(ctx: &mut TurnContext<'_>, request: &ApprovalRequest) -> ToolOutcome {
    match approval::request(ctx, request) {
        Requested::Pause(pause) => ToolOutcome::Pause(pause),
        Requested::Approved(grant) => super::vcs::approved(ctx, &grant.approval_id, &request.args),
        Requested::Refused(why) | Requested::Denied(why) => ToolOutcome::Failed(why),
    }
}

/// What a person, or Auto-approve's judge, is told of the programs that git runs with an act.
pub(super) fn with_runs(request: &mut ApprovalRequest, runs: &[String], worktrees: Json) {
    if runs.is_empty() {
        return;
    }
    request.facts["runsOnThisMachine"] = json!(runs);
    request.facts["worktrees"] = worktrees;
    request.changes.push(ChangeRow {
        field: "gitRuns".into(),
        label: "Git runs on this machine".into(),
        proposed: runs.join(", "),
        ..ChangeRow::default()
    });
}

// ---- worktree ----

/// Ask to make a worktree of the root `args` name for the conversation.
pub(super) fn worktree(ctx: &mut TurnContext<'_>, args: &Json) -> Result<ToolOutcome, ToolError> {
    let context = session_context(ctx, Tier::Extend)?;
    conversation(ctx)?;
    let id = arg(args, "root").unwrap_or_default();
    let root = context
        .root(id)
        .map_err(|why| ToolError::new("no_root", why.to_string()))?;
    let own = |main: &str| context.redirect.iter().find(|(of, _)| of == main);
    if let Some((main, worktree)) = own(&root.id).or_else(|| own(root.worktree_of.as_deref().unwrap_or_default())) {
        return Ok(super::json(&json!({"rootId": worktree, "mainRootId": main,
            "note": format!("This conversation has a worktree of {main} already: its file and git tools work there.")})));
    }
    if root.worktree_of.is_some() {
        return Err(ToolError::new(
            "not_this_session",
            format!("{} is a worktree of another session.", root.label),
        ));
    }
    let branch = arg(args, "branch").unwrap_or_default();
    let (place, runs) = act_place::of_new_worktree(&context, root);
    let mut request = ApprovalRequest {
        place,
        target_kind: TargetKind::Tool,
        target_name: format!("git worktree of {}", root.label),
        classification: Classification::Write,
        args: json!({"action": "worktree", "root": root.id, "branch": branch}),
        summary: format!(
            "Make a worktree of {} for this conversation, on a new branch{}",
            root.label,
            if branch.is_empty() {
                String::new()
            } else {
                format!(" {branch}")
            }
        ),
        preview: PreviewMode::None,
        facts: json!({}),
        ..ApprovalRequest::default()
    };
    with_runs(&mut request, &runs, unjudged::facts(ctx, &context));
    Ok(ask(ctx, &request))
}

/// Make the worktree that was approved.
pub(super) fn make_worktree(ctx: &TurnContext<'_>, args: &Json) -> Result<Json, ToolError> {
    let root = args["root"].as_str().unwrap_or_default();
    let mut made = super::vcs::call(
        "org.moqui.devaide.WorktreeServices.create#Worktree",
        &[
            ("rootId", root.to_string()),
            ("conversationId", conversation(ctx)?),
            ("branch", args["branch"].as_str().unwrap_or_default().to_string()),
            ("newBranch", "true".to_string()),
        ],
    )?;
    let context = session_context(ctx, Tier::Extend)?;
    let left = context.root(root).ok().and_then(|main| {
        let status = context.git().status(&main.path, &["--untracked-files=all"]).ok()?;
        (!status.entries.is_empty()).then_some(status.entries.len())
    });
    if let Some(count) = left {
        made["notInIt"] = json!(format!(
            "{} of the main tree with changes that are not committed: the worktree begins at its last commit",
            title::counted(count, "file")
        ));
    }
    made["mainRootId"] = json!(root);
    Ok(made)
}

// ---- merge_main ----

/// What `merge_main` merges: the worktree, its branch, and the main tree's branch and commit.
struct Update {
    from: Tree,
    branch: String,
    branch_head: String,
    on: String,
    head: String,
}

impl Update {
    fn args(&self) -> Json {
        json!({"action": "merge_main", "root": self.from.id, "into": self.branch, "intoHead": self.branch_head,
            "branch": self.on, "head": self.head})
    }
}

/// The main tree's branch as the worktree that `root` names would take it, `None` when it has all of it.
fn update_of(context: &Context, root: &str) -> Result<Option<Update>, ToolError> {
    let id = super::session_root(context, root)?;
    let worktree = context.root(&id).map_err(fault)?;
    super::owned(context, worktree)?;
    let Some(main) = worktree.worktree_of.as_deref() else {
        return Err(ToolError::new(
            "no_worktree",
            format!("This conversation has no worktree of {}.", worktree.label),
        ));
    };
    if context.tier == Tier::Extend && worktree.upstream {
        return Err(ToolError::new(
            "not_allowed",
            format!(
                "{} is upstream; the extend tier merges only in site components.",
                worktree.label
            ),
        ));
    }
    // a worker's comes from its manager's worktree, which it began from and which its work lands in
    let main = if context.worker {
        let of_manager = context.manager.iter().find(|(of, _)| of == main);
        let (_, tree) = of_manager.ok_or_else(|| {
            ToolError::new(
                "no_worktree",
                format!("The agent that gave you this task has no worktree of {main} now: there is nothing to merge."),
            )
        })?;
        context.root(tree).map_err(fault)?
    } else {
        context.root(main).map_err(fault)?
    };
    let git = context.git();
    let (from, into) = (Tree::from(worktree), Tree::from(main));
    let branch = landing::branch_of(&git, &from)?;
    landing::all_committed(&git, &from)?;
    let on = git
        .read(&into.dir, &["symbolic-ref", "--short", "-q", "HEAD"])
        .map_or_else(|_| "HEAD".to_string(), |name| name.trim().to_string());
    let (branch_head, head) = (landing::commit_of(&git, &from)?, landing::commit_of(&git, &into)?);
    let has = git
        .run(
            &from.dir,
            Mode::Read,
            &["merge-base", "--is-ancestor", &head, &branch_head],
            &[],
            None,
        )
        .map_err(fault)?
        .success();
    Ok((!has).then_some(Update {
        from,
        branch,
        branch_head,
        on,
        head,
    }))
}

pub(super) fn merge_main(ctx: &mut TurnContext<'_>, args: &Json) -> Result<ToolOutcome, ToolError> {
    let context = session_context(ctx, Tier::Extend)?;
    let Some(update) = update_of(&context, arg(args, "root").unwrap_or_default())? else {
        return Ok(ToolOutcome::text(
            "The worktree has all that its main tree has committed, so there is nothing to merge.",
        ));
    };
    let git = context.git();
    let range = format!("{}..{}", update.branch_head, update.head);
    let count = git
        .read(&update.from.dir, &["rev-list", "--count", &range])
        .ok()
        .and_then(|count| count.trim().parse().ok())
        .unwrap_or(0);
    let root = context.root(&update.from.id).map_err(fault)?;
    let (place, runs) = act_place::of_merge(&context, root);
    let mut request = ApprovalRequest {
        place,
        target_kind: TargetKind::Tool,
        target_name: format!("git merge in {}", update.from.label),
        classification: Classification::Write,
        args: update.args(),
        summary: format!(
            "Merge {} of {} {} into {} in the worktree",
            title::counted(count, "commit"),
            if context.worker {
                "the manager's"
            } else {
                "the main tree's"
            },
            update.on,
            update.branch
        ),
        preview: PreviewMode::None,
        facts: json!({}),
        ..ApprovalRequest::default()
    };
    with_runs(&mut request, &runs, unjudged::facts(ctx, &context));
    Ok(ask(ctx, &request))
}

/// Merge what was approved into the worktree. A conflict is left there to be solved.
pub(super) fn make_merge_main(ctx: &TurnContext<'_>, approval_id: &str, args: &Json) -> Result<Json, ToolError> {
    let context = session_context(ctx, Tier::Extend)?;
    let moved = || {
        ToolError::new(
            "moved",
            "A commit was made on one side meanwhile, so nothing was merged.",
        )
        .hint("Call it again.")
    };
    let update = update_of(&context, args["root"].as_str().unwrap_or_default())?.ok_or_else(moved)?;
    if update.args() != *args {
        return Err(moved());
    }
    let git = context.git();
    let message = format!("Merge {} into {}", update.on, update.branch);
    let mut given = vec![
        "merge",
        "--ff",
        "--commit",
        "--no-squash",
        "--no-autostash",
        "--no-edit",
        "-m",
        &message,
    ];
    // a signature is its owner's word for the commit
    if !approval::decided_by_person(approval_id) {
        given.push("--no-gpg-sign");
    }
    given.push(&update.head);
    let dir = &update.from.dir;
    let env = author_env(&context);
    let out = git.run(dir, Mode::Write, &given, &env, None).map_err(fault)?;
    let root = context.root(&update.from.id).map_err(fault)?;
    audit_git(
        &context,
        root,
        "merge-main",
        json!({"branch": update.on, "head": update.head, "ok": out.success()}),
    );
    if out.success() {
        return Ok(
            json!({"merged": update.on, "commit": landing::commit_of(&git, &update.from)?,
            "next": "Run the specs again: the tree is another one now."}),
        );
    }
    let status = git.status(dir, &[]).map_err(fault)?;
    let conflicts: Vec<&str> = status
        .entries
        .iter()
        .filter(|entry| entry.conflicted)
        .map(|entry| entry.path.as_str())
        .collect();
    if !conflicts.is_empty() {
        return Ok(json!({"merged": false, "conflicts": conflicts,
            "next": "The conflict is in the worktree alone. Solve each file there with propose_edit (no line with <<<<<<<, \
                     ======= or >>>>>>> stays), commit the files by name, which ends the merge, and run the specs again."}));
    }
    if landing::half_done(&git, dir).is_some() {
        let _ = git.run(dir, Mode::Write, &["merge", "--abort"], &[], None);
    }
    // it was all committed before, and a merge that is not made moves no branch
    let kept = format!("The work is still committed on {}.", update.branch);
    if let Some(why) = crate::identity::refusal(&git, dir, &env, &out, &kept, "try again") {
        return Err(ToolError::new("git", format!("Not merged: {why}")));
    }
    Err(ToolError::new(
        "git",
        format!("git merge: {}", format!("{}{}", out.stdout, out.stderr).trim()),
    ))
}

// ---- land ----

/// One landing at a time: what was looked at is what is merged.
static LANDING: Mutex<()> = Mutex::new(());

/// What lands, with the message of each merge commit.
pub(super) struct Landings {
    pub all: Vec<Landing>,
    messages: Vec<String>,
}

impl Landings {
    /// Those with commits to land, with their messages.
    fn lands(&self) -> Vec<(&Landing, &str)> {
        let each = self.all.iter().zip(&self.messages);
        each.filter(|(one, _)| one.lands())
            .map(|(one, message)| (one, message.as_str()))
            .collect()
    }

    /// What an approval is for: the commits, the trees, the messages and what git runs.
    fn args(&self) -> Json {
        let held: Vec<Json> = self.lands().iter().map(|(one, message)| one.held(message)).collect();
        json!({"action": "land", "repositories": held})
    }
}

/// Work out the landing of every worktree of the session in its main tree, with `written` as the message of the merges.
pub(super) fn look(context: &Context, written: &str) -> Result<Landings, ToolError> {
    let mut pairs = Vec::new();
    for (main, worktree) in &context.redirect {
        pairs.push(Pair {
            from: Tree::from(context.root(worktree).map_err(fault)?),
            into: Tree::from(context.root(main).map_err(fault)?),
        });
    }
    if pairs.is_empty() {
        return Err(ToolError::new(
            "no_worktree",
            "This conversation has no worktree, so there is nothing to land: its changes are in the main tree.",
        ));
    }
    let all = landing::look(&context.git(), Some(&context.facade), &pairs)?;
    let messages = all
        .iter()
        .map(|one| match written {
            "" => format!("Merge branch '{}'", one.branch),
            written => written.to_string(),
        })
        .collect();
    Ok(Landings { all, messages })
}

/// The message that `args` give the merges: a summary with a body, or none.
fn message_of(args: &Json) -> String {
    let message = match (arg(args, "summary"), arg(args, "body")) {
        (Some(summary), Some(body)) => format!("{summary}\n\n{body}"),
        (Some(text), None) | (None, Some(text)) => text.to_string(),
        (None, None) => String::new(),
    };
    message.chars().filter(|ch| *ch != '\0').take(MESSAGE_CHARS).collect()
}

pub(super) fn land(ctx: &mut TurnContext<'_>, args: &Json) -> Result<ToolOutcome, ToolError> {
    // as merge#Branch
    let context = session_context(ctx, Tier::Full)?;
    for (_, worktree) in &context.redirect {
        super::owned(&context, context.root(worktree).map_err(fault)?)?;
    }
    let conversation = conversation(ctx)?;
    if let Some(root) = arg(args, "root") {
        let id = super::session_root(&context, root)?;
        if !context.redirect.iter().any(|(_, worktree)| *worktree == id) {
            return Err(ToolError::new(
                "no_worktree",
                format!("This conversation has no worktree of {root}, so nothing of it lands."),
            ));
        }
        if context.redirect.len() > 1 {
            return Err(ToolError::new(
                "bad_arguments",
                format!("The worktrees of a conversation land together, not {root} alone: call land with no root."),
            ));
        }
    }
    let landings = look(&context, &message_of(args))?;
    let lands = landings.lands();
    if lands.is_empty() {
        return Ok(ToolOutcome::text(
            "There is nothing to land: the main tree has every commit of the worktree's branch.",
        ));
    }
    let mut specs = specs_of(&context, &ctx.user.user_id, &conversation, &landings.all);
    specs
        .notes
        .extend(super::workers::taken_notes(&context, &ctx.user.user_id, &conversation));
    let each: Vec<&Landing> = lands.iter().map(|(one, _)| *one).collect();
    let labels: Vec<String> = each.iter().map(|one| one.pair.into.label.clone()).collect();
    let request = ApprovalRequest {
        target_kind: TargetKind::Landing,
        target_name: format!("landing in {}", labels.join(", ")),
        classification: Classification::Write,
        args: landings.args(),
        summary: format!("Land {}", landing::told(&each)),
        changes: card::rows(&lands, &specs),
        snapshot: card::whole(&lands, &specs),
        preview: PreviewMode::None,
        place: ActPlace::Live,
        always_asks: true,
        asks: Some("it lands in the main tree, which this server runs".into()),
        ..ApprovalRequest::default()
    };
    Ok(match approval::request(ctx, &request) {
        Requested::Pause(pause) => ToolOutcome::Pause(pause),
        Requested::Approved(grant) => landed(ctx, &grant.approval_id, &request.args),
        Requested::Refused(why) | Requested::Denied(why) => ToolOutcome::Failed(why),
    })
}

/// Carry out the landing `args` that was approved: worked out anew, it is still that one, or nothing is done.
pub(super) fn landed(ctx: &mut TurnContext<'_>, approval_id: &str, args: &Json) -> ToolOutcome {
    let _one = moqui_lib::sync::lock(&LANDING);
    let written = args["repositories"][0]["message"].as_str().unwrap_or_default();
    let now = session_context(ctx, Tier::Full).and_then(|context| {
        let found = look(&context, written)?;
        Ok((context, found))
    });
    let (context, mut landings) = match now {
        Ok(now) => now,
        Err(error) => {
            approval::not_run(ctx, approval_id, &error.instruction);
            return error.outcome();
        }
    };
    // a message of git's own words names the branch of each
    for (at, message) in landings.messages.iter_mut().enumerate() {
        let root = &landings.all[at].pair.into.id;
        let held = args["repositories"].as_array().into_iter().flatten();
        let mut held = held.filter(|one| one["root"] == json!(root));
        if let Some(said) = held.next().and_then(|one| one["message"].as_str()) {
            *message = said.to_string();
        }
    }
    let same = |key: &str| {
        let of = |args: &Json| -> Vec<Json> {
            let each = args["repositories"].as_array().into_iter().flatten();
            each.map(|one| one[key].clone()).collect()
        };
        of(&landings.args()) == of(args)
    };
    if !["root", "into", "head", "branch", "branchHead", "tree"]
        .iter()
        .all(|key| same(key))
    {
        let why = "A commit was made meanwhile, on the branch or where it lands, so it is not what was shown and nothing was \
                   merged.";
        approval::conflict(ctx, approval_id, &json!([why]));
        return ToolError::new("moved", why)
            .hint("Call land again: the user is shown what it is now.")
            .outcome();
    }
    if let Err(why) = approval::begin(ctx, approval_id, &landings.args()) {
        return ToolOutcome::text(why);
    }
    let _lifted = moqui_core::entity::fence::lift();
    let answer = merge_all(&context, approval_id, &landings);
    let ok = answer["failed"].is_null();
    approval::finish(ctx, approval_id, ok, &answer);
    if ok {
        super::json(&answer)
    } else {
        ToolOutcome::Failed(answer.to_string())
    }
}

/// Make each merge, until one is not made, and reload what they changed: what landed, and what did not and is left to do.
fn merge_all(context: &Context, approval_id: &str, landings: &Landings) -> Json {
    let git = context.git();
    let env = author_env(context);
    let lands = landings.lands();
    let mut made: Vec<(&Landing, String)> = Vec::new();
    let mut failed: Option<(&Landing, NotMade)> = None;
    for (one, message) in &lands {
        let result = one.make(&git, &env, message, approval::decided_by_person(approval_id));
        if let Ok(main) = context.root(&one.pair.into.id) {
            let mut detail = one.held(message);
            detail["approvalId"] = json!(approval_id);
            detail["commit"] = json!(result.as_ref().ok());
            detail["error"] = json!(result.as_ref().err().map(|not| &not.why));
            audit_git(context, main, "land", detail);
        }
        match result {
            Ok(commit) => made.push((one, commit)),
            Err(not) => {
                failed = Some((one, not));
                break;
            }
        }
    }
    let mut answer = json!({
        "landed": made.iter().map(|(one, commit)| json!({"root": one.pair.into.id, "on": one.on, "commit": commit,
            "files": one.files.len()})).collect::<Vec<_>>(),
    });
    if let Some((one, not)) = &failed {
        let rest: Vec<&str> = lands
            .iter()
            .skip(made.len())
            .map(|(one, _)| one.pair.into.label.as_str())
            .collect();
        let state = match &not.left {
            Some(left) if left.is_empty() => "It is as it was.".to_string(),
            Some(left) => format!(
                "These files there are not as they are committed, by the user's edit or by what git left: {}. Tell the user to \
                 look at git status there before anything else.",
                landing::named(left)
            ),
            None => "Tell the user to look at git status there before anything else.".to_string(),
        };
        answer["failed"] = json!(format!("{} was not merged: {} {state}", one.pair.into.label, not.why));
        answer["notLanded"] = json!(rest);
        let next = if made.is_empty() {
            "Nothing has landed. Tell the user why."
        } else {
            "Only a part has landed, and it stays: tell the user which, and what keeps the rest. Land again when that is solved."
        };
        answer["next"] = json!(crate::identity::next(&not.why, next));
    }
    if !made.is_empty() {
        answer["reload"] = reload(context, &made);
        answer["worktree"] = json!(
            "This conversation's worktree stays, and its tools go on working in it. vcs merge_main brings the merge commit into \
             it before the next work."
        );
    }
    answer
}

/// Reload what `made` changed, as after a pull: what the model needs of the report.
fn reload(context: &Context, made: &[(&Landing, String)]) -> Json {
    let changed: Vec<std::path::PathBuf> = made
        .iter()
        .flat_map(|(one, _)| one.files.iter().map(|file| one.pair.into.dir.join(&file.path)))
        .collect();
    let (report, out) = crate::vcs::reload_changed(context, &changed);
    let problems: Vec<Json> = report
        .files
        .iter()
        .flat_map(|file| &file.problems)
        .take(20)
        .map(|problem| serde_json::to_value(problem).unwrap_or_default())
        .collect();
    let count = |key: &str| out.get(key).map(moqui_lib::json::to_json).unwrap_or_default();
    json!({
        "files": report.files.len(), "problems": problems, "restartNeeded": report.restart, "rebuildNeeded": report.rebuild,
        "extensionsAffected": count("extensionsAffected"), "hempLinksAffected": count("hempLinksAffected"),
    })
}

/// The specs of `conversation` that ran on exactly the tree that `landings` give, by the hash each run was kept with
/// (`moqui.dev.DevAideSpecRun`), and what is to be said where there are none.
pub(super) fn specs_of(context: &Context, user: &str, conversation: &str, landings: &[Landing]) -> Specs {
    let mut specs = Specs::default();
    let rows = match spec_rows(context, user, conversation) {
        Ok(rows) => rows,
        Err(why) => {
            specs.notes.push(format!("Which specs ran could not be read: {why}"));
            return specs;
        }
    };
    let none = "No specs ran on exactly what lands";
    if let Some(behind) = landings.iter().find(|one| !one.as_tested) {
        specs.notes.push(format!(
            "{none}: {} of {} has commits that the worktree has not",
            behind.on, behind.pair.into.label
        ));
        return specs;
    }
    let session = match Session::of(context) {
        Ok(session) => session,
        Err(why) => {
            specs.notes.push(format!("{none} that is known of: {why}"));
            return specs;
        }
    };
    let git = context.git();
    let most = Limits::of(&context.settings).disk_bytes();
    /// The tree a run for a component is given now: its hash, whether it holds anything that lands, and what of it not.
    struct Now {
        hash: String,
        holds: bool,
        without: Vec<String>,
    }
    let mut trees: Vec<(String, Option<Now>)> = Vec::new();
    let (mut others, mut elsewhere, mut not_looked, mut earlier) = (0, 0, 0, 0);
    // what the whole tree's `moqui` is built from now: a run's spec hash covers only the components its specs need
    let mut built_now: Option<Option<String>> = None;
    for row in &rows {
        let component = &row.run.component;
        if !trees.iter().any(|(name, _)| name == component) {
            if trees.len() == COMPONENTS {
                not_looked += 1;
                continue;
            }
            let now = match session.look_for(&git, component, most) {
                Ok((hash, made)) => {
                    let dirs: Vec<_> = made.worktrees.into_iter().map(|there| there.dir).collect();
                    let (holds, without) = landing::held_in(landings, &dirs);
                    Some(Now { hash, holds, without })
                }
                Err(why) => {
                    let told =
                        format!("The tree of {component} could not be looked at, so its runs are not named: {why}");
                    specs.notes.push(told);
                    None
                }
            };
            trees.push((component.clone(), now));
        }
        let now = trees.iter().find(|(name, _)| name == component);
        let Some(now) = now.and_then(|(_, now)| now.as_ref()) else {
            continue;
        };
        if now.hash != row.tree {
            others += 1;
        } else if !now.holds {
            elsewhere += 1;
        } else {
            let mut run = SpecRun {
                without: now.without.clone(),
                ..row.run.clone()
            };
            if run.clean {
                let now = built_now
                    .get_or_insert_with(|| session.moqui_hash(&git, context.settings.agent_build.disk_bytes()).ok());
                if now.as_deref() != Some(row.built.as_str()) {
                    (run.clean, run.earlier_clean) = (false, true);
                    earlier += 1;
                }
            }
            specs.runs.push(run);
        }
    }
    // the newest first in each
    specs.runs.sort_by_key(|run| run.passed);
    if specs.runs.len() > RUNS {
        let rest = specs.runs.split_off(RUNS);
        let failed = rest.iter().filter(|run| !run.passed).count();
        specs.notes.push(format!(
            "{} more runs on it are not named, {failed} of them FAILED",
            rest.len()
        ));
    }
    let mut left_out = |count: usize, why: &str| {
        if count > 0 {
            specs
                .notes
                .push(format!("{} not counted: {why}", title::counted(count, "run")));
        }
    };
    left_out(others, "on another state of the files");
    left_out(elsewhere, "of specs whose tree holds nothing of what lands");
    left_out(not_looked, "of more components than are looked at");
    if earlier > 0 {
        specs.notes.push(format!(
            "{} on a clean build of an earlier state of the Rust code, which they say nothing of: a file that moqui is built \
             from is not as it was built then, in this tree or in another component's",
            title::counted(earlier, "run")
        ));
    }
    if i64::try_from(rows.len()) == Ok(ROWS) {
        specs.notes.push(format!(
            "Runs before the last {ROWS} of this conversation are not looked at"
        ));
    }
    if specs.runs.is_empty() {
        specs.notes.insert(0, none.to_string());
    } else {
        match session.worktree_changes(&git, most) {
            Ok(changed) => specs.notes.extend(specs.old_moqui(Unbuilt::in_worktrees(&changed))),
            Err(why) => specs
                .notes
                .push(format!("Whether moqui is built from what lands is not known: {why}")),
        }
    }
    specs
}

/// A kept spec run with the hash of the tree it was given, and for a clean build's the hash of the files its `moqui` was built
/// from.
pub(super) struct Kept {
    pub run: SpecRun,
    pub tree: String,
    pub built: String,
}

/// The spec runs kept for `conversation`, the newest first.
pub(super) fn spec_rows(
    context: &Context,
    user: &str,
    conversation: &str,
) -> Result<Vec<Kept>, moqui_lib::error::Error> {
    let find = || {
        context
            .facade
            .find(super::specs::SPEC_RUN)?
            .eq("conversationId", Value::string(conversation))
            .eq("userId", Value::string(user))
            .order_by("ranDate", true)
            .limit(ROWS)
            .disable_authz()
            .list()
    };
    let rows = ExecutionContext::with_current(|ec| {
        let _authz = ec.disable_authz();
        find()
    })
    .unwrap_or_else(|| Err(moqui_lib::error::Error::new("no request is in progress")))?;
    let each = rows.iter().map(|row| {
        let text = |field: &str| row.get(field).map(to_plain_string).unwrap_or_default();
        Kept {
            run: SpecRun {
                component: text("componentName"),
                specs: text("specNames"),
                feature: landing::plain(&text("featureText")),
                passed: text("passed") == "Y",
                result: landing::plain(&text("resultText")),
                ran: text("ranDate"),
                // what is not known to be the server's is no evidence
                worker: text("workerAgentId"),
                agents_moqui: ![super::specs::OF_SERVER, super::specs::OF_CLEAN].contains(&text("moquiOf").as_str()),
                clean: text("moquiOf") == super::specs::OF_CLEAN,
                earlier_clean: false,
                without: Vec::new(),
            },
            tree: text("treeHash"),
            built: text("moquiHash"),
        }
    });
    Ok(each.collect())
}
