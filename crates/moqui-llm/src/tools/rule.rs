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

//! `rule` (plans/archive/LLM-A2A-Assist2.md AS32): a lazy tool that reads one rule of the run's Constitution, its whole text and
//! the notes of the conversation's domains, from the snapshot the run started with. A small model's prompt carries the
//! rules' titles only ([`crate::constitution::render::compact_section`]) and reads a rule with it.

use serde_json::Value as Json;

use super::format::ToolError;
use super::schema::{object, Property};
use super::{AgentTool, Classification, ToolOutcome, ToolSpec};
use crate::constitution::{render, snapshot};
use crate::run::context::TurnContext;

/// The tool.
pub struct RuleTool(ToolSpec);

impl Default for RuleTool {
    fn default() -> Self {
        let mut spec = ToolSpec::new(
            "rule",
            "Read one rule of the Constitution in full: its text and its notes for your kind of work, by its id (C03).",
            object(&[Property::required(
                "id",
                "string",
                "The rule's id, as the Constitution lists it",
            )]),
            Classification::Read,
        );
        spec.lazy = true;
        Self(spec)
    }
}

impl AgentTool for RuleTool {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn title(&self, args: &Json) -> Option<String> {
        super::title::text(args, "id").map(str::to_string)
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
        let id = args.get("id").and_then(Json::as_str).map(str::trim).unwrap_or_default();
        if id.is_empty() {
            return ToolError::new("arguments", "Call rule with id, the rule's id (C03).").outcome();
        }
        let Some(run) = ctx.run else {
            return ToolError::new("no_run", "The Constitution is a run's.").outcome();
        };
        let Some(facade) = moqui_core::context::ExecutionContext::with_current(|ec| ec.factory().entity()).flatten()
        else {
            return ToolError::new("unavailable", "The Constitution cannot be read now.").outcome();
        };
        let picked = crate::run::quietly(|| crate::run::load_run(&facade, &run.run_id))
            .ok()
            .flatten()
            .and_then(|row| row.constitution);
        let Some((picked, hash)) = picked.and_then(|picked| picked.hash.clone().map(|hash| (picked, hash))) else {
            return ToolError::new("none", "This run has no Constitution.").outcome();
        };
        let document = match snapshot::load(&facade, &hash) {
            Ok(Some(document)) => document,
            _ => return ToolError::new("unavailable", "The Constitution cannot be read now.").outcome(),
        };
        let domains = snapshot::kept_domains(&facade, &run.conversation_id)
            .unwrap_or_else(|| ctx.agent.constitution_domains.clone());
        match render::rule_text(&document, &picked.locale, &domains, id) {
            Some(text) => ToolOutcome::text(text),
            None => ToolError::new("not_found", format!("The Constitution has no rule {id}."))
                .hint("Use an id the Constitution lists, such as C01")
                .outcome(),
        }
    }
}

crate::submit_tool!(RuleTool);
