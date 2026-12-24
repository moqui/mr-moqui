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
//! How the model learns the mode of its conversation ([`crate::approval::mode`]): a note at the end of the history, when
//! the mode it was last told is not the one the step works in. It is a stored message of role `system` whose metadata
//! `mode` names it, sent as a user message ([`crate::provider::Message::note`]) since a system message in the history is
//! not every provider's; no message, system text or tool list sent before is changed, so the prefix caches and the
//! reasoning bound to it stay good. The drawer, the terminal and an export leave it out.
//!
//! The note of Plan has the rules every agent shares (`prompt/plan-rules.md`), what the agent's plans give
//! (`AgentDefinition.planInstructionsLocation`) and the skills of kind `plan` it may load. A compaction that summarizes
//! the turn with the note adds it again at the end ([`ModeNotes::after_compaction`]). The note that ends Plan says what to
//! do with the approved plan's file when the work is complete, which may be long after.

use std::sync::Arc;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::{json, Map, Value as Json};

use super::step::{append_message, Part};
use super::{held, in_tx, quietly, Hold, Holder, RunRow, MESSAGE};
use crate::approval::mode::{self, Mode};
use crate::provider::Message;
use crate::run::AgentDef;
use crate::skills::{Audience, SkillIndex};
use crate::window::{self, Entry, History};
use crate::{int_of, prompt, text_of};

/// The role a note is stored with.
pub(crate) const ROLE: &str = "system";
/// The metadata key of its mode.
pub(crate) const MODE: &str = "mode";
/// The rules of Plan in the framework's `prompt/`.
const RULES: &str = "plan-rules.md";
/// The skills of kind `plan` a note lists.
const SKILLS: usize = 8;

const MANUAL: &str =
    "Plan mode is off: the user chose Manual. You may make changes again, and each write asks the user.";
/// Manual after Auto-approve, which the user ended, or its stops did.
const AUTO_OVER: &str = "Auto-approve is off: the conversation is in Manual, and each write asks the user again.";
const AUTO: &str = "Auto-approve is on: the user chose it. You may make changes. Each write is judged by itself when you \
make it: what the user asked for and can be undone runs at once, some still ask the user on a card, and some are denied. \
Edits and commits in this conversation's own worktree, when it has one, run unjudged, since nothing there is live.
- A denial (auto_denied) is an answer, and nothing was changed. Read its reason, then find a safer way to do what the \
user asked, or ask them. Do not work around it: not with another tool or name, nor in smaller steps. Only the user can \
allow a denied call.
- Do what was asked and no more. What you choose by yourself is not authorized, and a question of the user's is not a \
request. When the work needs more than they said, say so and ask.
- Make changes with the tool made for them (propose_edit for files, vcs for commits), and type one command a line: what \
cannot be read as it stands asks.";
const WORKER: &str =
    "The agent that called you is planning. Change nothing: writes are refused (plan_mode), and only the \
user can end that. Look, and answer with what you found and what you would change, as steps for its plan.";

/// The notes of one step: whose run, its agent and the mode it works in.
pub(crate) struct ModeNotes<'a> {
    pub factory: &'a Arc<ExecutionContextFactory>,
    pub facade: &'a EntityFacade,
    pub run: &'a RunRow,
    pub agent: &'a AgentDef,
    pub mode: Mode,
    pub holder: &'a Holder,
}

/// Whether the model must be told it works in `now`, when the last note it can still see said `told`.
fn needed(told: Option<Mode>, now: Mode) -> bool {
    told.unwrap_or_default() != now
}

/// The mode a message's or an entry's metadata names.
fn mode_of(metadata: &Map<String, Json>) -> Option<Mode> {
    metadata.get(MODE).and_then(Json::as_str).and_then(Mode::parse)
}

/// [`store`], for the notes of a component ([`super::conversation_note`]).
///
/// # Errors
///
/// Returns an error when it cannot be stored.
pub(crate) fn store_held(
    facade: &EntityFacade,
    run: &RunRow,
    holder: &Holder,
    text: &str,
    metadata: &Map<String, Json>,
) -> Result<String, Error> {
    store(facade, run, holder, text, metadata)
}

