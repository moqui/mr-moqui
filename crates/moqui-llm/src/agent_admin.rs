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

//! `store#AgentDefinition` (plans/archive/LLM-A2A-Assist2.md AS4; docs/ai/Assist.md "Agents"): an agent made or changed by an
//! administrator, each field checked as the runtime reads it ([`crate::run::AgentDef::of`]), so a row the editor stores
//! is one the runs use as written. Two fields carry authority and are checked as such: the user an agent's jobs and
//! triggers run as and its chat member act as another account (a trigger may run as any agent's service user), so
//! naming one other than yourself needs `ADMIN_LOGIN_AS` and an account holding nothing you lack, as Login as and a git
//! sync allow; and `instructionsLocation` is read into the prompt, so it is a component's Markdown file, never another
//! location.

use std::collections::BTreeMap;

use moqui_lib::error::Error;
use moqui_lib::object::{is_empty, to_plain_string, Value};

use moqui_core::context::ExecutionContext;
use moqui_core::entity::EntityFacade;
use moqui_core::llm_hooks::RustServiceFn;
use moqui_core::rust_service;

use crate::conf::{ReasoningLevel, Tier};
use crate::prompt::Surface;
use crate::run::model;
use crate::run::AgentDef;
use crate::text_of;

const AGENT: &str = "moqui.agent.AgentDefinition";

/// The fields an administrator sets; `agentId` is the key and `isSystem` is the seed's.
pub(crate) const FIELDS: &[&str] = &[
    "agentName",
    "description",
    "instructions",
    "instructionsLocation",
    "modes",
    "planInstructionsLocation",
    "roleGroupId",
    "runAsUserId",
    "chatUserId",
    "featureId",
    "tier",
    "reasoningLevel",
    "surfaces",
    "startPath",
    "screenPaths",
    "maxSteps",
    "maxToolCalls",
    "maxTokens",
    "maxCost",
    "maxRunSeconds",
    "localOnly",
    "requireSkill",
    "canvasDialects",
    "constitutionDomains",
    "allowedWorkers",
    "exposeA2a",
    "exposeMcp",
    "a2aSkillsJson",
    "disabled",
    "usePermissionId",
    "isListed",
    "sessionMaxTokens",
    "sessionMaxCost",
    "sessionCapMaxTokens",
    "sessionCapMaxCost",
];

pub(crate) fn register(map: &mut BTreeMap<&'static str, RustServiceFn>) -> Result<(), String> {
    rust_service!(map, store_agent_definition)?;
    rust_service!(map, get_agent_models)?;
    rust_service!(map, stop_agent_watch)?;
    Ok(())
}

type Parameters = BTreeMap<String, Value>;
type Out = Result<BTreeMap<String, Value>, Error>;

/// `get#AgentModels`: the model an agent would run on now, for each way it is run (on its own, and as a worker of each
/// agent that names it), with no tier picked.
fn get_agent_models(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !moqui_core::user::has_permission("AgentAdmin").unwrap_or(false) {
        add_error("this needs the AgentAdmin permission");
        return Ok(BTreeMap::new());
    }
    let agent_id = parameters.get("agentId").map(to_plain_string).unwrap_or_default();
    let Some(agent) = AgentDef::load(facade, &agent_id)? else {
        add_error(format!("there is no agent {agent_id}"));
        return Ok(BTreeMap::new());
    };
    let Some(llm) = ExecutionContext::with_current(|ec| crate::facade(ec.factory())) else {
        return Ok(BTreeMap::new());
    };
    let ways = model::ways(&llm.registry(facade), facade, &agent)?;
    let rows = ways.iter().map(|way| {
        let found = way.target.as_ref().ok();
        let window = found.and_then(|target| target.model.context_window);
        let note = match (&way.target, window.zip(agent.min_context_window)) {
            (Err(error), _) => Some(error.to_string()),
            (_, Some((has, needs))) if u64::from(has) < needs => Some(format!(
                "its window of {has} tokens is under the {needs} the agent needs"
            )),
            _ => None,
        };
        let text = |value: Option<&str>| value.map_or(Value::Null, Value::string);
        let fields = [
            ("managerId", text(way.manager.as_deref())),
            ("modelId", text(found.map(|target| target.model.id.as_str()))),
            ("providerModel", text(found.map(|target| target.model.name.as_str()))),
            ("reasoningLevel", text(found.map(|target| target.reasoning.as_str()))),
            (
                "fellBackFromModelId",
                text(found.and_then(|target| target.fell_back_from.as_deref())),
            ),
            ("note", text(note.as_deref())),
        ];
        Value::Map(
            fields
                .into_iter()
                .map(|(name, value)| (name.to_string(), value))
                .collect(),
        )
    });
    Ok(BTreeMap::from([("modelList".to_string(), Value::List(rows.collect()))]))
}

