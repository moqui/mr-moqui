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
//! The action `worktree` of `vcs` (docs/tools/Dev-AIDE.md, Dev Assist): a worktree of a root for the conversation, on a new
//! branch.

use moqui_llm::approval::{self, ApprovalRequest, ChangeRow, PreviewMode, Requested, TargetKind};
use moqui_llm::run::context::TurnContext;
use moqui_llm::tools::format::ToolError;
use moqui_llm::tools::{title, Classification, ToolOutcome};
use serde_json::{json, Value as Json};

use super::{act_place, arg, session_context, unjudged};
use crate::tier::Tier;

/// The conversation of the call, which worktrees belong to.
fn conversation(ctx: &TurnContext<'_>) -> Result<String, ToolError> {
    ctx.run.map(|run| run.conversation_id.clone()).ok_or_else(|| {
        ToolError::new(
            "no_conversation",
            "A worktree belongs to a conversation, and there is none here.",
        )
    })
}

fn ask(ctx: &mut TurnContext<'_>, request: &ApprovalRequest) -> ToolOutcome {
    match approval::request(ctx, request) {
        Requested::Pause(pause) => ToolOutcome::Pause(pause),
        Requested::Approved(grant) => super::vcs::approved(ctx, &grant.approval_id, &request.args),
        Requested::Refused(why) | Requested::Denied(why) => ToolOutcome::Failed(why),
    }
}

/// What a person, or Auto-approve's judge, is told of the programs that git runs with an act.
fn with_runs(request: &mut ApprovalRequest, runs: &[String], worktrees: Json) {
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
