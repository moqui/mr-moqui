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

//! `propose_edit` (plans/archive/design-dev-aide.md 13.2 and 13.3, WRITE): the one write path of every agent edit (D11). A
//! change set of files, each by operations of the lossless XML layer, by exact text replacements, or as a whole new
//! text, is checked first (an error comes back to the model with its rule and skill section, and nothing is
//! proposed; an edit of an upstream component while the lock is on is such an error, D17), then becomes an approval of
//! kind `file`: the card reads the change as artifacts with Preview, Accept all, Review and Reject. Accept writes each
//! file through the save pipeline when it is still at its base, or when the change still applies to what it is now (a
//! three-way merge by the change's own operations); Review hands the change set to the Workspace's editor, whose save
//! resolves it with what the user did. A change set that stays in the session's own worktree is not live, so Auto-approve lets it
//! through unjudged ([`act_place`]).

// hemp: dev-aide:outline/Sessions
use std::collections::BTreeMap;

use moqui_core::context::ExecutionContext;
use moqui_core::service::call::{sync_checked, CallOptions};
use moqui_devkit::index::{self, extract};
use moqui_devkit::{Problem, Severity};
use moqui_lib::node::MNode;
use moqui_lib::object::{to_plain_string, Value};
use moqui_llm::approval::{
    self, auto, mode, ActPlace, ApprovalRequest, ChangeRow, HandoffTarget, PreviewMode, Requested, Resumed, TargetKind,
};
use moqui_llm::run::context::TurnContext;
use moqui_llm::tools::format::ToolError;
use moqui_llm::tools::schema::{object, Property};
use moqui_llm::tools::{caps, title, AgentTool, Classification, Pause, ToolInput, ToolOutcome, ToolSpec};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};

use super::card_parts::{self, Change, Part};
use super::check::{problems_of, upstream_problem};
use super::{act_place, plan_files};
use super::{file, owned, session_context, NamedFile};
use crate::hemp::changes::FileChange as HempChange;
use crate::hemp::pins::{self, LinkPin, Roots};
use crate::tier::Tier;
use crate::workspace::{remove_path, save_text, sha256, Context};

/// The skill that unlocks the tool, as `openui-lang` unlocks `write_ui`.
pub const SKILL: &str = "moqui-dev";

/// The arguments of a change set, as the approval binds them.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeSet {
    /// One line: what the change does.
    #[serde(default)]
    pub summary: String,
    /// `extend` (the default: the site component's extensions) or `in-place`.
    #[serde(default)]
    pub target: String,
    pub files: Vec<FileChange>,
}

/// One file of a change set.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileChange {
    /// `component://<component>/<path>`, or `root:path`.
    pub file: String,
    /// The hash of the file as it was proposed against; empty for a file the change makes.
    #[serde(default)]
    pub base_hash: String,
    /// Operations of the lossless XML layer (`moqui_lib::xml_edit::Op`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ops: Vec<moqui_lib::xml_edit::Op>,
    /// Exact replacements: each `old` must be in the text once.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub edits: Vec<TextEdit>,
    /// The whole text: a new file, or the file replaced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The file is deleted: one file, never a folder, and with no other change of it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub delete: bool,
    /// Shapes drawn on a board, or changes of it, as the tools of a whiteboard take them: the server makes the file's whole
    /// text of them as it is proposed ([`draw_board`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board: Option<Json>,
    /// What that does, in words, for the card: the server's, whatever the call gives.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawn: Option<String>,
    /// The pins of the links to activities that it adds to a HEMP file (`crate::hemp::pins`), made before the approval is
    /// asked for, so that what is approved is what is written: the server's, whatever the call gives.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<LinkPin>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TextEdit {
    pub old: String,
    pub new: String,
}

impl FileChange {
    /// Why this change may not be written over `current` (the file now, `None` when it is not there): its whole text
    /// proposed against a version the file is no longer at, or a new file there now. Operations and replacements
    /// apply to the file as it is, the three-way merge of 13.3. Read at Accept, once the approval bound the base.
    #[must_use]
    pub fn stale_over(&self, current: Option<&str>, shown: &str) -> Option<String> {
        match (&self.text, current) {
            (Some(_), Some(_)) if self.base_hash.is_empty() => Some(format!("{shown} was made since the proposal")),
            (Some(_), Some(now)) if sha256(now.as_bytes()) != self.base_hash => Some(format!(
                "{shown} changed since the proposal, which replaces its whole text"
            )),
            _ => None,
        }
    }

    /// The file's text after this change, from `current` (the file now, `None` when it is not there).
    ///
    /// # Errors
    ///
    /// Returns why the change does not apply: an operation that names no element, an `old` text not there once, a
    /// file not there with no whole text.
    pub fn apply(&self, current: Option<&str>) -> Result<String, String> {
        let mut text = match (&self.text, current) {
            (Some(text), _) => text.clone(),
            (None, Some(current)) => current.to_string(),
            (None, None) => return Err(format!("{} is not there: give its whole text", self.file)),
        };
        if !self.ops.is_empty() {
            text = moqui_lib::xml_edit::apply(&text, &self.ops)
                .map_err(|err| format!("{}: {err}", self.file))?
                .text;
        }
        for edit in &self.edits {
            match text.matches(edit.old.as_str()).count() {
                1 => text = text.replacen(edit.old.as_str(), &edit.new, 1),
                0 => {
                    return Err(format!(
                        "{}: the text to replace is not there: {}",
                        self.file,
                        first_line(&edit.old)
                    ))
                }
                many => {
                    return Err(format!(
                        "{}: the text to replace is there {many} times; give more of it: {}",
                        self.file,
                        first_line(&edit.old)
                    ))
                }
            }
        }
        if !self.pins.is_empty() {
            text = pins::with_pins(&text, &self.pins).map_err(|err| format!("{}: {err}", self.file))?;
        }
        Ok(text)
    }
}