/// `stop#AgentWatch`: end what an agent watches for changes; its agent is not told.
fn stop_agent_watch(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !moqui_core::user::has_permission("AgentAdmin").unwrap_or(false) {
        add_error("this needs the AgentAdmin permission");
        return Ok(BTreeMap::new());
    }
    let watch_id = parameters.get("agentWatchId").map(to_plain_string).unwrap_or_default();
    if !crate::agent_watch::end(facade, &watch_id, crate::agent_watch::EndReason::Stopped)? {
        add_error(format!("there is no watch {watch_id} that is on"));
    }
    Ok(BTreeMap::new())
}

/// What makes an agent read content other people wrote (plans/archive/LLM-A2A-Assist2.md AS27): it answers A2A or MCP clients,
/// it is a chat member, a remote A2A agent or MCP server lets it call it, or a document trigger starts it. Such an agent
/// may not write Vue SFC canvases, which run the code it writes as the user (the worker renderer is not built).
///
/// # Errors
///
/// A read failed.
pub(crate) fn untrusted_sources(
    facade: &EntityFacade,
    agent: &moqui_core::entity::EntityValue,
) -> Result<Vec<String>, Error> {
    let agent_id = text_of(agent, "agentId").unwrap_or_default();
    let flag = |field: &str| text_of(agent, field).as_deref() == Some("Y");
    let mut sources = Vec::new();
    if flag("exposeA2a") {
        sources.push("it answers A2A clients".to_string());
    }
    if flag("exposeMcp") {
        sources.push("it answers MCP clients".to_string());
    }
    if text_of(agent, "chatUserId").is_some() {
        sources.push("it is a chat member".to_string());
    }
    for (entity, what) in [
        ("moqui.agent.AgentRemoteA2a", "it delegates to remote A2A agents"),
        ("moqui.agent.AgentMcpServer", "it calls remote MCP servers"),
    ] {
        let rows = facade.find(entity)?.disable_authz().list()?;
        let names_it = rows
            .values()
            .iter()
            .any(|row| crate::allowed_agents::allows(facade, row, &agent_id));
        if names_it {
            sources.push(what.to_string());
        }
    }
    let documents = facade
        .find("moqui.agent.AgentTrigger")?
        .eq("agentId", Value::string(&agent_id))
        .eq("triggerTypeEnumId", Value::string("AgttDocument"))
        .disable_authz()
        .count()?;
    if documents > 0 {
        sources.push("a document trigger starts it".to_string());
    }
    Ok(sources)
}

fn add_error(text: impl Into<String>) {
    let text = text.into();
    ExecutionContext::with_current(|ctx| ctx.message().add_error(text));
}

fn add_warning(text: impl Into<String>) {
    let text = text.into();
    ExecutionContext::with_current(|ctx| ctx.message().add_message_typed(text, "warning"));
}

