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

//! Spill (plans/archive/LLM-A2A-Assist.md 4.6 and 7.7): a tool result over the model's result cap is stored whole at
//! `dbresource://agent/<runId>/<toolCallId>` (the call's `spillLocation`), and the model gets a preview with the first
//! lines (a table's header with every column name among them), or the JSON shrunk by whole values, and the line that
//! says how to read on: `artifact A12 (312 rows, 48,210 chars): data artifact=A12 offset=40, or grep=text`. The run
//! writes it after the tool returns, outside the read fence. `data` reads an artifact back by lines ([`lines_of`],
//! [`read_lines`]), only one of the same conversation: a page fits the result cap, so reading an artifact never makes
//! another one. The untrusted parts of a result are stored with their markers, and what a preview or a page gives of them
//! is marked again ([`Marked`]).

use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::Value as Json;

use super::format;
use crate::marks::{self, Marked};
use moqui_core::context::ResourceFacade;
use moqui_core::entity::EntityFacade;

/// Where the artifacts of the runs are kept.
pub const ROOT: &str = "dbresource://agent";

/// The location of a call's artifact.
pub fn location(run_id: &str, tool_call_id: &str) -> String {
    format!("{ROOT}/{run_id}/{tool_call_id}")
}

/// The name the model reads for the artifact of a call.
pub fn artifact_id(tool_call_id: &str) -> String {
    format!("A{tool_call_id}")
}

/// The tool call of an artifact name (`A12` or `12`).
pub fn tool_call_of(artifact: &str) -> &str {
    let artifact = artifact.trim();
    artifact
        .strip_prefix('A')
        .or_else(|| artifact.strip_prefix('a'))
        .unwrap_or(artifact)
}

/// `1234567` as `1,234,567`.
pub fn grouped(number: usize) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// The longest line a read gives: a longer one is read in pieces, so every page has room for some of them.
const PIECE: usize = 600;
/// A JSON value up to this long, with no text of several lines in it, is one line of [`lines_of`].
const COMPACT: usize = 300;

/// `text` by lines, those over [`PIECE`] characters in pieces.
pub fn pieces(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let mut rest = line;
        while let Some((at, _)) = rest.char_indices().nth(PIECE) {
            let (piece, after) = rest.split_at(at);
            out.push(piece.to_string());
            rest = after;
        }
        out.push(rest.to_string());
    }
    out
}

/// The compact JSON a tool answered (a service's result), with the line an approval puts before it.
fn compact_json(text: &str) -> Option<(Option<&str>, Json)> {
    let value = |text: &str| {
        serde_json::from_str::<Json>(text)
            .ok()
            .filter(|value| value.is_object() || value.is_array())
    };
    let mut lines = text.lines();
    match (lines.next(), lines.next(), lines.next()) {
        (Some(only), None, _) => value(only).map(|value| (None, value)),
        (Some(first), Some(second), None) => value(second).map(|value| (Some(first), value)),
        _ => None,
    }
}

/// Whether a string in `value` has more than one line.
fn has_lines(value: &Json) -> bool {
    match value {
        Json::String(text) => text.contains('\n'),
        Json::Array(items) => items.iter().any(has_lines),
        Json::Object(map) => map.values().any(has_lines),
        _ => false,
    }
}

/// `value` as lines under its path: `result.size: 40229`, a list's items as `rows[3]: {...}`, and a text of several
/// lines as its own lines between two that name it.
fn json_lines(path: &str, value: &Json, out: &mut String) {
    let mut line = |text: &str| {
        out.push_str(text);
        out.push('\n');
    };
    if let Json::String(text) = value {
        if text.contains('\n') {
            line(&format!("{path} ({} lines):", grouped(text.lines().count())));
            text.lines().for_each(&mut line);
            line(&format!("(end of {path})"));
        } else {
            line(&format!("{path}: {text}"));
        }
        return;
    }
    let compact = value.to_string();
    if !path.is_empty() && compact.chars().count() <= COMPACT && !has_lines(value) {
        line(&format!("{path}: {compact}"));
        return;
    }
    match value {
        Json::Object(map) => {
            for (key, item) in map {
                let under = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                json_lines(&under, item, out);
            }
        }
        Json::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                json_lines(&format!("{path}[{index}]"), item, out);
            }
        }
        _ => line(&format!("{path}: {compact}")),
    }
}