/// Give each file of `set` the pins of the links to activities that it adds; `prepared` is the set as read, which says
/// whether it must be read again for them.
fn pin_links(context: &Context, set: &mut ChangeSet, prepared: &[Prepared<'_>]) -> Result<bool, ToolError> {
    let changes: Vec<HempChange> = prepared
        .iter()
        .map(|file| {
            let (root, relative) = (&file.named.root.id, &file.named.relative);
            match &file.current {
                _ if file.deleted => HempChange::remove(root, relative, &file.deleted_hash, None),
                Some(current) => HempChange::update(root, relative, &sha256(current.as_bytes()), file.new_text.clone()),
                None => HempChange::create(root, relative, file.new_text.clone()),
            }
        })
        .collect();
    let found = pins::added(&Roots::new(context), &changes);
    for (at, pins) in &found {
        // `prepared` is in the order of the writes: a file of the set is found by its path
        for change in &mut set.files {
            if file(context, &change.file)?.path == prepared[*at].named.path {
                change.pins.clone_from(pins);
            }
        }
    }
    Ok(!found.is_empty())
}

fn first_line(text: &str) -> &str {
    text.trim().lines().next().unwrap_or("")
}

pub struct ProposeEditTool(ToolSpec);

impl Default for ProposeEditTool {
    fn default() -> Self {
        let mut spec = ToolSpec::new(
            "propose_edit",
            "Propose a change set of Moqui component files for the user to accept: each file by XML operations (ops: \
             set-attribute, insert, remove, move, replace, set-text, wrap, unwrap, each element by a path or selector), \
             by exact replacements (edits: old and new text, old there once), or by its whole text (a new file), or delete: true to delete it; \
             a board (.excalidraw) by board, never by its JSON. Extend \
             upstream components from the site component (extend-entity, screen-extend, seed data, ECA rules); every \
             file is checked first, and a problem comes back instead of a proposal. Needs the moqui-dev skill.",
            object(&[
                Property::required("summary", "string", "One line: what the change does"),
                Property::required(
                    "files",
                    "array",
                    "[{file: component://<component>/<path>, ops?: [...], edits?: [{old, new}], text?: whole text, delete?: true, \
                     board?: {items, links, frame} or {changes} as board_draw and board_change take them}]",
                ),
                Property::optional("target", "string", "extend (the default) or in-place"),
            ]),
            Classification::Write,
        )
        .needs(&[caps::DEV]);
        spec.may_pause = true;
        Self(spec)
    }
}

impl AgentTool for ProposeEditTool {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn title(&self, args: &Json) -> Option<String> {
        let files: Vec<String> = args
            .get("files")?
            .as_array()?
            .iter()
            .filter_map(|change| super::arg(change, "file"))
            .map(|file| title::file_name(file).to_string())
            .collect();
        (!files.is_empty()).then(|| format!("{}: {}", title::counted(files.len(), "file"), title::names(&files, 2)))
    }

    /// A plan's file ([`plan_files`]); any other change set is refused when it is proposed.
    fn plans(&self) -> bool {
        true
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
        if ctx.run.is_some() && moqui_llm::skills::loaded(ctx, SKILL).is_none() {
            return ToolError::new(
                "skill_required",
                format!("propose_edit needs the {SKILL} skill. Call skill with name \"{SKILL}\", then propose again."),
            )
            .outcome();
        }
        match propose(ctx, &args) {
            Ok(came) => came.outcome(),
            Err(error) => error.outcome(),
        }
    }

    fn resume(&self, ctx: &mut TurnContext<'_>, _args: Json, _input: &ToolInput) -> ToolOutcome {
        let view = match approval::for_call(ctx) {
            Ok(Some(view)) => view,
            Ok(None) => return ToolOutcome::Failed("the change set's approval is not there".into()),
            Err(error) => return ToolOutcome::Failed(error.to_string()),
        };
        match approval::resumed(&view) {
            Ok(Resumed::Approved) => write(ctx, &view.approval_id, &view.args, By::User).outcome(),
            Ok(Resumed::Done(text) | Resumed::HandedOff(text)) => ToolOutcome::text(text),
            Ok(Resumed::Waiting(pause)) => ToolOutcome::Pause(pause),
            Err(error) => ToolOutcome::Failed(error.to_string()),
        }
    }
}

/// Who let a change set through: the user on its card, Plan for its own file, or with no card Auto-approve, an Allow once
/// or a policy.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum By {
    User,
    Plan,
    Auto,
}

/// What a change set came to.
pub(super) enum Came {
    Pause(Pause),
    /// Nothing of it was asked for or written, in the server's words or those of who decided.
    Refused(String),
    /// Auto-approve denied it, with the judge's reason, which may say a name it read in the files.
    Denied(String),
    /// Nothing was proposed, for these problems of its files.
    Problems(Json),
    /// What was written: `said` names no file, and `named` is the rest, which does.
    Told {
        said: String,
        named: String,
    },
}

impl Came {
    fn outcome(self) -> ToolOutcome {
        match self {
            Came::Pause(pause) => ToolOutcome::Pause(pause),
            Came::Refused(why) | Came::Denied(why) => ToolOutcome::Failed(why),
            Came::Problems(problems) => super::json(&json!({
                "proposed": false,
                "instruction": "Nothing was proposed: fix these problems and propose again. Each names its rule and the \
                    skill section with it.",
                "problems": problems,
            })),
            Came::Told { said, named } => ToolOutcome::text(format!("{said} {named}").trim_end()),
        }
    }
}

/// A file of a change set, read and changed.
pub(crate) struct Prepared<'a> {
    pub named: NamedFile<'a>,
    pub current: Option<String>,
    /// Why the change may not be written over the file as it is now: its whole text proposed against a version the
    /// file is no longer at, or a new file that is there now. Operations and replacements apply to the file now.
    pub stale: Option<String>,
    pub new_text: String,
    /// The change is replacements of exact text, so its arguments show what they take from the file.
    pub by_edits: bool,
    /// The file is deleted; its new text is empty.
    pub deleted: bool,
    /// The hash of a deleted file as it was read, which the removal checks again; empty for any other.
    pub deleted_hash: String,
    pub kind: moqui_devkit::ArtifactKind,
    pub location: String,
    /// What is drawn on a board, in words.
    pub drawn: Option<String>,
}

