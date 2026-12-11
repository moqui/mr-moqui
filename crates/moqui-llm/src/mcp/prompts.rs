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

//! MCP prompts (plans/MCP-Resources-Prompts-Apps.md D1, D2): the procedure skills the caller's audience sees, as
//! Claude Code shows them, slash commands.
//!
//! - **`prompts/list`** offers each skill of kind `procedure` that the caller sees with the MCP agent on the `mcp`
//!   surface ([`crate::skills::SkillIndex::for_audience`]: a personal skill shadows the site's unless that one is
//!   locked, published rows only), with the `arguments` of its front matter.
//! - **`prompts/get`** answers one `user` message: a line naming the skill and its version, then its body with its
//!   `{{name}}` placeholders filled by the arguments given; a given argument the body does not use is listed after it.
//!   An unknown prompt or a missing required argument is `-32602`.
//!
//! Prompts are reads: a read-only OAuth grant uses them, and the tarpit counts them as `mcp:prompts/list` and
//! `mcp:prompts/get`. The list is the caller's, kept for `tools-ttl-ms` ([`super::lists::cached`]).

use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Map, Value as Json};

use super::server::McpError;
use super::tools::{count_hit, Ctx};
use super::Caller;
use crate::prompt::Surface;
use crate::skills::{Audience, Skill, SkillIndex};
use moqui_core::context::ExecutionContextFactory;

/// The kind of skill offered as a prompt.
const PROCEDURE: &str = "procedure";
/// Prompts on one page of `prompts/list`.
const PAGE: usize = 100;

/// The procedure skills `ctx`'s caller sees, from the cache while it is fresh.
fn procedures(ctx: &Ctx<'_>) -> Arc<[Skill]> {
    let ttl = Duration::from_millis(crate::facade(ctx.factory).conf().mcp.tools_ttl_ms);
    super::lists::cached(ctx.factory, &ctx.user.user_id, ttl, || {
        SkillIndex::for_audience(
            ctx.factory,
            &ctx.facade,
            &Audience {
                user_id: Some(&ctx.user.user_id),
                agent_id: Some(&ctx.agent.agent_id),
                surface: Some(Surface::Mcp),
            },
        )
        .skills
        .into_iter()
        .filter(|skill| skill.kind == PROCEDURE)
        .collect()
    })
}

/// A prompt as `prompts/list` gives it.
fn prompt_json(skill: &Skill) -> Json {
    let mut prompt = Map::new();
    prompt.insert("name".to_string(), json!(skill.name));
    if !skill.title.is_empty() {
        prompt.insert("title".to_string(), json!(skill.title));
    }
    prompt.insert("description".to_string(), json!(skill.description));
    if !skill.arguments.is_empty() {
        prompt.insert(
            "arguments".to_string(),
            Json::Array(
                skill
                    .arguments
                    .iter()
                    .map(|argument| {
                        json!({"name": argument.name, "description": argument.description,
                            "required": argument.required})
                    })
                    .collect(),
            ),
        );
    }
    Json::Object(prompt)
}

/// `prompts/list`: the caller's procedure skills, a page at a time.
///
/// # Errors
///
/// A cursor this server did not make, no MCP agent, the tarpit.
pub fn list(factory: &Arc<ExecutionContextFactory>, caller: &Caller, params: &Json) -> Result<Json, McpError> {
    count_hit("prompts/list")?;
    let ctx = Ctx::new(factory, caller)?;
    let all = procedures(&ctx);
    let (page, next) = super::lists::page(&all, params, PAGE)?;
    let mut result = json!({"resultType": "complete", "prompts": page.iter().map(prompt_json).collect::<Vec<_>>(),
        "ttlMs": crate::facade(factory).conf().mcp.tools_ttl_ms, "cacheScope": "private"});
    if let Some(next) = next {
        result["nextCursor"] = json!(next);
    }
    Ok(result)
}