/// The lines an artifact is read by: the compact JSON of a service's result as [`json_lines`], so a file's text in it is
/// the file's lines, and any other text as it is; a long line in [`pieces`].
pub fn lines_of(text: &str) -> Vec<String> {
    let Some((before, value)) = compact_json(text) else {
        return pieces(text);
    };
    let mut out = before.map(|line| format!("{line}\n")).unwrap_or_default();
    json_lines("", &value, &mut out);
    pieces(&out)
}

/// The preview of `text` within `cap` characters, for the artifact `artifact`.
pub fn preview(text: &str, cap: usize, artifact: &str) -> String {
    let marked = Marked::of(text);
    let lines = marked.lines(lines_of(&marked.text));
    marked.within(cap, |room| preview_of(&marked.text, &lines, room, artifact))
}

fn preview_of(text: &str, lines: &[String], cap: usize, artifact: &str) -> String {
    let chars = text.chars().count();
    let footer_of = |offset: usize| {
        format!(
            "artifact {artifact} ({} rows, {} chars): data artifact={artifact} offset={offset}, or grep=text",
            grouped(lines.len()),
            grouped(chars)
        )
    };
    let budget = cap.saturating_sub(footer_of(lines.len()).chars().count() + 1).max(200);
    // JSON with a text of several lines (a file's) previews as the lines it is read by, any other shrinks by values
    if let Some((None, value)) = compact_json(text).filter(|(_, value)| !has_lines(value)) {
        return format!("{}\n{}", marks::closed(format::shrink(&value, budget)), footer_of(0));
    }
    let mut kept: Vec<String> = Vec::new();
    let mut used = 0;
    for line in lines {
        let size = line.chars().count() + 1;
        if used + size > budget {
            if kept.is_empty() {
                kept.push(format::cut(line, budget.saturating_sub(20)));
            }
            break;
        }
        used += size;
        kept.push(line.clone());
    }
    let shown = kept.len();
    format!("{}\n{}", marks::closed(kept.join("\n")), footer_of(shown))
}

/// A result to be stored as a call's artifact: where, and the whole text. The run writes it with the result, in the
/// transaction that checks its lease ([`Artifact::write`]), and removes it when the result is not stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Artifact {
    pub tool_call_id: String,
    pub location: String,
    pub text: String,
}

impl Artifact {
    pub fn new(run_id: &str, tool_call_id: &str, text: &str) -> Self {
        Self {
            tool_call_id: tool_call_id.to_string(),
            location: location(run_id, tool_call_id),
            text: text.to_string(),
        }
    }

    /// Write the artifact and the call's `spillLocation`; the caller holds the run's lease in its transaction.
    ///
    /// # Errors
    ///
    /// Returns an error when the artifact or the row cannot be written.
    pub fn write(&self, resources: &ResourceFacade, facade: &EntityFacade) -> Result<(), Error> {
        resources.write_bytes(&self.location, self.text.as_bytes())?;
        facade
            .find("moqui.agent.AgentToolCall")?
            .eq("toolCallId", Value::string(&self.tool_call_id))
            .disable_authz()
            .update_all([("spillLocation".to_string(), Value::string(&self.location))])?;
        Ok(())
    }

    /// Remove an artifact whose result was not stored (a content blob of a large one stays for the blob sweep). A
    /// failure is logged.
    pub fn remove(&self, resources: &ResourceFacade) {
        if let Err(error) = resources.delete(&self.location) {
            tracing::error!(
                "the artifact {} of a result not stored could not be removed: {error}",
                self.location
            );
        }
    }
}