/// Read each file of `set` and apply its change, in the order the reload wants (entities, services, ECA rules, screens).
pub(crate) fn prepare<'a>(context: &'a Context, set: &ChangeSet) -> Result<Vec<Prepared<'a>>, ToolError> {
    let mut prepared = Vec::with_capacity(set.files.len());
    for change in &set.files {
        let named = file(context, &change.file)?;
        let current = std::fs::read_to_string(&named.path).ok();
        let mut deleted_hash = String::new();
        let (stale, new_text) = if change.delete {
            let stale;
            (deleted_hash, stale) = deletion(context, change, &named)?;
            (stale, String::new())
        } else {
            let new_text = change
                .apply(current.as_deref())
                .map_err(|why| ToolError::new("does_not_apply", why))?;
            (change.stale_over(current.as_deref(), &named.shown), new_text)
        };
        let located = index::locate(&context.factory, &named.path);
        let kind = located
            .as_ref()
            .map_or(moqui_devkit::ArtifactKind::Other, |found| found.kind);
        let location = located.map_or_else(|| named.shown.clone(), |found| found.location);
        prepared.push(Prepared {
            named,
            current,
            stale,
            new_text,
            by_edits: !change.edits.is_empty(),
            deleted: change.delete,
            deleted_hash,
            kind,
            location,
            drawn: change.drawn.clone(),
        });
    }
    if let Some(twice) = prepared.iter().enumerate().find_map(|(at, file)| {
        let again = |other: &Prepared<'_>| other.named.path == file.named.path && (other.deleted || file.deleted);
        prepared[..at].iter().any(again).then_some(&file.named.shown)
    }) {
        return Err(ToolError::new(
            "bad_arguments",
            format!("{twice} is deleted and named again: a change set deletes a file or changes it."),
        ));
    }
    // a deletion last, so a file moved to a new name is there before the old one goes
    prepared.sort_by_key(|file| (file.deleted, order_of(file.kind)));
    Ok(prepared)
}

/// How the file of a board ends.
const BOARD: &str = ".excalidraw";

impl FileChange {
    /// What is drawn on a board, taken out of the change; None for a change of another file, or one that deletes a board.
    ///
    /// # Errors
    ///
    /// Says why not: a board's JSON is never the agent's to write, and what is drawn stands alone.
    fn take_board(&mut self) -> Result<Option<Json>, String> {
        self.drawn = None;
        let board = self.board.take();
        let written = self.text.is_some() || !self.edits.is_empty() || !self.ops.is_empty();
        match (self.file.ends_with(BOARD), &board) {
            (false, Some(_)) => Err(format!("{}: board is for a board's file ({BOARD})", self.file)),
            (true, None) if written => Err(format!(
                "{}: a board's JSON is not written by hand. Give board: {{items, links, frame}} to draw on it, or {{changes}}",
                self.file
            )),
            (true, Some(_)) if written || self.delete => Err(format!("{}: give board alone", self.file)),
            _ => Ok(board),
        }
    }
}

/// Make the whole text of a board's file of the shapes or changes `change` gives for it, by the rules of the whiteboard's
/// own tools.
fn draw_board(context: &Context, change: &mut FileChange) -> Result<(), ToolError> {
    let refused = |why: String| Err(ToolError::new("does_not_apply", why));
    let board = match change.take_board() {
        Ok(Some(board)) => board,
        Ok(None) => return Ok(()),
        Err(why) => return refused(why),
    };
    let named = file(context, &change.file)?;
    let current = std::fs::read_to_string(&named.path).unwrap_or_default();
    let parameters = BTreeMap::from([
        ("text".to_string(), Value::string(&current)),
        ("board".to_string(), moqui_lib::json::from_json(&board)),
    ]);
    let options = CallOptions {
        disable_authz: true,
        ..CallOptions::default()
    };
    let made = sync_checked(
        "org.moqui.devaide.BoardServices.make#HempBoardText",
        &parameters,
        &options,
    );
    ExecutionContext::with_current(|ec| ec.message().clear_errors());
    let made = match made {
        Ok(made) => made,
        Err(err) => return refused(format!("{}: {}", change.file, err.message())),
    };
    change.text = made.get("text").map(to_plain_string);
    change.drawn = made.get("words").map(to_plain_string);
    Ok(())
}

/// Whether `change` may delete the file `named`: one file that is there, with no other change of it, where it says (a
/// link would take what it leads to). Out: its hash now, and why it may not be deleted as it is now, changed since the
/// proposal.
fn deletion(
    context: &Context,
    change: &FileChange,
    named: &NamedFile<'_>,
) -> Result<(String, Option<String>), ToolError> {
    let refused = |why: &str| ToolError::new("does_not_apply", format!("{} {why}", named.shown));
    if !change.ops.is_empty() || !change.edits.is_empty() || change.text.is_some() {
        return Err(refused("is deleted or changed, not both: give delete alone"));
    }
    if named.path.is_dir() {
        return Err(refused("is a folder: a change set deletes files, each named"));
    }
    let straight = context
        .resolve(named.root, &named.relative)
        .is_ok_and(|resolved| resolved.real == named.relative);
    let Some(bytes) = std::fs::read(&named.path).ok().filter(|_| straight) else {
        return Err(refused("is not a file here, so there is nothing to delete"));
    };
    let now = sha256(&bytes);
    let stale = (!change.base_hash.is_empty() && now != change.base_hash)
        .then(|| format!("{} changed since the proposal, which deletes it", named.shown));
    Ok((now, stale))
}

fn order_of(kind: moqui_devkit::ArtifactKind) -> u8 {
    use moqui_devkit::ArtifactKind as Kind;
    match kind {
        Kind::Entity => 0,
        Kind::Data => 1,
        Kind::Service | Kind::Rest => 2,
        Kind::Seca | Kind::Eeca => 3,
        Kind::Screen | Kind::ScreenExtend => 4,
        _ => 5,
    }
}