/// An argument's value as text: a string as it is, anything else as its JSON.
fn text_of(value: &Json) -> String {
    match value {
        Json::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// The body with each `{{name}}` of a given argument replaced by its value, in one pass, so a value that holds
/// `{{other}}` is left as it is; and the names the body did use.
fn fill(body: &str, given: &Map<String, Json>) -> (String, Vec<String>) {
    let mut out = String::with_capacity(body.len());
    let mut used: Vec<String> = Vec::new();
    let mut rest = body;
    while let Some(open) = rest.find("{{") {
        out.push_str(&rest[..open]);
        let after = &rest[open + 2..];
        match after.find("}}") {
            Some(close) if given.contains_key(after[..close].trim()) => {
                let name = after[..close].trim();
                out.push_str(&text_of(&given[name]));
                if !used.iter().any(|seen| seen == name) {
                    used.push(name.to_string());
                }
                rest = &after[close + 2..];
            }
            _ => {
                out.push_str("{{");
                rest = after;
            }
        }
    }
    out.push_str(rest);
    (out, used)
}

/// `prompts/get {name, arguments}`: the skill as one `user` message.
///
/// # Errors
///
/// `-32602` for an unknown prompt, arguments that are not an object or a required argument missing; no MCP agent; the
/// tarpit.
pub fn get(factory: &Arc<ExecutionContextFactory>, caller: &Caller, params: &Json) -> Result<Json, McpError> {
    count_hit("prompts/get")?;
    let name = params
        .get("name")
        .and_then(Json::as_str)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| McpError::invalid_params("prompts/get needs the name of a prompt"))?;
    let given = match params.get("arguments") {
        None | Some(Json::Null) => Map::new(),
        Some(Json::Object(map)) => map.clone(),
        Some(_) => return Err(McpError::invalid_params("arguments must be an object")),
    };
    let ctx = Ctx::new(factory, caller)?;
    let all = procedures(&ctx);
    let skill = all
        .iter()
        .find(|skill| skill.name == name)
        .ok_or_else(|| McpError::invalid_params(format!("Unknown prompt: {name}")))?;
    // only the arguments the skill declares are filled in; a declared one given empty counts as missing
    let declared: Map<String, Json> = given
        .into_iter()
        .filter(|(key, value)| {
            skill.arguments.iter().any(|argument| &argument.name == key) && !text_of(value).trim().is_empty()
        })
        .collect();
    if let Some(missing) = skill
        .arguments
        .iter()
        .find(|argument| argument.required && !declared.contains_key(&argument.name))
    {
        return Err(McpError::invalid_params(format!(
            "the prompt {name} needs the argument {}",
            missing.name
        )));
    }
    let (body, used) = fill(&skill.body, &declared);
    let title = if skill.title.is_empty() {
        String::new()
    } else {
        format!(": {}", skill.title)
    };
    let mut text = format!(
        "Moqui procedure {} (version {}){title}\n\n{}",
        skill.name,
        skill.version,
        body.trim()
    );
    let rest: Vec<String> = skill
        .arguments
        .iter()
        .filter(|argument| declared.contains_key(&argument.name) && !used.contains(&argument.name))
        .map(|argument| format!("- {}: {}", argument.name, text_of(&declared[&argument.name])))
        .collect();
    if !rest.is_empty() {
        text.push_str("\n\nWith:\n");
        text.push_str(&rest.join("\n"));
    }
    let cap = usize::try_from(crate::facade(factory).conf().mcp.max_result_bytes).unwrap_or(usize::MAX);
    if text.len() > cap {
        let mut end = cap;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text.push_str("\n\n[cut: the procedure is longer than this server's max-result-bytes]");
    }
    Ok(json!({"resultType": "complete", "description": skill.description,
        "messages": [{"role": "user", "content": {"type": "text", "text": text}}]}))
}

#[cfg(test)]
mod fill_tests {
    use serde_json::json;

    use super::fill;

    #[test]
    fn placeholders_are_filled_once_and_a_value_is_never_read_as_one() {
        let given = json!({"orderId": "O-1 {{note}}", "note": "rush"});
        let given = given.as_object().unwrap();
        let (text, used) = fill("Order {{orderId}}, {{ note }}; {{unknown}} and {{ open", given);
        assert_eq!(text, "Order O-1 {{note}}, rush; {{unknown}} and {{ open");
        assert_eq!(used, vec!["orderId".to_string(), "note".to_string()]);
    }
}
