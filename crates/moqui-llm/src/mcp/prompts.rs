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

//! MCP prompts (plans/archive/MCP-Resources-Prompts-Apps.md D1, D2): the procedure skills the caller's audience sees, as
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

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Map, Value as Json};

use super::server::McpError;
use super::tools::{count_hit, Ctx};
use super::Caller;
use crate::prompt::Surface;
use crate::skills::{Audience, Provenance, Skill, SkillIndex};
use moqui_core::context::ExecutionContextFactory;

/// The kind of skill offered as a prompt.
const PROCEDURE: &str = "procedure";
/// Prompts on one page of `prompts/list`.
const PAGE: usize = 100;

/// The procedure skills `ctx`'s caller sees now. A learned skill (model-written text, `save_skill`) is not one: a
/// prompt reaches the model as the user's own message, where a learned skill's text is only ever given wrapped as
/// untrusted.
fn procedures_now(ctx: &Ctx<'_>) -> Vec<Skill> {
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
    .filter(|skill| skill.kind == PROCEDURE && skill.provenance != Provenance::Learned)
    .collect()
}

/// [`procedures_now`] for `prompts/list`, from the cache while it is fresh; `prompts/get` reads them again.
fn procedures(ctx: &Ctx<'_>) -> Arc<[Skill]> {
    let ttl = Duration::from_millis(crate::facade(ctx.factory).conf().mcp.tools_ttl_ms);
    super::lists::cached(ctx.factory, &format!("prompts:{}", ctx.user.user_id), ttl, || {
        procedures_now(ctx)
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

/// The longest value an argument may have.
const ARGUMENT_BYTES: usize = 16 * 1024;

/// The body with each `{{name}}` of a given argument replaced by its value, in one pass and in linear time, so a value
/// that holds `{{other}}` is left as it is; the names the body did use; and whether the text was cut, at `cap` bytes,
/// so a value placed many times never makes more than that.
fn fill(body: &str, given: &BTreeMap<String, String>, cap: usize) -> (String, Vec<String>, bool) {
    let mut out = String::new();
    let mut used: Vec<String> = Vec::new();
    let mut rest = body;
    let push = |out: &mut String, text: &str| -> bool {
        if out.len() + text.len() > cap {
            let mut end = cap.saturating_sub(out.len()).min(text.len());
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            out.push_str(&text[..end]);
            return false;
        }
        out.push_str(text);
        true
    };
    let cut = loop {
        let Some(open) = rest.find("{{") else {
            break !push(&mut out, rest);
        };
        if !push(&mut out, &rest[..open]) {
            break true;
        }
        let after = &rest[open + 2..];
        let Some(close) = after.find("}}") else {
            break !push(&mut out, &rest[open..]);
        };
        // an earlier {{ that never closed: its text stays, and the last {{ before this }} is the opening
        if let Some(inner) = after[..close].rfind("{{") {
            if !push(&mut out, &rest[open..open + 2 + inner]) {
                break true;
            }
            rest = &after[inner..];
            continue;
        }
        let name = after[..close].trim();
        let pushed = match given.get(name) {
            Some(value) => {
                if !used.iter().any(|seen| seen == name) {
                    used.push(name.to_string());
                }
                push(&mut out, value)
            }
            // not an argument given: kept as it is, up to its closing }}
            None => push(&mut out, &rest[open..open + 2 + close + 2]),
        };
        if !pushed {
            break true;
        }
        rest = &after[close + 2..];
    };
    (out, used, cut)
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
    // read again, not from the list's cache: a skill changed, retired or locked since is served as it is now
    let skill = procedures_now(&ctx)
        .into_iter()
        .find(|skill| skill.name == name)
        .ok_or_else(|| McpError::invalid_params(format!("Unknown prompt: {name}")))?;
    // only the arguments the skill declares are filled in, each a string of at most ARGUMENT_BYTES; a declared one
    // given empty counts as missing
    let mut declared: BTreeMap<String, String> = BTreeMap::new();
    for (key, value) in given {
        if !skill.arguments.iter().any(|argument| argument.name == key) {
            continue;
        }
        let Json::String(value) = value else {
            return Err(McpError::invalid_params(format!("the argument {key} must be a string")));
        };
        if value.len() > ARGUMENT_BYTES {
            return Err(McpError::invalid_params(format!(
                "the argument {key} is longer than {ARGUMENT_BYTES} bytes"
            )));
        }
        if !value.trim().is_empty() {
            declared.insert(key, value);
        }
    }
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
    let cap = usize::try_from(crate::facade(factory).conf().mcp.max_result_bytes).unwrap_or(usize::MAX);
    let (body, used, mut cut) = fill(&skill.body, &declared, cap);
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
        .filter_map(|argument| {
            let value = declared.get(&argument.name)?;
            (!used.contains(&argument.name)).then(|| format!("- {}: {value}", argument.name))
        })
        .collect();
    if !rest.is_empty() {
        text.push_str("\n\nWith:\n");
        text.push_str(&rest.join("\n"));
    }
    if text.len() > cap {
        let mut end = cap;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        cut = true;
    }
    if cut {
        text.push_str("\n\n[cut: the procedure is longer than this server's max-result-bytes]");
    }
    Ok(json!({"resultType": "complete", "description": skill.description,
        "messages": [{"role": "user", "content": {"type": "text", "text": text}}]}))
}

#[cfg(test)]
mod fill_tests {
    use std::collections::BTreeMap;

    use super::fill;

    fn given(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
            .collect()
    }

    #[test]
    fn placeholders_are_filled_once_and_a_value_is_never_read_as_one() {
        let given = given(&[("orderId", "O-1 {{note}}"), ("note", "rush")]);
        let (text, used, cut) = fill("Order {{orderId}}, {{ note }}; {{unknown}} and {{ open", &given, 1000);
        assert_eq!(text, "Order O-1 {{note}}, rush; {{unknown}} and {{ open");
        assert_eq!(used, vec!["orderId".to_string(), "note".to_string()]);
        assert!(!cut);
        // an unclosed {{ before a placeholder does not swallow it
        let (text, used, _) = fill("Use {{ for x. Order {{orderId}}.", &given, 1000);
        assert_eq!((text.as_str(), used.len()), ("Use {{ for x. Order O-1 {{note}}.", 1));
    }

    #[test]
    fn a_value_placed_many_times_stops_at_the_cap_and_unclosed_braces_are_linear() {
        let given = given(&[("a", &"x".repeat(1000))]);
        let body = "{{a}}".repeat(10_000);
        let (text, _, cut) = fill(&body, &given, 4096);
        assert!(cut && text.len() <= 4096, "{}", text.len());
        // many {{ with no }}: one pass, not a scan from each
        let body = "{{".repeat(500_000);
        let started = std::time::Instant::now();
        let (text, used, cut) = fill(&body, &given, usize::MAX);
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        assert_eq!((text.len(), used.len(), cut), (1_000_000, 0, false));
    }
}