fn propose(ctx: &mut TurnContext<'_>, args: &Json) -> Result<Came, ToolError> {
    let mut set = ChangeSet::deserialize(args).map_err(|err| {
        ToolError::new("bad_arguments", format!("The change set does not read: {err}"))
            .hint("files is a list of {file, ops | edits | text}.")
    })?;
    let context = session_context(ctx, Tier::Extend)?;
    if mode::planning(ctx) {
        for change in &mut set.files {
            let text = format!("{} {}", set.summary, change.text.as_deref().unwrap_or_default());
            if let Some(file) = plan_files::placed(ctx, &context, &change.file, &text) {
                change.file = file;
            }
        }
    }
    for change in &mut set.files {
        draw_board(&context, change)?;
    }
    offer(ctx, &context, set, Json::Null)
}

/// Check `set` as it would be written, then ask for its approval, or write it when that is given at once: a problem comes back
/// in its place. `kept` is what the tool needs when its call resumes ([`approval::ApprovalView::kept`]).
pub(super) fn offer(
    ctx: &mut TurnContext<'_>,
    context: &Context,
    mut set: ChangeSet,
    kept: Json,
) -> Result<Came, ToolError> {
    if set.files.is_empty() {
        return Err(ToolError::new("no_files", "A change set names at least one file."));
    }
    for change in &mut set.files {
        change.pins.clear();
    }
    let mut prepared = prepare(context, &set)?;
    for file in &prepared {
        owned(context, file.named.root)?;
    }
    if pin_links(context, &mut set, &prepared)? {
        prepared = prepare(context, &set)?;
    }
    let plan_allows = mode::planning(ctx)
        .then(|| plan_files::allowed(ctx, context, &prepared))
        .transpose()?;
    // every file is checked first: an error goes back to the model, and nothing is proposed
    let mut problems: Vec<Problem> = Vec::new();
    for file in &prepared {
        if !file.deleted {
            problems.extend(problems_of(context, &file.named.path, &file.new_text));
        }
        problems.extend(upstream_problem(
            context,
            file.named.root,
            &file.named.relative,
            &file.named.path,
        ));
    }
    let errors: Vec<&Problem> = problems
        .iter()
        .filter(|problem| problem.severity == Severity::Error)
        .collect();
    if !errors.is_empty() {
        return Ok(Came::Problems(json!(errors)));
    }
    // each file's base, which the approval binds and Accept checks
    for change in &mut set.files {
        let named = file(context, &change.file)?;
        change.base_hash = std::fs::read(&named.path)
            .map(|bytes| sha256(&bytes))
            .unwrap_or_default();
        change.file.clone_from(&named.shown);
    }
    let card = change_card(&prepared);
    let rows: Vec<ChangeRow> = card["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| ChangeRow {
            field: row["file"].as_str().unwrap_or_default().to_string(),
            label: row["artifact"].as_str().unwrap_or_default().to_string(),
            current: String::new(),
            proposed: row["change"].as_str().unwrap_or_default().to_string(),
            ..ChangeRow::default()
        })
        .collect();
    let sites: Vec<&str> = prepared
        .iter()
        .filter_map(|file| {
            file.named
                .root
                .component_of(&file.named.relative)
                .map(|component| component.name.as_str())
        })
        .collect();
    let summary = if set.summary.trim().is_empty() {
        format!("Assist proposes {} changes", rows.len().max(prepared.len()))
    } else {
        set.summary.trim().to_string()
    };
    let deletes = prepared.iter().filter(|file| file.deleted).count();
    let summary = match deletes {
        0 => summary,
        count => format!("{summary} (deletes {})", title::counted(count, "file")),
    };
    // a byte order mark that a file has already is nothing to ask for
    let marked: Vec<&str> = prepared
        .iter()
        .filter(|file| file.current.as_deref().is_some_and(|text| text.starts_with('\u{feff}')))
        .map(|file| file.named.shown.as_str())
        .collect();
    let place = act_place::of_files(
        context,
        prepared
            .iter()
            .map(|file| (file.named.root, file.named.relative.as_str())),
    );
    let request = ApprovalRequest {
        place,
        target_kind: TargetKind::File,
        target_name: prepared
            .iter()
            .map(|file| file.named.shown.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        classification: Classification::Write,
        args: serde_json::to_value(&set).unwrap_or(Json::Null),
        summary: summary.clone(),
        changes: rows,
        snapshot: json!({"rows": card["rows"], "files": card["files"], "values": card["values"],
            "preview": card["preview"], "components": sites, "summary": summary, "deletes": deletes,
            "byteOrderMarks": marked}),
        record_refs: Json::Null,
        preview: PreviewMode::None,
        always_asks: deletes > 0,
        outside_read: false,
        // the editor's Review merges texts, and has no way to delete a file
        handoff: (deletes == 0).then(|| HandoffTarget {
            path: "/apps/dev/Workspace".into(),
            parameters: BTreeMap::from([("review".to_string(), "{approvalId}".to_string())]),
            form: String::new(),
            screen_location: "component://dev-aide/screen/DevAide/Workspace.xml".into(),
            transition: "review".into(),
            extra_path: Vec::new(),
            fields: Vec::new(),
        }),
        plan_allows,
        asks: prepared.iter().find_map(|file| {
            let before = file.current.as_deref().unwrap_or_default();
            let texts = [before, &file.new_text];
            // by its name, and where a link on the way really leads
            let real = context
                .resolve(file.named.root, &file.named.relative)
                .map_or_else(|_| file.named.relative.clone(), |resolved| resolved.real);
            auto::file_asks(&real, &texts)
                .or_else(|| auto::file_asks(&file.named.relative, &texts))
                .or_else(|| auto::file_asks(&file.named.shown, &texts))
                .or_else(|| auto::rows_added(&file.named.shown, before, &file.new_text).1)
        }),
        facts: if mode::judging(ctx) && place != ActPlace::Worktree {
            json!({"files": prepared.iter().map(|file| fact_of(context, file)).collect::<Vec<_>>(),
                "target": set.target, "entities": entities_of(&prepared)})
        } else {
            Json::Null
        },
        document: None,
        kept,
        // conf is the person's to approve after a recent sign-in, as their own write of it is
        sign_in: if writes_conf(context, &prepared) {
            approval::SignIn::Recent
        } else {
            approval::SignIn::None
        },
    };
    Ok(match approval::request(ctx, &request) {
        Requested::Pause(pause) => Came::Pause(pause),
        Requested::Approved(grant) => {
            let by = if request.plan_allows == Some(mode::PlanAllows::OwnPlanFile) {
                By::Plan
            } else {
                By::Auto
            };
            write(ctx, &grant.approval_id, &request.args, by)
        }
        Requested::Refused(why) => Came::Refused(why),
        Requested::Denied(why) => Came::Denied(why),
    })
}