/// Store a note with `metadata`, while `holder` holds the run's lease. Out: its message.
///
/// # Errors
///
/// Returns an error when it cannot be stored.
fn store(
    facade: &EntityFacade,
    run: &RunRow,
    holder: &Holder,
    text: &str,
    metadata: &Map<String, Json>,
) -> Result<String, Error> {
    quietly(|| {
        in_tx(facade, || {
            held(facade, &run.run_id, holder, Hold::Lease)?;
            store_parts(facade, run, &[Part::text(text)], metadata)
        })
    })
}

/// Store a note of `parts` in the transaction in place, which holds the run. Out: its message.
///
/// # Errors
///
/// Returns an error when it cannot be stored.
pub(crate) fn store_parts(
    facade: &EntityFacade,
    run: &RunRow,
    parts: &[Part],
    metadata: &Map<String, Json>,
) -> Result<String, Error> {
    append_message(
        facade,
        &run.conversation_id,
        Some(&run.run_id),
        ROLE,
        None,
        None,
        parts,
        Some(&Json::Object(metadata.clone())),
        None,
    )
}

/// [`store`] a note and put it at the end of `history`, which has every message before it.
///
/// # Errors
///
/// As [`store`].
pub(crate) fn append(
    facade: &EntityFacade,
    run: &RunRow,
    holder: &Holder,
    history: &mut History,
    text: String,
    metadata: Map<String, Json>,
) -> Result<(), Error> {
    let message_id = store(facade, run, holder, &text, &metadata)?;
    let seq = quietly(|| {
        facade
            .find(MESSAGE)?
            .eq("agentMessageId", Value::string(&message_id))
            .disable_authz()
            .one()
    })?
    .and_then(|row| int_of(&row, "messageSeq"))
    .unwrap_or_else(|| history.entries.last().map_or(0, |entry| entry.seq) + 1);
    history.entries.push(entry(text, metadata, &message_id, seq));
    Ok(())
}

/// The entry of a stored note, as [`window::load`] makes it.
pub(crate) fn entry(text: String, metadata: Map<String, Json>, message_id: &str, seq: i64) -> Entry {
    let mut message = Message::user(text);
    // a change that started a turn is in the place of the user's message
    message.note = !metadata.contains_key(crate::agent_watch::tell::WAKE);
    let mut entry = Entry::new(message, message_id, seq);
    entry.metadata = metadata;
    entry
}