/// A comma list, each name trimmed, empty ones left out, each once in its first place.
fn list_of(text: &str) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    for name in text.split(',').map(str::trim).filter(|name| !name.is_empty()) {
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

fn is_token(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 60
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// Whether `id` can name a new agent: a letter, then letters, digits, `_` and `-`, at most 60.
pub(crate) fn is_agent_id(id: &str) -> bool {
    id.starts_with(|c: char| c.is_ascii_alphabetic()) && is_token(id) && !id.contains('.')
}

/// The stored text of `field` from what an administrator wrote, as the runtime will read it, or why it is refused.
/// An empty text is no value (the field's default). The checks that need the database (the role group and the users
/// exist, who may name a user) are [`store_agent_definition`]'s.
///
/// # Errors
///
/// Returns a message naming the field and the value refused.
pub(crate) fn normalized(field: &str, text: &str) -> Result<Option<String>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    // a number as typed (3600), else as the user's locale writes it (3,600), which is how the agent form shows one
    let localized = |text: &str| match moqui_core::l10n::parse_number(text) {
        Some(moqui_lib::object::Value::Decimal(number)) => Some(number),
        _ => None,
    };
    let positive = |text: &str| {
        text.parse::<u64>()
            .ok()
            .or_else(|| {
                localized(text)
                    .filter(|number| number.fract().is_zero())
                    .and_then(|number| number.to_string().parse::<u64>().ok())
            })
            .filter(|n| *n > 0)
            .map(|n| n.to_string())
            .ok_or_else(|| format!("{field} is a whole number above 0, not {text}"))
    };
    let flag = |text: &str| match text {
        "Y" | "N" => Ok(text.to_string()),
        _ => Err(format!("{field} is Y or N, not {text}")),
    };
    let value = match field {
        "surfaces" => {
            let mut names = Vec::new();
            for name in list_of(text) {
                let surface = Surface::parse(name)
                    .ok_or_else(|| format!("{name} is not a surface: drawer, chat, a2a, mcp, job, tui or presenter"))?;
                if !names.contains(&surface.as_str()) {
                    names.push(surface.as_str());
                }
            }
            names.join(",")
        }
        "tier" => Tier::parse(text)
            .ok_or_else(|| format!("{text} is not a tier: fast, balanced or thorough"))?
            .as_str()
            .to_string(),
        "reasoningLevel" => ReasoningLevel::parse(text)
            .ok_or_else(|| format!("{text} is not a reasoning level"))?
            .as_str()
            .to_string(),
        "canvasDialects" => {
            let names = list_of(text);
            if let Some(unknown) = names.iter().find(|name| crate::ui::dialect(name).is_none()) {
                let known: Vec<&str> = crate::ui::dialects().iter().map(|dialect| dialect.name()).collect();
                return Err(format!(
                    "{unknown} is not a canvas dialect of this server: {}",
                    known.join(", ")
                ));
            }
            names.join(",")
        }
        "modes" => {
            let names = list_of(text);
            if let Some(unknown) = names
                .iter()
                .find(|name| crate::approval::mode::Mode::parse(name).is_none())
            {
                return Err(format!("{unknown} is not a mode: manual, plan or auto"));
            }
            names.join(",").to_lowercase()
        }
        "constitutionDomains" => {
            let names = list_of(text);
            if let Some(bad) = names
                .iter()
                .find(|name| !crate::constitution::document::is_domain(name))
            {
                return Err(format!(
                    "{bad} is not a domain: lower-case letters, digits and -, starting with a letter"
                ));
            }
            names.join(",")
        }
        "allowedWorkers" => {
            let names = list_of(text);
            if let Some(bad) = names.iter().find(|name| !is_agent_id(name)) {
                return Err(format!("{bad} is not an agent id"));
            }
            names.join(",")
        }
        "requireSkill" => {
            let names = list_of(text);
            if let Some(bad) = names.iter().find(|name| !is_token(name)) {
                return Err(format!("{bad} is not a skill name"));
            }
            names.join(",")
        }
        "maxSteps" | "maxToolCalls" | "maxTokens" | "maxRunSeconds" | "sessionMaxTokens" | "sessionCapMaxTokens" => {
            positive(text)?
        }
        "maxCost" | "sessionMaxCost" | "sessionCapMaxCost" => {
            // as typed when it reads as is, else the locale's number as plain text
            let plain = match text.parse::<f64>() {
                Ok(_) => text.to_string(),
                Err(_) => localized(text)
                    .map(|number| number.normalize().to_string())
                    .ok_or_else(|| format!("{field} is an amount, not {text}"))?,
            };
            let cost: f64 = plain.parse().map_err(|_| format!("{field} is an amount, not {text}"))?;
            if !cost.is_finite() || cost <= 0.0 {
                return Err(format!("{field} is an amount above 0, not {text}"));
            }
            plain
        }
        "localOnly" | "exposeA2a" | "exposeMcp" | "disabled" | "isListed" => flag(text)?,
        "startPath" => {
            let plain = text.starts_with('/')
                && !text.starts_with("//")
                && !text
                    .split(['?', '#'])
                    .next()
                    .unwrap_or(text)
                    .split('/')
                    .any(|part| part == "..")
                && !text.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\');
            if !plain {
                return Err(format!("startPath is a path on this server such as /apps, not {text}"));
            }
            text.to_string()
        }
        "screenPaths" => {
            let mut paths: Vec<String> = Vec::new();
            for name in list_of(text) {
                let path = crate::screen::path_prefix(name)
                    .filter(|path| !path.chars().any(|c| c.is_whitespace() || c == ',' || c == '%'))
                    .ok_or_else(|| {
                        format!("screenPaths are paths of screens on this server such as /apps/Warehouse, not {name}")
                    })?;
                if !paths.contains(&path) {
                    paths.push(path);
                }
            }
            paths.join(",")
        }
        "instructionsLocation" | "planInstructionsLocation" => {
            // read into every prompt of the agent: a component's Markdown file, never a file or database location
            let plain = text.starts_with("component://")
                && text.ends_with(".md")
                && !text.split('/').any(|part| part == ".." || part == ".")
                && !text.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\');
            if !plain {
                return Err(format!(
                    "{field} is a component's Markdown file (component://name/prompt/file.md), not {text}"
                ));
            }
            text.to_string()
        }
        "a2aSkillsJson" => {
            let parsed: serde_json::Value =
                serde_json::from_str(text).map_err(|error| format!("a2aSkillsJson is not JSON: {error}"))?;
            if !parsed.is_array() {
                return Err("a2aSkillsJson is a JSON list of the agent card's skills".to_string());
            }
            text.to_string()
        }
        "roleGroupId" | "runAsUserId" | "chatUserId" | "featureId" => {
            if !is_token(text) {
                return Err(format!("{field} is an id, not {text}"));
            }
            text.to_string()
        }
        _ => text.to_string(),
    };
    Ok(Some(value))
}

/// `store#AgentDefinition` (AgentAdmin): make or change an agent. A field left out keeps its value, one given empty
/// takes its default. Refused, with nothing stored: a field the runtime would not read as written ([`normalized`]), a
/// role group, permission or user that does not exist, a run-as or chat user other than the caller without
/// `ADMIN_LOGIN_AS` or holding access the caller lacks, a new agent's id that is not a plain name, and a row changed
/// since the `lastUpdatedStamp` the editor read. An agent is disabled, not deleted. Out `agentId` and `created`.
fn store_agent_definition(parameters: &Parameters, facade: &EntityFacade) -> Out {
    if !moqui_core::user::has_permission("AgentAdmin").unwrap_or(false) {
        add_error("this needs the AgentAdmin permission");
        return Ok(BTreeMap::new());
    }
    let Some(agent_id) = parameters
        .get("agentId")
        .filter(|value| !is_empty(value))
        .map(|value| to_plain_string(value).trim().to_string())
    else {
        add_error("agentId is required");
        return Ok(BTreeMap::new());
    };
    let caller = moqui_core::user::current_user_id().ok().flatten().unwrap_or_default();
    let _authz = ExecutionContext::with_current(ExecutionContext::disable_authz);
    let existing = facade
        .find(AGENT)?
        .eq("agentId", Value::string(&agent_id))
        .for_update(true)
        .one()?;
    if existing.is_none() && !is_agent_id(&agent_id) {
        add_error(format!(
            "{agent_id} cannot name an agent: a letter, then letters, digits, _ and -, at most 60"
        ));
        return Ok(BTreeMap::new());
    }
    // the editor sends the stamp it read (text in the user's zone, or epoch millis): a row changed since is kept
    if let (Some(stored), Some(read)) = (
        existing
            .as_ref()
            .and_then(|row| row.get("lastUpdatedStamp"))
            .filter(|value| !value.is_null()),
        parameters.get("lastUpdatedStamp").filter(|value| !is_empty(value)),
    ) {
        let same = moqui_core::l10n::convert_checked(read, "Timestamp")
            .is_some_and(|read| to_plain_string(&read) == to_plain_string(stored));
        if !same {
            add_error(format!(
                "agent {agent_id} changed since it was read; reload it and make the change again"
            ));
            return Ok(BTreeMap::new());
        }
    }
    let mut row = match existing.clone() {
        Some(row) => row,
        None => {
            let mut row = facade.make_value(AGENT)?;
            row.set("agentId", Value::string(&agent_id));
            row
        }
    };
    let mut problems = Vec::new();
    for field in FIELDS {
        let Some(given) = parameters.get(*field) else {
            continue;
        };
        let text = if is_empty(given) {
            String::new()
        } else {
            to_plain_string(given)
        };
        match normalized(field, &text) {
            Ok(Some(value)) => row.set(*field, Value::string(value)),
            Ok(None) => row.set(*field, Value::Null),
            Err(problem) => problems.push(problem),
        }
    }
    if let Some(group) = text_of(&row, "roleGroupId") {
        let found = facade
            .find("moqui.security.UserGroup")?
            .eq("userGroupId", Value::string(&group))
            .count()?;
        if found == 0 {
            problems.push(format!("there is no user group {group}"));
        }
    }
    for field in ["runAsUserId", "chatUserId"] {
        let Some(user) = text_of(&row, field) else {
            continue;
        };
        // a user the row already names was checked when it was set (or is the seed's); only a change is checked
        if existing.as_ref().and_then(|stored| text_of(stored, field)).as_deref() == Some(user.as_str()) {
            continue;
        }
        let found = facade
            .find("moqui.security.UserAccount")?
            .eq("userId", Value::string(&user))
            .count()?;
        if found == 0 {
            problems.push(format!("there is no user account {user}"));
            continue;
        }
        if user == caller {
            continue;
        }
        if let Some(problem) = act_as_problem(&user)? {
            problems.push(format!("{field}: {problem}"));
        }
    }
    // a presenter profile (plans/archive/Assist-Presenter.md §2.1, D22): a chat user to join the call as, and a run-as
    // user that is a service user whose own groups only view, since the browser is signed in as it
    let presenter = text_of(&row, "surfaces").is_some_and(|names| list_of(&names).contains(&"presenter"));
    if presenter {
        match text_of(&row, "runAsUserId") {
            None => problems.push("a presenter needs runAsUserId, the account its browser signs in as".to_string()),
            Some(user) => {
                if let Some(problem) = moqui_core::user::view_only_problem(&user)? {
                    problems.push(format!("runAsUserId: {problem}"));
                }
            }
        }
        if text_of(&row, "chatUserId").is_none() {
            problems.push("a presenter needs chatUserId, the member it joins the call as".to_string());
        }
    }
    // whom any agent is offered to: a permission nobody can hold would hide it from everyone
    if let Some(permission) = text_of(&row, "usePermissionId") {
        let found = facade
            .find("moqui.security.UserPermission")?
            .eq("userPermissionId", Value::string(&permission))
            .count()?;
        if found == 0 {
            problems.push(format!("usePermissionId: there is no permission {permission}"));
        }
    }
    let agent = crate::run::AgentDef::of(&row);
    if let Some(start) = agent.start_path.as_deref().filter(|path| !agent.may_be_at(path)) {
        problems.push(format!("startPath: {start} is not under one of screenPaths"));
    }
    for worker in text_of(&row, "allowedWorkers")
        .as_deref()
        .map(list_of)
        .unwrap_or_default()
    {
        if worker == agent_id {
            problems.push("allowedWorkers: an agent is not its own worker".to_string());
        } else if facade
            .find("moqui.agent.AgentDefinition")?
            .eq("agentId", Value::string(worker))
            .disable_authz()
            .count()?
            == 0
        {
            problems.push(format!("allowedWorkers: there is no agent {worker}"));
        }
    }
    let vue_sfc = text_of(&row, "canvasDialects").is_some_and(|names| list_of(&names).contains(&"vue-sfc"));
    if vue_sfc {
        let sources = untrusted_sources(facade, &row)?;
        if !sources.is_empty() {
            problems.push(format!(
                "canvasDialects: an agent that reads content other people wrote ({}) may not write Vue SFC canvases, \
                 which run the code it writes as the user; take vue-sfc out, or what it reads",
                sources.join("; ")
            ));
        }
    }
    if !problems.is_empty() {
        for problem in problems {
            add_error(problem);
        }
        return Ok(BTreeMap::new());
    }
    if vue_sfc {
        add_warning("This agent may write Vue SFC canvases, which run code it writes as the user");
    }
    let created = existing.is_none();
    if created {
        row.create(facade)?;
    } else {
        row.update(facade)?;
    }
    for field in ["runAsUserId", "chatUserId"] {
        let now = text_of(&row, field);
        if now.is_some() && now != existing.as_ref().and_then(|stored| text_of(stored, field)) {
            tracing::info!(
                target: "moqui.monitor.audit",
                agent = agent_id.as_str(),
                by = caller.as_str(),
                field,
                user = now.as_deref().unwrap_or_default(),
                "an agent's account changed"
            );
        }
    }
    Ok(BTreeMap::from([
        ("agentId".to_string(), Value::string(agent_id)),
        ("created".to_string(), Value::Bool(created)),
    ]))
}

/// Why the current user may not have an agent act as `user`, another account than theirs; `None` when they may. Its jobs,
/// triggers and chat replies act as that account, so naming it is Login as: `ADMIN_LOGIN_AS`, and an account holding
/// nothing the user lacks (SEC-TLS-109).
pub(crate) fn act_as_problem(user: &str) -> Result<Option<String>, Error> {
    if !moqui_core::user::has_permission("ADMIN_LOGIN_AS").unwrap_or(false) {
        return Ok(Some(
            "an agent that acts as another account than yours needs ADMIN_LOGIN_AS".to_string(),
        ));
    }
    Ok(moqui_core::user::held_beyond(user)?.map(|reason| format!("the agent may not act as {user}: {reason}")))
}

#[cfg(test)]
#[path = "agent_admin_tests.rs"]
mod tests;