/// Whether a file of the change set is conf that this server runs with ([`Context::is_conf`]), written or deleted.
fn writes_conf(context: &Context, prepared: &[Prepared<'_>]) -> bool {
    prepared.iter().any(|file| {
        context
            .resolve(file.named.root, &file.named.relative)
            .is_ok_and(|resolved| context.is_conf(file.named.root, &resolved))
    })
}

/// What the server knows of a file of the change set, for Auto-approve: whose component it is in, whether it is there, what
/// kind of artifact it is, and whether git has changes of it not committed.
fn fact_of(context: &Context, file: &Prepared<'_>) -> Json {
    let status = context
        .git()
        .status(&file.named.root.path, &["--", &file.named.relative])
        .ok()
        .map(|status| match status.entries.first() {
            None => "as committed",
            Some(entry) if entry.index == '?' => "not in git",
            Some(entry) if entry.filtered => "touched; whether it is changed is not known, as git runs a filter on it",
            Some(_) => "changes not committed",
        });
    let mut fact = json!({
        "file": file.named.shown,
        "root": file.named.root.id,
        "side": file.named.root.side_of(&file.named.relative),
        "new": file.current.is_none(),
        "git": status,
        "kind": format!("{:?}", file.kind),
        "drawn": file.drawn,
    });
    // a whole new text and an operation do not show what they take from the file; a replacement has it in its arguments
    if let Some(told) = file
        .current
        .as_deref()
        .and_then(|before| auto::shown::replaced(before, &file.new_text, file.by_edits))
    {
        fact["replaces"] = told;
    }
    let before = file.current.as_deref().unwrap_or_default();
    if let Some(data) = auto::rows_added(&file.named.shown, before, &file.new_text).0 {
        fact["data"] = data;
    }
    fact
}

/// The entities a change set's entity files define or extend: a saved one changes their tables.
fn entities_of(prepared: &[Prepared<'_>]) -> Vec<String> {
    let mut names: Vec<String> = prepared
        .iter()
        .filter(|file| file.kind == moqui_devkit::ArtifactKind::Entity)
        .filter_map(|file| MNode::parse_text("change", &file.new_text).ok())
        .flat_map(|root| {
            root.child_iter()
                .filter(|node| {
                    ["entity", "view-entity", "extend-entity"]
                        .iter()
                        .any(|name| node.has_name(name))
                })
                .filter_map(|node| node.attribute("entity-name"))
                .collect::<Vec<_>>()
        })
        .collect();
    names.sort();
    names.dedup();
    names
}

/// Accept: each file still at its base, or the change still applying to it now, is written through the save pipeline;
/// nothing is written when one does not. The fence of a tool classed as a read lifts for it, as it is approved.
pub(super) fn write(ctx: &mut TurnContext<'_>, approval_id: &str, args: &Json, by: By) -> Came {
    let set = match ChangeSet::deserialize(args) {
        Ok(set) => set,
        Err(err) => return Came::Refused(format!("the approved change set does not read: {err}")),
    };
    let context = match session_context(ctx, Tier::Extend) {
        Ok(context) => context,
        Err(error) => return Came::Refused(error.to_text()),
    };
    const MOVED_ON: &str =
        "The files changed since the proposal, so nothing was written. Read the files again and propose anew.";
    let prepared = match prepare(&context, &set) {
        Ok(prepared) => prepared,
        Err(error) => {
            approval::conflict(ctx, approval_id, &json!([{"reason": error.instruction}]));
            return Came::Told {
                said: MOVED_ON.to_string(),
                named: error.instruction,
            };
        }
    };
    if let Some(error) = prepared.iter().find_map(|file| owned(&context, file.named.root).err()) {
        return Came::Refused(error.to_text());
    }
    let stale: Vec<&str> = prepared.iter().filter_map(|file| file.stale.as_deref()).collect();
    if !stale.is_empty() {
        let reasons: Vec<Json> = stale.iter().map(|reason| json!({ "reason": reason })).collect();
        approval::conflict(ctx, approval_id, &Json::Array(reasons));
        return Came::Told {
            said: MOVED_ON.to_string(),
            named: stale.join("; "),
        };
    }
    // the user's edits of the arguments may name a file that the card did not
    let asked = approval::sign_in_of(approval_id) == approval::SignIn::Recent;
    if by == By::User && !asked && writes_conf(&context, &prepared) {
        const WHY: &str =
            "It writes the server's conf, which its card did not say. Nothing was written: propose it again.";
        approval::not_run(ctx, approval_id, WHY);
        return Came::Refused(WHY.to_string());
    }
    if let Err(why) = approval::begin(ctx, approval_id, args) {
        return Came::Told {
            said: why,
            named: String::new(),
        };
    }
    let _lifted = moqui_core::entity::fence::lift();
    let detail = json!({
        "agentRunId": ctx.run.map(|run| run.run_id.clone()),
        "approvalId": approval_id,
        "toolCallId": ctx.call.tool_call_id,
    });
    let mut written: Vec<Json> = Vec::new();
    let mut failed = None;
    for file in &prepared {
        // the base the save checks is the text the change was applied to, so a write since then is a conflict
        let base = file
            .current
            .as_deref()
            .map(|text| sha256(text.as_bytes()))
            .unwrap_or_default();
        let resolved = match context.resolve(file.named.root, &file.named.relative) {
            Ok(resolved) => resolved,
            Err(err) => {
                failed = Some(err.to_string());
                break;
            }
        };
        if file.deleted {
            match remove_path(
                &context,
                file.named.root,
                &resolved,
                Some(&file.deleted_hash),
                Some(detail.clone()),
            ) {
                Ok(reload) => {
                    written.push(
                        json!({"file": file.named.shown, "deleted": true, "reload": moqui_lib::json::to_json(&reload)}),
                    );
                    continue;
                }
                Err(err) => {
                    failed = Some(format!("{}: {err}", file.named.shown));
                    break;
                }
            }
        }
        match save_text(
            &context,
            file.named.root,
            &resolved,
            &file.new_text,
            &base,
            Some(detail.clone()),
        ) {
            Ok(out)
                if out
                    .get("conflict")
                    .is_some_and(|value| matches!(value, moqui_lib::object::Value::Bool(true))) =>
            {
                failed = Some(format!("{} changed while it was written", file.named.shown));
                break;
            }
            Ok(out) => {
                let mut entry = json!({
                    "file": file.named.shown,
                    "hash": std::fs::read(&file.named.path).map(|bytes| sha256(&bytes)).ok(),
                    "reload": out.get("reload").map(moqui_lib::json::to_json),
                    "problems": out.get("problems").map(moqui_lib::json::to_json),
                    "status": out.get("status").map(moqui_lib::object::to_plain_string),
                });
                // what a board shows now, and what then stands on something else, for the agent to put right
                if let Some(drawn) = &file.drawn {
                    entry["drawn"] = json!(drawn);
                }
                written.push(entry);
            }
            Err(err) => {
                failed = Some(format!("{}: {err}", file.named.shown));
                break;
            }
        }
    }
    let ok = failed.is_none();
    // in Plan its files are a plan's, its own to write again only when no user decided them ([`plan_files`])
    let result = json!({"written": written, "failed": failed, "plan": mode::planning(ctx)});
    approval::finish(ctx, approval_id, ok, &result);
    if by == By::Plan && ok {
        return Came::Told {
            said: plan_files::written_text(&written),
            named: String::new(),
        };
    }
    let mut said = format!(
        "{} {} of {} files written.",
        match by {
            By::Plan => "The plan's files, which need no approval:",
            By::Auto => "The change set was approved with no card:",
            By::User => "The user accepted the change set:",
        },
        written.len(),
        prepared.len()
    );
    let deleted = written.iter().filter(|entry| entry["deleted"] == true).count();
    if deleted > 0 {
        said.push_str(&format!(" {} deleted.", title::counted(deleted, "file")));
    }
    let mut named = serde_json::to_string(&written).unwrap_or_default();
    if let Some(why) = failed {
        said.push_str(" It stopped part way.");
        named = format!("Stopped: {why}. {named}");
    }
    // an AGENTS.md of a folder of the files written that the conversation was not told of
    let kept = prepared.iter().filter(|file| !file.deleted);
    let files = kept.map(|file| (file.named.root, file.named.relative.as_str()));
    if let Some(nested) = ctx
        .run
        .and_then(|run| super::agents_file::nested_of(&context, &run.conversation_id, files))
    {
        named = format!("{named}\n{nested}");
    }
    Came::Told { said, named }
}

// ---------------------------------------------------------------------------------------------------------------------
// The card: the change as artifacts, the files with their counts, the values a business user may change, the screens to
// preview.

/// The most of a deleted file's text its card shows.
const REMOVED_CHARS: usize = 20_000;

/// What the card shows of a change set.
pub(crate) fn change_card(prepared: &[Prepared<'_>]) -> Json {
    let mut rows: Vec<Json> = Vec::new();
    let mut files: Vec<Json> = Vec::new();
    let mut values: Vec<Json> = Vec::new();
    let mut preview: Vec<Json> = Vec::new();
    for (position, file) in prepared.iter().enumerate() {
        let old = file.current.clone().unwrap_or_default();
        let diff = moqui_core::resource::textdiff::diff(&old, &file.new_text, &file.named.shown, &file.named.shown);
        let site = file.named.root.side_of(&file.named.relative);
        files.push(json!({
            "file": file.named.shown, "rootId": file.named.root.id, "path": file.named.relative,
            "added": diff.stats.insertions, "removed": diff.stats.deletions, "new": file.current.is_none(),
            "side": site,
        }));
        if file.deleted {
            if let Some(entry) = files.last_mut() {
                entry["deleted"] = json!(true);
                entry["new"] = json!(false);
                // what goes with it, read on the card as removed lines; a file that is no text has none
                let text = file.current.as_ref();
                entry["removedText"] = json!(text.map(|text| moqui_llm::tools::format::cut(text, REMOVED_CHARS)));
            }
            let change = match &file.current {
                Some(_) => format!("deleted, −{}", diff.stats.deletions),
                None => "deleted (not a text file)".to_string(),
            };
            rows.push(json!({"file": file.named.shown, "artifact": short_file(&file.named.shown), "change": change}));
            continue;
        }
        let described = file.drawn.as_ref().map_or_else(
            || describe(file),
            |words| vec![json!({"file": file.named.shown, "artifact": short_file(&file.named.shown), "change": words})],
        );
        // the parts of an XML file name all that changes in it; of another file only some of it may have a name
        let whole = matches!(
            file.kind,
            moqui_devkit::ArtifactKind::Entity
                | moqui_devkit::ArtifactKind::Service
                | moqui_devkit::ArtifactKind::Seca
                | moqui_devkit::ArtifactKind::Eeca
                | moqui_devkit::ArtifactKind::Rest
                | moqui_devkit::ArtifactKind::Screen
                | moqui_devkit::ArtifactKind::ScreenExtend
        );
        if described.is_empty() || !(whole || file.drawn.is_some()) {
            rows.push(
                json!({"file": file.named.shown, "artifact": short_file(&file.named.shown),
                "change": format!("+{} −{}", diff.stats.insertions, diff.stats.deletions)}),
            );
        }
        rows.extend(described);
        for title in new_titles(&old, &file.new_text) {
            values.push(json!({"file": position, "label": "Title", "attribute": "title", "value": title}));
        }
        match file.kind {
            moqui_devkit::ArtifactKind::Screen => preview.push(json!({"location": file.location})),
            moqui_devkit::ArtifactKind::ScreenExtend => {
                preview.push(json!({"location": extract::extended_location(&file.location)}));
            }
            _ => {}
        }
    }
    json!({"rows": rows, "files": files, "values": values, "preview": preview})
}

fn short_file(shown: &str) -> String {
    shown.rsplit('/').next().unwrap_or(shown).to_string()
}

/// The rows of one file: what it adds, removes or extends, as artifacts ("Entity `Example`: + field `dueDate`
/// (date)"), a screen-extend's fields by the form they join, then every other part of it that is not as it was
/// ([`card_parts`]).
fn describe(file: &Prepared<'_>) -> Vec<Json> {
    let read = |text: &str| -> Option<extract::FileIndex> {
        let path = file.named.path.display().to_string();
        let component = file
            .location
            .strip_prefix("component://")
            .and_then(|rest| rest.split('/').next())
            .unwrap_or("");
        extract::extract(
            &extract::FileInfo {
                path: &path,
                location: &file.location,
                component,
                kind: file.kind,
            },
            text,
        )
        .ok()
    };
    let shown = file.named.shown.as_str();
    let mut rows = Vec::new();
    let parts = card_parts::changed(file.current.as_deref(), &file.new_text).unwrap_or_default();
    if file.kind == moqui_devkit::ArtifactKind::ScreenExtend {
        let base = extract::extended_location(&file.location);
        let screen = short_file(&base).trim_end_matches(".xml").to_string();
        let before = form_fields(file.current.as_deref().unwrap_or(""));
        let mut named: Vec<(String, String)> = Vec::new();
        for FormField {
            form,
            name,
            after,
            title,
        } in form_fields(&file.new_text)
        {
            if before.iter().any(|old| old.form == form && old.name == name) {
                continue;
            }
            let label = if title.is_empty() { &name } else { &title };
            let place = if after.is_empty() {
                String::new()
            } else {
                format!(" after {after}")
            };
            rows.push(json!({"file": shown, "artifact": format!("Screen {screen}"),
                "change": format!("+ field {label} in {form}{place}")}));
            named.push((form, name));
        }
        for part in &parts {
            let form = part.parent.as_ref().map_or("", |(_, form)| form.as_str());
            let there = named.iter().any(|(of, name)| of == form && *name == part.name);
            if !(there && part.kind == "field" && part.change == Change::Added) {
                rows.push(json!({"file": shown, "artifact": format!("Screen {screen}"), "change": part.said()}));
            }
        }
        if rows.is_empty() {
            rows.push(json!({"file": shown, "artifact": format!("Screen {screen}"), "change": "extended"}));
        }
        return rows;
    }
    let (Some(after), before) = (read(&file.new_text), file.current.as_deref().and_then(read)) else {
        return rows;
    };
    let before = before.unwrap_or_default();
    let old_ids: std::collections::BTreeSet<&str> =
        before.artifacts.iter().map(|artifact| artifact.id.as_str()).collect();
    let new_ids: std::collections::BTreeSet<&str> =
        after.artifacts.iter().map(|artifact| artifact.id.as_str()).collect();
    let screen = format!("Screen {}", short_file(&file.location).trim_end_matches(".xml"));
    let owner = |artifact: &extract::ArtifactRow| -> String {
        match artifact.kind.as_str() {
            "field" => {
                let entity = artifact.parent.as_deref().unwrap_or("").trim_start_matches("entity:");
                format!("Entity {}", entity.rsplit('.').next().unwrap_or(entity))
            }
            "transition" | "form" | "anchor" => screen.clone(),
            _ => short_file(shown),
        }
    };
    for artifact in after
        .artifacts
        .iter()
        .filter(|artifact| !old_ids.contains(artifact.id.as_str()))
    {
        if artifact.kind == "extend-entity" {
            continue;
        }
        let what = if artifact.summary.is_empty() {
            format!("+ {} {}", artifact.kind, artifact.short_name)
        } else {
            format!("+ {} {} ({})", artifact.kind, artifact.short_name, artifact.summary)
        };
        rows.push(json!({"file": shown, "artifact": owner(artifact), "change": what}));
    }
    for artifact in before
        .artifacts
        .iter()
        .filter(|artifact| !new_ids.contains(artifact.id.as_str()))
    {
        rows.push(json!({"file": shown, "artifact": owner(artifact),
            "change": format!("− {} {}", artifact.kind, artifact.short_name)}));
    }
    // the index names what came and went by its id
    let known = |part: &Part| {
        let (rows, other) = match part.change {
            Change::Added => (&after.artifacts, &old_ids),
            Change::Removed => (&before.artifacts, &new_ids),
            Change::Changed { .. } => return false,
        };
        let in_form = part.parent.as_ref().is_some_and(|(kind, _)| *kind == "form");
        let kind = if part.kind == "field" && in_form {
            "form-field"
        } else {
            part.kind
        };
        rows.iter().any(|row| {
            row.kind == kind
                && row.kind != "extend-entity"
                && !other.contains(row.id.as_str())
                && (row.short_name == part.name || (kind.ends_with("eca") && row.name.contains(&part.name)))
        })
    };
    let named = parts.iter().filter(|part| !known(part));
    rows.extend(named.map(|part| {
        let artifact = match part.entity() {
            Some(entity) => format!("Entity {entity}"),
            None if file.kind == moqui_devkit::ArtifactKind::Screen => screen.clone(),
            None => short_file(shown),
        };
        json!({"file": shown, "artifact": artifact, "change": part.said()})
    }));
    rows
}

/// A field of a form in a screen or screen-extend text.
#[derive(Debug, PartialEq)]
struct FormField {
    form: String,
    name: String,
    /// The `after` attribute: the field it is placed after, or empty.
    after: String,
    /// Its title, or its default-field's.
    title: String,
}

/// The fields of the forms of a screen or screen-extend text.
fn form_fields(text: &str) -> Vec<FormField> {
    let Ok(root) = MNode::parse_text("change", text) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if node.has_name("form-single") || node.has_name("form-list") {
            let form = node.attribute("name").unwrap_or_default();
            for field in node.named_iter("field") {
                let title = field
                    .attribute("title")
                    .or_else(|| {
                        field
                            .first_named("default-field")
                            .and_then(|default| default.attribute("title"))
                    })
                    .unwrap_or_default();
                found.push(FormField {
                    form: form.clone(),
                    name: field.attribute("name").unwrap_or_default(),
                    after: field.attribute("after").unwrap_or_default(),
                    title,
                });
            }
        }
        stack.extend(node.child_iter());
    }
    found
}

/// The `title="…"` values of the new text that the old one does not have: what a business user may want to word.
fn new_titles(old: &str, new: &str) -> Vec<String> {
    let titles = |text: &str| -> Vec<String> {
        text.match_indices("title=\"")
            .filter_map(|(at, found)| {
                let rest = &text[at + found.len()..];
                rest.split_once('"').map(|(title, _)| title.to_string())
            })
            .collect()
    };
    let mut before = titles(old);
    let mut added = Vec::new();
    for title in titles(new) {
        if let Some(position) = before.iter().position(|seen| *seen == title) {
            before.remove(position);
        } else if !title.contains("${") {
            added.push(title);
        }
    }
    added
}

moqui_llm::submit_tool!(ProposeEditTool);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_applies_by_operations_replacements_or_whole_text() {
        let base = "<entities>\n    <extend-entity entity-name=\"Example\" package=\"moqui.example\">\n    </extend-entity>\n</entities>\n";
        let by_edit = FileChange {
            file: "x".into(),
            edits: vec![TextEdit {
                old: "    </extend-entity>".into(),
                new: "        <field name=\"dueDate\" type=\"date\"/>\n    </extend-entity>".into(),
            }],
            ..FileChange::default()
        };
        let applied = by_edit.apply(Some(base)).unwrap();
        assert!(applied.contains("<field name=\"dueDate\" type=\"date\"/>"));
        // not there once: refused with why
        let twice = FileChange {
            file: "x".into(),
            edits: vec![TextEdit {
                old: "    ".into(),
                new: "  ".into(),
            }],
            ..FileChange::default()
        };
        assert!(twice.apply(Some(base)).unwrap_err().contains("times"));
        // a new file needs its whole text
        assert!(by_edit.apply(None).is_err());
        let ops: Vec<moqui_lib::xml_edit::Op> = serde_json::from_value(json!([
            {"op": "insert", "at": "entities/extend-entity", "position": "last", "xml": "<field name=\"dueDate\" type=\"date\"/>"}
        ]))
        .unwrap();
        let by_ops = FileChange {
            file: "x".into(),
            ops,
            ..FileChange::default()
        };
        assert!(by_ops.apply(Some(base)).unwrap().contains("dueDate"));
    }

    /// A board's file is drawn on, never written as JSON, and what its card says is never the call's.
    #[test]
    fn a_boards_json_is_not_the_agents_to_write() {
        let change = |fields: Json| -> FileChange {
            let mut all = json!({"file": "component://x/hemp/board/Talk.excalidraw"});
            for (key, value) in fields.as_object().unwrap() {
                all[key] = value.clone();
            }
            serde_json::from_value(all).unwrap()
        };
        for written in [json!({"text": "{}"}), json!({"edits": [{"old": "a", "new": "b"}]})] {
            assert!(change(written)
                .take_board()
                .unwrap_err()
                .contains("not written by hand"));
        }
        let mut drawn = change(json!({"board": {"items": []}, "drawn": "Nothing much"}));
        assert_eq!(drawn.take_board().unwrap(), Some(json!({"items": []})));
        assert!(drawn.drawn.is_none() && drawn.board.is_none());
        assert!(change(json!({"board": {}, "text": "{}"})).take_board().is_err());
        assert!(change(json!({"delete": true})).take_board().unwrap().is_none());
        assert!(change(json!({"file": "component://x/a.xml", "board": {}}))
            .take_board()
            .is_err());
    }

    #[test]
    fn a_whole_text_is_stale_once_its_file_moved_on() {
        let whole = |base_hash: &str| FileChange {
            file: "x".into(),
            base_hash: base_hash.into(),
            text: Some("<entities/>".into()),
            ..FileChange::default()
        };
        let proposed_on = "<entities><!-- a --></entities>";
        let base = sha256(proposed_on.as_bytes());
        assert_eq!(whole(&base).stale_over(Some(proposed_on), "x"), None);
        assert!(whole(&base)
            .stale_over(Some("<entities><!-- b --></entities>"), "x")
            .unwrap()
            .contains("changed since"));
        // a new file proposed, and one made there since
        assert_eq!(whole("").stale_over(None, "x"), None);
        assert!(whole("")
            .stale_over(Some(proposed_on), "x")
            .unwrap()
            .contains("made since"));
        // replacements apply to the file now
        let by_edit = FileChange {
            file: "x".into(),
            base_hash: base,
            edits: vec![TextEdit {
                old: "a".into(),
                new: "c".into(),
            }],
            ..FileChange::default()
        };
        assert_eq!(
            by_edit.stale_over(Some("<entities><!-- a, moved --></entities>"), "x"),
            None
        );
    }

    #[test]
    fn titles_and_form_fields_for_the_card() {
        let old = "<screen-extend><form-single name=\"F\"></form-single></screen-extend>";
        let new = "<screen-extend><form-single name=\"F\"><field name=\"dueDate\" after=\"exampleEndDate\"><default-field title=\"Due Date\"><display/></default-field></field></form-single></screen-extend>";
        assert_eq!(new_titles(old, new), ["Due Date"]);
        assert_eq!(
            form_fields(new),
            [FormField {
                form: "F".to_string(),
                name: "dueDate".to_string(),
                after: "exampleEndDate".to_string(),
                title: "Due Date".to_string()
            }]
        );
    }
}

#[cfg(test)]
#[path = "propose_card_tests.rs"]
mod card_tests;