impl ModeNotes<'_> {
    /// Tell the model the mode the step works in, when it was last told another. Out: whether it was told now.
    ///
    /// # Errors
    ///
    /// Returns an error when the rows cannot be read or written.
    pub(crate) fn tell(&self) -> Result<bool, Error> {
        // an agent of one mode is never told: no read for most runs
        if self.mode == Mode::Manual && mode::offered(self.agent).is_empty() && self.run.parent_run_id.is_none() {
            return Ok(false);
        }
        let told = quietly(|| self.told())?;
        if !needed(told, self.mode) {
            return Ok(false);
        }
        store(self.facade, self.run, self.holder, &self.text(told), &self.metadata())?;
        Ok(true)
    }

    /// The mode the newest note of a mode still sent says; a note of another kind ([`super::screen_note`]) says none.
    fn told(&self) -> Result<Option<Mode>, Error> {
        let rows = self
            .facade
            .find(MESSAGE)?
            .condition(window::active_messages(&self.run.conversation_id, None))
            .eq("role", Value::string(ROLE))
            .select_field("messageSeq")
            .select_field("metadataJson")
            .order_by("messageSeq", true)
            .disable_authz()
            .list()?;
        Ok(rows
            .values()
            .iter()
            .filter_map(|row| text_of(row, "metadataJson"))
            .filter_map(|text| serde_json::from_str::<Map<String, Json>>(&text).ok())
            .find_map(|metadata| mode_of(&metadata)))
    }

    /// A compaction summarized the turn with the note: the mode the step works in is said again at the end of
    /// `history`, stored too.
    ///
    /// # Errors
    ///
    /// Returns an error when it cannot be stored.
    pub(crate) fn after_compaction(&self, history: &mut History) -> Result<(), Error> {
        let told = history
            .entries
            .iter()
            .rev()
            .filter(|entry| entry.message.note && !entry.compacted)
            .find_map(|entry| mode_of(&entry.metadata));
        // what is left to do with an approved plan's file is in the note that ended Plan, so it is said again too
        let lost = || told.is_none() && self.closing().is_some();
        if !needed(told, self.mode) && !lost() {
            return Ok(());
        }
        let text = self.text(told);
        append(self.facade, self.run, self.holder, history, text, self.metadata())
    }

    fn metadata(&self) -> Map<String, Json> {
        Map::from_iter([(MODE.to_string(), json!(self.mode.as_str()))])
    }

    /// The note of the mode, whose last note still sent said `told`.
    fn text(&self, told: Option<Mode>) -> String {
        format!(
            "<mode name=\"{}\">\n{}\n</mode>",
            self.mode.as_str(),
            match self.mode {
                Mode::Plan if self.run.parent_run_id.is_some() => WORKER.to_string(),
                Mode::Plan => self.plan_text(),
                Mode::Manual | Mode::Auto => {
                    let says = match (self.mode, told) {
                        (Mode::Auto, _) => AUTO,
                        (_, Some(Mode::Auto)) => AUTO_OVER,
                        _ => MANUAL,
                    };
                    match self.closing() {
                        Some(closing) => format!("{says}\n{closing}"),
                        None => says.to_string(),
                    }
                }
            }
        )
    }

    /// What is left to do with the file of the plan the user approved ([`crate::tools::plan::closing`]).
    fn closing(&self) -> Option<String> {
        (self.mode != Mode::Plan)
            .then(|| crate::tools::plan::closing(self.factory, self.facade, &self.run.conversation_id))
            .flatten()
    }

    /// The rules of Plan, then the agent's own, then the skills of kind `plan`.
    fn plan_text(&self) -> String {
        let path = self.factory.framework_dir().join("prompt").join(RULES);
        let rules = moqui_lib::vfs::read_to_string(&path).unwrap_or_else(|error| {
            tracing::error!("the rules of Plan at {} could not be read: {error}", path.display());
            String::new()
        });
        let mut parts = vec![prompt::prompt_text(&rules)];
        if let Some(own) = self
            .agent
            .row
            .as_ref()
            .and_then(|row| prompt::plan_instructions(self.factory, row))
        {
            parts.push(own);
        }
        let index = SkillIndex::for_audience(
            self.factory,
            self.facade,
            &Audience {
                user_id: Some(&self.run.user_id),
                agent_id: Some(&self.agent.agent_id),
                surface: Some(self.run.surface),
            },
        );
        let skills: Vec<String> = index
            .of_kind(crate::skills::PLAN_KIND)
            .take(SKILLS)
            .map(|skill| format!("- {}: {}", skill.name, skill.description.trim()))
            .collect();
        if !skills.is_empty() {
            parts.push(format!(
                "Load the skill that fits before you write the plan:\n{}",
                skills.join("\n")
            ));
        }
        parts.join("\n\n")
    }
}

#[cfg(test)]
mod tests {
    use super::{needed, Mode};

    /// A conversation that was never told a mode works in Manual, which needs no note; a change does, both ways.
    #[test]
    fn a_note_is_needed_only_when_the_mode_is_not_the_one_last_told() {
        assert!(!needed(None, Mode::Manual));
        assert!(needed(None, Mode::Plan));
        assert!(!needed(Some(Mode::Plan), Mode::Plan));
        assert!(needed(Some(Mode::Plan), Mode::Manual));
        assert!(!needed(Some(Mode::Manual), Mode::Manual));
    }
}