/// The text of an artifact of the conversation `conversation_id`, `None` when there is no such artifact in it.
///
/// # Errors
///
/// Returns an error when the rows cannot be read.
pub fn read(
    resources: &ResourceFacade,
    facade: &EntityFacade,
    conversation_id: &str,
    artifact: &str,
) -> Result<Option<String>, Error> {
    let tool_call_id = tool_call_of(artifact);
    if tool_call_id.is_empty() {
        return Ok(None);
    }
    let Some(call) = facade
        .find("moqui.agent.AgentToolCall")?
        .eq("toolCallId", Value::string(tool_call_id))
        .disable_authz()
        .one()?
    else {
        return Ok(None);
    };
    let (Some(run_id), Some(location)) = (
        crate::text_of(&call, "agentRunId"),
        crate::text_of(&call, "spillLocation"),
    ) else {
        return Ok(None);
    };
    let same_conversation = facade
        .find("moqui.agent.AgentRun")?
        .eq("agentRunId", Value::string(&run_id))
        .disable_authz()
        .one()?
        .and_then(|run| crate::text_of(&run, "conversationId"))
        .is_some_and(|id| id == conversation_id);
    if !same_conversation || !location.starts_with(ROOT) {
        return Ok(None);
    }
    Ok(resources
        .location_bytes(&location)?
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned()))
}

/// What a read of an artifact's lines asks for.
#[derive(Clone, Copy, Debug, Default)]
pub struct Page<'a> {
    /// The first line, or with `grep` the first match.
    pub offset: usize,
    pub limit: usize,
    /// Only the lines that hold this text, case ignored, each with its number.
    pub grep: Option<&'a str>,
    /// The most characters of the answer; 0 is no limit.
    pub budget: usize,
}

/// A page of the artifact `artifact`, whose stored text is `text`: [`read_lines`] of its [`lines_of`], its untrusted parts
/// marked.
pub fn read_page(text: &str, artifact: &str, page: &Page<'_>) -> String {
    let marked = Marked::of(text);
    let lines = marked.lines(lines_of(&marked.text));
    marked.within(page.budget, |budget| {
        read_lines(&lines, artifact, &Page { budget, ..*page })
    })
}

/// A page of an artifact's `lines`: those from `offset`, or the lines that hold `grep` from the `offset`th match with
/// their numbers (from 0, as `offset` counts them, so a read from one shows what is around it), as many as the limit
/// and the budget allow, with how to read on. A table's header line comes first when the lines start past it.
pub fn read_lines(lines: &[String], artifact: &str, page: &Page<'_>) -> String {
    let grep = page.grep.map(str::trim).filter(|grep| !grep.is_empty());
    let matches: Vec<usize> = match grep.map(str::to_lowercase) {
        Some(wanted) => (0..lines.len())
            .filter(|at| lines[*at].to_lowercase().contains(&wanted))
            .collect(),
        None => (0..lines.len()).collect(),
    };
    let total = matches.len();
    let what = grep.map_or_else(|| "lines".to_string(), |grep| format!("lines with \"{grep}\""));
    let title = |shown: usize| {
        format!(
            "artifact {artifact} {what} (showing {shown} of {total}, from {})",
            page.offset
        )
    };
    let more = |next: usize| {
        let grep = grep.map(|grep| format!(" grep={grep}")).unwrap_or_default();
        format!("more: data artifact={artifact} offset={next}{grep}")
    };
    let around = title(total).chars().count() + more(total).chars().count() + 2;
    let mut left = match page.budget {
        0 => usize::MAX,
        budget => budget.saturating_sub(around),
    };
    let mut given: Vec<String> = Vec::new();
    let header = lines.iter().take(3).find(|line| line.contains(" | "));
    if let Some(header) = header {
        let starts = matches.get(page.offset).copied();
        let size = header.chars().count() + 1;
        // a header that would crowd out the rows is left out
        if starts.is_some_and(|at| at > 0 && lines[at] != *header) && size <= left / 4 {
            left -= size;
            given.push(header.clone());
        }
    }
    let mut shown = 0;
    for at in matches.iter().copied().skip(page.offset).take(page.limit) {
        let line = match grep {
            Some(_) => format!("{at}: {}", lines[at]),
            None => lines[at].clone(),
        };
        let size = line.chars().count() + 1;
        if size > left {
            if shown == 0 {
                // a budget too small for one line: some of it, rather than the same page again and again
                given.push(marks::closed(format::cut(&line, left.saturating_sub(20))));
                shown = 1;
            }
            break;
        }
        left -= size;
        given.push(line);
        shown += 1;
    }
    let mut out = vec![title(shown)];
    out.append(&mut given);
    if page.offset + shown < total {
        out.push(more(page.offset + shown));
    }
    out.join("\n")
}

#[cfg(test)]
#[path = "spill_tests.rs"]
mod tests;
